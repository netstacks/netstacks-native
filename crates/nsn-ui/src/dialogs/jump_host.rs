//! The New and Edit jump host modal (`docs/11` M2-T5).

use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_core::{CredentialProfile, JumpHost};

use super::DialogEvent;
use super::form::{
    FormState, Saving, SharedForm, auth_options, await_save, field, parse_host, parse_port,
    through_jump_options,
};
use crate::sessions_source::{JumpHostDraft, SessionsSource};
use crate::tokens::Theme;
use crate::widgets::{
    Field, Form, Modal, ModalEvent, ModalSize, Picker, PickerEvent, TextField, TextFieldEvent,
};

const NAME: &str = "Name";
const HOST: &str = "Host";
const PORT: &str = "Port";
const DEFAULT_AUTH: &str = "Default: agent, then ask for a password";

/// The modal that creates a dedicated SSH jump host or edits one.
pub struct JumpHostDialog {
    modal: Entity<Modal>,
    id: Option<String>,
    name: Entity<TextField>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    profile: Entity<Picker>,
    through: Entity<Picker>,
    form: SharedForm,
    source: Rc<dyn SessionsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl JumpHostDialog {
    /// Build the dialog. `edit` is the jump host to change, or none for a new one.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn new(
        edit: Option<&JumpHost>,
        jump_hosts: &[JumpHost],
        profiles: &[CredentialProfile],
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(std::cell::RefCell::new(FormState::default()));
        let name = field("jump-name", NAME, "Production bastion", theme, cx);
        let host = field("jump-host", HOST, "bastion.example.net", theme, cx);
        let port = field("jump-port", PORT, "22", theme, cx);
        let profile = cx.new(|picker_cx| {
            Picker::new(
                "jump-profile",
                "Credential profile",
                auth_options(profiles, DEFAULT_AUTH),
                edit.and_then(|hop| hop.credential_profile_id.as_deref())
                    .unwrap_or(""),
                theme,
                picker_cx,
            )
        });
        let through = cx.new(|picker_cx| {
            Picker::new(
                "jump-through",
                "Through",
                through_jump_options(jump_hosts, profiles, edit.map(|hop| hop.id.as_str())),
                edit.and_then(|hop| hop.parent_jump_host_id.as_deref())
                    .unwrap_or(""),
                theme,
                picker_cx,
            )
        });
        if let Some(hop) = edit {
            name.update(cx, |field, field_cx| field.set_text(&hop.name, field_cx));
            host.update(cx, |field, field_cx| field.set_text(&hop.host, field_cx));
            port.update(cx, |field, field_cx| {
                field.set_text(&hop.port.to_string(), field_cx);
            });
        }
        let body = Body {
            form: Rc::clone(&form),
            name: name.clone(),
            host: host.clone(),
            port: port.clone(),
            profile: profile.clone(),
            through: through.clone(),
        };
        let title = if edit.is_some() {
            "Edit jump host"
        } else {
            "New jump host"
        };
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "jump-host",
                title,
                "Cancel",
                "Save",
                move |_window, _cx| body.render(),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("An SSH bastion used to reach internal networks")
            .with_confirm_keeps_open()
            .with_focusable(name.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(host.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(port.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(profile.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(through.read(modal_cx).focus_handle(modal_cx))
        });
        let mut subscriptions = vec![cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| {
                this.on_modal_event(*event, window, cx);
            },
        )];
        for picker in [&profile, &through] {
            subscriptions.push(cx.subscribe_in(
                picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
            ));
        }
        for text in [&name, &host, &port] {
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
            id: edit.map(|hop| hop.id.clone()),
            name,
            host,
            port,
            profile,
            through,
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the name field focused.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the host window's inert page and tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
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

    /// The credential profile picker.
    #[must_use]
    pub fn profile_picker(&self) -> Entity<Picker> {
        self.profile.clone()
    }

    /// The Through jump host picker.
    #[must_use]
    pub fn through_picker(&self) -> Entity<Picker> {
        self.through.clone()
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the fields and save.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            self.refuse(
                NAME,
                "Give the jump host a name.",
                &self.name.clone(),
                window,
                cx,
            );
            return;
        }
        let host = match parse_host(self.host.read(cx).text()) {
            Ok(host) => host,
            Err(text) => {
                self.refuse(HOST, text, &self.host.clone(), window, cx);
                return;
            }
        };
        let port = match parse_port(self.port.read(cx).text()) {
            Ok(port) => port.unwrap_or(22),
            Err(text) => {
                self.refuse(PORT, text, &self.port.clone(), window, cx);
                return;
            }
        };
        let optional = |picker: &Entity<Picker>| {
            let value = picker.read(cx).selected();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let draft = JumpHostDraft {
            name: name.clone(),
            host,
            port,
            credential_profile_id: optional(&self.profile),
            parent_jump_host_id: optional(&self.through),
        };
        let note = format!("Saved jump host {name}");
        let reply = self.source.save_jump_host(self.id.as_deref(), draft);
        await_save(self, reply, note, window, cx);
    }

    fn refuse(
        &mut self,
        label: &'static str,
        text: &str,
        entity: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        entity.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
        let handle = entity.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.form.borrow_mut().refuse_field(label, text);
        self.redraw(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error() {
            for entity in [&self.name, &self.host, &self.port] {
                entity.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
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

impl Saving for JumpHostDialog {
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

struct Body {
    form: SharedForm,
    name: Entity<TextField>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    profile: Entity<Picker>,
    through: Entity<Picker>,
}

impl Body {
    fn render(&self) -> Form {
        let form = self.form.borrow();
        let text = |label: &'static str, entity: &Entity<TextField>| {
            Field::new(label, entity.clone()).error(form.field_error(label))
        };
        Form::new()
            .error(form.form_error())
            .field(text(NAME, &self.name))
            .field(text(HOST, &self.host))
            .field(text(PORT, &self.port))
            .field(Field::new("Profile", self.profile.clone()))
            .field(
                Field::new("Through", self.through.clone())
                    .help("Optional outer jump host to chain through first (up to 8 hops)."),
            )
    }
}

impl EventEmitter<DialogEvent> for JumpHostDialog {}

impl Render for JumpHostDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
