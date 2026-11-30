//! The New session and Edit session modal.
//!
//! The fields are those of `docs/00` §2 that M1 can use. A saved session has no
//! user name of its own: the login comes from its credential profile, or else
//! from the OS login (`docs/01` §3). Jump hosts, console and SFTP fields wait
//! for M2.

use std::rc::Rc;

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    Window, div, prelude::*, px,
};
use nsn_core::{CredentialProfile, SavedSession};

use super::form::{
    CheckRow, EndpointError, FormState, Saving, SharedForm, auth_options, await_save, error_line,
    field, folder_options, hint, parse_endpoint, parse_keepalive, theme_options,
};
use super::{DialogEvent, captioned};
use crate::sessions_source::{CatalogData, SessionDraft, SessionsSource};
use crate::tokens::Theme;
use crate::widgets::{
    Modal, ModalEvent, ModalSize, Picker, PickerEvent, TextField, TextFieldEvent,
};

/// The choice for a session that names no profile.
const DEFAULT_AUTH: &str = "Default: agent, then ask for a password";

/// The modal that creates a saved session or edits one.
///
/// Saving goes through the [`SessionsSource`]; the modal stays open while it
/// runs and a refusal is shown in the body. On success the dialog ends with
/// [`DialogEvent::Answered`] and the shell reloads the sidebar.
pub struct SessionDialog {
    modal: Entity<Modal>,
    id: Option<String>,
    name: Entity<TextField>,
    folder: Entity<Picker>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    auth: Entity<Picker>,
    legacy: CheckRow,
    keepalive: Entity<TextField>,
    theme_picker: Entity<Picker>,
    form: SharedForm,
    source: Rc<dyn SessionsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

/// The fields of the form, before they are placed in a modal.
struct Fields {
    name: Entity<TextField>,
    folder: Entity<Picker>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    auth: Entity<Picker>,
    legacy: CheckRow,
    keepalive: Entity<TextField>,
    theme_picker: Entity<Picker>,
}

impl Fields {
    /// Fields for a new session starting in `folder`, or filled from `edit`.
    fn new(
        edit: Option<&SavedSession>,
        folder: Option<&str>,
        catalog: &CatalogData,
        theme: Theme,
        cx: &mut Context<SessionDialog>,
    ) -> Self {
        let name = field("session-name", "Name", "Core router", theme, cx);
        let host = field("session-host", "Host", "core-rtr-01.example.net", theme, cx);
        let port = field("session-port", "Port", "22", theme, cx);
        let keepalive = field("session-keepalive", "Keepalive seconds", "off", theme, cx);
        let start_folder = edit
            .and_then(|session| session.folder_id.as_deref())
            .or(folder)
            .unwrap_or("");
        let folder_picker = cx.new(|picker_cx| {
            Picker::new(
                "session-folder",
                "Folder",
                folder_options(&catalog.snapshot.folders, None, "No folder"),
                start_folder,
                theme,
                picker_cx,
            )
        });
        let auth = cx.new(|picker_cx| {
            Picker::new(
                "session-auth",
                "Authentication",
                auth_options(&catalog.profiles, DEFAULT_AUTH),
                edit.and_then(|session| session.credential_profile_id.as_deref())
                    .unwrap_or(""),
                theme,
                picker_cx,
            )
        });
        let theme_picker = cx.new(|picker_cx| {
            Picker::new(
                "session-theme",
                "Terminal theme",
                theme_options(),
                edit.and_then(|session| session.terminal_theme_id.as_deref())
                    .unwrap_or(""),
                theme,
                picker_cx,
            )
        });
        let legacy = CheckRow::new(
            "session-legacy",
            "Enable legacy SSH algorithms",
            edit.is_some_and(|session| session.legacy_algorithms),
            cx,
        );
        if let Some(session) = edit {
            name.update(cx, |field, field_cx| {
                field.set_text(&session.name, field_cx);
            });
            host.update(cx, |field, field_cx| {
                field.set_text(session.host.as_deref().unwrap_or(""), field_cx);
            });
            if let Some(number) = session.port.filter(|port| *port != 22) {
                port.update(cx, |field, field_cx| {
                    field.set_text(&number.to_string(), field_cx);
                });
            }
            if let Some(seconds) = session.keepalive_seconds {
                keepalive.update(cx, |field, field_cx| {
                    field.set_text(&seconds.to_string(), field_cx);
                });
            }
        }
        Self {
            name,
            folder: folder_picker,
            host,
            port,
            auth,
            legacy,
            keepalive,
            theme_picker,
        }
    }
}

impl SessionDialog {
    /// Build the dialog. `edit` is the session to change, or none for a new one;
    /// `folder` is the folder a new session starts in.
    pub fn new(
        edit: Option<&SavedSession>,
        folder: Option<&str>,
        catalog: &CatalogData,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(std::cell::RefCell::new(FormState::default()));
        let fields = Fields::new(edit, folder, catalog, theme, cx);
        let body = Body {
            form: Rc::clone(&form),
            name: fields.name.clone(),
            folder: fields.folder.clone(),
            host: fields.host.clone(),
            port: fields.port.clone(),
            auth: fields.auth.clone(),
            legacy: fields.legacy.clone(),
            keepalive: fields.keepalive.clone(),
            theme_picker: fields.theme_picker.clone(),
            profiles: catalog.profiles.clone(),
            theme,
        };
        let title = if edit.is_some() {
            "Edit session"
        } else {
            "New session"
        };
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "session",
                title,
                "Cancel",
                "Save",
                move |_window, cx| body.render(cx),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("A saved SSH session in the sidebar")
            .with_confirm_keeps_open()
            .with_focusable(fields.name.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(fields.folder.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(fields.host.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(fields.port.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(fields.auth.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(fields.keepalive.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(fields.theme_picker.read(modal_cx).focus_handle(modal_cx))
            .with_action(fields.legacy.focus())
        });
        let subscriptions = Self::subscribe(&modal, &fields, window, cx);
        Self {
            modal,
            id: edit.map(|session| session.id.clone()),
            name: fields.name,
            folder: fields.folder,
            host: fields.host,
            port: fields.port,
            auth: fields.auth,
            legacy: fields.legacy,
            keepalive: fields.keepalive,
            theme_picker: fields.theme_picker,
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    fn subscribe(
        modal: &Entity<Modal>,
        fields: &Fields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subscriptions = vec![cx.subscribe_in(
            modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        )];
        for picker in [&fields.folder, &fields.auth, &fields.theme_picker] {
            subscriptions.push(cx.subscribe_in(
                picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
            ));
        }
        for text in [&fields.name, &fields.host, &fields.port, &fields.keepalive] {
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
        subscriptions
    }

    /// Show the dialog with the name field focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The session being edited, or none for a new one.
    #[must_use]
    pub fn editing(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// The name field.
    #[must_use]
    pub fn name_field(&self) -> Entity<TextField> {
        self.name.clone()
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

    /// The keepalive field.
    #[must_use]
    pub fn keepalive_field(&self) -> Entity<TextField> {
        self.keepalive.clone()
    }

    /// The folder picker.
    #[must_use]
    pub fn folder_picker(&self) -> Entity<Picker> {
        self.folder.clone()
    }

    /// The authentication picker.
    #[must_use]
    pub fn auth_picker(&self) -> Entity<Picker> {
        self.auth.clone()
    }

    /// The terminal theme picker.
    #[must_use]
    pub fn theme_picker(&self) -> Entity<Picker> {
        self.theme_picker.clone()
    }

    /// Whether **Enable legacy SSH algorithms** is ticked.
    #[must_use]
    pub fn legacy_algorithms(&self) -> bool {
        self.legacy.is_on()
    }

    /// Tick or untick **Enable legacy SSH algorithms**, as a click would.
    pub fn toggle_legacy_algorithms(&mut self, cx: &mut Context<Self>) {
        self.legacy.toggle();
        self.edited(cx);
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Whether the save is under way.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.form.borrow().busy
    }

    /// Check the fields and save.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let draft = match self.draft(cx) {
            Ok(draft) => draft,
            Err((target, text)) => {
                self.refuse(&text, &target, window, cx);
                return;
            }
        };
        let note = format!("Saved session {}", draft.name);
        let reply = self.source.save_session(self.id.as_deref(), draft);
        await_save(self, reply, note, window, cx);
    }

    /// The values typed, or the field to flag and why they were refused.
    fn draft(&self, cx: &Context<Self>) -> Result<SessionDraft, (Target, String)> {
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return Err((Target::Name, "Give the session a name.".to_owned()));
        }
        let (host, port) = parse_endpoint(self.host.read(cx).text(), self.port.read(cx).text())
            .map_err(|error| {
                let target = match error {
                    EndpointError::Host(_) => Target::Host,
                    EndpointError::Port(_) => Target::Port,
                };
                (target, error.text().to_owned())
            })?;
        let keepalive_seconds = parse_keepalive(self.keepalive.read(cx).text())
            .map_err(|text| (Target::Keepalive, text.to_owned()))?;
        let optional = |picker: &Entity<Picker>| {
            let value = picker.read(cx).selected();
            (!value.is_empty()).then(|| value.to_owned())
        };
        Ok(SessionDraft {
            name,
            folder_id: optional(&self.folder),
            host,
            port,
            credential_profile_id: optional(&self.auth),
            legacy_algorithms: self.legacy.is_on(),
            keepalive_seconds,
            terminal_theme_id: optional(&self.theme_picker),
        })
    }

    fn refuse(&mut self, text: &str, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        let entity = match target {
            Target::Name => &self.name,
            Target::Host => &self.host,
            Target::Port => &self.port,
            Target::Keepalive => &self.keepalive,
        };
        entity.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
        let handle = entity.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.form.borrow_mut().error = Some(text.to_owned());
        self.redraw(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().error.take().is_some() {
            for text in [&self.name, &self.host, &self.port, &self.keepalive] {
                text.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
        }
        self.redraw(cx);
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

impl Saving for SessionDialog {
    fn form(&self) -> &SharedForm {
        &self.form
    }

    fn modal_entity(&self) -> &Entity<Modal> {
        &self.modal
    }

    fn set_outcome(&mut self, outcome: DialogEvent) {
        self.outcome = Some(outcome);
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

/// The field a refusal is about.
enum Target {
    Name,
    Host,
    Port,
    Keepalive,
}

struct Body {
    form: SharedForm,
    name: Entity<TextField>,
    folder: Entity<Picker>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    auth: Entity<Picker>,
    legacy: CheckRow,
    keepalive: Entity<TextField>,
    theme_picker: Entity<Picker>,
    profiles: Vec<CredentialProfile>,
    theme: Theme,
}

impl Body {
    fn render(&self, cx: &gpui::App) -> gpui::AnyElement {
        let theme = self.theme;
        let gap = px(f32::from(theme.spacing.space_3));
        let selected = self.auth.read(cx).selected().to_owned();
        let user_note = match self.profiles.iter().find(|profile| profile.id == selected) {
            Some(profile) => match &profile.username {
                Some(user) => format!("Signs in as {user}."),
                None => "The profile names no user; your login name is used.".to_owned(),
            },
            None => "Signs in with your login name.".to_owned(),
        };
        let form = self.form.borrow();
        let half = || div().flex_1().min_w_0();
        let row = || div().flex().flex_row().gap(gap);
        // The body scrolls in a short window, so a refusal goes first, where it is seen.
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .pb(gap)
            .children(error_line(theme, &form))
            .child(
                row()
                    .child(half().child(captioned(theme, "Name", self.name.clone())))
                    .child(half().child(captioned(theme, "Folder", self.folder.clone()))),
            )
            .child(
                row()
                    .child(half().child(captioned(theme, "Host", self.host.clone())))
                    .child(
                        div()
                            .w(px(f32::from(theme.spacing.space_6 * 3)))
                            .child(captioned(theme, "Port", self.port.clone())),
                    ),
            )
            .child(captioned(theme, "Authentication", self.auth.clone()))
            .child(hint(theme, user_note))
            .child(
                row()
                    .child(half().child(captioned(
                        theme,
                        "Terminal theme",
                        self.theme_picker.clone(),
                    )))
                    .child(
                        div()
                            .w(px(f32::from(theme.spacing.space_6 * 5)))
                            .child(captioned(
                                theme,
                                "Keepalive seconds",
                                self.keepalive.clone(),
                            )),
                    ),
            )
            .child(self.legacy.element(theme))
            .into_any_element()
    }
}

impl EventEmitter<DialogEvent> for SessionDialog {}

impl Render for SessionDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
