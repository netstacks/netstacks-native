# 01. Architecture

> Status: draft 2026-11-29. Decisions here are made with the evidence in `docs/02-toolkit-decision.md` (toolkit) and the crate research summarised in §6. Where a call had a sensible default it was made and the reason recorded.

## 1. Shape

One native binary, one process. The UI runs on the toolkit's main thread. Everything else (SSH, Telnet, serial, SFTP, SQLite, the vault, HTTP and WebSocket clients, the AI providers) runs on a tokio runtime inside the same process and talks to the UI through channels. There is no sidecar, no IPC socket, no loopback server and no webview.

```
┌─────────────────────────────────────────────────────────────────┐
│ main thread: toolkit event loop, nsn-ui (widgets, skins, tokens) │
│   owns: windows, tabs, popovers, modals, TerminalView, TableView │
│   reads: per-session TerminalModel snapshots (short lock)        │
└───────────────┬───────────────────────────────▲─────────────────┘
                │ commands (mpsc)                │ events (broadcast) + repaint wake
┌───────────────▼───────────────────────────────┴─────────────────┐
│ tokio runtime (multi-thread) + blocking pool                     │
│   AppCore: Vec<Arc<dyn Backend>>, vault, store, settings         │
│   Local backend:   russh, telnet, serial, sftp, rusqlite, vault  │
│   Controller backend(s): reqwest (rustls) + tokio-tungstenite    │
│   per session: a task group (connection, terminal feed, recorder)│
└──────────────────────────────────────────────────────────────────┘
```

Both modes are backends behind one trait (§3). The UI never knows which backend a tab belongs to; it asks the backend for its capabilities and shows only what is served.

## 2. Crates

Workspace `netstacks-native/` (Rust 1.100.1, edition 2024, `#![forbid(unsafe_code)]` in every crate, `publish = false`). The prefix `nsn-` (NetStacks native) keeps names short and distinct from the controller's `netstacks-*` crates, which this workspace also depends on.

| Crate | Kind | Holds | Depends on (ours) |
|---|---|---|---|
| `netstacks-native` | bin | `main`, runtime start-up, window bootstrap, update check | everything |
| `nsn-core` | lib | Domain types shared by UI and backends: `SavedSession`, `ConnectTarget`, `CredentialRef`, `HostKeyRecord`, `Capabilities`, `TermSize`, typed errors (§7), `Secret<T>` wrappers | — |
| `nsn-backend` | lib | `trait Backend` and its sub-traits (§3), `BackendEvent`, `TerminalHandle`, `SftpHandle`, `AppCore`, `WakeHub` | `nsn-core`, `nsn-term`, `nsn-topology` |
| `nsn-term` | lib | Terminal model on `alacritty_terminal`: feed, resize, selection, search, mouse-mode reporting, damage, highlight rules, OSC 52 policy | `nsn-core` |
| `nsn-ssh` | lib | russh client: auth chain, host-key verification hook, jump chains, keepalive, forwards, agent client and forwarding, SFTP (`russh-sftp`) | `nsn-core` |
| `nsn-telnet` | lib | Telnet negotiator (ECHO, SGA, TTYPE, NAWS, BINARY) on tokio streams | `nsn-core` |
| `nsn-serial` | lib | Serial sessions on `serialport`, port enumeration, blocking I/O on dedicated threads | `nsn-core` |
| `nsn-vault` | lib | Vault format, key hierarchy, keychain integration, old-format importer (`docs/03` §2) | `nsn-core` |
| `nsn-store` | lib | SQLite (`rusqlite`, bundled) schema, versioned migrations, repositories for sessions, profiles, host keys, settings, clips, recordings | `nsn-core` |
| `nsn-log` | lib | The logging macros, `LogField` and the rotating log file (`docs/03` §3). The only crate that depends on `tracing`; every crate that logs depends on it | — |
| `nsn-ai` | lib | Provider clients (Anthropic, OpenAI-compatible, Ollama; `reqwest`, M3-T2), the sanitizer, the read-only classifier, conversation storage adapters | `nsn-core` |
| `nsn-import` | lib | Pure parsers for SecureCRT XML, PuTTY, OpenSSH config and `known_hosts` into a neutral `Preview` (M2-T16) | — |
| `nsn-backend-local` | lib | `impl Backend` for standalone: composes store, vault, ssh, telnet, serial, term, ai | all of the above |
| `nsn-backend-controller` | lib | `impl Backend` for enterprise: HTTPS client, WebSocket streams, profiles, token minting, capability mapping | `nsn-core`, `nsn-backend`, `netstacks-contracts` |
| `nsn-ui` | lib | Widget set on GPUI (`docs/02`), theme tokens, the three skins, views (terminal, table, topology), modals and popovers, keymaps. The only crate that imports the toolkit | `nsn-core`, `nsn-backend`, `nsn-term` |
| `nsn-update` | lib | Signed-manifest update check, download, verification, apply (§9) | `nsn-core` |
| `nsn-topology` | lib | Topology files (M3-T10): the model with stable ids (`ns-dev-<uuid>`, `ns-link-<uuid>`), reading and writing the `.drawio` file (every NetStacks fact is an attribute on its cell; cells it did not make are kept), identity matching of discovered devices, and the folder library with its changed-on-disk refusal. No toolkit, no database, no process. Layout, export and the merge arrive in T11 and T13, the neighbour parsers in T15 and T16 | `quick-xml`, `time`, `getrandom` only |

External contract types come from the controller repository: `netstacks-contracts = { git = "https://github.com/netstacks/netstacks-enterprise", package = "netstacks-contracts", rev = "<pinned>" }`. That crate depends only on `serde` and is generated from `contracts/openapi.json`; the native client never hand-writes an API shape. The pin is bumped deliberately, with the controller's changelog, and `cargo xtask contracts` on their side plus our consumer contract tests (T-03) keep the two in step.

Lints: `unsafe_code = "forbid"`, `dead_code = "deny"`, `unused = "deny"`, `clippy::all` and `clippy::pedantic` as warnings promoted to errors in CI, `missing_docs` on the library crates. No `todo!`, `unimplemented!` or `#[allow(dead_code)]` is merged.

## 3. The Backend trait

The trait is a facade of capability-gated sub-services. A backend returns the sub-services it serves; `None` means the feature is hidden in the UI for tabs of that backend. Nothing is stubbed.

```rust
// nsn-backend: async_trait makes every service dyn-compatible.
#[async_trait]
pub trait Backend: Send + Sync {
    fn identity(&self) -> BackendIdentity; // Local | Controller { profile_id, org, url }
    fn capabilities(&self) -> Capabilities; // re-read on sign-in/capability change
    fn sessions(&self) -> &dyn SessionCatalog;
    fn credentials(&self) -> &dyn CredentialSource;
    fn host_keys(&self) -> &dyn HostKeyStore;
    fn terminals(&self) -> &dyn TerminalService;
    fn files(&self) -> Option<&dyn FileService>;
    fn topology(&self) -> Option<&dyn TopologyLibrary>; // local .drawio folder (M3-T10)
    fn assistant(&self) -> Option<&dyn Assistant>;
    fn recordings(&self) -> Option<&dyn RecordingStore>;
    fn session_logs(&self) -> Option<&dyn SessionLogStore>; // defaults to None
    fn vault(&self) -> Option<&dyn VaultService>;
    fn clips(&self) -> Option<&dyn ClipboardHistory>; // defaults to None
    fn snippets(&self) -> Option<&dyn SnippetStore>; // defaults to None
    fn settings(&self) -> Option<&dyn SettingsStore>; // defaults to None
    fn events(&self) -> broadcast::Receiver<BackendEvent>;
}

#[async_trait]
pub trait SessionCatalog: Send + Sync {
    async fn list(&self) -> Result<SessionCatalogSnapshot, BackendError>;
    async fn create_session(&self, new: NewSavedSession) -> Result<SavedSession, BackendError>;
    async fn update_session(&self, id: &str, patch: SavedSessionPatch, updated_at: i64)
        -> Result<SavedSession, BackendError>;
    async fn delete_session(&self, id: &str) -> Result<bool, BackendError>;
    async fn create_folder(&self, new: NewFolder) -> Result<Folder, BackendError>;
    async fn update_folder(&self, id: &str, patch: FolderPatch, updated_at: i64)
        -> Result<Folder, BackendError>;
    async fn delete_folder(&self, id: &str) -> Result<bool, BackendError>;
    // M1.5-T5. Place sessions and folders in one transaction (a folder never ends
    // up inside itself) and forget one recent connection by its key.
    async fn arrange(&self, placements: Vec<Placement>, updated_at: i64)
        -> Result<(), BackendError>;
    async fn remove_recent(&self, key: &str) -> Result<bool, BackendError>;
}

#[async_trait]
pub trait CredentialSource: Send + Sync {
    async fn list(&self) -> Result<Vec<CredentialProfile>, BackendError>;
    // Runtime only: the returned Secret<String> never crosses to the UI thread.
    async fn resolve(&self, reference: &CredentialRef) -> Result<Secret<String>, BackendError>;
    // M1-T6. The only secret that travels UI -> runtime: what the user typed (a
    // password) or a key file's path, inside `SecretChange`. Nothing returns one.
    async fn save_profile(&self, draft: CredentialDraft) -> Result<CredentialProfile, BackendError>;
    async fn delete_profile(&self, id: &str) -> Result<bool, BackendError>;
}

#[async_trait]
pub trait HostKeyStore: Send + Sync {
    async fn list(&self) -> Result<Vec<HostKeyRecord>, BackendError>;
    async fn pin(&self, endpoint: HostKeyEndpoint, presented: PresentedHostKey)
        -> Result<HostKeyRecord, BackendError>;
    async fn unpin(&self, key: &HostKeyRecord) -> Result<bool, BackendError>;
    async fn clear(&self) -> Result<(), BackendError>;
    async fn decide(&self, endpoint: HostKeyEndpoint, presented: PresentedHostKey,
        events: broadcast::Sender<SessionEvent>) -> Result<HostKeyDecision, BackendError>;
}

pub enum HostKeyDecision {
    Known,
    Prompt(mpsc::Receiver<HostKeyAnswer>), // Trust | Cancel; one answer
}

#[async_trait]
pub trait TerminalService: Send + Sync {
    async fn open(&self, target: ConnectTarget, size: TermSize)
        -> Result<TerminalHandle, ConnectError>;
}

/// The live end of one interactive session. Owned by the tab; dropping it closes the session.
pub struct TerminalHandle {
    pub id: SessionId,
    pub input: mpsc::Sender<TermInput>,       // Bytes, Resize, Signal
    pub model: Arc<FairMutex<TerminalModel>>, // fed by the session task, rendered by the UI
    pub events: broadcast::Receiver<SessionEvent>,
    pub completion: oneshot::Receiver<Result<(), ConnectError>>,
    pub stats: Arc<SessionStats>,             // byte counts and, for SSH, what was negotiated
}

pub enum SessionEvent {
    Connected,
    Prompt(SessionPrompt), // HostKey(HostKeyPrompt) | Secret(SecretPrompt)
    Guarded(GuardEvent),   // Held(GuardPrompt) | Denied { line, rule }
    Title(Option<String>), // OSC 0/2 set (Some) or reset (None)
    WorkingDirectory(String), // OSC 7 `file://host/path` report, once per change (M1-T8c)
    Clipboard(String),     // OSC 52 write, only when the session's policy permits it
    Closed(SessionCloseReason),
}

#[async_trait]
pub trait FileService: Send + Sync {
    async fn open(&self, target: ConnectTarget) -> Result<SftpHandle, ConnectError>;
    async fn start_directory(&self, session: &SessionId) -> Result<String, BackendError>;
    async fn list(&self, session: &SessionId, path: &str)
        -> Result<Vec<FileEntry>, BackendError>;
    async fn stat(&self, session: &SessionId, path: &str) -> Result<FileEntry, BackendError>;
    async fn create_dir(&self, session: &SessionId, path: &str) -> Result<(), BackendError>;
    async fn measure(&self, session: &SessionId, paths: Vec<String>)
        -> Result<TreeCount, BackendError>;
    async fn remove(&self, session: &SessionId, path: &str) -> Result<(), BackendError>;
    async fn rename(&self, session: &SessionId, from: &str, to: &str)
        -> Result<(), BackendError>;
    async fn transfer(&self, session: &SessionId, request: TransferRequest)
        -> Result<TransferId, BackendError>; // queued; events follow on the handle
    async fn cancel(&self, session: &SessionId, transfer: TransferId)
        -> Result<(), BackendError>;
    async fn edit_path(&self, session: &SessionId, remote: &str)
        -> Result<PathBuf, BackendError>; // <data dir>/sftp-edit/<session>/<remote path>
    async fn close(&self, session: &SessionId) -> Result<(), BackendError>;
}

pub struct SftpHandle {
    pub id: SessionId,
    pub events: mpsc::UnboundedReceiver<FileEvent>, // transfers, conflicts, closure; one owner
    pub session_events: broadcast::Receiver<SessionEvent>, // host-key/auth prompts
    pub completion: oneshot::Receiver<Result<(), ConnectError>>,
}

#[async_trait]
pub trait TopologyLibrary: Send + Sync { // M3-T10: replaces the controller-shaped TopologyService skeleton
    fn folder(&self) -> PathBuf; // <data dir>/topologies, for Reveal
    async fn list(&self) -> Result<LibraryListing, BackendError>;
    async fn read(&self, at: TopologyLocation) -> Result<LoadedTopology, BackendError>;
    async fn write(&self, at: TopologyLocation, topology: Topology, expected: Option<FileVersion>)
        -> Result<FileVersion, BackendError>; // ChangedOnDisk when the file is not what was read
    async fn create(&self, folder: String, name: String) -> Result<TopologyEntry, BackendError>;
    async fn rename(&self, path: String, name: String) -> Result<String, BackendError>;
    async fn move_to(&self, path: String, folder: String) -> Result<String, BackendError>;
    async fn delete(&self, path: String) -> Result<(), BackendError>;
    // create_folder, rename_folder, move_folder, folder_contents, delete_folder likewise
}

#[async_trait]
pub trait Assistant: Send + Sync {
    async fn complete(&self, request: AssistantRequest) -> Result<AssistantStream, BackendError>; // AssistantStream { conversation_id, sanitized: RequestPreview, events }
    async fn preview(&self, request: AssistantRequest) -> Result<RequestPreview, BackendError>; // the same function as complete
    async fn conversations(&self) -> Result<Vec<AssistantConversation>, BackendError>;
    async fn save_conversation(&self, conversation: AssistantConversation)
        -> Result<(), BackendError>;
    async fn delete_conversation(&self, id: &str) -> Result<bool, BackendError>;
    async fn quick_prompts(&self) -> Result<Vec<QuickPrompt>, BackendError>;
    async fn save_quick_prompt(&self, prompt: QuickPrompt) -> Result<(), BackendError>;
    async fn delete_quick_prompt(&self, id: &str) -> Result<bool, BackendError>;
    async fn token_usage(&self) -> TokenUsage;
    async fn reset_token_usage(&self);
}

#[async_trait]
pub trait VaultService: Send + Sync {
    async fn status(&self) -> Result<VaultState, VaultFailure>; // exists, unlocked, device_key_enabled
    async fn create(&self, password: &Secret<String>) -> Result<(), VaultFailure>; // leaves it unlocked
    async fn unlock(&self, password: &Secret<String>) -> Result<(), VaultFailure>;
    async fn unlock_with_device_key(&self) -> Result<(), VaultFailure>;
    async fn change_password(&self, current: &Secret<String>, new: &Secret<String>) -> Result<(), VaultFailure>;
    async fn lock(&self);
    async fn device_key_availability(&self) -> DeviceKeyAvailability; // Available | Unavailable { reason }
    async fn enable_device_key(&self) -> Result<(), VaultFailure>;
    async fn disable_device_key(&self) -> Result<(), VaultFailure>;
}

#[async_trait]
pub trait SettingsStore: Send + Sync {
    async fn with_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, BackendError>;
    async fn set(&self, key: &str, value: &str) -> Result<(), BackendError>;
    async fn reset(&self, keys: &[String]) -> Result<(), BackendError>; // forgets stored values
    fn changes(&self) -> broadcast::Receiver<SettingsChanged>; // { keys }, after the write
}

#[async_trait]
pub trait RecordingStore: Send + Sync {
    async fn list(&self) -> Result<Vec<Recording>, BackendError>;
    async fn playback(&self, id: &str) -> Result<RecordingPlayback, BackendError>;
    // M2-T8 decisions: recording an open session and managing the catalogue.
    async fn start(&self, session: &SessionId, name: String, columns: u16, rows: u16)
        -> Result<Recording, BackendError>;
    async fn stop(&self, session: &SessionId) -> Result<Option<Recording>, BackendError>;
    async fn rename(&self, id: &str, name: &str) -> Result<(), BackendError>;
    async fn delete(&self, id: &str) -> Result<(), BackendError>;
    async fn export(&self, id: &str, destination: &Path) -> Result<(), BackendError>;
}

#[async_trait]
pub trait SessionLogStore: Send + Sync {
    // M2-T11 decisions: text files a session writes as it runs, in the logs
    // directory. There is no catalogue; the folder is the list, so every
    // method works on file names.
    async fn files(&self, directory: Option<&str>) -> Result<Vec<LogFile>, BackendError>;
    async fn start(&self, session: &SessionId, request: LogRequest) -> Result<SessionLog, BackendError>;
    async fn stop(&self, session: &SessionId) -> Result<Option<SessionLog>, BackendError>;
    async fn delete(&self, directory: Option<&str>, name: &str) -> Result<(), BackendError>;
    async fn export(&self, directory: Option<&str>, name: &str, destination: &Path) -> Result<(), BackendError>;
}
```

`SessionCatalogSnapshot` contains sessions, folders, and recent connections (M1.5-T5: `RecentConnection { key, saved_session_id, host, port, user, credential_profile_id, connected_at }`, newest first, at most ten; a saved session records one when it opens, and a connection typed into Quick connect records one too, with the key `ssh:user:port`; a recent of a deleted session is dropped from the list). A saved session has a `favorite` flag (schema v3, `saved_sessions.favorite`; changed with the ordinary `SavedSessionPatch`). Order among siblings is the `position` column, per kind (folders, then sessions) under one parent; `Placement { node, parent_id, position }` moves either kind, and `SessionCatalog::arrange` applies many placements in one transaction, refusing the whole change when a folder would land inside itself. `ConnectTarget` selects a backend identity and is either a saved definition id or an ad-hoc SSH, Telnet, serial, console, or local-shell target. `open()` returns the terminal/SFTP handle before authentication and reports only immediate target errors directly; transport, authentication, and host-key success or failure resolve through its oneshot `completion`. Host-key prompts are therefore received through the returned handle as `SessionEvent::Prompt(SessionPrompt::HostKey(..))`; each open owns a distinct event channel passed to `HostKeyStore::decide`, so concurrent sessions cannot answer one another's prompts. The prompt carries the answer sender, and `HostKeyDecision::Prompt` carries its receiver. The shared `HOST_KEY_PROMPT_TIMEOUT` is 120 s. Secret prompts use the same pattern with `Secret<String>` answers. `TermInput` and session/recording byte events deliberately have no `Debug` implementation because their payloads can contain user input; raw assistant requests, context, and quick-prompt text are likewise redacted from `Debug`.

Topology is a folder of plain `.drawio` files served by the local backend only (`TopologyLibrary`, M3-T10); a controller backend returns `None` for `topology()` (owner, 2026-12-13: the controller's topology is out of scope for this app). The earlier snapshot, view and discovery-job skeleton and its `nsn-core` types are removed. Recording playback and assistant completions use bounded Tokio `mpsc` streams. Upload and download methods stream inside the backend rather than buffering whole files. Topology-view deletion is not added without an inventory requirement; recording deletion (M2-T8) is the §16.14 requirement the earlier note asked for, and it removes the `.cast` file with its row. Assistant execution is prohibited by the security boundary.

The remaining capabilities have concrete invocation paths without extra sub-traits. After the multi-send confirmation, `AppCore` clones each confirmed tab's public `TerminalHandle::input` sender and submits the same input; local Guard and controller policy still run per session, so no bulk method bypasses either. Eligibility is checked per target against that tab's own backend capabilities, never copied from the focused tab: targets without `BULK` are excluded and listed in the confirmation, which excludes controller targets while G-10 is v2. Tunnel definitions are AppCore/store data resolved by the backend while opening a `ConnectTarget::Saved`; no live tunnel-mutation API is invented ahead of the controller relay contract. Controller sharing is gap G-09/v2 and has no v1 method; `Share` remains hidden unless a future advertised implementation supplies that path.

`Capabilities` is a typed set (`bitflags` over a closed enum): `Sftp`, `Tunnels`, `Serial`, `LocalShell`, `Recordings`, `Share`, `Bulk`, `Assistant`, `TopologyEdit`, `TopologyLive`, `HostKeyPin`, `CredentialReveal`. The Local backend derives its set from what is compiled and configured (serial needs a port, the assistant needs a provider key). The Controller backend derives its set from `GET /api/v1/capabilities` (gap G-00 in `docs/04`) intersected with the session's permissions. The UI composes toolbars and menus from the capability set of the focused tab's backend. Menu items of absent capabilities are not shown, not disabled.

The Local backend is always present. In enterprise mode the user has both: personal sessions through Local and controller devices through one or more Controller backends. A tab is tagged with its backend identity; the sidebar groups by backend.

M1-T4 decisions (`nsn-backend-local`, `nsn-backend`):

- **`LocalBackend::new(store, vault, wake, sftp_edit_dir)`** composes the services over the shared `Arc<Mutex<Store>>` that the vault also uses. Every SQLite statement and vault call runs on the blocking pool. Capabilities are `LocalShell | HostKeyPin | Tunnels | Sftp | Recordings` (M2-T8, T9 and T10), plus `CredentialReveal` while the vault is unlocked; `topology()` is the local `.drawio` folder from M3-T10 (`TopologyEdit`) and `assistant()` is `None`. The vault is served through the optional `VaultService` (`Backend::vault()`; `Some` for Local, `None` for a backend that keeps no local secrets), so the UI never holds the `Vault`. Argon2 and SQLite run on the blocking pool inside `nsn-vault`; `lock` is async only for uniformity. Failures are `VaultFailure { kind: VaultFailureKind, title, detail, code, acted, next }`: the kind (`Locked`, `NotCreated`, `AlreadyExists`, `PasswordWrong`, `PasswordWeak(TooShort|Common)`, `Cooldown { retry_after_secs }`, `KeychainUnavailable`, `DeviceKeyDisabled`, `DeviceKeyMissing`, `Other`) is what a modal branches on, and the text comes from the vault's `UserFacing`. Every unlock, create and effective lock announces `BackendEvent::VaultUnlocked` or `VaultLocked` followed by `CapabilitiesChanged`; locking a locked vault announces nothing.
- **Locked vault.** `BackendError::VaultLocked` (from `CredentialSource::resolve`) and `ConnectError::VaultLocked` (from a session's `completion`) both carry `NextAction::UnlockVault`, code `vault.locked`. A missing vault is `NotFound { resource: "vault" }`.
- **Credential records.** A `password` profile's `vault_record_id` names a `credential-profile` record holding the password's UTF-8 bytes; a `key` profile's names an `ssh-key` record holding the key file's bytes (the passphrase is asked at connect). `agent` profiles hold no vault secret; `certificate` profiles are refused as an invalid target until `nsn-ssh` supports them.
- **Targets.** `ConnectTarget::Ssh { host, port, user, credential }` resolves the login name in this order: the credential profile's user name, then the target's ad-hoc `user` (Quick connect), then the login name (`USER` or `USERNAME`); an empty name counts as absent, and with none the open is `InvalidTarget`; without a profile the chain is agent, keyboard-interactive, password. `Saved` resolves a saved session (SSH, Telnet, console, local shell or serial) and records it as a recent (setting `sessions.recents`, newline-separated, newest first, ten kept); its legacy-algorithm, keepalive, scrollback and OSC 52 fields apply, and a serial session's device, baud, data bits, parity, stop bits and flow control. `ConnectTarget::Serial { device, baud_rate, data_bits, parity, stop_bits, flow_control }` opens a physical port at those line settings (`docs/11` M2-T7).
- **Host keys.** `decide` classifies by `(lower-cased host, port, key type)` among the endpoint's stored keys: same bytes is `Known` (and refreshes `last_seen`), no key of that type is `Prompt(Unknown)`, another key of that type is `Prompt(Changed { previous })`. The prompt goes out on the open's own channel, the answer comes back on the prompt's channel, and `decide` itself persists a `Trust` (source `first-use`; a trusted change replaces the old key of that type) before the handshake sees it, so a trusted key is never in use without being on disk. A failed write turns the answer into `Cancel`. `pin` stores source `pinned`; `unpin` deletes one record.
- **Secret prompts.** The `SecretSource` adapter first returns a password resolved from the vault inside the session task (once), and otherwise publishes `SessionEvent::Prompt(SessionPrompt::Secret(..))` and waits up to 120 s for one `Secret<String>`; no answer is a cancelled authentication. Closing the tab drops the handle's input sender, which cancels a connect in progress. Input typed while connecting is discarded except the latest resize.
- **Sessions.** Each SSH session is a tokio task supervised by a second task that reports a panic as `Closed(Internal { correlation_id })`. The local shell is one dedicated worker thread per tab (the PTY is polled, so it never blocks a runtime thread), with the panic caught in the thread. A serial session is one dedicated blocking thread per open port (`nsn-serial`), opening the device, applying the settings, then draining queued input and reading bytes into the model; it exits when the tab closes. All feed output into the handle's `FairMutex<TerminalModel>`, answer terminal queries, publish `Title` and `Clipboard` events, and then call `WakeHub::wake(session_id)`. The cell size is a fixed 8 by 16, because `TermSize` carries only the grid.
- **Waking the UI.** `WakeHub` (in `nsn-backend`) maps a session id to one callback registered by the UI; registering calls it once so output fed before registration is not missed. `AppCore { backends, runtime: Handle, wake: Arc<WakeHub> }` is what `main` hands to the UI.

M1-T6 decisions (`nsn-backend`, `nsn-backend-local`, `nsn-ui`):

- **Credential profile writes.** `CredentialSource` gains `save_profile(CredentialDraft { id, name, kind, username, secret: SecretChange })` (create or replace by id) and `delete_profile(id)`. `SecretChange` is `Keep`, `Clear`, `Password(Secret<String>)` or `KeyFile(PathBuf)`; it has no useful `Debug`. A key is imported by **path**: the runtime reads the file, so key bytes never pass through the UI thread. The file must be UTF-8 text of at most 256 KiB containing `PRIVATE KEY`; whether it parses is only learned at connect. A password profile with no stored password is allowed (`Clear`): it asks at each connect. An agent profile stores nothing. Writing a secret needs the unlocked vault and is checked before anything changes: a locked vault is `BackendError::VaultLocked`, a missing one `NotFound { resource: "vault" }`, and either leaves the catalogue untouched. The vault record id is `<profile id>:<kind>`, so a kind change writes the new record before the old one is removed. `delete_profile` removes the row (sessions that used it fall back to the default authentication through the `ON DELETE SET NULL` key) and then its vault record.
- **Built-in themes.** `saved_sessions.terminal_theme_id` is a foreign key into `terminal_themes`, which starts empty. `LocalCatalog` writes the built-in row (`definition` is `{"builtin":"<id>"}`, `is_builtin` true) the first time a session names it, and refuses an id that is not one of the twelve built-ins (`InvalidInput { field: "theme" }`). The shell applies a saved session's theme to its terminal model when the tab opens and again when the session attaches its own model.
- **The UI's catalogue.** `nsn_ui::sessions_source::SessionsSource` is the UI-side face of `SessionCatalog` and `CredentialSource` (load, save and delete for sessions, folders and profiles, with plain drafts and no ids or timestamps). `BackendSessionsSource` runs each call on the runtime and replies over a oneshot, as `ClipSource` and `VaultSource` do; it generates 128-bit hex ids from the OS RNG (`getrandom`, already approved for the vault, now also a dependency of `nsn-ui`) and the timestamps. A failure carries a `FailureKind` (`VaultLocked`, `VaultMissing`, `Other`) so a form can start the Unlock or Create flow.
- **M1.5-T5 catalogue calls.** `SessionsSource` adds `set_favorite`, `rename` (a session or a folder), `arrange` (placements), `remove_recent` and `duplicate_session` (a copy named "<name> (Copy)" in the same folder, not starred); `save_session` now replies with the session's id, so Connect & Save can name it. `SettingsSource` gains `set(key, value)` (and `SettingsStore::set` behind it) for the keys `sidebar.width` and `sidebar.sort`; the settings registry of M1.5-T7 declares them when it lands. The sidebar changes nothing itself: it emits events (`SidebarEvent`) and the shell calls these, off the UI thread, then reads the catalogue again.
- **No user on a saved session.** The store has no user column on `saved_sessions`; a saved session's login is its credential profile's user name, else the OS login (the order in "Targets" above). Quick connect has a user field because an ad-hoc `ConnectTarget::Ssh` carries one.

M1.5-T7 decisions (`nsn-backend`, `nsn-backend-local`, `nsn-store`, `nsn-ui`):

- **Settings are written through the backend.** `SettingsStore` gains `set(key, value)` (`SettingRepository::put`, an upsert) and `reset(keys)` (deletes the stored rows, so each key reads as its default), and `changes()`, a `broadcast` of `SettingsChanged { keys }` sent after the write is on disk, whoever made it (64 queued per subscriber; a lagging one is told "everything may have changed"). Values stay opaque text and hold no secrets. The UI's face is `nsn_ui::settings_source::SettingsSource` (`with_prefix`, `set`, `reset`, `watch`), run on the runtime with oneshot replies like the other sources.
- **One registry.** `nsn_ui::settings::Registry` holds one `Setting` declaration per key: key, `Kind` (`Bool`, `Int { min, max }`, `Choice`, `FontFamily`, `TerminalTheme`, `ThemeJson`, `Chord(ChromeAction)`; later milestones add colour and path), default `Value`, `Section` and group, label, help, search keywords and `Scope` (`Global`, or `SessionOverrides` where a saved session's own value wins). The keyboard declarations are generated per skin from the action table, one per rebindable action the application has (its `ActionSet`; `keyboard.<macos|windows|gnome>.<ActionName>`, default the table's chord, empty for none). `Setting::parse` is the one validation; `Settings` reads every stored row through its declaration, and an unreadable value is logged once (`nsn_log::warn!`, key only) and reads as the default; rows nothing declares (`sessions.recents`) are left to their owners.
- **M2-T1 decisions (session and profile model).**
  - **Resolution order.** For terminal theme, font family, font size, scrollback, SSH keepalive and connection timeout a saved session's own value wins, then its credential profile's, then the application setting (`Scope::SessionOverrides`; keys `terminal.theme`, `terminal.font_family`, `terminal.font_size`, `terminal.scrollback`, `ssh.keepalive_seconds` default 30 with `0` for none, `ssh.connect_timeout_seconds` default 30). The default port is the session's, then the profile's `default_port`, then 22 (`SavedSession::effective_port`). Local echo is on when the session or its profile turns it on. Auto commands are the session's list, else the profile's; both are JSON arrays of strings. The inheritance is live: a profile or setting change reaches every session that left its own empty, where the old app copied the values once at creation. The UI resolves what a tab shows (`nsn_ui::session_settings`); the local backend resolves port, keepalive, connection timeout and scrollback for the session it opens (`LocalTerminals::ssh_target`), reading the application values from the `settings` table as the clipboard history does.
  - **Schema (migration 4).** `credential_profiles` gains the nullable `default_port`, `keepalive_seconds`, `connect_timeout_seconds`, `terminal_theme_id`, `font_family`, `font_size`, `scrollback_lines` (each with a `CHECK` range, `docs/11` M2-T1) and `local_echo`; they are one `ProfileSettings` value in `nsn-core`, replaced as a whole by `CredentialDraft::settings`. `saved_sessions` gains `local_echo` and its `scrollback_lines` is nullable (a table rebuild: foreign keys are switched off around it, the migration checks `foreign_key_check` before it commits, and a session that held the old fixed 10000 now inherits). A profile column left empty inherits, so the old "default 30" lives in the application setting, not in the column.
  - **Ranges** are `nsn_core::limits` (scrollback 100 to 100 000, font size 8 to 32, keepalive 0 to 86 400, timeout 1 to 300, port 1 to 65 535), enforced by the forms, again by the local backend (`BackendError::InvalidInput`) and by the column checks. Keepalive allows more than the old editor's 600 s so a session saved earlier still opens in the form.
  - **Local echo and auto commands** are shell behaviour. Echo feeds printable text, Enter and Backspace into the tab's model as well as the connection, and nothing while a program has the alternate screen. Auto commands go out one at a time through the path typing takes (so the command warning will see them), each once the line under the cursor ends in `>`, `#`, `$` or `%`, and only after output arrived since the previous one; past 8 KB of output without a prompt the rest are dropped. A console never gets them.

- **One model.** `SettingsModel` (a GPUI entity, one per application, made by the `Workspace`) holds the `Settings`, reads them all at start, applies a write at once and stores it off the UI thread (a failed write is logged and the table is read again), and emits `SettingsChanged` with the keys that changed; the backend's watch brings other writers' changes. Every `ShellView` observes it (`set_settings`) and applies the terminal settings to every pane (`TerminalSettings::from_settings`), the default terminal theme to tabs that name none, the default scrollback to new tabs and the palette button; the workspace rebinds the shortcuts (`rebind_chrome`) when a `keyboard.` key changes and restyles every window (and sets its window background) when `appearance.theme` or `appearance.translucent_panels` changes or, with **Match the system**, the system switches between light and dark (`ShellView::set_theme`; the settings window opens again in the new theme). `appearance.skin` is read differently: once, before the first window opens (`saved_layout_skin` in `nsn-ui`'s entry point), so the chrome installs in the picked skin; a change applies at the next start.
- **Vault and trust store.** `VaultService::change_password(current, new)` re-wraps the key with the new password (`docs/03` §2.2; a wrong `current` counts toward the cooldown). `VaultSource` adds `change_password` and `set_remember`; `HostKeySource` adds `all` and `clear` (the trust store's `list` and `clear`).

M2-T2 decisions (`nsn-term`, `nsn-backend`, `nsn-backend-local`, `nsn-ui`):
- **The line about to be sent** is read by one function, `nsn_term::command_line::read_line`, for the command warning and for Guard. It takes the device's echo on the cursor row after the prompt (`TerminalModel::cursor_line_text` joins the rows a long line wrapped over; `command_line::echoed_command` finds the prompt), the keystrokes since the last Enter (`Keystrokes`) and how long the Enter has waited (`EchoWait`, ticked by the caller, so tests use paused time and no clocks). The echo settles at once when it kept up with the keys, after 75 ms of silence when editing keys were used, after 300 ms when plain characters did not echo, and never later than one second; then the keystrokes stand in. A row with no prompt on it is no line (a password prompt, a pager, a full-screen program).
- **Guard is `nsn_term::guard`:** pure and I/O-free (`Guard::on_input`, `on_output`, `on_tick`, `on_decision`, `on_hold_expired` return `Action`s: `Send`, `Hold`, `Trace`, `AwaitEcho`). The context stack, verb table, object identity and fact extractors are ported from the old `agent/src/guard/` with its fixtures. There is no probe login: `guard::facts::FactStore` learns from the output of `show users`, `show ip route <ip>` or `show ip cef <ip>`, `show interfaces trunk`, `show spanning-tree vlan N` and `show run | section line vty` when the user runs them, believes a fact for 600 s and forgets the path facts after a config write that names an interface or a VLAN. The path set is unknown, and so the line passes, until the route of the address `show users` reported, and for a VLAN ingress the trunk table, have been shown; the vty ACLs join the set when shown and, since no registered predicate reads them, their absence does not make the rest unknown (a deliberate relaxation of the old probe's all-or-nothing set). One predicate is registered, `interface.admin_down` on a path object with no spanning-tree alternate. The old `SessionKind::Agent` and its DENY are not ported (M3).
- **`SessionEvent::Guarded(GuardEvent::Held(GuardPrompt))`** is now published. `GuardPrompt` gained `objects` and `block_lines`; `line` is the held line with secrets redacted by the verb table and `rule` the reason. The runtime side is `nsn_backend_local::guard::Guarded`, used by the SSH session task for every saved SSH session when `guard.enabled` is on (read when the session opens, so a change applies to new sessions); its one predicate needs facts from the session's own IOS `show` output and passes while they are unknown, so on a device that does not speak IOS it never holds; a direct (quick) connection and a Telnet session are never guarded. A hold waits 60 s for the answer on its own channel and then cancels, which drops the answer channel and closes the user's alert. Cancel writes Ctrl-U; Send anyway writes the withheld bytes. Dry run sends at once and logs. The trace goes through `nsn_log` (verb, verdict, choice, reason, facts) and the line only after `nsn_ai::scrub_credentials`.
- **CLI flavour: removed (owner decision 2026-12-13, `docs/11` M2-T18).** M2-T2 built it as a per-session declaration (`nsn_term::CliFlavour`, `saved_sessions.cli_flavour`) that gated the command warning's vendor rules, Guard, the interface matchers, paste steps and the SFTP start folder. It is gone, with migration 16; each of those behaves the same on every session: the command warning applies every rule to every line and offers a vendor's alternatives when the command text is that vendor's (Junos `commit`, `request system`, FortiOS `execute shutdown`); Guard runs for every saved SSH session; both interface matchers are on; paste steps take every prompt shape; the SFTP start folder is the session's own, else the login's home.
- **Settings:** `command_safety.enabled` (default on), `guard.enabled` (default off) and `guard.mode` (`dry-run` default, `enforce`), all in Security.

M2-T4 decisions (`nsn-term`, `nsn-backend`, `nsn-backend-local`, `nsn-ui`):

- **Detection is in `nsn-term`.** `TerminalSnapshot::token_at(line, column, Matchers)` finds the identifier under one cell, on demand, in the row and the rows it wraps onto or from (the machinery of link detection, now shared). Nine built-in `Matcher`s (IPv4, IPv6, MAC, CIDR, ASN, hostname, VLAN, Cisco interface, Junos interface) are hand-written scanners over the row's characters, not regexes, so `nsn-term` gains no dependency and the near-misses (version strings, times, shorthand that is not an address, file names) are tests. A `Token` carries its `TokenKind`, its normalised value (canonical addresses, lower-case colon MACs, `AS65000`, the VLAN number) and its `Extent`, the cells it covers. Both interface forms, Cisco and Junos, are always allowed; the user's switches are the only gate. The shell hands each pane the matchers of its settings (`served_terminal_settings`), and again when the settings change.
- **`Backend::enrichment() -> Option<&dyn Enrichment>`** is a new optional sub-service that defaults to `None`, like `clips()`. `Enrichment::lookup(EnrichRequest { kind, value, sources })` returns a channel (`mpsc::UnboundedReceiver<SourceAnswer>`): every source runs at once and answers as it finishes, each with an `Outcome` (`Facts`, `Record` (an integration's facts plus the JSON body that answered, pretty-printed and cut at 16 KiB, for the card's `{}` raw view; it is the response only, never the request or its token), `NotFound`, `Nothing` to leave its section out, `Failed`); the channel closes when all have answered. `EnrichSource` is the five sources (`OuiVendor`, `MacType`, `Dns`, `Asn`, `Subnet`) with `applies_to(kind)`. The caller names the sources, so which are on is the UI's setting; the backend never reads settings. The local backend serves it; the controller's G-07 (`/lookup/*`) comes with M5.
- **Local sources** (`nsn-backend-local/src/enrich`): the bundled IEEE table (`data/oui.tsv`, `OUI-PROVENANCE.md` beside it; longest prefix across MA-S, MA-M and MA-L), the MAC type from its own bits and well-known prefixes, DNS through a `Resolver` trait (`SystemResolver` over `hickory-resolver`; a fake in every test), Team Cymru TXT answers parsed, and subnet maths for both families. Each source has a 5 s limit; answers are cached for 300 s by source and value (a failure is not cached), on `tokio::time` so paused time tests it.
- **Integration sources** (`nsn-backend-local/src/enrich/integrations.rs`): the Crawler (Netdisco-lineage) and NetBox sources the old app drove through its API-resource tables, rebuilt natively — no agent, no CRUD UI. Six sources (device and switchport facts from the Crawler, IPAM and interface records from NetBox) each carry the old app's path template, unwrap path and picked fields verbatim; markers are `{token}`, `{token_url}` (percent-encoded), `{session_host}` (`{sessions_host}` accepted) and `{session_name}`. An integration with no configured base URL is never asked and stays out of every card, exactly like a switched-off source; the session's device anchors the port and neighbour questions, and a pane on no known device gets nothing from them. Fetching goes through a `Transport` trait — production `reqwest` (rustls over the platform roots, `json` only, no cookies or redirects machinery), a canned-answer fake in every test, so no test touches a socket. Integration cache keys carry the base URL, so changing one never serves the previous service's answer. The NetBox token rides as `Authorization: Token <token>`. Parity note: the old app's port and neighbour templates carried no `{token}` marker, so both answered from the session device's *first* recorded neighbour; the same behaviour is kept here deliberately.
- **The UI's face** is `nsn_ui::enrichment_source::EnrichmentSource` (`lookup(request) -> receiver`), made by `BackendEnrichmentSource::local(core)` only when the backend serves enrichment; `Services::enrichment` and `SettingsServices::enrichment` carry it. `ShellView::set_enrichment_source` gives the window its `EnrichCard`; without it the terminals detect nothing (`ShellView::served_terminal_settings`) and the Enrichment page is not listed.

M2-T15 decisions (`nsn-store`, `nsn-backend`, `nsn-backend-local`, `nsn-ui`):

- **`Backend::data_files() -> Option<&dyn DataFiles>`** defaults to `None`; Local serves it (`nsn-backend/src/data_files.rs`, `nsn-backend-local/src/data_files.rs`). `DataFiles` is `export_sessions(ExportScope::{All, Session(id), Folder(id)}, SessionFileFormat::{Json, Csv})` returning the file's text, `csv_template`, `import_sessions(text, into_folder) -> ImportReport` (counts and one-line warnings), `database_location`, `export_backup`, `export_seed`, `stage_database` and `stage_factory_reset`. The UI shows the entries only when the backend serves it. File choosers are GPUI's own prompts; the text and the paths cross the trait, so tests call the trait.
- **Session-files codec** (`nsn-backend-local/src/session_files.rs`): JSON `{version: "2.0", format: "netstacks-sessions", exported_at, folders: [{name, parent_name}], sessions}` with every saved-session field and the profile and jump host by name, never a secret. CSV is the old ten columns plus `protocol`, the folder as a path `A/B`, written and read with the `csv` crate. Import sniffs JSON or CSV, reads the old 1.0 JSON (protocol SSH when absent), reuses folders that exist, and skips and reports a bad row. A 1.0 file's per-session mapped keys and snippets are not imported (they are not part of a session here) and one warning counts them.
- **`nsn-store` `transfer.rs`:** `Store::backup_to` is `VACUUM INTO` a file made 0600 first; `Store::seed_to` is a backup, then `vault_records`, `vault_meta`, `clips`, `recordings` rows and the `sessions.recents` setting are deleted in the copy and it is vacuumed again so freed pages hold nothing. `check_database_file` opens read-only and refuses a newer `user_version` (`FutureSchema`), a non-database, a missing table or a failed `quick_check`. `stage_import` writes a private `store.db.incoming`; `stage_empty` stages a fresh migrated database.
- **Swap at start.** `DataDir::open_store` calls `swap_in_staged` before `Store::open`: a staged file is re-checked (a bad one is deleted and the refusal returned), the current database is backed up to `store.db.bak-<YYYYmmdd-HHMMSS>` (UTC), `-wal` and `-shm` are removed and the staged file is renamed into place. Factory Reset stages an empty database, so its backup is made by the swap, not at reset time. No migration: the schema stays 15. `nsn-ui` gains tokio's `fs` feature to read and write the chosen files.

M2-T14 decisions (`nsn-store`, `nsn-backend`, `nsn-backend-local`, `nsn-term`, `nsn-ui`):

- **`Backend::workspace_state() -> Option<&dyn WorkspaceState>`** defaults to `None`; Local serves it (`nsn-backend/src/workspace.rs`, `nsn-backend-local/src/workspace_state.rs`). `WorkspaceState` is `state` and `set_state` (opaque text under a key, such as `PALETTE_HISTORY_KEY`), and `layouts`, `save_layout`, `layout`, `rename_layout` and `delete_layout`; a layout is a `SavedLayoutInfo` (id, name, `updated_at`) and an opaque definition the UI writes. A blank name, or one another layout has ignoring case, is `InvalidInput`. A saved layout is a `window_layouts` row whose id starts `layout-`; the single row of the last run is not listed. Targets only, no secret, no content (`docs/03` §2.4).
- **Schema (migration 16, `SCHEMA_VERSION` 16).** Drops `saved_sessions.cli_flavour` and `paste_presets.auto_for` (`ALTER TABLE ... DROP COLUMN`: no index, check or key names either). The history of 13 to 15 follows.
- **Schema (migration 15, `SCHEMA_VERSION` 15).** `app_state` (key, value, `updated_at`), read through `Store::app_state()`; the settings registry does not list it. The palette history is its first key.
- **`VaultService::wipe()`** deletes the vault's data and keychain item and announces `VaultLocked`. `MappedKey` gains `cleared` for a secret key whose vault record is gone.
- **Display and scale.** `nsn_term::hostname::HostnameStrip` shortens session names and tab titles for display only. `Theme::with_text_scale(percent)` scales the type sizes, not spacing or control sizes, and `with_ui_font(family)` puts a family first ahead of the skin's.

M2-T17 decisions (`nsn-vault`, `nsn-store`, `nsn-backend`, `nsn-backend-local`, `nsn-ui`): the old application's files are read through an optional `NetStacksImport` service (`Backend::netstacks_import()`; `Some` for Local). Its calls take the old master password as a `Secret<String>` and return only counts, names and warning lines; a decrypted value goes from `nsn_vault::OldVault` straight into a new vault record and is never returned. `nsn-store` `old_terminal` finds and reads a private copy of the old database; `nsn-ui` `DataSource` carries the calls and `FailureKind::OldPasswordWrong` marks a wrong old password.

M3-T4 decisions (`nsn-store`, `nsn-backend`, `nsn-backend-local`, `nsn-ui`):

- **`Backend::ai_settings() -> Option<&dyn AiSettings>`** defaults to `None`; Local serves it, always, whether or not a provider is usable (the settings pages are how one becomes usable, so they cannot wait for the `ASSISTANT` capability). `AiSettings` (`nsn-backend/src/ai_settings.rs`): `providers`, `save_provider`, `remove_key`, `test_connection`, `set_default`, `usage`, `reset_usage`, and two synchronous calls, `try_sanitizer` (a sample through the optional rules and custom patterns the page holds, with each pattern's error) and `mandatory_rules` (the table and `RULESET_VERSION`), which `nsn-ui` uses because it does not depend on `nsn-ai`. `AiProviderKind` has six kinds and a provider's id is its kind's id (`anthropic`, `openai`, `ollama`, `openrouter`, `litellm`, `custom`); six rows are always listed, a kind never saved has defaults.
- **Keys and headers never come back.** A draft carries `KeyChange::Keep` or `Set(Secret<String>)` and `HeaderChange::Set(name, Secret<String>)` or `Remove(name)`; `AiProviderDraft` has a hand-written `Debug` that prints neither. The key is the vault record `ai.<id>` (`RecordKind::ApiKey`) and the custom headers one JSON record `ai.<id>:headers`; the row keeps the header names only. What the page learns is `KeyState` (`Saved`, `Missing`, `Locked`), from a listing of record names. A save or a test that needs the vault while it is locked fails with `VaultLocked` (`NextAction::UnlockVault`) and the page opens the unlock dialog.
- **Save announces capabilities.** `save_provider`, `remove_key` and `set_default` call `LocalAssistant::refresh()` and send `BackendEvent::CapabilitiesChanged`, as the vault's unlock and lock do, so the assistant's capability follows a saved key at once.
- **Migration 18 (`SCHEMA_VERSION` 18):** `ai_providers.verify_tls` (default 1) and `ca_pem` (default empty); `AiProvider` carries both. `LocalAssistant::build_config` is the one place a row becomes a `ProviderConfig` (the verify switch for the self-hosted kinds, the custom CA, and the refusal of verify-off for Anthropic, OpenAI and OpenRouter), used by the assistant and by Test connection.
- **Data security settings** are registry rows (`ai.sanitize.ipv4`, `.ipv6`, `.mac`, `.hostnames`, `.usernames`, `ai.sanitize.custom_patterns` as a JSON list of name, regex and replacement, `ai.sanitize.allowlist` one entry per line), read by `LocalAssistant` by key on every request into a `SanitizerConfig`. A custom pattern that does not compile fails the request closed (`invalid("custom patterns")`); the allowlist never applies to the mandatory rules (tested).
- **Token usage is per provider** (`Mutex<BTreeMap<provider id, TokenUsage>>`); `Assistant::token_usage` is their sum and `AiSettings::usage` lists them.
- **`nsn-ui`:** `ai_source.rs` (`AiSource`, `BackendAiSource::local`), `settings/ai.rs` (declarations), `settings/window/ai.rs` (Providers page) and `ai_security.rs` (Data security page), `shell/ai.rs` (the status-line chip); `Section::AiProviders` and `Section::AiSecurity`; `Kind::Lines` and `Kind::CustomPatterns`; `SettingsWindowEvent::AiChanged` makes every shell read the providers again.

M3-T3 decisions (`nsn-core`, `nsn-ai`, `nsn-store`, `nsn-backend`, `nsn-backend-local`):

- **`Backend::assistant()` is `Some` for Local, and `Capabilities::ASSISTANT` says whether it works.** The capability is set when at least one provider row is enabled and usable: a provider that needs a key (Anthropic, OpenAI, OpenRouter) needs the record `ai.<provider id>` in the *unlocked* vault; Ollama, LiteLLM and custom providers need none, except that one with custom header names needs the vault for their values (`ai.<id>:headers`, a JSON object). It is worked out when the backend is built (vault locked, so only the key-free providers count) and again on every vault unlock, lock and wipe, which announce `CapabilitiesChanged` as before; `capabilities_for` takes a third argument, `assistant_usable`. Writing a provider row (T4's settings page) must call the same refresh; no backend method writes one yet.
- **Trait changes** (`nsn-backend/src/assistant.rs`): `AssistantStream { conversation_id, sanitized, events }` (the id is the one the request named, or the new conversation the backend started); `preview` and `complete` run one function (`LocalAssistant::prepare`) and a test compares them with what a fake provider received; `delete_conversation`, `delete_quick_prompt`, and `token_usage` / `reset_token_usage` (`TokenUsage { requests, input, output, estimated }`, in memory only; an estimated count is flagged and never shown as exact). `AssistantContext` gains `session_label` and `topology_text`. A provider failure is the new `BackendError::Provider { code, title, detail, next }`, the `ProviderError`'s own `UserFacing` text (already scrubbed of the key).
- **The request types.** `nsn_core::SanitizedRequest` (a public `payload: String`) is **replaced**, not wrapped: a type any caller can build proves nothing. What a provider client takes is `nsn_ai::SanitizedRequest`, buildable only from `Sanitized<String>`. What crosses the `Assistant` trait is `nsn_core::RequestPreview { provider, model, system, turns, status }`, plain display data copied from the real request; nothing that talks to a provider accepts it, so a forged preview cannot reach one. `nsn_core::SanitizerStatus.rules_version` is a `u32` (`nsn_ai::RequestStatus` maps one to one).
- **Context assembly** is `nsn_ai::assemble` (`crates/nsn-ai/src/context.rs`): safety rules, role prompt (the default, or the `ai_prompts` row `system`), engineer profile (the request's, else the stored `ai_profile`), knowledge text cut to 8000 characters, the context block (session name, terminal text cut to its last 60000 characters, topology text), then the history window (the newest `Max Conversation Messages`, setting `ai.max_conversation_messages`, default 20, 0 unlimited; a window never opens on a model turn), then the message. Every string passes one `RequestSanitizer`, so placeholder numbering is shared across the request. The role prompt sits between the safety rules and the profile, a place the packet's order did not name. Until T4 adds the Data security page the sanitizer runs with the mandatory rules and the known secrets only.
- **Provider choice.** Enabled providers, the one named by the setting `ai.default_provider` first, then by name; the first usable one is used. A key-needing provider while the vault is locked is skipped, and if nothing else serves, the error is `VaultLocked` (`NextAction::UnlockVault`); with nothing enabled it is `Unavailable`. The model is the row's `default_model`, else the first of its `models`, else `InvalidInput("model")`. `propose_command` is not offered (T7 turns it on); a proposal that arrives anyway is classified (`nsn_ai::classify`, ported from the old `CommandFilter` with `monitor` added) and sent as `AssistantEvent::Proposal`. Reasoning text is dropped until T5 shows it.
- **Known secrets (rule 16).** The Local backend owns one `KnownSecrets`. Every password `LocalCredentials::secret_bytes` returns (so every session, jump hop, tunnel, SFTP browser and Telnet login) is registered under `credential:<profile id>`, and each provider key and header value under its record name when a request resolves it. The set is cleared when the vault locks or is wiped. A password the user types at a prompt is not registered (the answer never passes `LocalCredentials`); the mandatory rules still apply to it.
- **Storage (migration 17, `SCHEMA_VERSION` 17):** `ai_providers`, `ai_conversations`, `ai_messages` (sanitized text; proposals as JSON; cascade on delete), `quick_prompts`, `ai_profile` (one row) and `ai_prompts`, in `nsn-store`'s `AiRepository` (`Store::ai()`). A quick prompt's text and a saved conversation's text are sanitized when saved, and a reply when it is stored. A request stores nothing until the provider has accepted it; the user's message is stored then and the reply when the stream reports `Done`, so a failed or cut stream leaves the message and no reply. Dropping the event receiver cancels the request. `ai_profile` and `ai_prompts` are read by the service; the pages that write them are T4 and T9.
- **Dependencies.** None added: `nsn-backend-local` already depended on `nsn-ai`, and the classifier's fixture is parsed with `serde_json::Value`.

M2-T13 decisions (`nsn-core`, `nsn-store`, `nsn-vault`, `nsn-term`, `nsn-backend`, `nsn-backend-local`, `nsn-ui`):

- **`Backend::mapped_keys() -> Option<&dyn MappedKeyService>`** and **`Backend::paste_presets() -> Option<&dyn PastePresets>`** default to `None`; Local serves both. `MappedKeyService` is `list`, `create`, `update`, `delete` and `reveal` (behind `Capabilities::CREDENTIAL_REVEAL`); a draft's command is `MappedCommand::Plain(String)`, `Secret(Secret<String>)` or `KeepSecret` (an edit that leaves the stored secret alone), and `list` never carries a secret command. `PastePresets` is `list`, `save`, `delete` (a built-in is never deleted) and `restore_built_ins`.
- **A secret mapped key never reaches the UI thread.** The UI sends `TabCommand::MappedKey(id)`; `backend_source` maps it to `TermInput::MappedKey(id)`, and a forwarder in front of each session task (`nsn-backend-local/src/mapped_keys.rs`, `LocalMappedKeys::forward`) reads the vault record and passes the command on as Enter-terminated `TermInput::Bytes`, so Guard checks it in the task like typed input. A key it cannot resolve types nothing and logs only the error code. A command in the clear is typed by the UI after the command warning.
- **Schema (migrations 13 and 14, `SCHEMA_VERSION` 14).** 13 adds `mapped_keys` (chord, description, command, `is_secret`, `vault_record_id`, position); 14 adds `paste_presets` (name, ordered steps, `auto_for` flavours until 16 dropped them, `built_in`, position) and seeds the five built-ins, mirrored by `BUILT_INS` in the `nsn-store` paste-preset repository.
- **Paste steps** are `nsn_term::paste::PasteStep` (eight, including Normalize line endings) run by `apply_steps(text, steps)`; Strip comments drops lines starting with `!` or `#`, and Strip prompts accepts the Cisco-style, Junos, PAN-OS and Linux prompt shapes, on every session; they replace `PasteHygiene`, which is gone from `nsn-term/src/input.rs`. Golden files live in `crates/nsn-term/tests/data/paste/`.

M2-T12 decisions (`nsn-core`, `nsn-ssh`, `nsn-backend`, `nsn-backend-local`, `nsn-ui`):

- **`Backend::bulk_exec() -> Option<&dyn BulkExec>`** defaults to `None`; only Local serves it (owner decision, open question 3), and Local advertises `Capabilities::BULK`. `BulkExec::run(BulkRequest) -> mpsc::Receiver<BulkEvent>` streams `Excluded` (a target that cannot run, with the reason), `Held` (Enforce-mode Guard holds a target's line) and `Finished(BulkResult)`; `BulkRequest`, `BulkEvent` and `BulkResult` are records in `nsn-core`. `SshConnection::exec` in `nsn-ssh` runs one command on its own channel.
- **Multi-send has no bulk input API.** Typed input and confirmed pastes go through each enabled tab's own input, as above; eligibility is the window backend's `BULK` capability.
- **`TabEvent::ConnectionLost`** separates transport loss from a clean close, so the UI starts the reconnect cycle only for the first (`TabState::Reconnecting` in §8).

M2-T10 decisions (`nsn-ssh`, `nsn-backend`, `nsn-backend-local`, `nsn-store`):

- **SFTP in `nsn-ssh`** is `russh-sftp`'s client over a session channel's stream (`subsystem sftp`). `SshConnection::sftp_opener()` returns an `SftpOpener`, a cheap clone of the connection's handle that opens SFTP channels later, even after `open_shell` has consumed the `SshConnection`; `SshConnection::open_sftp()` is the browser's own connection, which it owns and disconnects (with its jump hops) on `SftpClient::close`. A server that refuses the subsystem is `SshError::SftpUnavailable` (`ssh.sftp.unavailable`, a `ConnectError::Unreachable`). Requests time out after 30 s. `SftpClient` errors are `SftpFailure` (not found, permission denied, exists, unsupported, connection lost, cancelled, local, failed), never a server's raw text.
- **Transfers stream** in 64 KiB chunks between a remote file and a local one (`SftpClient::download`, `upload`), reporting cumulative bytes through `TransferControl { progress, cancel }`; cancel is a `watch` flag checked between chunks. Cancel or failure removes the partial destination on either side, so nothing half-written is left under the real name. No file is held in memory whole.
- **Rename refuses to replace.** `rename` returns `Exists` when the destination is there, then uses `posix-rename@openssh.com` when the server offers it and the plain v3 rename otherwise; a move is a rename into another folder. Recursive delete (`remove_recursive`) and `measure` use `lstat` and never follow a link, so a link to `/` removes the link.
- **`FileService` is served by the local backend** for `Ssh` targets and `Saved` SSH sessions (`Capability::SFTP`); a Telnet, serial or local-shell target is `ConnectError::InvalidTarget` at once. `open` returns the handle immediately (`sftp-N` ids) and connects in a task under an `sftp_browser` span; host-key and secret prompts come on `session_events`, built with the same `SessionHostKeys`/`SessionSecrets` adapters as a terminal, and a saved session's jump chain and credential resolve as its terminal's do (`LocalTerminals::files_plan_saved`, `files_plan_direct`, without port forwards).
- **Connection sharing.** A connected SSH terminal tab registers its `SftpOpener` under its saved session id in `SftpRegistry` (shared by `LocalTerminals` and `LocalFiles`) and removes it when the session ends. Opening Files for that saved session uses the registered connection, so there is no second login or prompt; closing the browser closes only its channel. A watcher polls every 500 ms: when the connection is gone (the tab closed or dropped), queued transfers fail and the handle gets `FileEvent::Closed(ConnectionLost)`. Without a connected tab the browser logs in on its own connection.
- **Start folder**: the session's `sftp_start_path`, else the server's `realpath .` (the login's home), else `/`. The folder is not checked; a listing that fails shows the error and the user moves on.
- **The queue** is one task per handle running one transfer at a time in FIFO order. Each transfer's events are `Queued`, `Started { total_bytes }`, then `Conflict` if its destination exists and the policy is Ask (the job waits for the one answer; dropping the prompt skips), then `Progress` (throttled to 64 KiB or 100 ms, and once at the end), then `Finished`. A folder upload walks the local tree (sorted, folders first), creates the top folder unless it is merging into an existing one, and removes a top folder it created if it fails or is cancelled. A download names a file; a folder download is `Failed` (unsupported) rather than a guess.
- **Errors.** A refused operation is the new `BackendError::FileRefused { operation, path, reason }` (`backend.file_refused`); a missing path is `NotFound`; a lost connection is `Unavailable`.
- **Edit copies** live under `DataDir::sftp_edit_dir()` (`<data dir>/sftp-edit`, created 0700 with the other folders), one folder per handle. `edit_path` maps the remote path below it, refusing `..` and replacing characters Windows cannot hold in a name (`: \ * ? " < > |` and control characters) with `_`. `close` cancels the queue, waits up to 5 s for the running transfer to stop, closes SFTP and removes the handle's edit folder. `LocalBackend::new` and `with_local_shell` take the edit root as a parameter.
- **Schema (migration 8).** `saved_sessions.sftp_start_path TEXT` (nullable, no rebuild), carried by `SavedSession`, `NewSavedSession` and `SessionPatch`.
- **Canary.** The canary opens a standalone browser whose vault password is a marker, lists and closes, and scans the browser's events with the logs and the database files.

M2-T5 came in before it and is recorded under **Jump chains** in the M2-T5 commit; M2-T6 decisions (Telnet and console):

- **`nsn-telnet` is the negotiator** (`docs/01` §6.3, `#![forbid(unsafe_code)]`, tests only): the `TelnetCodec` keeps parser and RFC 1143 Q-method per-option state across reads, so an IAC command split over two TCP segments is one command. It offers TTYPE, NAWS, SGA and BINARY, asks the peer for ECHO, SGA and BINARY, doubles IAC on output, answers only an SB SEND for TTYPE with `xterm-256color`, and sends NAWS on WILL agree and on every resize. In NVT mode Enter is CR LF, a lone CR is CR NUL, a bare LF is CR LF, and BINARY disables the newline translation.
- **Telnet sessions** (`nsn-backend-local/src/telnet.rs`) are tokio tasks over a raw TCP stream, like the SSH sessions: one `run(task, plan, size)` feeds the model, writes the codec's replies and typed input, resizes both sides, and sends `IAC BRK` for a break. Errors are the new `telnet.connect.refused`, `telnet.connect.unreachable`, `telnet.timeout` and `telnet.auth.rejected` (`ConnectError`), each safe and actionable. The opt-in **log in at the device's prompts** watches the last 256 characters of clean output for `username:`, `login:`, `user:` or `user name:` and then `password:` or `secret:` (a trailing space is ignored), and sends each credential once, ending CR LF; the secret is a vault password resolved inside the task. The session's host and port are the General page's, on protocol Telnet.
- **Console through a terminal server.** Migration 9 adds `console_protocol`, `console_profile_id`, `console_legacy_algorithms` and `telnet_auto_login` to `saved_sessions`. `ConnectTarget::Console { host, port, transport, credential, legacy_algorithms, wake_delay_ms }` opens SSH to the terminal server through `nsn-ssh` (the console login profile's default jump applies, its host key is per host:port, legacy algorithms honoured) or Telnet to it (the profile, when one is named, logs in at the prompts). A wake CR is written `console_wake_delay_ms` (default 300, the old constant) after the shell opens; auto commands and forwards are never applied to a console, and the tab is titled "<name> — console" with a "console host:port" pill. Opening a saved console session routes through the same console target, so the tab never shows as the session's SSH target.
- **Send Break** is a `ChromeAction` and a `TerminalHandle` signal (`TermSignal::Break`) available only to tabs whose session can send one. Telnet sends `IAC BRK`. The SSH request of RFC 4335 needs a break channel request that neither russh nor `nsn-ssh` exposes, so SSH tabs do not offer Break until that lands (blocked, `docs/11` M2-T6).

### 3.1 What the UI may hold

The UI holds references (`CredentialRef`, `SessionId`, `HostKeyFingerprint`), never secrets. `CredentialSource::resolve` is called by the session task inside the runtime; the resolved `Secret<String>` never crosses to the UI thread. The one exception is user input (a password typed into a prompt), which travels UI → runtime as `Secret<String>` and is zeroized after use.

M3-T10 decisions (`nsn-topology`, `nsn-backend`, `nsn-backend-local`; `docs/12`):

- **The file is the model.** A topology is `<data dir>/topologies/<folders>/<name>.drawio` and nothing else (owner, 2026-12-13: no topology data in the database; `no_topology_data_reaches_sqlite` lists `store.db`'s tables and scans it, its `-wal` and its `-shm` for a marker). Every NetStacks fact is an attribute on the cell it describes: a device or link is an `<object>` carrying `netstacks_*` attributes around an `mxCell`, and the topology's own facts (id, format version, time of the last discovery, every id ever written, every id the user removed) sit on one hidden cell, `ns-meta`. Cells NetStacks did not make, other pages, and unknown attributes are kept as they were, so a save by NetStacks never loses the user's draw.io work. A page saved compressed is refused with the reason until T13.
- **Ids** are `ns-dev-<uuid>` and `ns-link-<uuid>` (random v4, from `getrandom`), written once, and never reused: a new id is checked against every id the file has ever held and every id the user removed. A copy pasted in draw.io keeps the `netstacks_device_id` attribute; the cell whose own id is the device id stays the device and the copy becomes a plain cell. **Identity** of a discovered device, in order: saved-session link, chassis id or system name, management address, hostname; the first step with exactly one device decides, and a step with two creates a new device and reports the candidates (`Observed::CreatedAmbiguous`) instead of merging. A link is its two (device, interface) ends in either order.
- **`Backend::topology() -> Option<&dyn TopologyLibrary>`** replaces the `TopologyService` skeleton (snapshots, views, live events, discovery jobs) and the `nsn-core` types behind it; Local serves it and sets `TOPOLOGY_EDIT` (always: the folder is made on first use beside `store.db`, and a data directory that cannot take a folder has no database either), and a controller backend returns `None` (owner, 2026-12-13). Every call runs on the blocking pool. `TopologyLocation` is a library path or a file opened in place (File > Open…, never copied into the folder). `BackendError` gained `AlreadyExists` (a name that exists, ignoring case, since macOS and Windows file systems do) and `ChangedOnDisk`.
- **Never overwrite a changed file.** `read` returns a `FileVersion` (a fingerprint of the bytes); `write` re-reads the file and refuses with `ChangedOnDisk`, writing nothing, when it is not what was read or has been deleted, and with `AlreadyExists` when creating over a file. The write goes to a temporary file in the same folder and is renamed over the target. The merge that would let the second writer proceed is T13; the check is not a lock, only a refusal, and a change between the check and the rename is possible (draw.io saves the same way).
- **Names.** A file or folder name is trimmed, 1 to 120 characters, with no path separator, control character or character Windows refuses (`\ / : * ? " < > |`), no leading dot (hidden entries such as `.backup/` are not listed), no trailing dot, and no reserved device name. Symbolic links are not followed or listed. A folder is deleted only if it holds nothing but folders, `.drawio` files and hidden entries.

## 4. Data flow

**Opening a session.** The UI sends `Command::Open(target)` to `AppCore`. The core picks the backend by the target's identity, calls `terminals().open()`, and immediately receives a handle (or a target-validation error). The backend spawns a session task group; the UI selects on the handle's events and oneshot `completion`:

1. Connect (TCP, serial open, or WebSocket to the controller).
2. For SSH: host-key check through `HostKeyStore::decide(endpoint, presented_key, session_events)`, which returns `Known`, or `Prompt(rx)` after publishing `SessionEvent::Prompt(SessionPrompt::HostKey(..))` on that open's own channel; the UI opens the modal and answers on the channel; the handshake waits up to 120 s then resolves `completion` with `ConnectError::HostKeyUnanswered`.
3. Authenticate (credential resolution inside the task).
4. Request a PTY of the tab's size; start the feed loop: connection bytes → `TerminalModel::feed` under the `FairMutex`, then `WakeHub::wake(session)`. The UI callback queues a `TabEvent::Output`, and the UI consumes the model's damage when it handles it. Input from the UI → connection. Resize → connection and model.
5. Recorder and session log tasks subscribe to the same byte stream.

**Rendering.** The UI's `TerminalView` takes the lock, reads `renderable_content()` (runs per visible line, cursor, selection), releases, draws. Lock hold time is bounded by the viewport size, not by output volume. A 100 MB `cat` is fed in chunks between frames; the model's damage tracking coalesces repaints to the frame rate.

**Controller data.** `nsn-backend-controller` holds a per-profile `reqwest::Client` (rustls, in-memory cookie store, the pinned certificate), and maps each service call to an operation of `netstacks-contracts::operations`. Lists are cursor paged exactly as spec 02 §1 describes; the UI's table views pull pages on scroll.

## 5. Threading

| Thread or pool | Work | Rule |
|---|---|---|
| Main (toolkit) | Event loop, layout, paint, input, menus, IME, accessibility | Never blocks: no I/O, no crypto, no SQLite. Locks only the `FairMutex` on a terminal model, briefly. |
| tokio workers (N = cores, max 8) | Connections, protocol state machines, WebSocket, HTTP, timers | No blocking calls. |
| tokio blocking pool | SQLite statements, Argon2, file I/O, serial reads and writes, zip or tar for backups | Bounded by tokio's default limit. |
| One dedicated thread per serial port | Blocking read loop on `serialport` | Exits when the session closes. |

Session isolation: each session is a `JoinSet` of tasks. A panic inside a task is caught by tokio and surfaces as `JoinError::is_panic`; the session is marked `Closed(reason: InternalError)` with a correlation id in the log, and the rest of the app continues. Release builds therefore use `panic = "unwind"` (the spikes use `abort` only to measure the floor). The UI thread treats a panic in a view as fatal and lets the OS crash reporter see it; views are kept thin so that is rare.

Wake-ups: the runtime wakes the UI through the toolkit's proxy (`request_repaint`-style handle) carried in `AppCore`. There is no polling.

## 6. Component decisions

### 6.1 Terminal emulation: `alacritty_terminal` 0.26

Options considered (state verified 2026-11-29; details in the research notes):

| Option | State | Verdict |
|---|---|---|
| `alacritty_terminal` 0.26.0 (2026-04-06), Apache-2.0, alacritty org, MSRV 1.85 | Published, active, 99 reverse dependencies including `iced_term`. `Term<T>` implements `vte::ansi::Handler`, so bytes from any source are fed through our own `vte::ansi::Processor`; the PTY module compiles in but is used only for the local shell tab. Scrollback, selection, regex search, vi mode, mouse modes, kitty keyboard, OSC 8 hyperlinks, OSC 52 policy, damage tracking. No sixel or kitty graphics. | **Chosen.** |
| `wezterm-term` | Not on crates.io (404); git-only inside the wezterm workspace with `edition = 2018` crates and the whole `termwiz` tree. Sixel and iTerm2 images, semantic zones. | Rejected: unpublished dependency tree. |
| `vte` 0.15 plus our own grid | Parser only; we would write grid, scrollback, selection, search, reflow. | Rejected: months of work with no gain over alacritty_terminal. |
| `rio-vt` 0.5.32 (2026-11-15) | Embeddable core extracted from Rio, PTY optional. Dozens of 0.5.x releases since July 2026, single maintainer. | Kept in view; too much churn to build on in v1. |

VT target: the alacritty test suite and vttest menus 1 (cursor), 2 (screen), 3 (character sets), 8 (mouse) and the colour tests pass as alacritty does; images are explicitly out of scope. `nsn-term` adds: highlight rules as an overlay on cell attributes, search UI state, the copy model (plain text and with attributes), paste hygiene, and the Guard predicate hook at the line boundary. It also scans the bytes it is fed for OSC 7 (the shell's working directory, which the VT engine ignores), keeping state across reads and at most 4 KiB of one report; `TerminalModel::take_working_directory` returns the `file://` URL once per change, and the local backend publishes it as `SessionEvent::WorkingDirectory` (M1-T8c, for the local shell's tab title).

#### vttest results (M1-T9, 2026-11-30)

vttest 2.7 (20230201) from apt, run in a local-shell tab of the real app under Xvfb (1440x900, run by `xvfb-run`-style Xvfb, `LIBGL_ALWAYS_SOFTWARE=1`), window sized to 80x24 (`stty size` = `24 80`), driven with `xdotool`. Captures are in `docs/design/vttest/`. The "alacritty" column is what `alacritty_terminal` 0.26 does by construction: nsn-term feeds it unmodified, so an item it does not implement is "as alacritty", not a bug of ours. vttest 2.7 has no top-level mouse menu: mouse is 11.8.5, and the colour tests are 11.6. The packet's "menu 8 (mouse)" is therefore 11.8.5, while vttest's own menu 8 is VT102 insert/delete, which was run too.

| Menu | Screen | Result | Note |
|---|---|---|---|
| 1 cursor | border of `*` `+` `E` frame (80 col) | pass | `menu1-1-border-80.png` |
| 1 | same, 132-column mode | as alacritty | DECCOLM only clears the screen; no resize (`menu1-2-border-132-deccolm.png`) |
| 1 | autowrap with control characters | pass | `menu1-3-autowrap.png` |
| 1 | cursor-control characters inside ESC sequences | pass | four identical lines |
| 1 | leading zeros in ESC sequences | pass | "This is a correct sentence" |
| 2 screen | WRAP AROUND mode | pass | three full `*` lines |
| 2 | TAB set and reset | pass | two identical lines |
| 2 | 80/132 columns, light and dark background | as alacritty | 80-column screens pass; 132-column screens wrap at 80 (no DECCOLM); DECSCNM (light background) is not implemented, so "light" screens stay dark |
| 2 | soft and jump scroll, scroll regions | pass | `menu2-05-scroll-region.png`, `menu2-06-soft-scroll-down.png`; the jump variant is identical because there is no smooth-scroll mode |
| 2 | origin mode | pass | top and bottom lines where vttest says |
| 2 | graphic renditions (bold, underline, negative, blink) | pass | blink is drawn steady, as alacritty |
| 2 | save and restore cursor | pass | 5x4 block of `A` and the four attribute rows |
| 3 character sets | G0 and G1 with SI and SO, sets B, A, 0, 1, 2 | pass except British | Set 0 (DEC special graphics) draws correctly in both G0 and G1. Set A (British) shows `#` instead of `£`, and the DEC alternate ROM sets 1 and 2 show ASCII: `alacritty_terminal` implements only ASCII and DEC special graphics, as alacritty does. `menu3-1-character-sets.png` |
| 8 VT102 | insert and delete line (accordion), top/bottom lines | pass | 80 column pass |
| 8 | insert mode, delete character, staggered column, ANSI insert character | pass | the second pass of each is the 132-column variant: as alacritty |
| 11.6 colours | 8x8 foreground/background matrix, bright off and on | pass | `menu11-6-2-color-matrix.png` |
| 11.6 | SGR 0 reset | pass | |
| 11.6 | BCE clear line and display (ED, EL), ECH and indexing | pass | blue and black fills cover whole screen and box |
| 11.6 | screen features and SGR renditions with BCE | pass | scroll regions fill with the current background |
| 11.6 | SGR 22 to 27 and concealed text | pass | |
| 11.8.5 mouse | normal tracking (1000), any-event (1003), button-event (1002) | pass after fix | before M1-T9 the view swallowed clicks and sent no report when the device had enabled mouse tracking; fixed, with tests. xdotool left, middle and right clicks, a drag and plain motion produced the right buttons and cells (`menu11-8-5-mouse-*.png`) |
| 11.8.5 | X10 compatibility (9), highlight tracking (1001), DEC locator | as alacritty | not implemented by `alacritty_terminal`; not exercised |
| 4, 5, 6, 7, 9, 10, 11 others | double-size characters, keyboard, reports, VT52, known bugs, reset, VT220 and later | not run | outside the listed menus |

Not captured: the wheel in mouse mode. The view now sends wheel reports (up to five per event) when the device enabled mouse tracking; only the nsn-term encoder tests cover them, and blink timing cannot be seen in a still.

### 6.2 SSH and SFTP: `russh` 0.65 + `russh-sftp` 4

`russh` 0.65.4 (2026-11-21), Apache-2.0, warp-tech, MSRV 1.89: publickey, password, keyboard-interactive, certificates; `direct-tcpip` (jump hosts and local forwards), remote forwards, agent forwarding channels, keepalive, strict kex, `mlkem768x25519-sha256` hybrid post-quantum kex, chacha20-poly1305 and AES-GCM, ed25519, ECDSA and RSA-SHA2 host keys, legacy algorithms behind opt-in. It needs one crypto backend; we pick `ring` (smaller build than `aws-lc-rs`, no CMake). Neither is pure Rust; both are dependencies, so the `forbid(unsafe_code)` rule is met and the native-code review applies (D-010).

`russh-sftp` 4.0.0 (2026-11-21), Apache-2.0: SFTP v3 with the OpenSSH extensions we need (`posix-rename`, `limits`, `fsync`, `expand-path`). Jump chains are `direct-tcpip` channels wrapped as `AsyncRead + AsyncWrite` and handed to the next `russh::client::connect_stream`. Host-key verification is the `check_server_key` handler, which calls our `HostKeyStore`. `ssh2` (libssh2 bindings) was rejected: C library plus OpenSSL, blocking API.

M2-T10 decisions (`nsn-ssh`): `russh-sftp` 4.0.0 is a workspace dependency with `default-features = false` (no `async-trait` feature; the server `Handler` is native `async fn`, used only by the test fixture). It has no `russh` dependency: it runs over any `AsyncRead + AsyncWrite`, here `russh::Channel::into_stream()`, so it cannot drift from the `russh` 0.65 pin. New in the lockfile with it: `dashmap` 6 (MIT), `jiff` 1 with `jiff-core` and `jiff-static` (Unlicense OR MIT, for SFTP timestamps), `tokio-util` 0.7 (MIT); `gloo-timers` and `wasm-bindgen-futures` are `wasm32`-only and never built. All pass `cargo deny check`. The test fixture's SFTP server (`crates/nsn-ssh/tests/fixture/sftp_server.rs`, shared by `nsn-backend-local`'s fixture and canary through `#[path]`) is `russh-sftp`'s server over a temporary folder, so the client is exercised against a real SFTP v3 peer in-process.

M1-T2 decisions (`nsn-ssh`): `russh` is built with `default-features = false, features = ["ring", "rsa", "flate2"]` (resolved 0.65.1; `aws-lc-rs` is off). `russh` pins `ssh-key =0.7.0-rc.11` and re-exports it as `russh::keys`, so `nsn-ssh` uses that re-export for key parsing (OpenSSH, PEM and PuTTY formats through `decode_secret_key`) and fingerprints, and takes no separate `ssh-key` dependency that could drift from the pin. The host-key hook is `nsn_ssh::HostKeyHook::decide(endpoint, presented)`, the `HostKeyStore::decide` shape without the event sender; the backend adapter closes over its session's `SessionEvent` sender. The 120 s bound (`HOST_KEY_PROMPT_TIMEOUT`) is enforced in `check_server_key` around the answer receiver. The TCP connect has its own timeout, and the whole handshake is bounded by that timeout plus 120 s so a peer that never speaks cannot hang a connect. The auth chain treats a connection that closes after a rejected method as `ssh.auth.rejected` (a server with no method left ends the connection right after its failure reply). Errors are `SshError` with `UserFacing` codes (`ssh.connect.refused`, `ssh.connect.unreachable`, `ssh.timeout`, `ssh.algorithms.mismatch`, `ssh.protocol`, `ssh.host_key.declined`, `ssh.host_key.unanswered`, `ssh.host_key.unavailable`, `ssh.auth.rejected`, `ssh.auth.cancelled`, `ssh.channel.refused`, `ssh.session.closed`), with `From<SshError> for ConnectError` for `TerminalService::open`. The host-key and auth codes match the existing `ConnectError` codes. Keepalive is 30 s with a close after 3 unanswered requests, per profile through `Keepalive`; modern defaults drop the SHA-1 `ssh-rsa` host key that `russh` still offers, and the per-session legacy switch adds group1/group14-sha1, CBC, HMAC-SHA1 and `ssh-rsa`.

M1-T5 decisions (`nsn-ui`): the UI depends on `russh` only for `russh::keys::ssh_key`, the re-export `nsn-ssh` already pins, so the host-key modal draws randomart with `Fingerprint::to_randomart` instead of a second implementation; unit tests hold an Ed25519, an ECDSA and an RSA vector generated with `ssh-keygen -lv -E sha256`. `zeroize` overwrites the buffer of a masked text field. Neither is a new crate in the lockfile.

Agent support: `russh`'s agent client over `SSH_AUTH_SOCK` (Unix) and Pageant (Windows) for signing, and agent-forwarding channels per session when enabled. known_hosts import uses the `ssh-key` crate's parser.

### 6.3 Telnet: own negotiator

Published crates are dormant (`telnet` 0.2.5 is a sync wrapper; `libtelnet-rs` 2021; `nectar` 2024). A tokio codec for IAC, WILL/WONT/DO/DONT and SB with ECHO, SGA, TTYPE, NAWS and BINARY is about 300 lines, fully testable with recorded device transcripts, and avoids a dormant dependency. `nsn-telnet` owns it.

**M2-T6 (built).** `nsn-telnet` is the codec (RFC 1143 Q method, IAC across reads, doubling, `xterm-256color`, NAWS on agree and resize, BINARY). `nsn-backend-local` runs Telnet sessions over raw TCP and the console through a terminal server (SSH over `nsn-ssh`, Telnet over the codec); `nsn-ui` adds the Protocol picker, the opt-in prompt-login switch, the Console page and the Send Break action. The old prompt injection is opt-in now (`docs/11` M2-T6).

### 6.4 Serial: `serialport` 4.10

`serialport` 4.10.1 (2026-09-08), MPL-2.0 (file-level copyleft: fine to link; recorded for the licence review), macOS, Windows and Linux. Blocking I/O, so one dedicated thread per open port. Linux enumeration uses `libudev` (the default feature) for port descriptions. `tokio-serial` is avoided; the thread model is simpler and the crate's maintainers are looking for help on Windows, so keeping our surface small matters.

### 6.5 Storage: `rusqlite` 0.43, bundled

Single-user, single-process, local: synchronous `rusqlite` on the blocking pool beats `sqlx`'s async machinery. `bundled` SQLite with WAL, `PRAGMA user_version` for migrations (the old app had none and crashed on index-before-migration ordering), foreign keys on, 0600 files. Concurrent file opens share a 30 s `SQLITE_BUSY` retry budget across WAL setup and migration, with 1 ms SQLite handler waits and whole-transaction migration retries; successful opens restore the ordinary 5 s busy timeout. SQLCipher is not used; the vault encrypts secret columns itself (`docs/03`), so the stack stays pure Rust.

### 6.6 HTTP and WebSocket: `reqwest` (rustls) + `tokio-tungstenite`

`reqwest` with `rustls-tls`, `cookies` (in-memory store per profile), `json`, `stream`; a custom `ServerCertVerifier` that enforces the pinned fingerprint for profiles that trust a self-signed controller certificate. `tokio-tungstenite` with the same rustls config for the terminal stream, headers set on the handshake (T-02).

**Providers (M3-T2).** `nsn-ai` depends on `reqwest` 0.12 (the workspace entry: `rustls-tls-native-roots`, `json`; no `stream` feature, the client reads `Response::chunk()`), `async-trait`, `thiserror` and `tokio` (`macros`, `sync`, `time`), all already in the graph. The Anthropic, OpenAI-compatible and Ollama formats are decoded by our own incremental SSE and NDJSON parsers (about 150 lines each, tested at every chunk size) and read through `serde_json::Value` pointers (only the fields used), not by vendor SDK crates or `eventsource-stream`: a reconnecting event-source client would resend a prompt. Dev-dependencies for the in-process fake servers: `rcgen` 0.14 (MIT or Apache-2.0, the `ring` backend already in the lockfile) and `tokio-rustls` 0.26 with `ring`. No `openssl` or `native-tls`. The transport rules are in `docs/03` §4.5.

### 6.7 Keychain: `keyring-core` 1.x + platform stores

Decided in M1-T1: the 0.5 line has no matching store crates (the stores 0.2 to 0.5 need `keyring-core` 0.7, the 1.x stores need 1.x), so the vault uses `keyring-core` 1 with `apple-native-keyring-store` 1, `windows-native-keyring-store` 1 and `zbus-secret-service-keyring-store` 1 (feature `crypto-rust`, which `secret-service` requires and which keeps OpenSSL out). The vault reaches the keychain through its own small `Keychain` trait so tests use a fake.

`keyring` 4.2 split the API into `keyring-core` plus store crates: `apple-native-keyring-store` (Keychain), `windows-native-keyring-store` (Credential Manager), `zbus-secret-service-keyring-store` (Secret Service over pure-Rust D-Bus). Each is a published crate; none needs code from us. Linux without a Secret Service daemon degrades to "no keychain" and the vault asks for the master password at start (`docs/03` §2.4).

### 6.8 Crypto: RustCrypto

`chacha20poly1305` 0.11 (XChaCha20-Poly1305), `argon2` 0.6, `hkdf`, `sha2`, `zeroize` 1.9, `secrecy` 0.10, `getrandom` 0.4 for the OS RNG (`rand_core` 0.10 no longer ships an OS RNG itself; `getrandom` is its source). Same primitives the controller specifies in spec 04 §1. The vault envelope's CBOR (`docs/03` §2.3) is encoded with `ciborium` (Apache-2.0, pure Rust, serde-based), decided in `docs/09`, through `serde` with derive.

### 6.8.1 Identifiers in the UI (M1-T6)

`nsn-ui` depends on `getrandom` 0.4 for the identifiers of saved sessions, folders and credential profiles it creates (128 random bits, lower-case hex). It is the vault's OS-RNG crate (§6.8), so it adds nothing to the lockfile.

### 6.9 Logging and the credentials scrubber (M1-T7)

`tracing` 0.1, `tracing-subscriber` 0.3 (default features off, `fmt` and `std` only, so no `regex` or `chrono` through it) and `tracing-appender` 0.2 (daily rotation, `max_log_files`), all MIT, pure Rust, in `nsn-log` only; the packet approved them (`docs/09` dependency table). `regex` 1 (MIT or Apache-2.0, pure Rust) in `nsn-ai` for the scrubber's rule table; it is already in the graph through GPUI, so it adds no new crate to the lockfile. `nsn-term` takes `regex` 1 too (M2-T2) for the command warning's table and Session Guard's verb, context and fact patterns; it is the same crate and version, so the lockfile gains nothing. `nsn-log` is a new workspace crate rather than a module of an existing one so that `nsn-ssh` and `nsn-backend-local` can log without depending on a subscriber crate, and so the "only `nsn-log` depends on `tracing`" rule is one test.

**Regex in the sanitizer (M3-T1).** `regex` 1 stays the one pattern engine in `nsn-ai`: its matching is linear in the input, so a user's custom pattern cannot cause catastrophic backtracking, and it has no look-around or back-references (the rule table avoids both). The built-in table compiles once and a rule that does not compile fails a unit test. A user's custom pattern is built with `RegexBuilder` at `size_limit` 256 KiB, `dfa_size_limit` 1 MiB and `nest_limit` 50, at most 1024 characters, and is refused if it matches the empty text; the result is an error for the settings page, never a panic. The known-secret match (rule 16) is not a regex: it is a byte scanner, so a secret of any length has no compile limit. `nsn-ai` also takes `zeroize` (the known secrets) and `serde_json` (structured fields), both workspace crates already in the graph, so the lockfile gains nothing.

**Clipboard history on the `Backend` surface.** `Backend::clips() -> Option<&dyn ClipboardHistory>` is a new optional sub-service (`record`, `list`, `set_pinned`, `delete`) that defaults to `None`, so a backend without a history, and every existing fake, needs no change. The alternative was a UI-side service over the store, but SQLite and the scrubber must stay off the UI thread and behind the same runtime as every other backend call (§1), and a controller backend may later keep a shared history. The UI reaches it through `nsn_ui::clip_source::ClipSource`, whose calls return a oneshot reply awaited on the foreground; tests substitute a fake that answers at once.

### 6.10 Window layout and session details (M1-T8)

`nsn-ui` depends on `serde` (derive) and `serde_json` 1 (MIT or Apache-2.0, pure Rust, already in the graph through GPUI) to write and read the window layout (§8) as JSON. The layout's shape belongs to the UI; the backend stores it as opaque text, which is what `window_layouts.definition` was designed for. `serde` and `serde_json` add no crate to the lockfile.

**`Backend::layouts() -> Option<&dyn LayoutStore>`** is a new optional sub-service (`load() -> Option<String>`, `save(String)`) that defaults to `None`, like `clips()`. The local backend keeps one row of `window_layouts` (`last-session`), which `save` replaces. The UI reaches it through `nsn_ui::layout_source::LayoutSource`, whose calls return a oneshot reply awaited on the foreground.

**`Backend::snippets() -> Option<&dyn SnippetStore>`** (M1.5-T6) is a new optional sub-service that defaults to `None`, like `clips()` and `layouts()`. A `Snippet` is `id`, `name`, `body` (it may hold line breaks), an optional `folder` and an optional `host_filter`; a `SnippetDraft` holds the four editable fields. `list` returns every snippet by name; `create` returns the stored snippet; `update` returns whether it exists; `delete` returns whether it existed. A blank name or body, or a body over 64 KiB, is `BackendError::InvalidInput`, and blank folder and host filter are stored as none. `Snippet::applies_to(host)` is the one rule for the per-host filter: an unfiltered snippet is offered on every tab, a filtered one only where the tab's host is the same name, ignoring case, so never on a local shell. The local backend keeps them in the `snippets` table (schema version 2: `id`, `name`, `body`, `folder`, `host_filter`, `created_at`, `updated_at`), on the blocking pool. Snippets are stored unencrypted and hold no secrets (the dialog says so); no variables or templating exist in v1. The UI reaches them through `nsn_ui::snippets_source::SnippetsSource`, whose calls return a oneshot reply awaited on the foreground.

**`Backend::highlights() -> Option<&dyn HighlightStore>`** (M2-T3 decisions) is a new optional sub-service that defaults to `None`, like `snippets()`. A `HighlightRule` is an `id` and a `HighlightRuleDraft`: `name`, `pattern`, `is_regex`, `case_sensitive`, `whole_word`, `foreground` and `background` (`#rrggbb`, or `#rrggbbaa` when translucent), `bold`, `italic`, `underline`, `category` (Network, Status, Security or Custom), `priority` (a lower number wins; default 100), `enabled` and an optional `session_id` (none means global). `list` returns the rules in the order they were made; `create` returns the stored rule; `create_many` stores a batch, all or none, for the imports; `update` returns whether the rule exists; `delete` returns whether it existed. A blank name, an empty or invalid pattern or an unreadable colour is `BackendError::InvalidInput` naming the field. The local backend keeps them in `highlight_rules` (schema version 5 adds `is_regex`, `case_sensitive`, `whole_word`, `category`, `priority` and `session_id`, which references `saved_sessions` and is deleted with it). Highlight rules are patterns and colours and hold no secrets. The pure parts live in `nsn_backend::highlighting`: the colour notations, the four built-in presets (data files copied from the old app's `highlightPresets/*.ts`, 11, 20, 19 and 22 rules), the SecureCRT `words.ini` parser, the JSON export and import, the duplicate test (same pattern) and `compile_rules`, which gives a tab the enabled global rules and those scoped to its saved session. The UI reaches them through `nsn_ui::highlights_source::HighlightsSource`. `nsn-backend` gains `serde` and `serde_json` for the export and the presets (workspace crates already in the graph; no new dependency).

**Rules in the renderer (M2-T3).** `nsn_term::HighlightRule` is a compiled Alacritty `RegexSearch` plus a `HighlightStyle` (colours, a background tint for translucent backgrounds, bold, italic, underline), an id, a name and a priority. `TerminalModel::set_highlight_rules` keeps them most important first. `snapshot` runs every rule over the visible rows only (the display offset included, so scrollback is covered, and a match split across reads or wrapped rows is found because the grid holds it whole), at most 64 matches per screen line (`MAX_MATCHES_PER_LINE`, taken by the most important rules first), paints the overlay least important first so the lowest priority number wins attribute by attribute, and returns the matched stretches as `TerminalSnapshot::highlights` (`HighlightSpan`: line, columns, rule id and name) for the hover tooltip. The grid is never changed. Alacritty's search engine builds DFAs that cannot do Unicode word boundaries, so `\b` and `\B` in a rule are compiled as ASCII ones (`(?-u:\b)`), and its smart case is overridden by an explicit `(?i)` or `(?-i)` per rule. Literal patterns are escaped.

**`TerminalHandle::stats: Arc<SessionStats>`** carries what the Session details popover shows and the UI cannot know by itself: byte counts of the terminal stream (output received, input sent) and, for SSH, `SessionConnection { user, cipher, kex }`. The session task writes them (atomics and one mutex; nothing secret), the UI reads them when the popover opens and once a second while it is open. The cipher and key exchange come from `russh`'s `Handler::kex_done`, which receives the negotiated `Names`; `nsn-ssh` keeps only the two algorithm names (never the shared secret) and exposes them as `SshConnection::algorithms()`. A rekey replaces them. The login name is the one the connection authenticated as (profile, then target, then the OS user).

### 6.11 DNS and the OUI table (M2-T4)

`hickory-resolver` 0.26 (MIT OR Apache-2.0, pure Rust), `default-features = false`, features `tokio` and `system-config`, in `nsn-backend-local` only. PTR and TXT need more than `getaddrinfo`, and `system-config` reads `/etc/resolv.conf` or the Windows registry, as the old app's resolver did. It is built on the first lookup (and again on the next if the configuration could not be read), behind the `Resolver` trait, and no test touches the network.

The OUI vendor table is a data file, not a crate: the IEEE Registration Authority's MA-L, MA-M and MA-S public listings, downloaded on 2026-12-01 and converted by `crates/nsn-backend-local/examples/oui_convert.rs` (no networking) to `data/oui.tsv`, 54,625 lines and 1.7 MB, embedded with `include_str!` and parsed once. Source URLs, date, SHA-256 sums and what is known of the terms are in `data/OUI-PROVENANCE.md`, as the common-password list's are (`docs/03` §2.4). Refused: `oui-data` (the same IEEE data repackaged by one maintainer) and Wireshark's `manuf` (GPL-2.0). The old app downloaded `oui.csv` at run time and fell back to `api.macvendors.com`; the table is bundled, there is no fallback, and a MAC the registry does not list says so.

Team Cymru's IP-to-ASN service is reached through the same resolver (TXT on `origin.asn.cymru.com`, `origin6.asn.cymru.com` and `AS<n>.asn.cymru.com`), so it adds no dependency and no external binary (the old app ran `whois`).


### 6.12 The application icon (owner, 2026-12-12)

The icon is the old app's (`netstacks-terminal/frontend/src-tauri/icons`), copied into `assets/icons`: `netstacks.icns`, `netstacks.ico`, a 512 px `netstacks.png`, the Windows resource script `netstacks.rc` and a Linux `netstacks-native.desktop` entry. GPUI has no API to set an application icon at run time, so each platform takes it from packaging:

- **macOS:** the app bundle's `Contents/Resources/netstacks.icns` with `CFBundleIconFile`. The Test build workflow packages it, and `terminal-dev.sh` runs the dev build from a minimal bundle under the target directory (the binary hard-linked in) so the Dock shows it.
- **Windows:** `embed-resource` 3.0.12 (MIT, a build dependency of the root package only; already in the lockfile through GPUI's Windows dependencies) compiles `netstacks.rc` into the executable from `build.rs`. On other targets it does nothing.
- **Linux:** an installer copies `netstacks-native.desktop` to `applications/` and `netstacks.png` to `icons/hicolor/512x512/apps/netstacks-native.png`; there is no installer yet.

### 6.13 Topology layout, the spike (M3-T10, 2026-12-13)

**Decision: `rust-sugiyama` 0.4.0 (MIT, 2025-09, `petgraph` 0.8), not `layout-rs`.** `docs/12` approved `layout-rs` conditional on a one-day spike on a 300-node fixture; the spike (a throwaway program outside the repository, release build, `torqlaptop`) measured both crates on the same graphs. Nodes were 80 by 60, edges directed, results compared for determinism by running twice.

| Case | `layout-rs` 0.1.3 | `rust-sugiyama` 0.4.0 |
|---|---|---|
| 300 nodes, 597 edges (2 cores, 30 distribution, 268 dual-homed access) | 0.90 to 0.97 s | 6 ms |
| 500 nodes, 997 edges (the same shape) | **4.6 to 5.0 s** | 14 ms |
| 300 nodes with 4 back edges and a 2-cycle | 1.3 s | 6 ms |
| 320 nodes, 10 trees of 30 plus 20 isolated | 0.26 s, no overlaps | 1 ms, components returned separately |
| ring of 12; one node; five nodes, no edges; duplicate and opposite edges | correct | correct |
| self-loop edge | accepted | **panics** (`!is_cyclic_directed`) |
| same input twice | identical | identical |
| debug build, 300 and 500 nodes | did not finish in 120 s | (not run) |

- **Positions without the SVG backend.** Both give coordinates. `layout-rs` needs a `RenderBackend` for `VisualGraph::do_it`, a six-method trait that can be a no-op, and the position is then `VisualGraph::pos(handle).center()`. `rust-sugiyama::from_vertices_and_edges` returns `(vertex, (x, y))` per connected component, with the component's size.
- **Why `layout-rs` loses.** T11 requires a 500-device fixture to lay out in under 2 s; `layout-rs` takes 5 s in release and is unusable in a debug build, which the tests run in. It is also the older crate (last release 2025-04, against 2025-09) and a Graphviz-dot clone whose label and record machinery we do not use.
- **What `rust-sugiyama` needs from us (T11).** Remove self-loops before the call (a link from a device to itself is not drawn). Place the returned components side by side from their own bounding boxes: the reported width is not the extent of the coordinates, and stacking by it overlapped components in the spike. The vertex spacing is in the layout's own units, so the vertex size passed in must include the label.
- **Deny.** `rust-sugiyama` adds `petgraph`, `fixedbitset`, `indexmap`, `hashbrown`, `equivalent`, `foldhash` and `log`; `cargo deny check licenses sources bans` passes on that graph with this repository's `deny.toml` (MIT, Apache-2.0, Zlib only). It is not a dependency of `nsn-topology` yet: layout is T11, and nothing here would call it.
- **Last resort not needed:** our own layered layout (about 300 lines) stays unwritten.

The other crate T10 adds is `quick-xml` 0.41 (MIT, already in the lockfile through GPUI), used by `nsn-topology` only to parse; the writer is ours so that newlines and tabs in attribute values are written as character references (a raw newline in an attribute is read back as a space).

## 7. Errors

Every crate exposes a `thiserror` enum. Crossing to the UI, errors implement `nsn_core::UserFacing`:

```rust
pub trait UserFacing {
    fn title(&self) -> &'static str;      // "Could not connect"
    fn detail(&self) -> String;           // what happened, with the scope ("core-rtr-01:22")
    fn acted(&self) -> Acted;             // Nothing | Partial | Done — did anything change?
    fn next(&self) -> Option<NextAction>; // Retry, OpenSettings(Page), TrustHostKey, SignIn(profile), UnlockVault
    fn code(&self) -> &'static str;       // stable, for logs and support: "ssh.auth.rejected"
}
```

Rules, matching the controller's UX spec §15: say what happened, the scope, whether anything acted, and the next safe action; never a stack trace; never a device secret. Controller errors arrive as `netstacks_contracts::http::ApiError` and are mapped by `code` (`SESSION_EXPIRED` → `SignIn`, `PERMISSION_DENIED` → hide and explain, `REVISION_CONFLICT` → reload and ask again, `RATE_LIMITED` → wait `retryAfterSeconds`). An unknown code is shown with its `correlationId` and `code`, never as a 500.

`ConnectError` covers invalid/unreachable targets, host-key unanswered/declined, authentication rejected, cancellation, a locked vault, an internal correlation id, and controller failures. `BackendError` covers not-found, invalid-input, unavailable, correlated operation failures, a locked vault, and controller failures. `OperationFailed` carries its actual `Acted` outcome; only `Acted::Nothing` offers retry, while `Partial` and `Done` require inspection instead of repeating a mutation. `ControllerError` has explicit variants for `AUTHENTICATION_REQUIRED`, `SESSION_EXPIRED`, `PERMISSION_DENIED`, `ORG_CONTEXT_CHANGED`, `REVISION_CONFLICT`, `RATE_LIMITED` (with `retry_after_seconds`), `DEPENDENCY_UNAVAILABLE`, `RESOURCE_NOT_FOUND`, `VALIDATION_FAILED` (field paths only), and `Unknown { code, correlation_id }`. Their native stable codes use dotted forms such as `ssh.auth.rejected`, `controller.session_expired`, and `backend.operation_failed`. `Unknown::code()` remains the stable `controller.unknown`; `detail()` carries the unrecognized controller code and correlation id. A rate-limited `NextAction::Retry` is acted on only after the displayed wait. For revision conflicts and stale resources, `Retry` explicitly means reload/re-fetch and ask again, never resubmit the stale request.

The old app's `Option<Option<T>>` field-clearing bug is designed out: updates are typed `Patch` structs with `Set(value) | Clear | Keep` per field.

## 8. State

**Application:** `VaultState::{NotCreated, Locked, Unlocked{since}}`. Locked hides every saved secret-bearing action and offers Unlock. The idle lock timer lives in the UI's workspace, because input is a UI fact: every window notes a key press or click in `nsn_ui::idle::LastInput`, and a 15 s timer locks the vault through `VaultSource::lock` once the Security setting's minutes (`vault.idle_lock_minutes`, default 15, `0` never) pass without input, once per idle spell (M1.5-T7).

**Controller profile:** `ProfileState::{SignedOut, SigningIn, SignedIn{session: SessionInfo, client_token_expires}, Expired{at}, Unreachable{since, last_ok}}`. The sidebar shows the state on the profile's header; tabs of an expired profile keep their scrollback and offer Sign in; cached catalogue data is shown read-only with its "as of" time.

**Tab:** `TabState::{Connecting{since}, Prompting(PromptKind), Connected, Reconnecting{attempt, at}, Closed{reason}}`. Prompts are host key, password or passphrase, keyboard-interactive, Guard hold, and "changed host key" (typed confirmation).

**Persistence and locations.** One directory per OS: Linux `$XDG_DATA_HOME/netstacks-native/`, macOS `~/Library/Application Support/NetStacks Native/`, Windows `%LOCALAPPDATA%\NetStacks Native\`. Inside: `store.db` (SQLite: catalogue, settings, host keys, clips, recordings index, vault envelopes), `store.db.incoming` (an imported or reset database waiting for the next start, M2-T15) and `store.db.bak-<YYYYmmdd-HHMMSS>` (the database the swap replaced), `recordings/`, `topologies/` (one `.drawio` file per topology and subfolders for folders, created 0700, M3-T10; the file is the source of truth and no topology data is in `store.db`), `logs/`, `profiles/<id>/cert.pem` (pinned controller certificates). Window layout is in `store.db` too: one `window_layouts` row, `last-session`, written as JSON by the UI (`nsn_ui::layout`) and replaced on every change and at quit. It holds, per window, the bounds (logical pixels, and whether it was maximized), the selected tab, and per tab its pane layout (`single`, `horizontal`, `vertical`, `two_plus_one`, `one_plus_two`), the focused pane and each pane's title, target (`local`, `saved` with the session id, or `ssh` with host, port, user and credential profile id) and zoom (whole pixels over the terminal font size, M1.5-T8; absent reads as 0). It holds no secret and no session content. Restoring opens each window at its saved bounds (a window whose corner is on no display is placed by the default) and each tab **disconnected** (`TabState::Closed`) with a Reconnect strip: nothing connects until the user chooses to, local shells included. A tab, pane or window that does not read back is dropped and the rest restored. Closing every tab clears the layout; closing the last window by its window keeps it, so the next start restores that window. The old app's two directories are read once by the importer.

## 9. Process model without IPC: updates and packaging

**Runtime.** `main` builds the multi-thread tokio runtime (workers = cores, at most 8), opens the store in the platform data directory (`DataDir::current().open_store()`), starts the rotating log in `logs/` (`nsn_log::init`, `docs/03` §3), builds the `Vault` over the OS keychain and the `LocalBackend`, wraps them in an `AppCore`, then hands control to the toolkit's event loop on the main thread through `nsn_ui::run(&core)`. The UI opens every tab through `BackendTabSource`, which runs `TerminalService::open` on the runtime and relays the handle's events to the tab; the tab shows the session's model through `TabEvent::Attached`. The workspace reads every setting once at start through the `SettingsModel` (M1.5-T7, §3) and opens the windows after it, so they open with the user's font, shortcuts and choices. Background tasks are tokio tasks; there is no second process ever. The single-instance behaviour (open a URL or file in the running app) uses a toolkit facility when it exists and is otherwise deferred to v2 (it needs a platform IPC primitive, which the v1 rules exclude).

**Packaging.** `cargo-packager` 0.11 (CrabNebula; macOS `.app` and DMG, Windows NSIS and WiX MSI, Linux `.deb` and AppImage) produces the bundles; signing happens in CI with the vendor tools, outside our crates: `codesign` and `notarytool` with a Developer ID (macOS), `signtool` or Azure Trusted Signing (Windows), GPG-signed apt repository (Linux `.deb`). An RPM and a Flatpak are v2 (cargo-packager does not emit them; Flatpak's sandbox needs portal work).

**Auto-update** (`nsn-update`). A signed manifest (`ed25519`, verified with `ed25519-dalek`; the old minisign key is retired) at a fixed HTTPS URL lists version, per-platform artefact URL, SHA-256 and size. Check 3 s after start and daily; show a banner, never interrupt a session. Download to the data directory, verify hash and signature, then: macOS swap the `.app` bundle beside the running one and relaunch; Windows run the signed installer in passive mode and relaunch; Linux `.deb` installs are notified only (the package manager updates), AppImage replaces its own file. No updater process stays behind. `self_update` was considered and rejected (GitHub-release oriented, no installer awareness); `velopack` requires a .NET packaging tool.

**Crash reporting.** None in v1 beyond the OS reporter and our rotating log with correlation ids; the log never contains secrets (`docs/03` §3).

## 10. Testing

Unit tests per crate. `nsn-term` against recorded device transcripts and vttest captures. `nsn-telnet` against negotiation transcripts. `nsn-ssh` against the controller's `netstacks-ssh-sim` where its licence allows, else an in-process russh server fixture. `nsn-backend-controller` consumer contract tests against `contracts/openapi.json` examples (T-03) run in both repositories' CI. UI: the toolkit's test harness for keyboard paths (modal focus, Enter never trusts), plus accessibility assertions on the accessibility tree where the toolkit exposes one. The screen-reader checks in `docs/02` §4 are repeated per release on real hardware.
