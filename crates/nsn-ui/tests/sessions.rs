//! Saved sessions in the UI: the sidebar tree, Quick connect, the session,
//! folder and profile forms, the delete confirmation and the collapse shortcut.
//!
//! Fakes only: an in-memory catalogue, a tab source and a vault that answer
//! before they return. No threads, PTYs or sockets (`docs/09` ground rules).

use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};

use gpui::{
    Entity, FocusHandle, Focusable, KeyUpEvent, Keystroke, Role, TestAppContext, VisualTestContext,
};
use nsn_backend::{
    DeviceKeyAvailability, RecentConnection, SecretChange, SessionCatalogSnapshot, VaultFailure,
    VaultState,
};
use nsn_core::{
    BackendIdentity, ConnectTarget, CredentialKind, CredentialProfile, CredentialRef, Folder,
    Osc52Policy, Placement, SavedSession, Secret, SessionProtocol, TreeNode,
};
use nsn_ui::dialogs::{DeleteTarget, SessionDialog, VaultDialogKind};
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::{
    CatalogData, FailureKind, FolderDraft, ProfileDraft, SessionDraft, SessionsSource,
    SourceFailure, SourceReply,
};
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{
    ActionSet, ChromeAction, TabConnectionState, install_chrome, menu_tree, shortcut,
};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::vault_source::{VaultInfo, VaultReply, VaultSource};
use nsn_ui::widgets::{IconName, Modal};
use tokio::sync::oneshot;

const SKIN: Skin = Skin::Gnome;
const CANARY: &str = "nsn-t6-ui-password-canary";

fn theme() -> Theme {
    tokens(SKIN, Theme::dark())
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

fn press(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("keystroke"),
    });
    flush(cx);
}

// ----- fakes ---------------------------------------------------------------

struct OpenedTab {
    target: ConnectTarget,
    model: Arc<nsn_term::FairMutex<nsn_term::TerminalModel>>,
    commands: Receiver<TabCommand>,
    events: TabEventSender,
}

use std::sync::Arc;

#[derive(Default)]
struct FakeTabs {
    opened: RefCell<Vec<OpenedTab>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.opened.borrow_mut().push(OpenedTab {
            target: request.target,
            model: request.model,
            commands,
            events,
        });
        Ok(input)
    }
}

impl FakeTabs {
    fn targets(&self) -> Vec<ConnectTarget> {
        self.opened
            .borrow()
            .iter()
            .map(|tab| tab.target.clone())
            .collect()
    }
}

/// An in-memory catalogue and vault that answer at once.
#[derive(Default)]
struct FakeSessions {
    data: RefCell<CatalogData>,
    /// `(record id, what was stored)` of the fake vault.
    vault: RefCell<Vec<(String, String)>>,
    locked: Cell<bool>,
    next: Cell<u32>,
    /// What the sidebar asked the catalogue to do, in order.
    log: RefCell<Vec<String>>,
}

fn reply<T: Send + 'static>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (sender, receiver) = oneshot::channel();
    assert!(sender.send(value).is_ok());
    receiver
}

impl FakeSessions {
    fn new(data: CatalogData) -> Rc<Self> {
        Rc::new(Self {
            data: RefCell::new(data),
            ..Self::default()
        })
    }

    fn fresh_id(&self, prefix: &str) -> String {
        self.next.set(self.next.get() + 1);
        format!("{prefix}{}", self.next.get())
    }

    fn session(&self, id: &str) -> SavedSession {
        self.data
            .borrow()
            .snapshot
            .sessions
            .iter()
            .find(|session| session.id == id)
            .cloned()
            .expect("session")
    }
}

impl SessionsSource for FakeSessions {
    fn load(&self) -> SourceReply<CatalogData> {
        reply(Ok(self.data.borrow().clone()))
    }

    fn save_session(&self, id: Option<&str>, draft: SessionDraft) -> SourceReply<String> {
        let mut data = self.data.borrow_mut();
        let new_id = self.fresh_id("s");
        let existing = id.and_then(|id| {
            data.snapshot
                .sessions
                .iter_mut()
                .find(|session| session.id == id)
        });
        let session = if let Some(session) = existing {
            session
        } else {
            data.snapshot
                .sessions
                .push(saved(&new_id, &draft.name, None, "", 22));
            data.snapshot.sessions.last_mut().expect("pushed")
        };
        session.name = draft.name;
        session.folder_id = draft.folder_id;
        session.protocol = draft.protocol;
        session.host = Some(draft.host);
        session.port = draft.port.map(i64::from);
        session.serial_device = Some(draft.serial_device);
        session.serial_baud_rate = draft.serial_baud_rate.map(i64::from);
        session.serial_data_bits = Some(i64::from(draft.serial_data_bits));
        session.serial_parity = Some(draft.serial_parity);
        session.serial_stop_bits = Some(i64::from(draft.serial_stop_bits));
        session.serial_flow_control = Some(draft.serial_flow_control);
        session.credential_profile_id = draft.credential_profile_id;
        session.legacy_algorithms = draft.legacy_algorithms;
        session.keepalive_seconds = draft.keepalive_seconds;
        session.terminal_theme_id = draft.terminal_theme_id;
        session.scrollback_lines = draft.scrollback_lines;
        session.font_family = draft.font_family;
        session.font_size = draft.font_size;
        session.local_echo = draft.local_echo;
        session.auto_commands =
            nsn_ui::session_settings::encode_auto_commands(&draft.auto_commands);
        session.osc52_policy = draft.osc52_policy;
        session.protocol = draft.protocol;
        session.telnet_auto_login = draft.telnet_auto_login;
        session.console_host = draft.console_host;
        session.console_port = draft.console_port.map(i64::from);
        session.console_protocol = draft.console_protocol;
        session.console_profile_id = draft.console_profile_id;
        session.console_legacy_algorithms = draft.console_legacy_algorithms;
        session.console_wake_delay_ms = draft.console_wake_delay_ms;
        let saved_id = session.id.clone();
        reply(Ok(saved_id))
    }

    fn set_favorite(&self, id: &str, favorite: bool) -> SourceReply<()> {
        self.log
            .borrow_mut()
            .push(format!("favorite {id} {favorite}"));
        for session in &mut self.data.borrow_mut().snapshot.sessions {
            if session.id == id {
                session.favorite = favorite;
            }
        }
        reply(Ok(()))
    }

    fn rename(&self, node: TreeNode, name: &str) -> SourceReply<()> {
        let mut data = self.data.borrow_mut();
        match node {
            TreeNode::Session(id) => {
                for session in &mut data.snapshot.sessions {
                    if session.id == id {
                        name.clone_into(&mut session.name);
                    }
                }
            }
            TreeNode::Folder(id) => {
                for folder in &mut data.snapshot.folders {
                    if folder.id == id {
                        name.clone_into(&mut folder.name);
                    }
                }
            }
        }
        reply(Ok(()))
    }

    fn arrange(&self, placements: Vec<Placement>) -> SourceReply<()> {
        self.log
            .borrow_mut()
            .push(format!("arrange {}", placements.len()));
        let mut data = self.data.borrow_mut();
        for placement in placements {
            match placement.node {
                TreeNode::Session(id) => {
                    for session in &mut data.snapshot.sessions {
                        if session.id == id {
                            session.folder_id.clone_from(&placement.parent_id);
                            session.position = placement.position;
                        }
                    }
                }
                TreeNode::Folder(id) => {
                    for folder in &mut data.snapshot.folders {
                        if folder.id == id {
                            folder.parent_id.clone_from(&placement.parent_id);
                            folder.position = placement.position;
                        }
                    }
                }
            }
        }
        reply(Ok(()))
    }

    fn remove_recent(&self, key: &str) -> SourceReply<()> {
        self.data
            .borrow_mut()
            .snapshot
            .recents
            .retain(|recent| recent.key != key);
        reply(Ok(()))
    }

    fn duplicate_session(&self, id: &str) -> SourceReply<()> {
        let copy_id = self.fresh_id("s");
        let mut data = self.data.borrow_mut();
        if let Some(original) = data
            .snapshot
            .sessions
            .iter()
            .find(|session| session.id == id)
        {
            let mut copy = original.clone();
            copy.id = copy_id;
            copy.name = format!("{} (Copy)", original.name);
            copy.favorite = false;
            data.snapshot.sessions.push(copy);
        }
        reply(Ok(()))
    }

    fn delete_session(&self, id: &str) -> SourceReply<()> {
        self.data
            .borrow_mut()
            .snapshot
            .sessions
            .retain(|session| session.id != id);
        reply(Ok(()))
    }

    fn save_folder(&self, id: Option<&str>, draft: FolderDraft) -> SourceReply<()> {
        let mut data = self.data.borrow_mut();
        if let Some(folder) = id.and_then(|id| {
            data.snapshot
                .folders
                .iter_mut()
                .find(|folder| folder.id == id)
        }) {
            folder.name = draft.name;
            folder.parent_id = draft.parent_id;
        } else {
            let new_id = self.fresh_id("f");
            data.snapshot
                .folders
                .push(folder(&new_id, &draft.name, draft.parent_id.as_deref()));
        }
        reply(Ok(()))
    }

    fn delete_folder(&self, id: &str) -> SourceReply<()> {
        let mut data = self.data.borrow_mut();
        data.snapshot.folders.retain(|folder| folder.id != id);
        for session in &mut data.snapshot.sessions {
            if session.folder_id.as_deref() == Some(id) {
                session.folder_id = None;
            }
        }
        reply(Ok(()))
    }

    fn save_profile(&self, draft: ProfileDraft) -> SourceReply<()> {
        let stored = match &draft.secret {
            SecretChange::Password(secret) => Some(secret.expose_secret().clone()),
            SecretChange::KeyFile(path) => Some(format!("key:{}", path.display())),
            SecretChange::Keep | SecretChange::Clear => None,
        };
        if stored.is_some() && self.locked.get() {
            return reply(Err(SourceFailure {
                kind: FailureKind::VaultLocked,
                text: "Vault locked: unlock it".to_owned(),
            }));
        }
        let id = draft.id.clone().unwrap_or_else(|| self.fresh_id("p"));
        let record = stored.map(|secret| {
            let record = format!("record-{id}");
            self.vault.borrow_mut().push((record.clone(), secret));
            record
        });
        let mut data = self.data.borrow_mut();
        let profile = CredentialProfile {
            id: id.clone(),
            name: draft.name,
            kind: draft.kind,
            username: draft.username,
            vault_record_id: record,
            snmp_version: None,
            snmp_community_record_id: None,
            auto_commands: nsn_ui::session_settings::encode_auto_commands(&draft.auto_commands),
            jump_host_id: draft.jump_host_id,
            jump_session_id: draft.jump_session_id,
            certificate_public_key: draft.certificate_public_key,
            settings: draft.settings,
            created_at: 0,
            updated_at: 0,
        };
        match data.profiles.iter_mut().find(|existing| existing.id == id) {
            Some(existing) => *existing = profile,
            None => data.profiles.push(profile),
        }
        reply(Ok(()))
    }

    fn delete_profile(&self, id: &str) -> SourceReply<()> {
        self.data
            .borrow_mut()
            .profiles
            .retain(|profile| profile.id != id);
        reply(Ok(()))
    }
}

/// A vault whose unlock opens the fake catalogue's vault.
struct FakeVault {
    sessions: Rc<FakeSessions>,
    attempts: RefCell<Vec<String>>,
}

fn answered<T: Send + 'static>(value: Result<T, VaultFailure>) -> VaultReply<T> {
    let (sender, receiver) = oneshot::channel();
    assert!(sender.send(value).is_ok());
    receiver
}

impl VaultSource for FakeVault {
    fn info(&self) -> VaultReply<VaultInfo> {
        answered(Ok(VaultInfo {
            state: VaultState {
                exists: true,
                unlocked: !self.sessions.locked.get(),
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
        password: Secret<String>,
        _remember: bool,
    ) -> VaultReply<Option<VaultFailure>> {
        self.attempts
            .borrow_mut()
            .push(password.expose_secret().clone());
        self.sessions.locked.set(false);
        answered(Ok(None))
    }

    fn change_password(&self, _current: Secret<String>, _new: Secret<String>) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn set_remember(&self, _remember: bool) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn lock(&self) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn wipe(&self) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn watch(&self, _changes: EventSender<()>) {}
}

fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
    Folder {
        id: id.to_owned(),
        name: name.to_owned(),
        parent_id: parent.map(str::to_owned),
        position: 0,
        created_at: 0,
        updated_at: 0,
    }
}

fn saved(id: &str, name: &str, folder: Option<&str>, host: &str, port: i64) -> SavedSession {
    SavedSession {
        id: id.to_owned(),
        name: name.to_owned(),
        folder_id: folder.map(str::to_owned),
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some(host.to_owned()),
        port: Some(port),
        credential_profile_id: None,
        credential_override_id: None,
        jump_host_id: None,
        jump_session_id: None,
        jump_direct: false,
        cli_flavour: None,
        sftp_start_path: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: Some(10_000),
        local_echo: false,
        auto_reconnect: false,
        reconnect_delay: None,
        console_host: None,
        console_port: None,
        console_wake_delay_ms: None,
        console_protocol: None,
        console_profile_id: None,
        console_legacy_algorithms: false,
        telnet_auto_login: false,
        serial_device: None,
        serial_baud_rate: None,
        serial_data_bits: None,

        serial_parity: None,

        serial_stop_bits: None,
        serial_flow_control: None,

        legacy_algorithms: false,
        keepalive_seconds: None,
        auto_commands: None,
        osc52_policy: Osc52Policy::Disabled,
        log_to_file: false,
        record: false,
        agent_forwarding: false,
        favorite: false,
        created_at: 0,
        updated_at: 0,
    }
}

fn profile(id: &str, name: &str, kind: CredentialKind, user: Option<&str>) -> CredentialProfile {
    CredentialProfile {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        username: user.map(str::to_owned),
        vault_record_id: None,
        snmp_version: None,
        snmp_community_record_id: None,
        auto_commands: None,
        jump_host_id: None,
        jump_session_id: None,
        certificate_public_key: None,
        settings: nsn_core::ProfileSettings::default(),
        created_at: 0,
        updated_at: 0,
    }
}

/// A recent connection of the saved session `id`.
fn recent(id: &str, host: &str, port: u16) -> RecentConnection {
    RecentConnection {
        key: id.to_owned(),
        saved_session_id: Some(id.to_owned()),
        host: host.to_owned(),
        port,
        user: None,
        credential_profile_id: None,
        connected_at: 100,
    }
}

/// Two folders (one inside the other), three sessions, one recent and two profiles.
fn seeded() -> CatalogData {
    let mut themed = saved("s3", "lab-sw", Some("f1"), "10.1.1.5", 2222);
    themed.terminal_theme_id = Some("dracula".to_owned());
    CatalogData {
        snapshot: SessionCatalogSnapshot {
            folders: vec![folder("f1", "Lab", None), folder("f2", "Edge", Some("f1"))],
            sessions: vec![
                saved("s1", "core-rtr-01", None, "core.example.net", 22),
                saved("s2", "edge-fw", Some("f2"), "fw.example.net", 22),
                themed,
            ],
            recents: vec![recent("s1", "core.example.net", 22)],
            jump_hosts: Vec::new(),
        },
        profiles: vec![
            profile("p1", "Lab key", CredentialKind::Key, Some("netops")),
            profile("p2", "Agent", CredentialKind::Agent, None),
        ],
    }
}

struct Harness {
    shell: Entity<ShellView>,
    tabs: Rc<FakeTabs>,
    sessions: Rc<FakeSessions>,
    vault: Rc<FakeVault>,
}

fn harness(data: CatalogData, cx: &mut TestAppContext) -> (Harness, &mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let sessions = FakeSessions::new(data);
    let vault = Rc::new(FakeVault {
        sessions: Rc::clone(&sessions),
        attempts: RefCell::default(),
    });
    let (shell_tabs, shell_sessions, shell_vault) =
        (Rc::clone(&tabs), Rc::clone(&sessions), Rc::clone(&vault));
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            SKIN,
            theme(),
            ActionSet::local_shell(SKIN, false)
                .with_vault()
                .with_sessions(),
            shell_tabs,
            None,
            window,
            cx,
        );
        shell.set_vault_source(shell_vault, window, cx);
        shell.set_sessions_source(shell_sessions, window, cx);
        shell
    });
    flush(cx);
    (
        Harness {
            shell,
            tabs,
            sessions,
            vault,
        },
        cx,
    )
}

impl Harness {
    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn available(&self, cx: &mut VisualTestContext) -> ActionSet {
        self.shell.read_with(cx, ShellView::available_actions)
    }

    fn sidebar(&self, cx: &mut VisualTestContext) -> Entity<nsn_ui::skin::Sidebar> {
        self.shell
            .read_with(cx, |shell, _| shell.sidebar())
            .expect("the window has a catalogue")
    }

    fn rows(&self, cx: &mut VisualTestContext) -> Vec<(String, usize, Option<bool>)> {
        let sidebar = self.sidebar(cx);
        sidebar.read_with(cx, |sidebar, _| {
            sidebar
                .accessibility()
                .rows
                .iter()
                .map(|row| (row.label.to_string(), row.level, row.expanded))
                .collect()
        })
    }

    fn select(&self, id: &str, cx: &mut VisualTestContext) {
        let sidebar = self.sidebar(cx);
        sidebar.update(cx, |sidebar, cx| sidebar.select(id, cx));
        flush(cx);
    }

    fn focus_sidebar(&self, cx: &mut VisualTestContext) {
        let sidebar = self.sidebar(cx);
        let handle = sidebar.read_with(cx, |sidebar, _| sidebar.focus_handle());
        cx.update(|window, app| window.focus(&handle, app));
        flush(cx);
    }
}

fn confirm(modal: &Entity<Modal>, cx: &mut VisualTestContext) {
    modal.update_in(cx, Modal::confirm);
    flush(cx);
}

fn focused_is(handle: &FocusHandle, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| handle.is_focused(window))
}

fn set_text(field: &Entity<nsn_ui::widgets::TextField>, text: &str, cx: &mut VisualTestContext) {
    field.update(cx, |field, cx| field.set_text(text, cx));
}

// ----- sidebar -------------------------------------------------------------

#[gpui::test]
fn an_empty_catalogue_shows_the_sidebar_with_its_empty_state(cx: &mut TestAppContext) {
    let (h, cx) = harness(CatalogData::default(), cx);
    let sidebar = h.sidebar(cx);
    assert!(!sidebar.read_with(cx, |sidebar, _| sidebar.has_rows()));
    // The sidebar shows, with its empty state, and can be hidden (docs/06 §10).
    assert!(h.shell.read_with(cx, ShellView::sidebar_shown));
    let available = h.available(cx);
    assert!(available.contains(ChromeAction::ToggleSidebar));
    // Without rows there is nothing to edit or delete; creating still works.
    assert!(!available.contains(ChromeAction::EditSelection));
    assert!(!available.contains(ChromeAction::DeleteSelection));
    for action in [
        ChromeAction::QuickConnect,
        ChromeAction::NewSession,
        ChromeAction::NewFolder,
        ChromeAction::NewProfile,
    ] {
        assert!(available.contains(action), "{action:?}");
    }
}

#[gpui::test]
fn the_empty_sidebar_offers_new_session_and_quick_connect(cx: &mut TestAppContext) {
    let (h, cx) = harness(CatalogData::default(), cx);
    let new_session = cx
        .debug_bounds("button: New Session…")
        .expect("the empty state's New Session button");
    cx.simulate_click(new_session.center(), gpui::Modifiers::none());
    flush(cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.session_dialog().is_some()),
        "New Session opens the session form"
    );
    press("escape", cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.session_dialog().is_none())
    );
    let quick = cx
        .debug_bounds("button: Quick Connect…")
        .expect("the empty state's Quick Connect button");
    cx.simulate_click(quick.center(), gpui::Modifiers::none());
    flush(cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.quick_connect_dialog().is_some()),
        "Quick Connect opens its modal"
    );
}

#[gpui::test]
fn every_row_has_a_leading_mark_and_sessions_show_their_state(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    let marks = |cx: &mut VisualTestContext| {
        h.sidebar(cx).read_with(cx, |sidebar, _| {
            sidebar
                .accessibility()
                .rows
                .into_iter()
                .map(|row| (row.label.to_string(), row.icon, row.state))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        marks(cx),
        [
            // The Recent section comes first.
            ("core-rtr-01".to_owned(), Some(IconName::Idle), None),
            ("Lab".to_owned(), Some(IconName::ChevronDown), None),
            ("Edge".to_owned(), Some(IconName::ChevronDown), None),
            ("edge-fw".to_owned(), Some(IconName::Idle), None),
            ("lab-sw".to_owned(), Some(IconName::Idle), None),
            ("core-rtr-01".to_owned(), Some(IconName::Idle), None),
            ("Lab key (key)".to_owned(), Some(IconName::Key), None),
            ("Agent (agent)".to_owned(), Some(IconName::Key), None),
        ]
    );
    // Opening a session shows its state on its rows, in the tree and in Recent.
    h.select("session:s1", cx);
    h.focus_sidebar(cx);
    press("enter", cx);
    let opened = h.tabs.opened.borrow().len() - 1;
    assert!(
        h.tabs.opened.borrow()[opened]
            .events
            .send(TabEvent::Running)
    );
    flush(cx);
    let core = marks(cx)
        .into_iter()
        .filter(|(label, _, _)| label == "core-rtr-01")
        .collect::<Vec<_>>();
    let connected = (
        "core-rtr-01".to_owned(),
        Some(IconName::Ok),
        Some(TabConnectionState::Connected),
    );
    assert_eq!(core, [connected.clone(), connected]);
}

#[gpui::test]
fn the_tree_exposes_roles_names_levels_and_expanded_state(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    let sidebar = h.sidebar(cx);
    let tree = sidebar.read_with(cx, |sidebar, _| sidebar.accessibility());
    assert!(tree.visible);
    assert_eq!(tree.role, Role::Tree);
    assert!(tree.rows.iter().all(|row| row.role == Role::TreeItem));
    let shown = tree
        .rows
        .iter()
        .map(|row| (row.label.as_str(), row.level, row.expanded))
        .collect::<Vec<_>>();
    assert_eq!(
        shown,
        [
            // The Recent section lists the session first, and the tree again.
            ("core-rtr-01", 1, None),
            ("Lab", 1, Some(true)),
            ("Edge", 2, Some(true)),
            ("edge-fw", 3, None),
            ("lab-sw", 2, None),
            ("core-rtr-01", 1, None),
            ("Lab key (key)", 1, None),
            ("Agent (agent)", 1, None),
        ]
    );
    assert_eq!(
        (tree.rows[2].position_in_set, tree.rows[2].size_of_set),
        (1, 2)
    );
    assert!(h.shell.read_with(cx, ShellView::sidebar_shown));
}

#[gpui::test]
fn arrows_move_enter_opens_and_enter_on_a_folder_toggles(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.focus_sidebar(cx);
    // Down selects the first row, the recent session, and again the "Lab"
    // folder; Enter closes it.
    press("down", cx);
    press("down", cx);
    assert_eq!(
        h.sidebar(cx)
            .read_with(cx, |s, _| s.selected().map(ToString::to_string)),
        Some("folder:f1".to_owned())
    );
    press("enter", cx);
    assert_eq!(
        h.rows(cx)
            .iter()
            .map(|row| row.0.as_str())
            .collect::<Vec<_>>(),
        [
            "core-rtr-01",
            "Lab",
            "core-rtr-01",
            "Lab key (key)",
            "Agent (agent)"
        ]
    );
    assert!(h.tabs.targets().len() == 1, "a folder does not open a tab");
    // Down to the session, Enter opens it as a saved target and focuses its tab.
    press("down", cx);
    press("enter", cx);
    assert_eq!(
        h.tabs.targets().last(),
        Some(&ConnectTarget::Saved {
            backend: BackendIdentity::Local,
            id: "s1".to_owned()
        })
    );
    let strip = h.shell.read_with(cx, |shell, _| shell.tab_strip());
    let title = strip.read_with(cx, |strip, _| {
        strip.active_tab().map(|tab| tab.title.to_string())
    });
    assert_eq!(title.as_deref(), Some("core-rtr-01"));
    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("terminal");
    let focus = terminal.read_with(cx, Focusable::focus_handle);
    assert!(focused_is(&focus, cx), "the new tab has the keyboard");
}

#[gpui::test]
fn a_recent_row_opens_the_same_session(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.select("recent:s1", cx);
    h.focus_sidebar(cx);
    press("enter", cx);
    assert_eq!(
        h.tabs.targets().last(),
        Some(&ConnectTarget::Saved {
            backend: BackendIdentity::Local,
            id: "s1".to_owned()
        })
    );
}

#[gpui::test]
fn a_session_theme_colours_its_terminal(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.select("session:s3", cx);
    h.focus_sidebar(cx);
    press("enter", cx);
    let model = h.tabs.opened.borrow().last().expect("tab").model.clone();
    assert_eq!(model.lock().theme().id, "dracula");
    let plain = h.tabs.opened.borrow().first().expect("tab").model.clone();
    assert_ne!(plain.lock().theme().id, "dracula");
}

#[gpui::test]
fn edit_and_delete_follow_the_selection(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    let none = h.available(cx);
    assert!(!none.contains(ChromeAction::EditSelection));
    assert!(!none.contains(ChromeAction::DeleteSelection));
    assert!(none.contains(ChromeAction::ToggleSidebar));
    h.select("session:s1", cx);
    let session = h.available(cx);
    assert!(session.contains(ChromeAction::EditSelection));
    assert!(session.contains(ChromeAction::DeleteSelection));
    h.select("folder:f1", cx);
    assert!(h.available(cx).contains(ChromeAction::DeleteSelection));
}

// ----- Quick connect -------------------------------------------------------

#[gpui::test]
fn quick_connect_refuses_bad_input_and_opens_nothing(cx: &mut TestAppContext) {
    let (h, cx) = harness(CatalogData::default(), cx);
    h.perform(ChromeAction::QuickConnect, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.quick_connect_dialog())
        .expect("the modal is open");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let host = dialog.read_with(cx, |dialog, _| dialog.host_field());
    let host_focus = host.read_with(cx, Focusable::focus_handle);
    assert!(focused_is(&host_focus, cx), "the host field has the cursor");

    confirm(&modal, cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.error()).as_deref(),
        Some("Enter a host name or address.")
    );
    set_text(&host, "core router", cx);
    confirm(&modal, cx);
    assert!(
        dialog
            .read_with(cx, |d, _| d.error())
            .expect("error")
            .contains("no spaces")
    );

    set_text(&host, "10.0.0.1", cx);
    let port = dialog.read_with(cx, |dialog, _| dialog.port_field());
    for bad in ["0", "65536", "ssh"] {
        set_text(&port, bad, cx);
        confirm(&modal, cx);
        assert_eq!(
            dialog.read_with(cx, |d, _| d.error()).as_deref(),
            Some("The port is a number from 1 to 65535."),
            "{bad}"
        );
    }
    assert!(
        modal.read_with(cx, |modal, _| modal.is_open()),
        "a refusal stays in the modal"
    );
    assert_eq!(h.tabs.targets().len(), 1, "only the first local shell");
}

#[gpui::test]
fn quick_connect_opens_the_ad_hoc_target_with_its_user(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.perform(ChromeAction::QuickConnect, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.quick_connect_dialog())
        .expect("open");
    let (host, port, user) =
        dialog.read_with(cx, |d, _| (d.host_field(), d.port_field(), d.user_field()));
    // Type through the keyboard path once: the host field has focus.
    cx.simulate_input("fw.example.net");
    flush(cx);
    assert_eq!(
        host.read_with(cx, |f, _| f.text().to_owned()),
        "fw.example.net"
    );
    set_text(&port, "2200", cx);
    set_text(&user, " admin ", cx);
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    confirm(&modal, cx);

    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.quick_connect_dialog().is_none())
    );
    assert_eq!(
        h.tabs.targets().last(),
        Some(&ConnectTarget::Ssh {
            backend: BackendIdentity::Local,
            host: "fw.example.net".to_owned(),
            port: 2200,
            user: Some("admin".to_owned()),
            credential: None,
        })
    );
    let strip = h.shell.read_with(cx, |shell, _| shell.tab_strip());
    let title = strip.read_with(cx, |strip, _| {
        strip.active_tab().map(|tab| tab.title.to_string())
    });
    // The tab is named by the host; the header's subtitle adds the user and port.
    assert_eq!(title.as_deref(), Some("fw.example.net"));
    let (heading, subtitle) = h.shell.read_with(cx, ShellView::heading);
    assert_eq!(heading.as_ref(), "fw.example.net");
    assert!(
        subtitle.starts_with("SSH \u{b7} admin@fw.example.net:2200"),
        "{subtitle}"
    );
}

#[gpui::test]
fn quick_connect_opens_a_serial_target_when_serial_is_chosen(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    let serial = Rc::new(nsn_ui::serial_source::FakeSerialPortSource::seeded());
    let ports = nsn_ui::serial_source::FakeSerialPortSource::seeded_list();
    h.shell.update_in(cx, |shell, _window, _cx| {
        shell.set_serial_source(serial, ports);
    });
    h.perform(ChromeAction::QuickConnect, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.quick_connect_dialog())
        .expect("open");
    let protocol = dialog.read_with(cx, |d, _| d.protocol_picker());
    protocol.update(cx, |picker, cx| picker.choose("serial", cx));
    let device = dialog.read_with(cx, |d, _| d.serial_device_picker());
    assert_eq!(
        device.read_with(cx, |picker, _| picker.selected().to_owned()),
        "/dev/ttyUSB0"
    );
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert_eq!(
        h.tabs.targets().last(),
        Some(&ConnectTarget::Serial {
            backend: BackendIdentity::Local,
            device: "/dev/ttyUSB0".to_owned(),
            baud_rate: 9_600,
            data_bits: 8,
            parity: nsn_core::SerialParity::None,
            stop_bits: 1,
            flow_control: nsn_core::SerialFlowControl::None,
        })
    );
    let title = h
        .shell
        .read_with(cx, |shell, _| shell.tab_strip())
        .read_with(cx, |strip, _| {
            strip.active_tab().map(|tab| tab.title.to_string())
        });
    assert_eq!(title.as_deref(), Some("/dev/ttyUSB0"));
}

#[gpui::test]
fn quick_connect_can_use_a_key_profile_and_defaults_the_port(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.perform(ChromeAction::QuickConnect, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.quick_connect_dialog())
        .expect("open");
    let picker = dialog.read_with(cx, |d, _| d.auth_picker());
    let labels = picker.read_with(cx, |picker, _| {
        picker
            .options()
            .iter()
            .map(|o| o.label.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        labels,
        [
            "Ask for a password",
            "Lab key (key from the vault)",
            "Agent (SSH agent)"
        ]
    );
    picker.update(cx, |picker, cx| picker.choose("p1", cx));
    let host = dialog.read_with(cx, |d, _| d.host_field());
    set_text(&host, "core.example.net", cx);
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    confirm(&modal, cx);
    assert_eq!(
        h.tabs.targets().last(),
        Some(&ConnectTarget::Ssh {
            backend: BackendIdentity::Local,
            host: "core.example.net".to_owned(),
            port: 22,
            user: None,
            credential: Some(CredentialRef::from("p1")),
        })
    );
}

#[gpui::test]
fn the_new_tab_has_the_keyboard_again_after_its_prompt_is_answered(cx: &mut TestAppContext) {
    let (h, cx) = harness(CatalogData::default(), cx);
    h.perform(ChromeAction::QuickConnect, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.quick_connect_dialog())
        .expect("open");
    let host = dialog.read_with(cx, |d, _| d.host_field());
    set_text(&host, "10.9.9.9", cx);
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    confirm(&modal, cx);

    let (respond, _answers) = tokio::sync::mpsc::channel::<Secret<String>>(1);
    let prompt = nsn_backend::SecretPrompt {
        kind: nsn_backend::SecretPromptKind::Password,
        message: "Password for admin@10.9.9.9".to_owned(),
        echo: false,
        respond,
    };
    assert!(
        h.tabs.opened.borrow()[1]
            .events
            .send(nsn_ui::shell::TabEvent::Prompt(nsn_ui::shell::TabPrompt(
                nsn_backend::SessionPrompt::Secret(prompt)
            )))
    );
    flush(cx);
    let secret = h
        .shell
        .read_with(cx, |shell, _| shell.secret_dialog())
        .expect("the password prompt is open");
    let field = secret.read_with(cx, |d, _| d.field());
    set_text(&field, "pw", cx);
    let secret_modal = secret.read_with(cx, |d, _| d.modal());
    confirm(&secret_modal, cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.secret_dialog().is_none())
    );

    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("terminal");
    let focus = terminal.read_with(cx, Focusable::focus_handle);
    assert!(
        focused_is(&focus, cx),
        "the terminal of the new tab has the keyboard"
    );
}

// ----- session form --------------------------------------------------------

#[gpui::test]
fn a_new_session_is_saved_through_the_catalogue_and_shows_in_the_tree(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.select("folder:f2", cx);
    h.perform(ChromeAction::NewSession, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    assert_eq!(
        dialog.read_with(cx, |d, _| d.editing().map(str::to_owned)),
        None
    );
    let folder = dialog.read_with(cx, |d, _| d.folder_picker());
    assert_eq!(
        folder.read_with(cx, |picker, _| picker.selected().to_owned()),
        "f2",
        "a new session starts in the selected folder"
    );
    let (name, host, keepalive) = dialog.read_with(cx, |d, _| {
        (d.name_field(), d.host_field(), d.keepalive_field())
    });
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());

    // Each missing or bad value is refused in the modal.
    confirm(&modal, cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.error()).as_deref(),
        Some("Give the session a name.")
    );
    set_text(&name, "dist-sw-02", cx);
    confirm(&modal, cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.error()).as_deref(),
        Some("Enter a host name or address.")
    );
    set_text(&host, "dist.example.net", cx);
    set_text(&keepalive, "soon", cx);
    confirm(&modal, cx);
    assert!(
        dialog
            .read_with(cx, |d, _| d.error())
            .expect("error")
            .contains("keepalive")
    );
    set_text(&keepalive, "30", cx);
    dialog.update(cx, SessionDialog::toggle_legacy_algorithms);
    dialog
        .read_with(cx, |d, _| d.auth_picker())
        .update(cx, |picker, cx| picker.choose("p2", cx));
    dialog
        .read_with(cx, |d, _| d.theme_picker())
        .update(cx, |picker, cx| picker.choose("nord", cx));
    confirm(&modal, cx);

    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.session_dialog().is_none())
    );
    let created = h
        .sessions
        .data
        .borrow()
        .snapshot
        .sessions
        .iter()
        .find(|session| session.name == "dist-sw-02")
        .cloned()
        .expect("saved");
    assert_eq!(created.folder_id.as_deref(), Some("f2"));
    assert_eq!(created.host.as_deref(), Some("dist.example.net"));
    assert_eq!(created.port, None);
    assert_eq!(created.keepalive_seconds, Some(30));
    assert!(created.legacy_algorithms);
    assert_eq!(created.credential_profile_id.as_deref(), Some("p2"));
    assert_eq!(created.terminal_theme_id.as_deref(), Some("nord"));
    let rows = h.rows(cx);
    assert!(
        rows.iter().any(|row| row.0 == "dist-sw-02" && row.1 == 3),
        "{rows:?}"
    );
    let status = h.shell.read_with(cx, ShellView::status_text);
    assert!(status.contains("Saved session dist-sw-02"), "{status}");
}

#[gpui::test]
fn a_serial_session_is_saved_with_its_settings_and_refuses_a_missing_device(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(CatalogData::default(), cx);
    // Seed the serial source the window keeps for the forms.
    let serial = Rc::new(nsn_ui::serial_source::FakeSerialPortSource::seeded());
    let ports = nsn_ui::serial_source::FakeSerialPortSource::seeded_list();
    h.shell.update_in(cx, |shell, _window, _cx| {
        shell.set_serial_source(serial, ports.clone());
    });
    h.perform(ChromeAction::NewSession, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    // Choose Serial: the General page drops Host and Port, and the Serial
    // page holds the line settings.
    let protocol = dialog.read_with(cx, |d, _| d.protocol_picker());
    protocol.update(cx, |picker, cx| picker.choose("serial", cx));
    assert!(dialog.read_with(cx, SessionDialog::is_serial_session));
    let device = dialog.read_with(cx, |d, _| d.serial_device_picker());
    assert_eq!(
        device.read_with(cx, |picker, _| picker.selected().to_owned()),
        "/dev/ttyUSB0",
        "the first seeded port is chosen"
    );
    let modal = dialog.read_with(cx, |d, _| d.modal());
    let name = dialog.read_with(cx, |d, _| d.name_field());
    set_text(&name, "console-01", cx);
    confirm(&modal, cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.session_dialog().is_none()),
        "a valid serial session saves"
    );
    let created = h
        .sessions
        .data
        .borrow()
        .snapshot
        .sessions
        .iter()
        .find(|session| session.name == "console-01")
        .cloned()
        .expect("saved");
    assert_eq!(created.protocol, SessionProtocol::Serial);
    assert_eq!(created.serial_device.as_deref(), Some("/dev/ttyUSB0"));
    assert_eq!(created.serial_baud_rate, Some(9_600));
    assert_eq!(created.serial_data_bits, Some(8));
    assert_eq!(created.serial_parity, Some(nsn_core::SerialParity::None));
    assert_eq!(created.serial_stop_bits, Some(1));
    assert_eq!(
        created.serial_flow_control,
        Some(nsn_core::SerialFlowControl::None)
    );
}

#[gpui::test]
fn editing_a_session_round_trips_its_fields(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.select("session:s3", cx);
    h.perform(ChromeAction::EditSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    assert_eq!(
        dialog
            .read_with(cx, |d, _| d.editing().map(str::to_owned))
            .as_deref(),
        Some("s3")
    );
    let (name, host, port, theme_picker, folder) = dialog.read_with(cx, |d, _| {
        (
            d.name_field(),
            d.host_field(),
            d.port_field(),
            d.theme_picker(),
            d.folder_picker(),
        )
    });
    assert_eq!(name.read_with(cx, |f, _| f.text().to_owned()), "lab-sw");
    assert_eq!(host.read_with(cx, |f, _| f.text().to_owned()), "10.1.1.5");
    assert_eq!(port.read_with(cx, |f, _| f.text().to_owned()), "2222");
    assert_eq!(
        theme_picker.read_with(cx, |p, _| p.selected().to_owned()),
        "dracula"
    );
    assert_eq!(folder.read_with(cx, |p, _| p.selected().to_owned()), "f1");

    set_text(&name, "lab-sw-renamed", cx);
    set_text(&port, "", cx);
    folder.update(cx, |picker, cx| picker.choose("", cx));
    theme_picker.update(cx, |picker, cx| picker.choose("", cx));
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    confirm(&modal, cx);

    let session = h.sessions.session("s3");
    assert_eq!(session.name, "lab-sw-renamed");
    assert_eq!(session.port, None);
    assert_eq!(session.folder_id, None);
    assert_eq!(session.terminal_theme_id, None);
    assert_eq!(
        h.sessions.data.borrow().snapshot.sessions.len(),
        3,
        "edited, not copied"
    );
}

#[gpui::test]
fn a_typed_but_unsaved_form_asks_before_it_is_discarded(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.perform(ChromeAction::NewSession, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    let name = dialog.read_with(cx, |d, _| d.name_field());
    set_text(&name, "half typed", cx);
    flush(cx);
    press("escape", cx);
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    assert!(
        modal.read_with(cx, |m, _| m.discard_pending()),
        "Keep editing is offered first"
    );
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.session_dialog().is_some())
    );
}

// ----- folder form and picker ----------------------------------------------

#[gpui::test]
fn the_folder_picker_lists_paths_and_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.perform(ChromeAction::NewSession, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    let picker = dialog.read_with(cx, |d, _| d.folder_picker());
    let labels = picker.read_with(cx, |p, _| {
        p.options()
            .iter()
            .map(|o| o.label.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(labels, ["No folder", "Lab", "Lab / Edge"]);
    assert_eq!(
        picker.read_with(cx, |p, _| p.selected_label().to_owned()),
        "No folder"
    );

    // Open the popover from the keyboard: focus the anchor, Enter.
    let popover = picker.read_with(cx, |p, _| p.popover());
    let anchor = popover.read_with(cx, |p, _| p.anchor_focus_handle());
    cx.update(|window, app| window.focus(&anchor, app));
    flush(cx);
    press("enter", cx);
    assert!(popover.read_with(cx, |p, _| p.is_open()));
    assert!(popover.read_with(cx, |p, _| p.accessibility().expanded));
    // First item has focus; Down moves to "Lab"; Enter chooses it.
    assert_eq!(
        cx.update(|window, app| popover.read(app).focused_item(window)),
        Some(0)
    );
    press("down", cx);
    press("enter", cx);
    assert!(!popover.read_with(cx, |p, _| p.is_open()));
    assert_eq!(picker.read_with(cx, |p, _| p.selected().to_owned()), "f1");
    assert_eq!(
        picker.read_with(cx, |p, _| p.selected_label().to_owned()),
        "Lab"
    );
    assert!(focused_is(&anchor, cx), "focus returns to the anchor");

    // Escape closes the popover and keeps the modal open.
    press("enter", cx);
    assert!(popover.read_with(cx, |p, _| p.is_open()));
    press("escape", cx);
    assert!(!popover.read_with(cx, |p, _| p.is_open()));
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.session_dialog().is_some())
    );
    assert!(focused_is(&anchor, cx));

    // Tab closes the list first and leaves the form where it was.
    press("enter", cx);
    assert!(popover.read_with(cx, |p, _| p.is_open()));
    press("tab", cx);
    assert!(!popover.read_with(cx, |p, _| p.is_open()));
    assert!(focused_is(&anchor, cx));
}

#[gpui::test]
fn a_folder_cannot_be_moved_into_itself_and_new_folders_save(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.select("folder:f1", cx);
    h.perform(ChromeAction::EditSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.folder_dialog())
        .expect("open");
    let parent = dialog.read_with(cx, |d, _| d.parent_picker());
    let labels = parent.read_with(cx, |p, _| {
        p.options()
            .iter()
            .map(|o| o.label.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(labels, ["Top level"], "Lab and Lab / Edge are left out");
    let modal = dialog.read_with(cx, |d, _| d.modal());
    modal.update_in(cx, Modal::dismiss);
    flush(cx);

    h.perform(ChromeAction::NewFolder, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.folder_dialog())
        .expect("open");
    let (name, parent) = dialog.read_with(cx, |d, _| (d.name_field(), d.parent_picker()));
    assert_eq!(
        parent.read_with(cx, |p, _| p.selected().to_owned()),
        "f1",
        "a new folder starts under the selected one"
    );
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.error()).as_deref(),
        Some("Give the folder a name.")
    );
    set_text(&name, "Core", cx);
    confirm(&modal, cx);
    let folders = h.sessions.data.borrow().snapshot.folders.clone();
    let created = folders.iter().find(|f| f.name == "Core").expect("created");
    assert_eq!(created.parent_id.as_deref(), Some("f1"));
}

// ----- delete --------------------------------------------------------------

#[gpui::test]
fn delete_asks_first_opens_on_cancel_and_deletes_only_on_confirm(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.select("session:s1", cx);
    h.perform(ChromeAction::DeleteSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.delete_dialog())
        .expect("open");
    assert_eq!(
        dialog.read_with(cx, |d, _| d.targets().to_vec()),
        [DeleteTarget::Session {
            id: "s1".to_owned(),
            name: "core-rtr-01".to_owned()
        }]
    );
    let modal = dialog.read_with(cx, |d, _| d.modal());
    let accessibility = modal.read_with(cx, |m, _| m.accessibility());
    assert_eq!(accessibility.role, Role::AlertDialog);
    assert_eq!(accessibility.label.as_str(), "Delete session core-rtr-01?");
    let cancel = modal.read_with(cx, |m, _| m.initial_focus_handle());
    assert!(focused_is(&cancel, cx), "Cancel is focused");
    let confirm_button = modal
        .read_with(cx, |m, _| m.confirm_focus_handle())
        .expect("a confirm button");
    assert!(!focused_is(&confirm_button, cx));

    // Enter activates the focused Cancel only.
    press("enter", cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.delete_dialog().is_none())
    );
    assert_eq!(h.sessions.data.borrow().snapshot.sessions.len(), 3);

    // The Delete key on the focused tree asks again; confirming deletes.
    h.focus_sidebar(cx);
    press("delete", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.delete_dialog())
        .expect("open again");
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert_eq!(h.sessions.data.borrow().snapshot.sessions.len(), 2);
    assert!(
        h.rows(cx).iter().all(|row| row.0 != "core-rtr-01"),
        "gone from both sections"
    );
}

#[gpui::test]
fn deleting_a_folder_and_a_profile_confirm_their_consequences(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.select("folder:f2", cx);
    h.perform(ChromeAction::DeleteSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.delete_dialog())
        .expect("open");
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert!(
        h.sessions
            .data
            .borrow()
            .snapshot
            .folders
            .iter()
            .all(|f| f.id != "f2")
    );
    let rows = h.rows(cx);
    assert!(
        rows.iter().any(|row| row.0 == "edge-fw" && row.1 == 1),
        "moved to the top level: {rows:?}"
    );

    h.select("profile:p2", cx);
    h.perform(ChromeAction::DeleteSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.delete_dialog())
        .expect("open");
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert_eq!(h.sessions.data.borrow().profiles.len(), 1);
}

// ----- credential profiles -------------------------------------------------

#[gpui::test]
fn a_profile_password_goes_to_the_vault_and_never_into_the_catalogue(cx: &mut TestAppContext) {
    let (h, cx) = harness(CatalogData::default(), cx);
    h.perform(ChromeAction::NewProfile, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open");
    let (name, user, password) = dialog.read_with(cx, |d, _| {
        (d.name_field(), d.user_field(), d.password_field())
    });
    assert!(password.read_with(cx, |field, _| field.is_masked()));
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.error()).as_deref(),
        Some("Give the profile a name.")
    );
    set_text(&name, "Lab routers", cx);
    set_text(&user, "netops", cx);
    set_text(&password, CANARY, cx);
    confirm(&modal, cx);

    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.profile_dialog().is_none())
    );
    assert_eq!(
        *h.sessions.vault.borrow(),
        [("record-p1".to_owned(), CANARY.to_owned())],
        "the secret went to the vault"
    );
    let catalogue = format!("{:?}", h.sessions.data.borrow());
    assert!(
        !catalogue.contains(CANARY),
        "the catalogue holds a reference only"
    );
    let saved = h.sessions.data.borrow().profiles[0].clone();
    assert_eq!(saved.vault_record_id.as_deref(), Some("record-p1"));
    assert_eq!(saved.username.as_deref(), Some("netops"));
    assert_eq!(
        password.read_with(cx, |field, _| field.text().to_owned()),
        "",
        "the field is wiped"
    );
    // The sidebar lists it under Credentials, without the secret.
    assert!(
        h.rows(cx)
            .iter()
            .any(|row| row.0 == "Lab routers (password)")
    );
}

#[gpui::test]
fn saving_a_secret_with_the_vault_locked_uses_the_unlock_flow_and_retries(cx: &mut TestAppContext) {
    let (h, cx) = harness(CatalogData::default(), cx);
    h.sessions.locked.set(true);
    h.perform(ChromeAction::NewProfile, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open");
    let (name, password) = dialog.read_with(cx, |d, _| (d.name_field(), d.password_field()));
    set_text(&name, "Locked", cx);
    set_text(&password, CANARY, cx);
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);

    // The form waits behind the Unlock modal; nothing was saved.
    assert!(
        h.sessions.data.borrow().profiles.is_empty(),
        "nothing was saved"
    );
    let unlock = h
        .shell
        .read_with(cx, |shell, _| shell.vault_dialog())
        .expect("the vault modal is open");
    assert_eq!(
        unlock.read_with(cx, |d, _| d.kind()),
        VaultDialogKind::Unlock
    );
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.profile_dialog().is_none())
    );
    let field = unlock.read_with(cx, |d, _| d.password_field());
    set_text(&field, "master password 1234", cx);
    let unlock_modal = unlock.read_with(cx, |d, _| d.modal());
    confirm(&unlock_modal, cx);

    // Unlocked: the form is back and saved again with the typed password.
    assert_eq!(*h.vault.attempts.borrow(), ["master password 1234"]);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.vault_dialog().is_none())
    );
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.profile_dialog().is_none())
    );
    assert_eq!(
        *h.sessions.vault.borrow(),
        [("record-p1".to_owned(), CANARY.to_owned())]
    );
    assert_eq!(h.sessions.data.borrow().profiles.len(), 1);
}

#[gpui::test]
fn cancelling_the_unlock_returns_to_the_form_with_a_message(cx: &mut TestAppContext) {
    let (h, cx) = harness(CatalogData::default(), cx);
    h.sessions.locked.set(true);
    h.perform(ChromeAction::NewProfile, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open");
    let (name, password) = dialog.read_with(cx, |d, _| (d.name_field(), d.password_field()));
    set_text(&name, "Locked", cx);
    set_text(&password, "x", cx);
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    press("escape", cx);
    let back = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("the form is back");
    assert!(
        back.read_with(cx, |d, _| d.error())
            .expect("a message")
            .contains("locked")
    );
    assert!(
        h.sessions.data.borrow().profiles.is_empty(),
        "nothing was saved"
    );
    assert_eq!(
        password.read_with(cx, |f, _| f.text().to_owned()),
        "x",
        "typed input is kept"
    );
}

#[gpui::test]
fn key_and_agent_profiles_choose_their_own_fields(cx: &mut TestAppContext) {
    let (h, cx) = harness(CatalogData::default(), cx);
    h.perform(ChromeAction::NewProfile, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open");
    let (name, kind, key_file) = dialog.read_with(cx, |d, _| {
        (d.name_field(), d.kind_picker(), d.key_file_field())
    });
    set_text(&name, "Key", cx);
    kind.update(cx, |picker, cx| picker.choose("key", cx));
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.error()).as_deref(),
        Some("Choose the private key file to import.")
    );
    set_text(&key_file, "/home/me/.ssh/id_ed25519", cx);
    confirm(&modal, cx);
    assert_eq!(
        *h.sessions.vault.borrow(),
        [(
            "record-p1".to_owned(),
            "key:/home/me/.ssh/id_ed25519".to_owned()
        )]
    );
    assert_eq!(
        h.sessions.data.borrow().profiles[0].kind,
        CredentialKind::Key
    );

    h.perform(ChromeAction::NewProfile, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open");
    let (name, kind) = dialog.read_with(cx, |d, _| (d.name_field(), d.kind_picker()));
    set_text(&name, "Agent", cx);
    kind.update(cx, |picker, cx| picker.choose("agent", cx));
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert_eq!(
        h.sessions.data.borrow().profiles[1].kind,
        CredentialKind::Agent
    );
    assert_eq!(
        h.sessions.vault.borrow().len(),
        1,
        "an agent profile stores nothing"
    );
}

#[gpui::test]
fn editing_a_profile_without_a_new_secret_keeps_the_old_one(cx: &mut TestAppContext) {
    let mut data = CatalogData::default();
    let mut existing = profile("p1", "Old", CredentialKind::Password, Some("a"));
    existing.vault_record_id = Some("record-p1".to_owned());
    data.profiles.push(existing);
    let (h, cx) = harness(data, cx);
    h.select("profile:p1", cx);
    h.focus_sidebar(cx);
    // Enter on a credential row opens its editor.
    press("enter", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open");
    let (name, password) = dialog.read_with(cx, |d, _| (d.name_field(), d.password_field()));
    assert_eq!(name.read_with(cx, |f, _| f.text().to_owned()), "Old");
    set_text(&name, "Renamed", cx);
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    assert_eq!(password.read_with(cx, |f, _| f.text().to_owned()), "");
    assert!(
        h.sessions.vault.borrow().is_empty(),
        "nothing was written to the vault"
    );
}

// ----- collapse and menus --------------------------------------------------

#[gpui::test]
fn the_collapse_shortcut_hides_and_shows_the_sidebar(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    cx.update(|_, app| {
        install_chrome(
            app,
            SKIN,
            &ActionSet::local_shell(SKIN, false)
                .with_vault()
                .with_sessions(),
        )
        .expect("chrome installs");
    });
    h.focus_sidebar(cx);
    assert!(h.shell.read_with(cx, ShellView::sidebar_shown));
    cx.simulate_keystrokes("ctrl-b");
    flush(cx);
    assert!(!h.shell.read_with(cx, ShellView::sidebar_shown));
    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("terminal");
    let focus = terminal.read_with(cx, Focusable::focus_handle);
    assert!(focused_is(&focus, cx), "focus leaves the hidden tree");
    cx.simulate_keystrokes("ctrl-b");
    flush(cx);
    assert!(h.shell.read_with(cx, ShellView::sidebar_shown));
}

#[test]
fn shortcuts_per_skin_follow_the_table() {
    for (skin, toggle, quick, new) in [
        (Skin::MacOs, "cmd-b", "cmd-shift-k", "cmd-n"),
        (Skin::Windows11, "ctrl-b", "ctrl-shift-k", "ctrl-n"),
        (Skin::Gnome, "ctrl-b", "ctrl-shift-k", "ctrl-shift-n"),
    ] {
        assert_eq!(
            shortcut(ChromeAction::ToggleSidebar, skin)
                .expect("chord")
                .gpui,
            toggle
        );
        assert_eq!(
            shortcut(ChromeAction::QuickConnect, skin)
                .expect("chord")
                .gpui,
            quick
        );
        assert_eq!(
            shortcut(ChromeAction::NewSession, skin)
                .expect("chord")
                .gpui,
            new
        );
        // The folder, profile, edit and delete actions are reached from menus and the tree.
        for action in [
            ChromeAction::NewFolder,
            ChromeAction::NewProfile,
            ChromeAction::EditSelection,
            ChromeAction::DeleteSelection,
        ] {
            assert!(shortcut(action, skin).is_none());
        }
    }
}

#[test]
fn the_session_menu_items_exist_only_for_a_window_with_a_catalogue() {
    let names = |actions: &ActionSet| {
        menu_tree(actions, SKIN)
            .into_iter()
            .flat_map(|group| group.items)
            .map(|item| item.action)
            .collect::<Vec<_>>()
    };
    let without = names(&ActionSet::local_shell(SKIN, false));
    for action in [
        ChromeAction::QuickConnect,
        ChromeAction::NewSession,
        ChromeAction::NewFolder,
        ChromeAction::NewProfile,
        ChromeAction::EditSelection,
        ChromeAction::DeleteSelection,
    ] {
        assert!(!without.contains(&action), "{action:?}");
    }
    let with = names(&ActionSet::local_shell(SKIN, false).with_sessions());
    assert!(with.contains(&ChromeAction::QuickConnect));
    assert!(with.contains(&ChromeAction::NewSession));
    let groups = menu_tree(ActionSet::local_shell(SKIN, false).with_sessions(), SKIN);
    let sessions = groups
        .iter()
        .find(|group| group.name.as_str() == "Sessions")
        .expect("menu");
    assert_eq!(
        sessions
            .items
            .iter()
            .map(|item| item.label.to_string())
            .collect::<Vec<_>>(),
        [
            "Connect",
            "Connect in New Tab",
            "Connect in Split",
            "Connect Selected",
            "Connect All",
            "Disconnect",
            "New Folder…",
            "New Session in Folder…",
            "New Subfolder…",
            "New Credential Profile…",
            "Edit…",
            "Rename",
            "Duplicate",
            "Add to Favorites",
            "Remove from Favorites",
            "Copy Host",
            "Save as Session…",
            "Remove from Recent",
            "Delete…",
            "Expand All Folders",
            "Collapse All Folders",
            "Sort Sessions",
            "Refresh",
        ]
    );
}

// ----- the tab's own saved session -------------------------------------------

#[gpui::test]
fn a_tab_opened_from_a_saved_session_can_edit_it_and_names_its_host(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    assert!(
        !h.available(cx).contains(ChromeAction::EditSession),
        "a local shell has no saved session to edit"
    );
    h.shell.update_in(cx, |shell, window, cx| {
        shell.open_target(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: "s1".to_owned(),
            },
            "core-rtr-01",
            window,
            cx,
        );
    });
    flush(cx);
    assert!(h.available(cx).contains(ChromeAction::EditSession));

    // Session details name the saved session's host and port.
    h.perform(ChromeAction::ShowSessionDetails, cx);
    let content = h.shell.read_with(cx, |shell, _| shell.session_details());
    let value = |label: &str| {
        content
            .rows
            .iter()
            .find(|row| row.label.as_ref() == label)
            .map(|row| row.value.to_string())
    };
    assert_eq!(value("Host").as_deref(), Some("core.example.net:22"));
    assert_eq!(value("Protocol").as_deref(), Some("SSH"));

    // Edit session opens the form on that session, from the popover.
    let popover = h
        .shell
        .read_with(cx, |shell, _| shell.session_details_popover());
    cx.update(|window, app| {
        let focused = popover.read(app).focused_item(window);
        assert_eq!(focused, Some(0), "Reconnect is absent, so Copy is first");
    });
    // A details popover is not a list: Tab, not the arrows, reaches the next action.
    press("tab", cx);
    press("enter", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("the form opened");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.editing().map(str::to_owned)),
        Some("s1".to_owned())
    );
}

/// `(name, enabled)` of the rows of the open context menu, separators left out.
fn menu_rows(h: &Harness, cx: &mut VisualTestContext) -> Vec<(String, bool)> {
    let menu = h.shell.read_with(cx, |shell, _| shell.context_menu());
    menu.read_with(cx, |menu, _| {
        menu.accessibility()
            .levels
            .first()
            .map_or_else(Vec::new, |level| {
                level
                    .iter()
                    .filter(|item| !item.name.is_empty())
                    .map(|item| (item.name.to_string(), item.enabled))
                    .collect()
            })
    })
}

fn right_click_at(selector: String, cx: &mut VisualTestContext) {
    let selector: &'static str = Box::leak(selector.into_boxed_str());
    let at = cx.debug_bounds(selector).expect("drawn").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::default());
    flush(cx);
}

#[gpui::test]
fn edit_session_is_in_the_tab_and_terminal_menus_of_a_saved_session_only(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    let local = h
        .shell
        .read_with(cx, |shell, cx| shell.tab_strip().read(cx).tabs()[0].id);
    right_click_at(format!("terminal-tab-{local}"), cx);
    assert!(
        !menu_rows(&h, cx)
            .iter()
            .any(|(name, _)| name == "Edit Session…"),
        "a local shell's tab menu has nothing to edit"
    );
    let menu = h.shell.read_with(cx, |shell, _| shell.context_menu());
    menu.update_in(cx, nsn_ui::widgets::ContextMenu::close);
    right_click_at("terminal-view".to_owned(), cx);
    assert!(
        !menu_rows(&h, cx)
            .iter()
            .any(|(name, _)| name == "Edit Session…")
    );
    menu.update_in(cx, nsn_ui::widgets::ContextMenu::close);

    let saved = h.shell.update_in(cx, |shell, window, cx| {
        shell.open_target(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: "s1".to_owned(),
            },
            "core-rtr-01",
            window,
            cx,
        )
    });
    flush(cx);
    right_click_at("terminal-view".to_owned(), cx);
    let rows = menu_rows(&h, cx);
    assert_eq!(
        rows.iter().filter(|(name, _)| name == "Send Break").count(),
        1,
        "the terminal menu has Send Break once"
    );
    assert!(
        rows.contains(&("Send Break".to_owned(), false)),
        "Send Break is shown disabled for a tab that cannot send one"
    );
    menu.update_in(cx, nsn_ui::widgets::ContextMenu::close);
    right_click_at(format!("terminal-tab-{saved}"), cx);
    let rows = menu_rows(&h, cx);
    assert_eq!(
        rows.iter().take(2).cloned().collect::<Vec<_>>(),
        [
            ("Duplicate Tab".to_owned(), true),
            ("Edit Session…".to_owned(), true)
        ]
    );
    let selector: &'static str = "menu-item:Edit Session…";
    let at = cx.debug_bounds(selector).expect("drawn").center();
    cx.simulate_click(at, gpui::Modifiers::default());
    flush(cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("the form opened");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.editing().map(str::to_owned)),
        Some("s1".to_owned())
    );
}

#[gpui::test]
fn show_sessions_shows_the_sidebar_and_gives_its_tree_the_keyboard(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.perform(ChromeAction::ToggleSidebar, cx);
    assert!(!h.shell.read_with(cx, ShellView::sidebar_shown));
    let state = h
        .shell
        .update_in(cx, |shell, window, cx| shell.menu_state(window, cx));
    let commands = nsn_ui::palette::commands(&state, SKIN)
        .into_iter()
        .map(|item| item.label.to_string())
        .collect::<Vec<_>>();
    assert!(commands.contains(&"Show Sessions".to_owned()));
    h.perform(ChromeAction::ShowSessions, cx);
    assert!(h.shell.read_with(cx, ShellView::sidebar_shown));
    let tree = h
        .sidebar(cx)
        .read_with(cx, |sidebar, _| sidebar.focus_handle());
    assert!(focused_is(&tree, cx), "the tree has the keyboard");
    // Again with the sidebar shown: it stays shown.
    h.perform(ChromeAction::ShowSessions, cx);
    assert!(h.shell.read_with(cx, ShellView::sidebar_shown));
}

#[gpui::test]
fn the_status_line_counts_down_to_the_idle_lock_only_while_the_vault_is_open(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(seeded(), cx);
    let status = |h: &Harness, cx: &mut VisualTestContext| {
        h.shell
            .read_with(cx, |shell, cx| shell.status_text(cx).to_string())
    };
    assert!(!status(&h, cx).contains("Vault locks"));
    cx.update(|_, app| app.set_global(nsn_ui::idle::LockCountdown(Some(12))));
    flush(cx);
    let unlocked = h.shell.read_with(cx, |shell, _| {
        shell.vault_info().map(|info| info.state.unlocked)
    });
    assert_eq!(unlocked, Some(true));
    let vault = h.shell.read_with(cx, ShellView::vault_status);
    assert_eq!(
        vault,
        Some(("Vault unlocked", Some("Locks in 15 min".to_owned()))),
        "the vault button says when the idle lock comes"
    );
    assert!(
        cx.debug_bounds("button: Vault unlocked \u{b7} Locks in 15 min \u{b7} click to lock")
            .is_some(),
        "the vault is a small padlock in the status line"
    );
    assert!(
        cx.debug_bounds("sidebar-status").is_none(),
        "no vault card in the sidebar"
    );
    assert!(
        status(&h, cx).starts_with("Vault locks in 12 s unless you type or click"),
        "{}",
        status(&h, cx)
    );
    // Typing ends the countdown.
    cx.update(|_, app| nsn_ui::idle::note_input(app));
    flush(cx);
    assert!(!status(&h, cx).contains("Vault locks"));
    // A locked vault has nothing to count down to.
    h.sessions.locked.set(true);
    h.perform(ChromeAction::LockVault, cx);
    cx.update(|_, app| app.set_global(nsn_ui::idle::LockCountdown(Some(5))));
    flush(cx);
    assert_eq!(
        h.shell.read_with(cx, |shell, _| shell
            .vault_info()
            .map(|info| info.state.unlocked)),
        Some(false)
    );
    assert!(!status(&h, cx).contains("Vault locks"));
}

// ----- session and profile model (M2-T1) -----------------------------------

use nsn_core::ProfileSettings;
use nsn_ui::dialogs::{DialogEvent, PreviewTarget};
use nsn_ui::session_settings::encode_auto_commands;

/// The catalogue with profile `p1` holding `settings` and `commands`.
fn catalog_with_profile(settings: ProfileSettings, commands: &[&str]) -> CatalogData {
    let mut data = seeded();
    let named = &mut data.profiles[0];
    named.settings = settings;
    named.auto_commands = encode_auto_commands(
        &commands
            .iter()
            .map(|command| (*command).to_owned())
            .collect::<Vec<_>>(),
    );
    data
}

fn open_session_form(h: &Harness, cx: &mut VisualTestContext) -> Entity<SessionDialog> {
    h.perform(ChromeAction::NewSession, cx);
    h.shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open")
}

#[gpui::test]
fn the_session_form_has_general_connection_and_terminal_pages_and_the_platform_chord_changes_page(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(seeded(), cx);
    let dialog = open_session_form(&h, cx);
    let pages = dialog.read_with(cx, |d, _| d.pages());
    assert_eq!((pages.len(), pages.current()), (6, 0));
    assert_eq!(pages.label(0), Some("General"));
    assert_eq!(pages.label(1), Some("Connection"));
    assert_eq!(pages.label(2), Some("Terminal"));
    assert_eq!(pages.label(3), Some("Console"));
    assert_eq!(pages.label(4), Some("Serial"));
    assert_eq!(pages.label(5), Some("Forwards"));
    // GNOME's tab views: Ctrl+Page Down and Ctrl+Page Up, wrapping.
    press("ctrl-pagedown", cx);
    assert_eq!(pages.current(), 1);
    press("ctrl-pagedown", cx);
    assert_eq!(pages.current(), 2);
    // The first field of the Terminal page has the keyboard.
    let scrollback = dialog.read_with(cx, |d, _| d.scrollback_field());
    let handle = scrollback.read_with(cx, gpui::Focusable::focus_handle);
    assert!(focused_is(&handle, cx));
    press("ctrl-pagedown", cx);
    assert_eq!(pages.current(), 3);
    press("ctrl-pagedown", cx);
    assert_eq!(pages.current(), 4);
    press("ctrl-pagedown", cx);
    assert_eq!(pages.current(), 5);
    press("ctrl-pagedown", cx);
    assert_eq!(pages.current(), 0, "the last page wraps to the first");
    press("ctrl-pageup", cx);
    assert_eq!(pages.current(), 5);
    // Ctrl+Tab is not GNOME's chord, so it only moves focus.
    press("ctrl-tab", cx);
    assert_eq!(pages.current(), 5);
}

#[gpui::test]
fn an_empty_terminal_field_says_what_it_inherits_and_follows_the_chosen_profile(
    cx: &mut TestAppContext,
) {
    let settings = ProfileSettings {
        scrollback_lines: Some(50_000),
        font_size: Some(12),
        default_port: Some(2222),
        ..ProfileSettings::default()
    };
    let (h, cx) = harness(catalog_with_profile(settings, &[]), cx);
    let dialog = open_session_form(&h, cx);
    let inherited = dialog.read_with(cx, SessionDialog::inherited);
    assert_eq!(inherited.scrollback, "Default (from Settings: 10 000)");
    assert_eq!(inherited.port, "Default (from Settings: 22)");

    dialog
        .read_with(cx, |d, _| d.auth_picker())
        .update(cx, |picker, cx| picker.choose("p1", cx));
    flush(cx);
    let inherited = dialog.read_with(cx, SessionDialog::inherited);
    assert_eq!(inherited.scrollback, "Default (from Lab key: 50 000)");
    assert_eq!(inherited.font_size, "Default (from Lab key: 12)");
    assert_eq!(inherited.port, "Default (from Lab key: 2222)");
    assert_eq!(inherited.keepalive, "Default (from Settings: 30 s)");
    // The font picker's first option carries the same words.
    let font = dialog.read_with(cx, |d, _| d.font_picker());
    assert_eq!(
        font.read_with(cx, |picker, _| picker.options()[0].label.clone()),
        "Default (from Settings: system default)"
    );
}

#[gpui::test]
fn the_terminal_page_refuses_out_of_range_numbers_and_shows_the_page_that_has_them(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(seeded(), cx);
    let dialog = open_session_form(&h, cx);
    let (name, host) = dialog.read_with(cx, |d, _| (d.name_field(), d.host_field()));
    set_text(&name, "lab", cx);
    set_text(&host, "lab.example.net", cx);
    let (scrollback, size) =
        dialog.read_with(cx, |d, _| (d.scrollback_field(), d.font_size_field()));
    let modal = dialog.read_with(cx, |d, _| d.modal());
    let pages = dialog.read_with(cx, |d, _| d.pages());
    for bad in ["99", "100001", "-5", "lots"] {
        set_text(&scrollback, bad, cx);
        confirm(&modal, cx);
        assert_eq!(pages.current(), 2, "{bad}");
        assert_eq!(
            dialog.read_with(cx, |d, _| d.error()).as_deref(),
            Some("Scrollback is a whole number from 100 to 100 000, or empty to use the default."),
            "{bad}"
        );
    }
    set_text(&scrollback, "100", cx);
    for bad in ["7", "33", "big"] {
        set_text(&size, bad, cx);
        confirm(&modal, cx);
        assert!(
            dialog
                .read_with(cx, |d, _| d.error())
                .expect("refused")
                .starts_with("The font size is a whole number from 8 to 32"),
            "{bad}"
        );
    }
    // The edges are accepted.
    set_text(&size, "32", cx);
    confirm(&modal, cx);
    let saved = h
        .sessions
        .data
        .borrow()
        .snapshot
        .sessions
        .iter()
        .find(|session| session.name == "lab")
        .cloned()
        .expect("saved");
    assert_eq!(
        (saved.scrollback_lines, saved.font_size),
        (Some(100), Some(32))
    );
}

#[gpui::test]
fn the_terminal_page_saves_its_values_and_an_empty_field_inherits(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    // New ids must not collide with the seeded s1 to s3.
    h.sessions.next.set(10);
    let dialog = open_session_form(&h, cx);
    let (name, host) = dialog.read_with(cx, |d, _| (d.name_field(), d.host_field()));
    set_text(&name, "lab", cx);
    set_text(&host, "lab.example.net", cx);
    let (scrollback, size, font, command) = dialog.read_with(cx, |d, _| {
        (
            d.scrollback_field(),
            d.font_size_field(),
            d.font_picker(),
            d.command_field(),
        )
    });
    set_text(&scrollback, "25000", cx);
    set_text(&size, "18", cx);
    font.update(cx, |picker, cx| {
        let first_family = picker.options().get(1).map(|option| option.value.clone());
        if let Some(family) = first_family {
            picker.choose(&family, cx);
        }
    });
    dialog.update(cx, SessionDialog::toggle_local_echo);
    dialog.update(cx, SessionDialog::toggle_osc52);
    // Enter adds a command; an empty field's Enter would save instead.
    set_text(&command, "terminal length 0", cx);
    assert!(dialog.update(cx, SessionDialog::add_typed_command));
    set_text(&command, "show clock", cx);
    assert!(dialog.update(cx, SessionDialog::add_typed_command));
    assert!(!dialog.update(cx, SessionDialog::add_typed_command));
    assert_eq!(
        dialog.read_with(cx, |d, _| d.commands()),
        ["terminal length 0", "show clock"]
    );
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    let saved = h
        .sessions
        .data
        .borrow()
        .snapshot
        .sessions
        .iter()
        .find(|session| session.name == "lab")
        .cloned()
        .expect("saved");
    assert_eq!(saved.scrollback_lines, Some(25_000));
    assert_eq!(saved.font_size, Some(18));
    assert!(saved.local_echo);
    assert_eq!(saved.osc52_policy, Osc52Policy::OnlyCopy);
    assert_eq!(
        saved.auto_commands.as_deref(),
        Some(r#"["terminal length 0","show clock"]"#)
    );
    assert_eq!(saved.port, None, "an empty port inherits the default");

    // Open it again and empty the fields: they inherit again.
    h.select(&format!("session:{}", saved.id), cx);
    h.perform(ChromeAction::EditSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    let (scrollback, size) =
        dialog.read_with(cx, |d, _| (d.scrollback_field(), d.font_size_field()));
    assert_eq!(
        scrollback.read_with(cx, |f, _| f.text().to_owned()),
        "25000"
    );
    set_text(&scrollback, "", cx);
    set_text(&size, "", cx);
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    let again = h.sessions.session(&saved.id);
    assert_eq!((again.scrollback_lines, again.font_size), (None, None));
}

#[gpui::test]
fn a_typed_terminal_field_counts_as_an_edit_the_discard_guard_asks_about(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    let dialog = open_session_form(&h, cx);
    dialog.update(cx, SessionDialog::toggle_local_echo);
    flush(cx);
    press("escape", cx);
    let modal = dialog.read_with(cx, |d, _| d.modal());
    assert!(modal.read_with(cx, |m, _| m.discard_pending()));
}

#[gpui::test]
fn the_profile_editor_round_trips_its_three_pages_through_the_source(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.select("profile:p2", cx);
    h.perform(ChromeAction::EditSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open");
    let pages = dialog.read_with(cx, |d, _| d.pages());
    assert_eq!(
        (0..pages.len())
            .filter_map(|index| pages.label(index).map(str::to_owned))
            .collect::<Vec<_>>(),
        ["General", "Connection", "Terminal"]
    );
    let (port, keepalive, timeout, scrollback, size, command) = dialog.read_with(cx, |d, _| {
        (
            d.port_field(),
            d.keepalive_field(),
            d.timeout_field(),
            d.scrollback_field(),
            d.font_size_field(),
            d.command_field(),
        )
    });
    set_text(&port, "2222", cx);
    set_text(&keepalive, "0", cx);
    set_text(&timeout, "45", cx);
    set_text(&scrollback, "5000", cx);
    set_text(&size, "13", cx);
    dialog.update(cx, nsn_ui::dialogs::ProfileDialog::toggle_local_echo);
    set_text(&command, "terminal length 0", cx);
    assert!(dialog.update(cx, nsn_ui::dialogs::ProfileDialog::add_typed_command));
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);

    let stored = h
        .sessions
        .data
        .borrow()
        .profiles
        .iter()
        .find(|profile| profile.id == "p2")
        .cloned()
        .expect("kept");
    assert_eq!(
        stored.settings,
        ProfileSettings {
            default_port: Some(2222),
            keepalive_seconds: Some(0),
            connect_timeout_seconds: Some(45),
            scrollback_lines: Some(5_000),
            font_size: Some(13),
            local_echo: true,
            ..ProfileSettings::default()
        }
    );
    assert_eq!(
        stored.auto_commands.as_deref(),
        Some(r#"["terminal length 0"]"#)
    );

    // And it reads back into the form.
    h.select("profile:p2", cx);
    h.perform(ChromeAction::EditSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open again");
    let (port, timeout) = dialog.read_with(cx, |d, _| (d.port_field(), d.timeout_field()));
    assert_eq!(port.read_with(cx, |f, _| f.text().to_owned()), "2222");
    assert_eq!(timeout.read_with(cx, |f, _| f.text().to_owned()), "45");
    assert_eq!(
        dialog.read_with(cx, |d, _| d.commands()),
        ["terminal length 0"]
    );
}

#[gpui::test]
fn the_profile_editor_refuses_values_out_of_range_on_the_page_that_has_them(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(seeded(), cx);
    h.select("profile:p2", cx);
    h.perform(ChromeAction::EditSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("open");
    let modal = dialog.read_with(cx, |d, _| d.modal());
    let pages = dialog.read_with(cx, |d, _| d.pages());
    for (field, bad, page) in [
        (dialog.read_with(cx, |d, _| d.port_field()), "0", 1),
        (dialog.read_with(cx, |d, _| d.port_field()), "70000", 1),
        (dialog.read_with(cx, |d, _| d.timeout_field()), "0", 1),
        (dialog.read_with(cx, |d, _| d.timeout_field()), "301", 1),
        (dialog.read_with(cx, |d, _| d.keepalive_field()), "-1", 1),
        (dialog.read_with(cx, |d, _| d.scrollback_field()), "99", 2),
        (dialog.read_with(cx, |d, _| d.font_size_field()), "7", 2),
    ] {
        let _ = pages.select(0);
        set_text(&field, bad, cx);
        confirm(&modal, cx);
        assert!(dialog.read_with(cx, |d, _| d.error()).is_some(), "{bad}");
        assert_eq!(pages.current(), page, "{bad}");
        set_text(&field, "", cx);
        flush(cx);
    }
}

fn open_saved(h: &Harness, id: &str, cx: &mut VisualTestContext) {
    h.shell.update_in(cx, |shell, window, cx| {
        shell.open_target(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: id.to_owned(),
            },
            id,
            window,
            cx,
        );
    });
    flush(cx);
}

fn tab_font(h: &Harness, cx: &mut VisualTestContext) -> f32 {
    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("a tab");
    terminal.read_with(cx, |terminal, _| terminal.font_size())
}

#[gpui::test]
fn a_profile_change_reaches_the_open_tabs_of_its_sessions_and_a_session_font_wins(
    cx: &mut TestAppContext,
) {
    let mut data = seeded();
    data.snapshot.sessions[0].credential_profile_id = Some("p1".to_owned());
    let (h, cx) = harness(data, cx);
    open_saved(&h, "s1", cx);
    let plain = tab_font(&h, cx);
    assert!((plain - 14.0).abs() < f32::EPSILON, "the setting's size");

    // The profile now sets a size: live inheritance, not a copy made at creation.
    h.sessions.data.borrow_mut().profiles[0].settings.font_size = Some(20);
    h.shell.update_in(cx, ShellView::catalog_changed);
    flush(cx);
    assert!((tab_font(&h, cx) - 20.0).abs() < f32::EPSILON);

    // A size on the session itself wins over the profile's.
    h.sessions.data.borrow_mut().snapshot.sessions[0].font_size = Some(9);
    h.shell.update_in(cx, ShellView::catalog_changed);
    flush(cx);
    assert!((tab_font(&h, cx) - 9.0).abs() < f32::EPSILON);
}

#[gpui::test]
fn a_font_typed_in_the_form_previews_in_the_open_tab_and_is_undone_on_cancel(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(seeded(), cx);
    open_saved(&h, "s1", cx);
    h.perform(ChromeAction::EditSession, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    let previews = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&previews);
    let _subscription = cx.update(|_, app| {
        app.subscribe(&dialog, move |_dialog, event: &DialogEvent, _app| {
            if let DialogEvent::Preview(preview) = event {
                seen.borrow_mut().push(preview.clone());
            }
        })
    });
    let size = dialog.read_with(cx, |d, _| d.font_size_field());
    set_text(&size, "24", cx);
    flush(cx);
    assert!((tab_font(&h, cx) - 24.0).abs() < f32::EPSILON, "previewed");
    let last = previews.borrow().last().cloned().expect("a preview");
    assert_eq!(last.target, PreviewTarget::Session("s1".to_owned()));
    assert_eq!(last.font_size, Some(24));
    // Nothing was saved.
    assert_eq!(h.sessions.session("s1").font_size, None);

    // Escape asks, Tab moves to Discard changes, Enter discards.
    press("escape", cx);
    press("tab", cx);
    press("enter", cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.session_dialog().is_none())
    );
    assert!((tab_font(&h, cx) - 14.0).abs() < f32::EPSILON, "undone");
}

// ----- local echo and auto commands (M2-T1) --------------------------------

use nsn_backend::SessionStats;

/// What the last opened tab was sent, as text.
fn sent(h: &Harness) -> Vec<String> {
    let opened = h.tabs.opened.borrow();
    let tab = opened.last().expect("a tab");
    tab.commands
        .try_iter()
        .filter_map(|command| match command {
            TabCommand::Write(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
            TabCommand::Resize(_)
            | TabCommand::Signal(_)
            | TabCommand::Break
            | TabCommand::MappedKey(_) => None,
        })
        .collect()
}

fn last_events(h: &Harness) -> TabEventSender {
    let opened = h.tabs.opened.borrow();
    // The sender is cloned by sharing the queue; tests only need `send`.
    opened.last().expect("a tab").events.clone()
}

fn show(h: &Harness, text: &str) {
    let opened = h.tabs.opened.borrow();
    let model = opened.last().expect("a tab").model.clone();
    drop(opened);
    model.lock().feed(text.as_bytes());
}

fn with_commands(commands: &[&str]) -> CatalogData {
    let mut data = seeded();
    data.snapshot.sessions[0].auto_commands = encode_auto_commands(
        &commands
            .iter()
            .map(|command| (*command).to_owned())
            .collect::<Vec<_>>(),
    );
    data
}

#[gpui::test]
fn auto_commands_wait_for_a_prompt_then_go_out_once_each_after_its_own_prompt(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(with_commands(&["terminal length 0", "show clock"]), cx);
    open_saved(&h, "s1", cx);
    let events = last_events(&h);
    let stats = Arc::new(SessionStats::default());
    events.send(TabEvent::Stats(Arc::clone(&stats)));
    events.send(TabEvent::Running);
    flush(cx);
    assert_eq!(sent(&h), Vec::<String>::new(), "no prompt yet");

    // A banner is not a prompt.
    show(&h, "Authorized users only.\r\nrouter-1 login: ");
    stats.record_received(40);
    events.send(TabEvent::Output);
    flush(cx);
    assert_eq!(sent(&h), Vec::<String>::new());

    show(&h, "\r\nrouter-1# ");
    stats.record_received(12);
    events.send(TabEvent::Output);
    flush(cx);
    assert_eq!(sent(&h), ["terminal length 0\r"]);

    // The next one waits for the output the first caused, then its prompt.
    events.send(TabEvent::Output);
    flush(cx);
    assert_eq!(sent(&h), Vec::<String>::new(), "no new output yet");
    show(&h, "terminal length 0\r\nrouter-1# ");
    stats.record_received(30);
    events.send(TabEvent::Output);
    flush(cx);
    assert_eq!(sent(&h), ["show clock\r"]);

    // Once only: further prompts send nothing.
    show(&h, "show clock\r\n12:00\r\nrouter-1# ");
    stats.record_received(30);
    events.send(TabEvent::Output);
    flush(cx);
    assert_eq!(sent(&h), Vec::<String>::new());
}

#[gpui::test]
fn auto_commands_give_up_past_eight_kilobytes_without_a_prompt(cx: &mut TestAppContext) {
    let (h, cx) = harness(with_commands(&["enable"]), cx);
    open_saved(&h, "s1", cx);
    let events = last_events(&h);
    let stats = Arc::new(SessionStats::default());
    events.send(TabEvent::Stats(Arc::clone(&stats)));
    events.send(TabEvent::Running);
    stats.record_received(9_000);
    show(&h, "a long banner\r\n");
    events.send(TabEvent::Output);
    flush(cx);
    show(&h, "router# ");
    stats.record_received(8);
    events.send(TabEvent::Output);
    flush(cx);
    assert_eq!(sent(&h), Vec::<String>::new(), "the window had closed");
}

#[gpui::test]
fn a_session_without_commands_uses_its_profiles_and_a_console_gets_none(cx: &mut TestAppContext) {
    let mut data = catalog_with_profile(ProfileSettings::default(), &["show version"]);
    data.snapshot.sessions[0].credential_profile_id = Some("p1".to_owned());
    // s2 is a console: it never gets commands, even from its profile.
    data.snapshot.sessions[1].credential_profile_id = Some("p1".to_owned());
    data.snapshot.sessions[1].protocol = SessionProtocol::Console;
    let (h, cx) = harness(data, cx);

    open_saved(&h, "s1", cx);
    let events = last_events(&h);
    events.send(TabEvent::Stats(Arc::new(SessionStats::default())));
    events.send(TabEvent::Running);
    show(&h, "host$ ");
    events.send(TabEvent::Output);
    flush(cx);
    assert_eq!(sent(&h), ["show version\r"]);

    open_saved(&h, "s2", cx);
    let events = last_events(&h);
    events.send(TabEvent::Stats(Arc::new(SessionStats::default())));
    events.send(TabEvent::Running);
    show(&h, "host$ ");
    events.send(TabEvent::Output);
    flush(cx);
    assert_eq!(sent(&h), Vec::<String>::new());
}

fn type_into_active_tab(h: &Harness, text: &str, cx: &mut VisualTestContext) {
    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("a tab");
    let focus = terminal.read_with(cx, gpui::Focusable::focus_handle);
    cx.update(|window, app| window.focus(&focus, app));
    cx.simulate_input(text);
    flush(cx);
}

fn screen(h: &Harness) -> String {
    let opened = h.tabs.opened.borrow();
    let model = opened.last().expect("a tab").model.clone();
    drop(opened);
    plain_text_of(&model)
}

fn plain_text_of(model: &Arc<nsn_term::FairMutex<nsn_term::TerminalModel>>) -> String {
    model.lock().snapshot().plain_text()
}

#[gpui::test]
fn local_echo_shows_typed_text_in_the_model_as_well_as_sending_it(cx: &mut TestAppContext) {
    let mut data = seeded();
    data.snapshot.sessions[0].local_echo = true;
    let (h, cx) = harness(data, cx);

    open_saved(&h, "s1", cx);
    let events = last_events(&h);
    events.send(TabEvent::Running);
    flush(cx);
    type_into_active_tab(&h, "show", cx);
    assert!(screen(&h).contains("show"), "echoed: {}", screen(&h));
    assert_eq!(sent(&h).concat(), "show", "and still sent");

    // The same typing in a session that does not echo shows nothing.
    open_saved(&h, "s3", cx);
    let events = last_events(&h);
    events.send(TabEvent::Running);
    flush(cx);
    type_into_active_tab(&h, "quiet", cx);
    assert!(!screen(&h).contains("quiet"));
    assert_eq!(sent(&h).concat(), "quiet");
}

#[gpui::test]
fn a_profile_can_turn_local_echo_on_for_its_sessions(cx: &mut TestAppContext) {
    let mut data = catalog_with_profile(
        ProfileSettings {
            local_echo: true,
            ..ProfileSettings::default()
        },
        &[],
    );
    data.snapshot.sessions[0].credential_profile_id = Some("p1".to_owned());
    let (h, cx) = harness(data, cx);
    open_saved(&h, "s1", cx);
    last_events(&h).send(TabEvent::Running);
    flush(cx);
    type_into_active_tab(&h, "abc", cx);
    assert!(screen(&h).contains("abc"));
}

// ----- Open Console (M2-T6) ------------------------------------------------

#[gpui::test]
fn open_console_opens_a_console_tab_with_the_console_pill_title(cx: &mut TestAppContext) {
    let mut data = seeded();
    data.snapshot.sessions[0].console_host = Some("ts.example.net".into());
    data.snapshot.sessions[0].console_port = Some(2001);
    data.snapshot.sessions[0].console_protocol = Some(SessionProtocol::Telnet);
    let (h, cx) = harness(data, cx);
    open_saved(&h, "s1", cx);
    h.perform(ChromeAction::OpenConsole, cx);
    assert_eq!(
        h.tabs.targets().last(),
        Some(&ConnectTarget::Console {
            backend: BackendIdentity::Local,
            host: "ts.example.net".to_owned(),
            port: 2001,
            transport: nsn_core::ConsoleTransport::Telnet,
            credential: None,
            legacy_algorithms: false,
            wake_delay_ms: 300,
        }),
        "the SSH tab is never reused; a console tab opens"
    );
    let title = h.shell.read_with(cx, |shell, cx| {
        shell
            .tab_strip()
            .read(cx)
            .tabs()
            .last()
            .map(|tab| tab.title.to_string())
    });
    assert_eq!(title.as_deref(), Some("core-rtr-01 — console"));
}

#[gpui::test]
fn open_console_without_console_config_opens_the_console_form_and_save_opens_it(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(seeded(), cx);
    open_saved(&h, "s1", cx);
    h.perform(ChromeAction::OpenConsole, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("the console form opened");
    assert_eq!(
        dialog.read_with(cx, |d, _| d.pages().current()),
        3,
        "it opens on its Console page"
    );
    assert_eq!(
        h.tabs.targets().len(),
        2,
        "only the startup local shell and the opened session"
    );

    // Fill the terminal server and save with the "Save and Open Console" confirm.
    set_text(
        &dialog.read_with(cx, |d, _| d.name_field()),
        "core-rtr-01",
        cx,
    );
    set_text(
        &dialog.read_with(cx, |d, _| d.console_host_field()),
        "ts.example.net",
        cx,
    );
    set_text(
        &dialog.read_with(cx, |d, _| d.console_port_field()),
        "2001",
        cx,
    );
    confirm(&dialog.read_with(cx, |d, _| d.modal()), cx);
    assert_eq!(
        h.tabs.targets().last(),
        Some(&ConnectTarget::Console {
            backend: BackendIdentity::Local,
            host: "ts.example.net".to_owned(),
            port: 2001,
            transport: nsn_core::ConsoleTransport::Ssh,
            credential: None,
            legacy_algorithms: false,
            wake_delay_ms: 300,
        }),
        "saving and opening the console opens a console tab"
    );
}

#[gpui::test]
fn the_console_form_refuses_a_host_without_a_port(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    open_saved(&h, "s1", cx);
    h.perform(ChromeAction::OpenConsole, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("dialog");
    set_text(
        &dialog.read_with(cx, |d, _| d.console_host_field()),
        "ts.example.net",
        cx,
    );
    confirm(&dialog.read_with(cx, |d, _| d.modal()), cx);
    assert!(dialog.read_with(cx, |d, _| d.error()).is_some(), "refused");
    assert_eq!(
        dialog.read_with(cx, |d, _| d.pages()).current(),
        3,
        "the refusal is on the Console page"
    );
    assert_eq!(h.tabs.targets().len(), 2, "the refusal opens nothing");
}

fn with_telnet_and_serial() -> CatalogData {
    let mut data = seeded();
    let mut telnet = saved("t1", "lab-telnet", None, "127.0.0.1", 2324);
    telnet.protocol = SessionProtocol::Telnet;
    telnet.telnet_auto_login = true;
    let mut serial = saved("r1", "lab-console", None, "", 22);
    serial.protocol = SessionProtocol::Serial;
    serial.host = None;
    serial.port = None;
    serial.serial_device = Some("/dev/ttyUSB0".to_owned());
    serial.serial_baud_rate = Some(115_200);
    serial.serial_data_bits = Some(7);
    serial.serial_parity = Some(nsn_core::SerialParity::Even);
    serial.serial_stop_bits = Some(2);
    serial.serial_flow_control = Some(nsn_core::SerialFlowControl::Hardware);
    data.snapshot.sessions.extend([telnet, serial]);
    data
}

#[gpui::test]
fn a_saved_telnet_session_can_be_edited_and_keeps_its_fields(cx: &mut TestAppContext) {
    let (h, cx) = harness(with_telnet_and_serial(), cx);
    h.select("session:t1", cx);
    assert!(h.available(cx).contains(ChromeAction::EditSelection));
    h.perform(ChromeAction::EditSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    let (host, port) = dialog.read_with(cx, |d, _| (d.host_field(), d.port_field()));
    assert_eq!(host.read_with(cx, |f, _| f.text().to_owned()), "127.0.0.1");
    assert_eq!(port.read_with(cx, |f, _| f.text().to_owned()), "2324");
    assert!(dialog.read_with(cx, |d, _| d.telnet_auto_login()));
    set_text(&port, "2325", cx);
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    let session = h.sessions.session("t1");
    assert_eq!(session.protocol, SessionProtocol::Telnet);
    assert_eq!(session.host.as_deref(), Some("127.0.0.1"));
    assert_eq!(session.port, Some(2325));
    assert!(session.telnet_auto_login);
}

#[gpui::test]
fn a_saved_serial_session_can_be_edited_and_keeps_its_line_settings(cx: &mut TestAppContext) {
    let (h, cx) = harness(with_telnet_and_serial(), cx);
    let serial = Rc::new(nsn_ui::serial_source::FakeSerialPortSource::seeded());
    let ports = nsn_ui::serial_source::FakeSerialPortSource::seeded_list();
    h.shell.update_in(cx, |shell, _window, _cx| {
        shell.set_serial_source(serial, ports);
    });
    h.select("session:r1", cx);
    assert!(h.available(cx).contains(ChromeAction::EditSelection));
    h.perform(ChromeAction::EditSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    assert!(dialog.read_with(cx, SessionDialog::is_serial_session));
    let name = dialog.read_with(cx, |d, _| d.name_field());
    set_text(&name, "lab-console-2", cx);
    let modal = dialog.read_with(cx, |d, _| d.modal());
    confirm(&modal, cx);
    let session = h.sessions.session("r1");
    assert_eq!(session.name, "lab-console-2");
    assert_eq!(session.protocol, SessionProtocol::Serial);
    assert_eq!(session.serial_device.as_deref(), Some("/dev/ttyUSB0"));
    assert_eq!(session.serial_baud_rate, Some(115_200));
    assert_eq!(session.serial_data_bits, Some(7));
    assert_eq!(session.serial_parity, Some(nsn_core::SerialParity::Even));
    assert_eq!(session.serial_stop_bits, Some(2));
    assert_eq!(
        session.serial_flow_control,
        Some(nsn_core::SerialFlowControl::Hardware)
    );
}

#[gpui::test]
fn f2_after_a_mouse_click_on_a_row_starts_the_rename_in_the_shell(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    cx.update(|_, app| {
        install_chrome(
            app,
            SKIN,
            &ActionSet::local_shell(SKIN, false)
                .with_vault()
                .with_sessions(),
        )
        .expect("chrome installs");
    });
    let row = cx.debug_bounds("sidebar-row:session:s1").expect("the row");
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    flush(cx);
    press("f2", cx);
    let renaming = h
        .sidebar(cx)
        .read_with(cx, |sidebar, _| sidebar.renaming().map(ToString::to_string));
    assert_eq!(renaming.as_deref(), Some("session:s1"));
}

#[gpui::test]
fn switching_a_session_between_ssh_and_telnet_moves_a_default_port(cx: &mut TestAppContext) {
    let (h, cx) = harness(seeded(), cx);
    h.perform(ChromeAction::NewSession, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("open");
    let (port, protocol) = dialog.read_with(cx, |d, _| (d.port_field(), d.protocol_picker()));
    let text = |cx: &mut VisualTestContext| port.read_with(cx, |f, _| f.text().to_owned());
    set_text(&port, "22", cx);
    protocol.update(cx, |picker, cx| picker.choose("telnet", cx));
    assert_eq!(text(cx), "23", "the SSH default becomes the Telnet one");
    protocol.update(cx, |picker, cx| picker.choose("ssh", cx));
    assert_eq!(text(cx), "22", "and back");
    set_text(&port, "2222", cx);
    protocol.update(cx, |picker, cx| picker.choose("telnet", cx));
    assert_eq!(text(cx), "2222", "a port the user chose stays");
}
