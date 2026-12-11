//! M2-T11: session logs in the shell — the Start Session Log modal, the LOG
//! badge, the session details row, Stop, and a session that ends taking its
//! log with it.
//!
//! Everything runs on fakes: a tab source the test drives and a session-log
//! source that answers at once.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc;

use gpui::{Entity, TestAppContext, VisualTestContext};
use nsn_core::{LogFile, LogRequest, SessionId, SessionLog, SessionLogFormat};
use nsn_ui::dialogs::SessionLogDialog;
use nsn_ui::session_logs_source::SessionLogSource;
use nsn_ui::sessions_source::{SourceFailure, SourceReply};
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome};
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

fn answered<T>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

// ----- fakes ---------------------------------------------------------------

#[derive(Default)]
struct FakeTabs {
    tabs: RefCell<Vec<(TabEventSender, mpsc::Receiver<TabCommand>)>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        _request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.tabs.borrow_mut().push((events, commands));
        Ok(input)
    }
}

impl FakeTabs {
    fn send(&self, event: TabEvent) {
        assert!(self.tabs.borrow()[0].0.send(event));
    }
}

/// Logs that answer at once and remember what was asked.
#[derive(Default)]
struct FakeSessionLogs {
    started: RefCell<Vec<(String, LogRequest)>>,
    stopped: RefCell<Vec<String>>,
}

impl SessionLogSource for FakeSessionLogs {
    fn files(&self, _directory: Option<&str>) -> SourceReply<Vec<LogFile>> {
        answered(Ok(Vec::new()))
    }

    fn start(&self, session: &SessionId, request: LogRequest) -> SourceReply<SessionLog> {
        self.started
            .borrow_mut()
            .push((session.as_str().to_owned(), request.clone()));
        answered(Ok(SessionLog {
            name: format!("{}-20251211-101010.log", request.name),
            path: format!("/session-logs/{}-20251211-101010.log", request.name),
            format: request.format,
            timestamps: request.timestamps,
            started_at: 1_765_450_210,
            size_bytes: 0,
        }))
    }

    fn stop(&self, session: &SessionId) -> SourceReply<Option<SessionLog>> {
        self.stopped.borrow_mut().push(session.as_str().to_owned());
        answered(Ok(Some(SessionLog {
            name: "core-rtr-01-20251211-101010.log".to_owned(),
            path: "/session-logs/core-rtr-01-20251211-101010.log".to_owned(),
            format: SessionLogFormat::Plain,
            timestamps: false,
            started_at: 1_765_450_210,
            size_bytes: 512,
        })))
    }

    fn delete(&self, _directory: Option<&str>, _name: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn export(
        &self,
        _directory: Option<&str>,
        _name: &str,
        _destination: &Path,
    ) -> SourceReply<()> {
        answered(Ok(()))
    }
}

struct Rig {
    shell: Entity<ShellView>,
    tabs: Rc<FakeTabs>,
    logs: Rc<FakeSessionLogs>,
}

/// A shell that keeps session logs, with one connected local tab.
fn rig(cx: &mut TestAppContext) -> (Rig, &mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let logs = Rc::new(FakeSessionLogs::default());
    let actions = ActionSet::local_shell(SKIN, false).with_session_logs();
    let (source, chrome) = (Rc::clone(&tabs), actions.clone());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            SKIN,
            tokens(SKIN, Theme::dark()),
            chrome,
            source,
            None,
            window,
            cx,
        )
    });
    cx.update(|_, app| install_chrome(app, SKIN, &actions).expect("chrome installs"));
    let source: Rc<dyn SessionLogSource> = logs.clone();
    shell.update_in(cx, |shell, window, cx| {
        shell.set_session_logs_source(source, window, cx);
    });
    cx.update(|window, _| window.activate_window());
    flush(cx);
    let rig = Rig { shell, tabs, logs };
    rig.tabs
        .send(TabEvent::SessionId(SessionId::from("local-1")));
    rig.tabs.send(TabEvent::Running);
    flush(cx);
    (rig, cx)
}

impl Rig {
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

    /// The value of the session details row `label`, with the details open.
    fn detail(&self, label: &str, cx: &mut VisualTestContext) -> Option<String> {
        self.perform(ChromeAction::ShowSessionDetails, cx);
        let content = self.shell.read_with(cx, |shell, _| shell.session_details());
        cx.simulate_keystrokes("escape");
        flush(cx);
        content
            .rows
            .iter()
            .find(|row| row.label.as_ref() == label)
            .map(|row| row.value.to_string())
    }

    /// The open Start Session Log dialog.
    fn dialog(&self, cx: &mut VisualTestContext) -> Option<Entity<SessionLogDialog>> {
        self.shell
            .read_with(cx, |shell, _| shell.session_log_dialog())
    }
}

/// Confirm the open dialog through its modal, as its Start button does.
fn confirm(rig: &Rig, cx: &mut VisualTestContext) {
    let dialog = rig.dialog(cx).expect("the dialog");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
}

// ----- the log -------------------------------------------------------------

#[gpui::test]
fn starting_a_log_shows_in_the_modal_the_badge_and_the_details(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    assert!(r.enabled(ChromeAction::StartSessionLog, cx));
    assert!(!r.enabled(ChromeAction::StopSessionLog, cx));
    assert_eq!(r.detail("Log file", cx).as_deref(), Some("Off"));
    assert!(cx.debug_bounds("badge-log-badge").is_none());

    r.perform(ChromeAction::StartSessionLog, cx);
    assert!(cx.debug_bounds("modal-body").is_some(), "the modal is up");
    let title = r
        .shell
        .read_with(cx, |shell, cx| shell.heading(cx).0.to_string());
    let dialog = r.dialog(cx).expect("the dialog");
    let name_field = dialog.read_with(cx, |dialog, _| dialog.name_field());
    assert_eq!(
        name_field.read_with(cx, |field, _| field.text().to_owned()),
        title,
        "the name is prefilled with the tab's title"
    );

    confirm(&r, cx);
    let started = r.logs.started.borrow().clone();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].0, "local-1", "the tab's own session");
    assert_eq!(started[0].1.name, title);
    assert_eq!(
        started[0].1.format,
        SessionLogFormat::Plain,
        "the settings' default"
    );
    assert!(!started[0].1.timestamps, "the settings' default");
    assert_eq!(started[0].1.directory, None, "the default directory");

    assert!(cx.debug_bounds("badge-log-badge").is_some(), "LOG shows");
    let on = r.detail("Log file", cx).expect("the row");
    assert!(on.starts_with("On, as "), "{on}");
    assert!(!r.enabled(ChromeAction::StartSessionLog, cx));
    assert!(r.enabled(ChromeAction::StopSessionLog, cx));

    r.perform(ChromeAction::StopSessionLog, cx);
    assert_eq!(*r.logs.stopped.borrow(), ["local-1"]);
    assert!(cx.debug_bounds("badge-log-badge").is_none());
    assert_eq!(r.detail("Log file", cx).as_deref(), Some("Off"));
}

#[gpui::test]
fn an_empty_name_is_refused_and_the_dialog_stays_open(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.perform(ChromeAction::StartSessionLog, cx);
    let dialog = r.dialog(cx).expect("the dialog");
    let name_field = dialog.read_with(cx, |dialog, _| dialog.name_field());
    name_field.update(cx, |field, cx| field.set_text("   ", cx));

    confirm(&r, cx);
    assert!(r.logs.started.borrow().is_empty(), "nothing was started");
    assert!(cx.debug_bounds("modal-body").is_some(), "the dialog stays");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()).as_deref(),
        Some("Give the log a name.")
    );

    // Typing a name clears the refusal and Start goes through.
    name_field.update(cx, |field, cx| field.set_text("my-log", cx));
    confirm(&r, cx);
    let started = r.logs.started.borrow().clone();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].1.name, "my-log");
    assert!(cx.debug_bounds("badge-log-badge").is_some());
}

#[gpui::test]
fn a_session_that_ends_takes_its_log_with_it(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.perform(ChromeAction::StartSessionLog, cx);
    confirm(&r, cx);
    assert!(cx.debug_bounds("badge-log-badge").is_some());
    r.tabs.send(TabEvent::Closed("the shell exited".to_owned()));
    flush(cx);
    assert!(cx.debug_bounds("badge-log-badge").is_none());
    assert!(!r.enabled(ChromeAction::StopSessionLog, cx));
    assert!(
        !r.enabled(ChromeAction::StartSessionLog, cx),
        "nothing to log without a session"
    );
    assert!(
        r.logs.stopped.borrow().is_empty(),
        "the backend ended it with the session"
    );
}
