//! M2-T12: multi-send. What is typed or pasted into a tab with it on goes to
//! every other connected tab with it on, through each tab's own input; turning
//! it on asks first; a held Enter is not mirrored. Fakes only.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};

use gpui::{ClipboardItem, Entity, TestAppContext, VisualContext as _, VisualTestContext};
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome, menu_entry, shortcut};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::Modal;

const SKIN: Skin = Skin::Gnome;
const PROMPT: &str = "lab-sw#";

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

    /// What the shell wrote to session `tab` since the last call.
    fn written(&self, tab: usize) -> Vec<u8> {
        self.tabs.borrow()[tab]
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

struct Rig {
    shell: Entity<ShellView>,
    source: Rc<FakeSource>,
}

/// A shell of `count` tabs, all connected at a prompt. `bulk` says whether the
/// backend serves multi-send. The last tab is the selected one.
fn rig(count: usize, bulk: bool, cx: &mut TestAppContext) -> (Rig, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let tabs = Rc::clone(&source);
    let mut actions = ActionSet::local_shell(SKIN, false);
    if bulk {
        actions = actions.with_multi_send();
    }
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
    flush(cx);
    let rig = Rig { shell, source };
    for _ in 1..count {
        rig.perform(ChromeAction::NewTab, cx);
    }
    for tab in 0..count {
        rig.source.send(tab, TabEvent::Running);
        flush(cx);
    }
    for tab in 0..count {
        rig.feed(tab, PROMPT.as_bytes(), cx);
        drop(rig.source.written(tab));
    }
    (rig, cx)
}

impl Rig {
    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    /// Select tab `index` (from 0) and give its terminal the keyboard.
    fn select(&self, index: usize, cx: &mut VisualTestContext) {
        let number = u8::try_from(index + 1).expect("a small index");
        self.perform(ChromeAction::GoToTab(number), cx);
        let terminal = self.terminal(cx);
        cx.focus(&terminal);
        flush(cx);
    }

    fn terminal(&self, cx: &mut VisualTestContext) -> Entity<nsn_ui::views::TerminalView> {
        self.shell
            .read_with(cx, ShellView::active_terminal)
            .expect("a terminal")
    }

    /// The device of session `tab` prints `bytes`.
    fn feed(&self, tab: usize, bytes: &[u8], cx: &mut VisualTestContext) {
        let terminal = {
            self.select_quietly(tab, cx);
            self.terminal(cx)
        };
        terminal.update(cx, |terminal, cx| terminal.feed(bytes, cx));
        self.source.send(tab, TabEvent::Output);
        flush(cx);
    }

    fn select_quietly(&self, index: usize, cx: &mut VisualTestContext) {
        let number = u8::try_from(index + 1).expect("a small index");
        self.perform(ChromeAction::GoToTab(number), cx);
    }

    fn confirm_open(&self, cx: &mut VisualTestContext) {
        let dialog = self
            .shell
            .read_with(cx, |shell, _| shell.multi_send_dialog())
            .expect("the Broadcast confirm");
        let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
        modal.update_in(cx, Modal::confirm);
        flush(cx);
    }

    /// Turn multi-send on for tab `index` through the confirm.
    fn enable(&self, index: usize, cx: &mut VisualTestContext) {
        self.select(index, cx);
        self.perform(ChromeAction::ToggleMultiSend, cx);
        self.confirm_open(cx);
    }

    fn dialog_open(&self, cx: &mut VisualTestContext) -> bool {
        self.shell
            .read_with(cx, |shell, _| shell.multi_send_dialog().is_some())
    }

    fn strip_on(&self, cx: &mut VisualTestContext) -> Vec<bool> {
        self.shell.read_with(cx, |shell, cx| {
            shell
                .tab_strip()
                .read(cx)
                .tabs()
                .iter()
                .map(|tab| tab.multi_send)
                .collect()
        })
    }

    fn label(&self, action: ChromeAction, cx: &mut VisualTestContext) -> String {
        let state = self
            .shell
            .update_in(cx, |shell, window, cx| shell.menu_state(window, cx));
        menu_entry(action, &state, SKIN).label.to_string()
    }

    fn enabled(&self, action: ChromeAction, cx: &mut VisualTestContext) -> bool {
        self.shell.update_in(cx, |shell, window, cx| {
            shell.menu_state(window, cx).is_enabled(action)
        })
    }

    fn shown(&self, action: ChromeAction, cx: &mut VisualTestContext) -> bool {
        self.shell.update_in(cx, |shell, window, cx| {
            shell.menu_state(window, cx).is_shown(action)
        })
    }
}

// ----- the actions ---------------------------------------------------------

#[gpui::test]
fn a_backend_without_bulk_has_no_multi_send_actions(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, false, cx);
    assert!(!r.shown(ChromeAction::ToggleMultiSend, cx));
    assert!(!r.shown(ChromeAction::ToggleMultiSendAll, cx));
    let (r, cx) = rig(2, true, cx);
    assert!(r.shown(ChromeAction::ToggleMultiSend, cx));
    assert!(r.shown(ChromeAction::ToggleMultiSendAll, cx));
}

#[test]
fn the_chord_is_shift_command_m_or_ctrl_shift_m() {
    let mac = shortcut(ChromeAction::ToggleMultiSend, Skin::MacOs).expect("a chord");
    assert_eq!(
        (mac.gpui, mac.display),
        ("cmd-shift-m", "\u{21e7}\u{2318}M")
    );
    for skin in [Skin::Windows11, Skin::Gnome] {
        let chord = shortcut(ChromeAction::ToggleMultiSend, skin).expect("a chord");
        assert_eq!(
            (chord.gpui, chord.display),
            ("ctrl-shift-m", "Ctrl+Shift+M")
        );
    }
}

#[gpui::test]
fn the_label_says_what_choosing_it_does(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, true, cx);
    assert_eq!(
        r.label(ChromeAction::ToggleMultiSend, cx),
        "Enable Multi-Send"
    );
    assert_eq!(
        r.label(ChromeAction::ToggleMultiSendAll, cx),
        "Enable Multi-Send on All"
    );
    r.enable(1, cx);
    assert_eq!(
        r.label(ChromeAction::ToggleMultiSend, cx),
        "Disable Multi-Send"
    );
    assert_eq!(
        r.label(ChromeAction::ToggleMultiSendAll, cx),
        "Disable Multi-Send on All"
    );
}

#[gpui::test]
fn a_tab_that_is_not_connected_cannot_turn_it_on_but_stays_in_the_menu(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, true, cx);
    assert!(r.enabled(ChromeAction::ToggleMultiSend, cx));
    r.perform(ChromeAction::NewTab, cx);
    // The new tab has not connected.
    assert!(r.shown(ChromeAction::ToggleMultiSend, cx));
    assert!(!r.enabled(ChromeAction::ToggleMultiSend, cx));
    r.perform(ChromeAction::ToggleMultiSend, cx);
    assert!(!r.dialog_open(cx), "nothing to confirm");
}

// ----- the confirm ---------------------------------------------------------

#[gpui::test]
fn turning_it_on_lists_the_targets_and_the_tabs_left_out(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, true, cx);
    r.enable(0, cx);
    // A third tab that has not connected, and a Files-less window otherwise.
    r.perform(ChromeAction::NewTab, cx);
    r.select(1, cx);
    r.perform(ChromeAction::ToggleMultiSend, cx);
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.multi_send_dialog())
        .expect("the Broadcast confirm");
    let plan = dialog.read_with(cx, |dialog, _| dialog.plan().clone());
    assert_eq!(plan.targets.len(), 2, "the tab already on and this one");
    assert_eq!(plan.enable.len(), 1);
    assert_eq!(
        plan.excluded,
        [("Local shell".to_owned(), "not connected".to_owned())]
    );
    // Nothing is on for the second tab until it is confirmed.
    assert_eq!(r.strip_on(cx), [true, false, false]);
}

#[gpui::test]
fn cancel_leaves_everything_as_it_was(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, true, cx);
    r.select(0, cx);
    r.perform(ChromeAction::ToggleMultiSend, cx);
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.multi_send_dialog())
        .expect("the Broadcast confirm");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert!(!r.dialog_open(cx));
    assert_eq!(r.strip_on(cx), [false, false]);
    assert_eq!(
        r.label(ChromeAction::ToggleMultiSend, cx),
        "Enable Multi-Send"
    );
}

#[gpui::test]
fn confirming_shows_the_link_on_the_tab(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, true, cx);
    r.enable(0, cx);
    assert!(!r.dialog_open(cx));
    assert_eq!(r.strip_on(cx), [true, false]);
}

// ----- sending -------------------------------------------------------------

#[gpui::test]
fn typing_in_a_tab_that_is_on_reaches_the_others_that_are_on(cx: &mut TestAppContext) {
    let (r, cx) = rig(3, true, cx);
    r.enable(0, cx);
    r.enable(1, cx);
    r.select(1, cx);
    cx.simulate_keystrokes("l s");
    flush(cx);
    assert_eq!(r.source.written(0), b"ls");
    assert_eq!(r.source.written(1), b"ls");
    assert_eq!(r.source.written(2), b"", "the third tab is not on");
    // A tab that is off sends to nobody.
    r.select(2, cx);
    cx.simulate_keystrokes("x");
    flush(cx);
    assert_eq!(r.source.written(2), b"x");
    assert_eq!(r.source.written(0), b"");
    assert_eq!(r.source.written(1), b"");
}

#[gpui::test]
fn turning_it_off_stops_the_fan_out_without_asking(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, true, cx);
    r.enable(0, cx);
    r.enable(1, cx);
    r.perform(ChromeAction::ToggleMultiSend, cx);
    assert!(!r.dialog_open(cx), "turning it off needs no confirmation");
    assert_eq!(r.strip_on(cx), [true, false]);
    cx.simulate_keystrokes("a");
    flush(cx);
    assert_eq!(r.source.written(1), b"a");
    assert_eq!(r.source.written(0), b"");
}

#[gpui::test]
fn a_confirmed_paste_is_sent_to_the_others_too(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, true, cx);
    r.enable(0, cx);
    r.enable(1, cx);
    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("show ver".to_owned())));
    r.perform(ChromeAction::Paste, cx);
    assert_eq!(r.source.written(1), b"show ver");
    assert_eq!(r.source.written(0), b"show ver");
}

#[gpui::test]
fn a_target_that_is_not_connected_gets_nothing_and_stays_on(cx: &mut TestAppContext) {
    let (r, cx) = rig(2, true, cx);
    r.enable(0, cx);
    r.enable(1, cx);
    r.source
        .send(0, TabEvent::Closed("The session ended".into()));
    flush(cx);
    r.select(1, cx);
    cx.simulate_keystrokes("a");
    flush(cx);
    assert_eq!(r.source.written(0), b"");
    assert_eq!(r.strip_on(cx), [true, true], "still on");
    // It is up again, and receives again.
    r.source.send(0, TabEvent::Running);
    flush(cx);
    r.select(1, cx);
    cx.simulate_keystrokes("b");
    flush(cx);
    assert_eq!(r.source.written(0), b"b");
}

// ----- the command warning -------------------------------------------------

/// Type `reload in 5` in tab 1, which the device echoes, with both tabs on and
/// what was typed drained from the fakes.
fn typed_reload(cx: &mut TestAppContext) -> (Rig, &mut VisualTestContext) {
    let (r, cx) = rig(2, true, cx);
    r.enable(0, cx);
    r.enable(1, cx);
    r.select(1, cx);
    cx.simulate_keystrokes("r e l o a d space i n space 5");
    r.feed(1, b"reload in 5", cx);
    r.select(1, cx);
    assert_eq!(
        r.source.written(0),
        b"reload in 5",
        "typed text is mirrored as typed"
    );
    assert_eq!(r.source.written(1), b"reload in 5");
    (r, cx)
}

#[gpui::test]
fn a_held_enter_is_not_mirrored(cx: &mut TestAppContext) {
    let (r, cx) = typed_reload(cx);
    cx.simulate_keystrokes("enter");
    flush(cx);
    let open = r
        .shell
        .read_with(cx, |shell, _| shell.command_warning_dialog().is_some());
    assert!(open, "the command warning opened");
    assert_eq!(r.source.written(1), b"");
    assert_eq!(r.source.written(0), b"");
}

#[gpui::test]
fn proceed_anyway_sends_the_enter_to_every_tab(cx: &mut TestAppContext) {
    let (r, cx) = typed_reload(cx);
    cx.simulate_keystrokes("enter");
    flush(cx);
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.command_warning_dialog())
        .expect("the alert");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(r.source.written(1), b"\r");
    assert_eq!(r.source.written(0), b"\r");
}

#[gpui::test]
fn cancel_sends_nothing_to_the_others(cx: &mut TestAppContext) {
    let (r, cx) = typed_reload(cx);
    cx.simulate_keystrokes("enter");
    flush(cx);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert_eq!(r.source.written(1), [0x15], "the source wipes its own line");
    assert_eq!(r.source.written(0), b"", "no one else was sent anything");
}

// ----- panes ---------------------------------------------------------------

#[gpui::test]
fn the_toggle_on_all_covers_every_pane_of_the_tab(cx: &mut TestAppContext) {
    let (r, cx) = rig(1, true, cx);
    r.perform(ChromeAction::SplitHorizontal, cx);
    r.source.send(1, TabEvent::Running);
    flush(cx);
    assert!(r.enabled(ChromeAction::ToggleMultiSendAll, cx));
    r.perform(ChromeAction::ToggleMultiSendAll, cx);
    let dialog = r
        .shell
        .read_with(cx, |shell, _| shell.multi_send_dialog())
        .expect("the Broadcast confirm");
    let plan = dialog.read_with(cx, |dialog, _| dialog.plan().clone());
    assert_eq!((plan.enable.len(), plan.targets.len()), (2, 2));
    r.confirm_open(cx);
    assert_eq!(
        r.label(ChromeAction::ToggleMultiSendAll, cx),
        "Disable Multi-Send on All"
    );
    assert_eq!(r.strip_on(cx), [true]);

    let terminal = r.terminal(cx);
    cx.focus(&terminal);
    cx.simulate_keystrokes("a");
    flush(cx);
    assert_eq!(r.source.written(0), b"a");
    assert_eq!(r.source.written(1), b"a");

    r.perform(ChromeAction::ToggleMultiSendAll, cx);
    assert!(!r.dialog_open(cx), "turning it off needs no confirmation");
    assert_eq!(r.strip_on(cx), [false]);
    cx.simulate_keystrokes("b");
    flush(cx);
    assert_eq!(r.source.written(0), b"");
    assert_eq!(r.source.written(1), b"b");
}
