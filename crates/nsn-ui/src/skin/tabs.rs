//! Data-driven tab list with state glyphs, closing, and overflow.

use gpui::{
    AnyElement, App, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Render, Role, SharedString, Window, canvas, div,
    prelude::*, px, size,
};

use crate::tokens::{Color, Skin, Theme};
use crate::widgets::icon::icon_size;
use crate::widgets::{
    Button, ButtonVariant, DragPreview, Icon, IconName, Popover, PopoverItem, PopoverKind, Tooltip,
    drop_line, gpui_color, gpui_focus_ring,
};

/// How many tabs show before the strip has measured its width.
const UNMEASURED_CAPACITY: usize = 6;

/// Connection state shown by a tab and the focused status line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabConnectionState {
    /// The session is being opened.
    Connecting,
    /// The connection waits for the user: a host key, a password or an answer.
    Prompting,
    /// The session is up.
    Connected,
    /// The transport was lost and the tab is waiting to try again by itself
    /// (`docs/01` §8, `docs/11` M2-T12). The banner carries the countdown and
    /// the attempt number; the tab shows only that it is reconnecting.
    Reconnecting,
    /// The session could not start or broke.
    Failed,
    /// The session ended.
    Closed,
    /// A document tab (a topology file): it has no connection, so it shows
    /// neither progress nor success (`docs/06` §10).
    Document,
}

impl TabConnectionState {
    /// Human-readable connection status.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Connecting => "Connecting",
            Self::Prompting => "Waiting for your answer",
            Self::Connected => "Connected",
            Self::Reconnecting => "Reconnecting",
            Self::Failed => "Connection failed",
            Self::Closed => "Closed",
            Self::Document => "Document",
        }
    }

    /// The state icon drawn in the tab and on a session's sidebar row, so
    /// colour is never the only signal (`docs/06` §8).
    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::Connecting | Self::Reconnecting => IconName::Busy,
            Self::Prompting => IconName::Question,
            Self::Connected => IconName::Ok,
            Self::Failed => IconName::Error,
            Self::Closed => IconName::Closed,
            Self::Document => IconName::File,
        }
    }

    /// The colour of the state icon.
    #[must_use]
    pub const fn color(self, theme: &Theme) -> Color {
        let colors = theme.colors;
        match self {
            Self::Connected => colors.success,
            Self::Failed => colors.danger,
            Self::Closed | Self::Prompting | Self::Reconnecting => colors.warning,
            Self::Connecting | Self::Document => colors.fg.muted,
        }
    }
}

/// Display data for one terminal tab.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabData {
    /// Stable tab identifier.
    pub id: u64,
    /// Current tab title.
    pub title: SharedString,
    /// Live connection state.
    pub state: TabConnectionState,
    /// Optional actual process error or exit detail.
    pub detail: Option<SharedString>,
    /// Whether multi-send is on for the tab: a link icon shows.
    pub multi_send: bool,
}

impl TabData {
    /// Create tab data.
    #[must_use]
    pub fn new(id: u64, title: impl Into<SharedString>, state: TabConnectionState) -> Self {
        Self {
            id,
            title: title.into(),
            state,
            detail: None,
            multi_send: false,
        }
    }
}

/// Events emitted by tab model changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabStripEvent {
    /// The active tab changed.
    Selected(u64),
    /// A tab was removed.
    Closed(u64),
    /// The final tab was removed; the shell closes its window.
    LastTabClosed,
    /// A tab moved to position `index` of the strip (a drag, or the shell).
    Moved {
        /// The tab.
        id: u64,
        /// Where it is now.
        index: usize,
    },
    /// A tab was right-clicked, and is now the selected one. The shell opens
    /// the tab menu at `position`.
    ContextMenu {
        /// The tab.
        id: u64,
        /// Where the pointer was.
        position: Point<Pixels>,
    },
    /// The New Tab button at the end of the tabs was clicked.
    NewTab,
}

/// The New Tab button a strip shows right after its last tab
/// ([`TabStrip::set_new_tab_button`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTabButton {
    /// The New Tab shortcut, for the button's tooltip.
    pub shortcut: Option<SharedString>,
}

/// What a tab carries while it is dragged: the shell reads it to split by a
/// drop on the terminal area, and the strip to reorder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabDrag {
    /// The dragged tab.
    pub id: u64,
    /// Its title, for the preview that follows the pointer.
    pub title: SharedString,
}

/// Where a dragged tab would land in the strip: before or after tab `target`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TabDrop {
    /// The tab the pointer is over.
    target: u64,
    /// Whether the tab lands after it (the pointer is on its right half).
    after: bool,
}

/// Accessibility projection for one tab.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabAccessibility {
    /// Stable tab identifier.
    pub id: u64,
    /// Always [`Role::Tab`].
    pub role: Role,
    /// Title and connection state exposed as the accessible name.
    pub label: SharedString,
    /// Whether this is the active tab.
    pub selected: bool,
    /// Non-colour connection-state icon.
    pub state_icon: IconName,
    /// Accessible name of the tab's close button.
    pub close_label: SharedString,
    /// What assistive technology reads for the tab's drag handle: the tab
    /// can be dragged to reorder it or to split the terminal area.
    pub drag_label: SharedString,
    /// Whether the close button shows: on the active tab and the tab under the pointer.
    pub close_shown: bool,
}

/// Accessibility projection for the tab list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabStripAccessibility {
    /// Always [`Role::TabList`].
    pub role: Role,
    /// Accessible list name.
    pub label: SharedString,
    /// All tabs, including those collapsed into overflow.
    pub tabs: Vec<TabAccessibility>,
}

/// A keyboard-navigable tab list shared by all three skins.
pub struct TabStrip {
    skin: Skin,
    theme: Theme,
    tabs: Vec<TabData>,
    active: Option<u64>,
    /// The tab under the pointer, which shows its close button.
    hovered: Option<u64>,
    /// Where the tab being dragged would land, while one is over the strip.
    drop: Option<TabDrop>,
    focus: FocusHandle,
    overflow: Entity<Popover>,
    capacity: usize,
    /// How hostnames in titles are shortened, for display only.
    names: nsn_term::hostname::HostnameStrip,
    /// The New Tab button right after the last tab, with its shortcut, when
    /// the strip shows one (GNOME, where the tabs share the header bar).
    new_tab: Option<NewTabButton>,
}

impl TabStrip {
    /// Create an empty tab strip and its overflow menu.
    #[must_use]
    pub fn new(skin: Skin, theme: Theme, cx: &mut Context<Self>) -> Self {
        let overflow = cx.new(|popover_cx| {
            Popover::new(
                "tab-overflow",
                "0 more tabs",
                "Tab overflow",
                size(px(240.), px(40.)),
                theme,
                popover_cx,
            )
            .with_kind(PopoverKind::Menu)
        });
        Self {
            skin,
            theme,
            tabs: Vec::new(),
            active: None,
            hovered: None,
            drop: None,
            focus: cx.focus_handle().tab_stop(true),
            overflow,
            capacity: UNMEASURED_CAPACITY,
            names: nsn_term::hostname::HostnameStrip::default(),
            new_tab: None,
        }
    }

    /// Show a New Tab button right after the last tab, with `shortcut` in its
    /// tooltip, or none. A click emits [`TabStripEvent::NewTab`].
    pub fn set_new_tab_button(&mut self, button: Option<NewTabButton>, cx: &mut Context<Self>) {
        if self.new_tab != button {
            self.new_tab = button;
            cx.notify();
        }
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.overflow
            .update(cx, |popover, cx| popover.set_theme(theme, cx));
        cx.notify();
    }

    /// Shorten the hostnames in tab titles with `names`; the titles kept are not changed.
    pub fn set_hostname_strip(
        &mut self,
        names: nsn_term::hostname::HostnameStrip,
        cx: &mut Context<Self>,
    ) {
        self.names = names;
        cx.notify();
    }

    /// All tab data, including overflow entries.
    #[must_use]
    pub fn tabs(&self) -> &[TabData] {
        &self.tabs
    }

    /// The menu of the tabs that did not fit in the strip.
    #[must_use]
    pub fn overflow_menu(&self) -> Entity<Popover> {
        self.overflow.clone()
    }

    /// How many tabs did not fit in the strip at the last render and are in
    /// its overflow menu.
    #[must_use]
    pub fn overflow_count(&self) -> usize {
        self.tabs.len().saturating_sub(self.visible_ids().len())
    }

    /// The active tab identifier.
    #[must_use]
    pub const fn active_id(&self) -> Option<u64> {
        self.active
    }

    /// The active tab's data.
    #[must_use]
    pub fn active_tab(&self) -> Option<&TabData> {
        self.active
            .and_then(|id| self.tabs.iter().find(|tab| tab.id == id))
    }

    /// Add and select a tab.
    pub fn add(&mut self, tab: TabData, cx: &mut Context<Self>) {
        let id = tab.id;
        self.tabs.push(tab);
        self.active = Some(id);
        self.rebuild_overflow(cx);
        cx.emit(TabStripEvent::Selected(id));
        cx.notify();
    }

    /// Select a tab by identifier.
    pub fn select(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.active == Some(id) || !self.tabs.iter().any(|tab| tab.id == id) {
            return;
        }
        self.active = Some(id);
        self.rebuild_overflow(cx);
        cx.emit(TabStripEvent::Selected(id));
        cx.notify();
    }

    /// Close a tab and emit [`TabStripEvent::LastTabClosed`] when none remain.
    pub fn close(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let was_active = self.active == Some(id);
        self.tabs.remove(index);
        if self.hovered == Some(id) {
            self.hovered = None;
        }
        let new_active = if was_active {
            self.tabs
                .get(index)
                .or_else(|| self.tabs.get(index.saturating_sub(1)))
                .map(|tab| tab.id)
        } else {
            self.active
        };
        self.active = new_active;
        self.rebuild_overflow(cx);
        cx.emit(TabStripEvent::Closed(id));
        if self.tabs.is_empty() {
            self.active = None;
            cx.emit(TabStripEvent::LastTabClosed);
        } else if was_active && let Some(active) = new_active {
            cx.emit(TabStripEvent::Selected(active));
        }
        cx.notify();
    }

    /// Take a tab out of the strip without closing it: the shell moves it to
    /// another window. The neighbouring tab is selected, and neither
    /// [`TabStripEvent::Closed`] nor [`TabStripEvent::LastTabClosed`] is emitted.
    pub fn detach(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let was_active = self.active == Some(id);
        self.tabs.remove(index);
        if was_active {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| self.tabs.get(index.saturating_sub(1)))
                .map(|tab| tab.id);
        }
        self.rebuild_overflow(cx);
        if was_active && let Some(active) = self.active {
            cx.emit(TabStripEvent::Selected(active));
        }
        cx.notify();
    }

    /// Put a tab at `index` (the end when it is past it) without selecting it,
    /// for a tab that came out of a split.
    pub fn insert(&mut self, tab: TabData, index: usize, cx: &mut Context<Self>) {
        let index = index.min(self.tabs.len());
        self.tabs.insert(index, tab);
        self.rebuild_overflow(cx);
        cx.notify();
    }

    /// Move tab `id` so it is at position `index` of the strip, and emit
    /// [`TabStripEvent::Moved`] when that changes anything.
    pub fn move_to(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        let Some(from) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let to = index.min(self.tabs.len() - 1);
        if from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.rebuild_overflow(cx);
        cx.emit(TabStripEvent::Moved { id, index: to });
        cx.notify();
    }

    /// Whether a drop indicator shows between tabs now.
    #[must_use]
    pub const fn drop_indicator_shown(&self) -> bool {
        self.drop.is_some()
    }

    /// Select tab `id`, as a right-click does, and ask the shell to open its
    /// menu at `position`.
    pub fn open_menu(&mut self, id: u64, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.tabs.iter().any(|tab| tab.id == id) {
            return;
        }
        self.select(id, cx);
        cx.emit(TabStripEvent::ContextMenu { id, position });
    }

    /// The pointer moved with tab `dragged` over tab `target`'s `bounds`: show
    /// where the drop would land, or nothing when the pointer left the tab or
    /// the drop would not move it.
    fn note_drag_over(
        &mut self,
        target: u64,
        event: &DragMoveEvent<TabDrag>,
        cx: &mut Context<Self>,
    ) {
        let dragged = event.drag(cx).id;
        let over = event.bounds.contains(&event.event.position) && dragged != target;
        let now = over.then(|| TabDrop {
            target,
            after: event.event.position.x > event.bounds.center().x,
        });
        if now.is_some() {
            if now != self.drop {
                self.drop = now;
                cx.notify();
            }
        } else if self.drop.is_some_and(|drop| drop.target == target) {
            self.drop = None;
            cx.notify();
        }
    }

    /// Tab `dragged` was dropped on tab `target`: it takes the place the
    /// indicator showed.
    fn drop_on(&mut self, target: u64, dragged: u64, cx: &mut Context<Self>) {
        let after = self
            .drop
            .take()
            .is_some_and(|drop| drop.target == target && drop.after);
        let (Some(from), Some(over)) = (
            self.tabs.iter().position(|tab| tab.id == dragged),
            self.tabs.iter().position(|tab| tab.id == target),
        ) else {
            return;
        };
        let mut to = over + usize::from(after);
        if from < to {
            to -= 1;
        }
        self.move_to(dragged, to, cx);
        cx.notify();
    }

    /// Select the next tab, wrapping at the end.
    pub fn next(&mut self, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    /// Select the previous tab, wrapping at the start.
    pub fn previous(&mut self, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    /// Select a one-based tab number from 1 through 9.
    pub fn go_to(&mut self, number: u8, cx: &mut Context<Self>) {
        if number == 0 {
            return;
        }
        if let Some(tab) = self.tabs.get(usize::from(number - 1)) {
            let id = tab.id;
            self.select(id, cx);
        }
    }

    /// Select the last tab.
    pub fn go_to_last(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.last().map(|tab| tab.id) {
            self.select(id, cx);
        }
    }

    /// Update live state and optional actual error or exit detail.
    pub fn set_state(
        &mut self,
        id: u64,
        state: TabConnectionState,
        detail: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.state = state;
            tab.detail = detail;
            cx.notify();
        }
    }

    /// Show or hide the multi-send link on tab `id`.
    pub fn set_multi_send(&mut self, id: u64, on: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
            && tab.multi_send != on
        {
            tab.multi_send = on;
            cx.notify();
        }
    }

    /// Update a title supplied by the local process.
    pub fn set_title(&mut self, id: u64, title: SharedString, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
            && !title.is_empty()
        {
            tab.title = title;
            self.rebuild_overflow(cx);
            cx.notify();
        }
    }

    /// Project tab-list roles, names, state glyphs, and close names.
    #[must_use]
    pub fn accessibility(&self) -> TabStripAccessibility {
        TabStripAccessibility {
            role: Role::TabList,
            label: SharedString::new_static("Terminal tabs"),
            tabs: self
                .tabs
                .iter()
                .map(|tab| TabAccessibility {
                    id: tab.id,
                    role: Role::Tab,
                    label: SharedString::from(format!("{}, {}", tab.title, tab.state.label())),
                    selected: self.active == Some(tab.id),
                    state_icon: tab.state.icon(),
                    close_label: SharedString::from(format!("Close {}", tab.title)),
                    drag_label: SharedString::from(format!(
                        "Drag {} to reorder or split",
                        tab.title
                    )),
                    close_shown: self.shows_close(tab.id),
                })
                .collect(),
        }
    }

    /// Whether tab `id` shows its close button: the active tab always, another
    /// only while the pointer is over it.
    fn shows_close(&self, id: u64) -> bool {
        self.active == Some(id) || self.hovered == Some(id)
    }

    /// The pointer entered (`hovered`) or left tab `id`.
    fn note_hover(&mut self, id: u64, hovered: bool, cx: &mut Context<Self>) {
        let now = if hovered {
            Some(id)
        } else if self.hovered == Some(id) {
            None
        } else {
            self.hovered
        };
        if now != self.hovered {
            self.hovered = now;
            cx.notify();
        }
    }

    /// Whether focus is currently in this tab strip or its overflow menu.
    pub(crate) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        if self.focus.is_focused(window) {
            return true;
        }
        let overflow = self.overflow.read(cx);
        overflow.focused_item(window).is_some() || overflow.anchor_focus_handle().is_focused(window)
    }

    fn step(&mut self, direction: i32, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let current = self
            .active
            .and_then(|id| self.tabs.iter().position(|tab| tab.id == id))
            .unwrap_or(0);
        let next = if direction < 0 {
            current.checked_sub(1).unwrap_or(self.tabs.len() - 1)
        } else {
            (current + 1) % self.tabs.len()
        };
        let id = self.tabs[next].id;
        self.select(id, cx);
    }

    fn visible_ids(&self) -> Vec<u64> {
        let mut visible = self
            .tabs
            .iter()
            .take(self.capacity)
            .map(|tab| tab.id)
            .collect::<Vec<_>>();
        if let Some(active) = self.active
            && !visible.contains(&active)
            && let Some(last) = visible.last_mut()
        {
            *last = active;
        }
        visible
    }

    fn rebuild_overflow(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_ids();
        let hidden = self
            .tabs
            .iter()
            .filter(|tab| !visible.contains(&tab.id))
            .cloned()
            .collect::<Vec<_>>();
        let count = hidden.len();
        let this = cx.weak_entity();
        let theme = self.theme;
        let height = u16::try_from(count + 1)
            .unwrap_or(1)
            .saturating_mul(self.theme.spacing.space_6);
        self.overflow = cx.new(|popover_cx| {
            Popover::new(
                "tab-overflow",
                format!("{count} more tabs"),
                "Tab overflow",
                size(
                    px(f32::from(theme.spacing.space_4 * 16)),
                    px(f32::from(height)),
                ),
                theme,
                popover_cx,
            )
            .with_kind(PopoverKind::Menu)
            .with_anchor_text(format!("+{count}"))
            .with_anchor_variant(ButtonVariant::Quiet)
            .with_items(hidden.into_iter().map(|tab| {
                let id = tab.id;
                PopoverItem::new(tab.title.clone(), popover_cx, {
                    let this = this.clone();
                    move |_window, cx| {
                        let _ = this.update(cx, |tabs, cx| tabs.select(id, cx));
                    }
                })
                .with_secondary_click({
                    let this = this.clone();
                    move |position, _window, cx| {
                        let _ = this.update(cx, |tabs, cx| tabs.open_menu(id, position, cx));
                    }
                })
            }))
        });
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "left" => {
                cx.stop_propagation();
                self.previous(cx);
            }
            "right" => {
                cx.stop_propagation();
                self.next(cx);
            }
            "home" => {
                cx.stop_propagation();
                self.go_to(1, cx);
            }
            "end" => {
                cx.stop_propagation();
                if let Some(tab) = self.tabs.last() {
                    let id = tab.id;
                    self.select(id, cx);
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_lines)]
    fn tab_element(&self, tab: &TabData, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let selected = self.active == Some(tab.id);
        let id = tab.id;
        let focus = self.focus.clone();
        let close_label = format!("Close {}", tab.title);
        let title = SharedString::from(self.names.apply(&tab.title));
        let tooltip = tab.title.clone();
        let height = match self.skin {
            Skin::MacOs => theme.size.capsule.saturating_sub(8),
            Skin::Windows11 => theme.size.header.saturating_sub(8),
            Skin::Gnome => theme.size.header.saturating_sub(10),
        };
        // The active tab is a subtle fill, never a saturated one; on Windows it
        // takes the content's colour so it joins the content card.
        let background = match (self.skin, selected) {
            (_, false) => None,
            (Skin::Windows11, true) => Some(colors.bg.content),
            (Skin::MacOs | Skin::Gnome, true) => Some(colors.bg.active),
        };
        let radius = match self.skin {
            Skin::MacOs => theme.radius.capsule,
            Skin::Windows11 | Skin::Gnome => theme.radius.control,
        };
        let drag = TabDrag {
            id,
            title: tab.title.clone(),
        };
        let drag_title = tab.title.clone();
        let drop = self.drop.filter(|drop| drop.target == id);
        let close_side = px(f32::from(height.saturating_sub(8).max(16)));
        let glyph = icon_size(theme.typography.caption);
        div()
            .id(("terminal-tab", id))
            .debug_selector(move || format!("terminal-tab-{id}"))
            .role(Role::Tab)
            .aria_label(format!("{}, {}", tab.title, tab.state.label()))
            .aria_description("Drag to reorder, or onto the terminal area to split")
            .aria_selected(selected)
            .when(selected, StatefulInteractiveElement::aria_active_descendant)
            .tooltip(move |_window, cx| Tooltip::view(tooltip.clone(), theme, cx))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_1) + 2.))
            .h(px(f32::from(height)))
            .min_w(px(f32::from(theme.size.tab_min)))
            .max_w(px(f32::from(theme.size.tab_max)))
            // In the GNOME header each tab asks for its full width and all
            // shrink together when crowded, so the space they leave moves
            // the window.
            .when(self.skin == Skin::Gnome, |tab| {
                tab.flex_basis(px(f32::from(theme.size.tab_max)))
                    .flex_shrink(1.)
            })
            .pl(px(f32::from(theme.spacing.space_3)))
            .pr(px(f32::from(theme.spacing.space_1)))
            .map(|tab| match self.skin {
                Skin::Windows11 => tab.rounded_t(px(f32::from(radius))),
                Skin::MacOs | Skin::Gnome => tab.rounded(px(f32::from(radius))),
            })
            .when_some(background, |tab, background| tab.bg(gpui_color(background)))
            .text_color(gpui_color(if selected {
                colors.fg.text
            } else {
                colors.fg.muted
            }))
            .when(selected, |tab| tab.font_weight(gpui::FontWeight::MEDIUM))
            .when(!selected, |tab| {
                tab.hover(move |style| {
                    style
                        .bg(gpui_color(colors.bg.hover))
                        .text_color(gpui_color(colors.fg.text))
                })
                .active(move |style| style.bg(gpui_color(colors.bg.active)))
            })
            .relative()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
                this.note_hover(id, *hovered, cx);
            }))
            .on_drag(drag, move |_drag, _offset, _window, cx| {
                cx.new(|_| DragPreview::new(drag_title.clone(), theme))
            })
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<TabDrag>, _window, cx| {
                    this.note_drag_over(id, event, cx);
                }),
            )
            .on_drop(cx.listener(move |this, dragged: &TabDrag, _window, cx| {
                this.drop_on(id, dragged.id, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.open_menu(id, event.position, cx);
                }),
            )
            // A tab is not part of a header's window-move area (GNOME); the
            // tab's own click and drag see the press first.
            .on_mouse_down(MouseButton::Left, |_event, _window, cx| {
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _event, window, cx| {
                window.focus(&focus, cx);
                this.select(id, cx);
            }))
            // A middle click closes the tab, as in browsers and other terminals.
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.close(id, cx);
                }),
            )
            .child(
                div()
                    .id(("tab-state", id))
                    .role(Role::Image)
                    .aria_label(tab.state.label())
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(Icon::new(
                        tab.state.icon(),
                        glyph,
                        gpui_color(tab.state.color(&theme)),
                    )),
            )
            .child(div().flex_1().min_w_0().truncate().child(title))
            .when(tab.multi_send, |strip_tab| {
                strip_tab.child(
                    div()
                        .id(("tab-multi-send", id))
                        .debug_selector(move || format!("tab-multi-send-{id}"))
                        .role(Role::Image)
                        .aria_label("Multi-send is on")
                        .flex()
                        .flex_none()
                        .items_center()
                        .child(Icon::new(IconName::Link, glyph, gpui_color(colors.link))),
                )
            })
            .child(self.close_slot(id, close_label, close_side, cx))
            .children(drop.map(|drop| {
                let line =
                    drop_line(theme, true).debug_selector(|| "tab-drop-indicator".to_owned());
                if drop.after {
                    line.right(px(-3.))
                } else {
                    line.left(px(-3.))
                }
            }))
            .into_any_element()
    }

    /// The tab's close button, shown on the active and the hovered tab. The
    /// slot keeps its width, so a title does not move when the button appears.
    fn close_slot(
        &self,
        id: u64,
        label: String,
        side: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(side)
            .when(self.shows_close(id), |slot| {
                slot.child(
                    Button::icon(("close-tab", id), IconName::Close, label, theme)
                        .variant(ButtonVariant::Quiet)
                        .height(side)
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.close(id, cx);
                        })),
                )
            })
            .into_any_element()
    }

    /// The New Tab button after the last tab ([`Self::set_new_tab_button`]).
    fn new_tab_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shortcut = self.new_tab.clone()?.shortcut;
        let button = Button::icon("strip-new-tab", IconName::Plus, "New Tab", self.theme)
            .variant(ButtonVariant::Quiet)
            .shortcut(shortcut)
            .on_click(cx.listener(|_this, _event, _window, cx| {
                cx.emit(TabStripEvent::NewTab);
            }));
        // Not part of the header's window-move area.
        Some(
            div()
                .id("strip-new-tab-hold")
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_event, _window, cx| {
                    cx.stop_propagation();
                })
                .child(button)
                .into_any_element(),
        )
    }

    /// How many tabs fit in `width` before the rest overflow into the menu.
    fn capacity_for(&self, width: Pixels) -> usize {
        let theme = self.theme;
        let per_tab = f32::from(theme.size.tab_min + theme.spacing.space_1);
        let new_tab = if self.new_tab.is_some() {
            theme.size.icon_button + theme.spacing.space_1
        } else {
            0
        };
        let reserve = f32::from(theme.size.icon_button + theme.spacing.space_2 + new_tab);
        let usable = f32::from(width) - reserve;
        // A partial tab does not fit.
        let mut fits = 0;
        let mut used = per_tab;
        while used <= usable {
            fits += 1;
            used += per_tab;
        }
        fits.max(1)
    }
}

impl EventEmitter<TabStripEvent> for TabStrip {}

impl Render for TabStrip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let visible = self.visible_ids();
        let overflow_count = self.tabs.len().saturating_sub(visible.len());
        let this = cx.weak_entity();
        let capacity = self.capacity;
        // Measure the space the skin gives the strip; when a different number
        // of tabs fits, render again with the new split.
        let measure = canvas(
            move |bounds, window, cx| {
                let changed = this
                    .update(cx, |strip, cx| {
                        let fits = strip.capacity_for(bounds.size.width);
                        let changed = fits != capacity;
                        if changed {
                            strip.capacity = fits;
                            strip.rebuild_overflow(cx);
                            cx.notify();
                        }
                        changed
                    })
                    .unwrap_or(false);
                // A notification made while the frame is drawn does not draw
                // another; ask for one once this frame is done.
                if changed {
                    window.defer(cx, |window, _cx| window.refresh());
                }
            },
            |_bounds, (), _window, _cx| {},
        )
        .absolute()
        .size_full();
        let list = div()
            .flex()
            .flex_row()
            .items_center()
            .min_w_0()
            .gap(px(f32::from(theme.spacing.space_1)))
            .when(self.skin == Skin::MacOs, |list| {
                list.h(px(f32::from(theme.size.capsule)))
                    .px(px(f32::from(theme.spacing.space_1)))
                    .rounded(px(f32::from(theme.radius.capsule)))
                    .border_1()
                    .border_color(gpui_color(colors.border.normal))
                    .bg(gpui_color(colors.bg.panel))
            })
            .when(self.skin == Skin::Windows11, |list| {
                list.h_full().items_end()
            })
            .when(self.skin == Skin::Gnome, gpui::Styled::w_full)
            .children(
                self.tabs
                    .iter()
                    .filter(|tab| visible.contains(&tab.id))
                    .map(|tab| self.tab_element(tab, cx))
                    .collect::<Vec<_>>(),
            )
            .when(overflow_count > 0, |list| list.child(self.overflow.clone()))
            .children(self.new_tab_button(cx));
        div()
            .id("tab-strip")
            .role(Role::TabList)
            .aria_label("Terminal tabs")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _window, cx| {
                this.on_key_down(event, cx);
            }))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .size_full()
            .min_w_0()
            .when(self.skin == Skin::MacOs, gpui::Styled::justify_center)
            .rounded(px(f32::from(theme.radius.control)))
            .focus_visible(move |style| style.shadow(gpui_focus_ring(theme)))
            .text_size(px(f32::from(theme.typography.body)))
            .child(measure)
            .child(list)
    }
}
