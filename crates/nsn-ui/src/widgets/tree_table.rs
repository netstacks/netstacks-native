//! A tree table: a list view with columns whose rows can hold rows, as the
//! Finder's list view, the Explorer's details view and Nautilus's list view
//! show folders (`docs/06` §10, M2-T10).
//!
//! The owner gives it columns and the visible rows, flattened in order with
//! their depth; the table draws the header (a click asks to sort), the rows
//! (indent, disclosure triangle, icon, cells), the selection and the drop
//! feedback, and reports what the user did as [`TreeTableEvent`]s. Selection
//! follows the platforms: a click selects one row, ⌘-click or Ctrl-click adds or
//! removes one, Shift-click selects a range; Up, Down, Home, End and the page
//! keys move (Shift extends), and typing a name selects the first row that
//! starts with it. Every other key bubbles to the owner, which maps the
//! skin's own chords (open, rename, delete, parent folder).

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext, Context, DragMoveEvent, ElementId, Entity, EntityId, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Render, Role, ScrollStrategy, SharedString, Task,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};

use super::{DragPreview, Icon, IconName, TextField, drop_zone, gpui_color};
use crate::tokens::Theme;

/// How long typed letters build one name before a new name starts.
const TYPE_SELECT_PAUSE: Duration = Duration::from_millis(1000);

/// How many rows Page Up and Page Down move.
const PAGE_ROWS: isize = 10;

/// How far each level of the tree is indented, in logical pixels.
const INDENT: f32 = 16.;

/// One column of a [`TreeTable`].
#[derive(Clone, Debug, PartialEq)]
pub struct TreeColumn {
    /// The header's text, which is also the column's accessible name.
    pub name: SharedString,
    /// A fixed width, or `None` for the column that takes the rest (the name).
    pub width: Option<Pixels>,
}

impl TreeColumn {
    /// The column that takes the width the others leave.
    #[must_use]
    pub fn flexible(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            width: None,
        }
    }

    /// A column `width` wide.
    #[must_use]
    pub fn fixed(name: impl Into<SharedString>, width: Pixels) -> Self {
        Self {
            name: name.into(),
            width: Some(width),
        }
    }
}

/// Which way a column sorts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SortDirection {
    /// Smallest first.
    #[default]
    Ascending,
    /// Largest first.
    Descending,
}

impl SortDirection {
    /// The other direction.
    #[must_use]
    pub const fn flipped(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}

/// One visible row: an item, or a line that stands for a folder's state.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // Independent row flags, as `docs/06` §10 lists them.
pub struct TreeRow {
    /// A stable key, unique in the table (a path).
    pub key: SharedString,
    /// How deep in the tree: 0 for the top level.
    pub depth: usize,
    /// Whether the row has a disclosure triangle.
    pub expandable: bool,
    /// Whether its triangle is open.
    pub expanded: bool,
    /// The row's icon.
    pub icon: IconName,
    /// The cells, in column order; the first is the name.
    pub cells: Vec<SharedString>,
    /// Draw it muted: a hidden file, or a state line.
    pub muted: bool,
    /// Whether it can be selected. A state line ("Loading…") cannot.
    pub selectable: bool,
    /// Whether dropping files or rows on it puts them inside it (a folder).
    pub drop_target: bool,
}

impl TreeRow {
    /// A selectable item row.
    #[must_use]
    pub fn item(
        key: impl Into<SharedString>,
        depth: usize,
        icon: IconName,
        cells: Vec<SharedString>,
    ) -> Self {
        Self {
            key: key.into(),
            depth,
            expandable: false,
            expanded: false,
            icon,
            cells,
            muted: false,
            selectable: true,
            drop_target: false,
        }
    }

    /// A line that says something about a folder ("Loading…", "Empty folder").
    #[must_use]
    pub fn note(key: impl Into<SharedString>, depth: usize, text: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            depth,
            expandable: false,
            expanded: false,
            icon: IconName::Idle,
            cells: vec![text.into()],
            muted: true,
            selectable: false,
            drop_target: false,
        }
    }

    /// Give the row a disclosure triangle in the `expanded` state, and make it
    /// a drop target.
    #[must_use]
    pub const fn folder(mut self, expanded: bool) -> Self {
        self.expandable = true;
        self.expanded = expanded;
        self.drop_target = true;
        self
    }

    /// Draw the row muted.
    #[must_use]
    pub const fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

/// What the rows being dragged inside a table carry.
#[derive(Clone, Debug)]
pub struct RowDrag {
    /// The dragged rows' keys.
    pub keys: Vec<SharedString>,
    /// The table they come from.
    pub table: EntityId,
}

/// Where a drag over the table would land if dropped now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DropHover {
    /// Onto this folder row.
    Row(SharedString),
    /// Onto the table as a whole (the folder it shows).
    Table,
}

/// What a [`TreeTable`] reports.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TreeTableEvent {
    /// The header of this column was clicked: sort by it (again: the other way).
    Sort(usize),
    /// This row's disclosure triangle was clicked.
    Toggle(SharedString),
    /// This row was double-clicked.
    Activate(SharedString),
    /// The selection changed.
    SelectionChanged,
    /// A right-click, on a row (now selected) or on the empty area (`None`).
    ContextMenu {
        /// The row, when the click was on one.
        key: Option<SharedString>,
        /// Where, in window coordinates.
        position: Point<Pixels>,
    },
    /// Rows of this table were dropped on the folder row `onto`.
    MoveRows {
        /// The dragged rows.
        keys: Vec<SharedString>,
        /// The folder row they were dropped on.
        onto: SharedString,
    },
    /// Files from the system were dropped, on a folder row or on the table.
    DropPaths {
        /// The dropped files and folders.
        paths: Vec<PathBuf>,
        /// The folder row, or `None` for the folder the table shows.
        onto: Option<SharedString>,
    },
}

/// A virtualized tree of rows under sortable column headers.
pub struct TreeTable {
    id: ElementId,
    label: SharedString,
    columns: Vec<TreeColumn>,
    sort: (usize, SortDirection),
    rows: Vec<TreeRow>,
    selected: BTreeSet<SharedString>,
    anchor: Option<SharedString>,
    cursor: Option<SharedString>,
    editing: Option<(SharedString, Entity<TextField>)>,
    drop_hover: Option<DropHover>,
    typed: String,
    typed_reset: Option<Task<()>>,
    theme: Theme,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl TreeTable {
    /// An empty table named `label` with `columns`, sorted by the first.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        columns: Vec<TreeColumn>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            columns,
            sort: (0, SortDirection::Ascending),
            rows: Vec::new(),
            selected: BTreeSet::new(),
            anchor: None,
            cursor: None,
            editing: None,
            drop_hover: None,
            typed: String::new(),
            typed_reset: None,
            theme,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Show `rows`. Selected rows that are still there stay selected.
    pub fn set_rows(&mut self, rows: Vec<TreeRow>, cx: &mut Context<Self>) {
        let keys: BTreeSet<_> = rows
            .iter()
            .filter(|row| row.selectable)
            .map(|row| row.key.clone())
            .collect();
        let before = self.selected.len();
        self.selected.retain(|key| keys.contains(key));
        if self.anchor.as_ref().is_some_and(|key| !keys.contains(key)) {
            self.anchor = None;
        }
        if self.cursor.as_ref().is_some_and(|key| !keys.contains(key)) {
            self.cursor = None;
        }
        self.rows = rows;
        if self.selected.len() != before {
            cx.emit(TreeTableEvent::SelectionChanged);
        }
        cx.notify();
    }

    /// The rows shown, in order.
    #[must_use]
    pub fn rows(&self) -> &[TreeRow] {
        &self.rows
    }

    /// Mark `column` as sorted `direction`.
    pub fn set_sort(&mut self, column: usize, direction: SortDirection, cx: &mut Context<Self>) {
        self.sort = (column, direction);
        cx.notify();
    }

    /// The sorted column and its direction.
    #[must_use]
    pub const fn sort(&self) -> (usize, SortDirection) {
        self.sort
    }

    /// The selected rows' keys, in row order.
    #[must_use]
    pub fn selection(&self) -> Vec<SharedString> {
        self.rows
            .iter()
            .filter(|row| self.selected.contains(&row.key))
            .map(|row| row.key.clone())
            .collect()
    }

    /// The row the keyboard is on.
    #[must_use]
    pub const fn cursor(&self) -> Option<&SharedString> {
        self.cursor.as_ref()
    }

    /// Where a drag over the table would land now.
    #[must_use]
    pub const fn drop_hover(&self) -> Option<&DropHover> {
        self.drop_hover.as_ref()
    }

    /// Select `key` alone and put the keyboard on it.
    pub fn select_only(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        if !self.is_selectable(key) {
            return;
        }
        self.selected = BTreeSet::from([key.clone()]);
        self.anchor = Some(key.clone());
        self.cursor = Some(key.clone());
        self.reveal(key);
        cx.emit(TreeTableEvent::SelectionChanged);
        cx.notify();
    }

    /// Select exactly `keys` (those that can be), the keyboard on the first.
    pub fn select_keys(&mut self, keys: &[SharedString], cx: &mut Context<Self>) {
        self.selected = keys
            .iter()
            .filter(|key| self.is_selectable(key))
            .cloned()
            .collect();
        self.anchor = keys.first().cloned();
        self.cursor = keys.first().cloned();
        cx.emit(TreeTableEvent::SelectionChanged);
        cx.notify();
    }

    /// Select every row that can be.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = self
            .rows
            .iter()
            .filter(|row| row.selectable)
            .map(|row| row.key.clone())
            .collect();
        cx.emit(TreeTableEvent::SelectionChanged);
        cx.notify();
    }

    /// Add `key` to the selection, or take it out.
    pub fn toggle_selected(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        if !self.is_selectable(key) {
            return;
        }
        if !self.selected.remove(key) {
            self.selected.insert(key.clone());
        }
        self.anchor = Some(key.clone());
        self.cursor = Some(key.clone());
        cx.emit(TreeTableEvent::SelectionChanged);
        cx.notify();
    }

    /// Select from the anchor to `key`.
    pub fn select_range(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        let Some(end) = self.index_of(key) else {
            return;
        };
        let start = self
            .anchor
            .as_ref()
            .and_then(|anchor| self.index_of(anchor))
            .unwrap_or(end);
        let (low, high) = (start.min(end), start.max(end));
        self.selected = self.rows[low..=high]
            .iter()
            .filter(|row| row.selectable)
            .map(|row| row.key.clone())
            .collect();
        self.cursor = Some(key.clone());
        self.reveal(key);
        cx.emit(TreeTableEvent::SelectionChanged);
        cx.notify();
    }

    /// Show a text field in place of `key`'s name, as for renaming it.
    pub fn begin_edit(
        &mut self,
        key: SharedString,
        field: Entity<TextField>,
        cx: &mut Context<Self>,
    ) {
        self.reveal(&key);
        self.editing = Some((key, field));
        cx.notify();
    }

    /// Show the name again.
    pub fn end_edit(&mut self, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            cx.notify();
        }
    }

    /// The row whose name is being edited.
    #[must_use]
    pub fn editing(&self) -> Option<&SharedString> {
        self.editing.as_ref().map(|(key, _)| key)
    }

    /// Restyle with `theme`.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    /// Move the keyboard `delta` rows (skipping state lines); with `extend`,
    /// the selection grows from the anchor.
    pub fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let selectable: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.selectable)
            .map(|(index, _)| index)
            .collect();
        let Some(&first) = selectable.first() else {
            return;
        };
        let current = self
            .cursor
            .as_ref()
            .and_then(|key| self.index_of(key))
            .and_then(|index| selectable.iter().position(|row| *row == index));
        let target = match current {
            None if delta < 0 => *selectable.last().unwrap_or(&first),
            None => first,
            Some(position) => {
                let last = selectable.len() - 1;
                let moved = position.saturating_add_signed(delta).min(last);
                selectable[moved]
            }
        };
        let key = self.rows[target].key.clone();
        if extend {
            if self.anchor.is_none() {
                self.anchor.clone_from(&self.cursor);
            }
            self.select_range(&key, cx);
        } else {
            self.select_only(&key, cx);
        }
    }

    /// Type `text` toward a name: the first row (from the keyboard's row on)
    /// whose name starts with what was typed in the last second is selected.
    pub fn type_select(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.typed.push_str(&text.to_lowercase());
        let typed = self.typed.clone();
        let start = self
            .cursor
            .as_ref()
            .and_then(|key| self.index_of(key))
            .unwrap_or(0);
        let found = (0..self.rows.len())
            .map(|offset| (start + offset) % self.rows.len())
            .find(|index| {
                let row = &self.rows[*index];
                row.selectable
                    && row
                        .cells
                        .first()
                        .is_some_and(|name| name.to_lowercase().starts_with(&typed))
            });
        if let Some(index) = found {
            let key = self.rows[index].key.clone();
            self.select_only(&key, cx);
        }
        self.typed_reset = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(TYPE_SELECT_PAUSE).await;
            let _ = this.update(cx, |this, _cx| this.typed.clear());
        }));
    }

    fn is_selectable(&self, key: &SharedString) -> bool {
        self.rows
            .iter()
            .any(|row| row.selectable && &row.key == key)
    }

    fn index_of(&self, key: &SharedString) -> Option<usize> {
        self.rows.iter().position(|row| &row.key == key)
    }

    fn reveal(&self, key: &SharedString) {
        if let Some(index) = self.index_of(key) {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let plain = !modifiers.platform && !modifiers.control && !modifiers.alt;
        if !plain {
            return;
        }
        let page = PAGE_ROWS;
        let shift = modifiers.shift;
        let delta = match event.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            "pageup" => -page,
            "pagedown" => page,
            "home" => isize::MIN / 2,
            "end" => isize::MAX / 2,
            _ => {
                if !shift
                    && let Some(typed) = event.keystroke.key_char.as_ref()
                    && typed.chars().all(|character| !character.is_control())
                    && !typed.is_empty()
                    && event.keystroke.key != "space"
                {
                    cx.stop_propagation();
                    self.type_select(typed, window, cx);
                }
                return;
            }
        };
        cx.stop_propagation();
        self.move_cursor(delta, shift, cx);
    }

    fn on_row_mouse_down(
        &mut self,
        key: &SharedString,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let modifiers = event.modifiers;
        if modifiers.shift {
            self.select_range(key, cx);
        } else if modifiers.platform || modifiers.control {
            self.toggle_selected(key, cx);
        } else if event.click_count >= 2 {
            self.select_only(key, cx);
            cx.emit(TreeTableEvent::Activate(key.clone()));
        } else if !self.selected.contains(key) {
            self.select_only(key, cx);
        } else {
            // A press on a selected row may start dragging the whole
            // selection; a click without a drag selects the row alone.
            self.cursor = Some(key.clone());
            self.anchor = Some(key.clone());
        }
    }

    fn on_row_right_click(
        &mut self,
        key: &SharedString,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        if !self.selected.contains(key) {
            self.select_only(key, cx);
        }
        cx.emit(TreeTableEvent::ContextMenu {
            key: Some(key.clone()),
            position: event.position,
        });
    }

    fn drag_keys(&self, key: &SharedString) -> Vec<SharedString> {
        if self.selected.contains(key) {
            self.selection()
        } else {
            vec![key.clone()]
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let pad = px(f32::from(theme.spacing.space_2));
        let (sorted, direction) = self.sort;
        let muted = gpui_color(colors.fg.muted);
        div()
            .id("tree-table-header")
            .role(Role::Row)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(px(f32::from(theme.size.menu_row.max(24))))
            .border_b_1()
            .border_color(gpui_color(colors.border.normal))
            .bg(gpui_color(colors.bg.panel_tint))
            .text_size(px(f32::from(theme.typography.caption)))
            .font_weight(FontWeight::SEMIBOLD)
            .children(self.columns.iter().enumerate().map(|(index, column)| {
                let arrow = (index == sorted).then(|| {
                    Icon::new(
                        match direction {
                            SortDirection::Ascending => IconName::ChevronUp,
                            SortDirection::Descending => IconName::ChevronDown,
                        },
                        px(12.),
                        muted,
                    )
                });
                let label = format!(
                    "{}{}",
                    column.name,
                    match (index == sorted, direction) {
                        (false, _) => "",
                        (true, SortDirection::Ascending) => ", sorted ascending",
                        (true, SortDirection::Descending) => ", sorted descending",
                    }
                );
                let cell = div()
                    .id(("tree-table-column", index))
                    .debug_selector(move || format!("tree-header-{index}"))
                    .role(Role::ColumnHeader)
                    .aria_label(label)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(f32::from(theme.spacing.space_1)))
                    .px(pad)
                    .h_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(|style| style.bg(gpui_color(colors.bg.hover)))
                    .on_click(cx.listener(move |_this, _event, _window, cx| {
                        cx.emit(TreeTableEvent::Sort(index));
                    }))
                    .child(column.name.clone())
                    .children(arrow);
                match column.width {
                    Some(width) => cell.w(width).flex_none(),
                    None => cell.flex_1().min_w_0(),
                }
                .into_any_element()
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_lines)] // One row: cells, selection, rename field, drag and drop.
    fn row_element(&self, index: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows[index];
        let theme = self.theme;
        let colors = theme.colors;
        let selected = self.selected.contains(&row.key);
        let hovered_drop = self.drop_hover == Some(DropHover::Row(row.key.clone()));
        let foreground = if selected && focused {
            colors.fg.on_selected
        } else if row.muted {
            colors.fg.muted
        } else {
            colors.fg.text
        };
        let background = match (selected, focused) {
            (true, true) => Some(colors.bg.selected),
            (true, false) => Some(colors.bg.selected_subtle),
            (false, _) => None,
        };
        let pad = px(f32::from(theme.spacing.space_2));
        let icon_size = px(14.);
        let key = row.key.clone();
        let disclosure: AnyElement = if row.expandable {
            let toggle_key = key.clone();
            div()
                .id(("tree-table-disclosure", index))
                .role(Role::Button)
                .aria_label(if row.expanded {
                    format!(
                        "Collapse {}",
                        row.cells.first().cloned().unwrap_or_default()
                    )
                } else {
                    format!("Expand {}", row.cells.first().cloned().unwrap_or_default())
                })
                .flex_none()
                .w(px(INDENT))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_this, _event: &MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        cx.emit(TreeTableEvent::Toggle(toggle_key.clone()));
                    }),
                )
                .child(Icon::new(
                    if row.expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    px(12.),
                    gpui_color(colors.fg.muted),
                ))
                .into_any_element()
        } else {
            div().flex_none().w(px(INDENT)).into_any_element()
        };
        let editor = self
            .editing
            .as_ref()
            .filter(|(editing, _)| editing == &row.key)
            .map(|(_, field)| field.clone());
        let name = row.cells.first().cloned().unwrap_or_default();
        let name_cell = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_1)))
            .pl(px(INDENT) * row.depth + pad)
            .pr(pad)
            .min_w_0()
            .overflow_hidden()
            .child(disclosure)
            .child(
                div()
                    .flex_none()
                    .child(Icon::new(row.icon, icon_size, gpui_color(foreground))),
            )
            .child(match editor {
                Some(field) => div().flex_1().min_w_0().child(field).into_any_element(),
                None => div()
                    .min_w_0()
                    .truncate()
                    .child(name.clone())
                    .into_any_element(),
            });
        let mut name_cell = Some(name_cell);
        let mut cells = Vec::with_capacity(self.columns.len());
        for (column_index, column) in self.columns.iter().enumerate() {
            let cell = if let Some(name_cell) = name_cell.take() {
                name_cell.into_any_element()
            } else {
                div()
                    .px(pad)
                    .truncate()
                    .text_color(gpui_color(if selected && focused {
                        colors.fg.on_selected
                    } else {
                        colors.fg.muted
                    }))
                    .child(row.cells.get(column_index).cloned().unwrap_or_default())
                    .into_any_element()
            };
            let holder = div().h_full().flex().items_center().overflow_hidden();
            cells.push(
                match column.width {
                    Some(width) => holder.w(width).flex_none(),
                    None => holder.flex_1().min_w_0(),
                }
                .child(cell)
                .into_any_element(),
            );
        }
        let selector_key = key.clone();
        let element = div()
            .id(("tree-table-row", index))
            .debug_selector(move || format!("tree-row-{selector_key}"))
            .role(Role::Row)
            .aria_label(name.clone())
            .aria_level(row.depth + 1)
            .when(row.selectable, |element| element.aria_selected(selected))
            .when(row.expandable, |element| {
                element.aria_expanded(row.expanded)
            })
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .h(self.row_height())
            .text_color(gpui_color(foreground))
            .when_some(background, |element, background| {
                element.bg(gpui_color(background))
            })
            .children(cells)
            .children(hovered_drop.then(|| drop_zone(theme).inset_0()));
        if !row.selectable {
            return element.into_any_element();
        }
        let (down_key, right_key, drag_label) = (key.clone(), key.clone(), self.drag_keys(&key));
        let preview = match drag_label.as_slice() {
            [_] => name.to_string(),
            many => format!("{} items", many.len()),
        };
        let drag = RowDrag {
            keys: drag_label,
            table: cx.entity_id(),
        };
        let element = element
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.on_row_mouse_down(&down_key, event, window, cx);
                }),
            )
            .on_click(cx.listener({
                let key = key.clone();
                move |this, event: &gpui::ClickEvent, _window, cx| {
                    let modifiers = event.modifiers();
                    if !modifiers.shift
                        && !modifiers.platform
                        && !modifiers.control
                        && event.click_count() == 1
                    {
                        this.select_only(&key, cx);
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_row_right_click(&right_key, event, window, cx);
                }),
            )
            .on_drag(drag, move |_drag, _offset, _window, cx| {
                cx.new(|_| DragPreview::new(preview.clone(), theme))
            });
        if !row.drop_target {
            return element.into_any_element();
        }
        let (move_key, paths_key, hover_key, hover_paths_key) =
            (key.clone(), key.clone(), key.clone(), key);
        element
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<RowDrag>, _window, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.set_drop_hover(Some(DropHover::Row(hover_key.clone())), cx);
                    }
                }),
            )
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<ExternalPaths>, _window, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.set_drop_hover(Some(DropHover::Row(hover_paths_key.clone())), cx);
                    }
                },
            ))
            .on_drop(cx.listener(move |this, drag: &RowDrag, _window, cx| {
                this.set_drop_hover(None, cx);
                if drag.table == cx.entity_id() && !drag.keys.contains(&move_key) {
                    cx.emit(TreeTableEvent::MoveRows {
                        keys: drag.keys.clone(),
                        onto: move_key.clone(),
                    });
                }
            }))
            .on_drop(
                cx.listener(move |this, paths: &ExternalPaths, _window, cx| {
                    this.set_drop_hover(None, cx);
                    cx.emit(TreeTableEvent::DropPaths {
                        paths: paths.paths().to_vec(),
                        onto: Some(paths_key.clone()),
                    });
                }),
            )
            .into_any_element()
    }

    fn set_drop_hover(&mut self, hover: Option<DropHover>, cx: &mut Context<Self>) {
        if self.drop_hover != hover {
            self.drop_hover = hover;
            cx.notify();
        }
    }

    fn row_height(&self) -> Pixels {
        px(f32::from(self.theme.size.menu_row.max(24)))
    }
}

impl EventEmitter<TreeTableEvent> for TreeTable {}

impl Focusable for TreeTable {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TreeTable {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() && self.drop_hover.is_some() {
            self.drop_hover = None;
        }
        let theme = self.theme;
        let colors = theme.colors;
        let header = self.header(cx);
        let count = self.rows.len();
        let list = uniform_list(
            "tree-table-rows",
            count,
            cx.processor(move |this, range: Range<usize>, window, cx| {
                let focused = this.focus.contains_focused(window, cx);
                range
                    .map(|index| this.row_element(index, focused, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let whole_table = self.drop_hover == Some(DropHover::Table);
        div()
            .id(self.id.clone())
            .role(Role::TreeGrid)
            .aria_label(self.label.clone())
            .aria_row_count(count)
            .aria_column_count(self.columns.len())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(gpui_color(colors.bg.content))
            .text_color(gpui_color(colors.fg.text))
            .text_size(px(f32::from(theme.typography.body)))
            .child(header)
            .child(
                div()
                    .id("tree-table-body")
                    .debug_selector(|| "tree-table-body".to_owned())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            // The table's own menu; not the window's Edit menu.
                            cx.stop_propagation();
                            window.focus(&this.focus, cx);
                            cx.emit(TreeTableEvent::ContextMenu {
                                key: None,
                                position: event.position,
                            });
                        }),
                    )
                    .on_drag_move(cx.listener(
                        // Runs before the rows' listeners, which may name a folder.
                        |this, event: &DragMoveEvent<ExternalPaths>, _window, cx| {
                            let hover = event
                                .bounds
                                .contains(&event.event.position)
                                .then_some(DropHover::Table);
                            this.set_drop_hover(hover, cx);
                        },
                    ))
                    .on_drag_move(cx.listener(
                        // The body's listener runs before its rows': it clears
                        // the mark, and a folder row under the pointer sets it.
                        |this, _event: &DragMoveEvent<RowDrag>, _window, cx| {
                            this.set_drop_hover(None, cx);
                        },
                    ))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                        this.set_drop_hover(None, cx);
                        cx.emit(TreeTableEvent::DropPaths {
                            paths: paths.paths().to_vec(),
                            onto: None,
                        });
                    }))
                    .on_drop(cx.listener(|this, _drag: &RowDrag, _window, cx| {
                        this.set_drop_hover(None, cx);
                    }))
                    .child(list)
                    .children(whole_table.then(|| drop_zone(theme).inset_0())),
            )
    }
}
