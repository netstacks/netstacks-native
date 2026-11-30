//! Data-driven accessible sidebar tree.
//!
//! Every row has the same leading slot, so names line up across sections: a
//! folder's disclosure chevron, a session's state icon, or a fixed icon such
//! as a credential's key.

use std::collections::BTreeMap;

use gpui::{
    AnyElement, ClickEvent, Context, ElementId, Empty, EventEmitter, FocusHandle, KeyDownEvent,
    Render, Role, SharedString, Window, div, prelude::*, px,
};

use super::TabConnectionState;
use crate::tokens::{Skin, Theme};
use crate::widgets::icon::icon_size;
use crate::widgets::{Icon, IconName, gpui_color, gpui_focus_ring};

/// What a row shows in its leading slot, before its name.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum RowMark {
    /// Nothing, or the disclosure chevron when the row has children.
    #[default]
    None,
    /// The connection state of the saved session this key names: its state
    /// icon while a tab has it open, the idle dot otherwise.
    Session(SharedString),
    /// A fixed icon, such as a credential profile's key.
    Icon(IconName),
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
        }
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

    /// Whether this row has descendants.
    #[must_use]
    pub fn is_disclosure(&self) -> bool {
        !self.children.is_empty()
    }
}

/// Events produced by sidebar interaction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SidebarEvent {
    /// A row was selected.
    Selected(String),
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
    /// Visible rows after disclosure filtering.
    pub rows: Vec<SidebarRowAccessibility>,
}

#[derive(Clone)]
struct VisibleRow {
    id: SharedString,
    label: SharedString,
    mark: RowMark,
    level: usize,
    selected: bool,
    expanded: Option<bool>,
    position_in_set: usize,
    size_of_set: usize,
}

impl VisibleRow {
    /// The icon of the leading slot and the state it shows, for `states`.
    fn icon(
        &self,
        states: &BTreeMap<SharedString, TabConnectionState>,
    ) -> (Option<IconName>, Option<TabConnectionState>) {
        match (&self.mark, self.expanded) {
            (_, Some(true)) => (Some(IconName::ChevronDown), None),
            (_, Some(false)) => (Some(IconName::ChevronRight), None),
            (RowMark::Session(key), None) => {
                let state = states.get(key).copied();
                (
                    Some(state.map_or(IconName::Idle, TabConnectionState::icon)),
                    state,
                )
            }
            (RowMark::Icon(icon), None) => (Some(*icon), None),
            (RowMark::None, None) => (None, None),
        }
    }

    fn accessibility(
        &self,
        states: &BTreeMap<SharedString, TabConnectionState>,
    ) -> SidebarRowAccessibility {
        let (icon, state) = self.icon(states);
        SidebarRowAccessibility {
            id: self.id.clone(),
            role: Role::TreeItem,
            label: self.label.clone(),
            level: self.level,
            selected: self.selected,
            expanded: self.expanded,
            position_in_set: self.position_in_set,
            size_of_set: self.size_of_set,
            icon,
            state,
        }
    }
}

/// A selectable, collapsible tree that disappears when every source is empty.
pub struct Sidebar {
    skin: Skin,
    theme: Theme,
    sections: Vec<SidebarSection>,
    selected: Option<SharedString>,
    /// The connection state of each saved session that has a tab open.
    states: BTreeMap<SharedString, TabConnectionState>,
    focus: FocusHandle,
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
        Self {
            skin,
            theme,
            sections,
            selected: None,
            states: BTreeMap::new(),
            focus: cx.focus_handle().tab_stop(true),
        }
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

    /// Replace all source rows and clear a selection that no longer exists.
    pub fn set_sections(&mut self, sections: Vec<SidebarSection>, cx: &mut Context<Self>) {
        self.sections = sections;
        if self
            .selected
            .as_ref()
            .is_some_and(|selected| !self.visible_rows().iter().any(|row| &row.id == selected))
        {
            self.selected = None;
        }
        cx.notify();
    }

    /// Whether any section contains at least one row.
    #[must_use]
    pub fn has_rows(&self) -> bool {
        self.sections.iter().any(|section| !section.rows.is_empty())
    }

    /// The selected row identifier, if any.
    #[must_use]
    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref()
    }

    /// Select a visible row and emit [`SidebarEvent::Selected`].
    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.visible_rows().iter().any(|row| row.id.as_str() == id) {
            return;
        }
        let id = SharedString::from(id.to_owned());
        if self.selected.as_ref() != Some(&id) {
            self.selected = Some(id.clone());
            cx.emit(SidebarEvent::Selected(id.to_string()));
            cx.notify();
        }
    }

    /// Toggle a visible disclosure row.
    pub fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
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

    /// Project current roles, names, selection, and disclosure state.
    #[must_use]
    pub fn accessibility(&self) -> SidebarAccessibility {
        SidebarAccessibility {
            visible: self.has_rows(),
            role: Role::Tree,
            label: SharedString::new_static("Navigation"),
            rows: self
                .visible_rows()
                .iter()
                .map(|row| row.accessibility(&self.states))
                .collect(),
        }
    }

    fn visible_rows(&self) -> Vec<VisibleRow> {
        let mut visible = Vec::new();
        for section in &self.sections {
            flatten_rows(&section.rows, 1, self.selected.as_ref(), &mut visible);
        }
        visible
    }

    fn activate(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select(id, cx);
        self.toggle(id, cx);
    }

    /// Enter or a double-click: a disclosure row opens or closes, any other row
    /// is chosen with [`SidebarEvent::Activated`].
    fn open_row(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select(id, cx);
        if self.is_disclosure(id) {
            self.toggle(id, cx);
        } else if self.selected.as_ref().is_some_and(|row| row.as_str() == id) {
            cx.emit(SidebarEvent::Activated(id.to_owned()));
        }
    }

    fn is_disclosure(&self, id: &str) -> bool {
        self.visible_rows()
            .iter()
            .any(|row| row.id.as_str() == id && row.expanded.is_some())
    }

    /// Choose the selected row as Enter does.
    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected.clone() {
            self.open_row(selected.as_str(), cx);
        }
    }

    /// The tree's focus handle.
    #[must_use]
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Whether keyboard focus is in the tree.
    #[must_use]
    pub fn owns_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    fn move_selection(&mut self, key: &str, cx: &mut Context<Self>) {
        let rows = self.visible_rows();
        if rows.is_empty() {
            return;
        }
        let current = rows
            .iter()
            .position(|row| self.selected.as_ref().is_some_and(|id| id == &row.id));
        let target = match key {
            "home" => 0,
            "end" => rows.len() - 1,
            "up" => current.map_or(0, |index| index.saturating_sub(1)),
            "down" => current.map_or(0, |index| (index + 1).min(rows.len() - 1)),
            _ => return,
        };
        let id = rows[target].id.to_string();
        self.select(&id, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "up" | "down" | "home" | "end" => {
                cx.stop_propagation();
                self.move_selection(key, cx);
            }
            "left" | "right" => {
                let Some(selected) = self.selected.clone() else {
                    return;
                };
                let Some(row) = self
                    .visible_rows()
                    .into_iter()
                    .find(|row| row.id == selected)
                else {
                    return;
                };
                if let Some(expanded) = row.expanded {
                    let should_toggle =
                        (key == "left" && expanded) || (key == "right" && !expanded);
                    if should_toggle {
                        cx.stop_propagation();
                        self.toggle(selected.as_str(), cx);
                    }
                }
            }
            "enter" => {
                if self.selected.is_some() {
                    cx.stop_propagation();
                    self.open_selected(cx);
                }
            }
            "space" => {
                if let Some(selected) = self.selected.clone() {
                    cx.stop_propagation();
                    self.activate(selected.as_str(), cx);
                }
            }
            "delete" | "backspace" => {
                if let Some(selected) = self.selected.clone() {
                    cx.stop_propagation();
                    cx.emit(SidebarEvent::DeleteRequested(selected.to_string()));
                }
            }
            _ => {}
        }
    }

    fn row_element(&self, row: &VisibleRow, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let selected = row.selected;
        let id = row.id.to_string();
        let focus = self.focus.clone();
        let ring = gpui_focus_ring(theme);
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
        let slot = icon_size(theme.typography.body);
        let mut element = div()
            .id(ElementId::from(format!("sidebar-row-{}", row.id)))
            .role(Role::TreeItem)
            .aria_label(row.label.clone())
            .when_some(state, |row, state| row.aria_description(state.label()))
            .aria_level(row.level)
            .aria_position_in_set(row.position_in_set)
            .aria_size_of_set(row.size_of_set)
            .aria_selected(selected)
            .when(selected, StatefulInteractiveElement::aria_active_descendant)
            .when_some(row.expanded, StatefulInteractiveElement::aria_expanded)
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
            .when(selected && focused, |row| row.shadow(vec![ring]))
            .when(selected, |row| {
                row.bg(gpui_color(selected_fill))
                    .font_weight(gpui::FontWeight::MEDIUM)
            })
            .when(!selected, |row| {
                row.hover(move |style| style.bg(gpui_color(colors.bg.hover)))
                    .active(move |style| style.bg(gpui_color(colors.bg.active)))
            })
            .text_color(gpui_color(text))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&focus, cx);
                if event.click_count() >= 2 {
                    // The first click of a double-click already opened or closed a folder.
                    if !this.is_disclosure(&id) {
                        this.open_row(&id, cx);
                    }
                } else {
                    this.activate(&id, cx);
                }
            }));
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
        element
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(slot)
                    .children(icon.map(|icon| Icon::new(icon, slot, gpui_color(icon_color)))),
            )
            .child(div().flex_1().min_w_0().truncate().child(row.label.clone()))
            .into_any_element()
    }
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        if !self.has_rows() {
            return Empty.into_any_element();
        }
        let colors = self.theme.colors;
        let visible = self.visible_rows();
        let mut row_index = 0;
        let sections = self
            .sections
            .iter()
            .filter(|section| !section.rows.is_empty())
            .map(|section| {
                let count = count_visible(&section.rows);
                let rows = visible[row_index..row_index + count]
                    .iter()
                    .map(|row| self.row_element(row, focused, cx))
                    .collect::<Vec<_>>();
                row_index += count;
                div()
                    .id(ElementId::from(format!("sidebar-section-{}", section.id)))
                    .role(Role::Group)
                    .aria_label(section.title.clone())
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(ElementId::from(format!("sidebar-heading-{}", section.id)))
                            .role(Role::Heading)
                            .aria_level(1)
                            .px(px(f32::from(self.theme.spacing.space_2)))
                            .py(px(f32::from(self.theme.spacing.space_1)))
                            .text_size(px(f32::from(self.theme.typography.caption)))
                            .text_color(gpui_color(colors.fg.muted))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(section.title.clone()),
                    )
                    .children(rows)
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        div()
            .id("sidebar")
            .role(Role::Tree)
            .aria_label("Navigation")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _window, cx| {
                this.on_key_down(event, cx);
            }))
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .p(px(f32::from(self.theme.spacing.space_2)))
            .gap(px(f32::from(self.theme.spacing.space_2)))
            .text_color(gpui_color(colors.fg.text))
            .text_size(px(f32::from(self.theme.typography.body)))
            .children(sections)
            .into_any_element()
    }
}

fn flatten_rows(
    rows: &[SidebarRow],
    level: usize,
    selected: Option<&SharedString>,
    output: &mut Vec<VisibleRow>,
) {
    let size_of_set = rows.len();
    for (index, row) in rows.iter().enumerate() {
        output.push(VisibleRow {
            id: row.id.clone(),
            label: row.label.clone(),
            mark: row.mark.clone(),
            level,
            selected: selected == Some(&row.id),
            expanded: row.is_disclosure().then_some(row.expanded),
            position_in_set: index + 1,
            size_of_set,
        });
        if row.expanded {
            flatten_rows(&row.children, level + 1, selected, output);
        }
    }
}

fn count_visible(rows: &[SidebarRow]) -> usize {
    rows.iter()
        .map(|row| {
            1 + if row.expanded {
                count_visible(&row.children)
            } else {
                0
            }
        })
        .sum()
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
