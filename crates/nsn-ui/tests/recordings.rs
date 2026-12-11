//! M2-T8: recording a tab (Start and Stop Recording, the REC badge, the status
//! capsule, the session details row) and the playback tab (transport, Space,
//! the slider, seeking, speed and a recording that cannot be played).
//!
//! Everything runs on fakes: a tab source the test drives and a recording
//! source that answers at once. Playback runs on the test executor's paused
//! clock, which the test moves.

use std::cell::RefCell;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};
use nsn_core::{Recording, SessionId};
use nsn_ui::playback::{PlaybackEvent, PlaybackEventKind};
use nsn_ui::recordings_source::{PlaybackData, RecordingSource};
use nsn_ui::sessions_source::{SourceFailure, SourceReply};
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::TerminalView;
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

fn recording(id: &str, name: &str) -> Recording {
    Recording {
        id: id.to_owned(),
        name: name.to_owned(),
        session_id: None,
        path: format!("/recordings/{id}.cast"),
        started_at: 1_765_000_000,
        ended_at: Some(1_765_000_003),
        size_bytes: 512,
        duration_ms: 3_000,
        columns: 80,
        rows: 24,
    }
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

/// Recordings that answer at once and remember what was asked.
#[derive(Default)]
struct FakeRecordings {
    started: RefCell<Vec<(String, String, u16, u16)>>,
    stopped: RefCell<Vec<String>>,
}

impl RecordingSource for FakeRecordings {
    fn list(&self) -> SourceReply<Vec<Recording>> {
        answered(Ok(Vec::new()))
    }

    fn playback(&self, id: &str) -> SourceReply<PlaybackData> {
        if id == "broken" {
            return answered(Err(SourceFailure::other(
                "The recording's file was not found.",
            )));
        }
        let output = |elapsed_ms, text: &str| PlaybackEvent {
            elapsed_ms,
            kind: PlaybackEventKind::Output(text.as_bytes().to_vec()),
        };
        answered(Ok(PlaybackData {
            recording: recording(id, "core-rtr-01"),
            columns: 80,
            rows: 24,
            events: vec![
                output(100, "first line\r\n"),
                output(1_000, "second line\r\n"),
                output(2_000, "third line\r\n"),
            ],
        }))
    }

    fn start(
        &self,
        session: &SessionId,
        name: String,
        columns: u16,
        rows: u16,
    ) -> SourceReply<Recording> {
        self.started
            .borrow_mut()
            .push((session.as_str().to_owned(), name.clone(), columns, rows));
        answered(Ok(Recording {
            ended_at: None,
            ..recording("new", &name)
        }))
    }

    fn stop(&self, session: &SessionId) -> SourceReply<Option<Recording>> {
        self.stopped.borrow_mut().push(session.as_str().to_owned());
        answered(Ok(Some(recording("new", "local"))))
    }

    fn rename(&self, _id: &str, _name: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn export(&self, _id: &str, _destination: &Path) -> SourceReply<()> {
        answered(Ok(()))
    }
}

struct Rig {
    shell: Entity<ShellView>,
    tabs: Rc<FakeTabs>,
    recordings: Rc<FakeRecordings>,
}

/// A shell that keeps recordings, with one connected local tab.
fn rig(cx: &mut TestAppContext) -> (Rig, &mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let recordings = Rc::new(FakeRecordings::default());
    let actions = ActionSet::local_shell(SKIN, false).with_recordings();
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
    let source: Rc<dyn RecordingSource> = recordings.clone();
    shell.update_in(cx, |shell, window, cx| {
        shell.set_recordings_source(source, window, cx);
    });
    cx.update(|window, _| window.activate_window());
    flush(cx);
    let rig = Rig {
        shell,
        tabs,
        recordings,
    };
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

    fn status(&self, cx: &mut VisualTestContext) -> String {
        self.shell
            .read_with(cx, |shell, cx| shell.status_text(cx).to_string())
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

    fn terminal(&self, cx: &mut VisualTestContext) -> Entity<TerminalView> {
        self.shell
            .read_with(cx, ShellView::active_terminal)
            .expect("a terminal")
    }

    fn screen(&self, cx: &mut VisualTestContext) -> String {
        let model = self
            .terminal(cx)
            .read_with(cx, |terminal, _| terminal.model());
        model.lock().snapshot().plain_text()
    }

    /// Open the recording `id` in a playback tab.
    fn play(&self, id: &str, cx: &mut VisualTestContext) -> u64 {
        let pane = self.shell.update_in(cx, |shell, window, cx| {
            shell.open_playback(&recording(id, "core-rtr-01"), window, cx)
        });
        flush(cx);
        pane.expect("a playback tab")
    }

    fn time(&self, pane: u64, cx: &mut VisualTestContext) -> String {
        self.shell
            .read_with(cx, |shell, _| shell.playback_time(pane))
            .expect("a loaded recording")
    }
}

/// Move the paused clock on, as a player's timer would.
fn wait(millis: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    flush(cx);
}

// ----- recording -------------------------------------------------------------

#[gpui::test]
fn start_and_stop_recording_show_in_the_badge_the_capsule_and_the_details(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    assert!(r.enabled(ChromeAction::StartRecording, cx));
    assert!(!r.enabled(ChromeAction::StopRecording, cx));
    assert_eq!(r.detail("Recording", cx).as_deref(), Some("Off"));
    assert!(cx.debug_bounds("badge-recording-badge").is_none());

    r.perform(ChromeAction::StartRecording, cx);
    let started = r.recordings.started.borrow().clone();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].0, "local-1", "the tab's own session");
    assert!(started[0].2 > 0 && started[0].3 > 0, "at the grid's size");
    assert!(
        cx.debug_bounds("badge-recording-badge").is_some(),
        "REC shows"
    );
    assert!(r.status(cx).contains("Recording"), "{}", r.status(cx));
    let on = r.detail("Recording", cx).expect("the row");
    assert!(on.starts_with("On, as "), "{on}");
    assert!(!r.enabled(ChromeAction::StartRecording, cx));
    assert!(r.enabled(ChromeAction::StopRecording, cx));

    r.perform(ChromeAction::StopRecording, cx);
    assert_eq!(*r.recordings.stopped.borrow(), ["local-1"]);
    assert!(cx.debug_bounds("badge-recording-badge").is_none());
    assert!(!r.status(cx).contains("Recording ·"));
    assert_eq!(r.detail("Recording", cx).as_deref(), Some("Off"));
}

#[gpui::test]
fn a_session_that_ends_takes_its_recording_with_it(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.perform(ChromeAction::StartRecording, cx);
    assert!(cx.debug_bounds("badge-recording-badge").is_some());
    r.tabs.send(TabEvent::Closed("the shell exited".to_owned()));
    flush(cx);
    assert!(cx.debug_bounds("badge-recording-badge").is_none());
    assert!(!r.enabled(ChromeAction::StopRecording, cx));
    assert!(
        !r.enabled(ChromeAction::StartRecording, cx),
        "nothing to record without a session"
    );
    assert!(
        r.recordings.stopped.borrow().is_empty(),
        "the backend ended it"
    );
}

// ----- playback -------------------------------------------------------------

#[gpui::test]
fn a_recording_plays_pauses_with_space_and_stops(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    let pane = r.play("rec-1", cx);
    assert!(cx.debug_bounds("playback-bar").is_some());
    assert_eq!(
        r.shell.read_with(cx, |shell, cx| shell.heading(cx).1),
        "Playback",
        "the header names the kind of tab, since no shell runs in it"
    );
    assert_eq!(r.time(pane, cx), "0:00 / 0:03");

    wait(500, cx);
    let screen = r.screen(cx);
    assert!(
        screen.contains("first line") && !screen.contains("second"),
        "{screen}"
    );

    // Space pauses, as in media players: time passes and nothing moves.
    cx.simulate_keystrokes("space");
    flush(cx);
    wait(2_000, cx);
    assert!(!r.screen(cx).contains("second line"));

    cx.simulate_keystrokes("space");
    flush(cx);
    wait(600, cx);
    assert!(r.screen(cx).contains("second line"));
    assert_eq!(r.time(pane, cx), "0:01 / 0:03");

    // At the end it pauses there.
    wait(5_000, cx);
    assert!(r.screen(cx).contains("third line"));
    assert_eq!(r.time(pane, cx), "0:03 / 0:03");

    // Stop goes back to the start, the screen empty.
    r.shell.update_in(cx, |shell, window, cx| {
        shell.stop_playback(pane, window, cx);
    });
    flush(cx);
    assert_eq!(r.time(pane, cx), "0:00 / 0:03");
    assert!(!r.screen(cx).contains("first line"), "{}", r.screen(cx));
    wait(2_000, cx);
    assert!(
        !r.screen(cx).contains("first line"),
        "stopped stays stopped"
    );
}

#[gpui::test]
fn seeking_replays_to_the_target_without_the_frames_between(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    let pane = r.play("rec-1", cx);
    r.shell.update_in(cx, |shell, window, cx| {
        shell.seek_playback(pane, 2_500, window, cx);
    });
    flush(cx);
    let at_end = r.screen(cx);
    assert!(at_end.contains("third line") && at_end.contains("first line"));

    // Back to 1.5 s: the terminal is reset and replayed, so the third line is gone.
    r.shell.update_in(cx, |shell, window, cx| {
        shell.seek_playback(pane, 1_500, window, cx);
    });
    flush(cx);
    let back = r.screen(cx);
    assert!(
        back.contains("second line") && !back.contains("third line"),
        "{back}"
    );

    // The slider's Home key seeks to the start, End to the end.
    let slider = cx
        .debug_bounds(Box::leak(
            format!("playback-position-{pane}").into_boxed_str(),
        ))
        .expect("the slider");
    cx.simulate_click(slider.center(), gpui::Modifiers::none());
    flush(cx);
    cx.simulate_keystrokes("home");
    flush(cx);
    assert!(!r.screen(cx).contains("first line"));
    cx.simulate_keystrokes("end");
    flush(cx);
    assert!(r.screen(cx).contains("third line"));
}

#[gpui::test]
fn a_playback_tab_takes_no_input_and_records_nothing(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.play("rec-1", cx);
    for action in [
        ChromeAction::StartRecording,
        ChromeAction::Paste,
        ChromeAction::Snippets,
        ChromeAction::DuplicateTab,
        ChromeAction::SplitHorizontal,
    ] {
        assert!(!r.enabled(action, cx), "{action:?} on a playback tab");
    }
    assert!(r.detail("Recording", cx).is_none());
    assert!(r.detail("Playback", cx).is_some());
}

#[gpui::test]
fn a_recording_that_cannot_be_read_says_so_in_its_tab(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    let pane = r.play("broken", cx);
    assert!(cx.debug_bounds("playback-error").is_some());
    assert!(cx.debug_bounds("playback-bar").is_none());
    assert!(
        r.shell
            .read_with(cx, |shell, _| shell.playback_time(pane))
            .is_none()
    );
}
