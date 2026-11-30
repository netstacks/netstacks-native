//! The password, passphrase and keyboard-interactive prompt (`docs/03` §3).

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    Window, div, prelude::*, px,
};
use nsn_backend::{SecretPrompt, SecretPromptKind};
use nsn_core::Secret;
use tokio::sync::mpsc;

use super::DialogEvent;
use crate::tokens::Theme;
use crate::widgets::{Modal, ModalEvent, ModalSize, TextField, TextFieldEvent};

/// A modal with one field for one secret the device or the key asked for.
///
/// The field is masked unless the server asked for an echoed answer. The text
/// leaves the field only as a [`Secret`] on the answer channel, and the field is
/// overwritten when the dialog closes, however it closes. Cancelling sends no
/// answer: the owner abandons the connection (a dropped answer channel alone
/// cannot end the wait, because the event is still buffered).
pub struct SecretDialog {
    modal: Entity<Modal>,
    field: Entity<TextField>,
    respond: mpsc::Sender<Secret<String>>,
    _subscriptions: Vec<Subscription>,
}

impl SecretDialog {
    /// Build the dialog for `prompt`. Open it with [`SecretDialog::open`].
    pub fn new(
        prompt: &SecretPrompt,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let masked = !prompt.echo;
        let message = prompt.message.clone();
        let field = cx.new(|field_cx| {
            TextField::new("secret-prompt-field", message.clone(), "", theme, field_cx)
                .with_masked(masked)
        });
        let title = match prompt.kind {
            SecretPromptKind::Password => "Password",
            SecretPromptKind::Passphrase => "Key passphrase",
            SecretPromptKind::KeyboardInteractive => "Authentication",
        };
        let body_field = field.clone();
        let body_message = prompt.message.clone();
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "secret-prompt",
                title,
                "Cancel",
                "Continue",
                move |_window, _cx| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(f32::from(theme.spacing.space_2)))
                        .pb(px(f32::from(theme.spacing.space_3)))
                        .child(body_message.clone())
                        .child(body_field.clone())
                        .into_any_element()
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_description("The answer goes to the device and is never stored here")
            .with_focusable(field.read(modal_cx).focus_handle(modal_cx))
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &modal,
                window,
                |this, _modal, event: &ModalEvent, _window, cx| this.on_modal_event(*event, cx),
            ),
            cx.subscribe_in(
                &field,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| {
                    if *event == TextFieldEvent::Submit {
                        this.modal
                            .update(cx, |modal, modal_cx| modal.confirm(window, modal_cx));
                    }
                },
            ),
        ];
        Self {
            modal,
            field,
            respond: prompt.respond.clone(),
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the field focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// Close the dialog without an answer, for example when its tab closed.
    pub fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The answer field.
    #[must_use]
    pub fn field(&self) -> Entity<TextField> {
        self.field.clone()
    }

    fn on_modal_event(&mut self, event: ModalEvent, cx: &mut Context<Self>) {
        let answered = event == ModalEvent::Confirmed;
        if answered {
            let answer = Secret::new(self.field.read(cx).text().to_owned());
            // The connection may have given up while the dialog was open.
            let _ = self.respond.try_send(answer);
        }
        self.field.update(cx, TextField::clear);
        cx.emit(if answered {
            DialogEvent::Answered { note: None }
        } else {
            DialogEvent::Cancelled
        });
    }
}

impl EventEmitter<DialogEvent> for SecretDialog {}

impl Render for SecretDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
