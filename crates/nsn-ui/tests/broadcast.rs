//! M2-T12: Broadcast Command — the action over a multi-selection, the modal,
//! the command warning, the results and their export.
//!
//! Fakes only: an in-memory catalogue, a tab source and a Broadcast source
//! that answers with the events the test scripts. No threads or sockets.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualContext, VisualTestContext};
use nsn_backend::SessionCatalogSnapshot;
use nsn_core::{
    BulkEvent, BulkOutcome, BulkRequest, BulkResult, Folder, Osc52Policy, Placement, SavedSession,
    SessionProtocol, TreeNode,
};
use nsn_ui::bulk_source::BulkSource;
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceFailure,
    SourceReply,
};
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::{IconName, Modal};
use tokio::sync::{mpsc as async_mpsc, oneshot};

const SKIN: Skin = Skin::Gnome;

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

fn answered<T>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

// ----- fakes ---------------------------------------------------------------

#[derive(Default)]
struct FakeTabs {
    commands: RefCell<Vec<mpsc::Receiver<TabCommand>>>,
    events: RefCell<Vec<TabEventSender>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        _request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        self.events.borrow_mut().push(events);
        let (input, commands) = mpsc::channel();
        self.commands.borrow_mut().push(commands);
        Ok(input)
    }
}

/// A catalogue that only loads.
struct FakeSessions(CatalogData);

impl SessionsSource for FakeSessions {
    fn load(&self) -> SourceReply<CatalogData> {
        answered(Ok(self.0.clone()))
    }
    fn save_session(&self, id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        answered(Ok(id.unwrap_or("new").to_owned()))
    }
    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        answered(Ok(()))
    }
    fn rename(&self, _node: TreeNode, _name: &str) -> SourceReply<()> {
        answered(Ok(()))
    }
    fn arrange(&self, _placements: Vec<Placement>) -> SourceReply<()> {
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

/// A Broadcast source that records requests and plays back a script.
#[derive(Default)]
struct FakeBulk {
    requests: RefCell<Vec<BulkRequest>>,
    script: RefCell<Vec<BulkEvent>>,
    /// Senders kept so the stream stays open until the test lets it end.
    open: RefCell<Vec<async_mpsc::Sender<BulkEvent>>>,
    keep_open: RefCell<bool>,
    exported: RefCell<Vec<(PathBuf, String)>>,
}

impl BulkSource for FakeBulk {
    fn run(&self, request: BulkRequest) -> SourceReply<async_mpsc::Receiver<BulkEvent>> {
        self.requests.borrow_mut().push(request);
        let (sender, receiver) = async_mpsc::channel(32);
        for event in self.script.borrow_mut().drain(..) {
            assert!(sender.try_send(event).is_ok());
        }
        if *self.keep_open.borrow() {
            self.open.borrow_mut().push(sender);
        }
        answered(Ok(receiver))
    }

    fn export(&self, path: &Path, text: String) -> SourceReply<()> {
        self.exported.borrow_mut().push((path.to_path_buf(), text));
        answered(Ok(()))
    }
}

fn session(id: &str, name: &str, folder: Option<&str>) -> SavedSession {
    SavedSession {
        id: id.to_owned(),
        name: name.to_owned(),
        folder_id: folder.map(str::to_owned),
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some(format!("{name}.lab")),
        port: Some(22),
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
        scrollback_lines: Some(1000),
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

/// Seven sessions in the folder "Lab", one outside it, and an empty folder.
fn catalogue() -> CatalogData {
    let mut sessions = (1..=7)
        .map(|n| session(&format!("r{n}"), &format!("rtr-{n}"), Some("lab")))
        .collect::<Vec<_>>();
    sessions.push(session("solo", "solo", None));
    let folder = |id: &str, name: &str, position: i64| Folder {
        id: id.to_owned(),
        name: name.to_owned(),
        parent_id: None,
        position,
        created_at: 0,
        updated_at: 0,
    };
    CatalogData {
        snapshot: SessionCatalogSnapshot {
            folders: vec![folder("lab", "Lab", 0), folder("empty", "Empty", 1)],
            sessions,
            recents: Vec::new(),
            jump_hosts: Vec::new(),
        },
        profiles: Vec::new(),
    }
}

struct Rig {
    shell: Entity<ShellView>,
    bulk: Rc<FakeBulk>,
}

fn rig(with_bulk: bool, cx: &mut TestAppContext) -> (Rig, &mut VisualTestContext) {
    let bulk = Rc::new(FakeBulk::default());
    let mut actions = ActionSet::local_shell(SKIN, false).with_sessions();
    if with_bulk {
        actions = actions.with_broadcast();
    }
    let (shell_bulk, chrome) = (Rc::clone(&bulk), actions.clone());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            SKIN,
            tokens(SKIN, Theme::dark()),
            chrome,
            Rc::new(FakeTabs::default()),
            None,
            window,
            cx,
        );
        shell.set_sessions_source(Rc::new(FakeSessions(catalogue())), window, cx);
        if with_bulk {
            shell.set_bulk_source(shell_bulk, window, cx);
        }
        shell
    });
    cx.update(|_, app| install_chrome(app, SKIN, &actions).expect("chrome installs"));
    cx.update(|window, _| window.activate_window());
    flush(cx);
    (Rig { shell, bulk }, cx)
}

impl Rig {
    fn select(&self, row: &str, cx: &mut VisualTestContext) {
        let sidebar = self
            .shell
            .read_with(cx, |shell, _| shell.sidebar())
            .expect("a catalogue");
        sidebar.update(cx, |sidebar, sidebar_cx| sidebar.select(row, sidebar_cx));
        flush(cx);
    }

    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn enabled(&self, cx: &mut VisualTestContext) -> bool {
        self.shell.update_in(cx, |shell, window, cx| {
            shell
                .menu_state(window, cx)
                .is_enabled(ChromeAction::BroadcastCommand)
        })
    }

    fn shown(&self, cx: &mut VisualTestContext) -> bool {
        self.shell.update_in(cx, |shell, window, cx| {
            shell
                .menu_state(window, cx)
                .is_shown(ChromeAction::BroadcastCommand)
        })
    }

    /// Select the Lab folder (seven sessions) and open the modal.
    fn open(&self, cx: &mut VisualTestContext) {
        self.select("folder:lab", cx);
        self.perform(ChromeAction::BroadcastCommand, cx);
    }

    /// Type `command` into the open modal and press Execute.
    fn execute(&self, command: &str, cx: &mut VisualTestContext) {
        let dialog = self
            .shell
            .read_with(cx, |shell, _| shell.broadcast_dialog())
            .expect("the Broadcast modal");
        dialog
            .read_with(cx, |dialog, _| dialog.command_area())
            .update(cx, |area, area_cx| area.set_text(command, area_cx));
        let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
        modal.update_in(cx, Modal::confirm);
        flush(cx);
    }

    fn results(
        &self,
        cx: &mut VisualTestContext,
    ) -> Entity<nsn_ui::dialogs::BroadcastResultsDialog> {
        self.shell
            .read_with(cx, |shell, _| shell.broadcast_results_dialog())
            .expect("the results modal")
    }
}

fn finished(name: &str, outcome: BulkOutcome, output: &str) -> BulkEvent {
    BulkEvent::Finished(BulkResult {
        session_id: name.to_lowercase(),
        name: name.to_owned(),
        host: format!("{name}.lab"),
        outcome,
        output: output.to_owned(),
        truncated: false,
        elapsed: Duration::from_millis(500),
    })
}

// ----- the action ----------------------------------------------------------

#[gpui::test]
fn it_works_only_with_a_multi_selection_of_saved_sessions(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    assert!(r.shown(cx));
    assert!(!r.enabled(cx), "nothing is selected");
    r.select("session:solo", cx);
    assert!(!r.enabled(cx), "one session is not a multi-selection");
    r.perform(ChromeAction::BroadcastCommand, cx);
    assert!(r.shell.read_with(cx, |s, _| s.broadcast_dialog()).is_none());
    r.select("folder:empty", cx);
    assert!(!r.enabled(cx), "an empty folder holds no session");
    r.select("folder:lab", cx);
    assert!(r.enabled(cx));
}

#[gpui::test]
fn without_a_source_the_action_is_not_in_the_menus(cx: &mut TestAppContext) {
    let (r, cx) = rig(false, cx);
    r.select("folder:lab", cx);
    assert!(!r.shown(cx));
    r.perform(ChromeAction::BroadcastCommand, cx);
    assert!(r.shell.read_with(cx, |s, _| s.broadcast_dialog()).is_none());
}

// ----- the modal -----------------------------------------------------------

#[gpui::test]
fn the_modal_counts_its_targets_and_names_five_then_more(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    r.open(cx);
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.broadcast_dialog())
        .expect("the modal");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let title = modal.read_with(cx, |modal, _| modal.accessibility().label);
    assert_eq!(title, "Broadcast Command to 7 Sessions");
    let (shown, more) = dialog.read_with(cx, |dialog, _| dialog.listing());
    assert_eq!(shown.len(), 5);
    assert_eq!(shown[0], "\u{2022} rtr-1");
    assert_eq!(more.as_deref(), Some("+2 more"));
}

#[gpui::test]
fn an_empty_command_is_refused_and_ctrl_or_cmd_enter_runs(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    r.open(cx);
    r.execute("   ", cx);
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.broadcast_dialog())
        .expect("still open");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()),
        Some("Enter a command to run.".to_owned()),
        "an empty command is refused"
    );
    assert!(r.bulk.requests.borrow().is_empty());

    let area = dialog.read_with(cx, |dialog, _| dialog.command_area());
    area.update(cx, |area, area_cx| area.set_text("show version", area_cx));
    flush(cx);
    cx.focus(&area);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    flush(cx);
    assert_eq!(r.bulk.requests.borrow().len(), 1);
    assert_eq!(r.bulk.requests.borrow()[0].command, "show version");
}

#[gpui::test]
fn execute_sends_the_command_and_timeout_to_every_target_and_opens_the_results(
    cx: &mut TestAppContext,
) {
    let (r, cx) = rig(true, cx);
    r.open(cx);
    r.execute("show version", cx);
    let requests = r.bulk.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].command, "show version");
    assert_eq!(requests[0].timeout, Duration::from_secs(30), "the default");
    assert_eq!(requests[0].sessions.len(), 7);
    assert!(requests[0].sessions.contains(&"r3".to_owned()));
    drop(requests);
    let results = r.results(cx);
    let title = results.read_with(cx, |dialog, cx| {
        dialog.modal().read(cx).accessibility().label
    });
    assert_eq!(title, "Broadcast Results (7)");
}

// ----- the command warning -------------------------------------------------

#[gpui::test]
fn a_flagged_command_passes_the_warning_once_before_anything_is_sent(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    r.open(cx);
    r.execute("reload", cx);
    assert!(
        r.bulk.requests.borrow().is_empty(),
        "nothing is sent before the answer"
    );
    let warning = r
        .shell
        .read_with(cx, |shell, _| shell.broadcast_warning_dialog())
        .expect("the command warning");
    let modal = warning.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(r.bulk.requests.borrow().len(), 1);
    assert!(
        r.shell
            .read_with(cx, |shell, _| shell.broadcast_warning_dialog())
            .is_none(),
        "it is asked once"
    );
    assert!(
        r.shell
            .read_with(cx, |s, _| s.broadcast_results_dialog())
            .is_some()
    );
}

#[gpui::test]
fn cancelling_the_warning_brings_the_modal_back_with_the_command(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    r.open(cx);
    r.execute("reload", cx);
    let warning = r
        .shell
        .read_with(cx, |shell, _| shell.broadcast_warning_dialog())
        .expect("the command warning");
    let modal = warning.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert!(r.bulk.requests.borrow().is_empty());
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.broadcast_dialog())
        .expect("the modal is back");
    let text = dialog
        .read_with(cx, |dialog, _| dialog.command_area())
        .read_with(cx, |area, _| area.text().to_owned());
    assert_eq!(text, "reload");
}

// ----- the results ---------------------------------------------------------

#[gpui::test]
fn results_arrive_as_rows_with_a_status_icon_that_open_to_the_output(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    *r.bulk.keep_open.borrow_mut() = true;
    *r.bulk.script.borrow_mut() = vec![
        finished("Core", BulkOutcome::Success, "IOS 17\n"),
        finished("Edge", BulkOutcome::Error("Could not connect".into()), ""),
    ];
    r.open(cx);
    r.execute("show version", cx);
    let results = r.results(cx);
    assert!(results.read_with(cx, |dialog, _| dialog.is_running()));
    let rows = results.read_with(cx, |dialog, _| dialog.rows());
    assert_eq!(
        rows.iter().map(|row| row.icon).collect::<Vec<_>>(),
        [IconName::Ok, IconName::Error]
    );
    assert!(rows.iter().all(|row| !row.expanded));

    // A third arrives later: a timeout and a refused login.
    let sender = r.bulk.open.borrow()[0].clone();
    assert!(
        sender
            .try_send(finished("Wan", BulkOutcome::Timeout, ""))
            .is_ok()
    );
    assert!(
        sender
            .try_send(finished("Lab", BulkOutcome::AuthFailed, ""))
            .is_ok()
    );
    flush(cx);
    let rows = results.read_with(cx, |dialog, _| dialog.rows());
    assert_eq!(
        rows.iter().map(|row| row.icon).collect::<Vec<_>>(),
        [
            IconName::Ok,
            IconName::Error,
            IconName::History,
            IconName::Lock
        ]
    );

    results.update(cx, |dialog, dialog_cx| dialog.toggle(0, dialog_cx));
    let rows = results.read_with(cx, |dialog, _| dialog.rows());
    assert!(rows[0].expanded);
    assert_eq!(rows[0].body, "IOS 17");
    assert_eq!(rows[1].body, "Could not connect");
    assert_eq!(rows[0].status, "Success");

    // The stream ends when every target has.
    r.bulk.open.borrow_mut().clear();
    drop(sender);
    flush(cx);
    assert!(!results.read_with(cx, |dialog, _| dialog.is_running()));
}

#[gpui::test]
fn held_and_excluded_targets_are_listed_and_are_not_results(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    *r.bulk.script.borrow_mut() = vec![
        BulkEvent::Held {
            session_id: "r1".into(),
            name: "rtr-1".into(),
            reason: "Session Guard holds a command that shuts an interface".into(),
        },
        BulkEvent::Excluded {
            session_id: "r2".into(),
            name: "rtr-2".into(),
            reason: "Telnet has no exec channel".into(),
        },
        finished("Core", BulkOutcome::Success, "ok"),
    ];
    r.open(cx);
    r.execute("show version", cx);
    let report = r.results(cx).read_with(cx, |dialog, _| dialog.report());
    assert_eq!(report.results.len(), 1);
    assert_eq!(report.held.len(), 1);
    assert_eq!(report.held[0].name, "rtr-1");
    assert_eq!(report.excluded[0].reason, "Telnet has no exec channel");
}

#[gpui::test]
fn copy_all_and_export_write_what_the_report_formats(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    *r.bulk.script.borrow_mut() = vec![finished("Core", BulkOutcome::Success, "IOS 17\n")];
    r.open(cx);
    r.execute("show version", cx);
    let results = r.results(cx);
    results.update(cx, nsn_ui::dialogs::BroadcastResultsDialog::copy_all);
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("text on the clipboard");
    assert_eq!(copied, "=== Core (Core.lab) ===\nIOS 17");

    let path = PathBuf::from("/tmp/broadcast-results.md");
    results.update(cx, |dialog, dialog_cx| dialog.export_to(&path, dialog_cx));
    flush(cx);
    let exported = r.bulk.exported.borrow();
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0].0, path);
    assert!(exported[0].1.starts_with("# Broadcast Command Results\n"));
    assert!(exported[0].1.contains("**Command:** `show version`"));
    drop(exported);
    assert!(
        results
            .read_with(cx, |dialog, _| dialog.note())
            .is_some_and(|note| note.starts_with("Exported"))
    );
}

#[gpui::test]
fn closing_the_results_stops_the_targets_still_running(cx: &mut TestAppContext) {
    let (r, cx) = rig(true, cx);
    *r.bulk.keep_open.borrow_mut() = true;
    r.open(cx);
    r.execute("show version", cx);
    let sender = r.bulk.open.borrow()[0].clone();
    assert!(!sender.is_closed());
    let modal = r.results(cx).read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert!(sender.is_closed(), "the stream was dropped");
}
