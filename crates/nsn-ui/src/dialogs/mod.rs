//! The modals of the connect flow and of the saved sessions: host keys, secret
//! prompts, the vault, Quick connect, the session, folder and profile forms and
//! the delete confirmation, and the Files tab's modals.
//!
//! Each dialog is a GPUI entity that owns its [`Modal`](crate::widgets::Modal),
//! its fields and the channel that carries the answer runtime-ward. The shell
//! only opens a dialog and reacts to its [`DialogEvent`]; the focus, Enter and
//! inert-page rules are the modal's (`docs/06` §6).

mod broadcast;
mod change_password;
mod delete;
mod files;
mod folder;
mod form;
mod highlight;
mod highlight_import;
mod host_key;
mod import;
mod import_results;
mod import_tree;
mod jump_host;
mod known_hosts_import;
mod layout_name;
mod mapped_key;
mod multisend;
mod netstacks_import;
mod palette;
mod paste_preset;
mod profile;
mod quick_connect;
pub mod randomart;
mod safety;
mod save_session;
mod secret;
mod serial_page;
mod session;
mod session_log;
mod snippet;
mod terminal_page;
mod topology;
mod tunnel;
mod unpin;
mod vault;

pub use broadcast::{BroadcastDialog, BroadcastDraft, BroadcastResultsDialog, BroadcastRun};
pub use change_password::ChangePasswordDialog;
pub use delete::{DeleteDialog, DeleteTarget};
pub use files::{FilesDialog, FilesQuestion, count_text};
pub use folder::FolderDialog;
pub use highlight::HighlightDialog;
pub use highlight_import::{HighlightImportDialog, ImportGroup};
pub use host_key::HostKeyDialog;
pub(crate) use import::import_prompt;
pub use import::{ImportDialog, ImportRequest, ImportStep};
pub use import_results::ImportResultsDialog;
pub use jump_host::JumpHostDialog;
pub use known_hosts_import::{KnownHostsImportDialog, KnownHostsStep};
pub use layout_name::LayoutNameDialog;
pub use mapped_key::{ChordContext, MappedKeyDialog};
pub use multisend::{MultiSendDialog, MultiSendPlan};
pub use netstacks_import::{NetStacksImportDialog, NetStacksOfferDialog, NetStacksStep};
pub use palette::{PaletteAccessibility, PaletteDialog, PaletteRowAccessibility};
pub use paste_preset::PastePresetDialog;
pub use profile::ProfileDialog;
pub use quick_connect::QuickConnectDialog;
pub use safety::{CommandWarningDialog, GuardHoldDialog};
pub use save_session::SaveSessionDialog;
pub use secret::SecretDialog;
pub use session::SessionDialog;
pub use session_log::SessionLogDialog;
pub use snippet::SnippetDialog;
pub use topology::{TopologyDelete, TopologyDialog, TopologyJob};
pub use tunnel::TunnelDialog;
pub use unpin::UnpinDialog;
pub use vault::{VaultDialog, VaultDialogKind};

/// What a form shows live in the open tabs it changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalPreview {
    /// The tabs it applies to.
    pub target: PreviewTarget,
    /// The font family typed, or none for the inherited one.
    pub font_family: Option<String>,
    /// The font size typed, or none for the inherited one.
    pub font_size: Option<i64>,
}

/// Whose tabs a [`TerminalPreview`] applies to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreviewTarget {
    /// The tabs of this saved session.
    Session(String),
    /// The tabs of the sessions that use this credential profile and set no font of their own.
    Profile(String),
}

/// How a dialog ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DialogEvent {
    /// The user answered and the answer was sent or the work succeeded.
    Answered {
        /// A sentence for the status line, when the outcome needs one.
        note: Option<String>,
    },
    /// The user closed the dialog without answering.
    Cancelled,
    /// The command warning: the user chose a command to type instead of the line.
    Alternative(String),
    /// The command palette chose a command: perform it once the palette has closed.
    Command(crate::skin::ChromeAction),
    /// The command palette chose a settings page or row, or a trusted host:
    /// open the settings window on it once the palette has closed.
    Settings(crate::settings::SettingsTarget),
    /// The command palette chose a saved layout: open it in a new window.
    OpenLayout(String),
    /// The command palette chose a topology of the library: open it in a tab.
    OpenTopology(String),
    /// Quick connect or the command palette chose a target: open a tab for it.
    Connect {
        /// What to open.
        target: nsn_core::ConnectTarget,
        /// The tab's title: the host.
        title: String,
    },
    /// Quick connect chose Connect & Save…: ask for a session name, save the
    /// session, then open a tab for the target.
    ConnectAndSave {
        /// What to open once the session is saved.
        target: nsn_core::ConnectTarget,
        /// The tab's title: the host.
        title: String,
    },
    /// Saving needs the vault: the dialog stays open while the owner shows the
    /// vault modal, then calls the dialog's `resume`.
    NeedsVault(VaultDialogKind),
    /// A font changed in the form: show it in the open tabs it would apply to,
    /// until the dialog ends. The dialog stays open.
    Preview(TerminalPreview),
    /// Start Session Log asked for a log: start writing the pane's session to
    /// a new file under this request (`docs/11` M2-T11).
    SessionLog(nsn_core::LogRequest),
    /// Broadcast Command asked to run a command on its targets (`docs/11` M2-T12).
    Broadcast(BroadcastDraft),
}
