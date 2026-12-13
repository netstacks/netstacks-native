//! The connect flow: host-key, secret and vault modals, tab states and reconnect.
//!
//! Everything runs on fakes: a tab source that the test drives and a vault that
//! answers from a script. No threads, PTYs or sockets are involved.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use gpui::{
    Bounds, Entity, Font, KeyUpEvent, Keystroke, Pixels, ScrollDelta, ScrollEvent, TestAppContext,
    TextRun, VisualTestContext, point, px, size,
};
use nsn_backend::{
    DeviceKeyAvailability, HostKeyAnswer, HostKeyPrompt, HostKeyPromptKind, SecretPrompt,
    SecretPromptKind, SessionPrompt, VaultFailure, VaultFailureKind, VaultState, WeakPassword,
};
use nsn_core::{
    Acted, BackendIdentity, ConnectTarget, HostKeyEndpoint, HostKeyFingerprint, HostKeyRecord,
    HostKeySource, NextAction, PresentedHostKey, Secret,
};
use nsn_ui::dialogs::{DialogEvent, VaultDialogKind};
use nsn_ui::inbox::EventSender;
use nsn_ui::shell::{
    ShellView, TabCommand, TabEvent, TabEventSender, TabFailure, TabPrompt, TabRequest, TabSource,
};
use nsn_ui::skin::{ActionSet, ChromeAction, TabConnectionState};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::vault_source::{VaultInfo, VaultReply, VaultSource};
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

const SKIN: Skin = Skin::Gnome;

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
    target: ConnectTarget,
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
        request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.tabs.borrow_mut().push(FakeTab {
            target: request.target,
            events,
            commands,
        });
        Ok(input)
    }
}

impl FakeSource {
    fn send(&self, index: usize, event: TabEvent) {
        assert!(self.tabs.borrow()[index].events.send(event));
    }

    fn writes(&self, index: usize) -> Vec<Vec<u8>> {
        self.tabs.borrow()[index]
            .commands
            .try_iter()
            .filter_map(|command| match command {
                TabCommand::Write(bytes) => Some(bytes),
                TabCommand::Resize(_)
                | TabCommand::Signal(_)
                | TabCommand::Break
                | TabCommand::MappedKey(_) => None,
            })
            .collect()
    }

    /// How many serial breaks the tab requested, after its writes.
    fn breaks(&self, index: usize) -> usize {
        self.tabs.borrow()[index]
            .commands
            .try_iter()
            .filter(|command| matches!(command, TabCommand::Break))
            .count()
    }
}

/// A vault that answers create and unlock from a script and records what it was sent.
struct FakeVault {
    info: RefCell<VaultInfo>,
    results: RefCell<VecDeque<Result<Option<VaultFailure>, VaultFailure>>>,
    attempts: RefCell<Vec<(String, bool)>>,
    changes: RefCell<Option<EventSender<()>>>,
    locks: RefCell<usize>,
}

impl FakeVault {
    fn new(state: VaultState, device_key: DeviceKeyAvailability) -> Rc<Self> {
        Rc::new(Self {
            info: RefCell::new(VaultInfo { state, device_key }),
            results: RefCell::default(),
            attempts: RefCell::default(),
            changes: RefCell::default(),
            locks: RefCell::default(),
        })
    }

    fn script(&self, result: Result<Option<VaultFailure>, VaultFailure>) {
        self.results.borrow_mut().push_back(result);
    }
}

fn answered<T: Send + 'static>(value: Result<T, VaultFailure>) -> VaultReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

impl VaultSource for FakeVault {
    fn info(&self) -> VaultReply<VaultInfo> {
        answered(Ok(self.info.borrow().clone()))
    }

    fn create(&self, password: Secret<String>, remember: bool) -> VaultReply<Option<VaultFailure>> {
        self.attempts
            .borrow_mut()
            .push((password.expose_secret().clone(), remember));
        let result = self.results.borrow_mut().pop_front().unwrap_or(Ok(None));
        if result.is_ok() {
            self.info.borrow_mut().state.exists = true;
            self.info.borrow_mut().state.unlocked = true;
        }
        answered(result)
    }

    fn unlock(&self, password: Secret<String>, remember: bool) -> VaultReply<Option<VaultFailure>> {
        self.attempts
            .borrow_mut()
            .push((password.expose_secret().clone(), remember));
        let result = self.results.borrow_mut().pop_front().unwrap_or(Ok(None));
        if result.is_ok() {
            self.info.borrow_mut().state.unlocked = true;
        }
        answered(result)
    }

    fn change_password(&self, current: Secret<String>, _new: Secret<String>) -> VaultReply<()> {
        self.attempts
            .borrow_mut()
            .push((current.expose_secret().clone(), false));
        let result = self.results.borrow_mut().pop_front().unwrap_or(Ok(None));
        answered(result.map(|_| ()))
    }

    fn set_remember(&self, remember: bool) -> VaultReply<()> {
        self.info.borrow_mut().state.device_key_enabled = remember;
        answered(Ok(()))
    }

    fn lock(&self) -> VaultReply<()> {
        *self.locks.borrow_mut() += 1;
        self.info.borrow_mut().state.unlocked = false;
        answered(Ok(()))
    }

    fn wipe(&self) -> VaultReply<()> {
        let mut info = self.info.borrow_mut();
        info.state.exists = false;
        info.state.unlocked = false;
        answered(Ok(()))
    }

    fn watch(&self, changes: EventSender<()>) {
        *self.changes.borrow_mut() = Some(changes);
    }
}

fn failure(kind: VaultFailureKind, detail: &str) -> VaultFailure {
    VaultFailure {
        kind,
        title: "Vault",
        detail: detail.to_owned(),
        code: "vault.test",
        acted: Acted::Nothing,
        next: None,
    }
}

fn present() -> VaultState {
    VaultState {
        exists: true,
        unlocked: false,
        device_key_enabled: false,
    }
}

fn shell_with(
    vault: Option<Rc<FakeVault>>,
    cx: &mut TestAppContext,
) -> (Entity<ShellView>, Rc<FakeSource>, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let shell_source = source.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut actions = ActionSet::local_shell(SKIN, false);
        if vault.is_some() {
            actions = actions.with_vault();
        }
        let mut shell = ShellView::new(SKIN, theme(), actions, shell_source, None, window, cx);
        if let Some(vault) = vault {
            shell.set_vault_source(vault, window, cx);
        }
        shell
    });
    flush(cx);
    (shell, source, cx)
}

fn fake_shell(
    cx: &mut TestAppContext,
) -> (Entity<ShellView>, Rc<FakeSource>, &mut VisualTestContext) {
    shell_with(None, cx)
}

fn fingerprint(body: &str) -> HostKeyFingerprint {
    HostKeyFingerprint::new(format!("SHA256:{body}"))
}

fn host_key(
    kind: HostKeyPromptKind,
    new_fingerprint: &str,
) -> (HostKeyPrompt, tokio_mpsc::Receiver<HostKeyAnswer>) {
    let (respond, answers) = tokio_mpsc::channel(1);
    let prompt = HostKeyPrompt {
        endpoint: HostKeyEndpoint::new("r1.example", 22),
        presented: PresentedHostKey {
            key_type: "ssh-ed25519".to_owned(),
            public_key: Vec::new(),
            fingerprint: fingerprint(new_fingerprint),
        },
        kind,
        hop: None,
        respond,
    };
    (prompt, answers)
}

fn changed_from(old: &str) -> HostKeyPromptKind {
    HostKeyPromptKind::Changed {
        previous: HostKeyRecord {
            endpoint_host: "r1.example".to_owned(),
            endpoint_port: 22,
            key_type: "ssh-ed25519".to_owned(),
            public_key: Vec::new(),
            fingerprint_sha256: fingerprint(old),
            first_seen: 0,
            last_seen: 0,
            source: HostKeySource::FirstUse,
        },
    }
}

fn secret_prompt(
    kind: SecretPromptKind,
    message: &str,
    echo: bool,
) -> (SecretPrompt, tokio_mpsc::Receiver<Secret<String>>) {
    let (respond, answers) = tokio_mpsc::channel(1);
    (
        SecretPrompt {
            kind,
            message: message.to_owned(),
            echo,
            respond,
        },
        answers,
    )
}

fn tab_state(shell: &Entity<ShellView>, id: u64, cx: &mut VisualTestContext) -> TabConnectionState {
    let strip = shell.read_with(cx, |shell, _| shell.tab_strip());
    strip.read_with(cx, |strip, _| {
        strip
            .tabs()
            .iter()
            .find(|tab| tab.id == id)
            .expect("tab")
            .state
    })
}

fn focused_is(handle: &gpui::FocusHandle, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| handle.is_focused(window))
}

fn type_text(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    flush(cx);
}

// ----- host keys -----------------------------------------------------------

#[gpui::test]
fn unknown_host_key_opens_on_cancel_and_enter_cancels(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    let (prompt, mut answers) = host_key(HostKeyPromptKind::Unknown, "abcdEFGH1234");
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(prompt))),
    );
    flush(cx);
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Prompting);
    let dialog = shell
        .read_with(cx, |shell, _| shell.host_key_dialog())
        .expect("the host-key modal is open");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let initial = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    assert!(focused_is(&initial, cx), "Cancel is focused");
    assert!(dialog.read_with(cx, |dialog, _| dialog.required_prefix().is_none()));
    assert!(
        answers.try_recv().is_err(),
        "nothing is answered by opening"
    );

    press("enter", cx);
    assert_eq!(answers.try_recv(), Ok(HostKeyAnswer::Cancel));
    assert!(shell.read_with(cx, |shell, _| shell.host_key_dialog().is_none()));
}

#[gpui::test]
fn enter_activates_trust_only_when_trust_is_focused(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    let (prompt, mut answers) = host_key(HostKeyPromptKind::Unknown, "abcdEFGH1234");
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(prompt))),
    );
    flush(cx);
    // Cancel is first, Trust second.
    cx.simulate_keystrokes("tab");
    flush(cx);
    let dialog = shell
        .read_with(cx, |shell, _| shell.host_key_dialog())
        .expect("modal");
    let trust = dialog
        .read_with(cx, |dialog, cx| {
            dialog.modal().read(cx).confirm_focus_handle()
        })
        .expect("confirm handle");
    assert!(focused_is(&trust, cx));
    press("enter", cx);
    assert_eq!(answers.try_recv(), Ok(HostKeyAnswer::Trust));
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Connecting);
}

#[gpui::test]
fn escape_cancels_the_host_key(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    let (prompt, mut answers) = host_key(HostKeyPromptKind::Unknown, "abcdEFGH1234");
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(prompt))),
    );
    flush(cx);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert_eq!(answers.try_recv(), Ok(HostKeyAnswer::Cancel));
    assert!(shell.read_with(cx, |shell, _| shell.host_key_dialog().is_none()));
}

#[gpui::test]
fn an_enter_typed_into_the_terminal_just_before_the_modal_opens_cancels(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    // The user presses Enter at the terminal; the prompt arrives in the same moment.
    cx.simulate_keystrokes("enter");
    assert_eq!(
        source.writes(0),
        vec![b"\r".to_vec()],
        "the terminal got the Enter"
    );
    let (prompt, mut answers) = host_key(HostKeyPromptKind::Unknown, "abcdEFGH1234");
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(prompt))),
    );
    // Before the modal has been drawn this Enter is still the terminal's; it
    // must not trust the key.
    cx.simulate_keystrokes("enter");
    assert_eq!(source.writes(0), vec![b"\r".to_vec()]);
    assert!(
        !matches!(answers.try_recv(), Ok(HostKeyAnswer::Trust)),
        "a keystroke aimed at the terminal never trusts"
    );
    flush(cx);
    // And a late Enter once the modal is up lands on Cancel.
    press("enter", cx);
    assert_eq!(answers.try_recv(), Ok(HostKeyAnswer::Cancel));
    assert!(
        source.writes(0).is_empty(),
        "the late Enters never reached the device"
    );
    assert!(shell.read_with(cx, |shell, _| shell.host_key_dialog().is_none()));
}

#[gpui::test]
fn a_changed_key_needs_the_typed_prefix_before_trust_works(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    let (prompt, mut answers) = host_key(changed_from("oldoldold"), "aBcDeFgH");
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(prompt))),
    );
    flush(cx);
    let dialog = shell
        .read_with(cx, |shell, _| shell.host_key_dialog())
        .expect("modal");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.required_prefix().map(str::to_owned)),
        Some("aBcD".to_owned())
    );
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let initial = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    assert!(
        focused_is(&initial, cx),
        "Cancel is focused on a changed key too"
    );
    assert!(!modal.read_with(cx, |modal, _| modal.confirm_enabled()));

    let typed = modal
        .read_with(cx, |modal, _| modal.typed_field())
        .expect("typed field");
    let typed_focus = typed.read_with(cx, gpui::Focusable::focus_handle);
    assert_ne!(
        initial, typed_focus,
        "the alert opens on Cancel, not the field"
    );
    cx.update(|window, app| window.focus(&typed_focus, app));
    flush(cx);
    type_text("abcd", cx); // wrong case
    assert!(!modal.read_with(cx, |modal, _| modal.confirm_enabled()));
    typed.update(cx, nsn_ui::widgets::TextField::clear);
    type_text("aBc", cx);
    assert!(!modal.read_with(cx, |modal, _| modal.confirm_enabled()));
    // Enter in the typed field never confirms.
    press("enter", cx);
    assert!(answers.try_recv().is_err());
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    type_text("D", cx);
    assert!(modal.read_with(cx, |modal, _| modal.confirm_enabled()));
    press("enter", cx);
    assert!(
        answers.try_recv().is_err(),
        "not even once the text matches: only the button trusts"
    );
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));

    let trust = modal
        .read_with(cx, |modal, _| modal.confirm_focus_handle())
        .expect("confirm");
    cx.update(|window, app| window.focus(&trust, app));
    flush(cx);
    press("enter", cx);
    assert_eq!(answers.try_recv(), Ok(HostKeyAnswer::Trust));
}

// ----- secret prompts ------------------------------------------------------

#[gpui::test]
fn the_password_travels_as_a_secret_and_the_field_clears(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    let (prompt, mut answers) =
        secret_prompt(SecretPromptKind::Password, "Password for admin@r1", false);
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::Secret(prompt))),
    );
    flush(cx);
    let dialog = shell
        .read_with(cx, |shell, _| shell.secret_dialog())
        .expect("secret modal");
    let field = dialog.read_with(cx, |dialog, _| dialog.field());
    assert!(field.read_with(cx, |field, _| field.is_masked()));
    let focus = field.read_with(cx, gpui::Focusable::focus_handle);
    assert!(focused_is(&focus, cx), "the field is focused");
    type_text("hunter2-marker", cx);
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "hunter2-marker"
    );
    press("enter", cx);
    let answer = answers.try_recv().expect("the answer was sent");
    assert_eq!(answer.expose_secret(), "hunter2-marker");
    assert_eq!(format!("{answer:?}"), "[REDACTED]");
    assert_eq!(field.read_with(cx, |field, _| field.text().to_owned()), "");
    assert!(shell.read_with(cx, |shell, _| shell.secret_dialog().is_none()));
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Connecting);
}

#[gpui::test]
fn cancelling_a_secret_prompt_clears_the_field_and_abandons_the_connection(
    cx: &mut TestAppContext,
) {
    let (shell, source, cx) = fake_shell(cx);
    let (prompt, mut answers) = secret_prompt(
        SecretPromptKind::Passphrase,
        "Passphrase for the key",
        false,
    );
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::Secret(prompt))),
    );
    flush(cx);
    let dialog = shell
        .read_with(cx, |shell, _| shell.secret_dialog())
        .expect("secret modal");
    let field = dialog.read_with(cx, |dialog, _| dialog.field());
    type_text("abandoned-marker", cx);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(answers.try_recv().is_err(), "nothing is answered");
    assert_eq!(field.read_with(cx, |field, _| field.text().to_owned()), "");
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Closed);
    // The tab's input channel is gone, so the session task ends.
    let tabs = source.tabs.borrow();
    assert!(tabs[0].commands.recv().is_err() || tabs[0].commands.try_recv().is_err());
}

#[gpui::test]
fn keyboard_interactive_prompts_honour_the_echo_flag(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    let (hidden, _hidden_answers) =
        secret_prompt(SecretPromptKind::KeyboardInteractive, "Token: ", false);
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::Secret(hidden))),
    );
    flush(cx);
    let dialog = shell
        .read_with(cx, |shell, _| shell.secret_dialog())
        .expect("first prompt");
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.field())
            .read_with(cx, |field, _| field.is_masked())
    );
    type_text("one", cx);
    press("enter", cx);

    let (shown, mut shown_answers) =
        secret_prompt(SecretPromptKind::KeyboardInteractive, "Username: ", true);
    source.send(0, TabEvent::Prompt(TabPrompt(SessionPrompt::Secret(shown))));
    flush(cx);
    let dialog = shell
        .read_with(cx, |shell, _| shell.secret_dialog())
        .expect("second prompt");
    let field = dialog.read_with(cx, |dialog, _| dialog.field());
    assert!(
        !field.read_with(cx, |field, _| field.is_masked()),
        "echo is on"
    );
    type_text("alice", cx);
    press("enter", cx);
    assert_eq!(
        shown_answers.try_recv().expect("answer").expose_secret(),
        "alice"
    );
}

#[gpui::test]
fn prompts_from_several_tabs_are_shown_one_at_a_time_in_order(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.new_local_tab(None, window, cx);
    });
    flush(cx);
    let (first, mut first_answers) = host_key(HostKeyPromptKind::Unknown, "firstfirst");
    let (second, mut second_answers) = host_key(HostKeyPromptKind::Unknown, "secondsecond");
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(first))),
    );
    source.send(
        1,
        TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(second))),
    );
    flush(cx);
    press("enter", cx);
    assert_eq!(first_answers.try_recv(), Ok(HostKeyAnswer::Cancel));
    assert!(
        second_answers.try_recv().is_err(),
        "the second waits its turn"
    );
    assert!(shell.read_with(cx, |shell, _| shell.host_key_dialog().is_some()));
    press("enter", cx);
    assert_eq!(second_answers.try_recv(), Ok(HostKeyAnswer::Cancel));
}

// ----- tab states ------------------------------------------------------------

#[gpui::test]
fn tab_states_and_the_status_line_follow_the_session_events(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Connecting);
    let (prompt, _answers) = host_key(HostKeyPromptKind::Unknown, "abcdEFGH1234");
    source.send(
        0,
        TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(prompt))),
    );
    flush(cx);
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Prompting);
    let status =
        |cx: &mut VisualTestContext| shell.read_with(cx, nsn_ui::shell::ShellView::status_text);
    assert!(
        status(cx).contains("Waiting for your answer"),
        "{}",
        status(cx)
    );
    assert!(status(cx).contains("r1.example:22"));
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Connecting);
    source.send(0, TabEvent::Running);
    flush(cx);
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Connected);
    assert_eq!(status(cx), "Connected");
    source.send(0, TabEvent::Closed("The connection was lost".to_owned()));
    flush(cx);
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Closed);
    assert_eq!(status(cx), "Closed · The connection was lost");
}

#[gpui::test]
fn send_break_works_only_on_a_serial_tab(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    let serial = ConnectTarget::Serial {
        backend: BackendIdentity::Local,
        device: "/dev/ttyUSB0".to_owned(),
        baud_rate: 9_600,
        data_bits: 8,
        parity: nsn_core::SerialParity::None,
        stop_bits: 1,
        flow_control: nsn_core::SerialFlowControl::None,
    };
    shell.update_in(cx, |shell, window, cx| {
        shell.open_target(serial, "console", window, cx);
    });
    // Tab 0 is the initial local shell; the serial tab is index 1.
    source.send(1, TabEvent::Running);
    flush(cx);

    // Send Break is offered and works on the serial tab.
    assert!(
        shell
            .read_with(cx, ShellView::available_actions)
            .contains(ChromeAction::SendBreak)
    );
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::SendBreak, window, cx);
    });
    flush(cx);
    assert_eq!(source.breaks(1), 1, "a serial tab sends a break");
}

#[gpui::test]
fn errors_show_title_and_detail_and_keep_the_next_action(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    source.send(
        0,
        TabEvent::Failed(TabFailure {
            title: "Host unreachable".to_owned(),
            detail: "No route to r1.example. Check the address.".to_owned(),
            next: Some(NextAction::Retry),
        }),
    );
    flush(cx);
    assert_eq!(tab_state(&shell, 1, cx), TabConnectionState::Failed);
    let status = shell.read_with(cx, nsn_ui::shell::ShellView::status_text);
    assert_eq!(
        status,
        "Connection failed · Host unreachable: No route to r1.example. Check the address."
    );
}

// ----- reconnect and unlock ------------------------------------------------

fn ssh_target() -> ConnectTarget {
    ConnectTarget::Ssh {
        backend: nsn_core::BackendIdentity::Local,
        host: "r1.example".to_owned(),
        port: 22,
        user: Some("admin".to_owned()),
        credential: None,
    }
}

fn available(shell: &Entity<ShellView>, cx: &mut VisualTestContext) -> Vec<ChromeAction> {
    shell.read_with(cx, |shell, cx| shell.available_actions(cx).iter().collect())
}

#[gpui::test]
fn reconnect_exists_only_for_a_closed_tab_and_opens_the_same_target_again(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.open_target(ssh_target(), "r1", window, cx);
    });
    flush(cx);
    assert!(!available(&shell, cx).contains(&ChromeAction::Reconnect));
    source.send(1, TabEvent::Running);
    flush(cx);
    assert!(!available(&shell, cx).contains(&ChromeAction::Reconnect));
    // Not offered, so performing it does nothing.
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Reconnect, window, cx);
    });
    flush(cx);
    assert_eq!(source.tabs.borrow().len(), 2);

    source.send(1, TabEvent::Closed("The connection was lost".to_owned()));
    flush(cx);
    assert!(available(&shell, cx).contains(&ChromeAction::Reconnect));
    let ids = shell.read_with(cx, |shell, cx| {
        shell
            .tab_strip()
            .read(cx)
            .tabs()
            .iter()
            .map(|tab| tab.id)
            .collect::<Vec<_>>()
    });
    let id = ids[1];
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Reconnect, window, cx);
    });
    flush(cx);
    assert_eq!(
        source.tabs.borrow().len(),
        3,
        "the tab opened a new session"
    );
    assert_eq!(source.tabs.borrow()[2].target, ssh_target());
    assert_eq!(tab_state(&shell, id, cx), TabConnectionState::Connecting);
    assert!(!available(&shell, cx).contains(&ChromeAction::Reconnect));

    // The old session's late events no longer touch the tab.
    source.send(1, TabEvent::Closed("late".to_owned()));
    flush(cx);
    assert_eq!(tab_state(&shell, id, cx), TabConnectionState::Connecting);
    source.send(2, TabEvent::Running);
    flush(cx);
    assert_eq!(tab_state(&shell, id, cx), TabConnectionState::Connected);
}

#[gpui::test]
fn a_failure_that_says_unlock_the_vault_offers_unlock_and_retries(cx: &mut TestAppContext) {
    let vault = FakeVault::new(present(), DeviceKeyAvailability::Available);
    let (shell, source, cx) = shell_with(Some(vault.clone()), cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.open_target(ssh_target(), "r1", window, cx);
    });
    flush(cx);
    source.send(
        1,
        TabEvent::Failed(TabFailure {
            title: "Vault locked".to_owned(),
            detail: "Unlock the vault to use the saved password.".to_owned(),
            next: Some(NextAction::UnlockVault),
        }),
    );
    flush(cx);
    let actions = available(&shell, cx);
    assert!(actions.contains(&ChromeAction::UnlockVault));
    assert!(actions.contains(&ChromeAction::Reconnect));
    assert!(shell.read_with(cx, |shell, cx| {
        shell
            .banner_actions(cx)
            .contains(&ChromeAction::UnlockVault)
    }));

    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::UnlockVault, window, cx);
    });
    flush(cx);
    let dialog = shell
        .read_with(cx, |shell, _| shell.vault_dialog())
        .expect("unlock modal");
    let field = dialog.read_with(cx, |dialog, _| dialog.password_field());
    type_text("correct horse battery", cx);
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "correct horse battery"
    );
    press("enter", cx);
    assert_eq!(
        vault.attempts.borrow().as_slice(),
        [("correct horse battery".to_owned(), false)]
    );
    assert!(shell.read_with(cx, |shell, _| shell.vault_dialog().is_none()));
    assert_eq!(
        source.tabs.borrow().len(),
        3,
        "the failed tab was opened again"
    );
    assert_eq!(source.tabs.borrow()[2].target, ssh_target());
    let status = shell.read_with(cx, nsn_ui::shell::ShellView::status_text);
    assert!(status.starts_with("Vault unlocked"), "{status}");
}

// ----- the vault -----------------------------------------------------------

#[gpui::test]
fn vault_menu_items_appear_only_when_they_work(cx: &mut TestAppContext) {
    let vault = FakeVault::new(
        VaultState {
            exists: false,
            unlocked: false,
            device_key_enabled: false,
        },
        DeviceKeyAvailability::Available,
    );
    let (shell, _source, cx) = shell_with(Some(vault.clone()), cx);
    let vault_actions = |cx: &mut VisualTestContext| {
        available(&shell, cx)
            .into_iter()
            .filter(|action| {
                matches!(
                    action,
                    ChromeAction::CreateVault | ChromeAction::UnlockVault | ChromeAction::LockVault
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(vault_actions(cx), [ChromeAction::CreateVault]);

    *vault.info.borrow_mut() = VaultInfo {
        state: present(),
        device_key: DeviceKeyAvailability::Available,
    };
    vault.changes.borrow().as_ref().expect("watched").send(());
    flush(cx);
    assert_eq!(vault_actions(cx), [ChromeAction::UnlockVault]);

    vault.info.borrow_mut().state.unlocked = true;
    vault.changes.borrow().as_ref().expect("watched").send(());
    flush(cx);
    assert_eq!(vault_actions(cx), [ChromeAction::LockVault]);

    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::LockVault, window, cx);
    });
    flush(cx);
    assert_eq!(*vault.locks.borrow(), 1);
    assert_eq!(vault_actions(cx), [ChromeAction::UnlockVault]);
    let status = shell.read_with(cx, nsn_ui::shell::ShellView::status_text);
    assert!(status.starts_with("Vault locked"), "{status}");
}

#[gpui::test]
fn a_shell_without_a_vault_has_no_vault_actions(cx: &mut TestAppContext) {
    let (shell, _source, cx) = fake_shell(cx);
    let actions = available(&shell, cx);
    for action in [
        ChromeAction::CreateVault,
        ChromeAction::UnlockVault,
        ChromeAction::LockVault,
    ] {
        assert!(!actions.contains(&action));
    }
}

fn open_vault(
    shell: &Entity<ShellView>,
    action: ChromeAction,
    cx: &mut VisualTestContext,
) -> Entity<nsn_ui::dialogs::VaultDialog> {
    shell.update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
    flush(cx);
    shell
        .read_with(cx, |shell, _| shell.vault_dialog())
        .expect("vault modal")
}

#[gpui::test]
fn creating_the_vault_shows_weak_and_common_refusals_and_stays_open(cx: &mut TestAppContext) {
    let vault = FakeVault::new(
        VaultState {
            exists: false,
            unlocked: false,
            device_key_enabled: false,
        },
        DeviceKeyAvailability::Available,
    );
    let (shell, _source, cx) = shell_with(Some(vault.clone()), cx);
    let dialog = open_vault(&shell, ChromeAction::CreateVault, cx);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.kind()),
        VaultDialogKind::Create
    );
    let password = dialog.read_with(cx, |dialog, _| dialog.password_field());
    let confirm = dialog
        .read_with(cx, |dialog, _| dialog.confirm_field())
        .expect("repeat field");

    // A mismatch is caught before the vault is asked.
    type_text("short", cx);
    confirm.update(cx, |field, cx| field.set_text("other", cx));
    cx.update(|window, app| {
        let focus = gpui::Focusable::focus_handle(password.read(app), app);
        window.focus(&focus, app);
    });
    press("enter", cx);
    assert!(vault.attempts.borrow().is_empty());
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()),
        Some("The two passwords do not match.".to_owned())
    );

    // Too short: the vault refuses and the modal stays open with its words.
    confirm.update(cx, |field, cx| field.set_text("short", cx));
    vault.script(Err(failure(
        VaultFailureKind::PasswordWeak(WeakPassword::TooShort),
        "Use at least 12 characters.",
    )));
    press("enter", cx);
    assert_eq!(vault.attempts.borrow().len(), 1);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()),
        Some("Use at least 12 characters.".to_owned())
    );
    assert!(dialog.read_with(cx, |dialog, cx| dialog.modal().read(cx).is_open()));

    // Common: refused the same way.
    password.update(cx, |field, cx| field.set_text("password1234", cx));
    confirm.update(cx, |field, cx| field.set_text("password1234", cx));
    vault.script(Err(failure(
        VaultFailureKind::PasswordWeak(WeakPassword::Common),
        "That password is too common.",
    )));
    press("enter", cx);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()),
        Some("That password is too common.".to_owned())
    );

    // A good one creates the vault, closes the modal and says so.
    password.update(cx, |field, cx| {
        field.set_text("a long and unusual phrase", cx);
    });
    confirm.update(cx, |field, cx| {
        field.set_text("a long and unusual phrase", cx);
    });
    press("enter", cx);
    assert_eq!(
        vault.attempts.borrow().last(),
        Some(&("a long and unusual phrase".to_owned(), false))
    );
    assert!(shell.read_with(cx, |shell, _| shell.vault_dialog().is_none()));
    assert_eq!(
        password.read_with(cx, |field, _| field.text().to_owned()),
        ""
    );
    let status = shell.read_with(cx, nsn_ui::shell::ShellView::status_text);
    assert!(status.starts_with("Vault created and unlocked"), "{status}");
    assert!(available(&shell, cx).contains(&ChromeAction::LockVault));
}

#[gpui::test]
fn a_wrong_unlock_password_is_cleared_and_explained(cx: &mut TestAppContext) {
    let vault = FakeVault::new(present(), DeviceKeyAvailability::Available);
    let (shell, _source, cx) = shell_with(Some(vault.clone()), cx);
    let dialog = open_vault(&shell, ChromeAction::UnlockVault, cx);
    let password = dialog.read_with(cx, |dialog, _| dialog.password_field());
    vault.script(Err(failure(
        VaultFailureKind::PasswordWrong,
        "The master password is wrong.",
    )));
    type_text("not the one", cx);
    press("enter", cx);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()),
        Some("The master password is wrong.".to_owned())
    );
    assert_eq!(
        password.read_with(cx, |field, _| field.text().to_owned()),
        ""
    );
    assert!(!dialog.read_with(cx, |dialog, _| dialog.is_busy()));
}

#[gpui::test]
fn the_unlock_cooldown_counts_down_and_blocks_unlock_until_it_ends(cx: &mut TestAppContext) {
    let vault = FakeVault::new(present(), DeviceKeyAvailability::Available);
    let (shell, _source, cx) = shell_with(Some(vault.clone()), cx);
    let dialog = open_vault(&shell, ChromeAction::UnlockVault, cx);
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    vault.script(Err(failure(
        VaultFailureKind::Cooldown {
            retry_after_secs: 3,
        },
        "Try again later.",
    )));
    type_text("whatever", cx);
    press("enter", cx);
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.cooldown()), Some(3));
    assert!(!modal.read_with(cx, |modal, _| modal.confirm_enabled()));

    // Enter during the cooldown asks nothing.
    type_text("again", cx);
    press("enter", cx);
    assert_eq!(vault.attempts.borrow().len(), 1);

    for expected in [2, 1] {
        cx.executor().advance_clock(Duration::from_secs(1));
        flush(cx);
        assert_eq!(
            dialog.read_with(cx, |dialog, _| dialog.cooldown()),
            Some(expected)
        );
    }
    cx.executor().advance_clock(Duration::from_secs(1));
    flush(cx);
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.cooldown()), None);
    assert!(modal.read_with(cx, |modal, _| modal.confirm_enabled()));
}

#[gpui::test]
fn the_device_key_option_is_offered_only_when_the_keychain_can_hold_it(cx: &mut TestAppContext) {
    let available_vault = FakeVault::new(present(), DeviceKeyAvailability::Available);
    let (shell, _source, cx) = shell_with(Some(available_vault.clone()), cx);
    let dialog = open_vault(&shell, ChromeAction::UnlockVault, cx);
    assert!(dialog.read_with(cx, |dialog, _| dialog.offers_remember()));
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.remember_unavailable_reason()),
        None
    );
    // Ticked with the keyboard, it is passed on with the password.
    type_text("pw", cx);
    cx.simulate_keystrokes("tab");
    flush(cx);
    press("enter", cx);
    assert!(
        dialog.read_with(cx, |dialog, _| dialog.remember()),
        "Enter on the option ticks it"
    );
    cx.simulate_keystrokes("shift-tab");
    flush(cx);
    press("enter", cx);
    assert_eq!(
        available_vault.attempts.borrow().as_slice(),
        [("pw".to_owned(), true)]
    );
}

#[gpui::test]
fn the_device_key_option_is_hidden_with_its_reason_when_unavailable(cx: &mut TestAppContext) {
    let vault = FakeVault::new(
        present(),
        DeviceKeyAvailability::Unavailable {
            reason: "No Secret Service is running.".to_owned(),
        },
    );
    let (shell, _source, cx) = shell_with(Some(vault.clone()), cx);
    let dialog = open_vault(&shell, ChromeAction::UnlockVault, cx);
    assert!(!dialog.read_with(cx, |dialog, _| dialog.offers_remember()));
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.remember_unavailable_reason()),
        Some("No Secret Service is running.".to_owned())
    );
    type_text("pw", cx);
    press("enter", cx);
    assert_eq!(
        vault.attempts.borrow().as_slice(),
        [("pw".to_owned(), false)]
    );
}

#[gpui::test]
fn a_remembered_device_failure_is_reported_after_the_unlock(cx: &mut TestAppContext) {
    let vault = FakeVault::new(
        VaultState {
            exists: true,
            unlocked: false,
            device_key_enabled: true,
        },
        DeviceKeyAvailability::Available,
    );
    let (shell, _source, cx) = shell_with(Some(vault.clone()), cx);
    let dialog = open_vault(&shell, ChromeAction::UnlockVault, cx);
    assert!(
        dialog.read_with(cx, |dialog, _| dialog.remember()),
        "starts on when already remembered"
    );
    vault.script(Ok(Some(failure(
        VaultFailureKind::KeychainUnavailable,
        "The keychain is locked.",
    ))));
    type_text("pw", cx);
    press("enter", cx);
    assert_eq!(
        vault.attempts.borrow().as_slice(),
        [("pw".to_owned(), true)]
    );
    let status = shell.read_with(cx, nsn_ui::shell::ShellView::status_text);
    assert!(
        status.contains("could not be remembered on this device"),
        "{status}"
    );
}

#[gpui::test]
fn cancelling_a_vault_modal_changes_nothing(cx: &mut TestAppContext) {
    let vault = FakeVault::new(present(), DeviceKeyAvailability::Available);
    let (shell, _source, cx) = shell_with(Some(vault.clone()), cx);
    let dialog = open_vault(&shell, ChromeAction::UnlockVault, cx);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let _subscription = cx.update(|_, app| {
        app.subscribe(&dialog, move |_dialog, event: &DialogEvent, _app| {
            seen.borrow_mut().push(event.clone());
        })
    });
    type_text("typed", cx);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(vault.attempts.borrow().is_empty());
    assert_eq!(events.borrow().as_slice(), [DialogEvent::Cancelled]);
    assert!(shell.read_with(cx, |shell, _| shell.vault_dialog().is_none()));
}

// ----- dialogs fit small windows (M1-T8c, found by the M1-T9 smoke run) ------

/// The window sizes every dialog is checked at: the minimum window, and a
/// laptop screen's usable height.
const SMALL_WINDOWS: [(f32, f32); 2] = [(640., 420.), (1440., 700.)];

/// Scroll the open modal's body as far down as it goes.
fn scroll_modal_to_end(cx: &mut VisualTestContext) {
    let body = cx.debug_bounds("modal-body").expect("the modal body");
    cx.simulate_event(ScrollEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
        ..ScrollEvent::default()
    });
    flush(cx);
}

/// Whether `inner` lies inside `outer` from top to bottom, give or take rounding.
fn within(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.top() >= outer.top() - px(0.5) && inner.bottom() <= outer.bottom() + px(0.5)
}

#[gpui::test]
fn the_changed_host_key_field_is_never_cut_off_in_a_small_window(cx: &mut TestAppContext) {
    for (width, height) in SMALL_WINDOWS {
        let mut app = cx.clone();
        let (_shell, source, cx) = fake_shell(&mut app);
        cx.simulate_resize(size(px(width), px(height)));
        flush(cx);
        let (prompt, _answers) = host_key(changed_from("oldoldold"), "aBcDeFgH");
        source.send(
            0,
            TabEvent::Prompt(TabPrompt(SessionPrompt::HostKey(prompt))),
        );
        flush(cx);
        // Whatever does not fit is reached by scrolling the body, and the
        // last row, the typed field, then shows whole inside it.
        scroll_modal_to_end(cx);
        let body = cx.debug_bounds("modal-body").expect("the modal body");
        let field = cx
            .debug_bounds("form-field: First four characters of the new fingerprint")
            .expect("the typed field");
        assert!(
            within(field, body),
            "{width}x{height}: the field {field:?} is cut by the body {body:?}"
        );
    }
}

#[gpui::test]
fn the_create_vault_labels_wrap_inside_their_column_in_a_small_window(cx: &mut TestAppContext) {
    let labels = [
        (
            "New master password",
            "form-label: New master password",
            "form-field: New master password",
        ),
        (
            "Repeat the master password",
            "form-label: Repeat the master password",
            "form-field: Repeat the master password",
        ),
    ];
    for (width, height) in SMALL_WINDOWS {
        let mut app = cx.clone();
        let vault = FakeVault::new(
            VaultState {
                exists: false,
                unlocked: false,
                device_key_enabled: false,
            },
            DeviceKeyAvailability::Available,
        );
        let (shell, _source, cx) = shell_with(Some(vault), &mut app);
        cx.simulate_resize(size(px(width), px(height)));
        flush(cx);
        open_vault(&shell, ChromeAction::CreateVault, cx);
        scroll_modal_to_end(cx);
        let body = cx.debug_bounds("modal-body").expect("the modal body");
        let column = px(f32::from(theme().size.label_column));
        let font_size = px(f32::from(theme().typography.body));
        for (text, label_selector, field_selector) in labels {
            let label = cx.debug_bounds(label_selector).expect("the label");
            let field = cx.debug_bounds(field_selector).expect("the field");
            // The label keeps to its column: beside the field, or above it
            // when the row is too narrow for both.
            assert!(
                label.right() <= field.left() + px(0.5) || label.bottom() <= field.top() + px(0.5),
                "{width}x{height}: {text} runs into its field"
            );
            assert!(
                label.size.width <= column + px(0.5),
                "{width}x{height}: {text}"
            );
            // A label longer than its column wraps onto more lines.
            let unwrapped = cx.update(|window, _cx| {
                window
                    .text_system()
                    .shape_line(
                        text.into(),
                        font_size,
                        &[TextRun {
                            len: text.len(),
                            font: Font::default(),
                            color: gpui::black(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }],
                        None,
                    )
                    .width
            });
            if unwrapped > column {
                assert!(
                    label.size.height > font_size * 1.6,
                    "{width}x{height}: {text} is {unwrapped:?} wide and should wrap in {column:?}"
                );
            }
            assert!(
                within(field, body) || field.top() < body.top(),
                "{width}x{height}: {text}"
            );
        }
    }
}
