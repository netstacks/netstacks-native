//! The New and Edit credential profile modal.
//!
//! A profile is a name, a login name and how to authenticate: a stored password,
//! a private key imported into the vault, or the SSH agent. The secret goes to
//! the vault through the [`SessionsSource`]; the catalogue keeps only a reference
//! (`docs/01` §3). When the vault is locked or missing, the dialog stays open and
//! asks the shell for the vault modal (`DialogEvent::NeedsVault`).

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_backend::SecretChange;
use nsn_core::{CredentialKind, CredentialProfile, Secret};

use super::form::{FormState, Saving, SharedForm, await_save, field};
use super::{DialogEvent, VaultDialogKind};
use crate::sessions_source::{FailureKind, ProfileDraft, SessionsSource, SourceFailure};
use crate::tokens::Theme;
use crate::widgets::{
    Field, Form, Modal, ModalEvent, ModalSize, Picker, PickerEvent, PickerOption, TextField,
    TextFieldEvent,
};

/// The label of the name field, which a refusal names.
const NAME: &str = "Name";
/// The label of the key file field, which a refusal names.
const KEY_FILE: &str = "Private key file";

/// The modal that creates a credential profile or edits one.
pub struct ProfileDialog {
    modal: Entity<Modal>,
    existing: Option<CredentialProfile>,
    name: Entity<TextField>,
    kind: Entity<Picker>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    key_file: Entity<TextField>,
    form: SharedForm,
    source: Rc<dyn SessionsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

/// The kind a picker value stands for.
fn kind_of(value: &str) -> CredentialKind {
    match value {
        "key" => CredentialKind::Key,
        "agent" => CredentialKind::Agent,
        _ => CredentialKind::Password,
    }
}

/// `~/x` as the user's home directory plus `x`; any other path as typed.
fn expand_home(path: &str) -> PathBuf {
    let home = ["HOME", "USERPROFILE"]
        .into_iter()
        .find_map(std::env::var_os)
        .filter(|home| !home.is_empty());
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

/// The fields of the form, before they are placed in a modal.
struct Fields {
    name: Entity<TextField>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    key_file: Entity<TextField>,
    kind: Entity<Picker>,
}

impl Fields {
    /// Fields for a new profile, or filled from `edit`.
    fn new(
        edit: Option<&CredentialProfile>,
        theme: Theme,
        cx: &mut Context<ProfileDialog>,
    ) -> Self {
        let holds_secret = edit.is_some_and(|profile| profile.vault_record_id.is_some());
        let name = field("profile-name", "Name", "Lab routers", theme, cx);
        let username = field("profile-user", "User", "admin", theme, cx);
        let password = cx.new(|field_cx| {
            TextField::new(
                "profile-password",
                "Password",
                if holds_secret {
                    "Leave empty to keep the saved password"
                } else {
                    "Leave empty to be asked at each connect"
                },
                theme,
                field_cx,
            )
            .with_masked(true)
        });
        let key_file = field(
            "profile-key-file",
            "Private key file",
            if holds_secret {
                "Leave empty to keep the imported key"
            } else {
                "~/.ssh/id_ed25519"
            },
            theme,
            cx,
        );
        let start = edit.map_or("password", |profile| match profile.kind {
            CredentialKind::Key => "key",
            CredentialKind::Agent => "agent",
            CredentialKind::Password | CredentialKind::Certificate => "password",
        });
        let kind = cx.new(|picker_cx| {
            Picker::new(
                "profile-kind",
                "Authentication",
                vec![
                    PickerOption::new("password", "Password"),
                    PickerOption::new("key", "Private key file, imported into the vault"),
                    PickerOption::new("agent", "SSH agent"),
                ],
                start,
                theme,
                picker_cx,
            )
        });
        if let Some(profile) = edit {
            name.update(cx, |field, field_cx| {
                field.set_text(&profile.name, field_cx);
            });
            username.update(cx, |field, field_cx| {
                field.set_text(profile.username.as_deref().unwrap_or(""), field_cx);
            });
        }
        Self {
            name,
            username,
            password,
            key_file,
            kind,
        }
    }

    /// The tab order: the fields the chosen kind shows.
    fn focus_order(&self, cx: &gpui::App) -> Vec<FocusHandle> {
        let secret = match self.kind.read(cx).selected() {
            "password" => Some(self.password.read(cx).focus_handle(cx)),
            "key" => Some(self.key_file.read(cx).focus_handle(cx)),
            _ => None,
        };
        [
            Some(self.name.read(cx).focus_handle(cx)),
            Some(self.kind.read(cx).focus_handle(cx)),
            Some(self.username.read(cx).focus_handle(cx)),
            secret,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

impl ProfileDialog {
    /// Build the dialog. `edit` is the profile to change, or none for a new one.
    pub fn new(
        edit: Option<&CredentialProfile>,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = if edit.is_some() {
            "Edit credential profile"
        } else {
            "New credential profile"
        };
        Self::build(edit, edit.cloned(), title, source, theme, window, cx)
    }

    /// A new profile filled in from `original`, named as its copy. The
    /// password or key stays in the original's vault record: the copy asks
    /// for its own.
    pub fn duplicate(
        original: &CredentialProfile,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut copy = original.clone();
        copy.name = format!("{} copy", original.name);
        copy.vault_record_id = None;
        Self::build(
            Some(&copy),
            None,
            "Duplicate credential profile",
            source,
            theme,
            window,
            cx,
        )
    }

    fn build(
        edit: Option<&CredentialProfile>,
        existing: Option<CredentialProfile>,
        title: &'static str,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(std::cell::RefCell::new(FormState::default()));
        let holds_secret = edit.is_some_and(|profile| profile.vault_record_id.is_some());
        let fields = Fields::new(edit, theme, cx);
        let body = Body {
            form: Rc::clone(&form),
            name: fields.name.clone(),
            kind: fields.kind.clone(),
            username: fields.username.clone(),
            password: fields.password.clone(),
            key_file: fields.key_file.clone(),
            holds_secret,
        };
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::form(
                "profile",
                title,
                "Cancel",
                "Save",
                move |_window, cx| body.render(cx),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("Secrets are stored in the vault, never in the session list")
            .with_confirm_keeps_open();
            modal.set_focusables(fields.focus_order(modal_cx), modal_cx);
            modal
        });
        let subscriptions = Self::subscribe(&modal, &fields, window, cx);
        Self {
            modal,
            existing,
            name: fields.name,
            kind: fields.kind,
            username: fields.username,
            password: fields.password,
            key_file: fields.key_file,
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
        let mut subscriptions = vec![
            cx.subscribe_in(
                modal,
                window,
                |this, _modal, event: &ModalEvent, window, cx| {
                    this.on_modal_event(*event, window, cx);
                },
            ),
            cx.subscribe_in(
                &fields.kind,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| {
                    this.kind_changed(cx);
                },
            ),
        ];
        for text in [
            &fields.name,
            &fields.username,
            &fields.password,
            &fields.key_file,
        ] {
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

    /// The name field.
    #[must_use]
    pub fn name_field(&self) -> Entity<TextField> {
        self.name.clone()
    }

    /// The user field.
    #[must_use]
    pub fn user_field(&self) -> Entity<TextField> {
        self.username.clone()
    }

    /// The masked password field.
    #[must_use]
    pub fn password_field(&self) -> Entity<TextField> {
        self.password.clone()
    }

    /// The key file path field.
    #[must_use]
    pub fn key_file_field(&self) -> Entity<TextField> {
        self.key_file.clone()
    }

    /// The authentication kind picker.
    #[must_use]
    pub fn kind_picker(&self) -> Entity<Picker> {
        self.kind.clone()
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// The vault modal ended: bring this dialog back. When the vault is now
    /// open the save is tried again.
    pub fn resume(&mut self, vault_opened: bool, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.modal.read(cx).initial_focus_handle();
        window.focus(&focus, cx);
        if vault_opened {
            self.submit(window, cx);
        }
    }

    fn current_kind(&self, cx: &gpui::App) -> CredentialKind {
        kind_of(self.kind.read(cx).selected())
    }

    /// Check the fields and save.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            let field = self.name.clone();
            self.refuse("Give the profile a name.", NAME, &field, window, cx);
            return;
        }
        let kind = self.current_kind(cx);
        let keeps = self
            .existing
            .as_ref()
            .is_some_and(|profile| profile.kind == kind && profile.vault_record_id.is_some());
        let secret = match kind {
            CredentialKind::Password => {
                let typed = self.password.read(cx).text();
                if !typed.is_empty() {
                    SecretChange::Password(Secret::new(typed.to_owned()))
                } else if keeps {
                    SecretChange::Keep
                } else {
                    SecretChange::Clear
                }
            }
            CredentialKind::Key => {
                let path = self.key_file.read(cx).text().trim().to_owned();
                if !path.is_empty() {
                    SecretChange::KeyFile(expand_home(&path))
                } else if keeps {
                    SecretChange::Keep
                } else {
                    let field = self.key_file.clone();
                    self.refuse(
                        "Choose the private key file to import.",
                        KEY_FILE,
                        &field,
                        window,
                        cx,
                    );
                    return;
                }
            }
            CredentialKind::Agent | CredentialKind::Certificate => SecretChange::Keep,
        };
        let username = self.username.read(cx).text().trim().to_owned();
        let draft = ProfileDraft {
            id: self.existing.as_ref().map(|profile| profile.id.clone()),
            name: name.clone(),
            kind,
            username: (!username.is_empty()).then_some(username),
            secret,
        };
        let reply = self.source.save_profile(draft);
        await_save(
            self,
            reply,
            format!("Saved credential profile {name}"),
            window,
            cx,
        );
    }

    fn refuse(
        &mut self,
        text: &str,
        label: &'static str,
        field: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        field.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
        let handle = field.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.form.borrow_mut().refuse_field(label, text);
        self.redraw(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error() {
            for text in [&self.name, &self.key_file] {
                text.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
        }
        self.redraw(cx);
    }

    /// The kind changed: show its field, and leave the other one's text behind.
    fn kind_changed(&mut self, cx: &mut Context<Self>) {
        self.password.update(cx, TextField::clear);
        self.key_file.update(cx, TextField::clear);
        let order = Fields {
            name: self.name.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
            key_file: self.key_file.clone(),
            kind: self.kind.clone(),
        }
        .focus_order(cx);
        self.modal
            .update(cx, |modal, modal_cx| modal.set_focusables(order, modal_cx));
        self.edited(cx);
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                for text in [&self.password, &self.key_file] {
                    text.update(cx, TextField::clear);
                }
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

impl Saving for ProfileDialog {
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

    fn refused(&mut self, failure: SourceFailure, _window: &mut Window, cx: &mut Context<Self>) {
        match failure.kind {
            FailureKind::VaultLocked => {
                self.form
                    .borrow_mut()
                    .refuse("The vault is locked. Unlock it to save this secret.");
                cx.emit(DialogEvent::NeedsVault(VaultDialogKind::Unlock));
            }
            FailureKind::VaultMissing => {
                self.form
                    .borrow_mut()
                    .refuse("There is no vault yet. Create one to save this secret.");
                cx.emit(DialogEvent::NeedsVault(VaultDialogKind::Create));
            }
            FailureKind::Other => self.form.borrow_mut().refuse(failure.text),
        }
        self.redraw(cx);
    }
}

struct Body {
    form: SharedForm,
    name: Entity<TextField>,
    kind: Entity<Picker>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    key_file: Entity<TextField>,
    holds_secret: bool,
}

impl Body {
    fn render(&self, cx: &gpui::App) -> Form {
        let form = self.form.borrow();
        let body = Form::new()
            .error(form.form_error())
            .field(Field::new(NAME, self.name.clone()).error(form.field_error(NAME)))
            .field(Field::new("Authentication", self.kind.clone()))
            .field(Field::new("User (optional)", self.username.clone()));
        match self.kind.read(cx).selected() {
            "password" => body.field(Field::new("Password", self.password.clone()).help(
                if self.holds_secret {
                    "The password is stored in the vault. Type a new one to replace it."
                } else {
                    "The password is stored in the vault. Leave it empty to be asked at each connect."
                },
            )),
            "key" => body.field(
                Field::new(KEY_FILE, self.key_file.clone())
                    .help(
                        "The key is read from this file once and stored in the vault. A key with a passphrase asks for it at connect.",
                    )
                    .error(form.field_error(KEY_FILE)),
            ),
            _ => body.help("The SSH agent holds the key. Nothing is stored."),
        }
    }
}

impl EventEmitter<DialogEvent> for ProfileDialog {}

impl Render for ProfileDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
