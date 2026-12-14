//! Backend service contracts and events shared by local and controller backends.

#![forbid(unsafe_code)]

pub mod ai_settings;
pub mod assistant;
pub mod bulk_exec;
pub mod catalog;
pub mod clips;
pub mod core;
pub mod credentials;
pub mod data_files;
pub mod enrichment;
pub mod files;
pub mod highlighting;
pub mod host_keys;
pub mod layouts;
pub mod mapped_keys;
pub mod netstacks_import;
pub mod paste_presets;
pub mod recordings;
pub mod session_logs;
pub mod settings;
pub mod snippets;
pub mod terminal;
pub mod topology;
pub mod tunnels;
pub mod vault;
pub mod wake;
pub mod workspace;

use async_trait::async_trait;
use nsn_core::{BackendIdentity, Capabilities};
use tokio::sync::broadcast;

pub use ai_settings::*;
pub use assistant::*;
pub use bulk_exec::*;
pub use catalog::*;
pub use clips::*;
pub use core::*;
pub use credentials::*;
pub use data_files::*;
pub use enrichment::*;
pub use files::*;
pub use highlighting::*;
pub use host_keys::*;
pub use layouts::*;
pub use mapped_keys::*;
pub use netstacks_import::*;
pub use paste_presets::*;
pub use recordings::*;
pub use session_logs::*;
pub use settings::*;
pub use snippets::*;
pub use terminal::*;
pub use topology::*;
pub use tunnels::*;
pub use vault::*;
pub use wake::*;
pub use workspace::*;

/// Backend-wide changes that require sidebar or capability updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendEvent {
    /// Re-read menus and toolbars from this new capability set.
    CapabilitiesChanged(Capabilities),
    /// The controller profile signed out; cached data remains read-only.
    SignedOut,
    /// The controller session expired; open streams will close.
    SessionExpired,
    /// Controller or local network reachability changed.
    ReachabilityChanged {
        /// Whether the backend is currently reachable.
        reachable: bool,
    },
    /// The local vault was locked; stored secrets can no longer be resolved.
    VaultLocked,
    /// The local vault was unlocked; stored secrets can be resolved again.
    VaultUnlocked,
}

/// Facade over capability-gated local and controller services.
///
/// `None` for an optional service means the corresponding feature is hidden,
/// never represented by a stub implementation.
#[async_trait]
pub trait Backend: Send + Sync {
    /// Stable identity shown on tabs and in the sidebar.
    fn identity(&self) -> BackendIdentity;

    /// Features currently served, re-read after sign-in and capability changes.
    fn capabilities(&self) -> Capabilities;

    /// Saved sessions, folders, ordering, and recents.
    fn sessions(&self) -> &dyn SessionCatalog;

    /// Metadata-only credential profiles and runtime secret resolution.
    fn credentials(&self) -> &dyn CredentialSource;

    /// Trusted-host management and host-key decisions.
    fn host_keys(&self) -> &dyn HostKeyStore;

    /// Interactive terminal sessions.
    fn terminals(&self) -> &dyn TerminalService;

    /// SFTP service, absent when the backend cannot serve it.
    fn files(&self) -> Option<&dyn FileService>;

    /// The topology file library, absent when the backend cannot serve it.
    fn topology(&self) -> Option<&dyn TopologyLibrary>;

    /// Sanitized assistant service, absent when no provider is configured or permitted.
    fn assistant(&self) -> Option<&dyn Assistant>;

    /// The assistant's provider settings, absent when the backend serves none
    /// (`docs/12` M3-T4). Present even while no provider is set up: it is how one
    /// is.
    fn ai_settings(&self) -> Option<&dyn AiSettings> {
        None
    }

    /// Recording catalogue and playback, absent when not served.
    fn recordings(&self) -> Option<&dyn RecordingStore>;

    /// Session logs, absent when the backend keeps none.
    ///
    /// Defaults to absent so a backend that has none says nothing.
    fn session_logs(&self) -> Option<&dyn SessionLogStore> {
        None
    }

    /// Vault lifecycle, absent when the backend keeps no local secrets.
    fn vault(&self) -> Option<&dyn VaultService>;

    /// Clipboard history, absent when the backend keeps none.
    ///
    /// Defaults to absent so a backend that has no history says nothing.
    fn clips(&self) -> Option<&dyn ClipboardHistory> {
        None
    }

    /// The window layout kept between runs, absent when the backend keeps none.
    ///
    /// Defaults to absent so a backend that has none says nothing.
    fn layouts(&self) -> Option<&dyn LayoutStore> {
        None
    }

    /// Hover enrichment of tokens in terminal text, absent when the backend
    /// serves none.
    ///
    /// Defaults to absent so a backend that has none says nothing.
    fn enrichment(&self) -> Option<&dyn Enrichment> {
        None
    }

    /// The application settings, absent when the backend keeps none.
    ///
    /// Defaults to absent so a backend that has none says nothing.
    fn settings(&self) -> Option<&dyn SettingsStore> {
        None
    }

    /// Snippets, absent when the backend keeps none.
    ///
    /// Defaults to absent so a backend that has none says nothing.
    fn snippets(&self) -> Option<&dyn SnippetStore> {
        None
    }

    /// Highlight rules, absent when the backend keeps none.
    ///
    /// Defaults to absent so a backend that has none says nothing.
    fn highlights(&self) -> Option<&dyn HighlightStore> {
        None
    }

    /// Standalone tunnels and per-session port forwards, absent when the backend
    /// does not serve them (`docs/11` M2-T9).
    fn tunnels(&self) -> Option<&dyn TunnelService> {
        None
    }

    /// Broadcast Command: one command run on many saved sessions, each over its
    /// own connection (`docs/11` M2-T12). Local only; absent for a controller.
    fn bulk_exec(&self) -> Option<&dyn BulkExec> {
        None
    }

    /// Mapped keys: chords that type a command (`docs/11` M2-T13). Local only;
    /// absent for a controller.
    fn mapped_keys(&self) -> Option<&dyn MappedKeyService> {
        None
    }

    /// Paste presets for the paste review (`docs/11` M2-T13). Local only;
    /// absent for a controller.
    fn paste_presets(&self) -> Option<&dyn PastePresets> {
        None
    }

    /// Application state and saved layouts (`docs/11` M2-T14). Local only;
    /// absent for a controller.
    fn workspace_state(&self) -> Option<&dyn WorkspaceState> {
        None
    }

    /// Session files, backup, seed and database import (`docs/11` M2-T15).
    /// Local only; absent for a controller.
    fn data_files(&self) -> Option<&dyn DataFiles> {
        None
    }

    /// Importing from `NetStacks Terminal`, the old application (`docs/11` M2-T17).
    fn netstacks_import(&self) -> Option<&dyn NetStacksImport> {
        None
    }

    /// Backend-wide capability, sign-out, expiry, and reachability events.
    fn events(&self) -> broadcast::Receiver<BackendEvent>;
}

#[cfg(test)]
mod tests;
