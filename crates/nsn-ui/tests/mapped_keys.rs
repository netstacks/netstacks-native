//! M2-T13: mapped keys in the terminal. A chord types its command and Enter
//! into the focused tab only; a command in the clear passes the command warning
//! first; a secret command is only named; a locked vault says so. Fakes only.

#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};

use gpui::{Entity, TestAppContext, VisualContext as _, VisualTestContext};
use nsn_backend::{DeviceKeyAvailability, MappedKeyDraft, VaultState};
use nsn_core::{MappedKey, Secret};
use nsn_ui::mapped_keys_source::MappedKeysSource;
use nsn_ui::sessions_source::{SourceFailure, SourceReply};
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::vault_source::{VaultInfo, VaultReply, VaultSource};
use nsn_ui::widgets::Modal;
use tokio::sync::oneshot;

const SKIN: Skin = Skin::Gnome;
const PROMPT: &str = "lab-sw#";
const CHORD: &str = "ctrl-alt-9";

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

// ----- fakes ---------------------------------------------------------------

/// What reached a session.
#[derive(Debug, PartialEq, Eq)]
enum Sent {
    Bytes(Vec<u8>),
    Mapped(String),
}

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
    fn send(&self, tab: usize, event: TabEvent) {
        assert!(self.tabs.borrow()[tab].events.send(event));
    }

    /// What the shell sent to session `tab` since the last call.
    fn sent(&self, tab: usize) -> Vec<Sent> {
        self.tabs.borrow()[tab]
            .commands
            .try_iter()
            .filter_map(|command| match command {
                TabCommand::Write(bytes) => Some(Sent::Bytes(bytes)),
                TabCommand::MappedKey(id) => Some(Sent::Mapped(id)),
                TabCommand::Resize(_) | TabCommand::Signal(_) | TabCommand::Break => None,
            })
            .collect()
    }
}

struct FakeKeys(Vec<MappedKey>);

fn answered<T: Send + 'static>(value: T) -> SourceReply<T> {
    let (sender, receiver) = oneshot::channel();
    assert!(sender.send(Ok(value)).is_ok());
    receiver
}

impl MappedKeysSource for FakeKeys {
    fn list(&self) -> SourceReply<Vec<MappedKey>> {
        answered(self.0.clone())
    }

    fn save(&self, _id: Option<&str>, _draft: MappedKeyDraft) -> SourceReply<()> {
        answered(())
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        answered(())
    }

    fn can_reveal(&self) -> bool {
        false
    }

    fn reveal(&self, _id: &str) -> SourceReply<Secret<String>> {
        let (sender, receiver) = oneshot::channel();
        assert!(sender.send(Err(SourceFailure::other("no"))).is_ok());
        receiver
    }
}

struct FakeVault {
    unlocked: Cell<bool>,
}

impl VaultSource for FakeVault {
    fn info(&self) -> VaultReply<VaultInfo> {
        let (sender, receiver) = oneshot::channel();
        let info = VaultInfo {
            state: VaultState {
                exists: true,
                unlocked: self.unlocked.get(),
                device_key_enabled: false,
            },
            device_key: DeviceKeyAvailability::Available,
        };
        assert!(sender.send(Ok(info)).is_ok());
        receiver
    }

    fn create(&self, _: Secret<String>, _: bool) -> VaultReply<Option<nsn_backend::VaultFailure>> {
        let (sender, receiver) = oneshot::channel();
        assert!(sender.send(Ok(None)).is_ok());
        receiver
    }

    fn unlock(&self, _: Secret<String>, _: bool) -> VaultReply<Option<nsn_backend::VaultFailure>> {
        self.unlocked.set(true);
        let (sender, receiver) = oneshot::channel();
        assert!(sender.send(Ok(None)).is_ok());
        receiver
    }

    fn change_password(&self, _: Secret<String>, _: Secret<String>) -> VaultReply<()> {
        let (sender, receiver) = oneshot::channel();
        assert!(sender.send(Ok(())).is_ok());
        receiver
    }

    fn set_remember(&self, _: bool) -> VaultReply<()> {
        let (sender, receiver) = oneshot::channel();
        assert!(sender.send(Ok(())).is_ok());
        receiver
    }

    fn lock(&self) -> VaultReply<()> {
        let (sender, receiver) = oneshot::channel();
        assert!(sender.send(Ok(())).is_ok());
        receiver
    }

    fn wipe(&self) -> VaultReply<()> {
        let (sender, receiver) = oneshot::channel();
        assert!(sender.send(Ok(())).is_ok());
        receiver
    }

    fn watch(&self, _changes: nsn_ui::inbox::EventSender<()>) {}
}

fn plain(command: &str) -> MappedKey {
    MappedKey {
        id: "plain".to_owned(),
        chord: CHORD.to_owned(),
        description: "A command".to_owned(),
        command: Some(command.to_owned()),
        cleared: false,
    }
}

fn secret() -> MappedKey {
    MappedKey {
        id: "secret".to_owned(),
        chord: CHORD.to_owned(),
        description: "Enable".to_owned(),
        command: None,
        cleared: false,
    }
}

struct Rig {
    shell: Entity<ShellView>,
    source: Rc<FakeSource>,
}

/// `count` connected tabs at a prompt, the last selected, with `key` mapped to
/// ctrl-alt-9 and multi-send available. `unlocked` says whether the vault is open.
fn rig(
    count: usize,
    key: MappedKey,
    unlocked: bool,
    cx: &mut TestAppContext,
) -> (Rig, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let tabs = Rc::clone(&source);
    let actions = ActionSet::local_shell(SKIN, false)
        .with_multi_send()
        .with_vault()
        .with_mapped_keys();
    let chrome = actions.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            SKIN,
            tokens(SKIN, Theme::dark()),
            chrome,
            tabs,
            None,
            window,
            cx,
        )
    });
    cx.update(|_, app| install_chrome(app, SKIN, &actions).expect("chrome installs"));
    cx.update(|window, _| window.activate_window());
    shell.update_in(cx, |shell, window, cx| {
        shell.set_vault_source(
            Rc::new(FakeVault {
                unlocked: Cell::new(unlocked),
            }),
            window,
            cx,
        );
        shell.set_mapped_keys_source(Rc::new(FakeKeys(vec![key])), window, cx);
    });
    flush(cx);
    let rig = Rig { shell, source };
    for _ in 1..count {
        rig.perform(ChromeAction::NewTab, cx);
    }
    for tab in 0..count {
        rig.source.send(tab, TabEvent::Running);
        flush(cx);
        let terminal = rig
            .shell
            .read_with(cx, ShellView::active_terminal)
            .expect("terminal");
        terminal.update(cx, |terminal, cx| terminal.feed(PROMPT.as_bytes(), cx));
        rig.source.send(tab, TabEvent::Output);
        flush(cx);
    }
    let terminal = rig
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("terminal");
    cx.focus(&terminal);
    flush(cx);
    for tab in 0..count {
        drop(rig.source.sent(tab));
    }
    (rig, cx)
}

impl Rig {
    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn press(cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(CHORD);
        flush(cx);
    }

    fn warning_open(&self, cx: &mut VisualTestContext) -> bool {
        self.shell
            .read_with(cx, |shell, _| shell.command_warning_dialog().is_some())
    }

    fn answer_warning(&self, proceed: bool, cx: &mut VisualTestContext) {
        let dialog = self
            .shell
            .read_with(cx, |shell, _| shell.command_warning_dialog())
            .expect("the command warning");
        let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
        if proceed {
            modal.update_in(cx, Modal::confirm);
        } else {
            cx.simulate_keystrokes("escape");
        }
        flush(cx);
    }
}

// ----- firing --------------------------------------------------------------

#[gpui::test]
fn a_chord_types_its_command_and_enter(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, plain("show version"), true, cx);
    Rig::press(cx);
    assert_eq!(r.source.sent(0), [Sent::Bytes(b"show version\r".to_vec())]);
}

#[gpui::test]
fn only_the_focused_tab_gets_it_even_with_multi_send_on(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, plain("show version"), true, cx);
    for tab in 0..2 {
        r.perform(ChromeAction::GoToTab(u8::try_from(tab + 1).unwrap()), cx);
        r.perform(ChromeAction::ToggleMultiSend, cx);
        let dialog = r
            .shell
            .read_with(cx, |shell, _| shell.multi_send_dialog())
            .expect("the Broadcast confirm");
        let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
        modal.update_in(cx, Modal::confirm);
        flush(cx);
    }
    let terminal = r
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("terminal");
    cx.focus(&terminal);
    flush(cx);
    for tab in 0..2 {
        drop(r.source.sent(tab));
    }
    Rig::press(cx);
    assert_eq!(r.source.sent(1), [Sent::Bytes(b"show version\r".to_vec())]);
    assert_eq!(
        r.source.sent(0),
        [],
        "multi-send does not carry a mapped key"
    );
}

#[gpui::test]
fn a_dangerous_command_waits_for_the_warning(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, plain("reload in 5"), true, cx);
    Rig::press(cx);
    assert!(r.warning_open(cx), "the command warning opened");
    assert_eq!(r.source.sent(0), [], "nothing was sent yet");
    r.answer_warning(true, cx);
    assert_eq!(r.source.sent(0), [Sent::Bytes(b"reload in 5\r".to_vec())]);
}

#[gpui::test]
fn cancelling_the_warning_sends_nothing(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, plain("reload in 5"), true, cx);
    Rig::press(cx);
    r.answer_warning(false, cx);
    assert!(!r.warning_open(cx));
    assert_eq!(r.source.sent(0), []);
}

#[gpui::test]
fn a_secret_command_is_only_named(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, secret(), true, cx);
    Rig::press(cx);
    assert_eq!(r.source.sent(0), [Sent::Mapped("secret".to_owned())]);
    assert!(
        !r.warning_open(cx),
        "the UI never sees the command to warn about"
    );
}

#[gpui::test]
fn a_locked_vault_says_so_and_offers_unlock(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, secret(), false, cx);
    Rig::press(cx);
    assert_eq!(r.source.sent(0), []);
    let hint = r
        .shell
        .read_with(cx, |shell, _| shell.mapped_key_hint().map(str::to_owned));
    assert_eq!(hint.as_deref(), Some("Unlock the vault to use Ctrl+Alt+9"));
    let status = r.shell.read_with(cx, ShellView::status_text);
    assert!(
        status.starts_with("Unlock the vault to use Ctrl+Alt+9"),
        "{status}"
    );
    assert!(
        cx.debug_bounds("button: Unlock").is_some(),
        "the Unlock button shows"
    );
}

#[gpui::test]
fn the_unlock_button_opens_the_vault_modal(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, secret(), false, cx);
    Rig::press(cx);
    r.perform(ChromeAction::UnlockVault, cx);
    assert!(
        r.shell
            .read_with(cx, |shell, _| shell.vault_dialog().is_some())
    );
}

#[gpui::test]
fn the_hint_goes_once_the_vault_is_open(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, secret(), true, cx);
    Rig::press(cx);
    assert_eq!(
        r.shell
            .read_with(cx, |shell, _| shell.mapped_key_hint().map(str::to_owned)),
        None
    );
}
