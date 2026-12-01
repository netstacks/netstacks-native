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
    _commands: Receiver<TabCommand>,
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
            _commands: commands,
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
        session.host = Some(draft.host);
        session.port = Some(i64::from(draft.port));
        session.credential_profile_id = draft.credential_profile_id;
        session.legacy_algorithms = draft.legacy_algorithms;
        session.keepalive_seconds = draft.keepalive_seconds.map(i64::from);
        session.terminal_theme_id = draft.terminal_theme_id;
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
            auto_commands: None,
            jump_host_id: None,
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
        cli_flavour: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: 10_000,
        auto_reconnect: false,
        console_host: None,
        console_port: None,
        console_wake_delay_ms: None,
        serial_device: None,
        serial_baud_rate: None,
        serial_parity: None,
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
    assert_eq!(created.port, Some(22));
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
    assert_eq!(session.port, Some(22));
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
    assert_eq!(
        menu_rows(&h, cx).last(),
        Some(&("Edit Session…".to_owned(), true)),
        "the terminal menu ends with it, before any snippets"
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
    let card = h.shell.read_with(cx, ShellView::vault_status);
    assert_eq!(
        card,
        Some((
            "Vault unlocked",
            "Locks in 15 min \u{b7} Standalone, no controller".to_owned()
        )),
        "the card says when the idle lock comes, as the concept does"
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
