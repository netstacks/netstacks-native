//! Anchored non-modal popovers with per-window coordination.
//!
//! One component for every popover (`docs/06` §7, §10): the anchor is a
//! [`Button`], the panel has the standard header (title, drag handle, close)
//! unless it is a dropdown (a menu or a picker list), the body is a declared
//! [`Form`](super::Form) above the list, menu or action items, and anchoring,
//! clamping, detach-on-drag and the keyboard rules are built in.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::panic::Location;
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Bounds, Context, DragMoveEvent, Element, ElementId, FocusHandle,
    FontWeight, GlobalElementId, InspectorElementId, KeyDownEvent, LayoutId, MouseButton, Pixels,
    Point, Render, Role, ScrollHandle, SharedString, Size, Stateful, WeakEntity, Window, WindowId,
    anchored, deferred, div, point, prelude::*, px, relative,
};

use crate::tokens::Theme;
use crate::views::resolve_font_family;
use crate::widgets::button::action_row;
use crate::widgets::{
    Button, ButtonVariant, DragGhost, Form, FormFactory, IconName, Surface, clamp_origin,
    focus_deferred, gpui_color, surface,
};

type SelectionCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Builds the contents of a card popover (see [`Popover::with_card`]).
type CardFactory = Rc<dyn Fn(&CardChrome, &mut Window, &mut App) -> AnyElement>;

/// How far right of the pointer a card opens, in logical pixels.
const POINTER_OFFSET: f32 = 20.;
/// How near the window's edge a card may come, in logical pixels.
const CARD_MARGIN: f32 = 4.;
/// Narrowest a card is, in logical pixels.
const CARD_MIN_WIDTH: f32 = 160.;
/// Spacing of a card's header row, in logical pixels: gap, sides, top and bottom.
const HEADER_GAP: f32 = 6.;
const HEADER_SIDE: f32 = 7.;
const HEADER_TOP: f32 = 3.;
/// Alpha of the header's fill: the text colour at about 3%.
const HEADER_ALPHA: u8 = 8;
/// Line height of a card's text, as a multiple of its size.
const CARD_LINE_HEIGHT: f32 = 1.35;

/// What a right-click on a menu item runs, with where the pointer was.
type SecondaryCallback = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

/// Keyboard behaviour for a popover.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PopoverKind {
    /// Arrow, Home, and End navigation among list items.
    List,
    /// List navigation plus Tab-closes-menu behaviour.
    Menu,
    /// Facts above a row of actions; Tab and Shift+Tab step through the actions.
    #[default]
    Details,
    /// Fields: Tab follows the fields, no list keys.
    Form,
}

/// One focusable item rendered by a list- or menu-like popover.
pub struct PopoverItem {
    label: SharedString,
    group: Option<SharedString>,
    accelerator: Option<SharedString>,
    detail: Option<SharedString>,
    actions: Vec<ItemAction>,
    primary: bool,
    enabled: bool,
    focus: FocusHandle,
    on_select: SelectionCallback,
    on_secondary: Option<SecondaryCallback>,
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
            primary: false,
            enabled: true,
            focus: cx.focus_handle().tab_stop(true),
            on_select: Rc::new(on_select),
            on_secondary: None,
        }
    }

    /// Run `on_secondary` with the pointer's position when the item is
    /// right-clicked, after closing the popover: a context menu for the thing
    /// the item stands for.
    #[must_use]
    pub fn with_secondary_click(
        mut self,
        on_secondary: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_secondary = Some(Rc::new(on_secondary));
        self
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

    /// Make this the primary action of a details popover: it is drawn in `brand`.
    #[must_use]
    pub const fn with_primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// Show an accelerator and expose it to assistive technology.
    #[must_use]
    pub fn with_accelerator(mut self, accelerator: impl Into<SharedString>) -> Self {
        self.accelerator = Some(accelerator.into());
        self
    }

    /// Show a menu item that does not apply now: muted, reported disabled, and
    /// choosing it does nothing (the visibility rule, `docs/10`).
    #[must_use]
    pub const fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The item's label, which is also its accessible name.
    #[must_use]
    pub const fn label(&self) -> &SharedString {
        &self.label
    }

    /// The accelerator the item shows.
    #[must_use]
    pub const fn accelerator(&self) -> Option<&SharedString> {
        self.accelerator.as_ref()
    }

    /// Whether choosing the item runs it.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }
}

/// Accessibility state shared by a popover anchor and its floating panel.
///
/// `controls` is the target AccessKit node ID written to the anchor's raw node.
/// Headless GPUI tests cannot activate the platform accessibility adapter, so
/// they assert this projection rather than reading a platform tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PopoverAccessibility {
    /// [`Role::ListBox`], [`Role::Menu`], or [`Role::Dialog`] for details and forms.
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
/// Dragging the header detaches the panel: it stays where it was put, survives
/// outside clicks and closes with Escape or its close button.
pub struct Popover {
    id: ElementId,
    this: WeakEntity<Self>,
    anchor_label: SharedString,
    anchor_text: Option<SharedString>,
    anchor_icon: Option<IconName>,
    anchor_variant: ButtonVariant,
    panel_label: SharedString,
    kind: PopoverKind,
    dropdown: bool,
    /// A dense card: caption-size text, tight spacing and the compact radius.
    compact: bool,
    /// The card's own contents, which replace the header, the body and the
    /// actions (see [`Popover::with_card`]).
    card: Option<CardFactory>,
    /// Where the pointer was when a free card opened: the card then opens
    /// beside it instead of below its anchor.
    pointer: Option<Point<Pixels>>,
    theme: Theme,
    panel_size: Size<Pixels>,
    body: Option<FormFactory>,
    items: Vec<PopoverItem>,
    initial_focus: Option<FocusHandle>,
    open_request: Option<SelectionCallback>,
    on_dismiss: Option<SelectionCallback>,
    /// Where the panel hangs when it has no anchor button: a rectangle in
    /// window coordinates (see [`Popover::open_at`]).
    free_anchor: Option<Bounds<Pixels>>,
    /// Where focus goes when a free panel closes.
    restore_focus: Option<FocusHandle>,
    anchor_focus: FocusHandle,
    close_focus: FocusHandle,
    anchor_bounds: ScrollHandle,
    panel_bounds: ScrollHandle,
    panel_scroll: ScrollHandle,
    panel_node_id: Rc<Cell<Option<gpui::accesskit::NodeId>>>,
    focus_generation: Rc<Cell<u64>>,
    position: Option<Point<Pixels>>,
    drag_grab: Rc<RefCell<Point<Pixels>>>,
    open: bool,
}

impl Popover {
    /// Create a closed popover whose panel is at most `panel_size` logical pixels.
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
            anchor_icon: None,
            anchor_variant: ButtonVariant::Secondary,
            panel_label: panel_label.into(),
            kind: PopoverKind::default(),
            dropdown: false,
            compact: false,
            card: None,
            pointer: None,
            theme,
            panel_size,
            body: None,
            items: Vec::new(),
            initial_focus: None,
            open_request: None,
            on_dismiss: None,
            free_anchor: None,
            restore_focus: None,
            anchor_focus: cx.focus_handle().tab_stop(true),
            close_focus: cx.focus_handle().tab_stop(false),
            anchor_bounds: ScrollHandle::new(),
            panel_bounds: ScrollHandle::new(),
            panel_scroll: ScrollHandle::new(),
            panel_node_id: Rc::new(Cell::new(None)),
            focus_generation: Rc::new(Cell::new(0)),
            position: None,
            drag_grab: Rc::new(RefCell::new(Point::default())),
            open: false,
        }
    }

    /// Select list, menu, details or form keyboard behaviour. A menu is a dropdown.
    #[must_use]
    pub fn with_kind(mut self, kind: PopoverKind) -> Self {
        self.kind = kind;
        if kind == PopoverKind::Menu {
            self.dropdown = true;
        }
        self
    }

    /// Make the popover a dropdown attached to its control (a picker list):
    /// no header, and it cannot be dragged away.
    #[must_use]
    pub const fn with_dropdown(mut self) -> Self {
        self.dropdown = true;
        self
    }

    /// Make the panel a dense card, as the hover lookup card is: the body in
    /// caption-size text with tight spacing, and the compact corner radius.
    #[must_use]
    pub fn with_compact(mut self) -> Self {
        self.compact = true;
        self.theme = self.theme.dense();
        self
    }

    /// Make the panel a card that draws everything itself: `card` builds its
    /// contents, header included, with the [`CardChrome`] for the pieces only
    /// the popover can supply (a close button, a drag handle). The panel is as
    /// wide as its contents, between 160 and `panel_size.width` pixels, has no
    /// padding of its own and turns opaque under the pointer. Closing it by
    /// the keyboard needs no item: focus starts on the close button.
    #[must_use]
    pub fn with_card(
        mut self,
        card: impl Fn(&CardChrome, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.card = Some(Rc::new(card));
        self
    }

    /// Use different visible anchor text while retaining the accessible name.
    #[must_use]
    pub fn with_anchor_text(mut self, text: impl Into<SharedString>) -> Self {
        self.anchor_text = Some(text.into());
        self
    }

    /// Show an icon on the anchor: alone (the accessible name becomes the
    /// tooltip) or, with [`Popover::with_anchor_text`], before the text.
    #[must_use]
    pub const fn with_anchor_icon(mut self, icon: IconName) -> Self {
        self.anchor_icon = Some(icon);
        self
    }

    /// Choose the anchor button's variant (a capsule in the macOS header, a
    /// field for a picker).
    #[must_use]
    pub const fn with_anchor_variant(mut self, variant: ButtonVariant) -> Self {
        self.anchor_variant = variant;
        self
    }

    /// Change the visible anchor text of a popover that already exists.
    pub fn set_anchor_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.anchor_text = Some(text.into());
        cx.notify();
    }

    /// Change the anchor button's variant of a popover that already exists.
    pub fn set_anchor_variant(&mut self, variant: ButtonVariant, cx: &mut Context<Self>) {
        self.anchor_variant = variant;
        cx.notify();
    }

    /// Set the declared body shown above the optional items.
    #[must_use]
    pub fn with_body(mut self, body: impl Fn(&mut Window, &mut App) -> Form + 'static) -> Self {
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

    /// Run `handler` when the user dismisses the panel: its close button or
    /// Escape. Closing by choosing an item, by an outside click or from code
    /// does not call it.
    #[must_use]
    pub fn with_dismiss_handler(
        mut self,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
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
        // A field in the body that has the keyboard (a list's search) keeps it
        // while the items change underneath.
        let field_has_keyboard = self
            .initial_focus
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window));
        self.items = items.into_iter().collect();
        if self.open && (focused.is_some() || !field_has_keyboard) {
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

        crate::widgets::context_menu::close_context_menu(window, cx);
        self.open = true;
        // A popover reopens attached to its anchor, wherever it was dragged.
        self.position = None;
        cx.default_global::<PopoverCoordinator>()
            .open
            .insert(window_id, self.this.clone());
        let initial = self
            .initial_focus
            .clone()
            .or_else(|| self.items.first().map(|item| item.focus.clone()))
            .or_else(|| self.card.as_ref().map(|_| self.close_focus.clone()))
            .unwrap_or_else(|| self.anchor_focus.clone());
        self.schedule_focus(&initial, window, cx);
        cx.notify();
    }

    /// Open this popover hanging from `anchor`, a rectangle in window
    /// coordinates, instead of from its anchor button, which is then not
    /// shown: a card for something on the screen, such as a token in the
    /// terminal. The panel opens below the rectangle, or above it when there
    /// is no room below.
    ///
    /// With `take_focus` the keyboard moves into the panel (its first item)
    /// and, when the panel closes, goes to `restore`. Without it the keyboard
    /// stays where it is: a card the pointer asked for must not take the
    /// keys from a terminal being typed in.
    pub fn open_at(
        &mut self,
        anchor: Bounds<Pixels>,
        take_focus: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_free(anchor, None, take_focus, window, cx);
    }

    /// Open this popover as [`Popover::open_at`] does, without moving the
    /// keyboard, but hanging beside `pointer` instead of below `anchor`:
    /// [`POINTER_OFFSET`] pixels to its right and centred on it vertically,
    /// or to its left when there is no room on the right, and never nearer
    /// than [`CARD_MARGIN`] pixels to the window's edge. `anchor` still
    /// decides which clicks count as outside the panel.
    pub fn open_at_pointer(
        &mut self,
        anchor: Bounds<Pixels>,
        pointer: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_free(anchor, Some(pointer), None, window, cx);
    }

    fn open_free(
        &mut self,
        anchor: Bounds<Pixels>,
        pointer: Option<Point<Pixels>>,
        take_focus: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.free_anchor = Some(anchor);
        self.pointer = pointer;
        self.restore_focus = take_focus.cloned();
        if self.open {
            // Already open (the pointer moved to another token): the panel
            // follows the new anchor and keeps the keyboard where it is.
            self.position = None;
            cx.notify();
            return;
        }
        let keep = window.focused(cx);
        self.open(window, cx);
        if take_focus.is_none() {
            // `open` scheduled focus for the panel; a card opened by the
            // pointer leaves it where it was.
            self.focus_generation
                .set(self.focus_generation.get().wrapping_add(1));
            if let Some(keep) = keep {
                window.focus(&keep, cx);
            }
        }
    }

    /// The user dismissed the panel: tell the owner, then close.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handler) = self.on_dismiss.clone() {
            handler(window, cx);
        }
        self.close(window, cx);
    }

    /// Where focus goes when the panel closes: the free anchor's owner's
    /// handle, or the anchor button.
    fn return_focus(&self) -> Option<FocusHandle> {
        if self.free_anchor.is_some() {
            self.restore_focus.clone()
        } else {
            Some(self.anchor_focus.clone())
        }
    }

    /// The rectangle the panel hangs from.
    fn anchor_rect(&self) -> Bounds<Pixels> {
        self.free_anchor
            .unwrap_or_else(|| self.anchor_bounds.bounds())
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = if self.compact { theme.dense() } else { theme };
        cx.notify();
    }

    /// Close this popover and return focus to its anchor.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.close_without_focus(window, cx);
        if let Some(target) = self.return_focus() {
            self.schedule_focus(&target, window, cx);
        }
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

    /// Whether the user dragged the open panel away from its anchor.
    #[must_use]
    pub const fn is_detached(&self) -> bool {
        self.position.is_some()
    }

    /// Where a detached panel's top-left corner is, in window coordinates.
    #[must_use]
    pub const fn position(&self) -> Option<Point<Pixels>> {
        self.position
    }

    /// The open panel's bounds in the window, as of the last frame.
    #[must_use]
    pub fn panel_bounds(&self) -> Bounds<Pixels> {
        self.panel_bounds.bounds()
    }

    /// Return the anchor's focus handle.
    #[must_use]
    pub fn anchor_focus_handle(&self) -> FocusHandle {
        self.anchor_focus.clone()
    }

    /// The items of a list- or menu-like popover, in order.
    #[must_use]
    pub fn items(&self) -> &[PopoverItem] {
        &self.items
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
                PopoverKind::Details | PopoverKind::Form => Role::Dialog,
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
        self.position = None;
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
                self.dismiss(window, cx);
            }
            "tab" if self.kind == PopoverKind::Menu => {
                cx.stop_propagation();
                self.close(window, cx);
            }
            "tab" if self.kind == PopoverKind::Details && !self.items.is_empty() => {
                cx.stop_propagation();
                self.cycle_item_focus(event.keystroke.modifiers.shift, window, cx);
            }
            // A list with a field in its body (a search): the field is the first
            // stop, then the rows, wrapping.
            "tab"
                if self.kind == PopoverKind::List
                    && !self.items.is_empty()
                    && self.initial_focus.is_some() =>
            {
                cx.stop_propagation();
                self.cycle_field_and_items(event.keystroke.modifiers.shift, window, cx);
            }
            "up" | "down" | "home" | "end"
                if matches!(self.kind, PopoverKind::List | PopoverKind::Menu)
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

    fn on_drag_move(
        &mut self,
        event: &DragMoveEvent<DragGhost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || event.drag(cx).owner != self.this.entity_id() {
            return;
        }
        let grab = *self.drag_grab.borrow();
        self.position = Some(clamp_origin(
            event.event.position - grab,
            self.panel_bounds.bounds().size,
            window.viewport_size(),
            px(f32::from(self.theme.layout.overlay_margin)),
        ));
        cx.notify();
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

    /// Tab and Shift+Tab in a list whose body has a field: the field, then each
    /// row, wrapping.
    fn cycle_field_and_items(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stops = self.items.len() + 1;
        let current = self.focused_item(window).map_or(0, |index| index + 1);
        let next = if backwards {
            (current + stops - 1) % stops
        } else {
            (current + 1) % stops
        };
        let target = match next.checked_sub(1) {
            Some(index) => self.items[index].focus.clone(),
            None => match self.initial_focus.clone() {
                Some(field) => field,
                None => return,
            },
        };
        if let Some(index) = next.checked_sub(1) {
            self.panel_scroll
                .scroll_to_item(index + usize::from(self.body.is_some()));
        }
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

    /// What selecting item `index` does: close, run its callback, and give
    /// focus back to the anchor unless the callback moved it.
    fn select_handler(&self, index: usize) -> impl Fn(&mut Window, &mut App) + 'static {
        let this = self.this.clone();
        let anchor = self.return_focus();
        let on_select = self.items[index].on_select.clone();
        move |window, cx| {
            let previous = window.focused(cx);
            let _ = this.update(cx, |popover, cx| {
                popover.close_without_focus(window, cx);
            });
            on_select(window, cx);
            if window.focused(cx) == previous
                && let Some(anchor) = &anchor
            {
                let _ = this.update(cx, |popover, cx| {
                    popover.schedule_focus(anchor, window, cx);
                });
            }
        }
    }

    fn item_element(&self, index: usize) -> AnyElement {
        let item = &self.items[index];
        let colors = self.theme.colors;
        let handle = item.focus.clone();
        handle.clone().tab_stop(self.kind != PopoverKind::Menu);
        let role = match self.kind {
            PopoverKind::List => Role::ListBoxOption,
            PopoverKind::Menu => Role::MenuItem,
            PopoverKind::Details | PopoverKind::Form => Role::Button,
        };
        let select = self.select_handler(index);
        let focus_color = gpui_color(self.theme.focus.color);
        let border_width = px(f32::from(self.theme.focus.width));
        let show_group = item.group.is_some()
            && index
                .checked_sub(1)
                .is_none_or(|previous| self.items[previous].group.as_ref() != item.group.as_ref());
        let enabled = item.enabled;
        let mut row = div()
            .id((self.id.clone(), index.to_string()))
            .role(role)
            .aria_label(item.label.clone())
            .debug_selector({
                let label = item.label.clone();
                move || format!("popover-item:{label}")
            })
            .track_focus(&handle)
            .w_full()
            .flex_none()
            .rounded(px(f32::from(self.theme.radius.control)))
            .border(border_width)
            .border_color(gpui_color(colors.bg.panel))
            // In a list the focused item is the keyboard's cursor, so it always shows.
            .focus(move |style| {
                style
                    .border_color(focus_color)
                    .bg(gpui_color(colors.bg.active))
            })
            .px(px(f32::from(self.theme.spacing.space_2)))
            .py(px(f32::from(self.theme.spacing.space_1)))
            .when(enabled, |row| {
                row.cursor_pointer()
                    .hover(move |style| style.bg(gpui_color(colors.bg.hover)))
                    .active(move |style| style.bg(gpui_color(colors.bg.active)))
                    .text_color(gpui_color(colors.fg.text))
                    .on_click(move |_event, window, cx| select(window, cx))
            })
            .when(!enabled, |row| {
                row.text_color(gpui_color(colors.fg.muted))
                    .a11y_synthetic_children(|builder| builder.parent_node().set_disabled())
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .min_w_0()
                    .gap(px(f32::from(self.theme.spacing.space_4)))
                    .child(div().min_w_0().truncate().child(item.label.clone()))
                    .children(item.accelerator.as_ref().map(|accelerator| {
                        div()
                            .flex_none()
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

        if let Some(secondary) = item.on_secondary.clone() {
            let this = self.this.clone();
            row = row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let _ = this.update(cx, |popover, cx| popover.close_without_focus(window, cx));
                secondary(event.position, window, cx);
            });
        }

        let mut wrapper = div().flex().flex_col().w_full().flex_none();
        if show_group && let Some(group) = &item.group {
            wrapper = wrapper.child(
                div()
                    .id((self.id.clone(), format!("group-{index}")))
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(group.clone())
                    .px(px(f32::from(self.theme.spacing.space_2)))
                    .pt(px(f32::from(self.theme.spacing.space_2)))
                    .pb(px(f32::from(self.theme.spacing.space_1)))
                    .text_color(gpui_color(colors.fg.muted))
                    .text_size(px(f32::from(self.theme.typography.caption)))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(group.clone()),
            );
        }
        wrapper.child(row).into_any_element()
    }

    /// The muted second line of an item: its detail and its action buttons.
    fn detail_row(&self, index: usize) -> AnyElement {
        let item = &self.items[index];
        let theme = self.theme;
        let small = px(f32::from(theme.size.button.saturating_sub(8)));
        let buttons = item.actions.iter().enumerate().map(|(position, action)| {
            let run = action.run.clone();
            Button::labelled(
                (self.id.clone(), format!("action-{index}-{position}")),
                action.label.clone(),
                format!("{}: {}", action.label, item.label),
                theme,
            )
            .variant(ButtonVariant::Quiet)
            .height(small)
            .on_click(move |_event, window, cx| {
                // The row's own click would select the item.
                cx.stop_propagation();
                run(window, cx);
            })
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .min_w_0()
            .gap(px(f32::from(theme.spacing.space_2)))
            .text_size(px(f32::from(theme.typography.caption)))
            .text_color(gpui_color(theme.colors.fg.muted))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(item.detail.clone().unwrap_or_default()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .gap(px(f32::from(theme.spacing.space_1)))
                    .children(buttons),
            )
            .into_any_element()
    }

    /// The actions of a details popover, as a row of buttons under the body.
    fn action_buttons(&self) -> Vec<AnyElement> {
        (0..self.items.len())
            .map(|index| {
                let item = &self.items[index];
                let select = self.select_handler(index);
                Button::new(
                    (self.id.clone(), index.to_string()),
                    item.label.clone(),
                    self.theme,
                )
                .variant(if item.primary {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .focus(&item.focus)
                .on_click(move |_event, window, cx| select(window, cx))
                .into_any_element()
            })
            .collect()
    }

    /// The standard header: the title, which is also the drag handle, and a
    /// close button.
    fn header(&self) -> AnyElement {
        let theme = self.theme;
        let this = self.this.clone();
        drag_handle(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(f32::from(theme.spacing.space_2)))
                .pl(px(f32::from(theme.spacing.space_4)))
                .pr(px(f32::from(theme.spacing.space_2)))
                .pt(px(f32::from(theme.spacing.space_2))),
            (self.id.clone(), "drag-handle"),
            &self.panel_label,
            self.this.entity_id(),
            &self.drag_grab,
            &self.panel_bounds,
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(self.panel_label.clone()),
        )
        .child(
            Button::icon(
                (self.id.clone(), "close"),
                IconName::Close,
                format!("Close {}", self.panel_label),
                theme,
            )
            .variant(ButtonVariant::Quiet)
            .height(px(f32::from(theme.size.button.saturating_sub(4))))
            .focus(&self.close_focus)
            .on_click(move |_event, window, cx| {
                let _ = this.update(cx, |popover, cx| popover.dismiss(window, cx));
            }),
        )
        .into_any_element()
    }

    /// The pieces of the card's contents that only the popover can supply.
    fn chrome(&self) -> CardChrome {
        CardChrome {
            id: self.id.clone(),
            this: self.this.clone(),
            label: self.panel_label.clone(),
            close_focus: self.close_focus.clone(),
            panel: self.panel_bounds.clone(),
            grab: Rc::clone(&self.drag_grab),
            theme: self.theme,
        }
    }

    fn anchor(&self, cx: &mut Context<Self>) -> Button {
        let open = self.open;
        let panel_node_id = self.panel_node_id.clone();
        let id = (self.id.clone(), "anchor");
        let button = match (&self.anchor_icon, &self.anchor_text) {
            (Some(icon), None) => Button::icon(id, *icon, self.anchor_label.clone(), self.theme),
            (Some(icon), Some(text)) => {
                Button::labelled(id, text.clone(), self.anchor_label.clone(), self.theme)
                    .leading_icon(*icon)
            }
            (None, Some(text)) => {
                Button::labelled(id, text.clone(), self.anchor_label.clone(), self.theme)
            }
            (None, None) => Button::new(id, self.anchor_label.clone(), self.theme),
        };
        let anchor_bounds = self.anchor_bounds.clone();
        let keys = cx.listener(Popover::on_key_down);
        let this = self.this.clone();
        let request = self.open_request.clone();
        // A picker's anchor ends in a chevron, as a field that opens a list does.
        let button = if self.anchor_variant == ButtonVariant::Field {
            button.trailing_icon(IconName::ChevronDown)
        } else {
            button
        };
        button
            .variant(self.anchor_variant)
            .focus(&self.anchor_focus)
            .selected(open && self.anchor_variant != ButtonVariant::Field)
            .on_click(move |_event, window, cx| {
                if let Some(request) = &request {
                    request(window, cx);
                } else {
                    let _ = this.update(cx, |popover, cx| popover.toggle(window, cx));
                }
            })
            .hook(move |element| {
                element
                    .aria_expanded(open)
                    .a11y_synthetic_children(move |builder| {
                        write_anchor_controls(builder.parent_node(), &panel_node_id, open);
                    })
                    .track_scroll(&anchor_bounds)
                    .capture_key_down(keys)
            })
    }
}

/// `base` made the handle that detaches a panel when dragged: pressing it
/// neither moves the keyboard nor lets the panel jump, since the panel keeps
/// its offset from the pointer.
fn drag_handle(
    base: gpui::Div,
    id: (ElementId, &'static str),
    label: &SharedString,
    owner: gpui::EntityId,
    grab: &Rc<RefCell<Point<Pixels>>>,
    panel: &ScrollHandle,
) -> Stateful<gpui::Div> {
    let (grab, panel) = (Rc::clone(grab), panel.clone());
    base.id(id)
        .role(Role::Group)
        .aria_label(SharedString::from(format!("Move {label}")))
        .cursor_move()
        .on_mouse_down(MouseButton::Left, move |event, window, _cx| {
            window.prevent_default();
            *grab.borrow_mut() = event.position - panel.bounds().origin;
        })
        .on_drag(DragGhost { owner }, move |_ghost, _offset, _window, cx| {
            cx.new(|_| DragGhost { owner })
        })
}

/// What a popover card's contents get from the popover: the close button,
/// which dismisses the card and is where the keyboard starts, and the drag
/// handle that detaches it.
#[derive(Clone)]
pub struct CardChrome {
    id: ElementId,
    this: WeakEntity<Popover>,
    label: SharedString,
    close_focus: FocusHandle,
    panel: ScrollHandle,
    grab: Rc<RefCell<Point<Pixels>>>,
    theme: Theme,
}

impl CardChrome {
    /// The card's close button: quiet and small, named "Close" and the card's
    /// label.
    #[must_use]
    pub fn close_button(&self) -> Button {
        let this = self.this.clone();
        Button::icon(
            (self.id.clone(), "close"),
            IconName::Close,
            format!("Close {}", self.label),
            self.theme,
        )
        .variant(ButtonVariant::Quiet)
        .height(px(f32::from(self.theme.size.control)))
        .focus(&self.close_focus)
        .on_click(move |_event, window, cx| {
            let _ = this.update(cx, |popover, cx| popover.dismiss(window, cx));
        })
    }

    /// The card's theme, for the widgets laid inside it.
    #[must_use]
    pub const fn theme(&self) -> Theme {
        self.theme
    }

    /// The card's header row: the close button, `title` in the monospace
    /// font (wrapping anywhere, as an address or a name must), and `badge` at
    /// the right, on a faint fill over a hairline. It is also the handle the
    /// card is dragged by.
    #[must_use]
    pub fn header(
        &self,
        title: impl Into<SharedString>,
        badge: impl IntoElement,
        window: &Window,
    ) -> Stateful<gpui::Div> {
        let theme = self.theme;
        let mono = resolve_font_family(
            theme.typography.font_mono,
            "monospace",
            window.text_system().as_ref(),
        );
        self.draggable(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(HEADER_GAP))
                .px(px(HEADER_SIDE))
                .py(px(HEADER_TOP))
                .bg(gpui_color(theme.colors.fg.text.with_alpha(HEADER_ALPHA)))
                .border_b_1()
                .border_color(gpui_color(theme.colors.border.normal)),
        )
        .child(self.close_button())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(mono)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(badge)
    }

    /// `header` made the handle the card is dragged by.
    #[must_use]
    pub fn draggable(&self, header: gpui::Div) -> Stateful<gpui::Div> {
        drag_handle(
            header,
            (self.id.clone(), "drag-handle"),
            &self.label,
            self.this.entity_id(),
            &self.grab,
            &self.panel,
        )
    }
}

impl Render for Popover {
    // The panel is one declared tree: anchor, header, body, items and placement.
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let mut root = div()
            .relative()
            .flex_none()
            .when(self.anchor_variant == ButtonVariant::Field, |root| {
                root.w_full().min_w_0()
            });
        if self.free_anchor.is_none() {
            root = root.child(self.anchor(cx));
        }
        if !self.open {
            return root;
        }
        let margin = px(f32::from(theme.layout.overlay_margin));
        let gap = px(f32::from(theme.spacing.space_1));
        let viewport = window.viewport_size();
        let panel_size = fitted_panel_size(self.panel_size, viewport, margin);
        // A dropdown keeps its list height and scrolls; any other popover grows
        // to its content, up to the room below its anchor or, detached, the window.
        let anchor_rect = self.anchor_rect();
        let whole_window = (viewport.height - margin * 2.).max(px(0.));
        let (placement, max_height) = if self.free_anchor.is_some() {
            let (hang, height) = free_placement(anchor_rect, panel_size, viewport, margin + gap);
            (hang, height.max(px(0.)).min(whole_window))
        } else {
            let max_height = if self.dropdown {
                panel_size.height
            } else if self.position.is_some() {
                whole_window
            } else {
                let below = viewport.height - anchor_rect.bottom() - margin - gap;
                below.max(panel_size.height).min(whole_window)
            };
            (
                placement(anchor_rect, panel_size, viewport, margin + gap),
                max_height,
            )
        };
        let card = self.card.clone().map(|card| {
            let chrome = self.chrome();
            card(&chrome, window, cx)
        });
        let is_card = card.is_some();
        // A card opened by the pointer hangs beside it, centred on it. Its
        // size is last frame's, so it is asked to draw once more after its
        // first frame to find its centre.
        let beside = self
            .pointer
            .filter(|_| self.position.is_none())
            .map(|pointer| {
                let size = self.panel_bounds.bounds().size;
                if size.width <= px(0.) {
                    let this = self.this.clone();
                    window.on_next_frame(move |_window, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
                beside_origin(pointer, size, viewport)
            });
        let max_height = if beside.is_some() {
            (viewport.height - px(CARD_MARGIN) * 2.).max(px(0.))
        } else {
            max_height
        };
        let body = self
            .body
            .as_ref()
            .map(|body| body(window, cx))
            .filter(|form| !form.is_empty())
            .map(|form| {
                div()
                    .flex_none()
                    .px(px(f32::from(theme.spacing.space_2)))
                    .pb(px(f32::from(theme.spacing.space_2)))
                    .child(form.render(theme, window))
            });
        let actions_as_buttons = self.kind == PopoverKind::Details;
        let items = if actions_as_buttons {
            Vec::new()
        } else {
            (0..self.items.len())
                .map(|index| self.item_element(index))
                .collect::<Vec<_>>()
        };
        let actions = if actions_as_buttons && !self.items.is_empty() {
            Some(
                div()
                    .flex_none()
                    .px(px(f32::from(theme.spacing.space_4)))
                    .pb(px(f32::from(theme.spacing.space_4)))
                    .pt(px(f32::from(theme.spacing.space_2)))
                    .child(action_row(theme, false, self.action_buttons())),
            )
        } else {
            None
        };
        let accessibility = self.accessibility();
        let this = self.this.clone();
        let free_anchor = self.free_anchor;
        let anchor_bounds = self.anchor_bounds.clone();
        let detached = self.position.is_some();
        let radius = if self.dropdown {
            theme.radius.control.max(theme.radius.popover / 2)
        } else if self.compact {
            theme.radius.compact
        } else {
            theme.radius.popover
        };
        let content = surface(Surface::FloatingPanel, theme)
            .id((self.id.clone(), "input"))
            .occlude()
            .track_scroll(&self.panel_bounds)
            .capture_key_down(cx.listener(Popover::on_key_down))
            .on_drag_move(cx.listener(Popover::on_drag_move))
            .when(!detached, |content| {
                content.on_mouse_down_out(move |event, window, cx| {
                    if !free_anchor
                        .unwrap_or_else(|| anchor_bounds.bounds())
                        .contains(&event.position)
                    {
                        let _ = this.update(cx, |popover, cx| {
                            popover.close_without_focus(window, cx);
                        });
                    }
                })
            })
            .flex()
            .flex_col()
            .max_h(max_height)
            .overflow_hidden()
            .rounded(px(f32::from(radius)))
            .text_color(gpui_color(colors.fg.text))
            .text_size(px(f32::from(theme.typography.body)))
            .when(is_card, |content| {
                // A card fits its contents, and solidifies under the pointer.
                let solid = gpui_color(theme.glass.fill.with_alpha(u8::MAX));
                content
                    .line_height(relative(CARD_LINE_HEIGHT))
                    .hover(move |style| style.bg(solid))
            })
            .when(!is_card, |content| content.w(panel_size.width))
            .when(is_card, |content| {
                content.min_w(px(CARD_MIN_WIDTH)).max_w(panel_size.width)
            })
            .when(!self.dropdown && !is_card, |content| {
                content.child(self.header())
            })
            .child(
                // Only this part scrolls; the header and the action row stay put.
                div()
                    .id((self.id.clone(), "scroll"))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.panel_scroll)
                    .when(!is_card, |scroll| {
                        scroll.p(px(f32::from(theme.spacing.space_1)))
                    })
                    .when(!self.dropdown && !is_card, |scroll| {
                        scroll.pt(px(f32::from(theme.spacing.space_2)))
                    })
                    .children(card)
                    .children(body)
                    .children(items),
            )
            .children(actions);
        let panel = PopoverPanelElement {
            id: self.id.clone(),
            role: accessibility.role,
            label: accessibility.label,
            node_id: self.panel_node_id.clone(),
            content: content.into_any_element(),
        };

        // Above a modal (priority 2), so a picker inside a form is not covered by it.
        let floating = match (self.position, beside) {
            (Some(position), _) => anchored()
                .position(clamp_origin(
                    position,
                    self.panel_bounds.bounds().size,
                    viewport,
                    margin,
                ))
                .snap_to_window_with_margin(margin)
                .child(panel),
            (None, Some(origin)) => anchored()
                .position(origin)
                .snap_to_window_with_margin(px(CARD_MARGIN))
                .child(panel),
            (None, None) => anchored()
                .attach(anchor_rect, placement.target_corner)
                .anchor(placement.panel_anchor)
                .offset(placement.offset)
                .snap_to_window_with_margin(margin)
                .child(panel),
        };
        root = root.child(deferred(floating).with_priority(3));
        root
    }
}

/// Where a card of `size` hangs beside `pointer`: [`POINTER_OFFSET`] to its
/// right, or to its left when that would pass the window's edge, centred on
/// it vertically, and clamped [`CARD_MARGIN`] from every edge.
fn beside_origin(
    pointer: Point<Pixels>,
    size: Size<Pixels>,
    viewport: Size<Pixels>,
) -> Point<Pixels> {
    let (offset, margin) = (px(POINTER_OFFSET), px(CARD_MARGIN));
    let x = if pointer.x + offset + size.width + margin > viewport.width {
        pointer.x - offset - size.width
    } else {
        pointer.x + offset
    };
    clamp_origin(
        point(x, pointer.y - size.height / 2.),
        size,
        viewport,
        margin,
    )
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

/// Where a panel hangs from a free anchor, and how tall it may be: below the
/// anchor when a short panel fits there, otherwise above it when more room is
/// there, otherwise beside it.
fn free_placement(
    anchor: Bounds<Pixels>,
    panel: Size<Pixels>,
    viewport: Size<Pixels>,
    reserved: Pixels,
) -> (Placement, Pixels) {
    let below = viewport.height - anchor.bottom() - reserved;
    let above = anchor.top() - reserved;
    let wanted = panel.height.min(px(200.));
    if below >= wanted || below >= above {
        (
            Placement {
                target_corner: Anchor::BottomLeft,
                panel_anchor: Anchor::TopLeft,
                offset: point(px(0.), reserved),
            },
            below,
        )
    } else {
        (
            Placement {
                target_corner: Anchor::TopLeft,
                panel_anchor: Anchor::BottomLeft,
                offset: point(px(0.), -reserved),
            },
            above,
        )
    }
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
