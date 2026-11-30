//! The Quick connect modal (`docs/00` §2): host, port, user and authentication.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    Window, div, prelude::*, px,
};
use nsn_core::{BackendIdentity, ConnectTarget, CredentialProfile, CredentialRef};

use super::form::{
    EndpointError, FormState, SharedForm, auth_options, error_line, field, hint, parse_endpoint,
    parse_user,
};
use super::{DialogEvent, captioned};
use crate::tokens::Theme;
use crate::widgets::{
    Modal, ModalEvent, ModalSize, Picker, PickerEvent, TextField, TextFieldEvent,
};

/// The default-authentication choice: no profile.
const ASK: &str = "Ask for a password";

/// A modal that opens an SSH tab for a host typed by the user.
///
/// Authentication is the default (the SSH agent, then keyboard-interactive, then
/// a password prompt) or one of the saved credential profiles: a key from the
/// vault, the agent, or a stored password. A profile's own user name wins over
/// the one typed here (`docs/01` §3). Nothing is saved: the dialog ends with
/// [`DialogEvent::Connect`] and the shell opens the tab.
pub struct QuickConnectDialog {
    modal: Entity<Modal>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    user: Entity<TextField>,
    auth: Entity<Picker>,
    form: SharedForm,
    profiles: Vec<CredentialProfile>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl QuickConnectDialog {
    /// Build the dialog over the saved credential `profiles`.
    pub fn new(
        profiles: &[CredentialProfile],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let host = field(
            "quick-connect-host",
            "Host",
            "core-rtr-01.example.net",
            theme,
            cx,
        );
        let port = field("quick-connect-port", "Port", "22", theme, cx);
        let user = field("quick-connect-user", "User", "", theme, cx);
        let auth = cx.new(|picker_cx| {
            Picker::new(
                "quick-connect-auth",
                "Authentication",
                auth_options(profiles, ASK),
                "",
                theme,
                picker_cx,
            )
        });
        let body = Body {
            form: Rc::clone(&form),
            host: host.clone(),
            port: port.clone(),
            user: user.clone(),
            auth: auth.clone(),
            profiles: profiles.to_vec(),
            theme,
        };
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "quick-connect",
                "Quick connect",
                "Cancel",
                "Connect",
                move |_window, cx| body.render(cx),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("Open an SSH session without saving it")
            .with_confirm_keeps_open()
            .with_focusable(host.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(port.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(user.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(auth.read(modal_cx).focus_handle(modal_cx))
        });
        let mut subscriptions = vec![
            cx.subscribe_in(
                &modal,
                window,
                |this, _modal, event: &ModalEvent, window, cx| {
                    this.on_modal_event(*event, window, cx);
                },
            ),
            cx.subscribe_in(
                &auth,
                window,
                |this, _auth, _event: &PickerEvent, _window, cx| {
                    this.edited(cx);
                },
            ),
        ];
        for text in [&host, &port, &user] {
            subscriptions.push(cx.subscribe_in(
                text,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => this.submit(window, cx),
                    TextFieldEvent::Changed => this.edited(cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        Self {
            modal,
            host,
            port,
            user,
            auth,
            form,
            profiles: profiles.to_vec(),
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the host field focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The host field.
    #[must_use]
    pub fn host_field(&self) -> Entity<TextField> {
        self.host.clone()
    }

    /// The port field.
    #[must_use]
    pub fn port_field(&self) -> Entity<TextField> {
        self.port.clone()
    }

    /// The user field.
    #[must_use]
    pub fn user_field(&self) -> Entity<TextField> {
        self.user.clone()
    }

    /// The authentication picker.
    #[must_use]
    pub fn auth_picker(&self) -> Entity<Picker> {
        self.auth.clone()
    }

    /// The refusal text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the fields and, when they are valid, connect.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host.read(cx).text().to_owned();
        let port = self.port.read(cx).text().to_owned();
        let (host, port) = match parse_endpoint(&host, &port) {
            Ok(endpoint) => endpoint,
            Err(error) => {
                let (bad, other) = match error {
                    EndpointError::Host(_) => (self.host.clone(), self.port.clone()),
                    EndpointError::Port(_) => (self.port.clone(), self.host.clone()),
                };
                bad.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
                other.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
                self.fail(error.text(), &bad, window, cx);
                return;
            }
        };
        let user = parse_user(self.user.read(cx).text());
        let profile = self.auth.read(cx).selected().to_owned();
        let credential = (!profile.is_empty()
            && self
                .profiles
                .iter()
                .any(|candidate| candidate.id == profile))
        .then(|| CredentialRef::from(profile));
        let title = match &user {
            Some(user) if credential.is_none() => format!("{user}@{host}"),
            _ => host.clone(),
        };
        self.outcome = Some(DialogEvent::Connect {
            target: ConnectTarget::Ssh {
                backend: BackendIdentity::Local,
                host,
                port,
                user,
                credential,
            },
            title,
        });
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    fn fail(
        &mut self,
        text: &str,
        focus: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form.borrow_mut().error = Some(text.to_owned());
        let handle = focus.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.redraw(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        let cleared = self.form.borrow_mut().error.take().is_some();
        if cleared {
            for text in [&self.host, &self.port] {
                text.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
        }
        self.redraw(cx);
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

/// What the modal body reads on each frame.
struct Body {
    form: SharedForm,
    host: Entity<TextField>,
    port: Entity<TextField>,
    user: Entity<TextField>,
    auth: Entity<Picker>,
    profiles: Vec<CredentialProfile>,
    theme: Theme,
}

impl Body {
    fn render(&self, cx: &gpui::App) -> gpui::AnyElement {
        let theme = self.theme;
        let gap = px(f32::from(theme.spacing.space_3));
        let selected = self.auth.read(cx).selected().to_owned();
        let profile_user = self
            .profiles
            .iter()
            .find(|profile| profile.id == selected)
            .and_then(|profile| profile.username.clone());
        let explanation = if selected.is_empty() {
            "Without a profile the SSH agent is tried first, then you are asked for a password."
                .to_owned()
        } else if let Some(user) = &profile_user {
            format!("The profile signs in as {user}; the user above is not used.")
        } else {
            "The profile supplies the credential.".to_owned()
        };
        let form = self.form.borrow();
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .pb(gap)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(gap)
                    .child(
                        div()
                            .flex_1()
                            .child(captioned(theme, "Host", self.host.clone())),
                    )
                    .child(
                        div()
                            .w(px(f32::from(theme.spacing.space_6 * 3)))
                            .child(captioned(theme, "Port", self.port.clone())),
                    ),
            )
            .child(captioned(theme, "User (optional)", self.user.clone()))
            .child(captioned(theme, "Authentication", self.auth.clone()))
            .child(hint(theme, explanation))
            .children(error_line(theme, &form))
            .into_any_element()
    }
}

impl EventEmitter<DialogEvent> for QuickConnectDialog {}

impl Render for QuickConnectDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
