//! Anchored non-modal popovers with per-window coordination.

use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::panic::Location;
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Bounds, Context, Element, ElementId, FocusHandle, GlobalElementId,
    InspectorElementId, KeyDownEvent, LayoutId, Pixels, Point, Render, Role, ScrollHandle,
    SharedString, Size, WeakEntity, Window, WindowId, anchored, deferred, div, point, prelude::*,
    px,
};

use crate::tokens::Theme;
use crate::widgets::{ContentFactory, focus_deferred, gpui_color, gpui_shadow};

type SelectionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Keyboard behaviour for a popover.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PopoverKind {
    /// Arrow, Home, and End navigation among list items.
    List,
    /// List navigation plus Tab-closes-menu behaviour.
    Menu,
    /// Field- or action-oriented content without list-key handling.
    #[default]
    Details,
}

/// One focusable item rendered by a list- or menu-like popover.
pub struct PopoverItem {
    label: SharedString,
    group: Option<SharedString>,
    accelerator: Option<SharedString>,
    detail: Option<SharedString>,
    actions: Vec<ItemAction>,
    focus: FocusHandle,
    on_select: SelectionCallback,
}

/// A secondary action of one item: a small button in the row and, while the
/// row has focus, one or more keys. Unlike selecting the item, running it
/// leaves the popover open.
struct ItemAction {
    label: SharedString,
    keys: &'static [&'static str],
    run: SelectionCallback,
}

impl PopoverItem {
    /// Create an item with an accessible name and selection callback.
    pub fn new(
        label: impl Into<SharedString>,
        cx: &App,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            group: None,
            accelerator: None,
            detail: None,
            actions: Vec::new(),
            focus: cx.focus_handle().tab_stop(true),
            on_select: Rc::new(on_select),
        }
    }

    /// Add a top-level menu group heading before the first item in that group.
    #[must_use]
    pub fn with_group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// Show a muted second line under the label.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Add a secondary action: a button in the row, and `keys` (GPUI key names
    /// without modifiers, such as `"delete"`) that run it while the row has
    /// focus. The popover stays open when it runs.
    #[must_use]
    pub fn with_action(
        mut self,
        label: impl Into<SharedString>,
        keys: &'static [&'static str],
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.actions.push(ItemAction {
            label: label.into(),
            keys,
            run: Rc::new(run),
        });
        self
    }

    /// Show an accelerator and expose it to assistive technology.
    #[must_use]
    pub fn with_accelerator(mut self, accelerator: impl Into<SharedString>) -> Self {
        self.accelerator = Some(accelerator.into());
        self
    }
}

/// Accessibility state shared by a popover anchor and its floating panel.
///
/// `controls` is the target AccessKit node ID written to the anchor's raw node.
/// Headless GPUI tests cannot activate the platform accessibility adapter, so
/// they assert this projection rather than reading a platform tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PopoverAccessibility {
    /// [`Role::ListBox`], [`Role::Menu`], or [`Role::Dialog`].
    pub role: Role,
    /// Accessible panel name.
    pub label: SharedString,
    /// Expanded state reported by the anchor.
    pub expanded: bool,
    /// Panel node referenced by the anchor's controls relationship.
    pub controls: Option<gpui::accesskit::NodeId>,
}

#[derive(Default)]
struct PopoverCoordinator {
    open: HashMap<WindowId, WeakEntity<Popover>>,
}

impl gpui::Global for PopoverCoordinator {}

pub(crate) fn close_active_popover(window: &mut Window, cx: &mut App) {
    let window_id = window.window_handle().window_id();
    let active = cx
        .try_global::<PopoverCoordinator>()
        .and_then(|coordinator| coordinator.open.get(&window_id).cloned())
        .and_then(|weak| weak.upgrade());
    if let Some(active) = active {
        active.update(cx, |popover, cx| {
            popover.close_without_focus(window, cx);
        });
    }
}

/// Close the popover that is open in this window and give focus back to its
/// anchor. Returns whether there was one.
///
/// A modal that holds a popover (a picker in a form) calls it for Escape and
/// Tab, so those keys act on the popover before the modal sees them.
pub(crate) fn dismiss_active_popover(window: &mut Window, cx: &mut App) -> bool {
    let window_id = window.window_handle().window_id();
    let active = cx
        .try_global::<PopoverCoordinator>()
        .and_then(|coordinator| coordinator.open.get(&window_id).cloned())
        .and_then(|weak| weak.upgrade());
    match active {
        Some(active) => {
            active.update(cx, |popover, cx| popover.close(window, cx));
            true
        }
        None => false,
    }
}

/// A non-modal popover and its accessible anchor button.
///
/// The panel opens below the anchor, or beside it when the supplied panel size
/// does not fit below. A process-wide coordinator keyed by GPUI `WindowId`
/// ensures that opening one popover closes the previous popover in that window.
pub struct Popover {
    id: ElementId,
    this: WeakEntity<Self>,
    anchor_label: SharedString,
    anchor_text: Option<SharedString>,
    panel_label: SharedString,
    kind: PopoverKind,
    theme: Theme,
    panel_size: Size<Pixels>,
    body: Option<ContentFactory>,
    items: Vec<PopoverItem>,
    initial_focus: Option<FocusHandle>,
    open_request: Option<SelectionCallback>,
    anchor_focus: FocusHandle,
    anchor_bounds: ScrollHandle,
    panel_scroll: ScrollHandle,
    panel_node_id: Rc<Cell<Option<gpui::accesskit::NodeId>>>,
    focus_generation: Rc<Cell<u64>>,
    open: bool,
}

impl Popover {
    /// Create a closed popover with a fixed logical-pixel panel size.
    pub fn new(
        id: impl Into<ElementId>,
        anchor_label: impl Into<SharedString>,
        panel_label: impl Into<SharedString>,
        panel_size: Size<Pixels>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: id.into(),
            this: cx.weak_entity(),
            anchor_label: anchor_label.into(),
            anchor_text: None,
            panel_label: panel_label.into(),
            kind: PopoverKind::default(),
            theme,
            panel_size,
            body: None,
            items: Vec::new(),
            initial_focus: None,
            open_request: None,
            anchor_focus: cx.focus_handle().tab_stop(true),
            anchor_bounds: ScrollHandle::new(),
            panel_scroll: ScrollHandle::new(),
            panel_node_id: Rc::new(Cell::new(None)),
            focus_generation: Rc::new(Cell::new(0)),
            open: false,
        }
    }

    /// Select list, menu, or field-oriented keyboard behaviour.
    #[must_use]
    pub fn with_kind(mut self, kind: PopoverKind) -> Self {
        self.kind = kind;
        self
    }

    /// Use different visible anchor text while retaining the accessible name.
    ///
    /// This is intended for labelled icon-only controls such as a hamburger.
    #[must_use]
    pub fn with_anchor_text(mut self, text: impl Into<SharedString>) -> Self {
        self.anchor_text = Some(text.into());
        self
    }

    /// Change the visible anchor text of a popover that already exists.
    pub fn set_anchor_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.anchor_text = Some(text.into());
        cx.notify();
    }

    /// Set field or arbitrary content rendered above the optional items.
    #[must_use]
    pub fn with_body(
        mut self,
        body: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.body = Some(Rc::new(body));
        self
    }

    /// Set the field or action that receives focus when the popover opens.
    ///
    /// When this is absent, the first item receives focus instead.
    #[must_use]
    pub fn with_initial_focus(mut self, handle: FocusHandle) -> Self {
        self.initial_focus = Some(handle);
        self
    }

    /// Let the owner decide what activating the anchor does.
    ///
    /// With a handler, a click or Enter on the anchor calls it instead of
    /// toggling the popover, so the owner can fill the popover first and then
    /// open or close it. The handler runs outside the popover's own update.
    #[must_use]
    pub fn with_open_request(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.open_request = Some(Rc::new(handler));
        self
    }

    /// Set the focusable items used by list and menu keyboard navigation.
    #[must_use]
    pub fn with_items(mut self, items: impl IntoIterator<Item = PopoverItem>) -> Self {
        self.items = items.into_iter().collect();
        self
    }

    /// Replace the items of an open or closed popover.
    ///
    /// When the popover is open, focus moves to the item at the same position as
    /// the one that had it (or the last item, or the anchor when none remain), so
    /// a keyboard user who removed an item keeps their place.
    pub fn set_items(
        &mut self,
        items: impl IntoIterator<Item = PopoverItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.focused_item(window);
        self.items = items.into_iter().collect();
        if self.open {
            let target = focused
                .map(|index| index.min(self.items.len().saturating_sub(1)))
                .and_then(|index| self.items.get(index))
                .map_or_else(|| self.anchor_focus.clone(), |item| item.focus.clone());
            self.schedule_focus(&target, window, cx);
        }
        cx.notify();
    }

    /// Open this popover, closing any other popover in the same window.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        let window_id = window.window_handle().window_id();
        let previous = cx
            .try_global::<PopoverCoordinator>()
            .and_then(|coordinator| coordinator.open.get(&window_id).cloned())
            .and_then(|weak| weak.upgrade());
        if let Some(previous) =
            previous.filter(|previous| previous.entity_id() != self.this.entity_id())
        {
            previous.update(cx, |popover, cx| {
                popover.close_without_focus(window, cx);
            });
        }

        self.open = true;
        cx.default_global::<PopoverCoordinator>()
            .open
            .insert(window_id, self.this.clone());
        let initial = self
            .initial_focus
            .clone()
            .or_else(|| self.items.first().map(|item| item.focus.clone()))
            .unwrap_or_else(|| self.anchor_focus.clone());
        self.schedule_focus(&initial, window, cx);
        cx.notify();
    }

    /// Close this popover and return focus to its anchor.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.close_without_focus(window, cx);
        let anchor = self.anchor_focus.clone();
        self.schedule_focus(&anchor, window, cx);
    }

    /// Toggle the popover and apply the corresponding focus rule.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(window, cx);
        } else {
            self.open(window, cx);
        }
    }

    /// Whether this popover is open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Return the anchor's focus handle.
    #[must_use]
    pub fn anchor_focus_handle(&self) -> FocusHandle {
        self.anchor_focus.clone()
    }

    /// Return the currently focused item index, if an item has focus.
    #[must_use]
    pub fn focused_item(&self, window: &Window) -> Option<usize> {
        self.items
            .iter()
            .position(|item| item.focus.is_focused(window))
    }

    /// Project anchor and panel accessibility state.
    #[must_use]
    pub fn accessibility(&self) -> PopoverAccessibility {
        PopoverAccessibility {
            role: match self.kind {
                PopoverKind::List => Role::ListBox,
                PopoverKind::Menu => Role::Menu,
                PopoverKind::Details => Role::Dialog,
            },
            label: self.panel_label.clone(),
            expanded: self.open,
            controls: if self.open {
                self.panel_node_id.get()
            } else {
                None
            },
        }
    }

    fn close_without_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_generation
            .set(self.focus_generation.get().wrapping_add(1));
        self.open = false;
        let window_id = window.window_handle().window_id();
        if cx.has_global::<PopoverCoordinator>() {
            let coordinator = cx.global_mut::<PopoverCoordinator>();
            if coordinator
                .open
                .get(&window_id)
                .is_some_and(|current| current == &self.this)
            {
                coordinator.open.remove(&window_id);
            }
        }
        cx.notify();
    }

    fn schedule_focus(
        &mut self,
        handle: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let generation = self.focus_generation.get().wrapping_add(1);
        self.focus_generation.set(generation);
        let current_generation = self.focus_generation.clone();
        let this = self.this.clone();
        focus_deferred(handle, window, cx, move |_cx| {
            this.upgrade().is_some() && current_generation.get() == generation
        });
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.close(window, cx);
            }
            "tab" if self.kind == PopoverKind::Menu => {
                cx.stop_propagation();
                self.close(window, cx);
            }
            "tab" if self.kind == PopoverKind::Details && !self.items.is_empty() => {
                cx.stop_propagation();
                self.cycle_item_focus(event.keystroke.modifiers.shift, window, cx);
            }
            "up" | "down" | "home" | "end"
                if self.kind != PopoverKind::Details
                    && !self.items.is_empty()
                    && (self.body.is_none() || self.focused_item(window).is_some()) =>
            {
                cx.stop_propagation();
                self.move_item_focus(event.keystroke.key.as_str(), window, cx);
            }
            key => {
                let focused = self.focused_item(window);
                let run = focused
                    .and_then(|index| self.items.get(index))
                    .filter(|_| !event.keystroke.modifiers.modified())
                    .and_then(|item| {
                        item.actions
                            .iter()
                            .find(|action| action.keys.contains(&key))
                    })
                    .map(|action| action.run.clone());
                if let Some(run) = run {
                    cx.stop_propagation();
                    run(window, cx);
                }
            }
        }
    }

    /// Tab and Shift+Tab step through the items of a details popover, wrapping
    /// at the ends. Details popovers have no arrow-key navigation.
    fn cycle_item_focus(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.items.len();
        let next = match (self.focused_item(window), backwards) {
            (Some(index), false) => (index + 1) % count,
            (Some(index), true) => (index + count - 1) % count,
            (None, false) => 0,
            (None, true) => count - 1,
        };
        let target = self.items[next].focus.clone();
        self.schedule_focus(&target, window, cx);
        cx.notify();
    }

    fn move_item_focus(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.items.len() - 1;
        let current = self.focused_item(window);
        let next = match key {
            "up" => current.map_or(last, |index| index.saturating_sub(1)),
            "down" => current.map_or(0, |index| (index + 1).min(last)),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        self.panel_scroll
            .scroll_to_item(next + usize::from(self.body.is_some()));
        let target = self.items[next].focus.clone();
        self.schedule_focus(&target, window, cx);
        cx.notify();
    }

    fn item_element(&self, index: usize) -> AnyElement {
        let item = &self.items[index];
        let colors = self.theme.colors;
        let handle = item.focus.clone();
        handle.clone().tab_stop(self.kind != PopoverKind::Menu);
        let role = match self.kind {
            PopoverKind::List => Role::ListBoxOption,
            PopoverKind::Menu => Role::MenuItem,
            PopoverKind::Details => Role::Button,
        };
        let this = self.this.clone();
        let anchor = self.anchor_focus.clone();
        let on_select = item.on_select.clone();
        let focus_color = gpui_color(self.theme.focus.color);
        let border_width = px(f32::from(self.theme.focus.width));
        let show_group = item.group.is_some()
            && index
                .checked_sub(1)
                .is_none_or(|previous| self.items[previous].group.as_ref() != item.group.as_ref());
        let mut row = div()
            .id((self.id.clone(), index.to_string()))
            .role(role)
            .aria_label(item.label.clone())
            .track_focus(&handle)
            .w_full()
            .flex_none()
            .cursor_pointer()
            .rounded(px(f32::from(self.theme.radius.control)))
            .border(border_width)
            .border_color(gpui_color(colors.bg.panel))
            .focus(move |style| {
                style
                    .border_color(focus_color)
                    .bg(gpui_color(colors.bg.selected_subtle))
            })
            .text_color(gpui_color(colors.fg.text))
            .px(px(f32::from(self.theme.spacing.space_3)))
            .py(px(f32::from(self.theme.spacing.space_2)))
            .on_click(move |_event, window, cx| {
                let previous = window.focused(cx);
                let _ = this.update(cx, |popover, cx| {
                    popover.close_without_focus(window, cx);
                });
                on_select(window, cx);
                if window.focused(cx) == previous {
                    let _ = this.update(cx, |popover, cx| {
                        popover.schedule_focus(&anchor, window, cx);
                    });
                }
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(f32::from(self.theme.spacing.space_4)))
                    .child(item.label.clone())
                    .children(item.accelerator.as_ref().map(|accelerator| {
                        div()
                            .text_color(gpui_color(colors.fg.muted))
                            .text_size(px(f32::from(self.theme.typography.caption)))
                            .child(accelerator.clone())
                    })),
            )
            .when(item.detail.is_some() || !item.actions.is_empty(), |row| {
                row.child(self.detail_row(index))
            });
        if let Some(accelerator) = &item.accelerator {
            row = row.aria_keyshortcuts(accelerator.clone());
        }

        let mut wrapper = div().flex().flex_col().w_full().flex_none();
        if show_group && let Some(group) = &item.group {
            wrapper = wrapper.child(
                div()
                    .id((self.id.clone(), format!("group-{index}")))
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(group.clone())
                    .px(px(f32::from(self.theme.spacing.space_3)))
                    .pt(px(f32::from(self.theme.spacing.space_2)))
                    .pb(px(f32::from(self.theme.spacing.space_1)))
                    .text_color(gpui_color(colors.fg.muted))
                    .text_size(px(f32::from(self.theme.typography.caption)))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(group.clone()),
            );
        }
        wrapper.child(row).into_any_element()
    }
}

impl Popover {
    /// The muted second line of an item: its detail and its action buttons.
    fn detail_row(&self, index: usize) -> AnyElement {
        let item = &self.items[index];
        let colors = self.theme.colors;
        let caption = px(f32::from(self.theme.typography.caption));
        let buttons = item.actions.iter().enumerate().map(|(position, action)| {
            let run = action.run.clone();
            div()
                .id((self.id.clone(), format!("action-{index}-{position}")))
                .role(Role::Button)
                .aria_label(SharedString::from(format!(
                    "{}: {}",
                    action.label, item.label
                )))
                .cursor_pointer()
                .rounded(px(f32::from(self.theme.radius.control)))
                .px(px(f32::from(self.theme.spacing.space_2)))
                .text_color(gpui_color(colors.fg.muted))
                .hover(move |style| style.text_color(gpui_color(colors.fg.text)))
                .on_click(move |_event, window, cx| {
                    // The row's own click would select the item.
                    cx.stop_propagation();
                    run(window, cx);
                })
                .child(action.label.clone())
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(f32::from(self.theme.spacing.space_4)))
            .text_size(caption)
            .text_color(gpui_color(colors.fg.muted))
            .child(item.detail.clone().unwrap_or_default())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(f32::from(self.theme.spacing.space_1)))
                    .children(buttons),
            )
            .into_any_element()
    }
}

impl Render for Popover {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let open = self.open;
        let panel_node_id = self.panel_node_id.clone();
        let focus_color = gpui_color(self.theme.focus.color);
        let border_width = px(f32::from(self.theme.focus.width));
        let anchor = div()
            .id((self.id.clone(), "anchor"))
            .role(Role::Button)
            .aria_label(self.anchor_label.clone())
            .aria_expanded(open)
            .a11y_synthetic_children(move |builder| {
                write_anchor_controls(builder.parent_node(), &panel_node_id, open);
            })
            .track_focus(&self.anchor_focus)
            .track_scroll(&self.anchor_bounds)
            .capture_key_down(cx.listener(Popover::on_key_down))
            .cursor_pointer()
            .rounded(px(f32::from(self.theme.radius.control)))
            .border(border_width)
            .border_color(gpui_color(colors.border.control))
            .focus(move |style| style.border_color(focus_color))
            .bg(gpui_color(colors.bg.panel))
            .text_color(gpui_color(colors.fg.text))
            .px(px(f32::from(self.theme.spacing.space_3)))
            .py(px(f32::from(self.theme.spacing.space_2)))
            .on_click({
                let this = self.this.clone();
                let request = self.open_request.clone();
                move |_event, window, cx| {
                    if let Some(request) = &request {
                        request(window, cx);
                    } else {
                        let _ = this.update(cx, |popover, cx| popover.toggle(window, cx));
                    }
                }
            })
            .child(
                self.anchor_text
                    .as_ref()
                    .unwrap_or(&self.anchor_label)
                    .clone(),
            );

        let mut root = div().relative().child(anchor);
        if self.open {
            let margin = px(f32::from(self.theme.spacing.space_2));
            let gap = px(f32::from(self.theme.spacing.space_1));
            let panel_size = fitted_panel_size(self.panel_size, window.viewport_size(), margin);
            let placement = placement(
                self.anchor_bounds.bounds(),
                panel_size,
                window.viewport_size(),
                margin + gap,
            );
            let body = self.body.as_ref().map(|body| body(window, cx));
            let items = (0..self.items.len())
                .map(|index| self.item_element(index))
                .collect::<Vec<_>>();
            let accessibility = self.accessibility();
            let this = self.this.clone();
            let anchor_bounds = self.anchor_bounds.clone();
            let content = div()
                .id((self.id.clone(), "input"))
                .occlude()
                .capture_key_down(cx.listener(Popover::on_key_down))
                .on_mouse_down_out(move |event, window, cx| {
                    if !anchor_bounds.bounds().contains(&event.position) {
                        let _ = this.update(cx, |popover, cx| {
                            popover.close_without_focus(window, cx);
                        });
                    }
                })
                .flex()
                .flex_col()
                .w(panel_size.width)
                .h(panel_size.height)
                .overflow_y_scroll()
                .track_scroll(&self.panel_scroll)
                .rounded(px(f32::from(self.theme.radius.panel)))
                .border_1()
                .border_color(gpui_color(colors.border.normal))
                .bg(gpui_color(colors.bg.panel))
                .text_color(gpui_color(colors.fg.text))
                .text_size(px(f32::from(self.theme.typography.body)))
                .shadow(vec![gpui_shadow(self.theme.elevation.popover)])
                .children(body)
                .children(items);

            // Above a modal (priority 2), so a picker inside a form is not covered by it.
            root = root.child(
                deferred(
                    anchored()
                        .attach(self.anchor_bounds.bounds(), placement.target_corner)
                        .anchor(placement.panel_anchor)
                        .offset(placement.offset)
                        .snap_to_window_with_margin(margin)
                        .child(PopoverPanelElement {
                            id: self.id.clone(),
                            role: accessibility.role,
                            label: accessibility.label,
                            node_id: self.panel_node_id.clone(),
                            content: content.into_any_element(),
                        }),
                )
                .with_priority(3),
            );
        }
        root
    }
}

fn fitted_panel_size(
    requested: Size<Pixels>,
    viewport: Size<Pixels>,
    margin: Pixels,
) -> Size<Pixels> {
    gpui::size(
        requested
            .width
            .min((viewport.width - margin * 2).max(px(0.))),
        requested
            .height
            .min((viewport.height - margin * 2).max(px(0.))),
    )
}

#[derive(Clone, Copy)]
struct Placement {
    target_corner: Anchor,
    panel_anchor: Anchor,
    offset: Point<Pixels>,
}

fn placement(
    anchor: Bounds<Pixels>,
    panel: Size<Pixels>,
    viewport: Size<Pixels>,
    reserved: Pixels,
) -> Placement {
    if anchor.bottom() + panel.height + reserved <= viewport.height {
        Placement {
            target_corner: Anchor::BottomLeft,
            panel_anchor: Anchor::TopLeft,
            offset: point(px(0.), reserved),
        }
    } else {
        Placement {
            target_corner: Anchor::TopRight,
            panel_anchor: Anchor::TopLeft,
            offset: point(reserved, px(0.)),
        }
    }
}

/// Write the controls relation through AccessKit, which GPUI exposes through
/// `A11ySubtreeBuilder` even though it has no `aria_controls` fluent builder.
fn write_anchor_controls(
    node: &mut gpui::accesskit::Node,
    target: &Cell<Option<gpui::accesskit::NodeId>>,
    open: bool,
) {
    if open && let Some(target) = target.get() {
        node.push_controlled(target);
    }
}

/// At this pinned revision `GlobalElementId::hash` writes the same path hash
/// that GPUI's crate-private `accesskit_node_id` wraps. Recover it through the
/// public `Hash` implementation so the anchor can reference a real panel node.
fn panel_node_id(id: &GlobalElementId) -> gpui::accesskit::NodeId {
    #[derive(Default)]
    struct PathHasher(u64);

    impl Hasher for PathHasher {
        fn finish(&self) -> u64 {
            self.0
        }

        fn write(&mut self, bytes: &[u8]) {
            let mut fallback = DefaultHasher::new();
            fallback.write(bytes);
            self.0 = fallback.finish();
        }

        fn write_u64(&mut self, value: u64) {
            self.0 = value;
        }
    }

    let mut hasher = PathHasher::default();
    id.hash(&mut hasher);
    gpui::accesskit::NodeId(hasher.finish())
}

struct PopoverPanelElement {
    id: ElementId,
    role: Role,
    label: SharedString,
    node_id: Rc<Cell<Option<gpui::accesskit::NodeId>>>,
    content: AnyElement,
}

impl Element for PopoverPanelElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        if let Some(id) = id {
            self.node_id.set(Some(panel_node_id(id)));
        }
        let layout = self.content.request_layout(window, cx);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.content.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content.paint(window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(self.role)
    }

    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        node.set_label(self.label.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_prefers_below_then_moves_beside() {
        let anchor = Bounds::new(point(px(20.), px(500.)), gpui::size(px(80.), px(32.)));
        let panel = gpui::size(px(200.), px(160.));
        let viewport = gpui::size(px(800.), px(600.));
        let below = placement(anchor, gpui::size(px(200.), px(40.)), viewport, px(8.));
        assert_eq!(below.target_corner, Anchor::BottomLeft);
        let beside = placement(anchor, panel, viewport, px(8.));
        assert_eq!(beside.target_corner, Anchor::TopRight);
        assert_eq!(beside.panel_anchor, Anchor::TopLeft);
    }

    #[test]
    fn panel_size_clamps_to_the_viewport_for_scrolling() {
        let fitted = fitted_panel_size(
            gpui::size(px(420.), px(560.)),
            gpui::size(px(320.), px(240.)),
            px(8.),
        );
        assert_eq!(fitted, gpui::size(px(304.), px(224.)));
        let zero = fitted_panel_size(
            gpui::size(px(420.), px(560.)),
            gpui::size(px(4.), px(4.)),
            px(8.),
        );
        assert_eq!(zero, gpui::size(px(0.), px(0.)));
    }

    #[test]
    fn raw_anchor_node_controls_the_real_panel_id() {
        let target = Cell::new(Some(gpui::accesskit::NodeId(42)));
        let mut anchor = gpui::accesskit::Node::new(Role::Button);
        write_anchor_controls(&mut anchor, &target, true);
        assert_eq!(anchor.controls(), &[gpui::accesskit::NodeId(42)]);
        let mut collapsed = gpui::accesskit::Node::new(Role::Button);
        write_anchor_controls(&mut collapsed, &target, false);
        assert_eq!(collapsed.controls(), []);
    }

    #[test]
    fn custom_panel_writes_its_role_and_accessible_name() {
        let panel = PopoverPanelElement {
            id: ElementId::from("panel"),
            role: Role::ListBox,
            label: SharedString::new_static("Devices"),
            node_id: Rc::new(Cell::new(None)),
            content: gpui::Empty.into_any_element(),
        };
        let mut node = gpui::accesskit::Node::new(Role::Unknown);
        assert_eq!(panel.a11y_role(), Some(Role::ListBox));
        panel.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some("Devices"));
    }
}
