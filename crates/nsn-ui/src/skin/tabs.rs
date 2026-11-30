//! Data-driven tab list with state glyphs, closing, and overflow.

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Pixels, Render,
    Role, SharedString, Window, canvas, div, prelude::*, px, size,
};

use crate::tokens::{Skin, Theme};
use crate::widgets::{
    Button, ButtonVariant, Popover, PopoverItem, PopoverKind, Tooltip, gpui_color, gpui_focus_ring,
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
    /// The session could not start or broke.
    Failed,
    /// The session ended.
    Closed,
}

impl TabConnectionState {
    /// Human-readable connection status.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Connecting => "Connecting",
            Self::Prompting => "Waiting for your answer",
            Self::Connected => "Connected",
            Self::Failed => "Connection failed",
            Self::Closed => "Closed",
        }
    }

    /// Non-colour state signal drawn inside the tab.
    #[must_use]
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Connecting => "…",
            Self::Prompting => "?",
            Self::Connected => "✓",
            Self::Failed => "!",
            Self::Closed => "✕",
        }
    }
}

/// Display data for one terminal tab.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabData {
    /// Stable tab identifier.
    pub id: u64,
    /// Short terminal icon.
    pub icon: SharedString,
    /// Current tab title.
    pub title: SharedString,
    /// Live connection state.
    pub state: TabConnectionState,
    /// Optional actual process error or exit detail.
    pub detail: Option<SharedString>,
}

impl TabData {
    /// Create local-shell tab data with the standard terminal icon.
    #[must_use]
    pub fn new(id: u64, title: impl Into<SharedString>, state: TabConnectionState) -> Self {
        Self {
            id,
            icon: SharedString::new_static("›_"),
            title: title.into(),
            state,
            detail: None,
        }
    }

    /// Replace the terminal icon.
    #[must_use]
    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = icon.into();
        self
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
    /// Non-colour connection-state glyph.
    pub state_glyph: &'static str,
    /// Accessible name of the tab's close button.
    pub close_label: SharedString,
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
    focus: FocusHandle,
    overflow: Entity<Popover>,
    capacity: usize,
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
            focus: cx.focus_handle().tab_stop(true),
            overflow,
            capacity: UNMEASURED_CAPACITY,
        }
    }

    /// All tab data, including overflow entries.
    #[must_use]
    pub fn tabs(&self) -> &[TabData] {
        &self.tabs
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
                    state_glyph: tab.state.glyph(),
                    close_label: SharedString::from(format!("Close {}", tab.title)),
                })
                .collect(),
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
                PopoverItem::new(tab.title.clone(), popover_cx, {
                    let this = this.clone();
                    move |_window, cx| {
                        let _ = this.update(cx, |tabs, cx| tabs.select(tab.id, cx));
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

    fn tab_element(&self, tab: &TabData, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let selected = self.active == Some(tab.id);
        let id = tab.id;
        let focus = self.focus.clone();
        let state_color = match tab.state {
            TabConnectionState::Connected => colors.success,
            TabConnectionState::Failed => colors.danger,
            TabConnectionState::Closed | TabConnectionState::Prompting => colors.warning,
            TabConnectionState::Connecting => colors.fg.muted,
        };
        let close_label = format!("Close {}", tab.title);
        let title = tab.title.clone();
        let tooltip = tab.title.clone();
        let height = match self.skin {
            Skin::MacOs => theme.size.capsule.saturating_sub(8),
            Skin::Windows11 => theme.size.header.saturating_sub(8),
            Skin::Gnome => theme.size.header.saturating_sub(10),
        };
        let background = match (self.skin, selected) {
            (_, false) => None,
            (Skin::Windows11, true) => Some(colors.bg.panel),
            (Skin::MacOs | Skin::Gnome, true) => Some(colors.bg.selected_subtle),
        };
        let radius = match self.skin {
            Skin::MacOs => theme.radius.capsule,
            Skin::Windows11 | Skin::Gnome => theme.radius.control,
        };
        div()
            .id(("terminal-tab", id))
            .role(Role::Tab)
            .aria_label(format!("{}, {}", tab.title, tab.state.label()))
            .aria_selected(selected)
            .when(selected, StatefulInteractiveElement::aria_active_descendant)
            .tooltip(move |_window, cx| Tooltip::view(tooltip.clone(), theme, cx))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_1)))
            .h(px(f32::from(height)))
            .min_w(px(f32::from(theme.size.tab_min)))
            .max_w(px(f32::from(theme.size.tab_max)))
            .when(self.skin == Skin::Gnome, gpui::Styled::flex_1)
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
            .when(selected && self.skin != Skin::Windows11, |tab| {
                tab.border_1()
                    .border_color(gpui_color(colors.border.normal))
            })
            .hover(move |style| style.text_color(gpui_color(colors.fg.text)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _event, window, cx| {
                window.focus(&focus, cx);
                this.select(id, cx);
            }))
            .child(
                div()
                    .id(("tab-state", id))
                    .role(Role::Image)
                    .aria_label(tab.state.label())
                    .flex_none()
                    .text_color(gpui_color(state_color))
                    .child(tab.state.glyph()),
            )
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(
                Button::icon(("close-tab", id), "\u{2715}", close_label, theme)
                    .variant(ButtonVariant::Quiet)
                    .height(px(f32::from(height.saturating_sub(8).max(16))))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.close(id, cx);
                    })),
            )
            .into_any_element()
    }

    /// How many tabs fit in `width` before the rest overflow into the menu.
    fn capacity_for(&self, width: Pixels) -> usize {
        let theme = self.theme;
        let per_tab = f32::from(theme.size.tab_min + theme.spacing.space_1);
        let reserve = f32::from(theme.size.icon_button + theme.spacing.space_2);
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
            move |bounds, _window, cx| {
                let _ = this.update(cx, |strip, cx| {
                    let fits = strip.capacity_for(bounds.size.width);
                    if fits != capacity {
                        strip.capacity = fits;
                        strip.rebuild_overflow(cx);
                        cx.notify();
                    }
                });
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
            .when(overflow_count > 0, |list| list.child(self.overflow.clone()));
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
            .focus(move |style| style.shadow(vec![gpui_focus_ring(theme)]))
            .text_size(px(f32::from(theme.typography.body)))
            .child(measure)
            .child(list)
    }
}
