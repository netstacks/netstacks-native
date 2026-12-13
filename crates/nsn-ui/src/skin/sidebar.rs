//! Data-driven accessible sidebar tree.
//!
//! Every row has the same leading slot, so names line up across sections: a
//! folder's disclosure chevron, a session's state icon, or a fixed icon such
//! as a credential's key. The tree filters as you type, selects many rows,
//! renames in place and takes drags; what a row means is the owner's business,
//! so the tree reports gestures as [`SidebarEvent`]s and never changes the data.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, DragMoveEvent, ElementId, Empty, Entity, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, Pixels, Point,
    Render, Role, SharedString, Subscription, Task, Window, div, prelude::*, px,
};

use super::actions::SIDEBAR_CONTEXT;
use super::{ChromeAction, TabConnectionState};
use crate::tokens::{Skin, Theme};
use crate::widgets::icon::icon_size;
use crate::widgets::{
    Button, ButtonVariant, DragPreview, Icon, IconName, TextField, TextFieldEvent, Tooltip,
    drop_line, drop_zone, gpui_color, inset_focus_ring,
};

/// How long a drag rests on a collapsed folder before the folder opens.
const AUTO_EXPAND: Duration = Duration::from_millis(500);

/// The side of a button on a row or a heading.
const SMALL_BUTTON: f32 = 22.;

/// What a row shows in its leading slot, before its name.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum RowMark {
    /// Nothing, or the disclosure chevron when the row has children.
    #[default]
    None,
    /// The connection state of the saved session this key names: its state
    /// icon while a tab has it open, the idle dot otherwise.
    Session(SharedString),
    /// A saved session with an out-of-band console: the console icon, still
    /// reflecting the connection state, with the terminal server as tooltip.
    Console(SharedString),
    /// A fixed icon, such as a credential profile's key.
    Icon(IconName),
}

/// What a row stands for, as far as the tree treats it differently.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RowKind {
    /// Any other row: a credential profile.
    #[default]
    Other,
    /// A folder of the session tree.
    Folder,
    /// A saved session or a recent connection.
    Session,
    /// A document in a folder, such as a topology file: it is renamed,
    /// dragged and opened, and has no Connect button or star.
    Document,
}

/// A button a section's heading carries, at its right end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SectionTool {
    /// The action the button runs, reported as [`SidebarEvent::Chrome`].
    pub action: ChromeAction,
    /// Its icon.
    pub icon: IconName,
    /// Whether the button shows as switched on (a sort that is not the default).
    pub on: bool,
}

/// One section of related sidebar rows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SidebarSection {
    /// Stable section identifier.
    pub id: SharedString,
    /// Visible and accessible section name.
    pub title: SharedString,
    /// Top-level rows in this section.
    pub rows: Vec<SidebarRow>,
    /// Whether the search filters this section; the others are hidden while it is used.
    pub searchable: bool,
    /// Buttons at the right end of the heading.
    pub tools: Vec<SectionTool>,
    /// Whether a click on the heading hides and shows the rows, as the
    /// sections of Finder's sidebar do.
    pub collapsible: bool,
    /// Whether the heading and its tools show while the section has no rows,
    /// so the first row can be made from them.
    pub keep_empty: bool,
}

impl SidebarSection {
    /// Create a section from data supplied by a session or controller source.
    #[must_use]
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        rows: Vec<SidebarRow>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            rows,
            searchable: false,
            tools: Vec::new(),
            collapsible: false,
            keep_empty: false,
        }
    }

    /// Show the heading and its tools even while the section has no rows.
    #[must_use]
    pub const fn keep_empty(mut self) -> Self {
        self.keep_empty = true;
        self
    }

    /// Let a click on the heading hide and show the section's rows.
    #[must_use]
    pub const fn collapsible(mut self) -> Self {
        self.collapsible = true;
        self
    }

    /// Let the search field filter this section.
    #[must_use]
    pub const fn searchable(mut self) -> Self {
        self.searchable = true;
        self
    }

    /// Put buttons at the right end of the heading.
    #[must_use]
    pub fn with_tools(mut self, tools: Vec<SectionTool>) -> Self {
        self.tools = tools;
        self
    }
}

/// One sidebar tree row and its optional descendants.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SidebarRow {
    /// Stable row identifier used for selection and disclosure.
    pub id: SharedString,
    /// Visible and accessible row name.
    pub label: SharedString,
    /// Child rows revealed while expanded.
    pub children: Vec<SidebarRow>,
    /// What the leading slot shows.
    pub mark: RowMark,
    /// What the row stands for.
    pub kind: RowKind,
    /// The host and port, shown on hover and matched by the search.
    pub detail: Option<SharedString>,
    /// Whether the session is starred; a star appears on the row when it is set.
    pub favorite: Option<bool>,
    /// Whether hovering shows a button that removes the row from its list.
    pub removable: bool,
    /// Whether the row can be dragged, and dropped on.
    pub draggable: bool,
    /// When the row's connection was last made (Unix seconds); the row says
    /// how long ago at its end ("2h ago"), as Quick connect's list does.
    pub connected_at: Option<i64>,
    expanded: bool,
}

impl SidebarRow {
    /// Create a collapsed leaf row.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            children: Vec::new(),
            mark: RowMark::None,
            kind: RowKind::Other,
            detail: None,
            favorite: None,
            removable: false,
            draggable: false,
            connected_at: None,
            expanded: false,
        }
    }

    /// Choose what the leading slot shows.
    #[must_use]
    pub fn with_mark(mut self, mark: RowMark) -> Self {
        self.mark = mark;
        self
    }

    /// Add descendants, making this a disclosure row.
    #[must_use]
    pub fn with_children(mut self, children: Vec<SidebarRow>) -> Self {
        self.children = children;
        self
    }

    /// Set the initial disclosure state.
    #[must_use]
    pub const fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Make the row a folder: it counts its children and takes drops.
    #[must_use]
    pub const fn folder(mut self) -> Self {
        self.kind = RowKind::Folder;
        self.draggable = true;
        self
    }

    /// Make the row a saved session, with its host and port and whether it is
    /// starred. A session row has a Connect button and a star on hover.
    #[must_use]
    pub fn session(mut self, detail: Option<SharedString>, favorite: bool) -> Self {
        self.kind = RowKind::Session;
        self.detail = detail;
        self.favorite = Some(favorite);
        self
    }

    /// Make the row a document of a folder (a topology file), which can be
    /// renamed, dragged and opened.
    #[must_use]
    pub const fn document(mut self) -> Self {
        self.kind = RowKind::Document;
        self.draggable = true;
        self
    }

    /// Let the row be dragged and dropped on.
    #[must_use]
    pub const fn draggable(mut self) -> Self {
        self.draggable = true;
        self
    }

    /// Show a button on hover that removes the row from its list.
    #[must_use]
    pub const fn removable(mut self) -> Self {
        self.removable = true;
        self
    }

    /// Say at the row's end how long ago its connection was made, at `at`
    /// (Unix seconds; 0 is unknown and shows nothing).
    #[must_use]
    pub const fn connected_at(mut self, at: i64) -> Self {
        self.connected_at = if at > 0 { Some(at) } else { None };
        self
    }

    /// What assistive technology reads after the name: the host and port,
    /// or how long ago the connection was made.
    #[must_use]
    pub fn description(&self) -> Option<SharedString> {
        self.detail.clone().or_else(|| {
            self.connected_at
                .and_then(|at| crate::ago::ago(crate::ago::unix_now(), at))
                .map(|ago| SharedString::from(format!("connected {ago}")))
        })
    }

    /// Whether this row has descendants.
    #[must_use]
    pub fn is_disclosure(&self) -> bool {
        !self.children.is_empty()
    }
}

/// The button of a row that was clicked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowButton {
    /// Connect, without changing the selection.
    Connect,
    /// Star the session, or take the star off.
    Favorite,
    /// Remove the row from its list.
    Remove,
}

/// Where a dragged selection lands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DropTarget {
    /// Just before this row, among its siblings.
    Before(String),
    /// Just after this row, among its siblings.
    After(String),
    /// Inside this folder, at its end.
    Into(String),
    /// At the top level, at its end.
    Root,
}

/// What a drag from the sidebar carries: the rows that move and the name the
/// preview shows. The terminal area accepts it too, to open the sessions.
#[derive(Clone, Debug)]
pub struct SidebarDrag {
    /// The rows being dragged, in the order the tree shows them.
    pub ids: Vec<SharedString>,
    /// The name on the preview chip.
    pub label: SharedString,
}

/// Events produced by sidebar interaction.
#[derive(Clone, Debug, PartialEq)]
pub enum SidebarEvent {
    /// The selection changed, or was emptied.
    SelectionChanged,
    /// A disclosure row was expanded or collapsed.
    Expanded {
        /// Changed row identifier.
        id: String,
        /// New disclosure state.
        expanded: bool,
    },
    /// Enter or a double-click chose a row that has no descendants.
    Activated(String),
    /// Delete or Backspace was pressed on the selected row.
    DeleteRequested(String),
    /// A right-click: on a row, or on the empty area when `id` is none.
    ContextMenu {
        /// The row, if any.
        id: Option<String>,
        /// Where the pointer was.
        position: Point<Pixels>,
    },
    /// A button of a section heading was pressed.
    Chrome(ChromeAction),
    /// A hover button of a row was pressed.
    RowButton {
        /// The row.
        id: String,
        /// The button.
        button: RowButton,
    },
    /// An inline rename was committed with a changed name.
    Renamed {
        /// The row.
        id: String,
        /// The new name, trimmed and not empty.
        name: String,
    },
    /// Rows were dropped on a place of the tree.
    Moved {
        /// The rows that moved, in the order the tree shows them.
        ids: Vec<String>,
        /// Where they landed.
        target: DropTarget,
    },
}

/// Accessibility projection for one visible tree row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SidebarRowAccessibility {
    /// Stable row identifier.
    pub id: SharedString,
    /// Always [`Role::TreeItem`].
    pub role: Role,
    /// Accessible row name.
    pub label: SharedString,
    /// One-based tree depth.
    pub level: usize,
    /// Whether this row is selected.
    pub selected: bool,
    /// Expanded state for disclosure rows, absent for leaves.
    pub expanded: Option<bool>,
    /// One-based position among visible siblings.
    pub position_in_set: usize,
    /// Number of visible siblings.
    pub size_of_set: usize,
    /// The icon in the leading slot, if any.
    pub icon: Option<IconName>,
    /// The connection state of a session row with an open tab.
    pub state: Option<TabConnectionState>,
    /// The host and port, read after the name.
    pub description: Option<SharedString>,
    /// Whether a session is starred.
    pub favorite: Option<bool>,
    /// The hover buttons the row has, by accessible name.
    pub buttons: Vec<SharedString>,
}

/// Accessibility projection for the whole sidebar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SidebarAccessibility {
    /// False when no source supplied any rows.
    pub visible: bool,
    /// Always [`Role::Tree`].
    pub role: Role,
    /// Accessible tree name.
    pub label: SharedString,
    /// Always true: many rows can be selected. GPUI has no attribute for it at
    /// the pinned revision, so each row's `selected` state carries it.
    pub multiselectable: bool,
    /// Visible rows after disclosure filtering.
    pub rows: Vec<SidebarRowAccessibility>,
    /// The text of the search field.
    pub query: String,
    /// What the footer says while a search is active.
    pub footer: Option<SharedString>,
}

#[derive(Clone)]
struct VisibleRow {
    row: SidebarRow,
    level: usize,
    selected: bool,
    cursor: bool,
    expanded: Option<bool>,
    position_in_set: usize,
    size_of_set: usize,
    count: Option<usize>,
}

impl VisibleRow {
    /// The icon of the leading slot and the state it shows, for `states`.
    fn icon(
        &self,
        states: &BTreeMap<SharedString, TabConnectionState>,
    ) -> (Option<IconName>, Option<TabConnectionState>) {
        match (&self.row.mark, self.expanded) {
            (_, Some(true)) => (Some(IconName::ChevronDown), None),
            (_, Some(false)) => (Some(IconName::ChevronRight), None),
            (RowMark::Session(key), None) => {
                let state = states.get(key).copied();
                (
                    Some(state.map_or(IconName::Idle, TabConnectionState::icon)),
                    state,
                )
            }
            (RowMark::Console(key), None) => {
                let state = states.get(key).copied();
                (Some(IconName::Terminal), state)
            }
            (RowMark::Icon(icon), None) => (Some(*icon), None),
            (RowMark::None, None) => (None, None),
        }
    }

    /// The accessible names of the buttons that appear on hover.
    fn button_names(&self) -> Vec<SharedString> {
        let label = &self.row.label;
        let mut names = Vec::new();
        if self.row.kind == RowKind::Session {
            names.push(SharedString::from(format!("Connect {label}")));
        }
        if let Some(favorite) = self.row.favorite {
            names.push(SharedString::from(if favorite {
                format!("Remove {label} from Favorites")
            } else {
                format!("Add {label} to Favorites")
            }));
        }
        if self.row.removable {
            names.push(SharedString::from(format!("Remove {label} from Recent")));
        }
        names
    }

    fn accessibility(
        &self,
        states: &BTreeMap<SharedString, TabConnectionState>,
    ) -> SidebarRowAccessibility {
        let (icon, state) = self.icon(states);
        SidebarRowAccessibility {
            id: self.row.id.clone(),
            role: Role::TreeItem,
            label: self.row.label.clone(),
            level: self.level,
            selected: self.selected,
            expanded: self.expanded,
            position_in_set: self.position_in_set,
            size_of_set: self.size_of_set,
            icon,
            state,
            description: self.row.description(),
            favorite: self.row.favorite,
            buttons: self.button_names(),
        }
    }
}

/// How a click changes the selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Select {
    /// Only this row.
    Only,
    /// Add the row, or take it out when it is in (Cmd or Ctrl).
    Toggle,
    /// Every row from the anchor to this one (Shift).
    Range,
}

/// The tree's idea of where a drag would land.
#[derive(Clone, Debug, Eq, PartialEq)]
struct DropMark {
    target: DropTarget,
}

/// The inline rename of one row.
struct Renaming {
    id: SharedString,
    /// The name the row had, so an unchanged name renames nothing.
    label: SharedString,
    field: Entity<TextField>,
    _subscriptions: [Subscription; 2],
}

/// A selectable, collapsible tree that disappears when every source is empty.
pub struct Sidebar {
    skin: Skin,
    theme: Theme,
    sections: Vec<SidebarSection>,
    selection: BTreeSet<SharedString>,
    cursor: Option<SharedString>,
    anchor: Option<SharedString>,
    /// The connection state of each saved session that has a tab open.
    states: BTreeMap<SharedString, TabConnectionState>,
    focus: FocusHandle,
    search: Entity<TextField>,
    query: String,
    /// Whether dropping between rows orders them (the manual sort order).
    reorder: bool,
    renaming: Option<Renaming>,
    /// How hostnames in session names are shortened, for display only.
    names: nsn_term::hostname::HostnameStrip,
    /// The collapsible sections whose rows are hidden, by id. A search shows
    /// them all the same.
    collapsed: BTreeSet<SharedString>,
    drop: Option<DropMark>,
    expand_timer: Option<Task<()>>,
    _search_subscription: Subscription,
}

impl Sidebar {
    /// Create a sidebar from source-owned sections and rows.
    #[must_use]
    pub fn new(
        skin: Skin,
        sections: Vec<SidebarSection>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|field_cx| {
            TextField::new(
                "sidebar-search",
                "Search sessions",
                "Search sessions",
                theme,
                field_cx,
            )
            .with_search()
        });
        let subscription = cx.subscribe(&search, |this, _field, event: &TextFieldEvent, cx| {
            this.on_search_event(*event, cx);
        });
        Self {
            skin,
            theme,
            sections,
            selection: BTreeSet::new(),
            cursor: None,
            anchor: None,
            states: BTreeMap::new(),
            focus: cx.focus_handle().tab_stop(true),
            search,
            query: String::new(),
            reorder: true,
            renaming: None,
            names: nsn_term::hostname::HostnameStrip::default(),
            collapsed: BTreeSet::new(),
            drop: None,
            expand_timer: None,
            _search_subscription: subscription,
        }
    }
    /// Shorten the hostnames in session names with `names`; the names kept are not changed.
    pub fn set_hostname_strip(
        &mut self,
        names: nsn_term::hostname::HostnameStrip,
        cx: &mut Context<Self>,
    ) {
        self.names = names;
        cx.notify();
    }

    /// The label a row shows: a session's name with its hostname shortened.
    fn shown_label(&self, row: &SidebarRow) -> SharedString {
        if row.kind == RowKind::Session {
            SharedString::from(self.names.apply(&row.label))
        } else {
            row.label.clone()
        }
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.search
            .update(cx, |field, cx| field.set_theme(theme, cx));
        if let Some(renaming) = &self.renaming {
            renaming
                .field
                .update(cx, |field, cx| field.set_theme(theme, cx));
        }
        cx.notify();
    }

    /// Show these connection states on the session rows whose mark names them.
    pub fn set_states(
        &mut self,
        states: BTreeMap<SharedString, TabConnectionState>,
        cx: &mut Context<Self>,
    ) {
        if self.states != states {
            self.states = states;
            cx.notify();
        }
    }

    /// Whether dropping between rows places the dragged rows there; when it
    /// does not (the sessions are sorted by name or use), only folders and the
    /// top level take drops.
    pub fn set_reorder(&mut self, reorder: bool, cx: &mut Context<Self>) {
        if self.reorder != reorder {
            self.reorder = reorder;
            cx.notify();
        }
    }

    /// Replace all source rows and drop the selection of rows that no longer exist.
    pub fn set_sections(&mut self, sections: Vec<SidebarSection>, cx: &mut Context<Self>) {
        self.sections = sections;
        // The search covers the topology library when the sidebar shows it.
        let placeholder = if self.sections.iter().any(|section| section.keep_empty) {
            "Search"
        } else {
            "Search sessions"
        };
        self.search.update(cx, |search, search_cx| {
            search.set_placeholder(placeholder, search_cx);
        });
        let known = self
            .all_rows()
            .into_iter()
            .map(|row| row.id)
            .collect::<BTreeSet<_>>();
        self.selection.retain(|id| known.contains(id));
        if self.cursor.as_ref().is_some_and(|id| !known.contains(id)) {
            self.cursor = self.selection.iter().next().cloned();
        }
        if self.anchor.as_ref().is_some_and(|id| !known.contains(id)) {
            self.anchor = self.cursor.clone();
        }
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| !known.contains(&renaming.id))
        {
            self.renaming = None;
        }
        cx.notify();
    }

    /// Whether any section contains at least one row.
    #[must_use]
    pub fn has_rows(&self) -> bool {
        self.sections.iter().any(|section| !section.rows.is_empty())
    }

    /// Whether any section other than `section` contains a row.
    #[must_use]
    pub fn has_rows_outside(&self, section: &str) -> bool {
        self.sections
            .iter()
            .any(|other| other.id != section && !other.rows.is_empty())
    }

    /// The row with the keyboard cursor: the last one selected or moved to.
    #[must_use]
    pub fn selected(&self) -> Option<&SharedString> {
        self.cursor.as_ref()
    }

    /// Every selected row, in the order the tree shows them.
    #[must_use]
    pub fn selection(&self) -> Vec<SharedString> {
        self.visible_rows()
            .into_iter()
            .filter(|row| row.selected)
            .map(|row| row.row.id)
            .collect()
    }

    /// Select only this visible row.
    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select_with(id, Select::Only, cx);
    }

    /// Add this visible row to the selection, or take it out when it is in.
    pub fn toggle_selected(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select_with(id, Select::Toggle, cx);
    }

    /// Select every visible row from the anchor to this one.
    pub fn select_range(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select_with(id, Select::Range, cx);
    }

    /// Select no row.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_empty() && self.cursor.is_none() {
            return;
        }
        self.selection.clear();
        self.cursor = None;
        self.anchor = None;
        cx.emit(SidebarEvent::SelectionChanged);
        cx.notify();
    }

    fn select_with(&mut self, id: &str, how: Select, cx: &mut Context<Self>) {
        let rows = self.visible_rows();
        let Some(index) = rows.iter().position(|row| row.row.id.as_str() == id) else {
            return;
        };
        let id = rows[index].row.id.clone();
        let before = (self.selection.clone(), self.cursor.clone());
        match how {
            Select::Only => {
                self.selection = BTreeSet::from([id.clone()]);
                self.anchor = Some(id.clone());
            }
            Select::Toggle => {
                if !self.selection.remove(&id) {
                    self.selection.insert(id.clone());
                }
                self.anchor = Some(id.clone());
            }
            Select::Range => {
                let from = self
                    .anchor
                    .as_ref()
                    .and_then(|anchor| rows.iter().position(|row| &row.row.id == anchor))
                    .unwrap_or(index);
                let (low, high) = (from.min(index), from.max(index));
                self.selection = rows[low..=high]
                    .iter()
                    .map(|row| row.row.id.clone())
                    .collect();
            }
        }
        self.cursor = Some(id);
        if before != (self.selection.clone(), self.cursor.clone()) {
            cx.emit(SidebarEvent::SelectionChanged);
            cx.notify();
        }
    }

    /// Toggle a visible disclosure row.
    pub fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.searching() {
            return;
        }
        let mut expanded = None;
        for section in &mut self.sections {
            if let Some(changed) = toggle_rows(&mut section.rows, id) {
                expanded = Some(changed);
                break;
            }
        }
        if let Some(expanded) = expanded {
            cx.emit(SidebarEvent::Expanded {
                id: id.to_owned(),
                expanded,
            });
            cx.notify();
        }
    }

    /// Open every folder, or close every one.
    pub fn set_all_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if expanded && !self.collapsed.is_empty() {
            // Expanding everything shows the hidden sections too, so the
            // keyboard has a way back to them.
            self.collapsed.clear();
            cx.notify();
        }
        let mut changed = Vec::new();
        for section in &mut self.sections {
            set_expanded(&mut section.rows, expanded, &mut changed);
        }
        if changed.is_empty() {
            return;
        }
        for id in changed {
            cx.emit(SidebarEvent::Expanded {
                id: id.to_string(),
                expanded,
            });
        }
        cx.notify();
    }

    /// Project current roles, names, selection, and disclosure state.
    #[must_use]
    pub fn accessibility(&self) -> SidebarAccessibility {
        SidebarAccessibility {
            visible: self.has_rows(),
            role: Role::Tree,
            label: SharedString::new_static("Navigation"),
            multiselectable: true,
            rows: self
                .visible_rows()
                .iter()
                .map(|row| row.accessibility(&self.states))
                .collect(),
            query: self.query.clone(),
            footer: self.footer(),
        }
    }

    /// The search field, for tests and tools.
    #[must_use]
    pub fn search_field(&self) -> Entity<TextField> {
        self.search.clone()
    }

    /// The text of the search field.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether a search filters the tree.
    #[must_use]
    pub fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// How many sessions the search found; none while no search is active.
    #[must_use]
    pub fn result_count(&self) -> Option<usize> {
        if !self.searching() {
            return None;
        }
        let query = self.needle();
        Some(
            self.sections
                .iter()
                .filter(|section| section.searchable)
                .map(|section| count_sessions(&filter_rows(&section.rows, &query)))
                .sum(),
        )
    }

    fn footer(&self) -> Option<SharedString> {
        self.result_count().map(|count| match count {
            0 => SharedString::from(format!("No sessions match “{}”", self.query.trim())),
            1 => SharedString::new_static("1 session found"),
            many => SharedString::from(format!("{many} sessions found")),
        })
    }

    fn needle(&self) -> String {
        self.query.trim().to_lowercase()
    }

    /// The row being renamed, if any.
    #[must_use]
    pub fn renaming(&self) -> Option<&SharedString> {
        self.renaming.as_ref().map(|renaming| &renaming.id)
    }

    /// The inline rename field, while a row is being renamed.
    #[must_use]
    pub fn rename_field(&self) -> Option<Entity<TextField>> {
        self.renaming
            .as_ref()
            .map(|renaming| renaming.field.clone())
    }

    /// Replace the name of a visible session or folder row with a text field
    /// holding it, selected. Enter commits and Escape cancels; leaving the
    /// field (a click elsewhere) commits too, as Finder and Nautilus do.
    pub fn begin_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self
            .visible_rows()
            .into_iter()
            .find(|row| row.row.id.as_str() == id && row.row.kind != RowKind::Other)
        else {
            return;
        };
        let theme = self.theme;
        let label = row.row.label.clone();
        let field = cx.new(|field_cx| {
            let mut field = TextField::new(
                "sidebar-rename",
                format!("Rename {label}"),
                "Name",
                theme,
                field_cx,
            );
            field.set_text(&label, field_cx);
            field.select_all(field_cx);
            field
        });
        let edits = cx.subscribe_in(
            &field,
            window,
            |this, _field, event: &TextFieldEvent, window, cx| match event {
                TextFieldEvent::Submit => this.commit_rename(true, window, cx),
                TextFieldEvent::Cancelled => this.end_rename(window, cx),
                TextFieldEvent::Changed | TextFieldEvent::SubmitBackward => {}
            },
        );
        let focus = field.read(cx).focus_handle(cx);
        let blur = cx.on_blur(&focus, window, |this, window, cx| {
            this.commit_rename(false, window, cx);
        });
        self.renaming = Some(Renaming {
            id: row.row.id,
            label,
            field,
            _subscriptions: [edits, blur],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Finish the inline rename and ask for the new name when it is a
    /// change. The tree takes the keyboard back after Enter (`refocus`); after
    /// a blur the keyboard stays where it went.
    fn commit_rename(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        let name = renaming.field.read(cx).text().trim().to_owned();
        if refocus {
            window.focus(&self.focus, cx);
        }
        cx.notify();
        if !name.is_empty() && name != renaming.label.as_str() {
            cx.emit(SidebarEvent::Renamed {
                id: renaming.id.to_string(),
                name,
            });
        }
    }

    fn end_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn on_search_event(&mut self, event: TextFieldEvent, cx: &mut Context<Self>) {
        match event {
            TextFieldEvent::Changed => {
                self.query = self.search.read(cx).text().to_owned();
                self.keep_visible_selection(cx);
                cx.notify();
            }
            TextFieldEvent::Cancelled => {
                if self.query.is_empty() {
                    return;
                }
                self.search.update(cx, TextField::clear);
            }
            TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {}
        }
    }

    /// Forget the selection of rows that are no longer shown (a search hid
    /// them, or their section was collapsed).
    fn keep_visible_selection(&mut self, cx: &mut Context<Self>) {
        let visible = self
            .visible_rows()
            .into_iter()
            .map(|row| row.row.id)
            .collect::<BTreeSet<_>>();
        let before = self.selection.len();
        self.selection.retain(|id| visible.contains(id));
        if self.cursor.as_ref().is_some_and(|id| !visible.contains(id)) {
            self.cursor = self.selection.iter().next().cloned();
        }
        if self.selection.len() != before {
            cx.emit(SidebarEvent::SelectionChanged);
        }
    }

    /// Whether `section`'s rows are hidden behind its heading.
    fn is_collapsed(&self, section: &SidebarSection) -> bool {
        section.collapsible && self.collapsed.contains(&section.id)
    }

    /// Whether the section with id `section` is collapsed.
    #[must_use]
    pub fn section_collapsed(&self, section: &str) -> bool {
        self.collapsed.contains(section)
    }

    /// Hide the rows of the collapsible section `section`, or show them again.
    pub fn toggle_section(&mut self, section: &str, cx: &mut Context<Self>) {
        if !self
            .sections
            .iter()
            .any(|candidate| candidate.collapsible && candidate.id.as_str() == section)
        {
            return;
        }
        let id = SharedString::from(section.to_owned());
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
        self.keep_visible_selection(cx);
        cx.notify();
    }

    /// Every row of every section, expanded or not, in tree order.
    fn all_rows(&self) -> Vec<SidebarRow> {
        fn walk(rows: &[SidebarRow], output: &mut Vec<SidebarRow>) {
            for row in rows {
                output.push(row.clone());
                walk(&row.children, output);
            }
        }
        let mut output = Vec::new();
        for section in &self.sections {
            walk(&section.rows, &mut output);
        }
        output
    }

    /// The sections that show rows now, each with its visible rows.
    fn shown(&self) -> Vec<(usize, Vec<VisibleRow>)> {
        let query = self.needle();
        let mut shown = Vec::new();
        for (index, section) in self.sections.iter().enumerate() {
            if !query.is_empty() && !section.searchable {
                continue;
            }
            if section.rows.is_empty() {
                if section.keep_empty && query.is_empty() {
                    shown.push((index, Vec::new()));
                }
                continue;
            }
            if query.is_empty() && self.is_collapsed(section) {
                // The heading stays, so a click shows the rows again.
                shown.push((index, Vec::new()));
                continue;
            }
            let mut visible = Vec::new();
            if query.is_empty() {
                self.flatten(&section.rows, 1, &mut visible);
            } else {
                let rows = filter_rows(&section.rows, &query);
                self.flatten(&rows, 1, &mut visible);
            }
            if !visible.is_empty() {
                shown.push((index, visible));
            }
        }
        shown
    }

    fn visible_rows(&self) -> Vec<VisibleRow> {
        self.shown()
            .into_iter()
            .flat_map(|(_, rows)| rows)
            .collect()
    }

    fn flatten(&self, rows: &[SidebarRow], level: usize, output: &mut Vec<VisibleRow>) {
        let size_of_set = rows.len();
        for (index, row) in rows.iter().enumerate() {
            output.push(VisibleRow {
                row: row.clone(),
                level,
                selected: self.selection.contains(&row.id),
                cursor: self.cursor.as_ref() == Some(&row.id),
                expanded: row.is_disclosure().then_some(row.expanded),
                position_in_set: index + 1,
                size_of_set,
                count: (row.kind == RowKind::Folder).then_some(row.children.len()),
            });
            if row.expanded {
                self.flatten(&row.children, level + 1, output);
            }
        }
    }

    /// Enter or a double-click: a disclosure row opens or closes, any other row
    /// is chosen with [`SidebarEvent::Activated`].
    fn open_row(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select(id, cx);
        if self.is_disclosure(id) {
            self.toggle(id, cx);
        } else if self.cursor.as_ref().is_some_and(|row| row.as_str() == id) {
            cx.emit(SidebarEvent::Activated(id.to_owned()));
        }
    }

    fn is_disclosure(&self, id: &str) -> bool {
        self.visible_rows()
            .iter()
            .any(|row| row.row.id.as_str() == id && row.expanded.is_some())
    }

    /// Choose the selected row as Enter does.
    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(selected) = self.cursor.clone() {
            self.open_row(selected.as_str(), cx);
        }
    }

    /// The tree's focus handle.
    #[must_use]
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Whether keyboard focus is in the tree, or in its search or rename field.
    #[must_use]
    pub fn owns_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.search.read(cx).focus_handle(cx).is_focused(window)
            || self
                .renaming
                .as_ref()
                .is_some_and(|renaming| renaming.field.read(cx).focus_handle(cx).is_focused(window))
    }

    fn move_selection(&mut self, key: &str, extend: bool, cx: &mut Context<Self>) {
        let rows = self.visible_rows();
        if rows.is_empty() {
            return;
        }
        let current = rows.iter().position(|row| row.cursor);
        let target = match key {
            "home" => 0,
            "end" => rows.len() - 1,
            "up" => current.map_or(0, |index| index.saturating_sub(1)),
            "down" => current.map_or(0, |index| (index + 1).min(rows.len() - 1)),
            _ => return,
        };
        let id = rows[target].row.id.to_string();
        self.select_with(&id, if extend { Select::Range } else { Select::Only }, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        match key {
            "up" | "down" | "home" | "end" => {
                cx.stop_propagation();
                self.move_selection(key, shift, cx);
            }
            "left" | "right" => {
                let Some(row) = self.visible_rows().into_iter().find(|row| row.cursor) else {
                    return;
                };
                if let Some(expanded) = row.expanded {
                    let should_toggle =
                        (key == "left" && expanded) || (key == "right" && !expanded);
                    if should_toggle {
                        cx.stop_propagation();
                        self.toggle(row.row.id.as_str(), cx);
                    }
                }
            }
            "enter" if !toggles(event.keystroke.modifiers) => {
                let Some(row) = self.visible_rows().into_iter().find(|row| row.cursor) else {
                    return;
                };
                cx.stop_propagation();
                // Enter renames in Finder; elsewhere it opens the row.
                if self.skin == Skin::MacOs && row.row.kind != RowKind::Other {
                    self.begin_rename(row.row.id.as_str(), window, cx);
                } else {
                    self.open_selected(cx);
                }
            }
            "space" => {
                if let Some(selected) = self.cursor.clone() {
                    cx.stop_propagation();
                    self.select(selected.as_str(), cx);
                    self.toggle(selected.as_str(), cx);
                }
            }
            "delete" | "backspace" => {
                if let Some(selected) = self.cursor.clone() {
                    cx.stop_propagation();
                    cx.emit(SidebarEvent::DeleteRequested(selected.to_string()));
                }
            }
            _ => {}
        }
    }

    // ----- drag and drop -------------------------------------------------------

    /// The folders and sessions that dragging `row` moves: the whole selection
    /// when the row is in it, else the row alone.
    fn drag_for(&self, row: &SidebarRow) -> SidebarDrag {
        let visible = self.visible_rows();
        let ids = if self.selection.contains(&row.id) {
            visible
                .iter()
                .filter(|candidate| candidate.selected && candidate.row.draggable)
                .map(|candidate| candidate.row.id.clone())
                .collect::<Vec<_>>()
        } else {
            vec![row.id.clone()]
        };
        let label = if ids.len() > 1 {
            SharedString::from(format!("{} items", ids.len()))
        } else {
            row.label.clone()
        };
        SidebarDrag { ids, label }
    }

    /// Whether `id` is one of `dragged` or lies inside one of them.
    fn inside_dragged(&self, id: &str, dragged: &[SharedString]) -> bool {
        fn path(rows: &[SidebarRow], id: &str, trail: &mut Vec<SharedString>) -> bool {
            for row in rows {
                trail.push(row.id.clone());
                if row.id.as_str() == id || path(&row.children, id, trail) {
                    return true;
                }
                trail.pop();
            }
            false
        }
        let mut trail = Vec::new();
        self.sections
            .iter()
            .any(|section| path(&section.rows, id, &mut trail))
            && trail.iter().any(|ancestor| dragged.contains(ancestor))
    }

    /// Where a drag at `position` over `row` (whose element is `bounds`) would land.
    fn drop_for(
        &self,
        row: &SidebarRow,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        dragged: &[SharedString],
    ) -> Option<DropTarget> {
        if !row.draggable
            || !bounds.contains(&position)
            || self.inside_dragged(row.id.as_str(), dragged)
        {
            return None;
        }
        let down = (position.y - bounds.top()) / bounds.size.height;
        let id = row.id.to_string();
        match row.kind {
            RowKind::Folder if !self.reorder => Some(DropTarget::Into(id)),
            RowKind::Folder if down < 0.25 => Some(DropTarget::Before(id)),
            RowKind::Folder if down > 0.75 => Some(DropTarget::After(id)),
            RowKind::Folder => Some(DropTarget::Into(id)),
            _ if !self.reorder => None,
            _ if down < 0.5 => Some(DropTarget::Before(id)),
            _ => Some(DropTarget::After(id)),
        }
    }

    fn note_drag_over(
        &mut self,
        row: &SidebarRow,
        event: &DragMoveEvent<SidebarDrag>,
        cx: &mut Context<Self>,
    ) {
        let dragged = event.drag(cx).ids.clone();
        let now = self
            .drop_for(row, event.bounds, event.event.position, &dragged)
            .map(|target| DropMark { target });
        self.set_drop(now, Some(row.id.as_str()), cx);
    }

    /// Remember the place a drop would land, or forget it when the pointer left
    /// the row (`owner`) that had set it.
    fn set_drop(&mut self, now: Option<DropMark>, owner: Option<&str>, cx: &mut Context<Self>) {
        if now.is_some() {
            if now != self.drop {
                self.drop = now;
                self.restart_expand_timer(cx);
                cx.notify();
            }
        } else if self.drop.as_ref().is_some_and(|mark| match &mark.target {
            DropTarget::Before(id) | DropTarget::After(id) | DropTarget::Into(id) => {
                owner == Some(id.as_str())
            }
            DropTarget::Root => owner.is_none(),
        }) {
            self.drop = None;
            self.expand_timer = None;
            cx.notify();
        }
    }

    /// A drag resting on a collapsed folder opens it after a moment.
    fn restart_expand_timer(&mut self, cx: &mut Context<Self>) {
        self.expand_timer = None;
        let Some(DropTarget::Into(folder)) = self.drop.as_ref().map(|mark| mark.target.clone())
        else {
            return;
        };
        let collapsed = self
            .visible_rows()
            .iter()
            .any(|row| row.row.id.as_str() == folder && row.expanded == Some(false));
        if !collapsed {
            return;
        }
        self.expand_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTO_EXPAND).await;
            let _ = this.update(cx, |this, cx| {
                let still = matches!(
                    this.drop.as_ref().map(|mark| &mark.target),
                    Some(DropTarget::Into(over)) if *over == folder
                );
                if still {
                    this.toggle(&folder, cx);
                }
            });
        }));
    }

    fn finish_drop(&mut self, drag: &SidebarDrag, cx: &mut Context<Self>) {
        self.expand_timer = None;
        let Some(mark) = self.drop.take() else {
            return;
        };
        cx.emit(SidebarEvent::Moved {
            ids: drag.ids.iter().map(ToString::to_string).collect(),
            target: mark.target,
        });
        cx.notify();
    }

    // ----- drawing -----------------------------------------------------------------

    // The one place a row's look, gestures and drag handlers are put together.
    #[allow(clippy::too_many_lines)]
    fn row_element(&self, row: &VisibleRow, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let selected = row.selected;
        let id = row.row.id.to_string();
        let focus = self.focus.clone();
        // macOS fills the selected row with the accent; Windows and GNOME use
        // the subtle fill, and Windows adds its pill marker (docs/06 §4).
        let (selected_fill, selected_text) = match self.skin {
            Skin::MacOs => (colors.bg.selected, colors.fg.on_selected),
            Skin::Windows11 | Skin::Gnome => (colors.bg.selected_subtle, colors.fg.text),
        };
        let text = if selected {
            selected_text
        } else {
            colors.fg.text
        };
        let depth = u16::try_from(row.level.saturating_sub(1)).unwrap_or(0);
        let indentation = theme
            .spacing
            .space_2
            .saturating_add(theme.spacing.space_3.saturating_mul(depth));
        let (icon, state) = row.icon(&self.states);
        // A state icon keeps its colour, except on the accent fill, where it
        // takes the row's text colour so it stays legible.
        let icon_color = match state {
            Some(state) if !(selected && self.skin == Skin::MacOs) => state.color(&theme),
            _ if selected => selected_text,
            _ => colors.fg.muted,
        };
        let muted = if selected && self.skin == Skin::MacOs {
            selected_text
        } else {
            colors.fg.muted
        };
        let slot = icon_size(theme.typography.body);
        let group = SharedString::from(format!("sidebar-group-{}", row.row.id));
        let renaming = self
            .renaming
            .as_ref()
            .filter(|renaming| renaming.id == row.row.id)
            .map(|renaming| renaming.field.clone());
        let drag = row.row.draggable.then(|| self.drag_for(&row.row));
        let source = row.row.clone();
        let drop_here = self.drop.as_ref().map(|mark| mark.target.clone());
        let mut element = div()
            .id(ElementId::from(format!("sidebar-row-{}", row.row.id)))
            .debug_selector({
                let id = id.clone();
                move || format!("sidebar-row:{id}")
            })
            .group(group.clone())
            .role(Role::TreeItem)
            .aria_label(row.row.label.clone())
            .when_some(state, |row, state| row.aria_description(state.label()))
            .when_some(row.row.description(), |element, detail| {
                element.aria_description(detail)
            })
            .aria_level(row.level)
            .aria_position_in_set(row.position_in_set)
            .aria_size_of_set(row.size_of_set)
            .aria_selected(selected)
            .when(
                row.cursor,
                StatefulInteractiveElement::aria_active_descendant,
            )
            .when_some(row.expanded, StatefulInteractiveElement::aria_expanded)
            .relative()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_2)))
            .w_full()
            .h(px(f32::from(theme.size.sidebar_row)))
            .pl(px(f32::from(indentation)))
            .pr(px(f32::from(theme.spacing.space_2)))
            .rounded(px(f32::from(theme.radius.control)))
            .cursor_pointer()
            // Inside the row: the list scrolls and clips, so a ring around the
            // row would be cut off at the sidebar's edges.
            .when(row.cursor && focused, |row| {
                row.child(inset_focus_ring(theme, theme.radius.control))
            })
            .when(selected, |row| {
                row.bg(gpui_color(selected_fill))
                    .font_weight(gpui::FontWeight::MEDIUM)
            })
            .when(!selected, |row| {
                row.hover(move |style| style.bg(gpui_color(colors.bg.hover)))
                    .active(move |style| style.bg(gpui_color(colors.bg.active)))
            })
            .text_color(gpui_color(text))
            .on_click(cx.listener({
                let id = id.clone();
                move |this, event: &ClickEvent, window, cx| {
                    window.focus(&focus, cx);
                    if event.click_count() >= 2 {
                        // The first click of a double-click already selected it.
                        if this.is_disclosure(&id) {
                            this.toggle(&id, cx);
                        } else {
                            this.open_row(&id, cx);
                        }
                    } else {
                        this.click_row(&id, event.modifiers(), cx);
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let id = id.clone();
                    move |_this, event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.emit(SidebarEvent::ContextMenu {
                            id: Some(id.clone()),
                            position: event.position,
                        });
                    }
                }),
            );
        if let Some(drag) = drag {
            let preview = drag.label.clone();
            element = element
                .on_drag(drag, move |_drag, _offset, _window, cx| {
                    cx.new(|_| DragPreview::new(preview.clone(), theme))
                })
                .on_drag_move(cx.listener(
                    move |this, event: &DragMoveEvent<SidebarDrag>, _window, cx| {
                        this.note_drag_over(&source, event, cx);
                    },
                ))
                .on_drop(cx.listener(|this, drag: &SidebarDrag, _window, cx| {
                    this.finish_drop(drag, cx);
                }));
        }
        if self.skin == Skin::Windows11 {
            element = element.child(
                div()
                    .w(px(3.))
                    .h(px(16.))
                    .flex_none()
                    .rounded(px(f32::from(theme.radius.capsule)))
                    .when(selected, |pill| pill.bg(gpui_color(colors.bg.selected))),
            );
        }
        let chevron = row.expanded.is_some();
        let leading = div()
            .id(ElementId::from(format!("sidebar-lead-{}", row.row.id)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(slot)
            .children(icon.map(|icon| Icon::new(icon, slot, gpui_color(icon_color))))
            .when(chevron, |lead| {
                // The chevron opens and closes a folder; a click elsewhere on
                // the row only selects it.
                lead.on_click(cx.listener({
                    let id = id.clone();
                    move |this, _event: &ClickEvent, _window, cx| {
                        cx.stop_propagation();
                        this.select(&id, cx);
                        this.toggle(&id, cx);
                    }
                }))
            });
        element = element.child(leading);
        element = match renaming {
            Some(field) => element.child(div().flex_1().min_w_0().child(field)),
            None => element.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.shown_label(&row.row)),
            ),
        };
        let note = row.count.map(|count| count.to_string()).or_else(|| {
            row.row
                .connected_at
                .and_then(|at| crate::ago::ago(crate::ago::unix_now(), at))
        });
        if let Some(note) = note {
            element = element.child(
                div()
                    .flex_none()
                    .text_size(px(f32::from(theme.typography.caption)))
                    .text_color(gpui_color(muted))
                    .child(note),
            );
        }
        let overlay_fill = if selected {
            selected_fill
        } else {
            colors.bg.hover
        };
        let (always, on_hover) = self.row_buttons(row, cx);
        // The host and port are in the row's tooltip, never drawn over the
        // name: an inline label covered the name in a narrow sidebar.
        if let Some(detail) = row
            .row
            .detail
            .clone()
            .filter(|_| row.row.kind == RowKind::Session)
        {
            let tip = SharedString::from(format!("{}\n{detail}", row.row.label));
            element = element.tooltip(move |_window, cx| Tooltip::view(tip.clone(), theme, cx));
        }
        element = element.children(always);
        if !on_hover.is_empty() {
            // Out of the layout, over the row's right end, while it is hovered:
            // the buttons, on the row's own fill so the name ends under them.
            element = element.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(f32::from(theme.spacing.space_1)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .pl(px(f32::from(theme.spacing.space_2)))
                    .rounded(px(f32::from(theme.radius.control)))
                    .bg(gpui_color(overlay_fill))
                    .opacity(0.)
                    .group_hover(group.clone(), |style| style.opacity(1.))
                    .child(
                        // A click on a button must not select the row under it.
                        div()
                            .id(ElementId::from(format!("sidebar-buttons-{}", row.row.id)))
                            .flex()
                            .flex_none()
                            .items_center()
                            .on_click(|_event, _window, cx| cx.stop_propagation())
                            .children(on_hover),
                    ),
            );
        }
        match drop_here {
            Some(DropTarget::Before(over)) if over == id => {
                element = element.child(
                    drop_line(theme, false)
                        .top_0()
                        .debug_selector(|| "sidebar-drop-before".to_owned()),
                );
            }
            Some(DropTarget::After(over)) if over == id => {
                element = element.child(
                    drop_line(theme, false)
                        .bottom_0()
                        .debug_selector(|| "sidebar-drop-after".to_owned()),
                );
            }
            Some(DropTarget::Into(over)) if over == id => {
                element = element.child(
                    drop_zone(theme)
                        .inset_0()
                        .debug_selector(|| "sidebar-drop-into".to_owned()),
                );
            }
            _ => {}
        }
        element.into_any_element()
    }

    /// What a row adds at its end: the star of a favourite, which always shows,
    /// and the buttons that appear on hover (Connect, the star, Remove for a recent).
    fn row_buttons(
        &self,
        row: &VisibleRow,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        let theme = self.theme;
        let mut names = row.button_names().into_iter();
        let mut always = None;
        let mut hover = Vec::new();
        let button = |kind: RowButton, icon: IconName, name: SharedString| {
            let id = row.row.id.to_string();
            Button::icon(
                ElementId::from(format!("sidebar-{kind:?}-{}", row.row.id)),
                icon,
                name,
                theme,
            )
            .variant(ButtonVariant::Quiet)
            .height(px(SMALL_BUTTON))
            .on_click(cx.listener(move |_this, _event, _window, cx| {
                cx.emit(SidebarEvent::RowButton {
                    id: id.clone(),
                    button: kind,
                });
            }))
            .into_any_element()
        };
        if row.row.kind == RowKind::Session
            && let Some(name) = names.next()
        {
            hover.push(button(RowButton::Connect, IconName::Connect, name));
        }
        if let Some(favorite) = row.row.favorite
            && let Some(name) = names.next()
        {
            if favorite {
                // The star stays on a favourite; its button is in the hover strip.
                let size = icon_size(theme.typography.body);
                always = Some(
                    div()
                        .flex_none()
                        .child(Icon::new(
                            IconName::StarFilled,
                            size,
                            gpui_color(theme.colors.fg.muted),
                        ))
                        .into_any_element(),
                );
                hover.push(button(RowButton::Favorite, IconName::StarFilled, name));
            } else {
                hover.push(button(RowButton::Favorite, IconName::Star, name));
            }
        }
        if row.row.removable
            && let Some(name) = names.next()
        {
            hover.push(button(RowButton::Remove, IconName::Close, name));
        }
        (always, hover)
    }

    fn click_row(&mut self, id: &str, modifiers: Modifiers, cx: &mut Context<Self>) {
        let how = if modifiers.shift {
            Select::Range
        } else if toggles(modifiers) {
            Select::Toggle
        } else {
            Select::Only
        };
        self.select_with(id, how, cx);
    }

    fn heading(&self, section: &SidebarSection, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let tools = section.tools.iter().map(|tool| {
            let action = tool.action;
            Button::icon(
                ElementId::from(format!("sidebar-tool-{}", action.label())),
                tool.icon,
                action.label(),
                theme,
            )
            .variant(ButtonVariant::Quiet)
            .toggled(tool.on)
            .height(px(SMALL_BUTTON))
            .on_click(cx.listener(move |_this, _event, _window, cx| {
                cx.emit(SidebarEvent::Chrome(action));
            }))
        });
        // A collapsible section's heading ends in a disclosure button, as the
        // sections of Finder's sidebar do: it shows on hover, and stays while
        // the rows are hidden so they can be shown again.
        let group = SharedString::from(format!("sidebar-heading-group-{}", section.id));
        let disclosure = section.collapsible.then(|| {
            let collapsed = self.is_collapsed(section);
            let id = section.id.to_string();
            let (icon, name) = if collapsed {
                (IconName::ChevronRight, format!("Show {}", section.title))
            } else {
                (IconName::ChevronDown, format!("Hide {}", section.title))
            };
            div()
                .flex()
                .items_center()
                .when(!collapsed, |slot| {
                    slot.opacity(0.)
                        .group_hover(group.clone(), |style| style.opacity(1.))
                })
                .child(
                    Button::icon(
                        ElementId::from(format!("sidebar-disclosure-{}", section.id)),
                        icon,
                        name,
                        theme,
                    )
                    .variant(ButtonVariant::Quiet)
                    .toggled(!collapsed)
                    .height(px(SMALL_BUTTON))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.toggle_section(&id, cx);
                    })),
                )
        });
        div()
            .id(ElementId::from(format!("sidebar-heading-{}", section.id)))
            .role(Role::Heading)
            .aria_level(1)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(px(f32::from(theme.spacing.space_2)))
            .py(px(f32::from(theme.spacing.space_1)))
            .text_size(px(f32::from(theme.typography.caption)))
            .text_color(gpui_color(theme.colors.fg.muted))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .group(group)
            .child(section.title.clone())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .children(tools)
                    .children(disclosure),
            )
            .into_any_element()
    }
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Render for Sidebar {
    // The tree, its search field and its footer, declared together.
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        if !self.has_rows() && !self.sections.iter().any(|section| section.keep_empty) {
            return Empty.into_any_element();
        }
        let theme = self.theme;
        let colors = theme.colors;
        let sections = self
            .shown()
            .into_iter()
            .map(|(index, rows)| {
                let section = &self.sections[index];
                let rows = rows
                    .iter()
                    .map(|row| self.row_element(row, focused, cx))
                    .collect::<Vec<_>>();
                div()
                    .id(ElementId::from(format!("sidebar-section-{}", section.id)))
                    .role(Role::Group)
                    .aria_label(section.title.clone())
                    .flex()
                    .flex_col()
                    .child(self.heading(section, cx))
                    .children(rows)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let drop_root = matches!(
            self.drop.as_ref().map(|mark| &mark.target),
            Some(DropTarget::Root)
        );
        // The empty area below the rows: right-click for its menu, drop for the top level.
        let filler = div()
            .id("sidebar-empty-area")
            .debug_selector(|| "sidebar-empty-area".to_owned())
            .flex_1()
            .min_h(px(f32::from(theme.spacing.space_5)))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<SidebarDrag>, _window, cx| {
                    let now = event
                        .bounds
                        .contains(&event.event.position)
                        .then_some(DropMark {
                            target: DropTarget::Root,
                        });
                    this.set_drop(now, None, cx);
                }),
            )
            .on_drop(cx.listener(|this, drag: &SidebarDrag, _window, cx| {
                this.finish_drop(drag, cx);
            }));
        let tree = div()
            .id("sidebar")
            .role(Role::Tree)
            .aria_label("Navigation")
            .key_context(SIDEBAR_CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, window, cx| {
                this.on_key_down(event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.emit(SidebarEvent::ContextMenu {
                        id: None,
                        position: event.position,
                    });
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .gap(px(f32::from(theme.spacing.space_2)))
            .children(sections)
            .child(filler);
        let search = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_1)))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .when(self.searching(), |row| {
                row.child(
                    Button::icon(
                        "sidebar-search-clear",
                        IconName::Close,
                        "Clear search",
                        theme,
                    )
                    .variant(ButtonVariant::Quiet)
                    .height(px(SMALL_BUTTON))
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.search.update(cx, TextField::clear);
                    })),
                )
            });
        div()
            .id("sidebar-panel")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .p(px(f32::from(theme.spacing.space_2)))
            .gap(px(f32::from(theme.spacing.space_2)))
            .text_color(gpui_color(colors.fg.text))
            .text_size(px(f32::from(theme.typography.body)))
            .child(search)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(tree)
                    .when(drop_root, |area| {
                        area.child(
                            drop_zone(theme)
                                .inset_0()
                                .debug_selector(|| "sidebar-drop-root".to_owned()),
                        )
                    }),
            )
            .children(self.footer().map(|footer| {
                div()
                    .id("sidebar-footer")
                    .role(Role::Status)
                    .aria_label(footer.clone())
                    .px(px(f32::from(theme.spacing.space_2)))
                    .text_size(px(f32::from(theme.typography.caption)))
                    .text_color(gpui_color(colors.fg.muted))
                    .child(footer)
            }))
            .into_any_element()
    }
}

/// Whether a click with these modifiers adds to the selection: Cmd or Ctrl.
const fn toggles(modifiers: Modifiers) -> bool {
    modifiers.platform || modifiers.control
}

/// The rows of `rows` that match `needle` (lower case): a row whose name or
/// host matches, a folder with a match inside it, and every row of a folder
/// whose own name matches. Folders with matches open.
fn filter_rows(rows: &[SidebarRow], needle: &str) -> Vec<SidebarRow> {
    let matches = |row: &SidebarRow| {
        row.label.to_lowercase().contains(needle)
            || row
                .detail
                .as_ref()
                .is_some_and(|detail| detail.to_lowercase().contains(needle))
    };
    rows.iter()
        .filter_map(|row| {
            if row.kind == RowKind::Folder && matches(row) {
                return Some(SidebarRow {
                    expanded: row.is_disclosure(),
                    ..row.clone()
                });
            }
            if row.is_disclosure() {
                let children = filter_rows(&row.children, needle);
                return (!children.is_empty()).then(|| SidebarRow {
                    children,
                    expanded: true,
                    ..row.clone()
                });
            }
            matches(row).then(|| row.clone())
        })
        .collect()
}

/// How many session rows `rows` hold, folders opened or not.
fn count_sessions(rows: &[SidebarRow]) -> usize {
    rows.iter()
        .map(|row| usize::from(row.kind == RowKind::Session) + count_sessions(&row.children))
        .sum()
}

fn set_expanded(rows: &mut [SidebarRow], expanded: bool, changed: &mut Vec<SharedString>) {
    for row in rows {
        if row.is_disclosure() && row.expanded != expanded {
            row.expanded = expanded;
            changed.push(row.id.clone());
        }
        set_expanded(&mut row.children, expanded, changed);
    }
}

fn toggle_rows(rows: &mut [SidebarRow], id: &str) -> Option<bool> {
    for row in rows {
        if row.id.as_str() == id && row.is_disclosure() {
            row.expanded = !row.expanded;
            return Some(row.expanded);
        }
        if row.expanded
            && let Some(changed) = toggle_rows(&mut row.children, id)
        {
            return Some(changed);
        }
    }
    None
}
