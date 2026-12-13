//! M2-T2: the command warning on Enter, its badge, paste review's findings and
//! the Session Guard hold.
//!
//! Everything runs on fakes: a tab source the test drives, and the device's
//! echo, which the test feeds into the terminal as the device would print it.
//! No threads, PTYs or sockets are involved.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use gpui::{
    AppContext as _, ClipboardItem, KeyUpEvent, Keystroke, TestAppContext, VisualContext as _,
    VisualTestContext,
};
use nsn_backend::{GuardAnswer, GuardPrompt};
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::SourceReply;
use nsn_ui::settings::{Registry, SettingsModel, keys};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::shell::{
    ShellView, TabCommand, TabEvent, TabEventSender, TabGuardHold, TabRequest, TabSource,
};
use nsn_ui::skin::{ActionSet, install_chrome};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::TerminalView;
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

const SKIN: Skin = Skin::Gnome;
const PROMPT: &str = "lab-sw#";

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

struct FakeTab {
    events: TabEventSender,
    commands: Receiver<TabCommand>,
}

#[derive(Default)]
struct FakeSource {
    tabs: RefCell<Vec<FakeTab>>,
}

impl TabSource for FakeSource {
    fn open(
        &self,
        _request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.tabs.borrow_mut().push(FakeTab { events, commands });
        Ok(input)
    }
}

impl FakeSource {
    fn send(&self, event: TabEvent) {
        assert!(self.tabs.borrow()[0].events.send(event));
    }

    /// What the shell wrote to the tab since the last call.
    fn written(&self) -> Vec<u8> {
        self.tabs.borrow()[0]
            .commands
            .try_iter()
            .filter_map(|command| match command {
                TabCommand::Write(bytes) => Some(bytes),
                TabCommand::Resize(_)
                | TabCommand::Signal(_)
                | TabCommand::Break
                | TabCommand::MappedKey(_) => None,
            })
            .flatten()
            .collect()
    }
}

struct FakeSettings(RefCell<Vec<(String, String)>>);

impl SettingsSource for FakeSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        let (reply, receiver) = oneshot::channel();
        let rows = self
            .0
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect();
        assert!(reply.send(Ok(rows)).is_ok());
        receiver
    }

    fn set(&self, _key: &str, _value: &str) -> SourceReply<()> {
        let (reply, receiver) = oneshot::channel();
        assert!(reply.send(Ok(())).is_ok());
        receiver
    }

    fn reset(&self, _keys: Vec<String>) -> SourceReply<()> {
        let (reply, receiver) = oneshot::channel();
        assert!(reply.send(Ok(())).is_ok());
        receiver
    }

    fn watch(&self, _changes: EventSender<Vec<String>>) {}
}

struct Rig {
    shell: gpui::Entity<ShellView>,
    source: Rc<FakeSource>,
}

/// A shell with one local tab at a prompt, the terminal focused.
fn rig(cx: &mut TestAppContext) -> (Rig, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let tabs = Rc::clone(&source);
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            SKIN,
            theme(),
            ActionSet::local_shell(SKIN, false),
            tabs,
            None,
            window,
            cx,
        )
    });
    cx.update(|_, app| {
        install_chrome(app, SKIN, &ActionSet::local_shell(SKIN, false)).expect("chrome installs");
    });
    cx.update(|window, _| window.activate_window());
    flush(cx);
    let rig = Rig { shell, source };
    rig.source.send(TabEvent::Running);
    rig.feed(PROMPT.as_bytes(), cx);
    let terminal = rig.terminal(cx);
    cx.focus(&terminal);
    flush(cx);
    drop(rig.source.written());
    (rig, cx)
}

impl Rig {
    fn terminal(&self, cx: &mut VisualTestContext) -> gpui::Entity<TerminalView> {
        self.shell
            .read_with(cx, ShellView::active_terminal)
            .expect("a terminal")
    }

    /// The device prints `bytes`; the shell is told so, as a session would.
    fn feed(&self, bytes: &[u8], cx: &mut VisualTestContext) {
        let terminal = self.terminal(cx);
        terminal.update(cx, |terminal, cx| terminal.feed(bytes, cx));
        self.source.send(TabEvent::Output);
        flush(cx);
    }

    /// The user types `keys` (GPUI key names) and the device echoes `text`.
    fn type_and_echo(&self, keys: &str, text: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(keys);
        self.feed(text.as_bytes(), cx);
    }

    /// The user types `reload in 5` and the device echoes it.
    fn type_reload(&self, cx: &mut VisualTestContext) {
        self.type_and_echo("r e l o a d space i n space 5", "reload in 5", cx);
    }

    fn warning_open(&self, cx: &mut VisualTestContext) -> bool {
        self.shell
            .read_with(cx, |shell, _| shell.command_warning_dialog().is_some())
    }

    fn guard_hold_open(&self, cx: &mut VisualTestContext) -> bool {
        self.shell
            .read_with(cx, |shell, _| shell.guard_hold_dialog().is_some())
    }
}

// ----- the command warning -------------------------------------------------

#[gpui::test]
fn an_ordinary_line_goes_straight_through(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.type_and_echo("s h o w space v e r", "show ver", cx);
    assert_eq!(r.source.written(), b"show ver");
    press("enter", cx);
    assert_eq!(r.source.written(), b"\r");
    assert!(!r.warning_open(cx));
}

#[gpui::test]
fn a_dangerous_enter_is_withheld_and_the_alert_opens_on_cancel(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.type_reload(cx);
    drop(r.source.written());
    press("enter", cx);
    assert!(r.warning_open(cx));
    assert_eq!(r.source.written(), b"", "the Enter was not sent");

    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.command_warning_dialog())
        .expect("the alert");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let accessibility = modal.read_with(cx, |modal, _| modal.accessibility());
    assert_eq!(accessibility.role, gpui::Role::AlertDialog);
    assert_eq!(accessibility.label.as_str(), "Dangerous Command");
    let cancel = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(cancel.is_focused(window), "Cancel is focused first"));
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.alternatives().to_vec()),
        [
            "write memory (save config first)",
            "show running-config | diff startup-config"
        ]
    );
}

#[gpui::test]
fn cancel_wipes_the_line_and_an_enter_on_the_alert_lands_on_cancel(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.type_reload(cx);
    drop(r.source.written());
    press("enter", cx);
    // A second Enter, typed as the alert came up, activates the focused Cancel.
    press("enter", cx);
    assert!(!r.warning_open(cx));
    assert_eq!(r.source.written(), [0x15], "only Ctrl-U reached the device");
}

#[gpui::test]
fn escape_cancels_and_proceed_anyway_sends_the_enter(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.type_reload(cx);
    drop(r.source.written());
    press("enter", cx);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(!r.warning_open(cx));
    assert_eq!(r.source.written(), [0x15]);

    // Again, and go ahead.
    r.feed(b"\x15", cx);
    r.type_reload(cx);
    drop(r.source.written());
    press("enter", cx);
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.command_warning_dialog())
        .expect("the alert");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert!(!r.warning_open(cx));
    assert_eq!(r.source.written(), b"\r");
}

#[gpui::test]
fn an_alternative_is_typed_without_return(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    r.type_reload(cx);
    drop(r.source.written());
    press("enter", cx);
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.command_warning_dialog())
        .expect("the alert");
    dialog.update_in(cx, |dialog, window, cx| dialog.choose(0, window, cx));
    flush(cx);
    assert!(!r.warning_open(cx));
    let mut expected = vec![0x15];
    expected.extend_from_slice(b"write memory (save config first)");
    assert_eq!(r.source.written(), expected);
}

#[gpui::test]
fn the_badge_shows_while_the_line_matches(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    assert!(cx.debug_bounds("badge-command-warning-badge").is_none());
    r.type_reload(cx);
    assert!(cx.debug_bounds("badge-command-warning-badge").is_some());
    // The line changes: wiped by the device, the badge goes.
    r.feed(b"\r\x1b[2K", cx);
    r.feed(PROMPT.as_bytes(), cx);
    cx.simulate_keystrokes("l");
    assert!(cx.debug_bounds("badge-command-warning-badge").is_none());
}

#[gpui::test]
fn the_setting_turns_the_warning_off(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    let source = Rc::new(FakeSettings(RefCell::new(vec![(
        keys::COMMAND_SAFETY.to_owned(),
        "false".to_owned(),
    )])));
    let model = cx.update(|_, app| {
        let source: Rc<dyn SettingsSource> = source;
        let registry = Registry::new(SKIN, &ActionSet::local_shell(SKIN, false));
        app.new(|cx| SettingsModel::new(Rc::new(registry), Some(source), cx))
    });
    r.shell
        .update(cx, |shell, cx| shell.set_settings(model, cx));
    flush(cx);
    r.type_reload(cx);
    assert!(cx.debug_bounds("badge-command-warning-badge").is_none());
    drop(r.source.written());
    press("enter", cx);
    assert!(!r.warning_open(cx));
    assert_eq!(r.source.written(), b"\r");
}

#[gpui::test]
fn an_enter_waits_for_a_slow_echo_up_to_a_second(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    // The user types `reload`, but the device echoes nothing.
    cx.simulate_keystrokes("r e l o a d");
    drop(r.source.written());
    press("enter", cx);
    assert!(!r.warning_open(cx), "the Enter is waiting for the echo");
    assert_eq!(r.source.written(), b"");
    cx.executor().advance_clock(Duration::from_millis(250));
    flush(cx);
    assert!(!r.warning_open(cx));
    cx.executor().advance_clock(Duration::from_millis(100));
    flush(cx);
    assert!(
        r.warning_open(cx),
        "after the quiet period the keystrokes are the line"
    );
    assert_eq!(r.source.written(), b"");
}

#[gpui::test]
fn an_echo_that_arrives_while_the_enter_waits_settles_it(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    cx.simulate_keystrokes("s h o w space c l o c k");
    r.feed(b"show", cx);
    drop(r.source.written());
    press("enter", cx);
    assert_eq!(r.source.written(), b"", "the Enter waits");
    r.feed(b" clock", cx);
    assert_eq!(r.source.written(), b"\r");
}

// ----- paste review --------------------------------------------------------

#[gpui::test]
fn paste_review_lists_the_lines_the_warning_would_stop(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    cx.update(|_, app| {
        app.write_to_clipboard(ClipboardItem::new_string(
            "show version\nreload in 5\nconf t\n".to_owned(),
        ));
    });
    cx.simulate_keystrokes("ctrl-shift-v");
    flush(cx);
    let review = r
        .shell
        .read_with(cx, |shell, _| shell.paste_review())
        .expect("paste review");
    assert!(review.dangerous);
    assert_eq!(review.findings.len(), 2);
    assert!(review.findings[0].starts_with("reload in 5: Device reload"));
    assert!(review.findings[1].starts_with("conf t: Entering configuration mode"));
    // It is one modal, not two: nothing was sent and no alert is open.
    assert!(!r.warning_open(cx));
    assert_eq!(r.source.written(), b"");
}

#[gpui::test]
fn a_harmless_paste_has_no_findings(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    cx.update(|_, app| {
        app.write_to_clipboard(ClipboardItem::new_string(
            "show version\nshow clock\n".to_owned(),
        ));
    });
    cx.simulate_keystrokes("ctrl-shift-v");
    flush(cx);
    let review = r
        .shell
        .read_with(cx, |shell, _| shell.paste_review())
        .expect("paste review");
    assert_eq!(review.findings.len(), 0);
    assert!(!review.dangerous);
}

// ----- the Guard hold ------------------------------------------------------

fn hold() -> (GuardPrompt, tokio_mpsc::Receiver<GuardAnswer>) {
    let (respond, answers) = tokio_mpsc::channel(1);
    (
        GuardPrompt {
            line: "shut".to_owned(),
            rule: "iface:lab-sw:GigabitEthernet1/0/24 carries this session and VLAN 10 has no spanning-tree alternate; this command will sever the session".to_owned(),
            objects: vec!["iface:lab-sw:GigabitEthernet1/0/24".to_owned()],
            block_lines: 1,
            respond,
        },
        answers,
    )
}

#[gpui::test]
fn a_guard_hold_opens_the_alert_and_send_anyway_answers_proceed(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    let (prompt, mut answers) = hold();
    r.source.send(TabEvent::GuardHold(TabGuardHold(prompt)));
    flush(cx);
    assert!(r.guard_hold_open(cx));
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.guard_hold_dialog())
        .expect("the hold");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let accessibility = modal.read_with(cx, |modal, _| modal.accessibility());
    assert_eq!(accessibility.role, gpui::Role::AlertDialog);
    assert_eq!(
        accessibility.label.as_str(),
        "Session Guard: this will sever your session"
    );
    let cancel = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(cancel.is_focused(window)));
    modal.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(answers.try_recv(), Ok(GuardAnswer::Proceed));
    assert!(!r.guard_hold_open(cx));
}

#[gpui::test]
fn escape_and_enter_cancel_a_guard_hold(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    let (prompt, mut answers) = hold();
    r.source.send(TabEvent::GuardHold(TabGuardHold(prompt)));
    flush(cx);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert_eq!(answers.try_recv(), Ok(GuardAnswer::Cancel));
    assert!(!r.guard_hold_open(cx));

    // Enter lands on the focused Cancel too, never on Send anyway.
    let (prompt, mut answers) = hold();
    r.source.send(TabEvent::GuardHold(TabGuardHold(prompt)));
    flush(cx);
    press("enter", cx);
    assert_eq!(answers.try_recv(), Ok(GuardAnswer::Cancel));
    assert!(!r.guard_hold_open(cx));
}

#[gpui::test]
fn a_hold_the_session_gave_up_closes_its_alert(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    let (prompt, answers) = hold();
    r.source.send(TabEvent::GuardHold(TabGuardHold(prompt)));
    flush(cx);
    assert!(r.guard_hold_open(cx));
    // The session task's 60 s wait ended and dropped its end.
    drop(answers);
    flush(cx);
    assert!(!r.guard_hold_open(cx));
}

#[gpui::test]
fn closing_the_tab_cancels_a_hold(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx);
    // A second tab keeps the window open.
    r.shell.update_in(cx, |shell, window, cx| {
        shell.perform(nsn_ui::skin::ChromeAction::NewTab, window, cx);
        shell.perform(nsn_ui::skin::ChromeAction::GoToTab(1), window, cx);
    });
    flush(cx);
    let (prompt, mut answers) = hold();
    r.source.send(TabEvent::GuardHold(TabGuardHold(prompt)));
    flush(cx);
    r.shell.update_in(cx, |shell, window, cx| {
        shell.perform(nsn_ui::skin::ChromeAction::CloseTab, window, cx);
    });
    flush(cx);
    assert_eq!(answers.try_recv(), Ok(GuardAnswer::Cancel));
}
