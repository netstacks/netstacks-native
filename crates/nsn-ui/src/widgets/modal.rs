//! Modal dialogs with trapped focus, guarded dismissal, and alert semantics.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, ElementId, Empty, EventEmitter, FocusHandle, KeyDownEvent, Role,
    ScrollHandle, SharedString, WeakEntity, WeakFocusHandle, Window, deferred, div, prelude::*, px,
    relative,
};

use crate::tokens::Theme;
use crate::widgets::{ContentFactory, focus_deferred, gpui_color, gpui_shadow};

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
    theme: Theme,
    size: ModalSize,
    body: ContentFactory,
    body_scroll: ScrollHandle,
    root_focus: FocusHandle,
    dismiss_focus: FocusHandle,
    confirm_focus: FocusHandle,
    keep_editing_focus: FocusHandle,
    discard_focus: FocusHandle,
    fields: Vec<FocusHandle>,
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

/// Behaviour switches the owner sets with the `with_` builders and setters.
#[derive(Clone, Copy, Default)]
struct ModalFlags {
    confirm_keeps_open: bool,
    confirm_blocked: bool,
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
        body: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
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
        body: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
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
        body: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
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
        body: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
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
            theme,
            size: ModalSize::default(),
            body: std::rc::Rc::new(body),
            body_scroll: ScrollHandle::new(),
            root_focus: cx.focus_handle().tab_stop(false),
            dismiss_focus: cx.focus_handle().tab_stop(true),
            confirm_focus: cx.focus_handle().tab_stop(true),
            keep_editing_focus: cx.focus_handle().tab_stop(true),
            discard_focus: cx.focus_handle().tab_stop(true),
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
    #[must_use]
    pub fn with_typed_confirmation(mut self, required: impl Into<SharedString>) -> Self {
        self.required_confirmation = Some(required.into());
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
        self.open = true;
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
            self.fields.first().unwrap_or(&self.dismiss_focus).clone()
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

    fn visible_focus_chain(&self) -> Vec<FocusHandle> {
        if self.discard_pending {
            let mut chain = vec![self.keep_editing_focus.clone()];
            if !self.is_busy() {
                chain.push(self.discard_focus.clone());
            }
            return chain;
        }

        let mut chain = self.fields.clone();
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
        let colors = self.theme.colors;
        let focus_color = gpui_color(self.theme.focus.color);
        let border_width = px(f32::from(self.theme.focus.width));
        let radius = px(f32::from(self.theme.radius.control));
        let horizontal_padding = px(f32::from(self.theme.spacing.space_3));
        let vertical_padding = px(f32::from(self.theme.spacing.space_2));
        let handle = match action {
            ButtonAction::Dismiss => &self.dismiss_focus,
            ButtonAction::Confirm => &self.confirm_focus,
            ButtonAction::KeepEditing => &self.keep_editing_focus,
            ButtonAction::Discard => &self.discard_focus,
        }
        .clone();
        handle.clone().tab_stop(activatable);

        let border = if action == ButtonAction::Discard
            || (action == ButtonAction::Confirm
                && (self.kind == ModalKind::Alert || self.flags.danger))
        {
            colors.danger
        } else {
            colors.border.control
        };
        let background = if activatable && matches!(action, ButtonAction::Confirm) {
            colors.bg.selected
        } else {
            colors.bg.selected_subtle
        };
        let foreground = if !activatable {
            colors.fg.muted
        } else if matches!(action, ButtonAction::Confirm) {
            colors.fg.on_selected
        } else {
            colors.fg.text
        };
        let this = self.this.clone();

        div()
            .id((
                self.id.clone(),
                match action {
                    ButtonAction::Dismiss => "dismiss",
                    ButtonAction::Confirm => "confirm",
                    ButtonAction::KeepEditing => "keep-editing",
                    ButtonAction::Discard => "discard",
                },
            ))
            .role(Role::Button)
            .aria_label(label.clone())
            .track_focus(&handle)
            .a11y_synthetic_children(move |builder| {
                if !activatable {
                    builder.parent_node().set_disabled();
                }
            })
            .cursor_pointer()
            .rounded(radius)
            .border(border_width)
            .border_color(gpui_color(border))
            .focus(move |style| style.border_color(focus_color))
            .bg(gpui_color(background))
            .text_color(gpui_color(foreground))
            .px(horizontal_padding)
            .py(vertical_padding)
            .on_click(move |_event, window, cx| {
                let _ = this.update(cx, |modal, cx| match action {
                    ButtonAction::Dismiss => modal.dismiss(window, cx),
                    ButtonAction::Confirm => modal.confirm(window, cx),
                    ButtonAction::KeepEditing => modal.keep_editing(window, cx),
                    ButtonAction::Discard => modal.discard(window, cx),
                });
            })
            .child(label)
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
}

impl EventEmitter<ModalEvent> for Modal {}

impl Render for Modal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return Empty.into_any_element();
        }

        let accessibility = self.accessibility();
        let colors = self.theme.colors;
        let busy = self.is_busy();
        let spacing = self.theme.spacing;
        let body = if self.discard_pending {
            div()
                .text_color(gpui_color(colors.fg.text))
                .child("Discard the typed changes?")
                .into_any_element()
        } else {
            (self.body)(window, cx)
        };
        let title = accessibility.label.clone();
        let actions = self.current_actions();

        let mut panel = div()
            .id(self.id.clone())
            .role(accessibility.role)
            .aria_label(accessibility.label)
            .track_focus(&self.root_focus)
            .a11y_synthetic_children(move |builder| {
                write_dialog_accessibility(builder.parent_node(), busy);
            })
            .capture_key_down(cx.listener(Modal::on_key_down))
            .flex()
            .flex_col()
            .w(self.size.width())
            .max_w_full()
            .max_h(relative(0.9))
            .overflow_hidden()
            .rounded(px(f32::from(self.theme.radius.dialog)))
            .bg(gpui_color(colors.bg.panel))
            .text_color(gpui_color(colors.fg.text))
            .text_size(px(f32::from(self.theme.typography.body)))
            .shadow(vec![gpui_shadow(self.theme.elevation.modal)])
            .when(self.flags.danger, |panel| {
                panel
                    .border(px(f32::from(self.theme.focus.width)))
                    .border_color(gpui_color(colors.danger))
            })
            .child(
                div()
                    .flex_none()
                    .when(self.flags.danger, |title| {
                        title.text_color(gpui_color(colors.danger))
                    })
                    .p(px(f32::from(spacing.space_4)))
                    .font_weight(gpui::FontWeight(f32::from(
                        self.theme.typography.title_weight,
                    )))
                    .text_size(px(f32::from(self.theme.typography.title)))
                    .child(title),
            )
            .child(
                div()
                    .id((self.id.clone(), "body"))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .px(px(f32::from(spacing.space_4)))
                    .child(body),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .justify_end()
                    .gap(px(f32::from(spacing.space_2)))
                    .p(px(f32::from(spacing.space_4)))
                    .children(actions),
            );
        if let Some(description) = &self.description {
            panel = panel.aria_description(description.clone());
        }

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
                .p(px(f32::from(spacing.space_5)))
                .child(panel),
        )
        .with_priority(2)
        .into_any_element()
    }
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
