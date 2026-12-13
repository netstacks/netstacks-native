//! The sidebar and session tree of M1.5-T5: search, favourites and recents,
//! multi-select, rename and delete keys, hover buttons, context menus, drag and
//! drop, the resize handle and Quick connect's recents.
//!
//! Fakes only: an in-memory catalogue that answers before it returns, a tab
//! source that records what it was asked to open and a settings store. No
//! threads, PTYs or sockets (`docs/09` ground rules).

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{
    AppContext, Bounds, Entity, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, Point, Role,
    TestAppContext, VisualTestContext, point, px,
};
use nsn_backend::{RecentConnection, SessionCatalogSnapshot};
use nsn_core::{
    BackendIdentity, ConnectTarget, CredentialKind, CredentialProfile, Folder, Osc52Policy,
    Placement, SavedSession, SessionProtocol, TreeNode,
};
use nsn_ui::dialogs::DeleteTarget;
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceReply,
};
use nsn_ui::settings::{Registry, SettingsModel};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{
    ActionSet, ChromeAction, Sidebar, SidebarAccessibility, install_chrome, menu_tree, shortcut,
};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::IconName;
use tokio::sync::oneshot;

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];
const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};
const CTRL: Modifiers = Modifiers {
    control: true,
    ..NONE
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};

fn flush(cx: &mut VisualTestContext) {
    for _ in 0..4 {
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

// ----- fakes -----------------------------------------------------------------

#[derive(Default)]
struct FakeTabs {
    opened: RefCell<Vec<ConnectTarget>>,
    /// The command channels, kept open so the tabs stay connected.
    commands: RefCell<Vec<mpsc::Receiver<TabCommand>>>,
    events: RefCell<Vec<TabEventSender>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        self.events.borrow_mut().push(events);
        self.opened.borrow_mut().push(request.target);
        let (input, commands) = mpsc::channel();
        self.commands.borrow_mut().push(commands);
        Ok(input)
    }
}

impl FakeTabs {
    fn saved(&self) -> Vec<String> {
        self.opened
            .borrow()
            .iter()
            .filter_map(|target| match target {
                ConnectTarget::Saved { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect()
    }
}

#[derive(Default)]
struct FakeSettings {
    rows: RefCell<Vec<(String, String)>>,
    watchers: RefCell<Vec<EventSender<Vec<String>>>>,
}

impl SettingsSource for FakeSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        let stored = self
            .rows
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect();
        reply(Ok(stored))
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        {
            let mut rows = self.rows.borrow_mut();
            rows.retain(|(stored, _)| stored != key);
            rows.push((key.to_owned(), value.to_owned()));
        }
        self.announce(&[key.to_owned()]);
        reply(Ok(()))
    }

    fn reset(&self, keys: Vec<String>) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .retain(|(stored, _)| !keys.contains(stored));
        self.announce(&keys);
        reply(Ok(()))
    }

    fn watch(&self, changes: EventSender<Vec<String>>) {
        self.watchers.borrow_mut().push(changes);
    }
}

impl FakeSettings {
    fn announce(&self, keys: &[String]) {
        for watcher in self.watchers.borrow().iter() {
            watcher.send(keys.to_vec());
        }
    }

    fn value(&self, key: &str) -> Option<String> {
        self.rows
            .borrow()
            .iter()
            .find(|(stored, _)| stored == key)
            .map(|(_, value)| value.clone())
    }
}

fn reply<T: Send + 'static>(
    value: Result<T, nsn_ui::sessions_source::SourceFailure>,
) -> SourceReply<T> {
    let (sender, receiver) = oneshot::channel();
    assert!(sender.send(value).is_ok());
    receiver
}

/// An in-memory catalogue that answers at once and remembers what it was asked.
#[derive(Default)]
struct FakeSessions {
    data: RefCell<CatalogData>,
    log: RefCell<Vec<String>>,
    next: RefCell<u32>,
}

impl FakeSessions {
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

    fn logged(&self, prefix: &str) -> usize {
        self.log
            .borrow()
            .iter()
            .filter(|entry| entry.starts_with(prefix))
            .count()
    }
}

impl SessionsSource for FakeSessions {
    fn load(&self) -> SourceReply<CatalogData> {
        self.log.borrow_mut().push("load".to_owned());
        reply(Ok(self.data.borrow().clone()))
    }

    fn save_session(&self, id: Option<&str>, draft: SessionDraft) -> SourceReply<String> {
        let mut next = self.next.borrow_mut();
        *next += 1;
        let new_id = id.map_or_else(|| format!("new{next}"), str::to_owned);
        self.log.borrow_mut().push(format!(
            "save {new_id} {} {}:{}",
            draft.name,
            draft.host,
            draft.port.unwrap_or(22)
        ));
        let mut data = self.data.borrow_mut();
        if id.is_none() {
            let mut created = session(
                &new_id,
                &draft.name,
                None,
                &draft.host,
                i64::from(draft.port.unwrap_or(22)),
            );
            created.credential_profile_id = draft.credential_profile_id;
            data.snapshot.sessions.push(created);
        }
        reply(Ok(new_id))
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
        self.log
            .borrow_mut()
            .push(format!("rename {node:?} {name}"));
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
        self.log.borrow_mut().push(format!("remove-recent {key}"));
        self.data
            .borrow_mut()
            .snapshot
            .recents
            .retain(|recent| recent.key != key);
        reply(Ok(()))
    }

    fn duplicate_session(&self, id: &str) -> SourceReply<()> {
        self.log.borrow_mut().push(format!("duplicate {id}"));
        let mut data = self.data.borrow_mut();
        if let Some(original) = data
            .snapshot
            .sessions
            .iter()
            .find(|session| session.id == id)
        {
            let mut copy = original.clone();
            copy.id = format!("{id}-copy");
            copy.name = format!("{} (Copy)", original.name);
            copy.favorite = false;
            data.snapshot.sessions.push(copy);
        }
        reply(Ok(()))
    }

    fn delete_session(&self, id: &str) -> SourceReply<()> {
        self.log.borrow_mut().push(format!("delete-session {id}"));
        let mut data = self.data.borrow_mut();
        data.snapshot.sessions.retain(|session| session.id != id);
        data.snapshot.recents.retain(|recent| recent.key != id);
        reply(Ok(()))
    }

    fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_folder(&self, id: &str) -> SourceReply<()> {
        self.log.borrow_mut().push(format!("delete-folder {id}"));
        let mut data = self.data.borrow_mut();
        data.snapshot.folders.retain(|folder| folder.id != id);
        for session in &mut data.snapshot.sessions {
            if session.folder_id.as_deref() == Some(id) {
                session.folder_id = None;
            }
        }
        reply(Ok(()))
    }

    fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_profile(&self, id: &str) -> SourceReply<()> {
        self.log.borrow_mut().push(format!("delete-profile {id}"));
        self.data
            .borrow_mut()
            .profiles
            .retain(|profile| profile.id != id);
        reply(Ok(()))
    }
}

fn folder(id: &str, name: &str, parent: Option<&str>, position: i64) -> Folder {
    Folder {
        id: id.to_owned(),
        name: name.to_owned(),
        parent_id: parent.map(str::to_owned),
        position,
        created_at: 0,
        updated_at: 0,
    }
}

fn session(id: &str, name: &str, folder: Option<&str>, host: &str, port: i64) -> SavedSession {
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

fn recent_saved(id: &str, host: &str, port: u16) -> RecentConnection {
    RecentConnection {
        key: id.to_owned(),
        saved_session_id: Some(id.to_owned()),
        host: host.to_owned(),
        port,
        user: None,
        credential_profile_id: None,
        connected_at: 0,
    }
}

/// Folders Lab (with Edge inside it) and Spare; five sessions; two recents,
/// one of them a connection that was typed in; a credential profile.
///
/// The rows, top to bottom: the two recents, then Lab, Edge, edge-fw, lab-sw,
/// Spare, core-rtr-01, alpha, bravo, then the profile.
fn catalogue() -> CatalogData {
    let mut sessions = vec![
        session("s1", "core-rtr-01", None, "core.example.net", 22),
        session("s2", "edge-fw", Some("f2"), "fw.example.net", 22),
        session("s3", "lab-sw", Some("f1"), "10.1.1.5", 2222),
        session("s4", "alpha", None, "alpha.example.net", 22),
        session("s5", "bravo", None, "bravo.example.net", 22),
    ];
    for (position, id) in [(0, "s1"), (1, "s4"), (2, "s5")] {
        sessions
            .iter_mut()
            .find(|session| session.id == id)
            .expect("session")
            .position = position;
    }
    CatalogData {
        snapshot: SessionCatalogSnapshot {
            folders: vec![
                folder("f1", "Lab", None, 0),
                folder("f2", "Edge", Some("f1"), 0),
                folder("f3", "Spare", None, 1),
            ],
            sessions,
            recents: vec![
                recent_saved("s1", "core.example.net", 22),
                RecentConnection {
                    key: "ssh:ops@lab.example.net:2222".to_owned(),
                    saved_session_id: None,
                    host: "lab.example.net".to_owned(),
                    port: 2222,
                    user: Some("ops".to_owned()),
                    credential_profile_id: Some("p1".to_owned()),
                    connected_at: 0,
                },
            ],
            jump_hosts: Vec::new(),
        },
        profiles: vec![CredentialProfile {
            id: "p1".to_owned(),
            name: "Lab key".to_owned(),
            kind: CredentialKind::Key,
            username: Some("netops".to_owned()),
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
        }],
    }
}

const DIRECT: &str = "recent:ssh:ops@lab.example.net:2222";

struct Harness {
    skin: Skin,
    shell: Entity<ShellView>,
    tabs: Rc<FakeTabs>,
    catalog: Rc<FakeSessions>,
    settings: Rc<FakeSettings>,
}

fn theme(skin: Skin) -> Theme {
    tokens(skin, Theme::dark())
}

fn harness<'a>(
    skin: Skin,
    data: CatalogData,
    stored: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> (Harness, &'a mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let catalog = Rc::new(FakeSessions::default());
    *catalog.data.borrow_mut() = data;
    let settings = Rc::new(FakeSettings::default());
    for (key, value) in stored {
        settings
            .rows
            .borrow_mut()
            .push(((*key).to_owned(), (*value).to_owned()));
    }
    let (shell_tabs, shell_catalog, shell_settings) =
        (Rc::clone(&tabs), Rc::clone(&catalog), Rc::clone(&settings));
    let actions = ActionSet::local_shell(skin, false)
        .with_sessions()
        .with_windows();
    let install = actions.clone();
    let registry_actions = actions.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(skin, theme(skin), actions, shell_tabs, None, window, cx);
        let registry = Registry::new(skin, &registry_actions);
        let source: Rc<dyn SettingsSource> = shell_settings;
        let model =
            cx.new(|model_cx| SettingsModel::new(Rc::new(registry), Some(source), model_cx));
        shell.set_settings(model, cx);
        shell.set_sessions_source(shell_catalog, window, cx);
        shell
    });
    cx.update(|_, app| install_chrome(app, skin, &install).expect("chrome installs"));
    flush(cx);
    (
        Harness {
            skin,
            shell,
            tabs,
            catalog,
            settings,
        },
        cx,
    )
}

fn bounds(selector: &str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn row_bounds(id: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(&format!("sidebar-row:{id}"), cx).unwrap_or_else(|| panic!("the row {id} is drawn"))
}

fn inside(bounds: Bounds<Pixels>, across: f32, down: f32) -> Point<Pixels> {
    bounds.origin + point(bounds.size.width * across, bounds.size.height * down)
}

fn right_click(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, MouseButton::Right, NONE);
    cx.simulate_mouse_up(at, MouseButton::Right, NONE);
    flush(cx);
}

fn right_click_row(id: &str, cx: &mut VisualTestContext) {
    right_click(row_bounds(id, cx).center(), cx);
}

fn click(at: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
    cx.simulate_click(at, modifiers);
    flush(cx);
}

/// Press on `from` and move to `to`, leaving the button down.
fn drag_to(from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(from, MouseButton::Left, NONE);
    cx.simulate_mouse_move(from + point(px(4.), px(4.)), Some(MouseButton::Left), NONE);
    cx.simulate_mouse_move(to, Some(MouseButton::Left), NONE);
    flush(cx);
}

fn release(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_up(at, MouseButton::Left, NONE);
    flush(cx);
}

fn choose(label: &str, cx: &mut VisualTestContext) {
    let at = bounds(&format!("menu-item:{label}"), cx)
        .unwrap_or_else(|| panic!("the menu row {label} is drawn"))
        .center();
    cx.simulate_mouse_down(at, MouseButton::Left, NONE);
    cx.simulate_mouse_up(at, MouseButton::Left, NONE);
    flush(cx);
}

impl Harness {
    fn sidebar(&self, cx: &mut VisualTestContext) -> Entity<Sidebar> {
        self.shell
            .read_with(cx, |shell, _| shell.sidebar())
            .expect("the window has a catalogue")
    }

    fn tree(&self, cx: &mut VisualTestContext) -> SidebarAccessibility {
        let sidebar = self.sidebar(cx);
        sidebar.read_with(cx, |sidebar, _| sidebar.accessibility())
    }

    fn labels(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.tree(cx)
            .rows
            .iter()
            .map(|row| row.label.to_string())
            .collect()
    }

    fn ids(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.tree(cx)
            .rows
            .iter()
            .map(|row| row.id.to_string())
            .collect()
    }

    fn selection(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.tree(cx)
            .rows
            .iter()
            .filter(|row| row.selected)
            .map(|row| row.id.to_string())
            .collect()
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

    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn tab_count(&self, cx: &mut VisualTestContext) -> usize {
        let strip = self.shell.read_with(cx, |shell, _| shell.tab_strip());
        strip.read_with(cx, |strip, _| strip.tabs().len())
    }

    /// The labels and enabled states of the open context menu.
    fn menu(&self, cx: &mut VisualTestContext) -> Vec<(String, bool)> {
        let menu = self.shell.read_with(cx, |shell, _| shell.context_menu());
        menu.read_with(cx, |menu, _| {
            menu.items()
                .iter()
                .filter_map(|item| Some((item.label()?.to_string(), item.is_enabled())))
                .collect()
        })
    }

    fn menu_names(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.menu(cx).into_iter().map(|(name, _)| name).collect()
    }

    fn menu_is_open(&self, cx: &mut VisualTestContext) -> bool {
        let menu = self.shell.read_with(cx, |shell, _| shell.context_menu());
        menu.read_with(cx, |menu, _| menu.is_open())
    }

    fn search(&self, text: &str, cx: &mut VisualTestContext) {
        let field = self
            .sidebar(cx)
            .read_with(cx, |sidebar, _| sidebar.search_field());
        field.update(cx, |field, cx| field.set_text(text, cx));
        flush(cx);
    }
}

// ----- search ----------------------------------------------------------------

#[gpui::test]
fn the_search_filters_sessions_folders_and_hosts_and_counts_the_results(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    assert_eq!(h.tree(cx).footer, None);

    // A name: the session, in the folder that holds it; Recent and the
    // credentials are hidden while a search is on.
    h.search("EDGE", cx);
    assert_eq!(h.labels(cx), ["Lab", "Edge", "edge-fw"]);
    assert_eq!(h.tree(cx).footer.as_deref(), Some("1 session found"));

    // A host.
    h.search("10.1.1.5", cx);
    assert_eq!(h.labels(cx), ["Lab", "lab-sw"]);

    // A folder's own name keeps everything in it.
    h.search("lab", cx);
    assert_eq!(h.labels(cx), ["Lab", "Edge", "edge-fw", "lab-sw"]);
    assert_eq!(h.tree(cx).footer.as_deref(), Some("2 sessions found"));

    // Nothing.
    h.search("zzz", cx);
    assert_eq!(h.labels(cx), Vec::<String>::new());
    assert_eq!(
        h.tree(cx).footer.as_deref(),
        Some("No sessions match “zzz”")
    );

    // Clearing it brings every section back.
    h.search("", cx);
    assert_eq!(h.labels(cx).len(), 11);
    assert_eq!(h.tree(cx).footer, None);
}

#[gpui::test]
fn the_clear_button_empties_the_search_and_escape_does_too(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, catalogue(), &[], cx);
    h.search("bravo", cx);
    assert_eq!(h.labels(cx), ["bravo"]);
    let clear = bounds("button: Clear search", cx).expect("the clear button shows");
    click(clear.center(), NONE, cx);
    assert_eq!(h.tree(cx).query, "");
    assert_eq!(h.labels(cx).len(), 11);

    h.search("bravo", cx);
    let field = h
        .sidebar(cx)
        .read_with(cx, |sidebar, _| sidebar.search_field());
    let focus = field.read_with(cx, gpui::Focusable::focus_handle);
    cx.update(|window, app| window.focus(&focus, app));
    press("escape", cx);
    assert_eq!(h.tree(cx).query, "");
}

// ----- favourites and recents --------------------------------------------------

#[gpui::test]
fn favorites_have_a_section_a_star_on_the_row_and_a_menu_entry(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    assert!(!h.labels(cx).contains(&"Favorites".to_owned()));
    h.select("session:s4", cx);
    h.perform(ChromeAction::AddFavorite, cx);
    assert_eq!(h.catalog.logged("favorite s4 true"), 1);
    // The Favorites section lists it first, and its row in the tree shows the star.
    assert_eq!(h.ids(cx)[0], "favorite:s4");
    let tree = h.tree(cx);
    let starred = |id: &str| {
        tree.rows
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.favorite)
    };
    assert_eq!(starred("session:s4"), Some(Some(true)));
    assert_eq!(starred("session:s5"), Some(Some(false)));
    assert_eq!(starred(DIRECT), Some(None), "recents have no star");

    // From the menu: the starred row offers Remove from Favorites.
    right_click_row("session:s4", cx);
    let names = h.menu_names(cx);
    assert!(
        names.contains(&"Remove from Favorites".to_owned()),
        "{names:?}"
    );
    assert!(!names.contains(&"Add to Favorites".to_owned()));
    choose("Remove from Favorites", cx);
    assert_eq!(h.catalog.logged("favorite s4 false"), 1);
    assert_ne!(h.ids(cx)[0], "favorite:s4");
}

#[gpui::test]
fn the_star_button_on_a_row_toggles_the_favorite_without_selecting_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, catalogue(), &[], cx);
    h.select("session:s5", cx);
    let row = row_bounds("session:s4", cx);
    cx.simulate_mouse_move(row.center(), None, NONE);
    flush(cx);
    let star = bounds("button: Add alpha to Favorites", cx).expect("the star");
    click(star.center(), NONE, cx);
    assert_eq!(h.catalog.logged("favorite s4 true"), 1);
    assert_eq!(
        h.selection(cx),
        ["session:s5"],
        "the selection did not move"
    );
}

#[gpui::test]
fn a_recent_row_has_a_remove_button_and_a_menu(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let row = row_bounds("recent:s1", cx);
    cx.simulate_mouse_move(row.center(), None, NONE);
    flush(cx);
    let remove = bounds("button: Remove core-rtr-01 from Recent", cx).expect("the × button");
    click(remove.center(), NONE, cx);
    assert_eq!(h.catalog.logged("remove-recent s1"), 1);
    assert!(!h.ids(cx).contains(&"recent:s1".to_owned()));

    // A typed connection: Connect, Save as Session, Remove.
    right_click_row(DIRECT, cx);
    assert_eq!(
        h.menu_names(cx),
        ["Connect", "Save as Session…", "Remove from Recent"]
    );
    choose("Connect", cx);
    assert_eq!(
        h.tabs.opened.borrow().last(),
        Some(&ConnectTarget::Ssh {
            backend: BackendIdentity::Local,
            host: "lab.example.net".to_owned(),
            port: 2222,
            user: Some("ops".to_owned()),
            credential: Some("p1".into()),
        })
    );
}

#[gpui::test]
fn a_saved_recent_offers_connect_and_remove_only(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    right_click_row("recent:s1", cx);
    assert_eq!(h.menu_names(cx), ["Connect", "Remove from Recent"]);
    choose("Remove from Recent", cx);
    assert_eq!(h.catalog.logged("remove-recent s1"), 1);
}

#[gpui::test]
fn save_as_session_asks_for_a_name_and_saves_the_host(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    h.select(DIRECT, cx);
    h.perform(ChromeAction::SaveRecent, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.save_session_dialog())
        .expect("the name dialog is open");
    let name = dialog.read_with(cx, |dialog, _| dialog.name_field());
    assert_eq!(
        name.read_with(cx, |field, _| field.text().to_owned()),
        "ops@lab.example.net:2222"
    );
    name.update(cx, |field, cx| field.set_text("Lab jump", cx));
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(
        h.catalog.logged("save new1 Lab jump lab.example.net:2222"),
        1
    );
    assert!(h.labels(cx).contains(&"Lab jump".to_owned()));
}

// ----- sort and refresh --------------------------------------------------------

#[gpui::test]
fn the_sort_button_cycles_the_order_and_remembers_it_and_refresh_reads_again(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let top = |h: &Harness, cx: &mut VisualTestContext| {
        h.labels(cx)
            .into_iter()
            .skip_while(|label| label != "Spare")
            .collect::<Vec<_>>()
    };
    assert_eq!(
        top(&h, cx),
        ["Spare", "core-rtr-01", "alpha", "bravo", "Lab key (key)"]
    );
    let sort = bounds("button: Sort Sessions", cx).expect("the sort button");
    click(sort.center(), NONE, cx);
    assert_eq!(
        top(&h, cx),
        ["Spare", "alpha", "bravo", "core-rtr-01", "Lab key (key)"]
    );
    assert_eq!(h.settings.value("sidebar.sort").as_deref(), Some("name"));
    click(sort.center(), NONE, cx);
    assert_eq!(h.settings.value("sidebar.sort").as_deref(), Some("recent"));
    click(sort.center(), NONE, cx);
    assert_eq!(h.settings.value("sidebar.sort").as_deref(), Some("manual"));

    let loads = h.catalog.logged("load");
    let refresh = bounds("button: Refresh", cx).expect("the refresh button");
    click(refresh.center(), NONE, cx);
    assert_eq!(h.catalog.logged("load"), loads + 1);
}

#[gpui::test]
fn a_remembered_sort_and_width_are_read_when_the_window_opens(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        catalogue(),
        &[("sidebar.sort", "name"), ("sidebar.width", "333")],
        cx,
    );
    let ids = h.ids(cx);
    let position = |id: &str| ids.iter().position(|row| row == id).expect(id);
    assert!(position("session:s4") < position("session:s1"));
    let handle = row_bounds("session:s4", cx);
    let _ = handle;
    let resize = bounds("sidebar-resize", cx).expect("the resize handle");
    assert!(
        (f32::from(resize.center().x) - 333.).abs() < 8.,
        "the handle sits on the remembered edge: {:?}",
        resize.center()
    );
}

// ----- multi-select --------------------------------------------------------------

#[gpui::test]
fn ctrl_click_toggles_and_shift_click_selects_a_range(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    click(row_bounds("session:s1", cx).center(), NONE, cx);
    assert_eq!(h.selection(cx), ["session:s1"]);
    click(row_bounds("session:s5", cx).center(), CTRL, cx);
    assert_eq!(h.selection(cx), ["session:s1", "session:s5"]);
    click(row_bounds("session:s1", cx).center(), CTRL, cx);
    assert_eq!(h.selection(cx), ["session:s5"]);
    // Shift: from the anchor (the last row clicked) to the row.
    click(row_bounds("session:s5", cx).center(), NONE, cx);
    click(row_bounds("session:s1", cx).center(), SHIFT, cx);
    assert_eq!(h.selection(cx), ["session:s1", "session:s4", "session:s5"]);
    click(row_bounds("session:s4", cx).center(), NONE, cx);
    assert_eq!(h.selection(cx), ["session:s4"]);
    let tree = h.tree(cx);
    assert!(tree.multiselectable);
    assert_eq!(tree.role, Role::Tree);
    assert!(tree.rows.iter().all(|row| row.role == Role::TreeItem));
}

#[gpui::test]
fn shift_arrows_extend_the_selection(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    h.select("session:s1", cx);
    h.focus_sidebar(cx);
    press("shift-down", cx);
    press("shift-down", cx);
    assert_eq!(h.selection(cx), ["session:s1", "session:s4", "session:s5"]);
    press("down", cx);
    assert_eq!(h.selection(cx), ["profile:p1"]);
}

#[gpui::test]
fn connect_selected_opens_each_session_and_clears_the_selection(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (h, cx) = harness(skin, catalogue(), &[], &mut app);
        let before = h.tab_count(cx);
        click(row_bounds("session:s4", cx).center(), NONE, cx);
        click(row_bounds("session:s5", cx).center(), CTRL, cx);
        h.focus_sidebar(cx);
        let chord = shortcut(ChromeAction::ConnectSelected, skin).expect("a chord");
        assert_eq!(
            chord.display,
            if skin == Skin::MacOs {
                "⇧⌘↩"
            } else {
                "Ctrl+Shift+Enter"
            }
        );
        cx.simulate_keystrokes(chord.gpui);
        flush(cx);
        assert_eq!(h.tabs.saved(), ["s4", "s5"], "{skin:?}");
        assert_eq!(h.tab_count(cx), before + 2, "{skin:?}");
        assert!(
            h.selection(cx).is_empty(),
            "the selection is cleared: {skin:?}"
        );
    }
}

#[test]
fn the_connect_chord_is_the_sidebars_and_conflicts_with_nothing() {
    for skin in SKINS {
        let chord = shortcut(ChromeAction::ConnectSelected, skin).expect("a chord");
        assert_eq!(chord.context, Some("Sidebar"));
        let owners = ChromeAction::every()
            .into_iter()
            .filter(|action| shortcut(*action, skin).is_some_and(|other| other.gpui == chord.gpui))
            .collect::<Vec<_>>();
        assert_eq!(owners, [ChromeAction::ConnectSelected], "{skin:?}");
        let rename = shortcut(ChromeAction::RenameSelection, skin).expect("F2");
        assert_eq!((rename.gpui, rename.context), ("f2", Some("Sidebar")));
    }
}

#[gpui::test]
fn the_menu_of_several_rows_connects_all_and_deletes_selected_with_counts(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    click(row_bounds("session:s4", cx).center(), NONE, cx);
    click(row_bounds("session:s5", cx).center(), CTRL, cx);
    right_click_row("session:s5", cx);
    assert_eq!(h.menu_names(cx), ["Connect All (2)", "Delete Selected (2)"]);
    assert!(h.menu(cx).iter().all(|(_, enabled)| *enabled));
    choose("Delete Selected (2)", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.delete_dialog())
        .expect("the confirmation is open");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.targets().to_vec()),
        [
            DeleteTarget::Session {
                id: "s4".to_owned(),
                name: "alpha".to_owned()
            },
            DeleteTarget::Session {
                id: "s5".to_owned(),
                name: "bravo".to_owned()
            },
        ]
    );
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let accessibility = modal.read_with(cx, |modal, _| modal.accessibility());
    assert_eq!(accessibility.label.as_str(), "Delete 2 items?");
    assert_eq!(
        h.catalog.logged("delete-session"),
        0,
        "nothing before the confirm"
    );
    modal.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(h.catalog.logged("delete-session"), 2);
    assert!(!h.labels(cx).contains(&"alpha".to_owned()));
}

#[gpui::test]
fn the_delete_keys_ask_first(cx: &mut TestAppContext) {
    for key in ["delete", "backspace"] {
        let mut app = cx.clone();
        let (h, cx) = harness(Skin::Windows11, catalogue(), &[], &mut app);
        h.select("session:s4", cx);
        h.focus_sidebar(cx);
        press(key, cx);
        let dialog = h
            .shell
            .read_with(cx, |shell, _| shell.delete_dialog())
            .unwrap_or_else(|| panic!("{key} opens the confirmation"));
        assert_eq!(dialog.read_with(cx, |dialog, _| dialog.targets().len()), 1);
        assert_eq!(h.catalog.logged("delete-session"), 0, "{key}");
    }
}

// ----- rename ----------------------------------------------------------------------

fn type_name(h: &Harness, text: &str, cx: &mut VisualTestContext) {
    let field = h
        .sidebar(cx)
        .read_with(cx, |sidebar, _| sidebar.rename_field())
        .expect("the row is being renamed");
    field.update(cx, |field, cx| field.set_text(text, cx));
    flush(cx);
}

#[gpui::test]
fn f2_renames_in_place_enter_commits_and_escape_cancels(cx: &mut TestAppContext) {
    for skin in [Skin::Windows11, Skin::Gnome] {
        let mut app = cx.clone();
        let (h, cx) = harness(skin, catalogue(), &[], &mut app);
        h.select("session:s4", cx);
        h.focus_sidebar(cx);
        press("f2", cx);
        let sidebar = h.sidebar(cx);
        assert_eq!(
            sidebar.read_with(cx, |sidebar, _| sidebar.renaming().map(ToString::to_string)),
            Some("session:s4".to_owned()),
            "{skin:?}"
        );
        // Escape cancels and gives the keyboard back to the tree.
        type_name(&h, "never", cx);
        press("escape", cx);
        assert!(sidebar.read_with(cx, |sidebar, _| sidebar.renaming().is_none()));
        assert_eq!(h.catalog.logged("rename"), 0);
        assert!(h.labels(cx).contains(&"alpha".to_owned()));

        press("f2", cx);
        type_name(&h, "  gamma ", cx);
        press("enter", cx);
        assert_eq!(
            h.catalog.logged("rename Session(\"s4\") gamma"),
            1,
            "{skin:?}"
        );
        assert!(h.labels(cx).contains(&"gamma".to_owned()));
        // Enter did not connect on the way.
        assert_eq!(h.tabs.saved(), Vec::<String>::new());
    }
}

#[gpui::test]
fn enter_renames_on_macos_and_connects_elsewhere(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, catalogue(), &[], cx);
    h.select("folder:f3", cx);
    h.focus_sidebar(cx);
    press("enter", cx);
    let sidebar = h.sidebar(cx);
    assert_eq!(
        sidebar.read_with(cx, |sidebar, _| sidebar.renaming().map(ToString::to_string)),
        Some("folder:f3".to_owned())
    );
    type_name(&h, "Backup", cx);
    press("enter", cx);
    assert_eq!(h.catalog.logged("rename Folder(\"f3\") Backup"), 1);
    assert!(h.labels(cx).contains(&"Backup".to_owned()));
    assert_eq!(h.tabs.saved(), Vec::<String>::new());

    let mut app = cx.clone();
    let (other, cx) = harness(Skin::Gnome, catalogue(), &[], &mut app);
    other.select("session:s4", cx);
    other.focus_sidebar(cx);
    press("enter", cx);
    assert_eq!(other.tabs.saved(), ["s4"]);
}

// ----- hover ------------------------------------------------------------------------

#[gpui::test]
fn a_row_names_its_host_and_has_connect_and_star_buttons(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let tree = h.tree(cx);
    let lab_sw = tree
        .rows
        .iter()
        .find(|row| row.id == "session:s3")
        .expect("row");
    assert_eq!(lab_sw.description.as_deref(), Some("10.1.1.5:2222"));
    assert_eq!(
        lab_sw.buttons,
        ["Connect lab-sw", "Add lab-sw to Favorites"]
    );
    // The Connect button opens the session and leaves the selection alone.
    h.select("session:s5", cx);
    let over = row_bounds("session:s3", cx).center();
    cx.simulate_mouse_move(over, None, NONE);
    flush(cx);
    let connect = bounds("button: Connect lab-sw", cx).expect("the Connect button");
    click(connect.center(), NONE, cx);
    assert_eq!(h.tabs.saved(), ["s3"]);
    assert_eq!(h.selection(cx), ["session:s5"]);
}

// ----- context menus -------------------------------------------------------------------

#[gpui::test]
fn the_session_menu_lists_connect_edit_duplicate_favorite_host_and_delete(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (h, cx) = harness(skin, catalogue(), &[], &mut app);
        right_click_row("session:s4", cx);
        assert_eq!(
            h.menu_names(cx),
            [
                "Connect",
                "Connect in New Tab",
                "Connect in Split",
                "Open Console",
                "Edit…",
                "Duplicate",
                "Add to Favorites",
                "Copy Host",
                "Delete…"
            ],
            "{skin:?}"
        );
        assert_eq!(
            h.selection(cx),
            ["session:s4"],
            "the right-click selects the row"
        );
        assert!(h.menu(cx).iter().all(|(_, enabled)| *enabled), "{skin:?}");
        cx.simulate_keystrokes("escape");
        flush(cx);
    }
}

#[gpui::test]
fn connect_reuses_an_ended_tab_and_connect_in_new_tab_always_opens_one(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    h.select("session:s4", cx);
    h.perform(ChromeAction::ConnectSession, cx);
    assert_eq!(h.tabs.saved(), ["s4"]);
    h.perform(ChromeAction::ConnectInNewTab, cx);
    assert_eq!(h.tabs.saved(), ["s4", "s4"]);
    assert_eq!(
        h.tab_count(cx),
        3,
        "the local shell and two tabs of the session"
    );
    // While a tab of it is open the menu offers Disconnect.
    right_click_row("session:s4", cx);
    let names = h.menu_names(cx);
    let state = h
        .tree(cx)
        .rows
        .iter()
        .find(|row| row.id == "session:s4")
        .map(|row| row.state);
    assert!(
        names.contains(&"Disconnect".to_owned()),
        "{names:?} {state:?}"
    );
    choose("Disconnect", cx);
    assert_eq!(h.tab_count(cx), 1, "both tabs of the session closed");
    right_click_row("session:s4", cx);
    assert!(!h.menu_names(cx).contains(&"Disconnect".to_owned()));
}

#[gpui::test]
fn connect_in_split_opens_the_session_beside_the_open_tab(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    h.select("session:s4", cx);
    h.perform(ChromeAction::ConnectInSplit, cx);
    assert_eq!(h.tabs.saved(), ["s4"]);
    assert_eq!(h.tab_count(cx), 1, "it joined the local shell's tab");
    assert_eq!(h.shell.read_with(cx, ShellView::active_pane_count), 2);
}

#[gpui::test]
fn duplicate_and_copy_host_act_on_the_session(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    h.select("session:s3", cx);
    h.perform(ChromeAction::DuplicateSelection, cx);
    assert_eq!(h.catalog.logged("duplicate s3"), 1);
    assert!(h.labels(cx).contains(&"lab-sw (Copy)".to_owned()));
    h.perform(ChromeAction::CopyHost, cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("10.1.1.5"));
}

#[gpui::test]
fn the_folder_menu_connects_all_makes_new_things_renames_expands_and_deletes(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    right_click_row("folder:f1", cx);
    assert_eq!(
        h.menu_names(cx),
        [
            "Connect All",
            "New Session in Folder…",
            "New Subfolder…",
            "Rename",
            "Expand All Folders",
            "Collapse All Folders",
            "Delete…"
        ]
    );
    cx.simulate_keystrokes("escape");
    flush(cx);
    // Connect All opens every session under the folder, subfolders included.
    h.select("folder:f1", cx);
    h.perform(ChromeAction::ConnectAll, cx);
    assert_eq!(h.tabs.saved(), ["s3", "s2"]);

    // Collapse All and Expand All.
    h.perform(ChromeAction::CollapseAll, cx);
    assert_eq!(
        h.labels(cx)
            .iter()
            .filter(|label| *label == "edge-fw")
            .count(),
        0
    );
    h.perform(ChromeAction::ExpandAll, cx);
    assert!(h.labels(cx).contains(&"edge-fw".to_owned()));

    // New Session in Folder starts in the folder.
    h.select("folder:f3", cx);
    h.perform(ChromeAction::NewSessionInFolder, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.session_dialog())
        .expect("the session form opens");
    let folder = dialog.read_with(cx, |dialog, _| dialog.folder_picker());
    assert_eq!(
        folder.read_with(cx, |picker, _| picker.selected().to_owned()),
        "f3"
    );
}

#[gpui::test]
fn a_favorite_rows_menu_is_connect_and_remove(cx: &mut TestAppContext) {
    let mut data = catalogue();
    data.snapshot.sessions[3].favorite = true;
    let (h, cx) = harness(Skin::Gnome, data, &[], cx);
    right_click_row("favorite:s4", cx);
    assert_eq!(h.menu_names(cx), ["Connect", "Remove from Favorites"]);
}

#[gpui::test]
fn a_profile_rows_menu_is_edit_duplicate_delete_and_duplicate_opens_a_copy(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    right_click_row("profile:p1", cx);
    assert_eq!(h.menu_names(cx), ["Edit…", "Duplicate", "Delete…"]);
    choose("Duplicate", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.profile_dialog())
        .expect("the profile form opens");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let title = modal.read_with(cx, |modal, _| modal.accessibility().label.to_string());
    assert_eq!(title, "Duplicate credential profile");
    let name = dialog.read_with(cx, |dialog, _| dialog.name_field());
    assert_eq!(
        name.read_with(cx, |field, _| field.text().to_owned()),
        "Lab key copy"
    );
}

#[gpui::test]
fn the_empty_area_menu_makes_new_things_and_opens_or_closes_all(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    h.select("session:s4", cx);
    let empty = bounds("sidebar-empty-area", cx).expect("the empty area below the rows");
    right_click(empty.center(), cx);
    assert_eq!(
        h.menu_names(cx),
        [
            "New Session…",
            "New Folder…",
            "Quick Connect…",
            "Expand All Folders",
            "Collapse All Folders"
        ]
    );
    assert!(h.selection(cx).is_empty(), "the selection is cleared");
    assert!(h.menu_is_open(cx));
}

#[gpui::test]
fn every_tree_action_is_in_the_sessions_menu_only_with_a_catalogue(cx: &mut TestAppContext) {
    let _ = cx;
    let tree = |actions: ActionSet| {
        menu_tree(actions, Skin::Gnome)
            .into_iter()
            .flat_map(|group| group.items)
            .map(|item| item.action)
            .collect::<Vec<_>>()
    };
    let without = tree(ActionSet::local_shell(Skin::Gnome, false));
    let with = tree(ActionSet::local_shell(Skin::Gnome, false).with_sessions());
    for action in [
        ChromeAction::ConnectSelected,
        ChromeAction::ConnectSession,
        ChromeAction::ConnectInNewTab,
        ChromeAction::ConnectInSplit,
        ChromeAction::DisconnectSession,
        ChromeAction::ConnectAll,
        ChromeAction::DuplicateSelection,
        ChromeAction::AddFavorite,
        ChromeAction::RemoveFavorite,
        ChromeAction::CopyHost,
        ChromeAction::NewSessionInFolder,
        ChromeAction::NewSubfolder,
        ChromeAction::RenameSelection,
        ChromeAction::ExpandAll,
        ChromeAction::CollapseAll,
        ChromeAction::SaveRecent,
        ChromeAction::RemoveRecent,
        ChromeAction::SortSessions,
        ChromeAction::RefreshSessions,
    ] {
        assert!(!without.contains(&action), "{action:?}");
        assert!(with.contains(&action), "{action:?}");
    }
}

// ----- drag and drop ---------------------------------------------------------------------

#[gpui::test]
fn dragging_a_session_between_rows_reorders_with_an_insertion_line(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let from = row_bounds("session:s5", cx).center();
    let over = row_bounds("session:s1", cx);
    // The top half of a session row: the line is on its top edge.
    drag_to(from, inside(over, 0.5, 0.2), cx);
    let line = bounds("sidebar-drop-before", cx).expect("the insertion line shows");
    assert!(
        (f32::from(line.origin.y) - f32::from(over.origin.y)).abs() < 3.,
        "the line is on the row's top edge"
    );
    assert!(bounds("sidebar-drop-after", cx).is_none());
    release(inside(over, 0.5, 0.2), cx);
    assert_eq!(h.catalog.logged("arrange"), 1);
    let ids = h.ids(cx);
    let position = |id: &str| ids.iter().position(|row| row == id).expect(id);
    assert!(position("session:s5") < position("session:s1"));
    assert!(position("session:s1") < position("session:s4"));
    assert!(
        bounds("sidebar-drop-before", cx).is_none(),
        "the line goes with the drag"
    );
}

#[gpui::test]
fn dropping_on_the_bottom_half_places_the_row_after(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let from = row_bounds("session:s1", cx).center();
    let over = row_bounds("session:s5", cx);
    drag_to(from, inside(over, 0.5, 0.8), cx);
    assert!(bounds("sidebar-drop-after", cx).is_some());
    release(inside(over, 0.5, 0.8), cx);
    let ids = h.ids(cx);
    let position = |id: &str| ids.iter().position(|row| row == id).expect(id);
    assert!(position("session:s5") < position("session:s1"));
}

#[gpui::test]
fn dropping_on_a_folder_moves_the_session_inside_and_a_zone_shows(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, catalogue(), &[], cx);
    let from = row_bounds("session:s4", cx).center();
    let spare = row_bounds("folder:f3", cx);
    drag_to(from, spare.center(), cx);
    assert!(
        bounds("sidebar-drop-into", cx).is_some(),
        "the folder is outlined"
    );
    release(spare.center(), cx);
    assert_eq!(h.catalog.session("s4").folder_id.as_deref(), Some("f3"));
    // The folder opened so the session is in view.
    assert!(h.labels(cx).contains(&"alpha".to_owned()));
    let tree = h.tree(cx);
    let alpha = tree
        .rows
        .iter()
        .find(|row| row.id == "session:s4")
        .expect("row");
    assert_eq!(alpha.level, 2);
}

#[gpui::test]
fn a_drag_resting_on_a_collapsed_folder_opens_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    // Close Lab, then drag a session over it and wait.
    let chevron = bounds("sidebar-row:folder:f1", cx).expect("row");
    click(
        point(chevron.left() + px(14.), chevron.center().y),
        NONE,
        cx,
    );
    assert!(
        !h.labels(cx).contains(&"lab-sw".to_owned()),
        "Lab is closed"
    );
    let from = row_bounds("session:s4", cx).center();
    let lab = row_bounds("folder:f1", cx);
    drag_to(from, lab.center(), cx);
    assert!(!h.labels(cx).contains(&"lab-sw".to_owned()));
    cx.executor().advance_clock(Duration::from_millis(600));
    flush(cx);
    assert!(
        h.labels(cx).contains(&"lab-sw".to_owned()),
        "the folder opened"
    );
    release(lab.center(), cx);
}

#[gpui::test]
fn dropping_on_the_empty_area_moves_a_session_to_the_top_level(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let from = row_bounds("session:s3", cx).center();
    let empty = bounds("sidebar-empty-area", cx).expect("the empty area");
    drag_to(from, empty.center(), cx);
    assert!(
        bounds("sidebar-drop-root", cx).is_some(),
        "the list is highlighted"
    );
    release(empty.center(), cx);
    assert_eq!(h.catalog.session("s3").folder_id, None);
}

#[gpui::test]
fn dragging_a_selected_row_moves_the_whole_selection_and_a_folder_not_into_itself(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    click(row_bounds("session:s4", cx).center(), NONE, cx);
    click(row_bounds("session:s5", cx).center(), CTRL, cx);
    let spare = row_bounds("folder:f3", cx);
    drag_to(row_bounds("session:s5", cx).center(), spare.center(), cx);
    release(spare.center(), cx);
    assert_eq!(h.catalog.session("s4").folder_id.as_deref(), Some("f3"));
    assert_eq!(h.catalog.session("s5").folder_id.as_deref(), Some("f3"));

    // A folder dragged over a folder inside it shows no drop.
    let lab = row_bounds("folder:f1", cx);
    let edge = row_bounds("folder:f2", cx);
    drag_to(lab.center(), edge.center(), cx);
    assert!(bounds("sidebar-drop-into", cx).is_none());
    release(edge.center(), cx);
    assert_eq!(
        h.catalog.logged("arrange"),
        1,
        "only the first drop arranged"
    );
}

#[gpui::test]
fn favorites_and_recents_do_not_drag(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let from = row_bounds("recent:s1", cx).center();
    let spare = row_bounds("folder:f3", cx);
    drag_to(from, spare.center(), cx);
    assert!(bounds("sidebar-drop-into", cx).is_none());
    release(spare.center(), cx);
    assert_eq!(h.catalog.logged("arrange"), 0);
}

#[gpui::test]
fn dragging_a_session_onto_the_terminal_opens_it_and_onto_an_edge_splits(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let pane = h.shell.read_with(cx, |shell, cx| {
        shell
            .tab_strip()
            .read(cx)
            .active_id()
            .expect("the local shell's tab")
    });
    let area = bounds(&format!("pane-{pane}"), cx).expect("the terminal area");
    // The middle: a tab of its own.
    let from = row_bounds("session:s4", cx).center();
    drag_to(from, area.center(), cx);
    assert!(
        bounds("pane-drop-zone", cx).is_some(),
        "the drop zone shows"
    );
    release(area.center(), cx);
    assert_eq!(h.tabs.saved(), ["s4"]);
    assert_eq!(h.tab_count(cx), 2);

    // The right edge of the first tab: a split.
    let first = h
        .shell
        .read_with(cx, |shell, cx| shell.tab_strip().read(cx).tabs()[0].id);
    h.shell.update_in(cx, |shell, _window, cx| {
        shell
            .tab_strip()
            .update(cx, |strip, cx| strip.select(first, cx));
    });
    flush(cx);
    let area = bounds(&format!("pane-{first}"), cx).expect("the terminal area");
    let from = row_bounds("session:s5", cx).center();
    drag_to(from, inside(area, 0.95, 0.5), cx);
    let zone = bounds("pane-drop-zone", cx).expect("the drop zone shows");
    assert!(zone.size.width < area.size.width, "half of the pane");
    release(inside(area, 0.95, 0.5), cx);
    assert_eq!(h.tabs.saved(), ["s4", "s5"]);
    assert_eq!(h.shell.read_with(cx, ShellView::active_pane_count), 2);
    assert_eq!(
        h.tab_count(cx),
        2,
        "the session joined the split, not a tab"
    );
}

// ----- the resize handle -----------------------------------------------------------------

#[gpui::test]
fn the_sidebar_is_resized_by_dragging_its_handle_and_the_width_is_remembered(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    let handle = bounds("sidebar-resize", cx).expect("the resize handle");
    let start = handle.center();
    drag_to(start, point(start.x + px(80.), start.y), cx);
    release(point(start.x + px(80.), start.y), cx);
    let moved = bounds("sidebar-resize", cx).expect("the handle");
    assert!(
        (f32::from(moved.center().x - start.x) - 80.).abs() < 4.,
        "the edge followed the pointer: {:?} to {:?}",
        start,
        moved.center()
    );
    let stored: f32 = h
        .settings
        .value("sidebar.width")
        .expect("the width is stored")
        .parse()
        .expect("a number");
    assert!(
        (stored - f32::from(moved.center().x)).abs() < 6.,
        "{stored}"
    );

    // Never narrower than a usable column.
    let at = moved.center();
    drag_to(at, point(px(10.), at.y), cx);
    release(point(px(10.), at.y), cx);
    let narrowest = bounds("sidebar-resize", cx).expect("the handle");
    assert!(f32::from(narrowest.center().x) >= 190.);
    assert_eq!(h.skin, Skin::Gnome);
}

#[gpui::test]
fn the_resize_handle_is_a_named_splitter_and_the_arrow_keys_move_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, catalogue(), &[], cx);
    let before = bounds("sidebar-resize", cx).expect("the handle").center().x;
    let focus = h.shell.read_with(cx, |shell, _| shell.resize_focus());
    cx.update(|window, app| window.focus(&focus, app));
    press("right", cx);
    let after = bounds("sidebar-resize", cx).expect("the handle").center().x;
    assert!((f32::from(after - before) - 16.).abs() < 2.);
    assert!(h.settings.value("sidebar.width").is_some());
}

// ----- Quick connect ------------------------------------------------------------------------

#[gpui::test]
fn quick_connect_lists_recent_connections_and_choosing_one_fills_the_form(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    h.perform(ChromeAction::QuickConnect, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.quick_connect_dialog())
        .expect("Quick connect is open");
    let row = bounds("list-row: ops@lab.example.net:2222", cx).expect("the recent connection");
    click(row.center(), NONE, cx);
    let host = dialog.read_with(cx, |dialog, _| dialog.host_field());
    let port = dialog.read_with(cx, |dialog, _| dialog.port_field());
    let user = dialog.read_with(cx, |dialog, _| dialog.user_field());
    let auth = dialog.read_with(cx, |dialog, _| dialog.auth_picker());
    assert_eq!(
        host.read_with(cx, |field, _| field.text().to_owned()),
        "lab.example.net"
    );
    assert_eq!(
        port.read_with(cx, |field, _| field.text().to_owned()),
        "2222"
    );
    assert_eq!(
        user.read_with(cx, |field, _| field.text().to_owned()),
        "ops"
    );
    assert_eq!(
        auth.read_with(cx, |picker, _| picker.selected().to_owned()),
        "p1"
    );
}

#[gpui::test]
fn connect_and_save_asks_for_a_name_saves_the_session_and_connects(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    h.perform(ChromeAction::QuickConnect, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.quick_connect_dialog())
        .expect("open");
    let host = dialog.read_with(cx, |dialog, _| dialog.host_field());
    host.update(cx, |field, cx| field.set_text("new.example.net", cx));
    let save = bounds("button: Connect & Save…", cx).expect("the button");
    click(save.center(), NONE, cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.quick_connect_dialog())
            .is_none(),
        "Quick connect closed"
    );
    let name_dialog = h
        .shell
        .read_with(cx, |shell, _| shell.save_session_dialog())
        .expect("the session name is asked for");
    let name = name_dialog.read_with(cx, |dialog, _| dialog.name_field());
    assert_eq!(
        name.read_with(cx, |field, _| field.text().to_owned()),
        "new.example.net"
    );
    name.update(cx, |field, cx| field.set_text("New box", cx));
    let modal = name_dialog.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(h.catalog.logged("save new1 New box new.example.net:22"), 1);
    assert!(
        matches!(
            h.tabs.opened.borrow().last(),
            Some(ConnectTarget::Ssh { host, .. }) if host == "new.example.net"
        ),
        "the connection opened"
    );
    assert!(h.labels(cx).contains(&"New box".to_owned()));
}

// ----- accessibility -------------------------------------------------------------------------

#[gpui::test]
fn the_tree_names_every_row_and_marks_the_selection(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    click(row_bounds("session:s4", cx).center(), NONE, cx);
    click(row_bounds("folder:f3", cx).center(), CTRL, cx);
    let tree = h.tree(cx);
    assert_eq!(tree.label.as_str(), "Navigation");
    assert!(tree.multiselectable);
    for row in &tree.rows {
        assert!(!row.label.is_empty(), "{}", row.id);
        assert_eq!(row.role, Role::TreeItem);
        assert!(row.position_in_set >= 1 && row.position_in_set <= row.size_of_set);
    }
    let selected = tree
        .rows
        .iter()
        .filter(|row| row.selected)
        .map(|row| row.label.to_string())
        .collect::<Vec<_>>();
    assert_eq!(selected, ["Spare", "alpha"]);
    let lab = tree
        .rows
        .iter()
        .find(|row| row.id == "folder:f1")
        .expect("Lab");
    assert_eq!(
        (lab.expanded, lab.icon),
        (Some(true), Some(IconName::ChevronDown))
    );
    assert_eq!(lab.level, 1);
    let edge = tree
        .rows
        .iter()
        .find(|row| row.id == "folder:f2")
        .expect("Edge");
    assert_eq!(edge.level, 2);
}

#[gpui::test]
fn leaving_the_rename_field_commits_the_name_and_keeps_the_keyboard_where_it_went(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Gnome, catalogue(), &[], cx);
    // Focus events reach listeners only in an active window.
    cx.update(|window, _| window.activate_window());
    h.select("session:s4", cx);
    h.focus_sidebar(cx);
    press("f2", cx);
    type_name(&h, "delta", cx);
    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("a terminal");
    let handle = terminal.read_with(cx, gpui::Focusable::focus_handle);
    cx.update(|window, app| window.focus(&handle, app));
    flush(cx);
    let sidebar = h.sidebar(cx);
    assert!(sidebar.read_with(cx, |sidebar, _| sidebar.renaming().is_none()));
    assert_eq!(h.catalog.logged("rename Session(\"s4\") delta"), 1);
    assert!(
        cx.update(|window, _| handle.is_focused(window)),
        "the terminal keeps the keyboard"
    );

    // An unchanged name renames nothing.
    h.focus_sidebar(cx);
    press("f2", cx);
    cx.update(|window, app| window.focus(&handle, app));
    flush(cx);
    assert_eq!(h.catalog.logged("rename"), 1);
}

// ----- collapsible sections (M1.5-T8) -----------------------------------------------

#[gpui::test]
fn the_favorites_recent_and_credentials_headings_hide_and_show_their_rows(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, catalogue(), &[], cx);
    for section in ["Recent", "Credentials"] {
        assert!(
            bounds(&format!("button: Hide {section}"), cx).is_some(),
            "{section} has a disclosure"
        );
    }
    assert!(
        bounds("button: Hide Sessions", cx).is_none(),
        "the sessions always show"
    );
    let recent = h
        .ids(cx)
        .into_iter()
        .filter(|id| id.starts_with("recent:"))
        .collect::<Vec<_>>();
    assert_eq!(recent.len(), 2);
    h.select("recent:s1", cx);

    let disclosure = bounds("button: Hide Recent", cx).expect("drawn");
    click(disclosure.center(), Modifiers::default(), cx);
    let sidebar = h.sidebar(cx);
    assert!(sidebar.read_with(cx, |sidebar, _| sidebar.section_collapsed("recent")));
    assert!(
        !h.ids(cx).iter().any(|id| id.starts_with("recent:")),
        "the rows are hidden"
    );
    assert!(h.selection(cx).is_empty(), "a hidden row is not selected");
    let show = bounds("button: Show Recent", cx).expect("the heading stays with its button");
    click(show.center(), Modifiers::default(), cx);
    assert!(!sidebar.read_with(cx, |sidebar, _| sidebar.section_collapsed("recent")));
    assert_eq!(
        h.ids(cx)
            .into_iter()
            .filter(|id| id.starts_with("recent:"))
            .collect::<Vec<_>>(),
        recent
    );

    // Expand All shows a collapsed section again, for the keyboard.
    sidebar.update(cx, |sidebar, cx| sidebar.toggle_section("profiles", cx));
    flush(cx);
    assert!(!h.ids(cx).iter().any(|id| id.starts_with("profile:")));
    h.perform(ChromeAction::ExpandAll, cx);
    assert!(h.ids(cx).iter().any(|id| id.starts_with("profile:")));
}

#[gpui::test]
fn f2_renames_the_row_that_a_mouse_click_selected(cx: &mut TestAppContext) {
    for skin in [Skin::Windows11, Skin::Gnome] {
        let mut app = cx.clone();
        let (h, cx) = harness(skin, catalogue(), &[], &mut app);
        click(row_bounds("session:s4", cx).center(), NONE, cx);
        press("f2", cx);
        assert_eq!(
            h.sidebar(cx)
                .read_with(cx, |sidebar, _| sidebar.renaming().map(ToString::to_string)),
            Some("session:s4".to_owned()),
            "{skin:?}: F2 after a click renames the clicked row"
        );
    }
}
