//! The shared context menu (`docs/06` §7, §10).
//!
//! Every right-click menu, and every drawn menu that is not a chrome dropdown,
//! is a [`ContextMenu`]: feature code declares the items ([`ContextMenuItem`]:
//! entries, separators, checked entries and submenus) and where the menu opens
//! ([`MenuPlacement`]); the widget draws them from the tokens, places and clamps
//! them, runs the keyboard and pointer rules and reports the menu roles.
//!
//! Items built from actions come from [`crate::skin::actions::context_items`],
//! so a context menu shows the same labels, chords and enabled states as the
//! menu bar. At the pinned GPUI revision macOS has no native popup menu
//! (`WindowKind::AnchoredPopup` is refused there), so this drawn menu is used
//! on every platform (`docs/02` §7).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Bounds, Context, ElementId, EventEmitter, FocusHandle, KeyDownEvent,
    MouseDownEvent, Pixels, Point, Render, Role, ScrollHandle, SharedString, Toggled, WeakEntity,
    Window, WindowId, anchored, deferred, div, point, prelude::*, px, size,
};

use crate::tokens::Theme;
use crate::widgets::{Icon, IconName, focus_deferred, gpui_color, gpui_shadow};

type Select = Rc<dyn Fn(&mut Window, &mut App)>;

/// One item of a context menu: an entry, a submenu or a separator.
pub struct ContextMenuItem {
    kind: ItemKind,
}

enum ItemKind {
    Entry {
        id: SharedString,
        label: SharedString,
        accelerator: Option<SharedString>,
        enabled: bool,
        danger: bool,
        checked: Option<bool>,
        on_select: Select,
    },
    Submenu {
        id: SharedString,
        label: SharedString,
        enabled: bool,
        items: Vec<ContextMenuItem>,
    },
    Separator,
}

impl ContextMenuItem {
    /// An entry that runs `on_select` when chosen. `id` names it for tests and
    /// element ids; an entry built from an action uses the action's name.
    pub fn entry(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            kind: ItemKind::Entry {
                id: id.into(),
                label: label.into(),
                accelerator: None,
                enabled: true,
                danger: false,
                checked: None,
                on_select: Rc::new(on_select),
            },
        }
    }

    /// A row that opens `items` beside it.
    pub fn submenu(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        items: impl IntoIterator<Item = Self>,
    ) -> Self {
        Self {
            kind: ItemKind::Submenu {
                id: id.into(),
                label: label.into(),
                enabled: true,
                items: items.into_iter().collect(),
            },
        }
    }

    /// A line between groups of items.
    #[must_use]
    pub const fn separator() -> Self {
        Self {
            kind: ItemKind::Separator,
        }
    }

    /// Show a shortcut, right-aligned, and report it to assistive technology.
    /// A submenu row or a separator has none.
    #[must_use]
    pub fn with_accelerator(mut self, accelerator: impl Into<SharedString>) -> Self {
        if let ItemKind::Entry {
            accelerator: slot, ..
        } = &mut self.kind
        {
            *slot = Some(accelerator.into());
        }
        self
    }

    /// Show the item disabled: muted, skipped by the arrow keys and unable to run.
    #[must_use]
    pub const fn with_enabled(mut self, enabled: bool) -> Self {
        match &mut self.kind {
            ItemKind::Entry { enabled: slot, .. } | ItemKind::Submenu { enabled: slot, .. } => {
                *slot = enabled;
            }
            ItemKind::Separator => {}
        }
        self
    }

    /// Show the entry in the danger colour: it destroys something (Delete).
    #[must_use]
    pub const fn with_danger(mut self) -> Self {
        if let ItemKind::Entry { danger, .. } = &mut self.kind {
            *danger = true;
        }
        self
    }

    /// Whether the entry is shown in the danger colour.
    #[must_use]
    pub const fn is_danger(&self) -> bool {
        matches!(&self.kind, ItemKind::Entry { danger: true, .. })
    }

    /// Make the entry a check item (`menuitemcheckbox`) and set its state.
    #[must_use]
    pub const fn with_checked(mut self, checked: bool) -> Self {
        if let ItemKind::Entry { checked: slot, .. } = &mut self.kind {
            *slot = Some(checked);
        }
        self
    }

    /// The item's id; a separator has none.
    #[must_use]
    pub const fn id(&self) -> Option<&SharedString> {
        match &self.kind {
            ItemKind::Entry { id, .. } | ItemKind::Submenu { id, .. } => Some(id),
            ItemKind::Separator => None,
        }
    }

    /// The visible label, which is also the accessible name.
    #[must_use]
    pub const fn label(&self) -> Option<&SharedString> {
        match &self.kind {
            ItemKind::Entry { label, .. } | ItemKind::Submenu { label, .. } => Some(label),
            ItemKind::Separator => None,
        }
    }

    /// The shortcut text, if the entry shows one.
    #[must_use]
    pub const fn accelerator(&self) -> Option<&SharedString> {
        match &self.kind {
            ItemKind::Entry { accelerator, .. } => accelerator.as_ref(),
            _ => None,
        }
    }

    /// Whether the item can be chosen. A separator cannot.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        match &self.kind {
            ItemKind::Entry { enabled, .. } | ItemKind::Submenu { enabled, .. } => *enabled,
            ItemKind::Separator => false,
        }
    }

    /// The check state of a check item.
    #[must_use]
    pub const fn checked(&self) -> Option<bool> {
        match &self.kind {
            ItemKind::Entry { checked, .. } => *checked,
            _ => None,
        }
    }

    /// Whether the item is a separator.
    #[must_use]
    pub const fn is_separator(&self) -> bool {
        matches!(self.kind, ItemKind::Separator)
    }

    /// The items of a submenu row.
    #[must_use]
    pub fn submenu_items(&self) -> Option<&[Self]> {
        match &self.kind {
            ItemKind::Submenu { items, .. } => Some(items),
            _ => None,
        }
    }

    fn accessibility(&self, highlighted: bool, expanded: bool) -> MenuItemAccessibility {
        MenuItemAccessibility {
            role: match &self.kind {
                ItemKind::Entry {
                    checked: Some(_), ..
                } => Role::MenuItemCheckBox,
                ItemKind::Entry { .. } | ItemKind::Submenu { .. } => Role::MenuItem,
                ItemKind::Separator => Role::Splitter,
            },
            name: self.label().cloned().unwrap_or_default(),
            enabled: self.is_enabled(),
            checked: self.checked(),
            shortcut: self.accelerator().cloned(),
            submenu: self.submenu_items().map(|_| expanded),
            highlighted,
        }
    }
}

/// Where a context menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuPlacement {
    /// At the pointer, as a right-click menu: its top-left corner on the point,
    /// moving to the other side of the point where the window has no room.
    Pointer(Point<Pixels>),
    /// Under a control (its bounds in the window), or above it when there is no
    /// room below.
    Below(Bounds<Pixels>),
}

/// The colour of an item's text: muted when disabled, the danger colour for an
/// item that destroys something, else the text colour.
fn item_color(item: &ContextMenuItem, theme: Theme) -> crate::tokens::Color {
    let colors = theme.colors;
    if !item.is_enabled() {
        colors.fg.muted
    } else if item.is_danger() {
        colors.danger
    } else {
        colors.fg.text
    }
}

/// What a [`ContextMenu`] reports to its owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextMenuEvent {
    /// The menu closed: an item ran, Escape or Tab, or a click outside it.
    Closed,
}

/// One row as assistive technology sees it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuItemAccessibility {
    /// [`Role::MenuItem`], [`Role::MenuItemCheckBox`], or [`Role::Splitter`] for a separator.
    pub role: Role,
    /// The accessible name (empty for a separator).
    pub name: SharedString,
    /// Whether the item can be chosen.
    pub enabled: bool,
    /// The check state of a check item.
    pub checked: Option<bool>,
    /// The shortcut reported as `aria-keyshortcuts`.
    pub shortcut: Option<SharedString>,
    /// For a row that opens a submenu, whether the submenu is open.
    pub submenu: Option<bool>,
    /// Whether the row is the keyboard's current row in its level.
    pub highlighted: bool,
}

/// The open menu as assistive technology sees it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContextMenuAccessibility {
    /// Whether the menu is open.
    pub open: bool,
    /// The accessible name of the menu ([`Role::Menu`]).
    pub label: SharedString,
    /// The open levels: the menu itself, then each open submenu.
    pub levels: Vec<Vec<MenuItemAccessibility>>,
}

#[derive(Default)]
struct ContextMenuCoordinator {
    open: HashMap<WindowId, WeakEntity<ContextMenu>>,
}

impl gpui::Global for ContextMenuCoordinator {}

/// Close the context menu open in this window, leaving the keyboard where it
/// is. A modal or popover that opens calls it: one overlay at a time.
pub(crate) fn close_context_menu(window: &mut Window, cx: &mut App) {
    let window_id = window.window_handle().window_id();
    let open = cx
        .try_global::<ContextMenuCoordinator>()
        .and_then(|coordinator| coordinator.open.get(&window_id).cloned())
        .and_then(|weak| weak.upgrade());
    if let Some(open) = open {
        open.update(cx, |menu, cx| menu.finish(false, window, cx));
    }
}

/// Which way the keyboard moves the highlight.
#[derive(Clone, Copy)]
enum Step {
    Next,
    Previous,
    First,
    Last,
}

/// A drawn context menu with submenus.
///
/// One per window is open at a time: opening it closes any other context menu
/// and any popover of the window, and opening a modal or a popover closes it.
/// It takes the keyboard while open and gives it back to the element that had
/// it when an item runs or Escape closes it; a click outside closes it and
/// leaves the keyboard where the click put it.
pub struct ContextMenu {
    id: ElementId,
    this: WeakEntity<Self>,
    theme: Theme,
    label: SharedString,
    items: Vec<ContextMenuItem>,
    placement: MenuPlacement,
    open: bool,
    /// The row of each open submenu, outermost first.
    path: Vec<usize>,
    /// The highlighted row of each open level: the menu, then each submenu.
    highlighted: Vec<Option<usize>>,
    focus: FocusHandle,
    restore: Option<FocusHandle>,
    /// Each level's panel, for its bounds and its rows' bounds.
    panels: Vec<ScrollHandle>,
    focus_generation: Rc<Cell<u64>>,
}

impl EventEmitter<ContextMenuEvent> for ContextMenu {}

impl ContextMenu {
    /// A closed menu styled by `theme`.
    pub fn new(id: impl Into<ElementId>, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self {
            id: id.into(),
            this: cx.weak_entity(),
            theme,
            label: SharedString::default(),
            items: Vec::new(),
            placement: MenuPlacement::Pointer(Point::default()),
            open: false,
            path: Vec::new(),
            highlighted: Vec::new(),
            focus: cx.focus_handle(),
            restore: None,
            panels: Vec::new(),
            focus_generation: Rc::new(Cell::new(0)),
        }
    }

    /// Open the menu named `label` with `items` at `placement`, replacing what
    /// it showed. No row is highlighted until the pointer or an arrow key
    /// picks one.
    pub fn open(
        &mut self,
        label: impl Into<SharedString>,
        items: Vec<ContextMenuItem>,
        placement: MenuPlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::widgets::popover::close_active_popover(window, cx);
        let window_id = window.window_handle().window_id();
        let previous = cx
            .try_global::<ContextMenuCoordinator>()
            .and_then(|coordinator| coordinator.open.get(&window_id).cloned())
            .and_then(|weak| weak.upgrade())
            .filter(|previous| previous.entity_id() != self.this.entity_id());
        if let Some(previous) = previous {
            previous.update(cx, |menu, cx| menu.finish(false, window, cx));
        }
        if !self.open {
            self.restore = window.focused(cx);
        }
        self.label = label.into();
        self.items = items;
        self.placement = placement;
        self.open = true;
        self.path.clear();
        self.highlighted = vec![None];
        cx.default_global::<ContextMenuCoordinator>()
            .open
            .insert(window_id, self.this.clone());
        let generation = self.focus_generation.get().wrapping_add(1);
        self.focus_generation.set(generation);
        let current = self.focus_generation.clone();
        let this = self.this.clone();
        focus_deferred(&self.focus, window, cx, move |_cx| {
            this.upgrade().is_some() && current.get() == generation
        });
        cx.notify();
    }

    /// Open the submenu of the first-level row named `id`, as the pointer
    /// resting on it does. Returns whether the row exists, is enabled and has
    /// a submenu.
    pub fn expand(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let index = self.items.iter().position(|item| {
            item.id().is_some_and(|row| row == id) && item.submenu_items().is_some()
        });
        let Some(index) = index else {
            return false;
        };
        self.open_submenu(0, index, false);
        cx.notify();
        self.path.first() == Some(&index)
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    /// Close the menu and give the keyboard back to the element that had it.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(true, window, cx);
    }

    /// Whether the menu is open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// The menu's focus handle, which has the keyboard while it is open.
    #[must_use]
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The items of the menu itself (its first level).
    #[must_use]
    pub fn items(&self) -> &[ContextMenuItem] {
        &self.items
    }

    /// The bounds of each open level's panel, as of the last frame.
    #[must_use]
    pub fn panel_bounds(&self) -> Vec<Bounds<Pixels>> {
        self.panels
            .iter()
            .take(self.highlighted.len())
            .map(ScrollHandle::bounds)
            .collect()
    }

    /// The menu as assistive technology sees it.
    #[must_use]
    pub fn accessibility(&self) -> ContextMenuAccessibility {
        let levels = if self.open {
            (0..self.highlighted.len())
                .map(|level| {
                    self.level_items(level)
                        .iter()
                        .enumerate()
                        .map(|(index, item)| {
                            item.accessibility(
                                self.highlighted[level] == Some(index),
                                self.path.get(level) == Some(&index),
                            )
                        })
                        .collect()
                })
                .collect()
        } else {
            Vec::new()
        };
        ContextMenuAccessibility {
            open: self.open,
            label: self.label.clone(),
            levels,
        }
    }

    fn finish(&mut self, restore_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.path.clear();
        self.highlighted.clear();
        self.focus_generation
            .set(self.focus_generation.get().wrapping_add(1));
        let window_id = window.window_handle().window_id();
        if cx.has_global::<ContextMenuCoordinator>() {
            let coordinator = cx.global_mut::<ContextMenuCoordinator>();
            if coordinator
                .open
                .get(&window_id)
                .is_some_and(|open| open == &self.this)
            {
                coordinator.open.remove(&window_id);
            }
        }
        let restore = self.restore.take();
        if restore_focus && let Some(restore) = restore {
            window.focus(&restore, cx);
        }
        cx.emit(ContextMenuEvent::Closed);
        cx.notify();
    }

    fn level_items(&self, level: usize) -> &[ContextMenuItem] {
        let mut items = self.items.as_slice();
        for row in self.path.iter().take(level) {
            match items.get(*row).and_then(ContextMenuItem::submenu_items) {
                Some(sub) => items = sub,
                None => return &[],
            }
        }
        items
    }

    fn deepest(&self) -> usize {
        self.highlighted.len().saturating_sub(1)
    }

    fn move_highlight(&mut self, step: Step) {
        let level = self.deepest();
        let items = self.level_items(level);
        let selectable = items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.is_enabled())
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let (Some(first), Some(last)) = (selectable.first(), selectable.last()) else {
            return;
        };
        let current = self.highlighted[level];
        let next = match (step, current) {
            (Step::First, _) | (Step::Next, None) => *first,
            (Step::Last, _) | (Step::Previous, None) => *last,
            (Step::Next, Some(at)) => selectable
                .iter()
                .copied()
                .find(|index| *index > at)
                .unwrap_or(*first),
            (Step::Previous, Some(at)) => selectable
                .iter()
                .rev()
                .copied()
                .find(|index| *index < at)
                .unwrap_or(*last),
        };
        self.highlighted[level] = Some(next);
    }

    /// Highlight the next enabled item of the deepest level whose label starts
    /// with `letter`, after the highlighted one and wrapping.
    fn type_ahead(&mut self, letter: &str) {
        let level = self.deepest();
        let letter = letter.to_lowercase();
        let items = self.level_items(level);
        let start = self.highlighted[level].map_or(0, |index| index + 1);
        let count = items.len();
        let found = (0..count)
            .map(|offset| (start + offset) % count)
            .find(|index| {
                let item = &items[*index];
                item.is_enabled()
                    && item
                        .label()
                        .is_some_and(|label| label.to_lowercase().starts_with(&letter))
            });
        if let Some(index) = found {
            self.highlighted[level] = Some(index);
        }
    }

    /// Open the submenu of row `index` of `level`, closing anything deeper.
    fn open_submenu(&mut self, level: usize, index: usize, highlight_first: bool) {
        let enabled_submenu = self
            .level_items(level)
            .get(index)
            .is_some_and(|item| item.is_enabled() && item.submenu_items().is_some());
        if !enabled_submenu {
            return;
        }
        self.path.truncate(level);
        self.path.push(index);
        self.highlighted.truncate(level + 1);
        self.highlighted[level] = Some(index);
        self.highlighted.push(None);
        if highlight_first {
            self.move_highlight(Step::First);
        }
    }

    fn close_submenu(&mut self) {
        if self.path.pop().is_some() {
            self.highlighted.pop();
        }
    }

    /// What choosing row `index` of `level` does: open its submenu, or close
    /// the menu, give the keyboard back and run the entry. A disabled row does
    /// nothing.
    fn choose(&mut self, level: usize, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.level_items(level).get(index) else {
            return;
        };
        match &item.kind {
            ItemKind::Submenu { enabled: true, .. } => {
                self.open_submenu(level, index, true);
                cx.notify();
            }
            ItemKind::Entry {
                enabled: true,
                on_select,
                ..
            } => {
                let on_select = on_select.clone();
                self.finish(true, window, cx);
                // Run it once this update is over, so the entry may open
                // another menu, a popover or a modal.
                window.defer(cx, move |window, cx| on_select(window, cx));
            }
            _ => {}
        }
    }

    fn hover(&mut self, level: usize, index: usize, cx: &mut Context<Self>) {
        if !self.open || level >= self.highlighted.len() {
            return;
        }
        let item = self.level_items(level).get(index);
        let enabled = item.is_some_and(ContextMenuItem::is_enabled);
        let submenu = item.is_some_and(|item| item.submenu_items().is_some());
        if enabled && submenu {
            if self.path.get(level) != Some(&index) {
                self.open_submenu(level, index, false);
            }
        } else {
            self.path.truncate(level);
            self.highlighted.truncate(level + 1);
            self.highlighted[level] = enabled.then_some(index);
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        cx.stop_propagation();
        let level = self.deepest();
        match event.keystroke.key.as_str() {
            "down" => self.move_highlight(Step::Next),
            "up" => self.move_highlight(Step::Previous),
            "home" => self.move_highlight(Step::First),
            "end" => self.move_highlight(Step::Last),
            "right" => {
                if let Some(index) = self.highlighted[level] {
                    self.open_submenu(level, index, true);
                }
            }
            "left" => self.close_submenu(),
            "escape" => {
                if self.path.is_empty() {
                    self.close(window, cx);
                } else {
                    self.close_submenu();
                }
            }
            "tab" => self.close(window, cx),
            "enter" | "space" => {
                if let Some(index) = self.highlighted[level] {
                    self.choose(level, index, window, cx);
                }
            }
            key if !event.keystroke.modifiers.modified() && key.chars().count() == 1 => {
                self.type_ahead(key);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Whether `position` is inside one of the open panels.
    fn contains(&self, position: Point<Pixels>) -> bool {
        self.panel_bounds()
            .iter()
            .any(|bounds| bounds.contains(&position))
    }

    fn row(&self, level: usize, index: usize, item: &ContextMenuItem) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let spacing = theme.spacing;
        if item.is_separator() {
            return div()
                .id((self.id.clone(), format!("separator-{level}-{index}")))
                .role(Role::Splitter)
                .flex_none()
                .h(px(1.))
                .mx(px(f32::from(spacing.space_2)))
                .my(px(f32::from(spacing.space_1)))
                .bg(gpui_color(colors.border.normal))
                .into_any_element();
        }
        let enabled = item.is_enabled();
        let highlighted = self.highlighted.get(level) == Some(&Some(index));
        let expanded = self.path.get(level) == Some(&index);
        let text_color = item_color(item, theme);
        let glyph = crate::widgets::icon::icon_size(theme.typography.caption);
        let this = self.this.clone();
        let hover_this = self.this.clone();
        let mut row = div()
            .id((self.id.clone(), format!("item-{level}-{index}")))
            .role(match item.checked() {
                Some(_) => Role::MenuItemCheckBox,
                None => Role::MenuItem,
            })
            .aria_label(item.label().cloned().unwrap_or_default())
            .debug_selector({
                let label = item.label().cloned().unwrap_or_default();
                move || format!("menu-item:{label}")
            })
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(f32::from(spacing.space_2)))
            .h(px(f32::from(theme.size.menu_row)))
            .px(px(f32::from(spacing.space_2)))
            .rounded(px(f32::from(theme.radius.menu.min(theme.radius.control))))
            .text_color(gpui_color(text_color))
            .when(highlighted || expanded, |row| {
                row.bg(gpui_color(colors.bg.active))
            })
            .when(enabled, |row| {
                row.cursor_pointer()
                    .active(move |style| style.bg(gpui_color(colors.bg.active)))
            })
            .when(!enabled, |row| {
                row.a11y_synthetic_children(|builder| builder.parent_node().set_disabled())
            })
            .on_hover(move |hovered, _window, cx| {
                if *hovered {
                    let _ = hover_this.update(cx, |menu, cx| menu.hover(level, index, cx));
                }
            })
            .on_click(move |_event, window, cx| {
                let _ = this.update(cx, |menu, cx| menu.choose(level, index, window, cx));
            })
            // The check column: a check mark for a checked item, room for one in
            // every row of a menu that has check items.
            .child(
                div()
                    .flex_none()
                    .w(glyph)
                    .when(item.checked() == Some(true), |slot| {
                        slot.child(Icon::new(IconName::Check, glyph, gpui_color(text_color)))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(item.label().cloned().unwrap_or_default()),
            );
        if let Some(checked) = item.checked() {
            row = row.aria_toggled(Toggled::from(checked));
        }
        if let Some(accelerator) = item.accelerator() {
            row = row.aria_keyshortcuts(accelerator.clone()).child(
                div()
                    .flex_none()
                    .pl(px(f32::from(spacing.space_4)))
                    .text_size(px(f32::from(theme.typography.caption)))
                    .text_color(gpui_color(colors.fg.muted))
                    .child(accelerator.clone()),
            );
        }
        if item.submenu_items().is_some() {
            row = row.aria_expanded(expanded).child(Icon::new(
                IconName::ChevronRight,
                glyph,
                gpui_color(text_color),
            ));
        }
        row.into_any_element()
    }

    /// A thin thumb along the panel's right edge while the panel scrolls (it is
    /// taller than the window allows), so a menu cut at the window's edge reads
    /// as one to scroll. It is set against the scroll so it stays in view.
    fn scroll_thumb(&self, level: usize) -> Option<AnyElement> {
        let handle = &self.panels[level];
        let hidden = handle.max_offset().y;
        let view = handle.bounds().size.height;
        if hidden <= px(0.) || view <= px(0.) {
            return None;
        }
        let colors = self.theme.colors;
        let thumb = (view * (view / (view + hidden))).max(px(24.));
        let progress = (-handle.offset().y / hidden).clamp(0., 1.);
        let top = (view - thumb) * progress - handle.offset().y;
        Some(
            div()
                .absolute()
                .right(px(2.))
                .top(top)
                .w(px(4.))
                .h(thumb)
                .rounded(px(2.))
                .bg(gpui_color(colors.fg.muted.with_alpha(160)))
                .into_any_element(),
        )
    }

    fn panel(&self, level: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let margin = px(f32::from(theme.layout.overlay_margin));
        let viewport = window.viewport_size();
        let label = if level == 0 {
            self.label.clone()
        } else {
            self.path
                .get(level - 1)
                .and_then(|row| self.level_items(level - 1).get(*row))
                .and_then(ContextMenuItem::label)
                .cloned()
                .unwrap_or_default()
        };
        let rows = self
            .level_items(level)
            .iter()
            .enumerate()
            .map(|(index, item)| self.row(level, index, item))
            .collect::<Vec<_>>();
        let this = self.this.clone();
        let panel = div()
            .id((self.id.clone(), format!("panel-{level}")))
            .role(Role::Menu)
            .aria_label(label)
            .debug_selector(move || format!("context-menu-panel-{level}"))
            .occlude()
            .track_scroll(&self.panels[level])
            .on_mouse_down_out(move |event: &MouseDownEvent, window, cx| {
                let _ = this.update(cx, |menu, cx| {
                    if !menu.contains(event.position) {
                        menu.finish(false, window, cx);
                    }
                });
            })
            .flex()
            .flex_col()
            .min_w(px(f32::from(theme.size.tab_max)))
            .max_w((viewport.width - margin * 2.).max(px(0.)))
            .max_h((viewport.height - margin * 2.).max(px(0.)))
            .overflow_y_scroll()
            .relative()
            .p(px(f32::from(theme.spacing.space_1)))
            .rounded(px(f32::from(theme.radius.menu)))
            .border_1()
            .border_color(gpui_color(colors.border.normal))
            .bg(gpui_color(colors.bg.panel))
            .shadow(vec![gpui_shadow(theme.elevation.popover)])
            .text_color(gpui_color(colors.fg.text))
            .text_size(px(f32::from(theme.typography.body)))
            .when(level == 0, |panel| {
                panel
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key_down))
            })
            .children(rows)
            .children(self.scroll_thumb(level));
        let placed = if level == 0 {
            match self.placement {
                MenuPlacement::Pointer(position) => anchored().attach(
                    Bounds::new(position, size(px(0.), px(0.))),
                    Anchor::BottomRight,
                ),
                MenuPlacement::Below(bounds) => anchored().attach(bounds, Anchor::BottomLeft),
            }
        } else {
            let parent = &self.panels[level - 1];
            let row = self.path[level - 1];
            let panel = parent.bounds();
            if panel.size.width <= px(0.) {
                // The parent opened in this frame too and has no bounds yet:
                // hide the submenu for one frame rather than draw it in a
                // corner, and place it beside its row in the next.
                window.request_animation_frame();
                return div().into_any_element();
            }
            // Beside the parent panel's edge, level with the row that opened it.
            let bounds = parent.bounds_for_item(row).map_or(panel, |row| {
                let top = row.top() + parent.offset().y;
                Bounds::from_corners(
                    point(panel.left(), top),
                    point(panel.right(), top + row.size.height),
                )
            });
            // The submenu's first row lines up with the row that opened it.
            let inset = px(f32::from(theme.spacing.space_1) + 1.);
            anchored()
                .attach(bounds, Anchor::TopRight)
                .offset(point(px(0.), -inset))
        };
        placed
            .anchor(Anchor::TopLeft)
            .snap_to_window_with_margin(margin)
            .child(panel)
            .into_any_element()
    }
}

impl Render for ContextMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().id(self.id.clone());
        }
        let levels = self.highlighted.len();
        while self.panels.len() < levels {
            self.panels.push(ScrollHandle::new());
        }
        let panels = (0..levels)
            .map(|level| self.panel(level, window, cx))
            .collect::<Vec<_>>();
        // Above modals (priority 2) and popovers (3): a field in a modal has
        // a context menu too.
        div()
            .id(self.id.clone())
            .child(deferred(div().children(panels)).with_priority(4))
    }
}
