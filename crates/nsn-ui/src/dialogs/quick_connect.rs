//! The Quick connect modal (`docs/00` §2): host, port, user and authentication.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    ScrollHandle, Subscription, Window,
};
use nsn_backend::RecentConnection;
use nsn_core::{BackendIdentity, ConnectTarget, CredentialProfile, CredentialRef};

use super::DialogEvent;
use super::form::{
    CheckRow, FormState, SharedForm, auth_options, field, parse_host, parse_port, parse_user,
    protocol_options,
};
use crate::ago::{ago, unix_now};
use crate::catalog_tree::direct_label;
use crate::tokens::Theme;
use crate::widgets::{
    Button, ButtonVariant, Field, Form, IconName, ListBox, ListRow, Modal, ModalEvent, ModalSize,
    Picker, PickerEvent, TextField, TextFieldEvent,
};

/// The default-authentication choice: no profile.
const ASK: &str = "Ask for a password";

/// The label of the host field, which a refusal names.
const HOST: &str = "Host";
/// The label of the port field, which a refusal names.
const PORT: &str = "Port";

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
    protocol: Entity<Picker>,
    auto_login: CheckRow,
    form: SharedForm,
    profiles: Vec<CredentialProfile>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl QuickConnectDialog {
    /// Build the dialog over the saved credential `profiles`.
    #[allow(clippy::too_many_lines)]
    pub fn new(
        profiles: &[CredentialProfile],
        recents: &[RecentConnection],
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
        let protocol = cx.new(|picker_cx| {
            Picker::new(
                "quick-connect-protocol",
                "Protocol",
                protocol_options(),
                "ssh",
                theme,
                picker_cx,
            )
        });
        let auto_login = CheckRow::new(
            "quick-connect-telnet-auto-login",
            "Log in at the device's prompts",
            false,
            cx,
        );
        let body = Body {
            form: Rc::clone(&form),
            host: host.clone(),
            port: port.clone(),
            user: user.clone(),
            auth: auth.clone(),
            protocol: protocol.clone(),
            auto_login: auto_login.clone(),
            profiles: profiles.to_vec(),
            recents: recents.to_vec(),
            scroll: ScrollHandle::new(),
            dialog: cx.weak_entity(),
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
            .with_description("Open a session without saving it")
            .with_confirm_keeps_open()
            .with_focusable(host.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(port.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(user.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(auth.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(protocol.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(auto_login.focus())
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
            cx.subscribe_in(
                &protocol,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| {
                    this.relabel_protocol(cx);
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
            protocol,
            auto_login,
            form,
            profiles: profiles.to_vec(),
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// The protocol picker drives the port placeholder and which fields show.
    fn relabel_protocol(&mut self, cx: &mut Context<Self>) {
        let default = if self.protocol.read(cx).selected() == "telnet" {
            "23"
        } else {
            "22"
        };
        self.port.update(cx, |field, field_cx| {
            field.set_placeholder(default, field_cx);
        });
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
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

    /// The protocol picker.
    #[must_use]
    pub fn protocol_picker(&self) -> Entity<Picker> {
        self.protocol.clone()
    }

    /// Whether Telnet login at the device's prompts is on.
    #[must_use]
    pub fn auto_login(&self) -> bool {
        self.auto_login.is_on()
    }

    /// Flip the Telnet prompt-login switch (used by the gallery).
    pub fn toggle_auto_login(&mut self) {
        self.auto_login.toggle();
    }

    /// The refusal text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the fields and, when they are valid, connect.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((target, title)) = self.target(window, cx) {
            self.finish(DialogEvent::Connect { target, title }, window, cx);
        }
    }

    /// Check the fields and, when they are valid, ask the shell to save them
    /// as a session under a name the user gives, and connect.
    pub fn save_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((target, title)) = self.target(window, cx) {
            self.finish(DialogEvent::ConnectAndSave { target, title }, window, cx);
        }
    }

    fn finish(&mut self, outcome: DialogEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.outcome = Some(outcome);
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    /// What the fields describe: the target to open and its tab's title, or
    /// nothing after saying what is wrong.
    fn target(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(ConnectTarget, String)> {
        let telnet = self.protocol.read(cx).selected() == "telnet";
        let host_text = self.host.read(cx).text().to_owned();
        let host_handle = self.host.clone();
        let host = match parse_host(&host_text) {
            Ok(host) => host,
            Err(text) => {
                self.fail(text, HOST, &host_handle, window, cx);
                return None;
            }
        };
        let default_port = if telnet { 23 } else { 22 };
        let port_text = self.port.read(cx).text().to_owned();
        let port_handle = self.port.clone();
        let port = match parse_port(&port_text) {
            Ok(port) => port.unwrap_or(default_port),
            Err(text) => {
                self.fail(text, PORT, &port_handle, window, cx);
                return None;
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
        // The tab is named by the host; the header's subtitle adds the user.
        let title = host.clone();
        let target = if telnet {
            ConnectTarget::Telnet {
                backend: BackendIdentity::Local,
                host,
                port,
                credential: credential.clone(),
                auto_login: self.auto_login.is_on() && credential.is_some(),
            }
        } else {
            ConnectTarget::Ssh {
                backend: BackendIdentity::Local,
                host,
                port,
                user,
                credential,
            }
        };
        Some((target, title))
    }

    fn fail(
        &mut self,
        text: &str,
        label: &'static str,
        focus: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form.borrow_mut().refuse_field(label, text);
        let handle = focus.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.redraw(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        let cleared = self.form.borrow_mut().clear_error();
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
    protocol: Entity<Picker>,
    auto_login: CheckRow,
    profiles: Vec<CredentialProfile>,
    recents: Vec<RecentConnection>,
    scroll: ScrollHandle,
    dialog: gpui::WeakEntity<QuickConnectDialog>,
    theme: Theme,
}

impl Body {
    fn render(&self, cx: &gpui::App) -> Form {
        let telnet = self.protocol.read(cx).selected() == "telnet";
        let selected = self.auth.read(cx).selected().to_owned();
        let profile_user = self
            .profiles
            .iter()
            .find(|profile| profile.id == selected)
            .and_then(|profile| profile.username.clone());
        let explanation = if selected.is_empty() {
            if telnet {
                "Without a login profile nothing is sent at the device's prompts.".to_owned()
            } else {
                "Without a profile the SSH agent is tried first, then you are asked for a password."
                    .to_owned()
            }
        } else if let Some(user) = &profile_user {
            format!("The profile signs in as {user}; the user above is not used.")
        } else {
            "The profile supplies the credential.".to_owned()
        };
        let form = self.form.borrow();
        let mut page = Form::new()
            .error(form.form_error())
            .field(Field::new(HOST, self.host.clone()).error(form.field_error(HOST)))
            .field(Field::new(PORT, self.port.clone()).error(form.field_error(PORT)))
            .field(
                Field::new("Protocol", self.protocol.clone())
                    .help("SSH, or Telnet for a device that predates SSH."),
            )
            .field(Field::new("Authentication", self.auth.clone()).help(explanation));
        if telnet {
            page = page.checkbox(self.auto_login.checkbox());
        } else {
            page = page.field(Field::new("User (optional)", self.user.clone()));
        }
        page.section(
            Some("Recent connections"),
            Form::new().list(self.recent_list()),
        )
        .custom(self.save_button())
    }

    /// The button that connects and also saves the host as a session.
    fn save_button(&self) -> Button {
        let dialog = self.dialog.clone();
        Button::new("quick-connect-save", "Connect & Save…", self.theme)
            .variant(ButtonVariant::Secondary)
            .on_click(move |_event, window, cx| {
                let _ = dialog.update(cx, |dialog, dialog_cx| dialog.save_step(window, dialog_cx));
            })
    }

    /// The last connections, newest first; choosing one fills the fields.
    fn recent_list(&self) -> ListBox {
        let now = unix_now();
        let rows = self.recents.iter().map(|recent| {
            let (host, port, user) = (self.host.clone(), self.port.clone(), self.user.clone());
            let auth = self.auth.clone();
            let protocol = self.protocol.clone();
            let known = self.profiles.clone();
            let recent = recent.clone();
            let label = direct_label(&recent);
            let detail = ago(now, recent.connected_at);
            ListRow::new(label, move |_window, cx| {
                host.update(cx, |field, field_cx| field.set_text(&recent.host, field_cx));
                let port_text = if recent.port == 22 {
                    String::new()
                } else {
                    recent.port.to_string()
                };
                port.update(cx, |field, field_cx| field.set_text(&port_text, field_cx));
                user.update(cx, |field, field_cx| {
                    let _ = &recent.user;
                    field.set_text(recent.user.as_deref().unwrap_or(""), field_cx);
                });
                protocol.update(cx, |picker, picker_cx| picker.choose("ssh", picker_cx));
                let profile = recent
                    .credential_profile_id
                    .clone()
                    .filter(|id| known.iter().any(|profile| profile.id == *id))
                    .unwrap_or_default();
                auth.update(cx, |picker, picker_cx| picker.choose(&profile, picker_cx));
            })
            .icon(Some(IconName::History))
            .detail(detail)
        });
        ListBox::new(
            "quick-connect-recent",
            "Recent connections",
            "No recent connections",
            &self.scroll,
        )
        .rows(rows)
    }
}

impl EventEmitter<DialogEvent> for QuickConnectDialog {}

impl Render for QuickConnectDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
