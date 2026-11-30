//! Cursor-paged, virtualized data tables.

use std::collections::BTreeMap;
use std::ops::Range;

use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, KeyDownEvent, Pixels, Render, Role,
    ScrollStrategy, SharedString, UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px,
    uniform_list,
};

use crate::tokens::{Color, Theme};
use crate::views::resolve_font_family;

const PAGE_SIZE: usize = 64;
const PAGE_CACHE_LIMIT: usize = 32;

/// An opaque continuation token owned by a [`TableSource`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TableCursor(pub String);

/// A request for one bounded page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TablePageRequest {
    /// Zero-based row index at which the page starts.
    pub start_row: usize,
    /// Maximum number of rows to return.
    pub limit: usize,
    /// Continuation for `start_row`, or `None` for the first page or an
    /// index-aware in-memory cache.
    pub after: Option<TableCursor>,
}

/// One row of already UI-safe cell text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableRow {
    /// Cells in the same order as the caller's columns.
    pub cells: Vec<SharedString>,
}

impl TableRow {
    /// Construct a row from display-ready strings.
    #[must_use]
    pub fn new(cells: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        Self {
            cells: cells.into_iter().map(Into::into).collect(),
        }
    }
}

/// A page returned immediately by a [`TableSource`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TablePage {
    /// Rows beginning at the requested `start_row`, never longer than `limit`.
    /// Every non-final page contains exactly `limit` rows.
    pub rows: Vec<TableRow>,
    /// Continuation for the page immediately following these rows.
    pub next_cursor: Option<TableCursor>,
}

/// The nonblocking outcome of a page request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TablePageResult {
    /// Cached or in-memory rows are available now.
    Ready(TablePage),
    /// The source does not have this page in its UI-side cache.
    ///
    /// A controller-backed implementation can fetch it on its runtime, update
    /// its cache, and then ask the view to invalidate and repaint.
    Pending,
}

/// UI-safe data for a virtualized table.
///
/// Every method must return immediately using memory or an existing UI-side
/// cache. Implementations must not perform synchronous network, file, database,
/// lock-waiting, or other blocking work. No backend types cross this boundary.
///
/// A pure cursor source cannot seek to a non-neighbouring page: it must walk the
/// intervening pages in order and use each returned continuation. Rows whose
/// page is still [`TablePageResult::Pending`] have a visible and accessible
/// `Loading…` label rather than blank cells with empty accessible names.
pub trait TableSource: 'static {
    /// Total logical row count, used for virtualization and accessibility.
    fn row_count(&self) -> usize;

    /// Return one cached page without blocking.
    fn load_page(&mut self, request: TablePageRequest) -> TablePageResult;
}

/// Caller-provided column semantics and layout.
#[derive(Clone, Debug)]
pub struct TableColumn {
    /// Accessible and visible column name.
    pub name: SharedString,
    /// Fixed column width.
    pub width: Pixels,
}

impl TableColumn {
    /// Construct a fixed-width column.
    #[must_use]
    pub fn new(name: impl Into<SharedString>, width: Pixels) -> Self {
        Self {
            name: name.into(),
            width,
        }
    }
}

/// Accessibility metadata for the table grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableGridAccessibility {
    /// Always [`Role::Grid`].
    pub role: Role,
    /// Accessible table name.
    pub label: SharedString,
    /// Total row count, including the header.
    pub row_count: usize,
    /// Number of columns.
    pub column_count: usize,
}

/// Accessibility metadata for the header row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableHeaderAccessibility {
    /// Always [`Role::Row`].
    pub role: Role,
    /// One-based accessibility row index, always one for the header.
    pub row_index: usize,
    /// Column-header cells.
    pub cells: Vec<TableCellAccessibility>,
}

/// Accessibility metadata for one visible data row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRowAccessibility {
    /// Zero-based logical data-row index.
    pub index: usize,
    /// Always [`Role::Row`].
    pub role: Role,
    /// One-based accessibility row index, including the header.
    pub row_index: usize,
    /// Whether this is the selected row.
    pub selected: bool,
    /// Whether this row is the grid's active descendant.
    pub active_descendant: bool,
    /// Grid cells for this row.
    pub cells: Vec<TableCellAccessibility>,
}

/// Accessibility metadata for one header or data cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCellAccessibility {
    /// [`Role::ColumnHeader`] or [`Role::GridCell`].
    pub role: Role,
    /// One-based accessibility column index.
    pub column_index: usize,
    /// Visible and accessible cell text.
    pub label: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageState {
    Ready,
    Pending,
}

#[derive(Clone, Copy, Debug)]
struct CachedPage {
    state: PageState,
    used_at: u64,
}

/// A keyboard-accessible virtualized table.
///
/// Only rows in the current [`uniform_list`] range are built. Page requests are
/// deduplicated and the row cache is bounded to 32 pages.
pub struct TableView {
    source: Box<dyn TableSource>,
    columns: Vec<TableColumn>,
    label: SharedString,
    theme: Theme,
    resolved_font_family: SharedString,
    row_height: Pixels,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    selected: Option<usize>,
    visible_range: Range<usize>,
    rows: BTreeMap<usize, TableRow>,
    pages: BTreeMap<usize, CachedPage>,
    cursors: BTreeMap<usize, TableCursor>,
    cache_clock: u64,
}

impl TableView {
    /// Construct a table from caller columns, tokens, and row sizing.
    #[must_use]
    pub fn new(
        source: Box<dyn TableSource>,
        columns: Vec<TableColumn>,
        label: impl Into<SharedString>,
        row_height: Pixels,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = (source.row_count() > 0).then_some(0);
        let resolved_font_family = resolve_font_family(
            theme.typography.font_ui,
            "sans-serif",
            cx.text_system().as_ref(),
        );
        Self {
            source,
            columns,
            label: label.into(),
            theme,
            resolved_font_family,
            row_height,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            selected,
            visible_range: 0..0,
            rows: BTreeMap::new(),
            pages: BTreeMap::new(),
            cursors: BTreeMap::new(),
            cache_clock: 0,
        }
    }

    /// Replace the UI theme and resolve its font family once for subsequent renders.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.resolved_font_family = resolve_font_family(
            theme.typography.font_ui,
            "sans-serif",
            cx.text_system().as_ref(),
        );
        self.theme = theme;
        cx.notify();
    }

    /// Font family cached at construction or by the latest explicit theme change.
    #[must_use]
    pub const fn resolved_font_family(&self) -> &SharedString {
        &self.resolved_font_family
    }

    /// Currently selected logical row.
    #[must_use]
    pub const fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Most recently rendered visible range.
    #[must_use]
    pub fn visible_range(&self) -> Range<usize> {
        self.visible_range.clone()
    }

    /// Accessibility metadata for the grid itself.
    #[must_use]
    pub fn grid_accessibility(&self) -> TableGridAccessibility {
        TableGridAccessibility {
            role: Role::Grid,
            label: self.label.clone(),
            row_count: self.source.row_count() + 1,
            column_count: self.columns.len(),
        }
    }

    /// Accessibility metadata for the header and its column headers.
    #[must_use]
    pub fn header_accessibility(&self) -> TableHeaderAccessibility {
        TableHeaderAccessibility {
            role: Role::Row,
            row_index: 1,
            cells: self
                .columns
                .iter()
                .enumerate()
                .map(|(index, column)| TableCellAccessibility {
                    role: Role::ColumnHeader,
                    column_index: index + 1,
                    label: column.name.clone(),
                })
                .collect(),
        }
    }

    /// Load and project only one visible range into accessibility rows.
    ///
    /// The `uniform_list` renderer calls this exact method, so off-range rows
    /// never have row or grid-cell metadata constructed for them.
    pub fn accessibility_rows(&mut self, range: Range<usize>) -> Vec<TableRowAccessibility> {
        self.visible_range = range.clone();
        self.load_visible_pages(range.clone());
        range.map(|index| self.row_accessibility(index)).collect()
    }

    fn row_accessibility(&self, index: usize) -> TableRowAccessibility {
        let row = self.rows.get(&index);
        let selected = self.selected == Some(index);
        TableRowAccessibility {
            index,
            role: Role::Row,
            row_index: index + 2,
            selected,
            active_descendant: selected,
            cells: self
                .columns
                .iter()
                .enumerate()
                .map(|(column, _definition)| {
                    let label = row
                        .and_then(|row| row.cells.get(column))
                        .cloned()
                        .unwrap_or_else(|| SharedString::new_static("Loading…"));
                    TableCellAccessibility {
                        role: Role::GridCell,
                        column_index: column + 1,
                        label,
                    }
                })
                .collect(),
        }
    }

    /// Select a row, reveal it, and schedule a repaint.
    pub fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.source.row_count() {
            return;
        }
        self.selected = Some(index);
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Reveal a logical row without changing selection.
    pub fn scroll_to_row(&mut self, index: usize) {
        if index < self.source.row_count() {
            self.scroll.scroll_to_item(index, ScrollStrategy::Top);
        }
    }

    /// Mutate the source's UI-side cache.
    ///
    /// Call [`TableView::invalidate`] after updating it so pending pages retry.
    pub fn source_mut(&mut self) -> &mut dyn TableSource {
        self.source.as_mut()
    }

    /// Clear cached pages after a source update and schedule a repaint.
    pub fn invalidate(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        self.pages.clear();
        self.cursors.clear();
        self.cache_clock = 0;
        self.selected = self
            .selected
            .filter(|selected| *selected < self.source.row_count())
            .or_else(|| (self.source.row_count() > 0).then_some(0));
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let row_count = self.source.row_count();
        if row_count == 0 {
            return;
        }
        let current = self.selected.unwrap_or(0).min(row_count - 1);
        let page = self.visible_range.len().max(1);
        let next = match event.keystroke.key.as_str() {
            "up" => current.saturating_sub(1),
            "down" => (current + 1).min(row_count - 1),
            "home" => 0,
            "end" => row_count - 1,
            "pageup" => current.saturating_sub(page),
            "pagedown" => (current + page).min(row_count - 1),
            _ => return,
        };
        cx.stop_propagation();
        self.select_row(next, cx);
    }

    fn on_row_click(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.select_row(index, cx);
    }

    fn load_visible_pages(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let first = range.start / PAGE_SIZE * PAGE_SIZE;
        let last = (range.end - 1) / PAGE_SIZE * PAGE_SIZE;
        for start in (first..=last).step_by(PAGE_SIZE) {
            self.load_page(start);
        }
    }

    fn load_page(&mut self, start: usize) {
        self.cache_clock = self.cache_clock.wrapping_add(1);
        if let Some(page) = self.pages.get_mut(&start) {
            page.used_at = self.cache_clock;
            return;
        }

        let request = TablePageRequest {
            start_row: start,
            limit: PAGE_SIZE,
            after: self.cursors.get(&start).cloned(),
        };
        match self.source.load_page(request) {
            TablePageResult::Pending => {
                self.pages.insert(
                    start,
                    CachedPage {
                        state: PageState::Pending,
                        used_at: self.cache_clock,
                    },
                );
            }
            TablePageResult::Ready(page) => {
                let row_count = page.rows.len().min(PAGE_SIZE);
                for (offset, row) in page.rows.into_iter().take(PAGE_SIZE).enumerate() {
                    self.rows.insert(start + offset, row);
                }
                if let Some(cursor) = page.next_cursor {
                    let next = start + row_count;
                    self.cursors.insert(next, cursor);
                    if self
                        .pages
                        .get(&next)
                        .is_some_and(|page| page.state == PageState::Pending)
                    {
                        self.pages.remove(&next);
                    }
                }
                self.pages.insert(
                    start,
                    CachedPage {
                        state: PageState::Ready,
                        used_at: self.cache_clock,
                    },
                );
            }
        }
        self.evict_old_pages();
    }

    fn evict_old_pages(&mut self) {
        while self.pages.len() > PAGE_CACHE_LIMIT {
            let Some((&oldest, _)) = self
                .pages
                .iter()
                .min_by_key(|(start, page)| (page.used_at, **start))
            else {
                return;
            };
            self.pages.remove(&oldest);
            self.rows
                .retain(|index, _| *index < oldest || *index >= oldest.saturating_add(PAGE_SIZE));
        }
    }

    fn row_element(
        &mut self,
        row: TableRowAccessibility,
        view: WeakEntity<Self>,
    ) -> impl IntoElement + use<> {
        let TableRowAccessibility {
            index,
            role,
            row_index,
            selected,
            active_descendant,
            cells,
        } = row;
        let colors = self.theme.colors;
        let foreground = gpui_color(if selected {
            colors.fg.on_selected
        } else {
            colors.fg.text
        });
        let background = gpui_color(if selected {
            colors.bg.selected
        } else if index.is_multiple_of(2) {
            colors.bg.app
        } else {
            colors.bg.panel
        });
        let column_count = cells.len();
        let cell_padding = px(f32::from(self.theme.spacing.space_2));
        let widths = self.columns.iter().map(|column| column.width);
        div()
            .id(("row", index))
            .role(role)
            .aria_row_index(row_index)
            .aria_selected(selected)
            .when(
                active_descendant,
                gpui::StatefulInteractiveElement::aria_active_descendant,
            )
            .flex()
            .flex_row()
            .h(self.row_height)
            .w_full()
            .items_center()
            .text_color(foreground)
            .bg(background)
            .on_click(move |_event, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.on_row_click(index, window, cx);
                });
            })
            .children(
                widths
                    .zip(cells)
                    .enumerate()
                    .map(move |(column, (width, cell))| {
                        div()
                            .id(("cell", index * column_count + column))
                            .role(cell.role)
                            .aria_column_index(cell.column_index)
                            .aria_label(cell.label.clone())
                            .w(width)
                            .px(cell_padding)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(cell.label)
                    }),
            )
    }
}

impl Focusable for TableView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TableView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let font_family = self.resolved_font_family.clone();
        let focus_color = gpui_color(self.theme.focus.color);
        let unfocused_color = gpui_color(colors.border.normal);
        let header_background = gpui_color(colors.bg.panel_tint);
        let header_foreground = gpui_color(colors.fg.text);
        let row_count = self.source.row_count();
        let grid = self.grid_accessibility();
        let header_accessibility = self.header_accessibility();
        let columns = self.columns.clone();
        let cx_weak = cx.entity().downgrade();
        let cell_padding = px(f32::from(self.theme.spacing.space_2));
        let header = div()
            .id("table-header")
            .role(header_accessibility.role)
            .aria_row_index(header_accessibility.row_index)
            .flex()
            .flex_row()
            .h(self.row_height)
            .w_full()
            .items_center()
            .flex_none()
            .bg(header_background)
            .text_color(header_foreground)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .children(
                columns
                    .iter()
                    .zip(header_accessibility.cells)
                    .enumerate()
                    .map(|(index, (column, cell))| {
                        div()
                            .id(ElementId::from(("column-header", index)))
                            .role(cell.role)
                            .aria_column_index(cell.column_index)
                            .aria_label(cell.label.clone())
                            .w(column.width)
                            .px(cell_padding)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(cell.label)
                    }),
            );
        let list = uniform_list(
            "table-rows",
            row_count,
            cx.processor(move |this, range: Range<usize>, _window, _cx| {
                let view = cx_weak.clone();
                this.accessibility_rows(range)
                    .into_iter()
                    .map(|row| this.row_element(row, view.clone()))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();

        div()
            .id("table")
            .role(grid.role)
            .aria_label(grid.label)
            .aria_row_count(grid.row_count)
            .aria_column_count(grid.column_count)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _window, cx| this.on_key_down(event, cx)))
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(gpui_color(colors.bg.app))
            .text_color(gpui_color(colors.fg.text))
            .font_family(font_family)
            .text_size(px(f32::from(self.theme.typography.body)))
            .border(px(f32::from(self.theme.focus.width)))
            .border_color(unfocused_color)
            .focus(move |style| style.border_color(focus_color))
            .child(header)
            .child(div().flex_1().min_h_0().child(list))
    }
}

fn gpui_color(color: Color) -> gpui::Hsla {
    gpui::rgba(
        (u32::from(color.red) << 24)
            | (u32::from(color.green) << 16)
            | (u32::from(color.blue) << 8)
            | u32::from(color.alpha),
    )
    .into()
}
