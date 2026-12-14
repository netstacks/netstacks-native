//! The settings framework and window (`docs/10` M1.5-T7): the model's
//! writes and events, every declared setting shown in its section, search,
//! resets, shortcut rebinding with conflicts and its effect on the menus and
//! the palette, the trusted hosts, the master password, the idle lock, the
//! per-skin row layout and the shared `TextArea`. Everything is a fake: no
//! threads, PTYs, sockets or files.

#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{
    AppContext as _, ClipboardItem, Entity, KeyUpEvent, Keystroke, Modifiers, TestAppContext,
    VisualTestContext, WindowOptions,
};
use nsn_backend::{
    DeviceKeyAvailability, EnrichRequest, HighlightRule, HighlightRuleDraft, Snippet, SnippetDraft,
    SourceAnswer, TunnelEvent, TunnelSnapshot, VaultFailure, VaultFailureKind, VaultState,
};
use nsn_core::{
    Acted, CredentialKind, CredentialProfile, HostKeyEndpoint, HostKeyFingerprint, HostKeyRecord,
    HostKeySource as TrustSource, LogFile, LogRequest, Secret, SessionId, SessionLog, Tunnel,
};
use nsn_ui::data_source::{DataCall, FakeDataSource};
use nsn_ui::dialogs::MappedKeyDialog;
use nsn_ui::enrichment_source::EnrichmentSource;
use nsn_ui::highlights_source::HighlightsSource;
use nsn_ui::host_key_source::HostKeySource;
use nsn_ui::inbox::EventSender;
use nsn_ui::palette;
use nsn_ui::recordings_source::{PlaybackData, RecordingSource};
use nsn_ui::session_logs_source::SessionLogSource;
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceFailure,
    SourceReply,
};
use nsn_ui::settings::{
    CLEAR_CONFIRMATION, Registry, Section, SettingsChanged, SettingsModel, SettingsServices,
    SettingsWindow, SettingsWindowEvent, Value, WIPE_CONFIRMATION, chord_key, keys,
};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::shell::{TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, UserShortcuts, install_chrome};
use nsn_ui::snippets_source::SnippetsSource;
use nsn_ui::tokens::{RowLayout, Skin, Theme, tokens};
use nsn_ui::tunnels_source::TunnelsSource;
use nsn_ui::vault_source::{VaultInfo, VaultReply, VaultSource};
use nsn_ui::widgets::{TextArea, TextAreaEvent};
use nsn_ui::workspace::{Services, Workspace};
use nsn_ui::workspace_source::FakeWorkspaceSource;
use tokio::sync::oneshot;

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

fn answered<T, E>(value: Result<T, E>) -> oneshot::Receiver<Result<T, E>> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

fn flush(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, app| {
            window.simulate_next_frame(app);
            window.draw(app).clear(app);
        });
    }
    cx.run_until_parked();
}

fn press(keys: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    if let Some(last) = keys.split_whitespace().last() {
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(last).expect("a keystroke"),
        });
    }
    flush(cx);
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    flush(cx);
}

// ----- fakes ---------------------------------------------------------------

/// A settings table held in memory that announces every write, as the backend does.
#[derive(Default)]
struct FakeSettings {
    rows: RefCell<Vec<(String, String)>>,
    watchers: RefCell<Vec<EventSender<Vec<String>>>>,
}

impl FakeSettings {
    fn with(rows: &[(&str, &str)]) -> Rc<Self> {
        let settings = Self::default();
        *settings.rows.borrow_mut() = rows
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        Rc::new(settings)
    }

    fn get(&self, key: &str) -> Option<String> {
        self.rows
            .borrow()
            .iter()
            .find(|(stored, _)| stored == key)
            .map(|(_, value)| value.clone())
    }

    fn announce(&self, keys: &[String]) {
        for watcher in self.watchers.borrow().iter() {
            watcher.send(keys.to_vec());
        }
    }
}

impl SettingsSource for FakeSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        answered(Ok(self
            .rows
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect()))
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        {
            let mut rows = self.rows.borrow_mut();
            rows.retain(|(stored, _)| stored != key);
            rows.push((key.to_owned(), value.to_owned()));
        }
        self.announce(&[key.to_owned()]);
        answered(Ok(()))
    }

    fn reset(&self, keys: Vec<String>) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .retain(|(stored, _)| !keys.contains(stored));
        self.announce(&keys);
        answered(Ok(()))
    }

    fn watch(&self, changes: EventSender<Vec<String>>) {
        self.watchers.borrow_mut().push(changes);
    }
}

/// A trust store held in memory.
#[derive(Default)]
struct FakeTrust {
    keys: RefCell<Vec<HostKeyRecord>>,
}

fn host_key(host: &str, body: &str) -> HostKeyRecord {
    HostKeyRecord {
        endpoint_host: host.to_owned(),
        endpoint_port: 22,
        key_type: "ssh-ed25519".to_owned(),
        public_key: body.as_bytes().to_vec(),
        fingerprint_sha256: HostKeyFingerprint::new(format!("SHA256:{body}")),
        first_seen: 1_764_460_800,
        last_seen: 1_764_460_800,
        source: TrustSource::FirstUse,
    }
}

impl HostKeySource for FakeTrust {
    fn trusted(&self, endpoint: &HostKeyEndpoint) -> SourceReply<Vec<HostKeyRecord>> {
        answered(Ok(self
            .keys
            .borrow()
            .iter()
            .filter(|key| key.endpoint_host == endpoint.host())
            .cloned()
            .collect()))
    }

    fn unpin(&self, key: &HostKeyRecord) -> SourceReply<()> {
        self.keys.borrow_mut().retain(|stored| stored != key);
        answered(Ok(()))
    }

    fn all(&self) -> SourceReply<Vec<HostKeyRecord>> {
        answered(Ok(self.keys.borrow().clone()))
    }

    fn clear(&self) -> SourceReply<()> {
        self.keys.borrow_mut().clear();
        answered(Ok(()))
    }
}

/// A vault that checks the current password and records the changes and locks.
struct FakeVault {
    master: RefCell<String>,
    unlocked: Cell<bool>,
    locks: Cell<usize>,
    wipes: Cell<usize>,
}

impl FakeVault {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            master: RefCell::new("correct horse battery".to_owned()),
            unlocked: Cell::new(true),
            locks: Cell::new(0),
            wipes: Cell::new(0),
        })
    }
}

fn vault_failure(kind: VaultFailureKind, detail: &str) -> VaultFailure {
    VaultFailure {
        kind,
        title: "Vault",
        detail: detail.to_owned(),
        code: "vault.test",
        acted: Acted::Nothing,
        next: None,
    }
}

impl VaultSource for FakeVault {
    fn info(&self) -> VaultReply<VaultInfo> {
        answered(Ok(VaultInfo {
            state: VaultState {
                exists: self.wipes.get() == 0,
                unlocked: self.unlocked.get(),
                device_key_enabled: false,
            },
            device_key: DeviceKeyAvailability::Available,
        }))
    }

    fn create(
        &self,
        _password: Secret<String>,
        _remember: bool,
    ) -> VaultReply<Option<VaultFailure>> {
        answered(Ok(None))
    }

    fn unlock(
        &self,
        _password: Secret<String>,
        _remember: bool,
    ) -> VaultReply<Option<VaultFailure>> {
        self.unlocked.set(true);
        answered(Ok(None))
    }

    fn change_password(&self, current: Secret<String>, new: Secret<String>) -> VaultReply<()> {
        if current.expose_secret() != &*self.master.borrow() {
            return answered(Err(vault_failure(
                VaultFailureKind::PasswordWrong,
                "That is not the master password.",
            )));
        }
        new.expose_secret()
            .clone_into(&mut self.master.borrow_mut());
        answered(Ok(()))
    }

    fn set_remember(&self, _remember: bool) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn lock(&self) -> VaultReply<()> {
        self.locks.set(self.locks.get() + 1);
        self.unlocked.set(false);
        answered(Ok(()))
    }

    fn wipe(&self) -> VaultReply<()> {
        self.wipes.set(self.wipes.get() + 1);
        self.unlocked.set(false);
        answered(Ok(()))
    }

    fn watch(&self, _changes: EventSender<()>) {}
}

/// A catalogue with one credential profile.
#[derive(Default)]
struct FakeCatalog;

impl SessionsSource for FakeCatalog {
    fn load(&self) -> SourceReply<CatalogData> {
        answered(Ok(CatalogData {
            snapshot: nsn_backend::SessionCatalogSnapshot::default(),
            profiles: vec![CredentialProfile {
                id: "p1".to_owned(),
                name: "Lab admin".to_owned(),
                kind: CredentialKind::Password,
                username: Some("admin".to_owned()),
                vault_record_id: Some("r1".to_owned()),
                snmp_version: None,
                snmp_community_record_id: None,
                auto_commands: None,
                jump_host_id: None,
                jump_session_id: None,
                certificate_public_key: None,
                settings: nsn_core::ProfileSettings::default(),
                created_at: 0,
                updated_at: 0,
            }],
        }))
    }

    fn save_session(&self, _id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        answered(Ok("saved".to_owned()))
    }

    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn rename(&self, _node: nsn_core::TreeNode, _name: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn arrange(&self, _placements: Vec<nsn_core::Placement>) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn remove_recent(&self, _key: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn duplicate_session(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_session(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_folder(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_profile(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }
}

/// An enrichment source that never answers: the page is listed because it exists.
struct FakeEnrichment;

impl EnrichmentSource for FakeEnrichment {
    fn lookup(
        &self,
        _request: EnrichRequest,
    ) -> tokio::sync::mpsc::UnboundedReceiver<SourceAnswer> {
        tokio::sync::mpsc::unbounded_channel().1
    }
}

/// Snippets held in memory.
#[derive(Default)]
struct FakeSnippets;

impl SnippetsSource for FakeSnippets {
    fn list(&self) -> SourceReply<Vec<Snippet>> {
        answered(Ok(vec![Snippet {
            id: "n1".to_owned(),
            name: "Version".to_owned(),
            body: "show version".to_owned(),
            folder: None,
            host_filter: None,
        }]))
    }

    fn save(&self, _id: Option<&str>, _draft: SnippetDraft) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }
}

/// Recordings held in memory: renames and deletes change them.
#[derive(Default)]
struct FakeRecordings {
    rows: RefCell<Vec<nsn_core::Recording>>,
}

impl FakeRecordings {
    fn sample() -> Self {
        let row = |id: &str, name: &str, started_at| nsn_core::Recording {
            id: id.to_owned(),
            name: name.to_owned(),
            session_id: None,
            path: format!("/recordings/{id}.cast"),
            started_at,
            ended_at: Some(started_at + 75),
            size_bytes: 4_300,
            duration_ms: 75_000,
            columns: 80,
            rows: 24,
        };
        Self {
            rows: RefCell::new(vec![
                row("r1", "core-rtr-01", 1_765_000_000),
                row("r2", "edge-fw", 1_764_000_000),
            ]),
        }
    }

    fn names(&self) -> Vec<String> {
        self.rows
            .borrow()
            .iter()
            .map(|row| row.name.clone())
            .collect()
    }
}

impl RecordingSource for FakeRecordings {
    fn list(&self) -> SourceReply<Vec<nsn_core::Recording>> {
        answered(Ok(self.rows.borrow().clone()))
    }

    fn playback(&self, _id: &str) -> SourceReply<PlaybackData> {
        answered(Err(SourceFailure::other("not played here")))
    }

    fn start(
        &self,
        _session: &nsn_core::SessionId,
        _name: String,
        _columns: u16,
        _rows: u16,
    ) -> SourceReply<nsn_core::Recording> {
        answered(Err(SourceFailure::other("no session here")))
    }

    fn stop(&self, _session: &nsn_core::SessionId) -> SourceReply<Option<nsn_core::Recording>> {
        answered(Ok(None))
    }

    fn rename(&self, id: &str, name: &str) -> SourceReply<()> {
        for row in self.rows.borrow_mut().iter_mut().filter(|row| row.id == id) {
            name.clone_into(&mut row.name);
        }
        answered(Ok(()))
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        self.rows.borrow_mut().retain(|row| row.id != id);
        answered(Ok(()))
    }

    fn export(&self, _id: &str, _destination: &std::path::Path) -> SourceReply<()> {
        answered(Ok(()))
    }
}

/// Paste presets held in memory: the built-ins and one of the user's own.
struct FakePastePresets {
    rows: RefCell<Vec<nsn_core::PastePreset>>,
    restored: Cell<u32>,
}

fn preset_row(id: &str, name: &str, steps: &[&str], built_in: bool) -> nsn_core::PastePreset {
    let own = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
    nsn_core::PastePreset {
        id: id.to_owned(),
        name: name.to_owned(),
        steps: own(steps),
        built_in,
    }
}

impl FakePastePresets {
    fn sample() -> Self {
        Self {
            rows: RefCell::new(vec![
                preset_row(
                    "ios-clean",
                    "IOS clean paste",
                    &["normalize-lf", "strip-trailing-ws"],
                    true,
                ),
                preset_row("raw", "Raw", &[], true),
                preset_row("mine", "Mine", &["dedent"], false),
            ]),
            restored: Cell::new(0),
        }
    }
}

impl nsn_ui::paste_presets_source::PastePresetsSource for FakePastePresets {
    fn list(&self) -> SourceReply<Vec<nsn_core::PastePreset>> {
        answered(Ok(self.rows.borrow().clone()))
    }

    fn save(&self, id: Option<&str>, draft: nsn_backend::PastePresetDraft) -> SourceReply<()> {
        let mut rows = self.rows.borrow_mut();
        match rows.iter_mut().find(|row| Some(row.id.as_str()) == id) {
            Some(row) => {
                row.name = draft.name;
                row.steps = draft.steps;
            }
            None => rows.push(nsn_core::PastePreset {
                id: "new".to_owned(),
                name: draft.name,
                steps: draft.steps,
                built_in: false,
            }),
        }
        answered(Ok(()))
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .retain(|row| row.id != id || row.built_in);
        answered(Ok(()))
    }

    fn restore_built_ins(&self) -> SourceReply<()> {
        self.restored.set(self.restored.get() + 1);
        answered(Ok(()))
    }
}

/// A clipboard history held in memory: two unpinned clips and a pinned one.
struct FakeClipHistory {
    entries: RefCell<Vec<nsn_backend::ClipEntry>>,
}

impl FakeClipHistory {
    fn sample() -> Self {
        let clip = |id: &str, pinned: bool| nsn_backend::ClipEntry {
            id: id.to_owned(),
            content: format!("text {id}"),
            origin: nsn_backend::ClipOrigin::Selection,
            tab: "core-rtr".to_owned(),
            copied_at: 1,
            pinned,
        };
        Self {
            entries: RefCell::new(vec![clip("a", false), clip("b", true), clip("c", false)]),
        }
    }
}

impl nsn_ui::clip_source::ClipSource for FakeClipHistory {
    fn record(&self, _copy: nsn_backend::ClipCopy) {}

    fn list(&self) -> nsn_ui::clip_source::ClipReply<Vec<nsn_backend::ClipEntry>> {
        answered(Ok(self.entries.borrow().clone()))
    }

    fn set_pinned(&self, _id: &str, _pinned: bool) -> nsn_ui::clip_source::ClipReply<()> {
        answered(Ok(()))
    }

    fn delete(&self, _id: &str) -> nsn_ui::clip_source::ClipReply<()> {
        answered(Ok(()))
    }

    fn clear_unpinned(&self) -> nsn_ui::clip_source::ClipReply<usize> {
        let mut entries = self.entries.borrow_mut();
        let before = entries.len();
        entries.retain(|entry| entry.pinned);
        answered(Ok(before - entries.len()))
    }
}

/// Mapped keys held in memory, with the one secret command revealed as `hunter2`.
#[derive(Default)]
struct FakeMappedKeys {
    rows: RefCell<Vec<nsn_core::MappedKey>>,
    saved: RefCell<Vec<(String, String, String)>>,
}

impl FakeMappedKeys {
    fn sample() -> Self {
        let key =
            |id: &str, chord: &str, description: &str, command: Option<&str>| nsn_core::MappedKey {
                id: id.to_owned(),
                chord: chord.to_owned(),
                description: description.to_owned(),
                command: command.map(str::to_owned),
                cleared: false,
            };
        Self {
            rows: RefCell::new(vec![
                key("a", "ctrl-alt-1", "Version", Some("show version")),
                key("b", "ctrl-alt-2", "Enable", None),
            ]),
            saved: RefCell::default(),
        }
    }
}

impl nsn_ui::mapped_keys_source::MappedKeysSource for FakeMappedKeys {
    fn list(&self) -> SourceReply<Vec<nsn_core::MappedKey>> {
        answered(Ok(self.rows.borrow().clone()))
    }

    fn save(&self, id: Option<&str>, draft: nsn_backend::MappedKeyDraft) -> SourceReply<()> {
        let kind = match &draft.command {
            nsn_backend::MappedCommand::Plain(text) => format!("plain {text}"),
            nsn_backend::MappedCommand::Secret(text) => {
                format!("secret {}", text.expose_secret())
            }
            nsn_backend::MappedCommand::KeepSecret => "keep".to_owned(),
        };
        self.saved
            .borrow_mut()
            .push((draft.chord.clone(), draft.description.clone(), kind));
        let mut rows = self.rows.borrow_mut();
        let command = match draft.command {
            nsn_backend::MappedCommand::Plain(text) => Some(text),
            _ => None,
        };
        let key = nsn_core::MappedKey {
            id: id.unwrap_or("new").to_owned(),
            chord: draft.chord,
            description: draft.description,
            command,
            cleared: false,
        };
        match rows.iter_mut().find(|row| Some(row.id.as_str()) == id) {
            Some(row) => *row = key,
            None => rows.push(key),
        }
        answered(Ok(()))
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        self.rows.borrow_mut().retain(|row| row.id != id);
        answered(Ok(()))
    }

    fn can_reveal(&self) -> bool {
        true
    }

    fn reveal(&self, _id: &str) -> SourceReply<nsn_core::Secret<String>> {
        answered(Ok(nsn_core::Secret::new("hunter2".to_owned())))
    }
}

/// Session logs held in memory: deletes change them (`docs/11` M2-T11).
#[derive(Default)]
struct FakeSessionLogs {
    rows: RefCell<Vec<LogFile>>,
}

impl FakeSessionLogs {
    fn sample() -> Self {
        let row = |name: &str, modified_at| LogFile {
            name: name.to_owned(),
            path: format!("/session-logs/{name}"),
            size_bytes: 18_400,
            modified_at,
        };
        Self {
            rows: RefCell::new(vec![
                row("core-rtr-01-20251206-093000.log", 1_765_000_000),
                row("edge-fw-20251205-141500.ansi.log", 1_764_900_000),
            ]),
        }
    }

    fn names(&self) -> Vec<String> {
        self.rows
            .borrow()
            .iter()
            .map(|row| row.name.clone())
            .collect()
    }
}

impl SessionLogSource for FakeSessionLogs {
    fn files(&self, _directory: Option<&str>) -> SourceReply<Vec<LogFile>> {
        answered(Ok(self.rows.borrow().clone()))
    }

    fn start(&self, _session: &SessionId, _request: LogRequest) -> SourceReply<SessionLog> {
        answered(Err(SourceFailure::other("no session here")))
    }

    fn stop(&self, _session: &SessionId) -> SourceReply<Option<SessionLog>> {
        answered(Ok(None))
    }

    fn delete(&self, _directory: Option<&str>, name: &str) -> SourceReply<()> {
        self.rows.borrow_mut().retain(|row| row.name != name);
        answered(Ok(()))
    }

    fn export(
        &self,
        _directory: Option<&str>,
        _name: &str,
        _destination: &std::path::Path,
    ) -> SourceReply<()> {
        answered(Ok(()))
    }
}

/// Highlight rules: none kept.
#[derive(Default)]
struct FakeHighlights;

impl HighlightsSource for FakeHighlights {
    fn list(&self) -> SourceReply<Vec<HighlightRule>> {
        answered(Ok(Vec::new()))
    }

    fn save(&self, _id: Option<&str>, _draft: HighlightRuleDraft) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn import(&self, drafts: Vec<HighlightRuleDraft>) -> SourceReply<usize> {
        answered(Ok(drafts.len()))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }
}

/// Tunnels: none configured.
#[derive(Default)]
struct FakeTunnels;

impl TunnelsSource for FakeTunnels {
    fn list(&self) -> SourceReply<Vec<TunnelSnapshot>> {
        answered(Ok(Vec::new()))
    }

    fn list_for_session(&self, _session_id: &str) -> SourceReply<Vec<Tunnel>> {
        answered(Ok(Vec::new()))
    }

    fn save(&self, tunnel: Tunnel) -> SourceReply<Tunnel> {
        answered(Ok(tunnel))
    }

    fn replace_session_forwards(
        &self,
        _session_id: &str,
        forwards: Vec<Tunnel>,
    ) -> SourceReply<Vec<Tunnel>> {
        answered(Ok(forwards))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn start(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn stop(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn reconnect(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn start_auto_tunnels(&self) {}

    fn watch(&self, _events: EventSender<TunnelEvent>) {}
}

/// Tabs that open with nothing behind them.
#[derive(Default)]
struct FakeTabs {
    opened: RefCell<Vec<mpsc::Receiver<TabCommand>>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        _request: TabRequest,
        _events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.opened.borrow_mut().push(commands);
        Ok(input)
    }
}

// ----- harness ---------------------------------------------------------------

struct Harness {
    view: Entity<SettingsWindow>,
    model: Entity<SettingsModel>,
    settings: Rc<FakeSettings>,
    trust: Rc<FakeTrust>,
    recordings: Rc<FakeRecordings>,
    session_logs: Rc<FakeSessionLogs>,
    mapped_keys: Rc<FakeMappedKeys>,
    presets: Rc<FakePastePresets>,
    clips: Rc<FakeClipHistory>,
    vault: Rc<FakeVault>,
    workspace: Rc<FakeWorkspaceSource>,
    data: Rc<FakeDataSource>,
}

fn app_actions(skin: Skin) -> ActionSet {
    ActionSet::local_shell(skin, false)
        .with_windows()
        .with_settings()
        .with_sessions()
        .with_snippets()
        .with_vault()
}

fn harness<'a>(
    skin: Skin,
    rows: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> (Harness, &'a mut VisualTestContext) {
    harness_with(skin, rows, true, cx)
}

/// The harness, with the clipboard history and paste presets served or not.
fn harness_with<'a>(
    skin: Skin,
    rows: &[(&str, &str)],
    clipboard_served: bool,
    cx: &'a mut TestAppContext,
) -> (Harness, &'a mut VisualTestContext) {
    harness_full(skin, rows, clipboard_served, true, cx)
}

/// The harness, with the clipboard history, paste presets and the session
/// files served or not.
fn harness_full<'a>(
    skin: Skin,
    rows: &[(&str, &str)],
    clipboard_served: bool,
    files_served: bool,
    cx: &'a mut TestAppContext,
) -> (Harness, &'a mut VisualTestContext) {
    let settings = FakeSettings::with(rows);
    let trust = Rc::new(FakeTrust::default());
    trust
        .keys
        .borrow_mut()
        .extend([host_key("10.0.0.1", "AAA"), host_key("10.0.0.2", "BBB")]);
    let vault = FakeVault::new();
    let workspace = Rc::new(FakeWorkspaceSource::new());
    let data = Rc::new(FakeDataSource::new("/data/netstacks/store.db"));
    let recordings = Rc::new(FakeRecordings::sample());
    let session_logs = Rc::new(FakeSessionLogs::sample());
    let mapped_keys = Rc::new(FakeMappedKeys::sample());
    let presets = Rc::new(FakePastePresets::sample());
    let clips = Rc::new(FakeClipHistory::sample());
    let actions = app_actions(skin);
    let source: Rc<dyn SettingsSource> = settings.clone();
    let model = cx.update(|app| {
        install_chrome(app, skin, &actions).expect("chrome installs");
        let registry = Registry::new(skin, &actions);
        app.new(|cx| SettingsModel::new(Rc::new(registry), Some(source), cx))
    });
    let services = SettingsServices {
        sessions: Some(Rc::new(FakeCatalog)),
        host_keys: Some(trust.clone()),
        snippets: Some(Rc::new(FakeSnippets)),
        highlights: Some(Rc::new(FakeHighlights)),
        vault: Some(vault.clone()),
        enrichment: Some(Rc::new(FakeEnrichment)),
        tunnels: Some(Rc::new(FakeTunnels)),
        recordings: Some(recordings.clone()),
        session_logs: Some(session_logs.clone()),
        mapped_keys: Some(mapped_keys.clone()),
        paste_presets: clipboard_served.then(|| presets.clone() as Rc<_>),
        clips: clipboard_served.then(|| clips.clone() as Rc<_>),
        workspace: Some(workspace.clone()),
        data: files_served.then(|| data.clone() as Rc<_>),
        ai: None,
    };
    let window_model = model.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        SettingsWindow::new(
            skin,
            tokens(skin, Theme::dark()),
            window_model,
            actions,
            services,
            window,
            cx,
        )
    });
    cx.update(|window, _| window.activate_window());
    flush(cx);
    (
        Harness {
            view,
            model,
            settings,
            trust,
            recordings,
            session_logs,
            mapped_keys,
            presets,
            clips,
            vault,
            workspace,
            data,
        },
        cx,
    )
}

impl Harness {
    fn select(&self, section: Section, cx: &mut VisualTestContext) {
        self.view
            .update_in(cx, |view, window, cx| view.select(section, window, cx));
        flush(cx);
    }

    fn value(&self, key: &str, cx: &mut VisualTestContext) -> Option<Value> {
        self.model
            .read_with(cx, |model, _| model.settings().get(key))
    }
}

// ----- the model -------------------------------------------------------------

#[gpui::test]
fn a_write_is_stored_announced_and_refused_when_its_declaration_does_not_accept_it(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::MacOs, &[(keys::FONT_SIZE, "nine")], cx);
    assert_eq!(
        h.value(keys::FONT_SIZE, cx),
        Some(Value::Int(14)),
        "an unreadable stored value reads as the default"
    );
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&events);
    cx.update(|_, app| {
        app.subscribe(&h.model, move |_model, event: &SettingsChanged, _cx| {
            recorded.borrow_mut().push(event.keys.clone());
        })
        .detach();
    });
    h.model.update(cx, |model, cx| {
        model
            .set(keys::FONT_SIZE, &Value::Int(17), cx)
            .expect("17 is a size");
        assert!(model.set(keys::FONT_SIZE, &Value::Int(99), cx).is_err());
        assert!(model.set("no.such.key", &Value::Bool(true), cx).is_err());
    });
    flush(cx);
    assert_eq!(h.settings.get(keys::FONT_SIZE).as_deref(), Some("17"));
    assert_eq!(h.value(keys::FONT_SIZE, cx), Some(Value::Int(17)));
    assert_eq!(
        events
            .borrow()
            .first()
            .map(|keys| keys.iter().cloned().collect::<Vec<_>>()),
        Some(vec![keys::FONT_SIZE.to_owned()])
    );
    // A write by anything else arrives through the watch.
    h.settings.set(keys::BELL, "none");
    flush(cx);
    assert_eq!(
        h.value(keys::BELL, cx),
        Some(Value::Text("none".to_owned()))
    );
}

// ----- the window ------------------------------------------------------------

#[gpui::test]
fn every_declared_setting_is_shown_in_its_one_section(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, &[], cx);
    let registry = Registry::new(Skin::Windows11, &app_actions(Skin::Windows11));
    let sections = h.view.read_with(cx, |view, _| view.sections());
    // The AI pages need the provider settings, which `ai_settings.rs` serves.
    let expected: Vec<Section> = Section::ALL
        .into_iter()
        .filter(|section| !matches!(section, Section::AiProviders | Section::AiSecurity))
        .collect();
    assert_eq!(sections, expected, "every source is there");
    for section in sections {
        h.select(section, cx);
        for setting in registry.section(section) {
            let selector: &'static str =
                Box::leak(format!("form-field: {}", setting.label).into_boxed_str());
            // The page scrolls; a row drawn below the fold is still laid out.
            assert!(
                cx.debug_bounds(selector).is_some(),
                "{} is shown on {section:?}",
                setting.key
            );
        }
    }
}

#[gpui::test]
fn search_finds_settings_across_sections_and_leads_to_them(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    let search = h.view.read_with(cx, |view, _| view.search_field());
    search.update(cx, |field, cx| field.set_text("copy", cx));
    flush(cx);
    assert!(cx.debug_bounds("form-field: Copy on select").is_some());
    assert!(
        cx.debug_bounds("form-field: All Terminal settings")
            .is_some()
    );
    assert!(
        cx.debug_bounds("form-field: All Clipboard settings")
            .is_some()
    );
    assert!(
        cx.debug_bounds("form-field: Restore windows at start")
            .is_none()
    );
    click("button: Show", cx);
    assert!(
        search.read_with(cx, |field, _| field.text().is_empty()),
        "choosing a section leaves the search"
    );
    assert_ne!(
        h.view.read_with(cx, |view, _| view.section()),
        Section::General
    );
}

#[gpui::test]
fn a_setting_resets_alone_and_a_section_resets_after_a_confirmation(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::MacOs,
        &[
            (keys::FONT_SIZE, "18"),
            (keys::CURSOR_BLINK, "true"),
            (keys::RESTORE_WINDOWS, "false"),
        ],
        cx,
    );
    h.select(Section::Terminal, cx);
    assert!(
        cx.debug_bounds("button: Reset Cursor shape to default")
            .is_none(),
        "a setting at its default has no reset"
    );
    click("button: Reset Font size to default", cx);
    assert_eq!(h.value(keys::FONT_SIZE, cx), Some(Value::Int(14)));
    assert_eq!(h.settings.get(keys::FONT_SIZE), None, "the row is gone");
    assert_eq!(h.value(keys::CURSOR_BLINK, cx), Some(Value::Bool(true)));

    click("button: Reset…", cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("asked first");
    alert.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(h.value(keys::CURSOR_BLINK, cx), Some(Value::Bool(false)));
    assert_eq!(
        h.value(keys::RESTORE_WINDOWS, cx),
        Some(Value::Bool(false)),
        "another section keeps its values"
    );
}

#[gpui::test]
fn a_toggle_and_a_number_write_through_the_model(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, &[], cx);
    h.select(Section::Terminal, cx);
    click("toggle: Copy on select", cx);
    assert_eq!(
        h.settings.get(keys::COPY_ON_SELECT).as_deref(),
        Some("true")
    );
    assert!(
        cx.debug_bounds("button: Reset Copy on select to default")
            .is_some(),
        "a changed setting offers its reset"
    );
    // The scrollback field refuses a number out of range and keeps the value.
    click("text-field: Scrollback lines", cx);
    press("ctrl-a", cx);
    cx.simulate_input("200000");
    press("enter", cx);
    assert_eq!(h.value(keys::SCROLLBACK, cx), Some(Value::Int(10_000)));
    assert_eq!(h.settings.get(keys::SCROLLBACK), None);
    press("ctrl-a", cx);
    cx.simulate_input("5000");
    press("enter", cx);
    assert_eq!(h.value(keys::SCROLLBACK, cx), Some(Value::Int(5000)));
    assert_eq!(h.settings.get(keys::SCROLLBACK).as_deref(), Some("5000"));
}

// ----- the keyboard ------------------------------------------------------------

#[gpui::test]
fn a_recorded_shortcut_is_kept_and_one_in_use_is_refused_with_a_warning(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, &[], cx);
    h.select(Section::Keyboard, cx);
    h.view.update_in(cx, |view, window, cx| {
        view.start_recording(ChromeAction::NewTab, window, cx);
    });
    flush(cx);
    assert_eq!(
        h.view.read_with(cx, |view, _| view.recording()),
        Some(ChromeAction::NewTab)
    );
    // Close Tab has Command-W already.
    press("cmd-w", cx);
    let note = h
        .view
        .read_with(cx, |view, _| {
            view.chord_note(ChromeAction::NewTab).map(str::to_owned)
        })
        .expect("a warning");
    assert!(note.contains("Close Tab"), "{note}");
    let key = chord_key(ChromeAction::NewTab, Skin::MacOs).expect("a key");
    assert_eq!(h.settings.get(&key), None, "nothing was stored");
    // A key without a modifier is not a shortcut; recording goes on.
    h.view.update_in(cx, |view, window, cx| {
        view.start_recording(ChromeAction::NewTab, window, cx);
    });
    press("y", cx);
    assert_eq!(
        h.view.read_with(cx, |view, _| view.recording()),
        Some(ChromeAction::NewTab)
    );
    press("cmd-shift-y", cx);
    assert_eq!(h.settings.get(&key).as_deref(), Some("shift-cmd-y"));
    assert_eq!(h.view.read_with(cx, |view, _| view.recording()), None);
    // Backspace takes the shortcut away; Escape keeps what is there.
    h.view.update_in(cx, |view, window, cx| {
        view.start_recording(ChromeAction::NewTab, window, cx);
    });
    press("escape", cx);
    assert_eq!(h.settings.get(&key).as_deref(), Some("shift-cmd-y"));
    h.view.update_in(cx, |view, window, cx| {
        view.start_recording(ChromeAction::NewTab, window, cx);
    });
    press("backspace", cx);
    assert_eq!(h.settings.get(&key).as_deref(), Some(""));
    let shortcuts = h
        .model
        .read_with(cx, |model, _| model.settings().shortcuts());
    assert_eq!(shortcuts.chord(ChromeAction::NewTab, Skin::MacOs), None);
}

#[gpui::test]
fn a_rebound_shortcut_reaches_the_key_bindings_the_menus_and_the_palette(cx: &mut TestAppContext) {
    let skin = Skin::MacOs;
    let settings = FakeSettings::with(&[]);
    let actions = ActionSet::local_shell(skin, false)
        .with_windows()
        .with_settings();
    cx.update(|app| install_chrome(app, skin, &actions).expect("chrome installs"));
    let tabs = Rc::new(FakeTabs::default());
    let workspace = Workspace::new(
        skin,
        tokens(skin, Theme::dark()),
        actions,
        Services {
            tabs,
            clips: None,
            snippets: None,
            highlights: None,
            vault: None,
            sessions: None,
            host_keys: None,
            layouts: None,
            settings: Some(settings.clone()),
            enrichment: None,
            tunnels: None,
            files: None,
            recordings: None,
            session_logs: None,
            mapped_keys: None,
            paste_presets: None,
            workspace: None,
            data: None,
            bulk: None,
            serial: None,
            topology: None,
            ai: None,
        },
        |_| WindowOptions::default(),
    );
    cx.update(|app| workspace.start(app));
    cx.run_until_parked();
    let shell = workspace.windows()[0];
    cx.update(|app| workspace.show_settings(app));
    cx.run_until_parked();
    let handle = workspace.settings_window().expect("the settings window");
    let window = &mut VisualTestContext::from_window(handle.into(), cx);
    flush(window);
    handle
        .update(window, |view, window, cx| {
            view.select(Section::Keyboard, window, cx);
            view.start_recording(ChromeAction::NewTab, window, cx);
        })
        .expect("the settings window");
    flush(window);
    press("cmd-shift-y", window);
    let global = window.update(|_, app| app.try_global::<UserShortcuts>().cloned());
    let chord = global
        .expect("the user's shortcuts are installed")
        .chord(ChromeAction::NewTab, skin)
        .expect("a chord");
    assert_eq!(chord.gpui, "shift-cmd-y");
    let shell_cx = &mut VisualTestContext::from_window(shell.into(), cx);
    flush(shell_cx);
    let state = shell
        .update(shell_cx, |shell, window, cx| shell.menu_state(window, cx))
        .expect("the shell");
    assert_eq!(
        state
            .chord(ChromeAction::NewTab, skin)
            .map(|chord| chord.gpui),
        Some("shift-cmd-y"),
        "the menus show the new chord"
    );
    let palette_chord = palette::commands(&state, skin)
        .into_iter()
        .find(|item| item.label.as_ref() == ChromeAction::NewTab.menu_label().as_ref())
        .and_then(|item| item.chord);
    assert_eq!(palette_chord, Some(chord.display));
    // The chord runs the command in the shell window.
    let before = shell
        .update(shell_cx, |shell, _, cx| {
            shell.tab_strip().read(cx).tabs().len()
        })
        .expect("the shell");
    press("cmd-shift-y", shell_cx);
    let after = shell
        .update(shell_cx, |shell, _, cx| {
            shell.tab_strip().read(cx).tabs().len()
        })
        .expect("the shell");
    assert_eq!(after, before + 1);
}

// ----- trusted hosts and the vault ------------------------------------------

#[gpui::test]
fn a_trusted_key_unpins_and_clear_all_needs_the_typed_confirmation(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, &[], cx);
    h.select(Section::TrustedHosts, cx);
    assert_eq!(h.view.read_with(cx, |view, _| view.host_keys().len()), 2);
    assert!(cx.debug_bounds("form-field: 10.0.0.1:22").is_some());
    click("button: Clear All…", cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the confirmation");
    assert!(!alert.read_with(cx, |modal, _| modal.confirm_enabled()));
    let field = alert
        .read_with(cx, |modal, _| modal.typed_field())
        .expect("the alert draws its typed field");
    let field_focus = field.read_with(cx, gpui::Focusable::focus_handle);
    cx.update(|window, app| window.focus(&field_focus, app));
    flush(cx);
    cx.simulate_input("Clear All");
    flush(cx);
    assert!(
        !alert.read_with(cx, |modal, _| modal.confirm_enabled()),
        "the typed text is exact"
    );
    field.update(cx, nsn_ui::widgets::TextField::clear);
    cx.simulate_input(CLEAR_CONFIRMATION);
    flush(cx);
    assert!(alert.read_with(cx, |modal, _| modal.confirm_enabled()));
    press("enter", cx);
    assert!(
        !h.trust.keys.borrow().is_empty(),
        "Enter in the field never confirms"
    );
    click("button: Clear All", cx);
    flush(cx);
    assert!(h.trust.keys.borrow().is_empty());
    assert!(h.view.read_with(cx, |view, _| view.host_keys().is_empty()));
    assert!(cx.debug_bounds("button: Clear All…").is_none());
}

#[gpui::test]
fn a_single_key_unpins_through_the_shared_dialog(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::TrustedHosts, cx);
    let unpin = cx
        .debug_bounds("button: Unpin…")
        .expect("an Unpin button per key");
    cx.simulate_click(unpin.center(), Modifiers::none());
    flush(cx);
    assert!(h.view.read_with(cx, |view, _| view.has_dialog()));
    press("tab", cx);
    press("enter", cx);
    assert_eq!(h.trust.keys.borrow().len(), 1);
    assert_eq!(h.view.read_with(cx, |view, _| view.host_keys().len()), 1);
}

#[gpui::test]
fn the_master_password_changes_only_with_the_current_one(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, &[], cx);
    h.select(Section::Security, cx);
    click("button: Change…", cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.change_password_dialog())
        .expect("the dialog");
    let fill = |values: [&str; 3], cx: &mut VisualTestContext| {
        let fields = dialog.read_with(cx, |dialog, _| dialog.fields());
        for (field, value) in fields.iter().zip(values) {
            field.update(cx, |field, cx| field.set_text(value, cx));
        }
    };
    fill(
        [
            "correct horse battery",
            "a new passphrase",
            "a different one",
        ],
        cx,
    );
    dialog.update_in(cx, nsn_ui::dialogs::ChangePasswordDialog::submit);
    flush(cx);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.error())
            .is_some_and(|error| error.contains("do not match"))
    );
    fill(["wrong", "a new passphrase", "a new passphrase"], cx);
    dialog.update_in(cx, nsn_ui::dialogs::ChangePasswordDialog::submit);
    flush(cx);
    assert!(dialog.read_with(cx, |dialog, _| dialog.error()).is_some());
    assert_eq!(*h.vault.master.borrow(), "correct horse battery");
    fill(
        [
            "correct horse battery",
            "a new passphrase",
            "a new passphrase",
        ],
        cx,
    );
    dialog.update_in(cx, nsn_ui::dialogs::ChangePasswordDialog::submit);
    flush(cx);
    assert_eq!(*h.vault.master.borrow(), "a new passphrase");
    assert!(!h.view.read_with(cx, |view, _| view.has_dialog()));
    assert_eq!(
        h.view.read_with(cx, |view, _| view.note()).as_deref(),
        Some("Master password changed")
    );
    // Lock now locks the vault.
    click("button: Lock Now", cx);
    assert_eq!(h.vault.locks.get(), 1);
}

#[gpui::test]
fn the_vault_locks_after_the_idle_time_once_per_idle_spell(cx: &mut TestAppContext) {
    let skin = Skin::Gnome;
    let vault = FakeVault::new();
    let settings = FakeSettings::with(&[(keys::IDLE_LOCK_MINUTES, "1")]);
    let actions = ActionSet::local_shell(skin, false).with_vault();
    cx.update(|app| install_chrome(app, skin, &actions).expect("chrome installs"));
    let workspace = Workspace::new(
        skin,
        tokens(skin, Theme::dark()),
        actions,
        Services {
            tabs: Rc::new(FakeTabs::default()),
            clips: None,
            snippets: None,
            highlights: None,
            vault: Some(vault.clone()),
            sessions: None,
            host_keys: None,
            layouts: None,
            settings: Some(settings),
            enrichment: None,
            tunnels: None,
            files: None,
            recordings: None,
            session_logs: None,
            mapped_keys: None,
            paste_presets: None,
            workspace: None,
            data: None,
            bulk: None,
            serial: None,
            topology: None,
            ai: None,
        },
        |_| WindowOptions::default(),
    );
    cx.update(|app| workspace.start(app));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(45));
    cx.run_until_parked();
    assert_eq!(vault.locks.get(), 0, "not idle for a minute yet");
    assert_eq!(
        cx.update(|cx| nsn_ui::idle::countdown(cx)),
        Some(15),
        "the last seconds count down"
    );
    cx.executor().advance_clock(Duration::from_secs(30));
    cx.run_until_parked();
    assert_eq!(vault.locks.get(), 1);
    cx.executor().advance_clock(Duration::from_secs(120));
    cx.run_until_parked();
    assert_eq!(vault.locks.get(), 1, "one lock per idle spell");
    assert_eq!(cx.update(|cx| nsn_ui::idle::countdown(cx)), None);
    // Typing starts a new spell.
    cx.update(nsn_ui::idle::note_input);
    cx.executor().advance_clock(Duration::from_secs(75));
    cx.run_until_parked();
    assert_eq!(vault.locks.get(), 2);
}

// ----- per skin ----------------------------------------------------------------

#[gpui::test]
fn each_skin_lays_out_the_rows_as_its_platform_does(cx: &mut TestAppContext) {
    assert_eq!(
        SKINS.map(|skin| tokens(skin, Theme::dark()).layout.settings_rows),
        [RowLayout::Aligned, RowLayout::Cards, RowLayout::Boxed]
    );
    assert_eq!(
        tokens(Skin::MacOs, Theme::light()).layout.settings_rows,
        RowLayout::Aligned
    );
    // macOS: a checkbox that carries its label across the control column.
    let (_h, cx) = harness(Skin::MacOs, &[], cx);
    let toggle = cx
        .debug_bounds("toggle: Restore windows at start")
        .expect("the checkbox");
    assert!(toggle.size.width > gpui::px(120.), "{toggle:?}");
    assert!(
        cx.debug_bounds("button: General").is_some(),
        "a toolbar tab"
    );
}

#[gpui::test]
fn windows_and_gnome_rows_put_the_title_beside_the_switch(cx: &mut TestAppContext) {
    for skin in [Skin::Windows11, Skin::Gnome] {
        let (_h, window) = harness(skin, &[], cx);
        // A switch at the row's end, its title beside it.
        let toggle = window
            .debug_bounds("toggle: Restore windows at start")
            .expect("the switch");
        assert!(toggle.size.width < gpui::px(80.), "{skin:?}: {toggle:?}");
        assert!(
            window
                .debug_bounds("form-label: Restore windows at start")
                .is_some()
        );
        assert!(window.debug_bounds("text-field: Search settings").is_some());
    }
}

// ----- the text area -----------------------------------------------------------

#[gpui::test]
fn the_text_area_edits_lines_selects_copies_and_pastes(cx: &mut TestAppContext) {
    let skin = Skin::MacOs;
    let actions = ActionSet::local_shell(skin, false);
    cx.update(|app| install_chrome(app, skin, &actions).expect("chrome installs"));
    let changes = Rc::new(Cell::new(0));
    let counted = Rc::clone(&changes);
    let (area, cx) = cx.add_window_view(move |_window, cx| {
        let area =
            TextArea::new("area", "Text", "", tokens(skin, Theme::dark()), cx).with_monospace(true);
        cx.subscribe_self(move |_area, event: &TextAreaEvent, _cx| {
            if *event == TextAreaEvent::Changed {
                counted.set(counted.get() + 1);
            }
        })
        .detach();
        area
    });
    let focus = area.read_with(cx, gpui::Focusable::focus_handle);
    cx.update(|window, app| window.focus(&focus, app));
    flush(cx);
    cx.simulate_input("conf t");
    press("enter", cx);
    cx.simulate_input("hostname lab");
    flush(cx);
    assert_eq!(
        area.read_with(cx, |area, _| area.text().to_owned()),
        "conf t\nhostname lab"
    );
    assert!(changes.get() > 0);
    // Up goes to the same column of the line above; Home and End are the line's.
    press("up", cx);
    press("home", cx);
    assert_eq!(area.read_with(cx, |area, _| area.cursor()), 0);
    press("shift-end", cx);
    assert_eq!(
        area.read_with(cx, |area, _| area.selected_text().map(str::to_owned)),
        Some("conf t".to_owned())
    );
    press("cmd-c", cx);
    assert_eq!(
        cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text())),
        Some("conf t".to_owned())
    );
    press("down", cx);
    press("end", cx);
    press("enter", cx);
    cx.write_to_clipboard(ClipboardItem::new_string("end\r\n".to_owned()));
    press("cmd-v", cx);
    assert_eq!(
        area.read_with(cx, |area, _| area.text().to_owned()),
        "conf t\nhostname lab\nend\n",
        "a pasted CR LF is one line break"
    );
    press("cmd-a", cx);
    press("cmd-x", cx);
    assert_eq!(area.read_with(cx, |area, _| area.text().to_owned()), "");
    // IME: a composition shows in place and becomes the text when committed.
    area.update_in(cx, |area, window, cx| {
        gpui::EntityInputHandler::replace_and_mark_text_in_range(
            area, None, "ka", None, window, cx,
        );
    });
    assert_eq!(area.read_with(cx, |area, _| area.text().to_owned()), "ka");
    area.update_in(cx, |area, window, cx| {
        gpui::EntityInputHandler::replace_text_in_range(area, None, "\u{304b}", window, cx);
    });
    assert_eq!(
        area.read_with(cx, |area, _| area.text().to_owned()),
        "\u{304b}"
    );
}

#[gpui::test]
fn the_trusted_hosts_filter_narrows_the_list_by_host_or_fingerprint(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, &[], cx);
    h.select(Section::TrustedHosts, cx);
    let keys = h.view.read_with(cx, |view, _| view.host_keys().to_vec());
    assert_eq!(keys.len(), 2);
    let (first, second) = (
        format!("form-field: {}:22", keys[0].endpoint_host),
        format!("form-field: {}:22", keys[1].endpoint_host),
    );
    let drawn = |selector: &str, cx: &mut VisualTestContext| {
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        cx.debug_bounds(selector).is_some()
    };
    assert!(drawn(&first, cx) && drawn(&second, cx));
    let filter = h.view.read_with(cx, |view, _| view.host_filter());
    filter.update(cx, |field, cx| {
        field.set_text(&keys[1].endpoint_host.to_uppercase(), cx);
    });
    flush(cx);
    assert!(!drawn(&first, cx), "the other host is filtered out");
    assert!(drawn(&second, cx));
    let fingerprint = keys[0].fingerprint_sha256.as_str().to_owned();
    filter.update(cx, |field, cx| field.set_text(&fingerprint, cx));
    flush(cx);
    assert!(drawn(&first, cx) && !drawn(&second, cx));
    filter.update(cx, |field, cx| field.set_text("no-such-host", cx));
    flush(cx);
    assert!(!drawn(&first, cx) && !drawn(&second, cx));
    assert!(
        drawn("button: Clear All…", cx),
        "Clear All still forgets every key"
    );
}

// ----- the application theme ---------------------------------------------------

#[gpui::test]
fn the_application_theme_changes_every_open_window_at_once(cx: &mut TestAppContext) {
    let skin = Skin::Windows11;
    let settings = FakeSettings::with(&[(keys::APP_THEME, "dark")]);
    let actions = ActionSet::local_shell(skin, false)
        .with_windows()
        .with_settings();
    cx.update(|app| install_chrome(app, skin, &actions).expect("chrome installs"));
    let source: Rc<dyn SettingsSource> = settings.clone();
    let workspace = Workspace::new(
        skin,
        tokens(skin, Theme::dark()),
        actions,
        Services {
            tabs: Rc::new(FakeTabs::default()),
            clips: None,
            snippets: None,
            highlights: None,
            vault: None,
            sessions: None,
            host_keys: None,
            layouts: None,
            settings: Some(source),
            enrichment: None,
            tunnels: None,
            files: None,
            recordings: None,
            session_logs: None,
            mapped_keys: None,
            paste_presets: None,
            workspace: None,
            data: None,
            bulk: None,
            serial: None,
            topology: None,
            ai: None,
        },
        |_| WindowOptions::default(),
    );
    cx.update(|app| workspace.start(app));
    cx.run_until_parked();
    let shell = workspace.windows()[0];
    let dark = tokens(skin, Theme::dark());
    let light = tokens(skin, Theme::light());
    let window_theme = |cx: &mut TestAppContext| {
        cx.update(|app| {
            shell
                .read_with(app, |shell, _| shell.theme())
                .expect("the shell")
        })
    };
    let terminal_background = |cx: &mut TestAppContext| {
        cx.update(|app| {
            shell
                .read_with(app, |shell, app| {
                    let terminal = shell.active_terminal(app).expect("a terminal");
                    terminal.read(app).model().lock().theme().background
                })
                .expect("the shell")
        })
    };
    assert_eq!(window_theme(cx), dark);
    cx.update(|app| workspace.show_settings(app));
    cx.run_until_parked();
    let opened = workspace.settings_window().expect("the settings window");
    let model = cx.update(|app| workspace.settings_model(app));
    cx.update(|app| {
        model.update(app, |model, cx| {
            model
                .set(keys::APP_THEME, &Value::Text("light".to_owned()), cx)
                .expect("a theme");
        });
    });
    cx.run_until_parked();
    assert_eq!(window_theme(cx), light, "the open window restyles");
    let content = light.colors.bg.content;
    let background = terminal_background(cx);
    assert_eq!(
        (background.r, background.g, background.b),
        (content.red, content.green, content.blue),
        "a tab with no theme of its own takes the light content colour"
    );
    let reopened = workspace.settings_window().expect("the settings window");
    assert_ne!(opened.window_id(), reopened.window_id());
    assert_eq!(
        cx.update(|app| reopened.read_with(app, |view, _| view.theme()))
            .expect("the settings window"),
        light
    );
    // Back to dark.
    cx.update(|app| {
        model.update(app, |model, cx| {
            model
                .set(keys::APP_THEME, &Value::Text("dark".to_owned()), cx)
                .expect("a theme");
        });
    });
    cx.run_until_parked();
    assert_eq!(window_theme(cx), dark);
}

// ----- recordings (M2-T8) ----------------------------------------------------

#[gpui::test]
fn the_recordings_list_filters_by_name_or_date(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Recordings, cx);
    assert_eq!(h.view.read_with(cx, |view, _| view.recordings().len()), 2);
    assert!(cx.debug_bounds("form-field: core-rtr-01").is_some());
    assert!(cx.debug_bounds("form-field: edge-fw").is_some());

    let filter = h.view.read_with(cx, |view, _| view.recording_filter());
    filter.update(cx, |field, cx| field.set_text("EDGE", cx));
    flush(cx);
    assert!(cx.debug_bounds("form-field: core-rtr-01").is_none());
    assert!(cx.debug_bounds("form-field: edge-fw").is_some());

    // The rows' dates read as the list shows them, so a date part filters too.
    filter.update(cx, |field, cx| field.set_text("2025-12-06", cx));
    flush(cx);
    assert!(cx.debug_bounds("form-field: core-rtr-01").is_some());

    filter.update(cx, |field, cx| field.set_text("nothing like it", cx));
    flush(cx);
    assert!(cx.debug_bounds("form-field: core-rtr-01").is_none());
    assert!(cx.debug_bounds("form-field: edge-fw").is_none());
}

#[gpui::test]
fn a_recording_renames_in_place_with_enter_and_escape_keeps_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, &[], cx);
    h.select(Section::Recordings, cx);
    click("button: Rename core-rtr-01", cx);
    let field = h
        .view
        .read_with(cx, |view, _| view.recording_rename_field())
        .expect("the name field");
    cx.update(|window, app| {
        assert!(
            gpui::Focusable::focus_handle(field.read(app), app).is_focused(window),
            "typing goes to the name"
        );
    });
    field.update(cx, |field, cx| field.set_text("core-rtr-01 upgrade", cx));
    press("enter", cx);
    assert_eq!(h.recordings.names(), ["core-rtr-01 upgrade", "edge-fw"]);
    assert!(
        h.view
            .read_with(cx, |view, _| view.recording_rename_field())
            .is_none()
    );
    assert!(cx.debug_bounds("form-field: core-rtr-01 upgrade").is_some());

    click("button: Rename core-rtr-01 upgrade", cx);
    let field = h
        .view
        .read_with(cx, |view, _| view.recording_rename_field())
        .expect("the name field");
    field.update(cx, |field, cx| field.set_text("thrown away", cx));
    press("escape", cx);
    assert_eq!(h.recordings.names(), ["core-rtr-01 upgrade", "edge-fw"]);
    assert!(
        h.view
            .read_with(cx, |view, _| view.recording_rename_field())
            .is_none()
    );
}

#[gpui::test]
fn delete_asks_first_and_play_opens_the_recording(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, &[], cx);
    h.select(Section::Recordings, cx);
    let played = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&played);
    let _subscription = cx.update(|_, app| {
        app.subscribe(&h.view, move |_, event: &SettingsWindowEvent, _| {
            if let SettingsWindowEvent::Playback(recording) = event {
                seen.borrow_mut().push(recording.id.clone());
            }
        })
    });
    click("button: Play core-rtr-01", cx);
    assert_eq!(*played.borrow(), ["r1"]);

    click("button: Delete core-rtr-01", cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the alert");
    assert_eq!(
        alert.read_with(cx, |modal, _| modal.accessibility()).role,
        gpui::Role::AlertDialog
    );
    assert_eq!(
        h.recordings.names().len(),
        2,
        "nothing is deleted before the answer"
    );
    alert.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(h.recordings.names(), ["edge-fw"]);
    assert_eq!(h.view.read_with(cx, |view, _| view.recordings().len()), 1);
}

#[gpui::test]
fn export_asks_where_and_an_empty_list_explains_itself(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Recordings, cx);
    click("button: Export core-rtr-01 as .cast", cx);
    assert!(cx.did_prompt_for_new_path(), "the platform's save dialog");

    h.recordings.rows.borrow_mut().clear();
    h.view
        .update_in(cx, nsn_ui::settings::SettingsWindow::reload_lists);
    flush(cx);
    assert!(h.view.read_with(cx, |view, _| view.recordings().is_empty()));
    assert!(cx.debug_bounds("button: Play core-rtr-01").is_none());
    assert!(
        cx.debug_bounds("form-field: Filter").is_none(),
        "no filter for nothing"
    );
}

// ----- session logs (M2-T11) --------------------------------------------------

#[gpui::test]
fn the_session_logs_list_filters_by_name_or_date(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::SessionLogs, cx);
    assert_eq!(h.view.read_with(cx, |view, _| view.session_logs().len()), 2);
    let core = "form-field: core-rtr-01-20251206-093000.log";
    let edge = "form-field: edge-fw-20251205-141500.ansi.log";
    assert!(cx.debug_bounds(core).is_some());
    assert!(cx.debug_bounds(edge).is_some());

    let filter = h.view.read_with(cx, |view, _| view.session_log_filter());
    filter.update(cx, |field, cx| field.set_text("EDGE", cx));
    flush(cx);
    assert!(cx.debug_bounds(core).is_none());
    assert!(cx.debug_bounds(edge).is_some());

    // The rows' dates read as the list shows them, so a date part filters too.
    filter.update(cx, |field, cx| field.set_text("2025-12-06", cx));
    flush(cx);
    assert!(cx.debug_bounds(core).is_some());
    assert!(cx.debug_bounds(edge).is_none());

    filter.update(cx, |field, cx| field.set_text("nothing like it", cx));
    flush(cx);
    assert!(cx.debug_bounds(core).is_none());
    assert!(cx.debug_bounds(edge).is_none());
}

#[gpui::test]
fn deleting_a_session_log_asks_first(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, &[], cx);
    h.select(Section::SessionLogs, cx);
    let name = "core-rtr-01-20251206-093000.log";
    let delete = Box::leak(format!("button: Delete {name}").into_boxed_str());
    click(delete, cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the alert");
    assert_eq!(
        alert.read_with(cx, |modal, _| modal.accessibility()).role,
        gpui::Role::AlertDialog
    );
    assert_eq!(
        h.session_logs.names().len(),
        2,
        "nothing is deleted before the answer"
    );

    // Escape keeps the file.
    press("escape", cx);
    assert_eq!(h.session_logs.names().len(), 2);
    assert!(h.view.read_with(cx, |view, _| view.alert()).is_none());

    click(delete, cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the alert");
    alert.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(h.session_logs.names(), ["edge-fw-20251205-141500.ansi.log"]);
    assert_eq!(h.view.read_with(cx, |view, _| view.session_logs().len()), 1);
}

#[gpui::test]
fn exporting_a_session_log_asks_where_and_an_empty_list_hides_the_filter(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::SessionLogs, cx);
    let export = Box::leak(
        "button: Export core-rtr-01-20251206-093000.log"
            .to_string()
            .into_boxed_str(),
    );
    click(export, cx);
    assert!(cx.did_prompt_for_new_path(), "the platform's save dialog");

    h.session_logs.rows.borrow_mut().clear();
    h.view
        .update_in(cx, nsn_ui::settings::SettingsWindow::reload_lists);
    flush(cx);
    assert!(
        h.view
            .read_with(cx, |view, _| view.session_logs().is_empty())
    );
    assert!(
        cx.debug_bounds("form-field: Filter").is_none(),
        "no filter for nothing"
    );
}

#[gpui::test]
fn the_log_directory_row_chooses_a_folder_and_writes_what_is_typed(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, &[], cx);
    h.select(Section::SessionLogs, cx);
    assert!(cx.debug_bounds("form-field: Log directory").is_some());
    click("button: Choose…", cx);
    assert!(cx.did_prompt_for_paths(), "the folder picker");

    // A write by anything else arrives through the watch and shows in the field.
    h.model.update(cx, |model, cx| {
        model
            .set(
                keys::SESSION_LOGS_DIRECTORY,
                &Value::Text("/var/log/netstacks".to_owned()),
                cx,
            )
            .expect("a directory");
    });
    flush(cx);
    let field = h
        .view
        .read_with(cx, |view, _| {
            view.control_field(keys::SESSION_LOGS_DIRECTORY)
        })
        .expect("the field");
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "/var/log/netstacks"
    );

    // Typing a path and pressing Enter writes it.
    cx.update(|window, app| {
        let handle = gpui::Focusable::focus_handle(field.read(app), app);
        window.focus(&handle, app);
    });
    field.update(cx, |field, cx| field.set_text("/tmp/logs", cx));
    press("enter", cx);
    assert_eq!(
        h.value(keys::SESSION_LOGS_DIRECTORY, cx),
        Some(Value::Text("/tmp/logs".to_owned()))
    );
}

// ----- window opacity ----------------------------------------------------------

#[gpui::test]
fn window_opacity_applies_on_every_slider_move_to_every_window(cx: &mut TestAppContext) {
    let skin = Skin::Windows11;
    let settings = FakeSettings::with(&[]);
    let actions = ActionSet::local_shell(skin, false)
        .with_windows()
        .with_settings();
    cx.update(|app| install_chrome(app, skin, &actions).expect("chrome installs"));
    let source: Rc<dyn SettingsSource> = settings.clone();
    let workspace = Workspace::new(
        skin,
        tokens(skin, Theme::dark()),
        actions,
        Services {
            tabs: Rc::new(FakeTabs::default()),
            clips: None,
            snippets: None,
            highlights: None,
            vault: None,
            sessions: None,
            host_keys: None,
            layouts: None,
            settings: Some(source),
            enrichment: None,
            tunnels: None,
            files: None,
            recordings: None,
            session_logs: None,
            bulk: None,
            serial: None,
            topology: None,
            ai: None,
            mapped_keys: None,
            paste_presets: None,
            workspace: None,
            data: None,
        },
        |_| WindowOptions::default(),
    );
    cx.update(|app| workspace.start(app));
    cx.run_until_parked();
    let shell = workspace.windows()[0];
    let material = |cx: &mut TestAppContext| {
        cx.update(|app| {
            shell
                .read_with(app, |shell, _| shell.theme().material)
                .expect("the shell")
        })
    };
    let root = |cx: &mut TestAppContext| material(cx).root;
    assert_eq!(root(cx), 204, "Match desktop keeps the skin's 80 %");
    cx.update(|app| workspace.show_settings_section(Section::Appearance, app));
    cx.run_until_parked();
    let opened = workspace.settings_window().expect("the settings window");
    let slider = cx
        .update(|app| opened.read_with(app, |view, _| view.percent_slider(keys::WINDOW_OPACITY)))
        .expect("the settings window")
        .expect("the slider");
    let mut window = VisualTestContext::from_window(opened.into(), cx);
    window.update(|window, app| {
        let focus = slider.read(app).focus_handle();
        window.focus(&focus, app);
    });
    assert_eq!(
        slider.read_with(&window, |slider, _| slider.position()),
        6,
        "Match desktop shows the effective 80 %"
    );
    // Each move is a tick of a drag: the windows follow before any release.
    window.simulate_keystrokes("end left");
    window.run_until_parked();
    assert_eq!(root(cx), 242, "95 % of 255");
    assert_eq!(material(cx).chrome, 181, "three quarters of the root");
    window.simulate_keystrokes("left left");
    window.run_until_parked();
    assert_eq!(root(cx), 217, "85 %");
    let same = workspace.settings_window().expect("the settings window");
    assert_eq!(same.window_id(), opened.window_id(), "restyled in place");
    assert_eq!(
        cx.update(|app| same.read_with(app, |view, _| view.theme().material.root))
            .expect("the settings window"),
        217
    );
    // Translucent Panels off wins, and the slider is inert.
    let model = cx.update(|app| workspace.settings_model(app));
    cx.update(|app| {
        model.update(app, |model, cx| {
            model
                .set(keys::TRANSLUCENT_PANELS, &Value::Bool(false), cx)
                .expect("a flag");
        });
    });
    cx.run_until_parked();
    assert_eq!(root(cx), 255);
    window.simulate_keystrokes("left");
    window.run_until_parked();
    assert_eq!(
        cx.update(|app| model.read(app).settings().window_opacity()),
        Some(85),
        "a disabled slider stores nothing"
    );
}

// ----- mapped keys (M2-T13) ---------------------------------------------------

#[gpui::test]
fn the_keyboard_page_lists_mapped_keys_and_reveals_only_secret_ones(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Keyboard, cx);
    assert_eq!(h.view.read_with(cx, |view, _| view.mapped_keys().len()), 2);
    assert!(cx.debug_bounds("form-field: Ctrl+Alt+1").is_some());
    assert!(cx.debug_bounds("form-field: Ctrl+Alt+2").is_some());
    assert!(cx.debug_bounds("button: New Mapped Key…").is_some());
    assert!(cx.debug_bounds("button: mapped-key-reveal-a").is_none());
    assert!(
        cx.debug_bounds("button: Reveal…").is_some(),
        "only the secret key reveals"
    );
}

#[gpui::test]
fn a_mapped_key_wipe_vault_cleared_has_no_reveal_but_can_be_edited(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    *h.mapped_keys.rows.borrow_mut() = vec![nsn_core::MappedKey {
        id: "c".to_owned(),
        chord: "ctrl-alt-3".to_owned(),
        description: "Wiped".to_owned(),
        command: None,
        cleared: true,
    }];
    h.select(Section::Keyboard, cx);
    assert!(cx.debug_bounds("form-field: Ctrl+Alt+3").is_some());
    assert!(cx.debug_bounds("button: Edit…").is_some());
    assert!(cx.debug_bounds("button: Reveal…").is_none());
}

#[gpui::test]
fn a_new_mapped_key_records_a_chord_and_saves_its_command(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Keyboard, cx);
    h.view.update_in(cx, |view, window, cx| {
        view.open_mapped_key(None, window, cx);
    });
    flush(cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.mapped_key_dialog())
        .expect("the form");
    dialog.update(cx, MappedKeyDialog::start_recording);
    assert!(dialog.read_with(cx, |dialog, _| dialog.is_recording()));
    cx.simulate_keystrokes("ctrl-alt-9");
    flush(cx);
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.chosen_chord())
            .as_deref(),
        Some("ctrl-alt-9")
    );
    let command = dialog.read_with(cx, |dialog, _| dialog.command_field());
    command.update(cx, |field, cx| field.set_text("show clock", cx));
    dialog.update_in(cx, MappedKeyDialog::submit);
    flush(cx);
    assert_eq!(
        h.mapped_keys.saved.borrow().as_slice(),
        [(
            "ctrl-alt-9".to_owned(),
            String::new(),
            "plain show clock".to_owned()
        )]
    );
    assert_eq!(h.view.read_with(cx, |view, _| view.mapped_keys().len()), 3);
}

#[gpui::test]
fn a_chord_an_app_shortcut_or_another_mapped_key_holds_is_refused(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Keyboard, cx);
    h.view.update_in(cx, |view, window, cx| {
        view.open_mapped_key(None, window, cx);
    });
    flush(cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.mapped_key_dialog())
        .expect("the form");
    let record = |chord: &'static str, cx: &mut VisualTestContext| {
        dialog.update(cx, MappedKeyDialog::start_recording);
        cx.simulate_keystrokes(chord);
        flush(cx);
    };
    let app = nsn_ui::skin::shortcut(ChromeAction::NewTab, Skin::Gnome)
        .expect("New Tab has a chord")
        .gpui;
    record(app, cx);
    let note = dialog
        .read_with(cx, |dialog, _| dialog.chord_note())
        .expect("a refusal");
    assert!(note.contains("is already New Tab"), "{note}");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.chosen_chord()),
        None
    );

    record("ctrl-alt-1", cx);
    let note = dialog
        .read_with(cx, |dialog, _| dialog.chord_note())
        .expect("a refusal");
    assert!(note.contains("the mapped key Version"), "{note}");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.chosen_chord()),
        None
    );

    // Saving without a chord is refused too.
    dialog.update_in(cx, MappedKeyDialog::submit);
    flush(cx);
    assert!(h.mapped_keys.saved.borrow().is_empty());
}

#[gpui::test]
fn reveal_shows_a_masked_command_that_is_cleared_on_close(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Keyboard, cx);
    let secret = h
        .view
        .read_with(cx, |view, _| view.mapped_keys()[1].clone());
    h.view.update_in(cx, |view, window, cx| {
        view.reveal_mapped_key(secret, window, cx);
    });
    flush(cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.mapped_key_dialog())
        .expect("the reveal dialog");
    let field = dialog.read_with(cx, |dialog, _| dialog.command_field());
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "hunter2"
    );
    press("escape", cx);
    assert!(
        h.view
            .read_with(cx, |view, _| view.mapped_key_dialog())
            .is_none()
    );
    assert_eq!(field.read_with(cx, |field, _| field.text().to_owned()), "");
}

#[gpui::test]
fn deleting_a_mapped_key_asks_first(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Keyboard, cx);
    let first = h
        .view
        .read_with(cx, |view, _| view.mapped_keys()[0].clone());
    h.view.update_in(cx, |view, window, cx| {
        view.confirm_delete_mapped_key(&first, window, cx);
    });
    flush(cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the alert");
    assert_eq!(h.mapped_keys.rows.borrow().len(), 2);
    alert.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(h.mapped_keys.rows.borrow().len(), 1);
}

// ----- Settings > Clipboard (M2-T13) ---------------------------------------------

#[gpui::test]
fn the_clipboard_page_lists_the_presets_and_offers_delete_only_for_the_users_own(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Clipboard, cx);
    assert_eq!(
        h.view.read_with(cx, |view, _| view.paste_presets().len()),
        3
    );
    assert!(cx.debug_bounds("form-field: IOS clean paste").is_some());
    assert!(cx.debug_bounds("form-field: Mine").is_some());
    assert!(cx.debug_bounds("button: Add Preset").is_some());
    assert!(
        cx.debug_bounds("button: Restore Built-in Presets…")
            .is_some()
    );
    assert!(cx.debug_bounds("button: Edit the preset Raw").is_some());
    assert!(cx.debug_bounds("button: Delete the preset Mine").is_some());
    assert!(cx.debug_bounds("button: Delete the preset Raw").is_none());
    assert!(
        cx.debug_bounds("button: Delete the preset IOS clean paste")
            .is_none()
    );
}

#[gpui::test]
fn clear_history_deletes_the_unpinned_clips_and_disables_at_zero(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Clipboard, cx);
    assert_eq!(h.view.read_with(cx, |view, _| view.unpinned_clips()), 2);
    click("button: Clear History…", cx);
    assert!(h.view.read_with(cx, |view, _| view.has_dialog()));
    click("button: Delete 2 unpinned clips", cx);
    assert!(!h.view.read_with(cx, |view, _| view.has_dialog()));
    let left: Vec<_> = h
        .clips
        .entries
        .borrow()
        .iter()
        .map(|entry| entry.id.clone())
        .collect();
    assert_eq!(left, ["b"], "the pinned clip stays");
    assert_eq!(h.view.read_with(cx, |view, _| view.unpinned_clips()), 0);
    assert_eq!(
        h.view.read_with(cx, |view, _| view.note()).as_deref(),
        Some("Deleted 2 unpinned clips")
    );

    // At zero the button is disabled: a click opens nothing.
    click("button: Clear History…", cx);
    assert!(!h.view.read_with(cx, |view, _| view.has_dialog()));
}

#[gpui::test]
fn add_preset_saves_the_name_and_steps_in_order(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Clipboard, cx);
    assert!(cx.debug_bounds("button: Add Preset").is_some());
    h.view.update_in(cx, |view, window, cx| {
        view.open_paste_preset(None, window, cx);
    });
    flush(cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.paste_preset_dialog())
        .expect("the form");
    let name = dialog.read_with(cx, |dialog, _| dialog.name_field());
    name.update(cx, |field, cx| field.set_text("Lab", cx));
    dialog.update(cx, |dialog, _| {
        dialog.set_step(nsn_term::PasteStep::StripComments, true);
        dialog.set_step(nsn_term::PasteStep::NormalizeLineEndings, true);
    });
    dialog.update_in(cx, nsn_ui::dialogs::PastePresetDialog::submit);
    flush(cx);
    assert!(!h.view.read_with(cx, |view, _| view.has_dialog()));
    let saved = h.presets.rows.borrow().last().cloned().expect("a preset");
    assert_eq!(saved.name, "Lab");
    assert_eq!(
        saved.steps,
        ["normalize-lf", "strip-comments"],
        "in the steps' order"
    );
    assert_eq!(
        h.view.read_with(cx, |view, _| view.paste_presets().len()),
        4
    );
}

#[gpui::test]
fn a_preset_needs_a_name(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Clipboard, cx);
    h.view.update_in(cx, |view, window, cx| {
        view.open_paste_preset(None, window, cx);
    });
    flush(cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.paste_preset_dialog())
        .expect("the form");
    dialog.update_in(cx, nsn_ui::dialogs::PastePresetDialog::submit);
    flush(cx);
    assert!(
        h.view.read_with(cx, |view, _| view.has_dialog()),
        "stays open"
    );
    assert_eq!(h.presets.rows.borrow().len(), 3);
}

#[gpui::test]
fn deleting_a_preset_and_restoring_the_built_ins_ask_first(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::Clipboard, cx);
    click("button: Delete the preset Mine", cx);
    click("button: Delete", cx);
    assert!(h.presets.rows.borrow().iter().all(|row| row.id != "mine"));

    click("button: Restore Built-in Presets…", cx);
    assert_eq!(h.presets.restored.get(), 0, "nothing before the answer");
    click("button: Restore", cx);
    assert_eq!(h.presets.restored.get(), 1);
}

#[gpui::test]
fn the_page_hides_what_the_backend_cannot_serve(cx: &mut TestAppContext) {
    let (h, cx) = harness_with(Skin::Gnome, &[], false, cx);
    assert!(
        !h.view
            .read_with(cx, |view, _| view.sections().contains(&Section::Clipboard))
    );
    h.select(Section::Clipboard, cx);
    assert!(cx.debug_bounds("button: Clear History…").is_none());
    assert!(cx.debug_bounds("button: Add Preset").is_none());
}

#[gpui::test]
fn the_recording_setting_defaults_on(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    assert_eq!(h.value(keys::CLIPS_RECORD, cx), Some(Value::Bool(true)));
}

// ----- saved layouts, the status line, text size and the vault wipe ---------

#[gpui::test]
fn the_layouts_page_lists_renames_and_deletes_saved_layouts(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.workspace.seed_layout("Core site", "{}");
    h.workspace.seed_layout("Branch rollout", "{}");
    h.view
        .update_in(cx, nsn_ui::settings::SettingsWindow::reload_layouts);
    h.select(Section::General, cx);
    let names = |cx: &mut VisualTestContext| {
        h.view.read_with(cx, |view, _| {
            view.layouts()
                .iter()
                .map(|layout| layout.name.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(names(cx), ["Branch rollout", "Core site"]);
    h.view.update(cx, |view, _| view.scroll_page_to_end());
    flush(cx);
    click("button: Rename Core site", cx);
    let field = h
        .view
        .read_with(cx, |view, _| view.layout_rename_field())
        .expect("the name field");
    field.update(cx, |field, cx| field.set_text("Main site", cx));
    click("button: Save", cx);
    assert_eq!(names(cx), ["Branch rollout", "Main site"]);
    click("button: Delete Main site", cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the confirmation");
    alert.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(names(cx), ["Branch rollout"]);
}

#[gpui::test]
fn wiping_the_vault_needs_the_typed_confirmation(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, &[], cx);
    h.select(Section::Security, cx);
    click("button: Wipe Vault…", cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the confirmation");
    assert!(!alert.read_with(cx, |modal, _| modal.confirm_enabled()));
    let field = alert
        .read_with(cx, |modal, _| modal.typed_field())
        .expect("the alert draws its typed field");
    let field_focus = field.read_with(cx, gpui::Focusable::focus_handle);
    cx.update(|window, app| window.focus(&field_focus, app));
    flush(cx);
    cx.simulate_input("wipe");
    flush(cx);
    assert!(
        !alert.read_with(cx, |modal, _| modal.confirm_enabled()),
        "a partial phrase leaves Wipe Vault disabled"
    );
    press("enter", cx);
    assert_eq!(h.vault.wipes.get(), 0, "Enter does not wipe early");
    cx.simulate_input(&WIPE_CONFIRMATION["wipe".len()..]);
    flush(cx);
    assert!(alert.read_with(cx, |modal, _| modal.confirm_enabled()));
    press("enter", cx);
    assert_eq!(h.vault.wipes.get(), 0, "Enter in the field never confirms");
    click("button: Wipe Vault", cx);
    assert_eq!(h.vault.wipes.get(), 1);
}

// ----- Settings > General > Data (M2-T15) -------------------------------------

#[gpui::test]
fn the_data_group_shows_the_database_and_its_four_actions(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::General, cx);
    h.view.update(cx, |view, _| view.scroll_page_to_end());
    flush(cx);
    for name in [
        format!("button: {}", nsn_ui::settings::reveal_label()),
        "button: Export Backup…".to_owned(),
        "button: Export Seed…".to_owned(),
        "button: Import Database…".to_owned(),
        "button: Factory Reset…".to_owned(),
    ] {
        assert!(
            cx.debug_bounds(Box::leak(name.clone().into_boxed_str()))
                .is_some(),
            "{name} is drawn"
        );
    }
    assert!(
        nsn_ui::settings::reveal_label().starts_with("Show in "),
        "the reveal button names the host's file manager"
    );
}

#[gpui::test]
fn the_data_group_is_hidden_when_the_backend_keeps_no_files(cx: &mut TestAppContext) {
    let (h, cx) = harness_full(Skin::Gnome, &[], true, false, cx);
    h.select(Section::General, cx);
    h.view.update(cx, |view, _| view.scroll_page_to_end());
    flush(cx);
    assert!(cx.debug_bounds("button: Export Backup…").is_none());
    assert!(cx.debug_bounds("button: Factory Reset…").is_none());
}
#[gpui::test]
fn a_backup_and_a_seed_are_written_where_chosen_and_the_status_says_so(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.view.update_in(cx, |view, window, cx| {
        view.write_backup(std::path::Path::new("/tmp/b.db"), window, cx);
        view.write_seed(std::path::Path::new("/tmp/s.db"), window, cx);
    });
    flush(cx);
    assert_eq!(
        h.data.calls(),
        [
            DataCall::ExportBackup("/tmp/b.db".into()),
            DataCall::ExportSeed("/tmp/s.db".into()),
        ]
    );
    let note = h
        .view
        .read_with(cx, |view, _| view.note())
        .expect("a note")
        .to_string();
    assert!(note.contains("seed") && note.contains("no vault"), "{note}");
}

#[gpui::test]
fn an_imported_database_is_staged_and_the_status_asks_for_a_restart(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.view.update_in(cx, |view, window, cx| {
        view.stage_database(std::path::Path::new("/tmp/other.db"), window, cx);
    });
    flush(cx);
    assert_eq!(
        h.data.calls(),
        [DataCall::StageDatabase("/tmp/other.db".into())]
    );
    let note = h
        .view
        .read_with(cx, |view, _| view.note())
        .expect("a note")
        .to_string();
    assert!(note.contains("Quit and reopen to finish"), "{note}");

    h.data
        .refuse_with("The database file (it is schema version 99) was not used.");
    h.view.update_in(cx, |view, window, cx| {
        view.stage_database(std::path::Path::new("/tmp/new.db"), window, cx);
    });
    flush(cx);
    let note = h
        .view
        .read_with(cx, |view, _| view.note())
        .expect("a note")
        .to_string();
    assert!(note.contains("schema version 99"), "{note}");
    assert!(!note.contains("Quit and reopen"));
}

#[gpui::test]
fn a_factory_reset_needs_the_typed_confirmation_and_stages_an_empty_database(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Windows11, &[], cx);
    h.select(Section::General, cx);
    h.view.update(cx, |view, _| view.scroll_page_to_end());
    flush(cx);
    click("button: Factory Reset…", cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the confirmation");
    assert!(!alert.read_with(cx, |modal, _| modal.confirm_enabled()));
    let field = alert
        .read_with(cx, |modal, _| modal.typed_field())
        .expect("the alert draws its typed field");
    let field_focus = field.read_with(cx, gpui::Focusable::focus_handle);
    cx.update(|window, app| window.focus(&field_focus, app));
    flush(cx);
    cx.simulate_input("factory");
    flush(cx);
    assert!(
        !alert.read_with(cx, |modal, _| modal.confirm_enabled()),
        "a partial phrase leaves the button disabled"
    );
    cx.simulate_input(&nsn_ui::settings::RESET_CONFIRMATION["factory".len()..]);
    flush(cx);
    assert!(alert.read_with(cx, |modal, _| modal.confirm_enabled()));
    press("enter", cx);
    assert!(
        h.data.calls().is_empty(),
        "Enter in the field never confirms"
    );
    click("button: Factory Reset", cx);
    assert_eq!(h.data.calls(), [DataCall::StageFactoryReset]);
    let note = h
        .view
        .read_with(cx, |view, _| view.note())
        .expect("a note")
        .to_string();
    assert!(note.contains("Quit and reopen to finish"), "{note}");
}

#[gpui::test]
fn cancelling_a_factory_reset_stages_nothing(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.view.update_in(cx, |view, window, cx| {
        view.confirm_factory_reset(window, cx);
    });
    flush(cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the confirmation");
    alert.update_in(cx, nsn_ui::widgets::Modal::dismiss);
    flush(cx);
    assert_eq!(h.data.calls(), vec![]);
    assert!(h.view.read_with(cx, |view, _| view.alert()).is_none());
}

// ----- Settings > General > Import and Trusted Hosts > Import (M2-T16) ---------

#[gpui::test]
fn the_import_group_lists_the_three_importers_when_files_are_served(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::General, cx);
    h.view.update(cx, |view, _| view.scroll_page_to_end());
    flush(cx);
    for name in [
        "button: SecureCRT…",
        "button: PuTTY .reg File…",
        "button: PuTTY Sessions Folder…",
        "button: OpenSSH Config…",
    ] {
        assert!(cx.debug_bounds(name).is_some(), "{name} is drawn");
    }

    let (h, cx) = harness_full(Skin::Gnome, &[], true, false, cx);
    h.select(Section::General, cx);
    h.view.update(cx, |view, _| view.scroll_page_to_end());
    flush(cx);
    assert!(cx.debug_bounds("button: SecureCRT…").is_none());
    assert!(cx.debug_bounds("button: PuTTY .reg File…").is_none());
}

#[gpui::test]
fn a_chosen_file_is_read_and_opens_the_shared_import_dialog(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, &[], cx);
    h.data.preview_for_loads(nsn_import::Preview {
        sessions: vec![nsn_import::ImportSession {
            name: "core1".to_owned(),
            folder: vec!["Lab".to_owned()],
            target: nsn_import::Target::Ssh {
                host: "10.0.0.1".to_owned(),
                port: 22,
            },
            jump: None,
            warnings: Vec::new(),
        }],
        warnings: Vec::new(),
    });
    h.view.update_in(cx, |view, window, cx| {
        view.preview_import(
            nsn_import::Source::Putty,
            std::path::Path::new("/home/casey/.putty/sessions"),
            window,
            cx,
        );
    });
    flush(cx);
    assert_eq!(
        h.data.calls(),
        [DataCall::LoadImport(
            nsn_import::Source::Putty,
            "/home/casey/.putty/sessions".into()
        )]
    );
    let dialog = h
        .view
        .read_with(cx, |view, _| view.import_dialog())
        .expect("the Import dialog");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.labels()),
        ["Lab (1)", "core1 \u{b7} ssh 10.0.0.1:22"]
    );

    // A refused read says why in the status line and opens nothing.
    dialog
        .read_with(cx, |dialog, _| dialog.modal())
        .update_in(cx, nsn_ui::widgets::Modal::dismiss);
    flush(cx);
    h.data.refuse_with("Could not read /nope: NotFound");
    h.view.update_in(cx, |view, window, cx| {
        view.preview_import(
            nsn_import::Source::OpenSsh,
            std::path::Path::new("/nope"),
            window,
            cx,
        );
    });
    flush(cx);
    assert!(
        h.view
            .read_with(cx, |view, _| view.import_dialog())
            .is_none()
    );
    let note = h
        .view
        .read_with(cx, |view, _| view.note())
        .expect("a note")
        .to_string();
    assert!(note.contains("NotFound"), "{note}");
}

#[gpui::test]
fn trusted_hosts_offers_the_known_hosts_import_with_the_openssh_default(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, &[], cx);
    h.select(Section::TrustedHosts, cx);
    click("button: Import from known_hosts…", cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.known_hosts_import_dialog())
        .expect("the known_hosts dialog");
    let shown = dialog
        .read_with(cx, |dialog, _| dialog.path_field())
        .read_with(cx, |field, _| field.text().to_owned());
    assert!(
        shown.ends_with(".ssh/known_hosts") || shown.is_empty(),
        "{shown}"
    );
}
