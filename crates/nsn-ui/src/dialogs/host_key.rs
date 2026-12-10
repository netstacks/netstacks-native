//! The unknown and changed host-key modals (`docs/03` §5.3).

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_backend::{HostKeyAnswer, HostKeyPrompt, HostKeyPromptKind};
use tokio::sync::mpsc;

use super::DialogEvent;
use super::randomart::randomart;
use crate::tokens::Theme;
use crate::widgets::{
    Code, Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent, Tone,
};

/// How many characters of the new fingerprint the user must type to trust a changed key.
const CONFIRMATION_LENGTH: usize = 4;

/// The caption and accessible name of an unknown key's fingerprint.
const FINGERPRINT: &str = "SHA256 fingerprint";

/// The first characters of `fingerprint` after its `SHA256:` label.
///
/// The label is the same for every key, so typing it would prove nothing.
fn confirmation_prefix(fingerprint: &str) -> String {
    fingerprint
        .strip_prefix("SHA256:")
        .unwrap_or(fingerprint)
        .chars()
        .take(CONFIRMATION_LENGTH)
        .collect()
}

/// What the body shows, copied out of the prompt once.
#[derive(Clone)]
struct HostKeyFacts {
    endpoint: String,
    hop: Option<String>,
    key_type: String,
    fingerprint: String,
    art: Option<String>,
    previous: Option<(String, String)>,
}

/// The modal for an unknown or a changed SSH host key.
///
/// It is an alert: Cancel is focused and nothing is the default action, so an
/// Enter typed into the terminal a moment too late cancels. A changed key is red,
/// shows the old and the new fingerprint side by side and enables **Trust and
/// connect** only after the first four characters of the new fingerprint are typed.
pub struct HostKeyDialog {
    modal: Entity<Modal>,
    typed: Option<Entity<TextField>>,
    required: Option<String>,
    respond: mpsc::Sender<HostKeyAnswer>,
    _subscriptions: Vec<Subscription>,
}

impl HostKeyDialog {
    /// Build the dialog for `prompt`. Open it with [`HostKeyDialog::open`].
    pub fn new(
        prompt: &HostKeyPrompt,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let changed = matches!(prompt.kind, HostKeyPromptKind::Changed { .. });
        let fingerprint = prompt.presented.fingerprint.to_string();
        let hop = prompt.hop.as_ref().map(ToString::to_string);
        let facts = HostKeyFacts {
            endpoint: format!("{}:{}", prompt.endpoint.host(), prompt.endpoint.port()),
            hop: hop.clone(),
            key_type: prompt.presented.key_type.clone(),
            art: randomart(
                &prompt.presented.fingerprint,
                &prompt.presented.key_type,
                &prompt.presented.public_key,
            ),
            previous: match &prompt.kind {
                HostKeyPromptKind::Changed { previous } => Some((
                    previous.key_type.clone(),
                    previous.fingerprint_sha256.to_string(),
                )),
                HostKeyPromptKind::Unknown => None,
            },
            fingerprint,
        };
        let required = changed.then(|| confirmation_prefix(&facts.fingerprint));
        let typed = required.as_ref().map(|_| {
            cx.new(|field_cx| {
                TextField::new(
                    "host-key-typed",
                    "First four characters of the new fingerprint",
                    "Type the first four characters",
                    theme,
                    field_cx,
                )
            })
        });
        let body_typed = typed.clone();
        let title = match (changed, &hop) {
            (true, Some(hop)) => format!("Host key changed \u{2014} {hop}"),
            (false, Some(hop)) => format!("Unknown host key \u{2014} {hop}"),
            (true, None) => "Host key changed".to_owned(),
            (false, None) => "Unknown host key".to_owned(),
        };
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::alert(
                "host-key",
                title,
                "Cancel",
                "Trust and connect",
                move |_window, _cx| host_key_body(&facts, body_typed.as_ref()),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Large)
            .with_description(if changed {
                "The key this device presented is not the one you trusted before"
            } else {
                "This device has not been seen before; check its fingerprint"
            });
            if changed {
                modal = modal.with_danger();
            }
            if let Some(required) = &required {
                modal = modal.with_typed_confirmation(required.clone());
            }
            if let Some(typed) = &typed {
                modal = modal.with_focusable(typed.read(modal_cx).focus_handle(modal_cx));
            }
            modal
        });
        let mut subscriptions = vec![cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, _window, cx| this.on_modal_event(*event, cx),
        )];
        if let Some(typed) = &typed {
            subscriptions.push(cx.subscribe(typed, |this, field, event, cx| {
                if *event == TextFieldEvent::Changed {
                    let text = field.read(cx).text().to_owned();
                    this.modal.update(cx, |modal, modal_cx| {
                        modal.set_confirmation_text(text, modal_cx);
                    });
                }
            }));
        }
        Self {
            modal,
            typed,
            required,
            respond: prompt.respond.clone(),
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with Cancel focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// Cancel the connection and close the dialog, for example when its tab closed.
    pub fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The typed-confirmation field of a changed-key dialog.
    #[must_use]
    pub fn typed_field(&self) -> Option<Entity<TextField>> {
        self.typed.clone()
    }

    /// The characters that unlock **Trust and connect** for a changed key.
    #[must_use]
    pub fn required_prefix(&self) -> Option<&str> {
        self.required.as_deref()
    }

    fn on_modal_event(&mut self, event: ModalEvent, cx: &mut Context<Self>) {
        let trusted = event == ModalEvent::Confirmed;
        // The handshake may already have given up (its 120 s wait ended).
        let _ = self.respond.try_send(if trusted {
            HostKeyAnswer::Trust
        } else {
            HostKeyAnswer::Cancel
        });
        cx.emit(if trusted {
            DialogEvent::Answered { note: None }
        } else {
            DialogEvent::Cancelled
        });
    }
}

impl EventEmitter<DialogEvent> for HostKeyDialog {}

impl Render for HostKeyDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

fn host_key_body(facts: &HostKeyFacts, typed: Option<&Entity<TextField>>) -> Form {
    let art = facts.art.as_ref().map(|art| {
        Code::new(
            "host-key-randomart",
            "Randomart picture of the key",
            art.clone(),
        )
        .image()
    });
    let mut body = if let Some((previous_type, previous_fingerprint)) = &facts.previous {
        let before = format!("Trusted before ({previous_type})");
        let now = format!("Presented now ({})", facts.key_type);
        Form::new()
            .status(
                "host-key-warning",
                Tone::Danger,
                format!(
                    "The key of {} changed. Someone may be intercepting the connection.",
                    facts.endpoint
                ),
            )
            .columns([
                Form::new().code(
                    Some(before.clone()),
                    Code::new("host-key-previous", before, previous_fingerprint.clone()),
                ),
                Form::new().code(
                    Some(now.clone()),
                    Code::new("host-key-presented", now, facts.fingerprint.clone())
                        .tone(Tone::Danger),
                ),
            ])
    } else {
        let mut form = Form::new().text(format!(
            "You have not connected to {} before. Compare this fingerprint with the \
             one you expect before you trust it.",
            facts.endpoint
        ));
        if let Some(hop) = &facts.hop {
            form = form.value("Hop", hop.clone());
        }
        form.value("Device", facts.endpoint.clone())
            .value("Key type", facts.key_type.clone())
            .code(
                Some(FINGERPRINT),
                Code::new(
                    "host-key-fingerprint",
                    FINGERPRINT,
                    facts.fingerprint.clone(),
                ),
            )
    };
    if let Some(art) = art {
        body = body.code(Some("Randomart"), art);
    }
    if let Some(typed) = typed {
        body = body.field(Field::new("Type to trust", typed.clone()).help(
            "To trust this key, type the first four characters of the new fingerprint, \
             after SHA256:",
        ));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::confirmation_prefix;

    #[test]
    fn the_confirmation_prefix_skips_the_hash_label_and_is_case_sensitive() {
        assert_eq!(confirmation_prefix("SHA256:aBcDeFgh"), "aBcD");
        assert_eq!(confirmation_prefix("no-label"), "no-l");
        assert_eq!(confirmation_prefix("SHA256:ab"), "ab");
    }
}
