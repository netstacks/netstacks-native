//! Modal dialogs with trapped focus, guarded dismissal, and alert semantics.

use std::cell::Cell;
use std::rc::Rc;

use std::cell::RefCell;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, DragMoveEvent, ElementId, Empty, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, Pixels, Point,
    Role, ScrollHandle, SharedString, Subscription, WeakEntity, WeakFocusHandle, Window, canvas,
    deferred, div, ease_out_quint, prelude::*, px,
};

use crate::tokens::Theme;
use crate::widgets::button::action_row;
use crate::widgets::{
    Button, ButtonVariant, DragGhost, Field, Form, FormFactory, Pages, Surface, TextField,
    TextFieldEvent, clamp_origin, focus_deferred, gpui_color, surface,
};

/// Widths supported by the shared modal container.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ModalSize {
    /// A compact dialog, 420 logical pixels wide.
    Small,
    /// A standard dialog, 560 logical pixels wide.
    #[default]
    Medium,
    /// A wide dialog, 760 logical pixels wide.
    Large,
}

impl ModalSize {
    /// Return the logical-pixel width prescribed by `docs/06` §6.
    #[must_use]
    pub const fn width(self) -> gpui::Pixels {
        match self {
            Self::Small => px(420.),
            Self::Medium => px(560.),
            Self::Large => px(760.),
        }
    }
}

/// The result of a modal completing or being dismissed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModalEvent {
    /// The modal was dismissed without confirming its action.
    Dismissed,
    /// The alert's explicitly focused and enabled confirm action was activated.
    Confirmed,
    /// The owner closed a form modal with [`Modal::close`] after its work finished.
    Closed,
}

/// The geometry of an open modal in its last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModalLayout {
    /// The panel's bounds in the window.
    pub panel: gpui::Bounds<Pixels>,
    /// The action row's bounds in the window.
    pub actions: gpui::Bounds<Pixels>,
    /// How far the body can scroll: zero when it fits.
    pub body_scroll_range: Pixels,
}

/// Accessibility state projected onto the modal and its inert page wrapper.
///
/// The stock headless GPUI test window does not activate AccessKit, so tests
/// assert this state as well as the keyboard and pointer behaviour that drives it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModalAccessibility {
    /// [`Role::Dialog`] or [`Role::AlertDialog`].
    pub role: Role,
    /// The visible title, also used as the accessible name.
    pub label: SharedString,
    /// Whether the rendered dialog node is marked modal.
    pub modal: bool,
    /// Whether the wrapped page node and its descendants are hidden from AT.
    pub page_hidden: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ModalKind {
    Dialog,
    Alert,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ChangeState {
    Idle,
    Underway,
}

/// The text field a typed confirmation draws, with what keeps it alive.
struct TypedConfirmation {
    field: Entity<TextField>,
    focus: FocusHandle,
    label: SharedString,
    _subscription: Subscription,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ButtonAction {
    Dismiss,
    Confirm,
    KeepEditing,
    Discard,
}

/// A generic centred modal or alert dialog.
///
/// Call [`Modal::inert_page`] around the page content and render this entity as
/// its sibling. Body controls are registered with [`Modal::with_focusable`];
/// their field implementations report edits through [`Modal::set_dirty`] and,
/// for an alert with typed confirmation, [`Modal::set_confirmation_text`].
pub struct Modal {
    id: ElementId,
    this: WeakEntity<Self>,
    kind: ModalKind,
    title: SharedString,
    description: Option<SharedString>,
    dismiss_label: SharedString,
    confirm_label: Option<SharedString>,
    required_confirmation: Option<SharedString>,
    confirmation_input: String,
    typed: Option<TypedConfirmation>,
    theme: Theme,
    size: ModalSize,
    body: FormFactory,
    body_scroll: ScrollHandle,
    panel_bounds: ScrollHandle,
    actions_bounds: ScrollHandle,
    position: Option<Point<Pixels>>,
    drag_grab: Rc<RefCell<Point<Pixels>>>,
    root_focus: FocusHandle,
    dismiss_focus: FocusHandle,
    confirm_focus: FocusHandle,
    keep_editing_focus: FocusHandle,
    discard_focus: FocusHandle,
    key_handler: Option<KeyHandler>,
    fields: Vec<FocusHandle>,
    pages: Option<Pages>,
    body_actions: Vec<FocusHandle>,
    opener: Option<WeakFocusHandle>,
    fallback: Option<WeakFocusHandle>,
    focus_generation: Rc<Cell<u64>>,
    open: bool,
    dirty: bool,
    change: ChangeState,
    discard_pending: bool,
    flags: ModalFlags,
}

/// Sees every key press before the modal does; `true` means it took the key.
type KeyHandler = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App) -> bool>;

/// Behaviour switches the owner sets with the `with_` builders and setters.
// Each switch is set on its own by the owner; they are not one state.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Default)]
struct ModalFlags {
    confirm_keeps_open: bool,
    confirm_blocked: bool,
    dismiss_keeps_open: bool,
    danger: bool,
}

struct ModalDefinition {
    kind: ModalKind,
    title: SharedString,
    dismiss_label: SharedString,
    confirm_label: Option<SharedString>,
}

impl Modal {
    /// Create a standard dialog with one dismiss action and no confirm action.
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        dismiss_label: impl Into<SharedString>,
        body: impl Fn(&mut Window, &mut App) -> Form + 'static,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::construct(
            id.into(),
            ModalDefinition {
                kind: ModalKind::Dialog,
                title: title.into(),
                dismiss_label: dismiss_label.into(),
                confirm_label: None,
            },
            body,
            theme,
            cx,
        )
    }

    /// Create an alert dialog whose initial focus is always the dismiss action.
    ///
    /// There is no default action and no modal-wide Enter-to-confirm path. Use
    /// [`Modal::with_typed_confirmation`] when confirmation must be earned by
    /// matching text such as a fingerprint prefix.
    pub fn alert(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        dismiss_label: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
        body: impl Fn(&mut Window, &mut App) -> Form + 'static,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::construct(
            id.into(),
            ModalDefinition {
                kind: ModalKind::Alert,
                title: title.into(),
                dismiss_label: dismiss_label.into(),
                confirm_label: Some(confirm_label.into()),
            },
            body,
            theme,
            cx,
        )
    }

    /// Create a form dialog: it opens on its first field and has a dismiss and a confirm action.
    ///
    /// Unlike an alert it has no typed confirmation and Enter in a field is the
    /// field's business (usually submit). Pair it with
    /// [`Modal::with_confirm_keeps_open`] when the work can be refused.
    pub fn form(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        dismiss_label: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
        body: impl Fn(&mut Window, &mut App) -> Form + 'static,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::construct(
            id.into(),
            ModalDefinition {
                kind: ModalKind::Dialog,
                title: title.into(),
                dismiss_label: dismiss_label.into(),
                confirm_label: Some(confirm_label.into()),
            },
            body,
            theme,
            cx,
        )
    }

    fn construct(
        id: ElementId,
        definition: ModalDefinition,
        body: impl Fn(&mut Window, &mut App) -> Form + 'static,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let ModalDefinition {
            kind,
            title,
            dismiss_label,
            confirm_label,
        } = definition;
        Self {
            id,
            this: cx.weak_entity(),
            kind,
            title,
            description: None,
            dismiss_label,
            confirm_label,
            required_confirmation: None,
            confirmation_input: String::new(),
            typed: None,
            theme,
            size: ModalSize::default(),
            body: Rc::new(body),
            body_scroll: ScrollHandle::new(),
            panel_bounds: ScrollHandle::new(),
            actions_bounds: ScrollHandle::new(),
            position: None,
            drag_grab: Rc::new(RefCell::new(Point::default())),
            root_focus: cx.focus_handle().tab_stop(false),
            dismiss_focus: cx.focus_handle().tab_stop(true),
            confirm_focus: cx.focus_handle().tab_stop(true),
            keep_editing_focus: cx.focus_handle().tab_stop(true),
            discard_focus: cx.focus_handle().tab_stop(true),
            key_handler: None,
            pages: None,
            fields: Vec::new(),
            body_actions: Vec::new(),
            opener: None,
            fallback: None,
            focus_generation: Rc::new(Cell::new(0)),
            open: false,
            dirty: false,
            change: ChangeState::Idle,
            discard_pending: false,
            flags: ModalFlags::default(),
        }
    }

    /// Set the modal width.
    #[must_use]
    pub fn with_size(mut self, size: ModalSize) -> Self {
        self.size = size;
        self
    }

    /// Add supplementary accessible description text.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Change the description under the title, or remove it with `None`
    /// (a dialog whose last step no longer asks the question it described).
    pub fn set_description(&mut self, description: Option<SharedString>, cx: &mut Context<Self>) {
        self.description = description;
        cx.notify();
    }

    /// The description under the title, if any.
    #[must_use]
    pub fn description(&self) -> Option<&SharedString> {
        self.description.as_ref()
    }

    /// Keep the modal open when its confirm action is activated.
    ///
    /// [`ModalEvent::Confirmed`] is emitted as before, but the owner decides when
    /// to end the modal, with [`Modal::close`] on success. A refusal therefore
    /// stays in the modal, as `docs/06` §6 requires.
    #[must_use]
    pub fn with_confirm_keeps_open(mut self) -> Self {
        self.flags.confirm_keeps_open = true;
        self
    }

    /// Mark the modal as dangerous: the title and the panel border use the danger colour.
    ///
    /// Colour is never the only signal; the title and body must say why.
    #[must_use]
    pub fn with_danger(mut self) -> Self {
        self.flags.danger = true;
        self
    }

    /// Require exact matching text before an alert's confirm action enables.
    ///
    /// The modal draws the text field itself under the body, labelled `label`
    /// and showing `placeholder`. The alert still opens on Cancel, and Enter in
    /// the field never confirms: only the confirm button does (`docs/06` §6).
    #[must_use]
    pub fn with_typed_confirmation(
        mut self,
        required: impl Into<SharedString>,
        label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let label = label.into();
        let placeholder = placeholder.into();
        let theme = self.theme;
        let id = (self.id.clone(), "typed-confirmation");
        let field =
            cx.new(|field_cx| TextField::new(id, label.clone(), placeholder, theme, field_cx));
        let subscription = cx.subscribe(&field, |this, field, event, cx| {
            if *event == TextFieldEvent::Changed {
                let text = field.read(cx).text().to_owned();
                this.set_confirmation_text(text, cx);
            }
        });
        self.required_confirmation = Some(required.into());
        let focus = field.read(cx).focus_handle(cx);
        self.typed = Some(TypedConfirmation {
            field,
            focus,
            label,
            _subscription: subscription,
        });
        self
    }

    /// The typed-confirmation field, when [`Modal::with_typed_confirmation`] added one.
    #[must_use]
    pub fn typed_field(&self) -> Option<Entity<TextField>> {
        self.typed.as_ref().map(|typed| typed.field.clone())
    }

    /// Let the owner take keys before the modal's own Tab, Escape and Enter rules
    /// see them, for a body with its own list navigation. The handler returns
    /// whether it took the key; the modal draws again after it.
    #[must_use]
    pub fn with_key_handler(
        mut self,
        handler: impl Fn(&KeyDownEvent, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.key_handler = Some(Rc::new(handler));
        self
    }

    /// Make the body a paged form: the page-change chord of the platform changes
    /// the page, and Tab follows the controls the shown page declares, then
    /// the fields registered with [`Modal::with_focusable`].
    #[must_use]
    pub fn with_pages(mut self, pages: Pages) -> Self {
        self.pages = Some(pages);
        self
    }

    /// Register a body field in the trapped sequential-focus order.
    ///
    /// The first registered field receives initial focus in a standard dialog.
    #[must_use]
    pub fn with_focusable(mut self, handle: FocusHandle) -> Self {
        handle.clone().tab_stop(true);
        self.fields.push(handle);
        self
    }

    /// Replace the registered fields, for a form whose set of fields changes
    /// while it is open (a field shown for one choice and hidden for another).
    ///
    /// Focus stays where it is; the next Tab follows the new order.
    pub fn set_focusables(
        &mut self,
        handles: impl IntoIterator<Item = FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.fields = handles
            .into_iter()
            .map(|handle| handle.tab_stop(true))
            .collect();
        cx.notify();
    }

    /// Register a body button that may be activated with Enter while focused.
    ///
    /// Alert body actions never become a default or an alias for the built-in
    /// confirm action; their own click handler determines what they do.
    #[must_use]
    pub fn with_action(mut self, handle: FocusHandle) -> Self {
        handle.clone().tab_stop(true);
        self.body_actions.push(handle);
        self
    }

    /// Replace the registered body actions, for an alert whose set of body
    /// buttons changes between openings.
    ///
    /// Focus stays where it is; the next Tab follows the new order.
    pub fn set_body_actions(
        &mut self,
        handles: impl IntoIterator<Item = FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.body_actions = handles
            .into_iter()
            .map(|handle| handle.tab_stop(true))
            .collect();
        cx.notify();
    }

    /// Set the content focus target used when the opener is no longer rendered.
    #[must_use]
    pub fn with_fallback_focus(mut self, handle: &FocusHandle) -> Self {
        self.fallback = Some(handle.downgrade());
        self
    }

    /// Open the modal and remember the control that opened it.
    pub fn open(&mut self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.opener = Some(opener.downgrade());
        crate::widgets::popover::close_active_popover(window, cx);
        crate::widgets::context_menu::close_context_menu(window, cx);
        self.open = true;
        // A modal reopens where it was designed to be, not where it was dragged.
        self.position = None;
        self.discard_pending = false;
        let initial = self.initial_focus_handle();
        self.schedule_focus(&initial, window, cx);
        cx.notify();
    }

    /// Request dismissal through the same path as Escape and the dismiss button.
    ///
    /// Busy state refuses dismissal. Dirty input opens the discard confirmation;
    /// Escape while that confirmation is visible keeps editing instead.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.is_busy() {
            return;
        }
        if self.discard_pending {
            self.keep_editing(window, cx);
            return;
        }
        if self.dirty {
            self.discard_pending = true;
            let keep_editing = self.keep_editing_focus.clone();
            self.schedule_focus(&keep_editing, window, cx);
            cx.notify();
            return;
        }
        if self.flags.dismiss_keeps_open {
            cx.emit(ModalEvent::Dismissed);
            return;
        }
        self.finish_close(ModalEvent::Dismissed, window, cx);
    }

    /// Close the modal from the owner, for example when the work behind a form succeeded.
    ///
    /// Emits [`ModalEvent::Closed`]. It ends the modal even while busy.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.finish_close(ModalEvent::Closed, window, cx);
        }
    }

    /// Activate the confirm action as the confirm button would, if it is enabled.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && self.confirm_enabled() {
            if self.flags.confirm_keeps_open {
                cx.emit(ModalEvent::Confirmed);
            } else {
                self.finish_close(ModalEvent::Confirmed, window, cx);
            }
        }
    }

    /// Keep the modal open when its dismiss action is activated, for a dialog
    /// whose dismiss button is a Cancel for work under way (`docs/11` M2-T16).
    ///
    /// [`ModalEvent::Dismissed`] is emitted as before, but the owner decides when
    /// to end the modal, with [`Modal::close`]. Escape and the button take the
    /// same path.
    pub fn set_dismiss_keeps_open(&mut self, keeps_open: bool, cx: &mut Context<Self>) {
        if self.flags.dismiss_keeps_open != keeps_open {
            self.flags.dismiss_keeps_open = keeps_open;
            cx.notify();
        }
    }

    /// Relabel the buttons for the next step of a dialog that has steps: the
    /// dismiss button, and the confirm button, or none to show only dismiss.
    ///
    /// Focus stays where it is; call [`Modal::refocus`] when the step changes
    /// what can take it.
    pub fn set_buttons(
        &mut self,
        dismiss_label: impl Into<SharedString>,
        confirm_label: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_label = dismiss_label.into();
        self.confirm_label = confirm_label;
        cx.notify();
    }

    /// The labels of the dismiss and confirm buttons now; no confirm label
    /// means the modal shows only its dismiss button.
    #[must_use]
    pub fn button_labels(&self) -> (SharedString, Option<SharedString>) {
        (self.dismiss_label.clone(), self.confirm_label.clone())
    }

    /// Move focus to where a freshly opened modal puts it, as when a dialog
    /// with steps shows its next step.
    pub fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            let initial = self.initial_focus_handle();
            self.schedule_focus(&initial, window, cx);
        }
    }

    /// Disable the confirm action for a reason the body explains, such as a wait.
    pub fn set_confirm_blocked(&mut self, blocked: bool, cx: &mut Context<Self>) {
        if self.flags.confirm_blocked != blocked {
            self.flags.confirm_blocked = blocked;
            cx.notify();
        }
    }

    /// Report whether the body contains unsaved typed input.
    pub fn set_dirty(&mut self, dirty: bool, cx: &mut Context<Self>) {
        if self.dirty != dirty {
            self.dirty = dirty;
            cx.notify();
        }
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    /// Set whether a change is under way, blocking every close path.
    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        let change = if busy {
            ChangeState::Underway
        } else {
            ChangeState::Idle
        };
        if self.change != change {
            self.change = change;
            cx.notify();
        }
    }

    /// Report the current typed-confirmation input without marking the form dirty.
    pub fn set_confirmation_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        if self.confirmation_input != text {
            self.confirmation_input = text;
            cx.notify();
        }
    }

    /// Whether the modal is currently rendered.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the discard confirmation currently replaces the modal body.
    #[must_use]
    pub const fn discard_pending(&self) -> bool {
        self.discard_pending
    }

    /// Whether a change is under way and close requests are blocked.
    #[must_use]
    pub const fn is_busy(&self) -> bool {
        matches!(self.change, ChangeState::Underway)
    }

    /// Whether typed confirmation and busy state currently allow confirmation.
    #[must_use]
    pub fn confirm_enabled(&self) -> bool {
        self.confirm_label.is_some()
            && !self.is_busy()
            && !self.flags.confirm_blocked
            && self
                .required_confirmation
                .as_ref()
                .is_none_or(|required| self.confirmation_input.as_str() == required.as_str())
    }

    /// Return the focus target used when the current view was opened.
    #[must_use]
    pub fn initial_focus_handle(&self) -> FocusHandle {
        if self.discard_pending {
            self.keep_editing_focus.clone()
        } else if self.kind == ModalKind::Alert {
            self.dismiss_focus.clone()
        } else {
            self.pages
                .as_ref()
                .map(Pages::focus_chain)
                .and_then(|chain| chain.into_iter().next())
                .or_else(|| self.fields.first().cloned())
                .unwrap_or_else(|| self.dismiss_focus.clone())
        }
    }

    /// Return the alert confirm action's handle for explicit caller focus moves.
    #[must_use]
    pub fn confirm_focus_handle(&self) -> Option<FocusHandle> {
        self.confirm_label
            .as_ref()
            .map(|_| self.confirm_focus.clone())
    }

    /// Project current dialog and inert-page accessibility state.
    #[must_use]
    pub fn accessibility(&self) -> ModalAccessibility {
        ModalAccessibility {
            role: if self.kind == ModalKind::Alert || self.discard_pending {
                Role::AlertDialog
            } else {
                Role::Dialog
            },
            label: if self.discard_pending {
                SharedString::new_static("Discard changes?")
            } else {
                self.title.clone()
            },
            modal: self.open,
            page_hidden: self.open,
        }
    }

    /// Wrap page content so an open modal makes it inert and hidden from AT.
    ///
    /// GPUI has no high-level `aria_hidden` builder at this revision. Its public
    /// `A11ySubtreeBuilder` exposes the raw AccessKit node, which does support
    /// `set_hidden`; this method uses that supported escape hatch. The returned
    /// wrapper is unstyled so the caller can size it.
    #[must_use]
    pub fn inert_page(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        content: impl IntoElement,
    ) -> gpui::Stateful<gpui::Div> {
        let hidden = self.open;
        let this = self.this.clone();
        div()
            .id(id)
            .role(Role::Group)
            .aria_label(label)
            .capture_key_down(move |_event, window, cx| {
                if hidden {
                    cx.stop_propagation();
                    let _ = this.update(cx, |modal, cx| {
                        let initial = modal.initial_focus_handle();
                        modal.schedule_focus(&initial, window, cx);
                    });
                }
            })
            .a11y_synthetic_children(move |builder| {
                write_page_accessibility(builder.parent_node(), hidden);
            })
            .child(content)
    }

    fn typed_handle(&self) -> Option<FocusHandle> {
        self.typed.as_ref().map(|typed| typed.focus.clone())
    }

    fn visible_focus_chain(&self) -> Vec<FocusHandle> {
        if self.discard_pending {
            let mut chain = vec![self.keep_editing_focus.clone()];
            if !self.is_busy() {
                chain.push(self.discard_focus.clone());
            }
            return chain;
        }

        let mut chain = self
            .pages
            .as_ref()
            .map_or_else(Vec::new, Pages::focus_chain);
        chain.extend(self.typed_handle());
        chain.extend(self.fields.clone());
        chain.extend(self.body_actions.clone());
        if !self.is_busy() {
            chain.push(self.dismiss_focus.clone());
        }
        if self.confirm_enabled() {
            chain.push(self.confirm_focus.clone());
        }
        chain
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pages) = self.pages.clone()
            && self.open
            && !self.discard_pending
            && let Some(forward) = pages.chord(event)
        {
            cx.stop_propagation();
            if !self.is_busy() {
                pages.step(forward);
                if let Some(first) = pages.focus_chain().into_iter().next() {
                    self.schedule_focus(&first, window, cx);
                }
                cx.notify();
            }
            return;
        }
        if let Some(handler) = self.key_handler.clone()
            && self.open
            && handler(event, window, cx)
        {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // A popover opened from inside the form takes Escape and Tab first.
        if matches!(event.keystroke.key.as_str(), "escape" | "tab")
            && crate::widgets::popover::dismiss_active_popover(window, cx)
        {
            cx.stop_propagation();
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.dismiss(window, cx);
            }
            "tab" => {
                cx.stop_propagation();
                let chain = self.visible_focus_chain();
                if chain.is_empty() {
                    return;
                }
                let focused = window.focused(cx);
                let current = chain
                    .iter()
                    .position(|handle| focused.as_ref() == Some(handle));
                let next = if event.keystroke.modifiers.shift {
                    current.map_or(chain.len() - 1, |index| {
                        if index == 0 {
                            chain.len() - 1
                        } else {
                            index - 1
                        }
                    })
                } else {
                    current.map_or(0, |index| (index + 1) % chain.len())
                };
                let target = chain[next].clone();
                self.schedule_focus(&target, window, cx);
            }
            "enter" if self.kind == ModalKind::Alert => {
                let focused = window.focused(cx);
                let body_action = !self.is_busy()
                    && self
                        .body_actions
                        .iter()
                        .any(|handle| focused.as_ref() == Some(handle));
                let activate = if self.discard_pending {
                    focused.as_ref() == Some(&self.keep_editing_focus)
                        || (focused.as_ref() == Some(&self.discard_focus) && !self.is_busy())
                } else {
                    body_action
                        || focused.as_ref() == Some(&self.dismiss_focus)
                        || (focused.as_ref() == Some(&self.confirm_focus) && self.confirm_enabled())
                };
                if !activate {
                    // In particular, Enter in the typed-confirmation field and
                    // Enter on any other non-button must never confirm.
                    cx.stop_propagation();
                }
            }
            _ => {}
        }
    }

    fn keep_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.discard_pending = false;
        let initial = self.initial_focus_handle();
        self.schedule_focus(&initial, window, cx);
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_busy() {
            self.finish_close(ModalEvent::Dismissed, window, cx);
        }
    }

    fn finish_close(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.discard_pending = false;
        self.dirty = false;
        self.change = ChangeState::Idle;
        self.confirmation_input.clear();

        self.restore_focus(window, cx);

        cx.emit(event);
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

    fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.focus_generation.get().wrapping_add(1);
        self.focus_generation.set(generation);
        let current_generation = self.focus_generation.clone();
        let this = self.this.clone();
        let expected = window.focused(cx);
        let opener = self.opener.as_ref().and_then(WeakFocusHandle::upgrade);
        let fallback = self.fallback.as_ref().and_then(WeakFocusHandle::upgrade);
        window.on_next_frame(move |window, _cx| {
            window.on_next_frame(move |window, cx| {
                let current = this.upgrade().is_some() && current_generation.get() == generation;
                if current
                    && window.focused(cx) == expected
                    && let Some(target) = restore_target(opener.as_ref(), fallback.as_ref(), window)
                {
                    window.focus(&target, cx);
                }
            });
        });
    }

    fn action_button(
        &self,
        action: ButtonAction,
        label: SharedString,
        activatable: bool,
    ) -> AnyElement {
        let handle = match action {
            ButtonAction::Dismiss => &self.dismiss_focus,
            ButtonAction::Confirm => &self.confirm_focus,
            ButtonAction::KeepEditing => &self.keep_editing_focus,
            ButtonAction::Discard => &self.discard_focus,
        }
        .clone();
        handle.clone().tab_stop(activatable);
        let variant = match action {
            ButtonAction::Discard => ButtonVariant::Danger,
            ButtonAction::Confirm if self.flags.danger => ButtonVariant::Danger,
            ButtonAction::Confirm => ButtonVariant::Primary,
            ButtonAction::Dismiss | ButtonAction::KeepEditing => ButtonVariant::Secondary,
        };
        let this = self.this.clone();
        Button::new(
            (
                self.id.clone(),
                match action {
                    ButtonAction::Dismiss => "dismiss",
                    ButtonAction::Confirm => "confirm",
                    ButtonAction::KeepEditing => "keep-editing",
                    ButtonAction::Discard => "discard",
                },
            ),
            label,
            self.theme,
        )
        .variant(variant)
        .focus(&handle)
        .enabled(activatable)
        .height(px(f32::from(self.theme.size.dialog_button)))
        .fill_width(self.theme.layout.dialog_centered)
        .on_click(move |_event, window, cx| {
            let _ = this.update(cx, |modal, cx| match action {
                ButtonAction::Dismiss => modal.dismiss(window, cx),
                ButtonAction::Confirm => modal.confirm(window, cx),
                ButtonAction::KeepEditing => modal.keep_editing(window, cx),
                ButtonAction::Discard => modal.discard(window, cx),
            });
        })
        .into_any_element()
    }

    fn current_actions(&self) -> Vec<AnyElement> {
        if self.discard_pending {
            vec![
                self.action_button(
                    ButtonAction::KeepEditing,
                    SharedString::new_static("Keep editing"),
                    true,
                ),
                self.action_button(
                    ButtonAction::Discard,
                    SharedString::new_static("Discard"),
                    !self.is_busy(),
                ),
            ]
        } else if self.confirm_label.is_some() {
            vec![
                self.action_button(
                    ButtonAction::Dismiss,
                    self.dismiss_label.clone(),
                    !self.is_busy(),
                ),
                self.action_button(
                    ButtonAction::Confirm,
                    self.confirm_label
                        .clone()
                        .unwrap_or_else(|| SharedString::new_static("Confirm")),
                    self.confirm_enabled(),
                ),
            ]
        } else {
            vec![self.action_button(
                ButtonAction::Dismiss,
                self.dismiss_label.clone(),
                !self.is_busy(),
            )]
        }
    }

    /// Where the user dragged the dialog, as its top-left corner in the
    /// window, or `None` while it sits at its default, centred place.
    #[must_use]
    pub const fn position(&self) -> Option<Point<Pixels>> {
        self.position
    }

    /// The dialog panel's bounds in the window, as of the last frame.
    #[must_use]
    pub fn panel_bounds(&self) -> gpui::Bounds<Pixels> {
        self.panel_bounds.bounds()
    }

    /// Where the panel, its action row and its body ended up in the last
    /// frame, to check that a dialog fits its window.
    #[must_use]
    pub fn layout(&self) -> ModalLayout {
        ModalLayout {
            panel: self.panel_bounds.bounds(),
            actions: self.actions_bounds.bounds(),
            body_scroll_range: self.body_scroll.max_offset().y,
        }
    }

    fn on_drag_move(
        &mut self,
        event: &DragMoveEvent<DragGhost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).owner != self.this.entity_id() {
            return;
        }
        let grab = *self.drag_grab.borrow();
        let wanted = event.event.position - grab;
        self.position = Some(clamp_origin(
            wanted,
            self.panel_bounds.bounds().size,
            window.viewport_size(),
            px(f32::from(self.theme.layout.overlay_margin)),
        ));
        cx.notify();
    }

    /// Whether the body hides content above and below its view, from the
    /// last frame's scroll position.
    fn body_overflow(&self) -> (bool, bool) {
        body_overflow(&self.body_scroll)
    }

    /// The body: the one part that scrolls. While it hides content, the edge
    /// that hides it shows a hairline and a scroll thumb shows where the view
    /// is, so content cut at an edge reads as more to scroll to.
    fn body_element(&self, body: impl IntoElement) -> AnyElement {
        let theme = self.theme;
        let spacing = theme.spacing;
        let handle = self.body_scroll.clone();
        let drawn = self.body_overflow();
        let range = handle.max_offset().y;
        let view = handle.bounds().size.height;
        let thumb = (range > px(0.5) && view > px(0.)).then(|| {
            let content = view + range;
            let length = (view * (view / content)).max(px(f32::from(spacing.space_5)));
            let scrolled = (-handle.offset().y).clamp(px(0.), range);
            let top = (view - length) * (scrolled / range);
            div()
                .absolute()
                .right(px(2.))
                .top(top)
                .w(px(f32::from(spacing.space_1)))
                .h(length)
                .rounded(px(f32::from(theme.radius.capsule)))
                .bg(gpui_color(theme.colors.border.control))
        });
        // The scroll range is known only once the body is laid out: when it
        // changes what the edges should show, draw again.
        let watch = canvas(
            move |_bounds, window, cx| {
                if body_overflow(&handle) != drawn {
                    window.defer(cx, |window, _cx| window.refresh());
                }
            },
            |_bounds, (), _window, _cx| {},
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .id((self.id.clone(), "body"))
                    .debug_selector(|| "modal-body".to_owned())
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .px(px(f32::from(spacing.space_4)))
                    .py(px(f32::from(spacing.space_1)))
                    .child(body),
            )
            .child(watch)
            .children(thumb)
            .into_any_element()
    }

    fn header(&self) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let accessibility_label = if self.discard_pending {
            SharedString::new_static("Discard changes?")
        } else {
            self.title.clone()
        };
        let grab = Rc::clone(&self.drag_grab);
        let panel = self.panel_bounds.clone();
        let owner = self.this.entity_id();
        let centered = theme.layout.dialog_centered;
        div()
            .id((self.id.clone(), "drag-handle"))
            .role(Role::Group)
            .aria_label(SharedString::from(format!("Move {accessibility_label}")))
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(f32::from(theme.spacing.space_1)))
            .px(px(f32::from(theme.spacing.space_4)))
            .pt(px(f32::from(theme.spacing.space_4)))
            .pb(px(f32::from(theme.spacing.space_3)))
            .when(self.body_overflow().0, |header| {
                header
                    .border_b_1()
                    .border_color(gpui_color(colors.border.normal))
            })
            .when(centered, |header| header.items_center().text_center())
            .cursor_move()
            .on_mouse_down(MouseButton::Left, move |event, window, _cx| {
                // Pressing the handle neither moves the keyboard nor lets the
                // panel jump: the panel keeps its offset from the pointer.
                window.prevent_default();
                *grab.borrow_mut() = event.position - panel.bounds().origin;
            })
            .on_drag(DragGhost { owner }, move |_ghost, _offset, _window, cx| {
                cx.new(|_| DragGhost { owner })
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .when(self.flags.danger, |title| {
                        title.text_color(gpui_color(colors.danger))
                    })
                    .font_weight(FontWeight(f32::from(theme.typography.title_weight)))
                    .text_size(px(f32::from(theme.typography.title)))
                    .child(accessibility_label),
            )
            .when_some(
                self.description.clone().filter(|_| !self.discard_pending),
                |header, description| {
                    header.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_color(gpui_color(colors.fg.muted))
                            .text_size(px(f32::from(theme.typography.caption)))
                            .child(description),
                    )
                },
            )
            .into_any_element()
    }
}

impl EventEmitter<ModalEvent> for Modal {}

impl Render for Modal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return Empty.into_any_element();
        }

        let accessibility = self.accessibility();
        let theme = self.theme;
        let colors = theme.colors;
        let busy = self.is_busy();
        let spacing = theme.spacing;
        let margin = px(f32::from(theme.layout.overlay_margin));
        let viewport = window.viewport_size();
        let body = if self.discard_pending {
            Form::new().text("Discard the typed changes?")
        } else {
            let body = (self.body)(window, cx);
            match &self.typed {
                Some(typed) => body.field(Field::new(typed.label.clone(), typed.field.clone())),
                None => body,
            }
        }
        .render(theme, window);
        let actions = self.current_actions();
        // A window resize reflows the dialog: a dragged one is pulled back in.
        if let Some(position) = self.position {
            self.position = Some(clamp_origin(
                position,
                self.panel_bounds.bounds().size,
                viewport,
                margin,
            ));
        }

        let mut panel = surface(Surface::DialogPanel, theme)
            .id(self.id.clone())
            .role(accessibility.role)
            .aria_label(accessibility.label)
            .track_focus(&self.root_focus)
            .track_scroll(&self.panel_bounds)
            .a11y_synthetic_children(move |builder| {
                write_dialog_accessibility(builder.parent_node(), busy);
            })
            .capture_key_down(cx.listener(Modal::on_key_down))
            .on_drag_move(cx.listener(Modal::on_drag_move))
            .flex()
            .flex_col()
            .w(self.size.width())
            .max_w((viewport.width - margin * 2.).max(px(0.)))
            .max_h((viewport.height - margin * 2.).max(px(0.)))
            .overflow_hidden()
            .rounded(px(f32::from(theme.radius.dialog)))
            .when(self.flags.danger, |panel| {
                panel.border_color(gpui_color(colors.danger))
            })
            .text_color(gpui_color(colors.fg.text))
            .text_size(px(f32::from(theme.typography.body)))
            .child(self.header())
            // Only the body scrolls: the title and the actions stay in view.
            .child(self.body_element(body))
            .child(
                div()
                    .id((self.id.clone(), "actions"))
                    .track_scroll(&self.actions_bounds)
                    .flex_none()
                    .px(px(f32::from(spacing.space_4)))
                    .pt(px(f32::from(spacing.space_3)))
                    .pb(px(f32::from(spacing.space_4)))
                    // The footer bar: a darker tint under a hairline.
                    .bg(gpui_color(theme.glass.footer))
                    .border_t_1()
                    .border_color(gpui_color(theme.glass.border))
                    .child(action_row(theme, theme.layout.dialog_centered, actions)),
            );
        if let Some(description) = &self.description {
            panel = panel.aria_description(description.clone());
        }
        if let Some(position) = self.position {
            panel = panel.absolute().left(position.x).top(position.y);
        }
        let panel = open_animation(panel, &theme, self.id.clone());

        deferred(
            div()
                .absolute()
                .inset_0()
                .size_full()
                .occlude()
                .bg(gpui_color(colors.overlay.scrim))
                .flex()
                .items_center()
                .justify_center()
                .child(panel),
        )
        .with_priority(2)
        .into_any_element()
    }
}

/// Opening fades the panel in. It does not move: an offset would shift its
/// laid-out bounds mid-animation. With reduced motion the duration is zero
/// and the panel just appears.
fn open_animation(panel: gpui::Stateful<gpui::Div>, theme: &Theme, id: ElementId) -> AnyElement {
    if theme.motion.normal_ms == 0 {
        return panel.into_any_element();
    }
    panel
        .with_animation(
            (id, "open"),
            Animation::new(theme.motion.normal()).with_easing(ease_out_quint()),
            gpui::Styled::opacity,
        )
        .into_any_element()
}

fn restore_target(
    opener: Option<&FocusHandle>,
    fallback: Option<&FocusHandle>,
    window: &Window,
) -> Option<FocusHandle> {
    opener
        .filter(|handle| handle.is_rendered(window))
        .cloned()
        .or_else(|| fallback.cloned())
}

fn write_dialog_accessibility(node: &mut gpui::accesskit::Node, busy: bool) {
    node.set_modal();
    if busy {
        node.set_busy();
    }
}

fn write_page_accessibility(node: &mut gpui::accesskit::Node, hidden: bool) {
    if hidden {
        node.set_hidden();
    }
}

/// Whether the body scrolled by `handle` hides content above and below its
/// view. Half a pixel is rounding, not content.
fn body_overflow(handle: &ScrollHandle) -> (bool, bool) {
    let range = handle.max_offset().y;
    let scrolled = -handle.offset().y;
    (scrolled > px(0.5), range - scrolled > px(0.5))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_sizes_match_the_design() {
        assert_eq!(ModalSize::Small.width(), px(420.));
        assert_eq!(ModalSize::Medium.width(), px(560.));
        assert_eq!(ModalSize::Large.width(), px(760.));
    }

    #[test]
    fn raw_accesskit_nodes_carry_modal_busy_and_hidden_flags() {
        let mut dialog = gpui::accesskit::Node::new(Role::AlertDialog);
        write_dialog_accessibility(&mut dialog, true);
        assert!(dialog.is_modal());
        assert!(dialog.is_busy());

        let mut page = gpui::accesskit::Node::new(Role::Group);
        write_page_accessibility(&mut page, true);
        assert!(page.is_hidden());
        let mut visible_page = gpui::accesskit::Node::new(Role::Group);
        write_page_accessibility(&mut visible_page, false);
        assert!(!visible_page.is_hidden());
    }
}
