//! `LocalBackend`: the services composed into one `Backend`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use nsn_ai::KnownSecrets;
use nsn_backend::{
    AiSettings, Assistant, Backend, BackendEvent, BulkExec, ClipboardHistory, CredentialSource,
    DataFiles, Enrichment, FileService, HighlightStore, HostKeyStore, LayoutStore,
    MappedKeyService, NetStacksImport, PastePresets, RecordingStore, SessionCatalog,
    SessionLogStore, SettingsStore, SnippetStore, TerminalService, TopologyLibrary, TunnelService,
    VaultService, WakeHub, WorkspaceState,
};
use nsn_core::{BackendIdentity, Capabilities};
use nsn_term::Shell;
use nsn_vault::{SharedStore, Vault};
use tokio::sync::broadcast;

use crate::ai_settings::LocalAiSettings;
use crate::assistant::LocalAssistant;
use crate::bulk_exec::LocalBulkExec;
use crate::catalog::LocalCatalog;
use crate::clips::LocalClips;
use crate::credentials::LocalCredentials;
use crate::data_files::LocalDataFiles;
use crate::db::Db;
use crate::enrich::LocalEnrichment;
use crate::files::{LocalFiles, SftpRegistry};
use crate::highlights::LocalHighlights;
use crate::host_keys::LocalHostKeys;
use crate::layouts::LocalLayouts;
use crate::mapped_keys::LocalMappedKeys;
use crate::netstacks::{ImportPlaces, LocalNetStacksImport, scratch_for};
use crate::paste_presets::LocalPastePresets;
use crate::recordings::{LocalRecordings, RecordingHub};
use crate::session_log::{LocalSessionLogs, SessionLogHub};
use crate::settings::LocalSettings;
use crate::snippets::LocalSnippets;
use crate::terminals::LocalTerminals;
use crate::topology::LocalTopology;
use crate::tunnels::LocalTunnels;
use crate::vault_service::LocalVault;
use crate::workspace_state::LocalWorkspaceState;

/// Queued backend events per subscriber.
const EVENT_BUFFER: usize = 32;

/// The capabilities the local backend serves.
///
/// A local shell, host-key pinning, tunnels, SFTP, recordings, multi-send and the
/// topology file library (`TOPOLOGY_EDIT`: the folder beside `store.db`) always work.
/// Credential reveal needs the vault to be unlocked. Serial sessions appear
/// when the platform reports a port or a saved serial session exists.
/// The assistant appears when a provider is enabled and usable: its key is in the
/// unlocked vault, or it needs none.
/// Everything else is absent until its milestone.
#[must_use]
pub fn capabilities_for(
    vault_unlocked: bool,
    serial_available: bool,
    assistant_usable: bool,
) -> Capabilities {
    let mut capabilities = Capabilities::LOCAL_SHELL
        | Capabilities::HOST_KEY_PIN
        | Capabilities::TUNNELS
        | Capabilities::SFTP
        | Capabilities::RECORDINGS
        | Capabilities::BULK
        | Capabilities::TOPOLOGY_EDIT;
    if vault_unlocked {
        capabilities |= Capabilities::CREDENTIAL_REVEAL;
    }
    if serial_available {
        capabilities |= Capabilities::SERIAL;
    }
    if assistant_usable {
        capabilities |= Capabilities::ASSISTANT;
    }
    capabilities
}

/// The always-present standalone backend.
pub struct LocalBackend {
    vault: LocalVault,
    catalog: LocalCatalog,
    clips: LocalClips,
    credentials: LocalCredentials,
    enrichment: LocalEnrichment,
    host_keys: LocalHostKeys,
    layouts: LocalLayouts,
    workspace_state: LocalWorkspaceState,
    data_files: LocalDataFiles,
    settings: LocalSettings,
    netstacks_import: LocalNetStacksImport,
    highlights: LocalHighlights,
    snippets: LocalSnippets,
    mapped_keys: LocalMappedKeys,
    paste_presets: LocalPastePresets,
    recordings: LocalRecordings,
    session_logs: LocalSessionLogs,
    terminals: Arc<LocalTerminals>,
    files: LocalFiles,
    tunnels: LocalTunnels,
    bulk_exec: LocalBulkExec,
    topology: LocalTopology,
    serial_available: Arc<AtomicBool>,
    assistant: LocalAssistant,
    ai_settings: LocalAiSettings,
    events: broadcast::Sender<BackendEvent>,
}

impl LocalBackend {
    /// A backend over `store` and `vault`, whose sessions wake the UI through `wake`.
    /// The file browser keeps the local copies of files being edited under
    /// `edit_root` (`DataDir::sftp_edit_dir`).
    ///
    /// `vault` must have been built over the same `store`.
    #[must_use]
    pub fn new(store: &SharedStore, vault: Vault, wake: Arc<WakeHub>, edit_root: PathBuf) -> Self {
        Self::with_local_shell(store, vault, wake, edit_root, None)
    }

    /// Like [`LocalBackend::new`], with a specific program for local-shell tabs
    /// instead of the user's default shell.
    #[must_use]
    pub fn with_local_shell(
        store: &SharedStore,
        vault: Vault,
        wake: Arc<WakeHub>,
        edit_root: PathBuf,
        shell: Option<Shell>,
    ) -> Self {
        let db = Db::new(Arc::clone(store));
        let serial_available = Arc::new(AtomicBool::new(crate::serial::has_ports()));
        let clips = LocalClips::new(db.clone());
        let layouts = LocalLayouts::new(db.clone());
        let workspace_state = LocalWorkspaceState::new(db.clone());
        let settings = LocalSettings::new(db.clone());
        let snippets = LocalSnippets::new(db.clone());
        let mapped_keys = LocalMappedKeys::new(db.clone(), vault.clone());
        let paste_presets = LocalPastePresets::new(db.clone());
        let highlights = LocalHighlights::new(db.clone());
        let catalog = LocalCatalog::new(db.clone(), Arc::clone(&serial_available));
        let known = KnownSecrets::new();
        let credentials = LocalCredentials::new(db.clone(), vault.clone(), known.clone());
        let assistant = LocalAssistant::new(db.clone(), vault.clone(), known, store);
        let host_keys = LocalHostKeys::new(db.clone());
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let tunnels = LocalTunnels::new(
            db.clone(),
            credentials.clone(),
            host_keys.clone(),
            events.subscribe(),
        );
        let (directory, log_directory, topology_directory) = side_directories(store);
        let topology = LocalTopology::new(topology_directory);
        let recordings = Arc::new(RecordingHub::default());
        let session_logs = Arc::new(SessionLogHub::default());
        let terminals = Arc::new(LocalTerminals::new(
            db.clone(),
            catalog.clone(),
            credentials.clone(),
            host_keys.clone(),
            tunnels.clone(),
            SftpRegistry::default(),
            wake,
            shell,
            Arc::clone(&recordings),
            Arc::clone(&session_logs),
            mapped_keys.clone(),
        ));
        let data_files = LocalDataFiles::new(db.clone(), store, catalog.clone(), tunnels.clone());
        let netstacks_import = LocalNetStacksImport::new(
            db.clone(),
            vault.clone(),
            catalog.clone(),
            settings.clone(),
            host_keys.clone(),
            ImportPlaces::current(scratch_for(
                store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .path(),
            )),
        );
        let bulk_exec = LocalBulkExec::new(Arc::clone(&terminals));
        let files = LocalFiles::new(Arc::clone(&terminals), edit_root);
        let recordings = LocalRecordings::new(db.clone(), recordings, directory);
        let db_for_ai = db.clone();
        let session_logs = LocalSessionLogs::new(db, session_logs, log_directory);
        let serial_available_clone = Arc::clone(&serial_available);
        let ai_settings = LocalAiSettings::new(
            db_for_ai,
            vault.clone(),
            assistant.clone(),
            events.clone(),
            Arc::clone(&serial_available),
        );
        Self {
            serial_available,
            vault: LocalVault::new(
                vault,
                events.clone(),
                serial_available_clone,
                assistant.clone(),
            ),
            assistant,
            ai_settings,
            catalog,
            clips,
            credentials,
            enrichment: LocalEnrichment::new(),
            host_keys,
            layouts,
            workspace_state,
            data_files,
            netstacks_import,
            settings,
            snippets,
            mapped_keys,
            paste_presets,
            highlights,
            recordings,
            session_logs,
            terminals,
            files,
            tunnels,
            bulk_exec,
            topology,
            events,
        }
    }
}

impl LocalBackend {
    /// Look for `NetStacks Terminal`'s files in `places` instead of where this
    /// process and operating system say (`docs/11` M2-T17). For tests.
    #[must_use]
    pub fn with_import_places(mut self, places: ImportPlaces) -> Self {
        self.netstacks_import.set_places(places);
        self
    }
}

#[async_trait]
impl Backend for LocalBackend {
    fn identity(&self) -> BackendIdentity {
        BackendIdentity::Local
    }

    fn capabilities(&self) -> Capabilities {
        capabilities_for(
            self.vault.is_unlocked(),
            self.serial_available.load(Ordering::Relaxed),
            self.assistant.is_usable(),
        )
    }

    fn sessions(&self) -> &dyn SessionCatalog {
        &self.catalog
    }

    fn credentials(&self) -> &dyn CredentialSource {
        &self.credentials
    }

    fn host_keys(&self) -> &dyn HostKeyStore {
        &self.host_keys
    }

    fn terminals(&self) -> &dyn TerminalService {
        &*self.terminals
    }

    fn files(&self) -> Option<&dyn FileService> {
        Some(&self.files)
    }

    fn topology(&self) -> Option<&dyn TopologyLibrary> {
        Some(&self.topology)
    }

    fn assistant(&self) -> Option<&dyn Assistant> {
        Some(&self.assistant)
    }

    fn ai_settings(&self) -> Option<&dyn AiSettings> {
        Some(&self.ai_settings)
    }

    fn recordings(&self) -> Option<&dyn RecordingStore> {
        Some(&self.recordings)
    }

    fn session_logs(&self) -> Option<&dyn SessionLogStore> {
        Some(&self.session_logs)
    }

    fn vault(&self) -> Option<&dyn VaultService> {
        Some(&self.vault)
    }

    fn clips(&self) -> Option<&dyn ClipboardHistory> {
        Some(&self.clips)
    }

    fn layouts(&self) -> Option<&dyn LayoutStore> {
        Some(&self.layouts)
    }

    fn workspace_state(&self) -> Option<&dyn WorkspaceState> {
        Some(&self.workspace_state)
    }

    fn data_files(&self) -> Option<&dyn DataFiles> {
        Some(&self.data_files)
    }

    fn netstacks_import(&self) -> Option<&dyn NetStacksImport> {
        Some(&self.netstacks_import)
    }

    fn settings(&self) -> Option<&dyn SettingsStore> {
        Some(&self.settings)
    }

    fn snippets(&self) -> Option<&dyn SnippetStore> {
        Some(&self.snippets)
    }

    fn enrichment(&self) -> Option<&dyn Enrichment> {
        Some(&self.enrichment)
    }

    fn highlights(&self) -> Option<&dyn HighlightStore> {
        Some(&self.highlights)
    }

    fn mapped_keys(&self) -> Option<&dyn MappedKeyService> {
        Some(&self.mapped_keys)
    }

    fn paste_presets(&self) -> Option<&dyn PastePresets> {
        Some(&self.paste_presets)
    }

    fn bulk_exec(&self) -> Option<&dyn BulkExec> {
        Some(&self.bulk_exec)
    }

    fn tunnels(&self) -> Option<&dyn TunnelService> {
        Some(&self.tunnels)
    }

    fn events(&self) -> broadcast::Receiver<BackendEvent> {
        self.events.subscribe()
    }
}

/// The recordings, session-log and topology folders. The data directory keeps
/// the database and these live beside it; an in-memory store has no directory, so
/// those files use process-private temp folders.
fn side_directories(store: &SharedStore) -> (PathBuf, PathBuf, PathBuf) {
    let parent = store
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .path()
        .and_then(std::path::Path::parent)
        .map(std::path::Path::to_path_buf);
    if let Some(parent) = parent {
        return (
            parent.join("recordings"),
            parent.join("session-logs"),
            parent.join("topologies"),
        );
    }
    let temp = std::env::temp_dir();
    let pid = std::process::id();
    (
        temp.join(format!("netstacks-recordings-{pid}")),
        temp.join(format!("netstacks-session-logs-{pid}")),
        temp.join(format!("netstacks-topologies-{pid}")),
    )
}
