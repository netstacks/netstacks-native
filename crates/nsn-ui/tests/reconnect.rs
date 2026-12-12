//! M2-T12: auto-reconnect. A tab that was up and lost its transport waits the
//! saved session's delay and opens again; a clean exit, a tab that never
//! connected and a tab the user stopped do not. Fakes only, under paused time.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};
use nsn_backend::SessionCatalogSnapshot;
use nsn_core::{
    BackendIdentity, ConnectTarget, Folder, NextAction, Osc52Policy, SavedSession, SessionId,
    SessionProtocol,
};
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceReply,
};
use nsn_ui::shell::{
    ShellView, TabCommand, TabEvent, TabEventSender, TabFailure, TabRequest, TabSource,
};
use nsn_ui::skin::{ActionSet, ChromeAction, TabConnectionState, install_chrome};
use nsn_ui::tokens::{Skin, Theme, tokens};
use tokio::sync::oneshot;

const SKIN: Skin = Skin::MacOs;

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

fn reply<T: Send + 'static>(value: T) -> oneshot::Receiver<T> {
    let (sender, receiver) = oneshot::channel();
    assert!(sender.send(value).is_ok());
    receiver
}

// ----- fakes ---------------------------------------------------------------

/// Every session the shell opened, in order, each with its event sender.
#[derive(Default)]
struct FakeTabs {
    opened: RefCell<Vec<(TabEventSender, mpsc::Receiver<TabCommand>)>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        _request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.opened.borrow_mut().push((events, commands));
        Ok(input)
    }
}

impl FakeTabs {
    /// The sessions opened for the tab under test; the window starts with a shell of its own.
    fn count(&self) -> usize {
        self.opened.borrow().len() - 1
    }

    /// Send `event` as the newest session.
    fn send(&self, event: TabEvent) {
        let opened = self.opened.borrow();
        assert!(opened.last().expect("a session").0.send(event));
    }
}

fn saved(id: &str, auto: bool) -> SavedSession {
    SavedSession {
        id: id.to_owned(),
        name: id.to_owned(),
        folder_id: None,
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some(format!("{id}.example.net")),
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
        scrollback_lines: Some(10_000),
        local_echo: false,
        auto_reconnect: auto,
        reconnect_delay: Some(3),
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

/// A catalogue of one session that reconnects (`auto`, a 3 s delay) and one that does not (`plain`).
struct Catalogue;

impl SessionsSource for Catalogue {
    fn load(&self) -> SourceReply<CatalogData> {
        reply(Ok(CatalogData {
            snapshot: SessionCatalogSnapshot {
                folders: Vec::<Folder>::new(),
                sessions: vec![saved("auto", true), saved("plain", false)],
                recents: Vec::new(),
                jump_hosts: Vec::new(),
            },
            profiles: Vec::new(),
        }))
    }

    fn save_session(&self, _id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        reply(Ok("saved".to_owned()))
    }

    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn rename(&self, _node: nsn_core::TreeNode, _name: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn arrange(&self, _placements: Vec<nsn_core::Placement>) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn remove_recent(&self, _key: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn duplicate_session(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_session(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_folder(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_profile(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }
}

struct Rig {
    shell: Entity<ShellView>,
    tabs: Rc<FakeTabs>,
}

/// A shell with the catalogue, and a tab open on saved session `id`.
fn rig<'a>(id: &str, cx: &'a mut TestAppContext) -> (Rig, &'a mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let actions = ActionSet::local_shell(SKIN, false).with_sessions();
    let (source, chrome) = (Rc::clone(&tabs), actions.clone());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            SKIN,
            tokens(SKIN, Theme::dark()),
            chrome,
            source,
            None,
            window,
            cx,
        );
        shell.set_sessions_source(Rc::new(Catalogue), window, cx);
        shell
    });
    cx.update(|_, app| install_chrome(app, SKIN, &actions).expect("chrome installs"));
    cx.update(|window, _| window.activate_window());
    flush(cx);
    let target = ConnectTarget::Saved {
        backend: BackendIdentity::Local,
        id: id.to_owned(),
    };
    shell.update_in(cx, |shell, window, cx| {
        shell.open_target(target, id, window, cx);
    });
    flush(cx);
    (Rig { shell, tabs }, cx)
}

impl Rig {
    fn state(&self, cx: &mut VisualTestContext) -> TabConnectionState {
        self.shell.read_with(cx, |shell, cx| {
            shell
                .tab_strip()
                .read(cx)
                .active_tab()
                .expect("a tab")
                .state
        })
    }

    fn banner(&self, cx: &mut VisualTestContext) -> Vec<ChromeAction> {
        self.shell.read_with(cx, ShellView::banner_actions)
    }

    fn up(&self, cx: &mut VisualTestContext) {
        self.tabs.send(TabEvent::SessionId(SessionId::from("s-1")));
        self.tabs.send(TabEvent::Running);
        flush(cx);
    }

    fn lose(&self, cx: &mut VisualTestContext) {
        self.tabs
            .send(TabEvent::ConnectionLost("The connection was lost".into()));
        flush(cx);
    }

    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn enabled(&self, action: ChromeAction, cx: &mut VisualTestContext) -> bool {
        self.shell.update_in(cx, |shell, window, cx| {
            shell.menu_state(window, cx).is_enabled(action)
        })
    }
}

/// Let `seconds` of paused time pass, a second at a time as the countdown does.
fn pass(seconds: u64, cx: &mut VisualTestContext) {
    for _ in 0..seconds {
        cx.executor().advance_clock(Duration::from_secs(1));
        flush(cx);
    }
}

fn unreachable_host() -> TabEvent {
    TabEvent::Failed(TabFailure {
        title: "Host unreachable".into(),
        detail: "No route to host".into(),
        next: Some(NextAction::Retry),
    })
}

// ----- tests ---------------------------------------------------------------

#[gpui::test]
fn a_lost_connection_reconnects_after_the_delay(cx: &mut TestAppContext) {
    let (r, cx) = rig("auto", cx);
    r.up(cx);
    assert_eq!(r.state(cx), TabConnectionState::Connected);
    assert_eq!(r.banner(cx), Vec::<ChromeAction>::new());
    r.lose(cx);
    assert_eq!(r.state(cx), TabConnectionState::Reconnecting);
    assert_eq!(
        r.banner(cx),
        [
            ChromeAction::Reconnect,
            ChromeAction::CancelReconnect,
            ChromeAction::DisableAutoReconnect
        ]
    );
    let message = r.shell.read_with(cx, ShellView::banner_text);
    assert_eq!(
        message.as_deref(),
        Some("Connection lost \u{b7} Reconnecting in 3 s \u{b7} attempt 1")
    );
    pass(2, cx);
    assert_eq!(r.tabs.count(), 1, "the delay is 3 s");
    assert_eq!(r.state(cx), TabConnectionState::Reconnecting);
    pass(1, cx);
    assert_eq!(r.tabs.count(), 2, "the session opened again");
    assert_eq!(r.state(cx), TabConnectionState::Connecting);
    r.up(cx);
    assert_eq!(r.state(cx), TabConnectionState::Connected);
    assert_eq!(
        r.banner(cx),
        Vec::<ChromeAction>::new(),
        "success clears the cycle"
    );
    pass(10, cx);
    assert_eq!(r.tabs.count(), 2, "no stale timer opens another");
}

#[gpui::test]
fn a_failed_attempt_waits_again_and_counts_up(cx: &mut TestAppContext) {
    let (r, cx) = rig("auto", cx);
    r.up(cx);
    r.lose(cx);
    pass(3, cx);
    assert_eq!(r.tabs.count(), 2);
    r.tabs.send(unreachable_host());
    flush(cx);
    assert_eq!(r.state(cx), TabConnectionState::Reconnecting);
    let message = r
        .shell
        .read_with(cx, ShellView::banner_text)
        .expect("banner text");
    assert_eq!(
        message,
        "Connection lost \u{b7} Reconnecting in 3 s \u{b7} attempt 2"
    );
    pass(3, cx);
    assert_eq!(r.tabs.count(), 3);
    r.tabs.send(unreachable_host());
    flush(cx);
    pass(1, cx);
    let message = r
        .shell
        .read_with(cx, ShellView::banner_text)
        .expect("banner text");
    assert_eq!(
        message,
        "Connection lost \u{b7} Reconnecting in 2 s \u{b7} attempt 3"
    );
}

#[gpui::test]
fn a_failure_that_needs_the_user_stops_the_cycle(cx: &mut TestAppContext) {
    let (r, cx) = rig("auto", cx);
    r.up(cx);
    r.lose(cx);
    pass(3, cx);
    r.tabs.send(TabEvent::Failed(TabFailure {
        title: "Host key changed".into(),
        detail: "Trust it again".into(),
        next: Some(NextAction::TrustHostKey),
    }));
    flush(cx);
    assert_eq!(r.state(cx), TabConnectionState::Failed);
    pass(10, cx);
    assert_eq!(r.tabs.count(), 2);
    assert_eq!(r.banner(cx), [ChromeAction::Reconnect]);
}

#[gpui::test]
fn reconnect_now_skips_the_wait(cx: &mut TestAppContext) {
    let (r, cx) = rig("auto", cx);
    r.up(cx);
    r.lose(cx);
    r.perform(ChromeAction::Reconnect, cx);
    assert_eq!(r.tabs.count(), 2);
    assert_eq!(r.state(cx), TabConnectionState::Connecting);
    pass(10, cx);
    assert_eq!(r.tabs.count(), 2, "the skipped countdown never fires");
}

#[gpui::test]
fn cancel_stops_the_cycle_and_keeps_the_reconnect_button(cx: &mut TestAppContext) {
    let (r, cx) = rig("auto", cx);
    r.up(cx);
    r.lose(cx);
    r.perform(ChromeAction::CancelReconnect, cx);
    assert_eq!(r.state(cx), TabConnectionState::Closed);
    assert_eq!(r.banner(cx), [ChromeAction::Reconnect]);
    pass(10, cx);
    assert_eq!(r.tabs.count(), 1);
    assert!(!r.enabled(ChromeAction::CancelReconnect, cx));
    r.perform(ChromeAction::Reconnect, cx);
    assert_eq!(r.tabs.count(), 2, "Reconnect still works by hand");
}

#[gpui::test]
fn dont_auto_reconnect_is_one_way_for_the_tab(cx: &mut TestAppContext) {
    let (r, cx) = rig("auto", cx);
    r.up(cx);
    r.lose(cx);
    r.perform(ChromeAction::DisableAutoReconnect, cx);
    assert_eq!(r.state(cx), TabConnectionState::Closed);
    pass(10, cx);
    assert_eq!(r.tabs.count(), 1);
    // A manual reconnect that comes up and drops again does not reconnect by itself.
    r.perform(ChromeAction::Reconnect, cx);
    r.up(cx);
    r.lose(cx);
    assert_eq!(r.state(cx), TabConnectionState::Closed);
    pass(10, cx);
    assert_eq!(r.tabs.count(), 2);
}

#[gpui::test]
fn a_clean_exit_does_not_reconnect(cx: &mut TestAppContext) {
    let (r, cx) = rig("auto", cx);
    r.up(cx);
    r.tabs.send(TabEvent::Closed("The session ended".into()));
    flush(cx);
    assert_eq!(r.state(cx), TabConnectionState::Closed);
    pass(10, cx);
    assert_eq!(r.tabs.count(), 1);
}

#[gpui::test]
fn a_tab_that_never_connected_does_not_reconnect(cx: &mut TestAppContext) {
    let (r, cx) = rig("auto", cx);
    r.lose(cx);
    assert_eq!(r.state(cx), TabConnectionState::Closed);
    pass(10, cx);
    assert_eq!(r.tabs.count(), 1);
}

#[gpui::test]
fn a_session_without_auto_reconnect_closes_on_loss(cx: &mut TestAppContext) {
    let (r, cx) = rig("plain", cx);
    r.up(cx);
    r.lose(cx);
    assert_eq!(r.state(cx), TabConnectionState::Closed);
    assert_eq!(r.banner(cx), [ChromeAction::Reconnect]);
    pass(10, cx);
    assert_eq!(r.tabs.count(), 1);
}
