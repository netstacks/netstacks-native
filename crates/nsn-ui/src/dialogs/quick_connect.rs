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
    EndpointError, FormState, SharedForm, auth_options, field, parse_endpoint, parse_user,
};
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
    form: SharedForm,
    profiles: Vec<CredentialProfile>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl QuickConnectDialog {
    /// Build the dialog over the saved credential `profiles`.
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
        let body = Body {
            form: Rc::clone(&form),
            host: host.clone(),
            port: port.clone(),
            user: user.clone(),
            auth: auth.clone(),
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
        let host = self.host.read(cx).text().to_owned();
        let port = self.port.read(cx).text().to_owned();
        let (host, port) = match parse_endpoint(&host, &port) {
            Ok(endpoint) => endpoint,
            Err(error) => {
                let (bad, label, other) = match error {
                    EndpointError::Host(_) => (self.host.clone(), HOST, self.port.clone()),
                    EndpointError::Port(_) => (self.port.clone(), PORT, self.host.clone()),
                };
                bad.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
                other.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
                self.fail(error.text(), label, &bad, window, cx);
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
        Some((
            ConnectTarget::Ssh {
                backend: BackendIdentity::Local,
                host,
                port,
                user,
                credential,
            },
            title,
        ))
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
    profiles: Vec<CredentialProfile>,
    recents: Vec<RecentConnection>,
    scroll: ScrollHandle,
    dialog: gpui::WeakEntity<QuickConnectDialog>,
    theme: Theme,
}

impl Body {
    fn render(&self, cx: &gpui::App) -> Form {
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
        Form::new()
            .error(form.form_error())
            .field(Field::new(HOST, self.host.clone()).error(form.field_error(HOST)))
            .field(Field::new(PORT, self.port.clone()).error(form.field_error(PORT)))
            .field(Field::new("User (optional)", self.user.clone()))
            .field(Field::new("Authentication", self.auth.clone()).help(explanation))
            .section(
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
                    field.set_text(recent.user.as_deref().unwrap_or(""), field_cx);
                });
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

/// Seconds since the Unix epoch, or 0 if the clock is before it.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

/// How long ago `at` was, as "2h ago"; nothing when the time is unknown.
pub(crate) fn ago(now: i64, at: i64) -> Option<String> {
    if at <= 0 {
        return None;
    }
    let seconds = now.saturating_sub(at).max(0);
    Some(match seconds {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86_399 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86_400),
    })
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn a_connection_time_reads_as_minutes_hours_or_days() {
        assert_eq!(ago(1_000, 0), None);
        assert_eq!(ago(1_000, 990).as_deref(), Some("just now"));
        assert_eq!(ago(1_000, 1_000 - 120).as_deref(), Some("2m ago"));
        assert_eq!(ago(100_000, 100_000 - 7_300).as_deref(), Some("2h ago"));
        assert_eq!(
            ago(1_000_000, 1_000_000 - 200_000).as_deref(),
            Some("2d ago")
        );
        assert_eq!(
            ago(10, 20).as_deref(),
            Some("just now"),
            "a clock that ran back"
        );
    }
}
