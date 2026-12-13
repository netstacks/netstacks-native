//! Where the saved sessions live, as the UI sees it.
//!
//! The UI never waits on SQLite or the vault. Each call starts the work and
//! returns a [`SourceReply`] that the caller awaits on the GPUI foreground.
//! Secrets cross this layer in one direction only: what the user typed into a
//! credential form travels to the runtime inside a [`SecretChange`], and no call
//! returns one. Production uses [`BackendSessionsSource`]; tests use a fake that
//! answers at once.

use std::future::Future;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use nsn_backend::{AppCore, Backend, CredentialDraft, SecretChange, SessionCatalogSnapshot};
use nsn_core::{
    BackendError, BackendIdentity, CredentialKind, CredentialProfile, FolderPatch, JumpHostPatch,
    NewFolder, NewJumpHost, NewSavedSession, Osc52Policy, Patch, Placement, ProfileSettings,
    RequiredPatch, SavedSession, SavedSessionPatch, SerialFlowControl, SerialParity,
    SessionProtocol, TreeNode, UserFacing,
};
use tokio::runtime::Handle;

use crate::session_settings::encode_auto_commands;
use tokio::sync::oneshot;

/// Why a call failed, as far as a form reacts differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// A secret was to be saved and the vault is locked.
    VaultLocked,
    /// A secret was to be saved and no vault exists yet.
    VaultMissing,
    /// The old master password did not open the old app's database
    /// (`docs/11` M2-T17); the password field says so.
    OldPasswordWrong,
    /// Anything else; the text says what happened.
    Other,
}

/// A failed call: a kind to branch on and the text to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFailure {
    /// What a form branches on.
    pub kind: FailureKind,
    /// Safe text for the form or the status line.
    pub text: String,
}

impl SourceFailure {
    /// A failure that is only text.
    #[must_use]
    pub fn other(text: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Other,
            text: text.into(),
        }
    }

    pub(crate) fn from_backend(error: &BackendError) -> Self {
        let kind = match error {
            BackendError::VaultLocked => FailureKind::VaultLocked,
            BackendError::NotFound { resource } if resource == "vault" => FailureKind::VaultMissing,
            _ => FailureKind::Other,
        };
        Self {
            kind,
            text: format!("{}: {}", error.title(), error.detail()),
        }
    }
}

/// A pending answer. The failure is text a form can show.
pub type SourceReply<T> = oneshot::Receiver<Result<T, SourceFailure>>;

/// Everything the sidebar and the forms show about the catalogue.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatalogData {
    /// Saved sessions, folders and recents.
    pub snapshot: SessionCatalogSnapshot,
    /// Credential profiles, without secrets.
    pub profiles: Vec<CredentialProfile>,
}

/// The values of the New or edit session form.
#[allow(clippy::struct_excessive_bools)] // Independent form toggles mirror SavedSession.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionDraft {
    /// Display name.
    pub name: String,
    /// Containing folder.
    pub folder_id: Option<String>,
    /// Target protocol: SSH (default), Telnet, console, local shell or serial.
    pub protocol: SessionProtocol,
    /// Host name or address, for SSH.
    pub host: String,
    /// TCP port, or none for the profile's default and then 22.
    pub port: Option<u16>,
    /// Serial device path or name.
    pub serial_device: String,
    /// Serial baud rate.
    pub serial_baud_rate: Option<u32>,
    /// Serial data bits (5 to 8).
    pub serial_data_bits: u8,
    /// Serial parity.
    pub serial_parity: SerialParity,
    /// Serial stop bits (1 or 2).
    pub serial_stop_bits: u8,
    /// Serial flow control.
    pub serial_flow_control: SerialFlowControl,
    /// Credential profile, or none for the default authentication.
    pub credential_profile_id: Option<String>,
    /// Dedicated jump host id, or none. Mutually exclusive with `jump_session_id` and `jump_direct`.
    pub jump_host_id: Option<String>,
    /// Saved session used as jump hop, or none. Mutually exclusive with `jump_host_id` and `jump_direct`.
    pub jump_session_id: Option<String>,
    /// Explicit direct connection overriding the credential profile's default jump.
    pub jump_direct: bool,
    /// Whether legacy SSH algorithms are enabled.
    pub legacy_algorithms: bool,
    /// Whether SSH agent forwarding is enabled for this session.
    pub agent_forwarding: bool,
    /// Keepalive interval in seconds, `0` for none, or none to inherit.
    pub keepalive_seconds: Option<i64>,
    /// Built-in terminal theme id, or none to inherit.
    pub terminal_theme_id: Option<String>,
    /// The device's CLI flavour, or none for Auto.
    pub cli_flavour: Option<String>,
    /// The folder the file browser opens in, or none for the flavour's or home.
    pub sftp_start_path: Option<String>,
    /// Scrollback lines, or none to inherit.
    pub scrollback_lines: Option<i64>,
    /// Terminal font family, or none to inherit.
    pub font_family: Option<String>,
    /// Terminal font size in points, or none to inherit.
    pub font_size: Option<i64>,
    /// Whether typed input is also shown in the terminal.
    pub local_echo: bool,
    /// Whether a lost transport reconnects by itself (`docs/11` M2-T12).
    pub auto_reconnect: bool,
    /// Seconds between reconnection attempts, or none to inherit.
    pub reconnect_delay: Option<i64>,
    /// Commands sent after connecting, in order; none uses the profile's.
    pub auto_commands: Vec<String>,
    /// Whether the device may write to the clipboard.
    pub osc52_policy: Osc52Policy,
    /// Whether a Telnet session logs in at the device's prompts.
    pub telnet_auto_login: bool,
    /// Optional terminal-server host for an out-of-band console.
    pub console_host: Option<String>,
    /// Optional terminal-server port for an out-of-band console.
    pub console_port: Option<u16>,
    /// Optional terminal-server transport for an out-of-band console.
    pub console_protocol: Option<SessionProtocol>,
    /// Optional terminal-server credential profile for an out-of-band console.
    pub console_profile_id: Option<String>,
    /// Whether legacy SSH algorithms are enabled for an SSH console.
    pub console_legacy_algorithms: bool,
    /// Optional delay before the console wake carriage return.
    pub console_wake_delay_ms: Option<i64>,
    /// Whether this session starts recording as soon as it connects.
    pub record: bool,
    /// Whether this session starts a log file as soon as it connects
    /// (`docs/11` M2-T11).
    pub log_to_file: bool,
}

impl SessionDraft {
    /// A session that sets only where to connect: every terminal and
    /// connection value is inherited.
    #[must_use]
    pub fn inheriting(
        host: String,
        port: Option<u16>,
        credential_profile_id: Option<String>,
    ) -> Self {
        Self {
            name: String::new(),
            folder_id: None,
            protocol: SessionProtocol::Ssh,
            host,
            port,
            serial_device: String::new(),
            serial_baud_rate: None,
            serial_data_bits: 8,
            serial_parity: SerialParity::None,
            serial_stop_bits: 1,
            serial_flow_control: SerialFlowControl::None,
            credential_profile_id,
            jump_host_id: None,
            jump_session_id: None,
            jump_direct: false,
            legacy_algorithms: false,
            agent_forwarding: false,
            keepalive_seconds: None,
            terminal_theme_id: None,
            cli_flavour: None,
            sftp_start_path: None,
            scrollback_lines: None,
            font_family: None,
            font_size: None,
            local_echo: false,
            auto_reconnect: false,
            reconnect_delay: None,
            auto_commands: Vec::new(),
            osc52_policy: Osc52Policy::Disabled,
            telnet_auto_login: false,
            console_host: None,
            console_port: None,
            console_protocol: None,
            console_profile_id: None,
            console_legacy_algorithms: false,
            console_wake_delay_ms: None,
            record: false,
            log_to_file: false,
        }
    }
}

/// The values of the folder form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderDraft {
    /// Display name.
    pub name: String,
    /// Parent folder, or none for the top level.
    pub parent_id: Option<String>,
}

/// The values of the New or Edit jump host form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpHostDraft {
    /// Display name.
    pub name: String,
    /// Host name or IP literal.
    pub host: String,
    /// SSH TCP port (default 22).
    pub port: u16,
    /// Credential profile id, or none for default authentication.
    pub credential_profile_id: Option<String>,
    /// Optional outer jump host id (`Through`).
    pub parent_jump_host_id: Option<String>,
}

/// The values of the credential profile form.
#[derive(Debug)]
pub struct ProfileDraft {
    /// The profile being edited, or none to create one.
    pub id: Option<String>,
    /// Display name.
    pub name: String,
    /// Authentication material kind.
    pub kind: CredentialKind,
    /// Login name the profile fixes.
    pub username: Option<String>,
    /// What happens to the stored secret.
    pub secret: SecretChange,
    /// Commands sent after connecting, in order.
    pub auto_commands: Vec<String>,
    /// Optional default jump host id.
    pub jump_host_id: Option<String>,
    /// Optional default jump session id.
    pub jump_session_id: Option<String>,
    /// OpenSSH user certificate public text, when `kind` is `Certificate`.
    pub certificate_public_key: Option<String>,
    /// The connection and terminal fields the profile's sessions inherit.
    pub settings: ProfileSettings,
}

/// The catalogue operations the sidebar and its modals use.
pub trait SessionsSource {
    /// Read the sessions, folders, recents and credential profiles.
    fn load(&self) -> SourceReply<CatalogData>;

    /// Create a session (`id` is none) or replace the fields of one. The reply
    /// is the session's id.
    fn save_session(&self, id: Option<&str>, draft: SessionDraft) -> SourceReply<String>;

    /// Star a session, or take its star off.
    fn set_favorite(&self, id: &str, favorite: bool) -> SourceReply<()>;

    /// Rename a session or a folder.
    fn rename(&self, node: TreeNode, name: &str) -> SourceReply<()>;

    /// Move sessions and folders, all or none.
    fn arrange(&self, placements: Vec<Placement>) -> SourceReply<()>;

    /// Forget one recent connection by its key.
    fn remove_recent(&self, key: &str) -> SourceReply<()>;

    /// Copy a session as "<name> (Copy)" next to the original.
    fn duplicate_session(&self, id: &str) -> SourceReply<()>;

    /// Delete a session.
    fn delete_session(&self, id: &str) -> SourceReply<()>;

    /// Create a folder (`id` is none) or rename and move one.
    fn save_folder(&self, id: Option<&str>, draft: FolderDraft) -> SourceReply<()>;

    /// Delete a folder; its sessions and subfolders move to the top level.
    fn delete_folder(&self, id: &str) -> SourceReply<()>;

    /// Create or replace a credential profile. A secret goes to the vault.
    fn save_profile(&self, draft: ProfileDraft) -> SourceReply<()>;

    /// Delete a credential profile and its vault record.
    fn delete_profile(&self, id: &str) -> SourceReply<()>;

    /// Create a jump host (`id` is none) or update an existing one.
    fn save_jump_host(&self, _id: Option<&str>, _draft: JumpHostDraft) -> SourceReply<()> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Err(SourceFailure::other(
            "Jump hosts are not available on this backend.",
        )));
        rx
    }

    /// Delete a jump host; fails if any session, profile or other jump host uses it.
    fn delete_jump_host(&self, _id: &str) -> SourceReply<()> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Err(SourceFailure::other(
            "Jump hosts are not available on this backend.",
        )));
        rx
    }
}

/// The catalogue of one backend, run on the application runtime.
pub struct BackendSessionsSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendSessionsSource {
    /// The local backend's catalogue, or `None` when `core` has no local backend.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        Some(Self {
            backend: core.backend(&BackendIdentity::Local)?,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> SourceReply<T> {
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = work
                .await
                .map_err(|error| SourceFailure::from_backend(&error));
            // The form may have closed; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }

    fn backend(&self) -> Arc<dyn Backend> {
        Arc::clone(&self.backend)
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

/// A fresh 128-bit identifier from the OS random source, as lower-case hex.
fn new_id() -> Result<String, BackendError> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| BackendError::Unavailable {
        service: "the random source".to_owned(),
    })?;
    Ok(bytes
        .iter()
        .fold(String::with_capacity(32), |mut text, byte| {
            use std::fmt::Write as _;
            // Writing to a String cannot fail.
            let _ = write!(text, "{byte:02x}");
            text
        }))
}

fn create_session(id: String, draft: &SessionDraft, position: i64) -> NewSavedSession {
    let stamp = now();
    NewSavedSession {
        id,
        name: draft.name.clone(),
        folder_id: draft.folder_id.clone(),
        position,
        protocol: draft.protocol,
        host: matches!(
            draft.protocol,
            SessionProtocol::Ssh | SessionProtocol::Telnet
        )
        .then(|| draft.host.clone()),
        port: draft.port.map(i64::from),
        credential_profile_id: matches!(
            draft.protocol,
            SessionProtocol::Ssh | SessionProtocol::Telnet
        )
        .then(|| draft.credential_profile_id.clone())
        .flatten(),
        credential_override_id: None,
        jump_host_id: (draft.protocol == SessionProtocol::Ssh)
            .then_some(())
            .and(draft.jump_host_id.clone()),
        jump_session_id: (draft.protocol == SessionProtocol::Ssh)
            .then_some(())
            .and(draft.jump_session_id.clone()),
        jump_direct: draft.jump_direct,
        cli_flavour: draft.cli_flavour.clone(),
        sftp_start_path: draft.sftp_start_path.clone(),
        terminal_theme_id: draft.terminal_theme_id.clone(),
        font_family: draft.font_family.clone(),
        font_size: draft.font_size,
        scrollback_lines: draft.scrollback_lines,
        local_echo: draft.local_echo,
        auto_reconnect: draft.auto_reconnect,
        reconnect_delay: draft.reconnect_delay,
        console_host: draft.console_host.clone(),
        console_port: draft.console_port.map(i64::from),
        console_wake_delay_ms: draft.console_wake_delay_ms,
        console_protocol: draft.console_protocol,
        console_profile_id: draft.console_profile_id.clone(),
        console_legacy_algorithms: draft.console_legacy_algorithms,
        telnet_auto_login: draft.telnet_auto_login,
        serial_device: match draft.protocol {
            SessionProtocol::Serial => Some(draft.serial_device.clone()),
            _ => None,
        },
        serial_baud_rate: (draft.protocol == SessionProtocol::Serial)
            .then_some(())
            .and(draft.serial_baud_rate.map(i64::from)),
        serial_data_bits: (draft.protocol == SessionProtocol::Serial)
            .then_some(i64::from(draft.serial_data_bits)),
        serial_parity: (draft.protocol == SessionProtocol::Serial).then_some(draft.serial_parity),
        serial_stop_bits: (draft.protocol == SessionProtocol::Serial)
            .then_some(i64::from(draft.serial_stop_bits)),
        serial_flow_control: (draft.protocol == SessionProtocol::Serial)
            .then_some(draft.serial_flow_control),
        legacy_algorithms: draft.legacy_algorithms,
        keepalive_seconds: draft.keepalive_seconds,
        auto_commands: encode_auto_commands(&draft.auto_commands),
        osc52_policy: draft.osc52_policy,
        log_to_file: draft.log_to_file,
        record: draft.record,
        agent_forwarding: draft.agent_forwarding,
        created_at: stamp,
        updated_at: stamp,
    }
}

/// The position after the last session of `folder`.
fn next_session_position(sessions: &[SavedSession], folder: Option<&String>) -> i64 {
    sessions
        .iter()
        .filter(|session| session.folder_id.as_ref() == folder)
        .map(|session| session.position)
        .max()
        .map_or(0, |last| last.saturating_add(1))
}

/// A new session with every setting of `original`, named "<name> (Copy)". It
/// is not starred.
fn copy_session(original: &SavedSession, id: String, position: i64) -> NewSavedSession {
    let stamp = now();
    NewSavedSession {
        id,
        name: format!("{} (Copy)", original.name),
        folder_id: original.folder_id.clone(),
        position,
        protocol: original.protocol,
        host: original.host.clone(),
        port: original.port,
        credential_profile_id: original.credential_profile_id.clone(),
        credential_override_id: original.credential_override_id.clone(),
        jump_host_id: original.jump_host_id.clone(),
        jump_session_id: original.jump_session_id.clone(),
        jump_direct: original.jump_direct,
        cli_flavour: original.cli_flavour.clone(),
        sftp_start_path: original.sftp_start_path.clone(),
        terminal_theme_id: original.terminal_theme_id.clone(),
        font_family: original.font_family.clone(),
        font_size: original.font_size,
        scrollback_lines: original.scrollback_lines,
        local_echo: original.local_echo,
        auto_reconnect: original.auto_reconnect,
        reconnect_delay: original.reconnect_delay,
        console_host: original.console_host.clone(),
        console_port: original.console_port,
        console_wake_delay_ms: original.console_wake_delay_ms,
        console_protocol: original.console_protocol,
        console_profile_id: original.console_profile_id.clone(),
        console_legacy_algorithms: original.console_legacy_algorithms,
        telnet_auto_login: original.telnet_auto_login,
        serial_device: original.serial_device.clone(),
        serial_baud_rate: original.serial_baud_rate,
        serial_data_bits: original.serial_data_bits,
        serial_parity: original.serial_parity,
        serial_stop_bits: original.serial_stop_bits,
        serial_flow_control: original.serial_flow_control,
        legacy_algorithms: original.legacy_algorithms,
        keepalive_seconds: original.keepalive_seconds,
        auto_commands: original.auto_commands.clone(),
        osc52_policy: original.osc52_policy,
        log_to_file: original.log_to_file,
        record: original.record,
        agent_forwarding: original.agent_forwarding,
        created_at: stamp,
        updated_at: stamp,
    }
}

fn session_patch(draft: SessionDraft) -> SavedSessionPatch {
    SavedSessionPatch {
        name: RequiredPatch::Set(draft.name),
        folder_id: draft.folder_id.map_or(Patch::Clear, Patch::Set),
        protocol: RequiredPatch::Set(draft.protocol),
        host: Patch::Set(draft.host),
        port: draft
            .port
            .map_or(Patch::Clear, |port| Patch::Set(i64::from(port))),
        serial_device: Patch::Set(draft.serial_device),
        serial_baud_rate: draft
            .serial_baud_rate
            .map_or(Patch::Clear, |baud| Patch::Set(i64::from(baud))),
        serial_data_bits: Patch::Set(i64::from(draft.serial_data_bits)),
        serial_parity: Patch::Set(draft.serial_parity),
        serial_stop_bits: Patch::Set(i64::from(draft.serial_stop_bits)),
        serial_flow_control: Patch::Set(draft.serial_flow_control),
        credential_profile_id: draft.credential_profile_id.map_or(Patch::Clear, Patch::Set),
        jump_host_id: draft.jump_host_id.map_or(Patch::Clear, Patch::Set),
        jump_session_id: draft.jump_session_id.map_or(Patch::Clear, Patch::Set),
        jump_direct: RequiredPatch::Set(draft.jump_direct),
        legacy_algorithms: RequiredPatch::Set(draft.legacy_algorithms),
        agent_forwarding: RequiredPatch::Set(draft.agent_forwarding),
        keepalive_seconds: draft.keepalive_seconds.map_or(Patch::Clear, Patch::Set),
        terminal_theme_id: draft.terminal_theme_id.map_or(Patch::Clear, Patch::Set),
        cli_flavour: draft.cli_flavour.map_or(Patch::Clear, Patch::Set),
        sftp_start_path: draft.sftp_start_path.map_or(Patch::Clear, Patch::Set),
        scrollback_lines: draft.scrollback_lines.map_or(Patch::Clear, Patch::Set),
        font_family: draft.font_family.map_or(Patch::Clear, Patch::Set),
        font_size: draft.font_size.map_or(Patch::Clear, Patch::Set),
        local_echo: RequiredPatch::Set(draft.local_echo),
        auto_reconnect: RequiredPatch::Set(draft.auto_reconnect),
        reconnect_delay: draft.reconnect_delay.map_or(Patch::Clear, Patch::Set),
        auto_commands: encode_auto_commands(&draft.auto_commands).map_or(Patch::Clear, Patch::Set),
        osc52_policy: RequiredPatch::Set(draft.osc52_policy),
        console_host: draft.console_host.map_or(Patch::Clear, Patch::Set),
        console_port: draft
            .console_port
            .map_or(Patch::Clear, |port| Patch::Set(i64::from(port))),
        console_wake_delay_ms: draft.console_wake_delay_ms.map_or(Patch::Clear, Patch::Set),
        console_protocol: draft.console_protocol.map_or(Patch::Clear, Patch::Set),
        console_profile_id: draft.console_profile_id.map_or(Patch::Clear, Patch::Set),
        console_legacy_algorithms: RequiredPatch::Set(draft.console_legacy_algorithms),
        telnet_auto_login: RequiredPatch::Set(draft.telnet_auto_login),
        record: RequiredPatch::Set(draft.record),
        log_to_file: RequiredPatch::Set(draft.log_to_file),
        ..SavedSessionPatch::default()
    }
}

impl SessionsSource for BackendSessionsSource {
    fn load(&self) -> SourceReply<CatalogData> {
        let backend = self.backend();
        self.reply(async move {
            let snapshot = backend.sessions().list().await?;
            let profiles = backend.credentials().list().await?;
            Ok(CatalogData { snapshot, profiles })
        })
    }

    fn save_session(&self, id: Option<&str>, draft: SessionDraft) -> SourceReply<String> {
        let backend = self.backend();
        let id = id.map(str::to_owned);
        self.reply(async move {
            let catalog = backend.sessions();
            if let Some(id) = id {
                catalog
                    .update_session(&id, session_patch(draft), now())
                    .await?;
                Ok(id)
            } else {
                let snapshot = catalog.list().await?;
                let position = next_session_position(&snapshot.sessions, draft.folder_id.as_ref());
                let created = catalog
                    .create_session(create_session(new_id()?, &draft, position))
                    .await?;
                Ok(created.id)
            }
        })
    }

    fn set_favorite(&self, id: &str, favorite: bool) -> SourceReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move {
            let patch = SavedSessionPatch {
                favorite: RequiredPatch::Set(favorite),
                ..SavedSessionPatch::default()
            };
            backend
                .sessions()
                .update_session(&id, patch, now())
                .await
                .map(|_| ())
        })
    }

    fn rename(&self, node: TreeNode, name: &str) -> SourceReply<()> {
        let (backend, name) = (self.backend(), name.to_owned());
        self.reply(async move {
            let catalog = backend.sessions();
            match node {
                TreeNode::Session(id) => {
                    let patch = SavedSessionPatch {
                        name: RequiredPatch::Set(name),
                        ..SavedSessionPatch::default()
                    };
                    catalog.update_session(&id, patch, now()).await.map(|_| ())
                }
                TreeNode::Folder(id) => {
                    let patch = FolderPatch {
                        name: RequiredPatch::Set(name),
                        ..FolderPatch::default()
                    };
                    catalog.update_folder(&id, patch, now()).await.map(|_| ())
                }
            }
        })
    }

    fn arrange(&self, placements: Vec<Placement>) -> SourceReply<()> {
        let backend = self.backend();
        self.reply(async move { backend.sessions().arrange(placements, now()).await })
    }

    fn remove_recent(&self, key: &str) -> SourceReply<()> {
        let (backend, key) = (self.backend(), key.to_owned());
        self.reply(async move { backend.sessions().remove_recent(&key).await.map(|_| ()) })
    }

    fn duplicate_session(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move {
            let catalog = backend.sessions();
            let snapshot = catalog.list().await?;
            let original = snapshot
                .sessions
                .iter()
                .find(|session| session.id == id)
                .ok_or_else(|| BackendError::NotFound {
                    resource: "saved session".to_owned(),
                })?;
            let position = next_session_position(&snapshot.sessions, original.folder_id.as_ref());
            catalog
                .create_session(copy_session(original, new_id()?, position))
                .await
                .map(|_| ())
        })
    }

    fn delete_session(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move { backend.sessions().delete_session(&id).await.map(|_| ()) })
    }

    fn save_folder(&self, id: Option<&str>, draft: FolderDraft) -> SourceReply<()> {
        let backend = self.backend();
        let id = id.map(str::to_owned);
        self.reply(async move {
            let catalog = backend.sessions();
            if let Some(id) = id {
                let patch = FolderPatch {
                    name: RequiredPatch::Set(draft.name),
                    parent_id: draft.parent_id.map_or(Patch::Clear, Patch::Set),
                    ..FolderPatch::default()
                };
                catalog.update_folder(&id, patch, now()).await?;
            } else {
                let snapshot = catalog.list().await?;
                let position = snapshot
                    .folders
                    .iter()
                    .filter(|folder| folder.parent_id == draft.parent_id)
                    .map(|folder| folder.position)
                    .max()
                    .map_or(0, |last| last.saturating_add(1));
                let stamp = now();
                catalog
                    .create_folder(NewFolder {
                        id: new_id()?,
                        name: draft.name,
                        parent_id: draft.parent_id,
                        position,
                        created_at: stamp,
                        updated_at: stamp,
                    })
                    .await?;
            }
            Ok(())
        })
    }

    fn delete_folder(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move { backend.sessions().delete_folder(&id).await.map(|_| ()) })
    }

    fn save_profile(&self, draft: ProfileDraft) -> SourceReply<()> {
        let backend = self.backend();
        self.reply(async move {
            let id = match draft.id {
                Some(id) => id,
                None => new_id()?,
            };
            backend
                .credentials()
                .save_profile(CredentialDraft {
                    id,
                    name: draft.name,
                    kind: draft.kind,
                    username: draft.username,
                    secret: draft.secret,
                    auto_commands: encode_auto_commands(&draft.auto_commands),
                    jump_host_id: draft.jump_host_id,
                    jump_session_id: draft.jump_session_id,
                    certificate_public_key: draft.certificate_public_key,
                    settings: draft.settings,
                })
                .await
                .map(|_| ())
        })
    }

    fn delete_profile(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move { backend.credentials().delete_profile(&id).await.map(|_| ()) })
    }

    fn save_jump_host(&self, id: Option<&str>, draft: JumpHostDraft) -> SourceReply<()> {
        let backend = self.backend();
        let id = id.map(str::to_owned);
        self.reply(async move {
            let catalog = backend.sessions();
            if let Some(id) = id {
                let patch = JumpHostPatch {
                    name: RequiredPatch::Set(draft.name),
                    host: RequiredPatch::Set(draft.host),
                    port: RequiredPatch::Set(i64::from(draft.port)),
                    credential_profile_id: draft
                        .credential_profile_id
                        .map_or(Patch::Clear, Patch::Set),
                    parent_jump_host_id: draft.parent_jump_host_id.map_or(Patch::Clear, Patch::Set),
                    position: RequiredPatch::Keep,
                };
                catalog.update_jump_host(&id, patch, now()).await?;
            } else {
                let snapshot = catalog.list().await?;
                let position = snapshot
                    .jump_hosts
                    .iter()
                    .map(|hop| hop.position)
                    .max()
                    .map_or(0, |last| last.saturating_add(1));
                let stamp = now();
                catalog
                    .create_jump_host(NewJumpHost {
                        id: new_id()?,
                        name: draft.name,
                        host: draft.host,
                        port: i64::from(draft.port),
                        credential_profile_id: draft.credential_profile_id,
                        parent_jump_host_id: draft.parent_jump_host_id,
                        position,
                        created_at: stamp,
                        updated_at: stamp,
                    })
                    .await?;
            }
            Ok(())
        })
    }

    fn delete_jump_host(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move { backend.sessions().delete_jump_host(&id).await.map(|_| ()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(protocol: SessionProtocol) -> SessionDraft {
        let mut draft =
            SessionDraft::inheriting("127.0.0.1".to_owned(), Some(2324), Some("p1".to_owned()));
        draft.name = "lab".to_owned();
        draft.protocol = protocol;
        draft
    }

    #[test]
    fn a_telnet_session_keeps_its_host_port_and_login_profile() {
        let created = create_session("s1".to_owned(), &draft(SessionProtocol::Telnet), 0);
        assert_eq!(created.host.as_deref(), Some("127.0.0.1"));
        assert_eq!(created.port, Some(2324));
        assert_eq!(created.credential_profile_id.as_deref(), Some("p1"));
    }

    #[test]
    fn a_serial_session_has_no_host() {
        let created = create_session("s1".to_owned(), &draft(SessionProtocol::Serial), 0);
        assert_eq!(created.host, None);
    }
}
