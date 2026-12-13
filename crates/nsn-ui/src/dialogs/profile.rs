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
use nsn_core::{CredentialKind, CredentialProfile, ProfileSettings, Secret, limits};

use super::form::{
    DirtyHook, FormState, Saving, SharedForm, await_save, decode_profile_jump, encode_profile_jump,
    field, parse_inherited, profile_jump_options,
};
use super::terminal_page::{RECONNECT_DELAY, SCROLLBACK, TerminalFields, TerminalValues};
use super::{DialogEvent, PreviewTarget, TerminalPreview, VaultDialogKind};
use crate::session_settings::{Application, Labels, labels, parse_auto_commands};
use crate::sessions_source::{
    CatalogData, FailureKind, ProfileDraft, SessionsSource, SourceFailure,
};
use crate::settings::Settings;
use crate::tokens::Theme;
use crate::widgets::{
    Field, Form, Modal, ModalEvent, ModalSize, Pages, Picker, PickerEvent, PickerOption, TextField,
    TextFieldEvent,
};

/// The label of the name field, which a refusal names.
const NAME: &str = "Name";
/// The label of the key file field, which a refusal names.
const KEY_FILE: &str = "Private key file";
/// The label of the certificate field, which a refusal names.
const CERTIFICATE: &str = "Certificate";
/// The labels of the connection page's rows, which a refusal names.
const DEFAULT_PORT: &str = "Default port";
const KEEPALIVE: &str = "Keepalive seconds";
const CONNECT_TIMEOUT: &str = "Connection timeout";
/// The pages of the form, in order.
const PAGES: [&str; 3] = ["General", "Connection", "Terminal"];

/// The modal that creates a credential profile or edits one.
pub struct ProfileDialog {
    modal: Entity<Modal>,
    existing: Option<CredentialProfile>,
    name: Entity<TextField>,
    kind: Entity<Picker>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    key_file: Entity<TextField>,
    certificate: Entity<TextField>,
    jump: Entity<Picker>,
    port: Entity<TextField>,
    keepalive: Entity<TextField>,
    timeout: Entity<TextField>,
    terminal: Rc<TerminalFields>,
    pages: Pages,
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
        "certificate" => CredentialKind::Certificate,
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
    certificate: Entity<TextField>,
    kind: Entity<Picker>,
    jump: Entity<Picker>,
    port: Entity<TextField>,
    keepalive: Entity<TextField>,
    timeout: Entity<TextField>,
    terminal: Rc<TerminalFields>,
}

impl Fields {
    /// Fields for a new profile, or filled from `edit`.
    #[allow(clippy::too_many_lines)]
    fn new(
        edit: Option<&CredentialProfile>,
        catalog: &CatalogData,
        application: &Application,
        hook: &DirtyHook,
        theme: Theme,
        cx: &mut Context<ProfileDialog>,
    ) -> Self {
        let inherited = labels(None, application);
        let settings =
            edit.map_or_else(ProfileSettings::default, |profile| profile.settings.clone());
        let (port, keepalive, timeout, terminal) =
            connection_and_terminal(edit, &settings, &inherited, hook, theme, cx);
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
        let certificate = field(
            "profile-certificate",
            CERTIFICATE,
            "ssh-ed25519-cert-v01@openssh.com AAAA...",
            theme,
            cx,
        );
        let start = edit.map_or("password", |profile| match profile.kind {
            CredentialKind::Key => "key",
            CredentialKind::Agent => "agent",
            CredentialKind::Certificate => "certificate",
            CredentialKind::Password => "password",
        });
        let kind = cx.new(|picker_cx| {
            Picker::new(
                "profile-kind",
                "Authentication",
                vec![
                    PickerOption::new("password", "Password"),
                    PickerOption::new("key", "Private key file, imported into the vault"),
                    PickerOption::new("agent", "SSH agent"),
                    PickerOption::new("certificate", "OpenSSH user certificate"),
                ],
                start,
                theme,
                picker_cx,
            )
        });
        let initial_jump = edit.map_or_else(String::new, |profile| {
            encode_profile_jump(
                profile.jump_host_id.as_deref(),
                profile.jump_session_id.as_deref(),
            )
        });
        let jump = cx.new(|picker_cx| {
            Picker::new(
                "profile-jump",
                "Default jump",
                profile_jump_options(
                    &catalog.snapshot.jump_hosts,
                    &catalog.snapshot.sessions,
                    &catalog.profiles,
                ),
                &initial_jump,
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
            if let Some(cert) = &profile.certificate_public_key {
                certificate.update(cx, |field, field_cx| {
                    field.set_text(cert, field_cx);
                });
            }
        }
        Self {
            name,
            username,
            password,
            key_file,
            certificate,
            kind,
            jump,
            port,
            keepalive,
            timeout,
            terminal,
        }
    }

    /// The controls of each page, in Tab order.
    fn focus(&self, cx: &gpui::App) -> [Vec<FocusHandle>; 3] {
        [
            self.general_focus(cx),
            vec![
                self.jump.read(cx).focus_handle(cx),
                self.port.read(cx).focus_handle(cx),
                self.keepalive.read(cx).focus_handle(cx),
                self.timeout.read(cx).focus_handle(cx),
            ],
            self.terminal.controls(cx),
        ]
    }

    /// The general page's tab order: the fields the chosen kind shows.
    fn general_focus(&self, cx: &gpui::App) -> Vec<FocusHandle> {
        general_focus(
            [
                &self.name,
                &self.username,
                &self.password,
                &self.key_file,
                &self.certificate,
            ],
            &self.kind,
            cx,
        )
    }
}

/// The general page's tab order for the kind chosen in `kind`.
fn general_focus(
    [name, username, password, key_file, certificate]: [&Entity<TextField>; 5],
    kind: &Entity<Picker>,
    cx: &gpui::App,
) -> Vec<FocusHandle> {
    let mut handles = vec![
        name.read(cx).focus_handle(cx),
        kind.read(cx).focus_handle(cx),
        username.read(cx).focus_handle(cx),
    ];
    match kind.read(cx).selected() {
        "password" => handles.push(password.read(cx).focus_handle(cx)),
        "key" => handles.push(key_file.read(cx).focus_handle(cx)),
        "certificate" => {
            handles.push(key_file.read(cx).focus_handle(cx));
            handles.push(certificate.read(cx).focus_handle(cx));
        }
        _ => {}
    }
    handles
}

/// The Connection page's fields and the Terminal page's, filled from `settings`.
fn connection_and_terminal(
    edit: Option<&CredentialProfile>,
    settings: &ProfileSettings,
    inherited: &Labels,
    hook: &DirtyHook,
    theme: Theme,
    cx: &mut Context<ProfileDialog>,
) -> (
    Entity<TextField>,
    Entity<TextField>,
    Entity<TextField>,
    Rc<TerminalFields>,
) {
    let port = field(
        "profile-port",
        DEFAULT_PORT,
        inherited.port.clone(),
        theme,
        cx,
    );
    let keepalive = field(
        "profile-keepalive",
        KEEPALIVE,
        inherited.keepalive.clone(),
        theme,
        cx,
    );
    let timeout = field(
        "profile-timeout",
        CONNECT_TIMEOUT,
        inherited.connect_timeout.clone(),
        theme,
        cx,
    );
    for (entity, value) in [
        (&port, settings.default_port),
        (&keepalive, settings.keepalive_seconds),
        (&timeout, settings.connect_timeout_seconds),
    ] {
        if let Some(number) = value {
            entity.update(cx, |field, field_cx| {
                field.set_text(&number.to_string(), field_cx);
            });
        }
    }
    let terminal = Rc::new(TerminalFields::new(
        &TerminalValues {
            scrollback_lines: settings.scrollback_lines,
            theme_id: settings.terminal_theme_id.clone(),
            font_family: settings.font_family.clone(),
            font_size: settings.font_size,
            local_echo: settings.local_echo,
            auto_reconnect: settings.auto_reconnect,
            reconnect_delay: settings.reconnect_delay,
            auto_commands: parse_auto_commands(
                edit.and_then(|profile| profile.auto_commands.as_deref()),
            ),
        },
        inherited,
        "profile",
        hook,
        theme,
        cx,
    ));
    (port, keepalive, timeout, terminal)
}

impl ProfileDialog {
    /// Build the dialog. `edit` is the profile to change, or none for a new one.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        edit: Option<&CredentialProfile>,
        catalog: &CatalogData,
        settings: &Settings,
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
        Self::build(
            edit,
            edit.cloned(),
            title,
            catalog,
            settings,
            source,
            theme,
            window,
            cx,
        )
    }

    /// A new profile filled in from `original`, named as its copy. The
    /// password or key stays in the original's vault record: the copy asks
    /// for its own.
    #[allow(clippy::too_many_arguments)]
    pub fn duplicate(
        original: &CredentialProfile,
        catalog: &CatalogData,
        settings: &Settings,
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
            catalog,
            settings,
            source,
            theme,
            window,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        edit: Option<&CredentialProfile>,
        existing: Option<CredentialProfile>,
        title: &'static str,
        catalog: &CatalogData,
        settings: &Settings,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(std::cell::RefCell::new(FormState::default()));
        let holds_secret = edit.is_some_and(|profile| profile.vault_record_id.is_some());
        let hook = DirtyHook::default();
        let fields = Fields::new(
            edit,
            catalog,
            &Application::from_settings(settings),
            &hook,
            theme,
            cx,
        );
        let pages = Pages::new("profile", &PAGES, theme.layout.page_keys());
        for (index, handles) in fields.focus(cx).into_iter().enumerate() {
            pages.set_focus(index, handles);
        }
        let body = Body {
            form: Rc::clone(&form),
            pages: pages.clone(),
            theme,
            jump: fields.jump.clone(),
            port: fields.port.clone(),
            keepalive: fields.keepalive.clone(),
            timeout: fields.timeout.clone(),
            terminal: Rc::clone(&fields.terminal),
            name: fields.name.clone(),
            kind: fields.kind.clone(),
            username: fields.username.clone(),
            password: fields.password.clone(),
            key_file: fields.key_file.clone(),
            certificate: fields.certificate.clone(),
            holds_secret,
        };
        let modal = cx.new(|modal_cx| {
            Modal::form(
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
            .with_confirm_keeps_open()
            .with_pages(pages.clone())
        });
        hook.attach(&modal);
        let subscriptions = Self::subscribe(&modal, &fields, window, cx);
        Self {
            modal,
            existing,
            name: fields.name,
            kind: fields.kind,
            username: fields.username,
            password: fields.password,
            key_file: fields.key_file,
            certificate: fields.certificate,
            jump: fields.jump,
            port: fields.port,
            keepalive: fields.keepalive,
            timeout: fields.timeout,
            terminal: fields.terminal,
            pages,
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
            cx.subscribe_in(
                &fields.jump,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| {
                    this.edited(cx);
                },
            ),
        ];
        for picker in fields.terminal.pickers() {
            subscriptions.push(cx.subscribe_in(
                picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| {
                    this.edited(cx);
                    this.preview_font(cx);
                },
            ));
        }
        for text in fields.terminal.text_fields() {
            subscriptions.push(cx.subscribe_in(
                text,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => {
                        if this.terminal.commands().add_typed(cx) {
                            this.edited(cx);
                        } else {
                            this.submit(window, cx);
                        }
                    }
                    TextFieldEvent::Changed => {
                        this.edited(cx);
                        this.preview_font(cx);
                    }
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        for text in [
            &fields.name,
            &fields.username,
            &fields.password,
            &fields.key_file,
            &fields.certificate,
            &fields.port,
            &fields.keepalive,
            &fields.timeout,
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

    /// The OpenSSH certificate field.
    #[must_use]
    pub fn certificate_field(&self) -> Entity<TextField> {
        self.certificate.clone()
    }

    /// The Default jump picker.
    #[must_use]
    pub fn jump_picker(&self) -> Entity<Picker> {
        self.jump.clone()
    }

    /// The authentication kind picker.
    #[must_use]
    pub fn kind_picker(&self) -> Entity<Picker> {
        self.kind.clone()
    }

    /// The pages of the form and which one shows.
    #[must_use]
    pub fn pages(&self) -> Pages {
        self.pages.clone()
    }

    /// The default port field.
    #[must_use]
    pub fn port_field(&self) -> Entity<TextField> {
        self.port.clone()
    }

    /// The keepalive field.
    #[must_use]
    pub fn keepalive_field(&self) -> Entity<TextField> {
        self.keepalive.clone()
    }

    /// The connection timeout field.
    #[must_use]
    pub fn timeout_field(&self) -> Entity<TextField> {
        self.timeout.clone()
    }

    /// The scrollback field.
    #[must_use]
    pub fn scrollback_field(&self) -> Entity<TextField> {
        self.terminal.scrollback_field()
    }

    /// The font size field.
    #[must_use]
    pub fn font_size_field(&self) -> Entity<TextField> {
        self.terminal.font_size_field()
    }

    /// The font family picker.
    #[must_use]
    pub fn font_picker(&self) -> Entity<Picker> {
        self.terminal.font_picker()
    }

    /// The terminal theme picker.
    #[must_use]
    pub fn theme_picker(&self) -> Entity<Picker> {
        self.terminal.theme_picker()
    }

    /// The field new commands are typed into.
    #[must_use]
    pub fn command_field(&self) -> Entity<TextField> {
        self.terminal.commands().input().clone()
    }

    /// The commands sent after connecting, as the form holds them.
    #[must_use]
    pub fn commands(&self) -> Vec<String> {
        self.terminal.commands().commands()
    }

    /// Whether **Local echo** is ticked.
    #[must_use]
    pub fn local_echo(&self) -> bool {
        self.terminal.echo().is_on()
    }

    /// Tick or untick **Local echo**, as a click would.
    pub fn toggle_local_echo(&mut self, cx: &mut Context<Self>) {
        self.terminal.echo().toggle();
        self.edited(cx);
    }

    /// Add the command typed in the command field, as Enter does. Returns
    /// whether there was one.
    pub fn add_typed_command(&mut self, cx: &mut Context<Self>) -> bool {
        let added = self.terminal.commands().add_typed(cx);
        if added {
            self.edited(cx);
        }
        added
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
            self.refuse(0, "Give the profile a name.", NAME, &field, window, cx);
            return;
        }
        let kind = self.current_kind(cx);
        let keeps = self.existing.as_ref().is_some_and(|profile| {
            profile.vault_record_id.is_some()
                && (profile.kind == kind
                    || (matches!(
                        profile.kind,
                        CredentialKind::Key | CredentialKind::Certificate
                    ) && matches!(kind, CredentialKind::Key | CredentialKind::Certificate)))
        });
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
            CredentialKind::Key | CredentialKind::Certificate => {
                let path = self.key_file.read(cx).text().trim().to_owned();
                if !path.is_empty() {
                    SecretChange::KeyFile(expand_home(&path))
                } else if keeps {
                    SecretChange::Keep
                } else {
                    let field = self.key_file.clone();
                    self.refuse(
                        0,
                        "Choose the private key file to import.",
                        KEY_FILE,
                        &field,
                        window,
                        cx,
                    );
                    return;
                }
            }
            CredentialKind::Agent => SecretChange::Keep,
        };
        let certificate_public_key = if kind == CredentialKind::Certificate {
            let text = self.certificate.read(cx).text().trim().to_owned();
            if text.is_empty() {
                let field = self.certificate.clone();
                self.refuse(
                    0,
                    "Paste the OpenSSH user certificate.",
                    CERTIFICATE,
                    &field,
                    window,
                    cx,
                );
                return;
            }
            Some(text)
        } else {
            None
        };
        let settings = match self.read_settings(cx) {
            Ok(settings) => settings,
            Err((page, label, text, field)) => {
                self.refuse(page, &text, label, &field, window, cx);
                return;
            }
        };
        let (jump_host_id, jump_session_id) = decode_profile_jump(self.jump.read(cx).selected());
        let username = self.username.read(cx).text().trim().to_owned();
        let draft = ProfileDraft {
            id: self.existing.as_ref().map(|profile| profile.id.clone()),
            name: name.clone(),
            kind,
            username: (!username.is_empty()).then_some(username),
            secret,
            auto_commands: settings.1,
            jump_host_id,
            jump_session_id,
            certificate_public_key,
            settings: settings.0,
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

    /// The connection and terminal fields and the commands, or the page, row,
    /// text and field of the first one refused.
    #[allow(clippy::type_complexity)]
    fn read_settings(
        &self,
        cx: &gpui::App,
    ) -> Result<(ProfileSettings, Vec<String>), (usize, &'static str, String, Entity<TextField>)>
    {
        let number = |entity: &Entity<TextField>,
                      range: &std::ops::RangeInclusive<i64>,
                      label: &'static str,
                      what: &str| {
            parse_inherited(entity.read(cx).text(), range, what)
                .map_err(|text| (1, label, text, entity.clone()))
        };
        let default_port = number(&self.port, &limits::PORT, DEFAULT_PORT, "The default port")?;
        let keepalive_seconds = number(
            &self.keepalive,
            &limits::KEEPALIVE_SECONDS,
            KEEPALIVE,
            "The keepalive",
        )?;
        let connect_timeout_seconds = number(
            &self.timeout,
            &limits::CONNECT_TIMEOUT_SECONDS,
            CONNECT_TIMEOUT,
            "The connection timeout",
        )?;
        let terminal = self.terminal.read(cx).map_err(|(label, text)| {
            let field = match label {
                SCROLLBACK => self.terminal.scrollback_field(),
                RECONNECT_DELAY => self.terminal.reconnect_delay_field(),
                _ => self.terminal.font_size_field(),
            };
            (2, label, text, field)
        })?;
        Ok((
            ProfileSettings {
                default_port,
                keepalive_seconds,
                connect_timeout_seconds,
                terminal_theme_id: terminal.theme_id,
                font_family: terminal.font_family,
                font_size: terminal.font_size,
                scrollback_lines: terminal.scrollback_lines,
                local_echo: terminal.local_echo,
                auto_reconnect: terminal.auto_reconnect,
                reconnect_delay: terminal.reconnect_delay,
            },
            terminal.auto_commands,
        ))
    }

    /// Show the font as it stands in the form on the open tabs that inherit it.
    fn preview_font(&self, cx: &mut Context<Self>) {
        let Some(profile) = self.existing.as_ref() else {
            return;
        };
        let (font_family, font_size) = self.terminal.font(cx);
        cx.emit(DialogEvent::Preview(TerminalPreview {
            target: PreviewTarget::Profile(profile.id.clone()),
            font_family,
            font_size,
        }));
    }

    fn refuse(
        &mut self,
        page: usize,
        text: &str,
        label: &'static str,
        field: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.pages.select(page);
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
            for text in [
                self.name.clone(),
                self.key_file.clone(),
                self.certificate.clone(),
                self.port.clone(),
                self.keepalive.clone(),
                self.timeout.clone(),
                self.terminal.scrollback_field(),
                self.terminal.font_size_field(),
            ] {
                text.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
        }
        self.redraw(cx);
    }

    /// The kind changed: show its field, and leave the other one's text behind.
    fn kind_changed(&mut self, cx: &mut Context<Self>) {
        self.password.update(cx, TextField::clear);
        self.key_file.update(cx, TextField::clear);
        let order = general_focus(
            [
                &self.name,
                &self.username,
                &self.password,
                &self.key_file,
                &self.certificate,
            ],
            &self.kind,
            cx,
        );
        self.pages.set_focus(0, order);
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
            FailureKind::Other | FailureKind::OldPasswordWrong => {
                self.form.borrow_mut().refuse(failure.text);
            }
        }
        self.redraw(cx);
    }
}

struct Body {
    form: SharedForm,
    pages: Pages,
    theme: Theme,
    jump: Entity<Picker>,
    port: Entity<TextField>,
    keepalive: Entity<TextField>,
    timeout: Entity<TextField>,
    terminal: Rc<TerminalFields>,
    name: Entity<TextField>,
    kind: Entity<Picker>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    key_file: Entity<TextField>,
    certificate: Entity<TextField>,
    holds_secret: bool,
}

impl Body {
    /// The connection page: what a session that names this profile inherits.
    fn connection(&self, body: Form, form: &FormState) -> Form {
        let row = |label: &'static str, entity: &Entity<TextField>, help: &'static str| {
            Field::new(label, entity.clone())
                .help(help)
                .error(form.field_error(label))
        };
        body.field(Field::new("Default jump", self.jump.clone()).help(
            "Sessions using this profile connect through this bastion unless they override it.",
        ))
        .field(row(
            DEFAULT_PORT,
            &self.port,
            "Used by a session that names this profile and sets no port. Empty is 22.",
        ))
        .field(row(
            KEEPALIVE,
            &self.keepalive,
            "Seconds of idle time before a keepalive, or 0 for none. Empty uses the setting.",
        ))
        .field(row(
            CONNECT_TIMEOUT,
            &self.timeout,
            "Seconds to wait for the connection to open, from 1 to 300. Empty uses the setting.",
        ))
    }

    fn render(&self, cx: &gpui::App) -> Form {
        let form = self.form.borrow();
        let head = Form::new().error(form.form_error()).pages(&self.pages);
        match self.pages.current() {
            0 => {}
            1 => return self.connection(head, &form),
            _ => return self.terminal.render(head, &form, self.theme),
        }
        let body = head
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
            "certificate" => body
                .field(
                    Field::new(KEY_FILE, self.key_file.clone())
                        .help("The private key matching the certificate is imported into the vault.")
                        .error(form.field_error(KEY_FILE)),
                )
                .field(
                    Field::new(CERTIFICATE, self.certificate.clone())
                        .help("OpenSSH public user certificate text (for example id_ed25519-cert.pub).")
                        .error(form.field_error(CERTIFICATE)),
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
