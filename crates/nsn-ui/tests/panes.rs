//! Split panes, windows, restore and the Session details and Host key popovers.
//!
//! Everything runs on fakes: a tab source the test drives, a trust store and a
//! layout store held in memory, and a window spawner that opens a second test
//! window. No threads, PTYs or sockets are involved (`docs/09` ground rules).

use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use gpui::{
    App, AppContext, Entity, Focusable, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext,
    WindowHandle, WindowOptions,
};
use nsn_backend::{SessionConnection, SessionStats};
use nsn_core::{
    BackendIdentity, ConnectTarget, HostKeyEndpoint, HostKeyFingerprint, HostKeyRecord,
    HostKeySource as TrustSource,
};
use nsn_ui::host_key_source::HostKeySource;
use nsn_ui::layout::SavedLayout;
use nsn_ui::layout_source::LayoutSource;
use nsn_ui::panes::PaneLayout;
use nsn_ui::sessions_source::{SourceFailure, SourceReply};
use nsn_ui::shell::{
    ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource, WindowSeed,
    WindowSpawner,
};
use nsn_ui::skin::{
    ActionSet, ChromeAction, TabConnectionState, install_chrome, menu_tree, shortcut,
};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::workspace::{Services, Workspace};
use tokio::sync::oneshot;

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
    fn opened(&self) -> usize {
        self.tabs.borrow().len()
    }

    fn send(&self, index: usize, event: TabEvent) {
        assert!(self.tabs.borrow()[index].events.send(event));
    }

    /// Whether the shell dropped the tab's input, which is how a session ends.
    fn ended(&self, index: usize) -> bool {
        // Queued commands, such as the terminal's first resize, come first.
        loop {
            match self.tabs.borrow()[index].commands.try_recv() {
                Ok(_) => {}
                Err(TryRecvError::Disconnected) => return true,
                Err(TryRecvError::Empty) => return false,
            }
        }
    }
}

fn answered<T: Send + 'static>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

/// A trust store held in memory.
#[derive(Default)]
struct FakeTrust {
    keys: RefCell<Vec<HostKeyRecord>>,
    asked: RefCell<Vec<String>>,
    fail: Cell<bool>,
}

impl HostKeySource for FakeTrust {
    fn trusted(&self, endpoint: &HostKeyEndpoint) -> SourceReply<Vec<HostKeyRecord>> {
        self.asked.borrow_mut().push(endpoint.to_string());
        if self.fail.get() {
            return answered(Err(SourceFailure::other("Host keys: the store is busy")));
        }
        answered(Ok(self
            .keys
            .borrow()
            .iter()
            .filter(|key| {
                key.endpoint_host == endpoint.host()
                    && key.endpoint_port == i64::from(endpoint.port())
            })
            .cloned()
            .collect()))
    }

    fn unpin(&self, key: &HostKeyRecord) -> SourceReply<()> {
        self.keys.borrow_mut().retain(|stored| stored != key);
        answered(Ok(()))
    }

    fn all(&self) -> SourceReply<Vec<HostKeyRecord>> {
        answered(Ok(self.keys.borrow().clone()))
    }

    fn clear(&self) -> SourceReply<()> {
        self.keys.borrow_mut().clear();
        answered(Ok(()))
    }
}

fn key(host: &str, port: i64, body: &str, first_seen: i64) -> HostKeyRecord {
    HostKeyRecord {
        endpoint_host: host.to_owned(),
        endpoint_port: port,
        key_type: "ssh-ed25519".to_owned(),
        public_key: body.as_bytes().to_vec(),
        fingerprint_sha256: HostKeyFingerprint::new(format!("SHA256:{body}")),
        first_seen,
        last_seen: first_seen,
        source: TrustSource::FirstUse,
    }
}

/// A layout store held in memory.
#[derive(Default)]
struct FakeLayouts {
    definition: RefCell<Option<String>>,
    writes: Cell<usize>,
}

impl LayoutSource for FakeLayouts {
    fn load(&self) -> SourceReply<Option<String>> {
        answered(Ok(self.definition.borrow().clone()))
    }

    fn save(&self, definition: String) -> SourceReply<()> {
        self.writes.set(self.writes.get() + 1);
        *self.definition.borrow_mut() = Some(definition);
        answered(Ok(()))
    }
}

/// Opens test windows for tabs moved out of the one under test.
struct FakeSpawner {
    source: Rc<FakeSource>,
    refuse: Cell<bool>,
    opened: RefCell<Vec<WindowHandle<ShellView>>>,
}

impl WindowSpawner for FakeSpawner {
    fn open_settings(&self, _cx: &mut App) {
        panic!("the pane tests never open the settings window");
    }

    fn open_saved_layout(&self, _id: &str, _cx: &mut App) {
        panic!("the pane tests never open a saved layout");
    }

    fn open_window(&self, seed: WindowSeed, cx: &mut App) -> Result<(), WindowSeed> {
        if self.refuse.get() {
            return Err(seed);
        }
        let source = Rc::clone(&self.source);
        let handle = cx
            .open_window(WindowOptions::default(), move |window, cx| {
                cx.new(|cx| {
                    let mut shell = ShellView::new_empty(
                        SKIN,
                        theme(),
                        ActionSet::local_shell(SKIN, false),
                        source,
                        window,
                        cx,
                    );
                    shell.populate(seed, window, cx);
                    shell
                })
            })
            .expect("a test window");
        self.opened.borrow_mut().push(handle);
        Ok(())
    }
}

// ----- harness -------------------------------------------------------------

struct Harness {
    shell: Entity<ShellView>,
    source: Rc<FakeSource>,
    trust: Rc<FakeTrust>,
    spawner: Rc<FakeSpawner>,
}

fn harness(cx: &mut TestAppContext) -> (Harness, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let trust = Rc::new(FakeTrust::default());
    let spawner = Rc::new(FakeSpawner {
        source: Rc::clone(&source),
        refuse: Cell::new(false),
        opened: RefCell::default(),
    });
    let (shell_source, shell_trust, shell_spawner) =
        (source.clone(), trust.clone(), spawner.clone());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let actions = ActionSet::local_shell(SKIN, false)
            .with_windows()
            .with_host_keys();
        let mut shell = ShellView::new(SKIN, theme(), actions, shell_source, None, window, cx);
        shell.set_host_key_source(shell_trust);
        shell.set_window_spawner(shell_spawner);
        shell
    });
    flush(cx);
    (
        Harness {
            shell,
            source,
            trust,
            spawner,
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

    fn layout(&self, cx: &mut VisualTestContext) -> Option<PaneLayout> {
        self.shell.read_with(cx, ShellView::active_layout)
    }

    fn panes(&self, cx: &mut VisualTestContext) -> usize {
        self.shell.read_with(cx, ShellView::active_pane_count)
    }

    fn slot(&self, cx: &mut VisualTestContext) -> Option<usize> {
        self.shell.read_with(cx, ShellView::focused_slot)
    }

    fn available(&self, action: ChromeAction, cx: &mut VisualTestContext) -> bool {
        self.shell
            .read_with(cx, |shell, cx| shell.available_actions(cx).contains(action))
    }

    /// The slot whose terminal holds the keyboard, if any does.
    fn keyboard_slot(&self, cx: &mut VisualTestContext) -> Option<usize> {
        let terminals = self.shell.read_with(cx, ShellView::active_pane_terminals);
        cx.update(|window, app| {
            terminals
                .iter()
                .position(|terminal| terminal.read(app).focus_handle(app).is_focused(window))
        })
    }

    fn states(&self, cx: &mut VisualTestContext) -> Vec<TabConnectionState> {
        self.shell.read_with(cx, ShellView::active_pane_states)
    }
}

// ----- split panes and focus ------------------------------------------------

#[gpui::test]
fn a_tab_splits_into_each_layout_and_the_new_pane_takes_the_keyboard(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Single));
    assert_eq!(h.panes(cx), 1);

    h.perform(ChromeAction::SplitHorizontal, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Horizontal));
    assert_eq!(h.panes(cx), 2);
    assert_eq!(h.source.opened(), 2, "the new pane opens its own session");
    assert_eq!(h.slot(cx), Some(1));
    assert_eq!(h.keyboard_slot(cx), Some(1));
    assert_eq!(
        h.source.tabs.borrow()[1].target,
        h.source.tabs.borrow()[0].target
    );

    // Two panes may be rearranged, or grow to three, but never lose one.
    h.perform(ChromeAction::SplitVertical, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Vertical));
    assert_eq!(h.source.opened(), 2, "rearranging opens nothing");
    h.perform(ChromeAction::SplitTwoPlusOne, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::TwoPlusOne));
    assert_eq!((h.panes(cx), h.source.opened()), (3, 3));
    assert_eq!(h.slot(cx), Some(2));
    h.perform(ChromeAction::SplitOnePlusTwo, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::OnePlusTwo));
    assert_eq!(h.panes(cx), 3);

    // Splits that would close a pane, and the current layout, are not offered.
    for hidden in [
        ChromeAction::SplitHorizontal,
        ChromeAction::SplitVertical,
        ChromeAction::SplitOnePlusTwo,
    ] {
        assert!(!h.available(hidden, cx), "{hidden:?}");
    }
    assert!(h.available(ChromeAction::SplitTwoPlusOne, cx));

    // The same layout again changes nothing.
    h.perform(ChromeAction::SplitOnePlusTwo, cx);
    assert_eq!(
        (h.layout(cx), h.panes(cx), h.source.opened()),
        (Some(PaneLayout::OnePlusTwo), 3, 3)
    );
}

#[gpui::test]
fn focus_moves_between_panes_by_direction_and_only_where_a_pane_exists(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    assert!(
        !h.available(ChromeAction::FocusPaneLeft, cx),
        "one pane: nowhere to go"
    );
    h.perform(ChromeAction::SplitTwoPlusOne, cx);
    assert_eq!(
        h.slot(cx),
        Some(2),
        "the newest pane is focused: the wide one"
    );

    assert!(h.available(ChromeAction::FocusPaneUp, cx));
    assert!(!h.available(ChromeAction::FocusPaneDown, cx));
    assert!(!h.available(ChromeAction::FocusPaneLeft, cx));
    h.perform(ChromeAction::FocusPaneUp, cx);
    assert_eq!((h.slot(cx), h.keyboard_slot(cx)), (Some(0), Some(0)));
    h.perform(ChromeAction::FocusPaneRight, cx);
    assert_eq!((h.slot(cx), h.keyboard_slot(cx)), (Some(1), Some(1)));
    h.perform(ChromeAction::FocusPaneDown, cx);
    assert_eq!((h.slot(cx), h.keyboard_slot(cx)), (Some(2), Some(2)));
    h.perform(ChromeAction::FocusPaneLeft, cx);
    assert_eq!(h.slot(cx), Some(2), "a refused move changes nothing");

    // The strip shows the focused pane's state.
    h.source.send(0, TabEvent::Running);
    flush(cx);
    assert_eq!(h.states(cx)[0], TabConnectionState::Connected);
}

#[gpui::test]
fn clicking_a_pane_makes_it_the_focused_one(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    cx.update(|window, _| window.activate_window());
    flush(cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    let terminals = h.shell.read_with(cx, ShellView::active_pane_terminals);
    let first = terminals[0].read_with(cx, Focusable::focus_handle);
    cx.update(|window, app| window.focus(&first, app));
    flush(cx);
    assert_eq!(h.slot(cx), Some(0), "the model follows the keyboard");
    assert!(h.available(ChromeAction::FocusPaneRight, cx));
    assert!(!h.available(ChromeAction::FocusPaneLeft, cx));
}

#[gpui::test]
fn closing_a_pane_ends_its_session_and_leaves_the_layout_the_rest_form(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    assert!(
        !h.available(ChromeAction::ClosePane, cx),
        "nothing to close in one pane"
    );
    h.perform(ChromeAction::SplitTwoPlusOne, cx);
    assert!(h.available(ChromeAction::ClosePane, cx));

    // The focused pane is the wide bottom one; closing it leaves two side by side.
    h.perform(ChromeAction::ClosePane, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Horizontal));
    assert_eq!(h.panes(cx), 2);
    assert!(h.source.ended(2) && !h.source.ended(0) && !h.source.ended(1));
    assert_eq!(h.slot(cx), Some(1));
    assert_eq!(h.keyboard_slot(cx), Some(1));

    h.perform(ChromeAction::ClosePane, cx);
    assert_eq!((h.layout(cx), h.panes(cx)), (Some(PaneLayout::Single), 1));
    assert!(h.source.ended(1));
    assert_eq!(h.slot(cx), Some(0));
    assert!(!h.available(ChromeAction::ClosePane, cx));
    assert_eq!(
        h.shell.read_with(cx, |shell, _| shell.tab_count()),
        1,
        "closing panes never closes the tab"
    );
}

#[gpui::test]
fn closing_a_tab_ends_every_pane_it_holds(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    h.perform(ChromeAction::NewTab, cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    assert_eq!(h.source.opened(), 3);
    h.perform(ChromeAction::CloseTab, cx);
    assert!(h.source.ended(1) && h.source.ended(2));
    assert!(!h.source.ended(0));
    assert_eq!(h.shell.read_with(cx, |shell, _| shell.tab_count()), 1);
}

#[gpui::test]
fn each_split_pane_shows_its_own_state_and_reconnects_on_its_own(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    h.source
        .send(0, TabEvent::Closed("The session ended".to_owned()));
    h.source.send(1, TabEvent::Running);
    flush(cx);
    assert_eq!(
        h.states(cx),
        [TabConnectionState::Closed, TabConnectionState::Connected]
    );
    // Focus the ended pane: Reconnect works for it and opens only that session.
    h.perform(ChromeAction::FocusPaneLeft, cx);
    assert!(h.available(ChromeAction::Reconnect, cx));
    h.perform(ChromeAction::Reconnect, cx);
    assert_eq!(h.source.opened(), 3);
    assert_eq!(
        h.states(cx),
        [
            TabConnectionState::Connecting,
            TabConnectionState::Connected
        ]
    );
}

#[gpui::test]
fn the_pane_chords_move_focus_and_split(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    cx.update(|_, app| {
        install_chrome(
            app,
            SKIN,
            &ActionSet::local_shell(SKIN, false)
                .with_windows()
                .with_host_keys(),
        )
        .expect("chrome installs");
    });
    let split = shortcut(ChromeAction::SplitHorizontal, SKIN)
        .expect("a chord")
        .gpui;
    cx.simulate_keystrokes(split);
    flush(cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Horizontal));
    let left = shortcut(ChromeAction::FocusPaneLeft, SKIN)
        .expect("a chord")
        .gpui;
    cx.simulate_keystrokes(left);
    flush(cx);
    assert_eq!((h.slot(cx), h.keyboard_slot(cx)), (Some(0), Some(0)));
    let close = shortcut(ChromeAction::ClosePane, SKIN)
        .expect("a chord")
        .gpui;
    cx.simulate_keystrokes(close);
    flush(cx);
    assert_eq!((h.layout(cx), h.panes(cx)), (Some(PaneLayout::Single), 1));
}

#[test]
fn no_skin_binds_one_chord_to_two_actions() {
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        let mut seen = std::collections::BTreeMap::new();
        for action in ChromeAction::every() {
            if let Some(chord) = shortcut(action, skin)
                && let Some(other) = seen.insert(chord.gpui, action)
            {
                panic!(
                    "{skin:?}: {} is bound to {other:?} and {action:?}",
                    chord.gpui
                );
            }
        }
        for action in [
            ChromeAction::SplitHorizontal,
            ChromeAction::SplitVertical,
            ChromeAction::ClosePane,
            ChromeAction::FocusPaneLeft,
            ChromeAction::FocusPaneRight,
            ChromeAction::FocusPaneUp,
            ChromeAction::FocusPaneDown,
        ] {
            assert!(shortcut(action, skin).is_some(), "{skin:?} {action:?}");
        }
    }
}

#[test]
fn the_pane_actions_are_in_the_menus_only_when_they_work() {
    let names = |tree: Vec<nsn_ui::skin::MenuGroup>| -> Vec<String> {
        tree.into_iter()
            .flat_map(|group| group.items)
            .map(|entry| entry.label.to_string())
            .collect()
    };
    let none = ActionSet::from_actions([ChromeAction::NewTab]);
    let listed = names(menu_tree(&none, SKIN));
    assert!(
        !listed
            .iter()
            .any(|label| label.contains("Split") || label.contains("Pane"))
    );
    let some = ActionSet::from_actions([ChromeAction::SplitHorizontal, ChromeAction::FocusPaneUp]);
    let listed = names(menu_tree(&some, SKIN));
    assert!(listed.contains(&"Split Right".to_owned()));
    assert!(listed.contains(&"Focus Pane Up".to_owned()));
    assert!(!listed.contains(&"Split Down".to_owned()));
}

// ----- popping a tab out ----------------------------------------------------

#[gpui::test]
fn a_tab_moves_to_a_new_window_with_its_sessions_still_running(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    assert!(
        !h.available(ChromeAction::PopOutTab, cx),
        "the only tab stays where it is"
    );
    h.perform(ChromeAction::NewTab, cx);
    h.perform(ChromeAction::SplitVertical, cx);
    h.source.send(1, TabEvent::Running);
    flush(cx);
    assert!(h.available(ChromeAction::PopOutTab, cx));
    let opened_before = h.source.opened();

    h.perform(ChromeAction::PopOutTab, cx);
    flush(cx);

    // No session was reopened or ended; the tab left this window.
    assert_eq!(h.source.opened(), opened_before);
    assert!(!h.source.ended(1) && !h.source.ended(2));
    assert_eq!(h.shell.read_with(cx, |shell, _| shell.tab_count()), 1);
    let windows = h.spawner.opened.borrow().clone();
    assert_eq!(windows.len(), 1);
    let moved = windows[0];
    let (tabs, layout, panes) = moved
        .read_with(cx, |shell, cx| {
            (
                shell.tab_count(),
                shell.active_layout(cx),
                shell.active_pane_count(cx),
            )
        })
        .expect("the new window");
    assert_eq!((tabs, layout, panes), (1, Some(PaneLayout::Vertical), 2));

    // The sessions report to the new window now.
    // The tab shows the focused pane, the second one.
    h.source.send(2, TabEvent::Title("core-rtr".to_owned()));
    h.source.send(2, TabEvent::Running);
    flush(cx);
    let (title, states) = moved
        .read_with(cx, |shell, cx| {
            (
                shell.tab_strip().read(cx).tabs()[0].title.to_string(),
                shell.active_pane_states(cx),
            )
        })
        .expect("the new window");
    // A local shell's title names it: "Local shell" and what the title says.
    assert_eq!(title, "Local shell \u{b7} core-rtr");
    assert_eq!(
        states,
        [TabConnectionState::Connected, TabConnectionState::Connected]
    );
    // The old window is untouched by them.
    let old_title = h.shell.read_with(cx, |shell, cx| {
        shell.tab_strip().read(cx).tabs()[0].title.to_string()
    });
    assert_eq!(old_title, "Local shell");
}

#[gpui::test]
fn a_tab_that_cannot_move_stays_in_its_window(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    h.perform(ChromeAction::NewTab, cx);
    h.spawner.refuse.set(true);
    h.perform(ChromeAction::PopOutTab, cx);
    assert_eq!(h.shell.read_with(cx, |shell, _| shell.tab_count()), 2);
    assert!(h.spawner.opened.borrow().is_empty());
    assert!(!h.source.ended(0) && !h.source.ended(1));
    let status = h
        .shell
        .read_with(cx, |shell, cx| shell.status_text(cx).to_string());
    assert!(status.contains("could not be opened"), "{status}");
}

// ----- the layout kept between runs -----------------------------------------

fn workspace(
    source: &Rc<FakeSource>,
    layouts: &Rc<FakeLayouts>,
    trust: &Rc<FakeTrust>,
) -> Rc<Workspace> {
    Workspace::new(
        SKIN,
        theme(),
        ActionSet::local_shell(SKIN, false)
            .with_windows()
            .with_host_keys(),
        Services {
            tabs: source.clone(),
            clips: None,
            snippets: None,
            highlights: None,
            vault: None,
            sessions: None,
            host_keys: Some(trust.clone()),
            layouts: Some(layouts.clone()),
            settings: None,
            enrichment: None,
            tunnels: None,
            files: None,
            recordings: None,
            session_logs: None,
            mapped_keys: None,
            paste_presets: None,
            workspace: None,
            data: None,
            bulk: None,
            serial: None,
            topology: None,
            ai: None,
        },
        |_| WindowOptions::default(),
    )
}

fn shell_of(
    workspace: &Workspace,
    index: usize,
    cx: &mut TestAppContext,
) -> WindowHandle<ShellView> {
    let _ = cx;
    workspace.windows()[index]
}

/// A first run: one window, a split tab, a second tab with a title from the
/// device. Quitting writes the layout and the windows go away.
fn first_run(layouts: &Rc<FakeLayouts>, trust: &Rc<FakeTrust>, cx: &mut TestAppContext) {
    let first_source = Rc::new(FakeSource::default());
    let first = workspace(&first_source, layouts, trust);
    cx.update(|app| first.start(app));
    cx.run_until_parked();
    assert_eq!(first.windows().len(), 1);
    assert_eq!(
        first_source.opened(),
        1,
        "a fresh start opens a local shell"
    );
    let window = shell_of(&first, 0, cx);
    window
        .update(cx, |shell, window, cx| {
            shell.perform(ChromeAction::SplitTwoPlusOne, window, cx);
            shell.perform(ChromeAction::NewTab, window, cx);
        })
        .expect("update");
    cx.run_until_parked();
    first_source.send(3, TabEvent::Title("edge-sw1".to_owned()));
    cx.run_until_parked();
    assert!(
        layouts.writes.get() > 0,
        "the layout is written as the windows change"
    );
    // Quitting writes the final state, titles included.
    let quit = cx.update(|app| first.save(app, false));
    assert!(quit.is_some(), "the title changed since the last write");
    cx.run_until_parked();
    let written = layouts.definition.borrow().clone().expect("a definition");
    assert!(written.contains("edge-sw1"), "{written}");
    assert!(
        !written.contains("assword"),
        "no secret field exists in the layout"
    );
    cx.update(|app| {
        for handle in first.windows() {
            let _ = handle.update(app, |_, window, _| window.remove_window());
        }
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_windows_are_saved_and_restored_disconnected(cx: &mut TestAppContext) {
    let layouts = Rc::new(FakeLayouts::default());
    let trust = Rc::new(FakeTrust::default());
    first_run(&layouts, &trust, cx);

    // A second run restores it, with nothing connected.
    let second_source = Rc::new(FakeSource::default());
    let second = workspace(&second_source, &layouts, &trust);
    cx.update(|app| second.start(app));
    cx.run_until_parked();
    assert_eq!(second.windows().len(), 1);
    assert_eq!(
        second_source.opened(),
        0,
        "restoring never connects: the user chooses to"
    );
    let window = shell_of(&second, 0, cx);
    let (tabs, selected, layout, panes, pane_states, focused) = window
        .read_with(cx, |shell, cx| {
            (
                shell.tab_count(),
                shell
                    .tab_strip()
                    .read(cx)
                    .active_tab()
                    .map(|tab| tab.title.to_string()),
                shell.active_layout(cx),
                shell.active_pane_count(cx),
                shell.active_pane_states(cx),
                shell.focused_slot(cx),
            )
        })
        .expect("the restored window");
    assert_eq!(tabs, 2);
    assert_eq!(
        selected.as_deref(),
        Some("Local shell \u{b7} edge-sw1"),
        "the selected tab is restored"
    );
    assert_eq!(
        (layout, panes, focused),
        (Some(PaneLayout::Single), 1, Some(0))
    );
    assert_eq!(pane_states, [TabConnectionState::Closed]);
    let banner = window
        .read_with(cx, ShellView::banner_actions)
        .expect("banner");
    assert_eq!(
        banner,
        [ChromeAction::Reconnect],
        "the strip offers Reconnect"
    );
    let status = window
        .read_with(cx, |shell, cx| shell.status_text(cx).to_string())
        .expect("status");
    assert!(status.contains("Not connected"), "{status}");

    // The split tab came back with every pane disconnected, in its layout.
    window
        .update(cx, |shell, window, cx| {
            shell.perform(ChromeAction::GoToTab(1), window, cx);
        })
        .expect("update");
    cx.run_until_parked();
    let (layout, tab_states, slot) = window
        .read_with(cx, |shell, cx| {
            (
                shell.active_layout(cx),
                shell.active_pane_states(cx),
                shell.focused_slot(cx),
            )
        })
        .expect("state");
    assert_eq!(layout, Some(PaneLayout::TwoPlusOne));
    assert_eq!(tab_states, [TabConnectionState::Closed; 3]);
    assert_eq!(slot, Some(2));

    // Reconnect opens that pane's own target and nothing else.
    window
        .update(cx, |shell, window, cx| {
            shell.perform(ChromeAction::Reconnect, window, cx);
        })
        .expect("update");
    cx.run_until_parked();
    assert_eq!(second_source.opened(), 1);
    assert_eq!(
        second_source.tabs.borrow()[0].target,
        ConnectTarget::LocalShell {
            backend: BackendIdentity::Local
        }
    );
}

#[gpui::test]
fn damaged_or_missing_layouts_start_a_fresh_window(cx: &mut TestAppContext) {
    for stored in [
        None,
        Some("{not json".to_owned()),
        Some(r#"{"version":9,"windows":[]}"#.to_owned()),
    ] {
        let layouts = Rc::new(FakeLayouts::default());
        *layouts.definition.borrow_mut() = stored;
        let source = Rc::new(FakeSource::default());
        let workspace = workspace(&source, &layouts, &Rc::new(FakeTrust::default()));
        cx.update(|app| workspace.start(app));
        cx.run_until_parked();
        assert_eq!(workspace.windows().len(), 1);
        assert_eq!(
            source.opened(),
            1,
            "a local shell connects in a fresh window"
        );
        cx.update(|app| {
            for handle in workspace.windows() {
                let _ = handle.update(app, |_, window, _| window.remove_window());
            }
        });
    }
}

#[gpui::test]
fn closing_every_tab_clears_the_layout_but_closing_a_window_keeps_it(cx: &mut TestAppContext) {
    let layouts = Rc::new(FakeLayouts::default());
    let source = Rc::new(FakeSource::default());
    let workspace = workspace(&source, &layouts, &Rc::new(FakeTrust::default()));
    cx.update(|app| workspace.start(app));
    cx.run_until_parked();
    let window = shell_of(&workspace, 0, cx);
    window
        .update(cx, |shell, window, cx| {
            shell.perform(ChromeAction::NewTab, window, cx);
        })
        .expect("update");
    cx.run_until_parked();
    let kept = layouts.definition.borrow().clone().expect("saved");
    assert_eq!(
        SavedLayout::from_definition(&kept).expect("layout").windows[0]
            .tabs
            .len(),
        2
    );

    // The platform closing the window is not a change the user made to the layout.
    let writes = layouts.writes.get();
    cx.update(|app| {
        let _ = window.update(app, |_, window, _| window.remove_window());
    });
    cx.run_until_parked();
    assert!(cx.update(|app| workspace.save(app, false)).is_none());
    assert_eq!(layouts.writes.get(), writes);
    assert_eq!(layouts.definition.borrow().as_deref(), Some(kept.as_str()));
}

// ----- Session details --------------------------------------------------------

fn open_details(h: &Harness, cx: &mut VisualTestContext) {
    h.perform(ChromeAction::ShowSessionDetails, cx);
}

fn rows(h: &Harness, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    h.shell.read_with(cx, |shell, _| {
        shell
            .session_details()
            .rows
            .iter()
            .map(|row| (row.label.to_string(), row.value.to_string()))
            .collect()
    })
}

fn value(rows: &[(String, String)], label: &str) -> Option<String> {
    rows.iter()
        .find(|(name, _)| name == label)
        .map(|(_, value)| value.clone())
}

#[gpui::test]
fn session_details_list_the_negotiated_facts_of_an_ssh_tab(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    h.shell.update_in(cx, |shell, window, cx| {
        shell.open_target(
            ConnectTarget::Ssh {
                backend: BackendIdentity::Local,
                host: "r1.example".to_owned(),
                port: 2222,
                user: Some("typed".to_owned()),
                credential: None,
            },
            "r1",
            window,
            cx,
        );
    });
    flush(cx);
    let stats = Arc::new(SessionStats::default());
    stats.set_connection(SessionConnection {
        user: "admin".to_owned(),
        cipher: "chacha20-poly1305@openssh.com".to_owned(),
        kex: "curve25519-sha256".to_owned(),
        jump_chain: Vec::new(),
    });
    stats.record_received(1_536_000);
    stats.record_sent(12);
    h.source.send(1, TabEvent::Stats(stats));
    h.source.send(1, TabEvent::Running);
    flush(cx);

    open_details(&h, cx);
    let shown = rows(&h, cx);
    assert_eq!(value(&shown, "Host").as_deref(), Some("r1.example:2222"));
    assert_eq!(value(&shown, "Protocol").as_deref(), Some("SSH"));
    assert_eq!(
        value(&shown, "User").as_deref(),
        Some("admin"),
        "the session's user wins"
    );
    assert_eq!(
        value(&shown, "Cipher").as_deref(),
        Some("chacha20-poly1305@openssh.com")
    );
    assert_eq!(
        value(&shown, "Key exchange").as_deref(),
        Some("curve25519-sha256")
    );
    assert_eq!(value(&shown, "State").as_deref(), Some("Connected"));
    assert_eq!(value(&shown, "Received").as_deref(), Some("1.5 MB"));
    assert_eq!(value(&shown, "Sent").as_deref(), Some("12 B"));
    let uptime = value(&shown, "Uptime").expect("uptime");
    assert!(uptime.ends_with(" s"), "{uptime}");
    // Jump, recording and log rows wait for M2.
    for label in ["Jump", "Jump chain", "Recording", "Log file", "Log"] {
        assert_eq!(value(&shown, label), None, "{label}");
    }
}

#[gpui::test]
fn session_details_of_a_local_shell_have_no_ssh_rows(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    open_details(&h, cx);
    let shown = rows(&h, cx);
    assert_eq!(value(&shown, "Host").as_deref(), Some("This computer"));
    assert_eq!(value(&shown, "Protocol").as_deref(), Some("Local shell"));
    for label in ["User", "Cipher", "Key exchange"] {
        assert_eq!(value(&shown, label), None, "{label}");
    }
    assert_eq!(value(&shown, "Uptime").as_deref(), Some("Not connected"));
}

fn items(h: &Harness, cx: &mut VisualTestContext) -> Option<usize> {
    let popover = h
        .shell
        .read_with(cx, |shell, _| shell.session_details_popover());
    cx.update(|window, app| popover.read(app).focused_item(window))
}

#[gpui::test]
fn session_details_actions_are_reconnect_copy_and_edit_only_when_they_work(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(cx);
    h.source.send(0, TabEvent::Running);
    flush(cx);
    open_details(&h, cx);
    // A live session cannot reconnect, and a local shell has no saved session to
    // edit: only Copy details remains, and it has focus.
    assert_eq!(items(&h, cx), Some(0));
    cx.simulate_keystrokes("enter");
    flush(cx);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("keystroke"),
    });
    flush(cx);
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("clipboard");
    assert!(copied.contains("Protocol: Local shell"), "{copied}");
    assert!(copied.contains("State: Connected"), "{copied}");
    let popover = h
        .shell
        .read_with(cx, |shell, _| shell.session_details_popover());
    assert!(
        !popover.read_with(cx, |popover, _| popover.is_open()),
        "an action closes it"
    );

    // Once the session ends, Reconnect leads the list and reconnects.
    h.source
        .send(0, TabEvent::Closed("The connection was lost".to_owned()));
    flush(cx);
    open_details(&h, cx);
    assert_eq!(items(&h, cx), Some(0));
    cx.simulate_keystrokes("enter");
    flush(cx);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("keystroke"),
    });
    flush(cx);
    assert_eq!(h.source.opened(), 2, "Reconnect opened the pane again");
    assert_eq!(h.states(cx), [TabConnectionState::Connecting]);
}

// ----- popovers: keyboard ---------------------------------------------------

fn ssh_tab(h: &Harness, cx: &mut VisualTestContext) {
    h.shell.update_in(cx, |shell, window, cx| {
        shell.open_target(
            ConnectTarget::Ssh {
                backend: BackendIdentity::Local,
                host: "R1.Example".to_owned(),
                port: 22,
                user: None,
                credential: None,
            },
            "r1",
            window,
            cx,
        );
    });
    flush(cx);
}

fn is_open(popover: &Entity<nsn_ui::widgets::Popover>, cx: &mut VisualTestContext) -> bool {
    popover.read_with(cx, |popover, _| popover.is_open())
}

#[gpui::test]
fn the_host_key_popover_lists_trusted_keys_with_fingerprints_and_dates(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    *h.trust.keys.borrow_mut() = vec![
        key("r1.example", 22, "AAAA1111", 1_795_996_800),
        key("r1.example", 22, "BBBB2222", 951_782_400),
        key("other.example", 22, "CCCC3333", 0),
    ];
    assert!(
        !h.available(ChromeAction::ShowHostKey, cx),
        "a local shell has no host key"
    );
    ssh_tab(&h, cx);
    assert!(h.available(ChromeAction::ShowHostKey, cx));

    h.perform(ChromeAction::ShowHostKey, cx);
    assert_eq!(
        *h.trust.asked.borrow(),
        ["r1.example:22"],
        "the host is lower-cased"
    );
    let content = h.shell.read_with(cx, |shell, _| shell.host_key_content());
    assert_eq!(
        content.heading.as_deref(),
        Some("Trusted host keys for r1.example:22")
    );
    let keys = h
        .shell
        .read_with(cx, |shell, _| shell.trusted_keys().to_vec());
    assert_eq!(
        keys.iter()
            .map(|key| key.fingerprint_sha256.to_string())
            .collect::<Vec<_>>(),
        ["SHA256:AAAA1111", "SHA256:BBBB2222"]
    );
    let popover = h.shell.read_with(cx, |shell, _| shell.host_key_popover());
    assert!(is_open(&popover, cx));
    let focused = cx.update(|window, app| popover.read(app).focused_item(window));
    assert_eq!(focused, Some(0), "opens on the first key");
    cx.simulate_keystrokes("down");
    let focused = cx.update(|window, app| popover.read(app).focused_item(window));
    assert_eq!(focused, Some(1), "arrow keys move among the keys");
}

#[gpui::test]
fn an_empty_or_failed_trust_store_says_so(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    ssh_tab(&h, cx);
    h.perform(ChromeAction::ShowHostKey, cx);
    let content = h.shell.read_with(cx, |shell, _| shell.host_key_content());
    assert!(
        content
            .notice
            .as_deref()
            .is_some_and(|text| text.starts_with("No key is trusted"))
    );
    h.perform(ChromeAction::ShowHostKey, cx);
    h.trust.fail.set(true);
    h.perform(ChromeAction::ShowHostKey, cx);
    let content = h.shell.read_with(cx, |shell, _| shell.host_key_content());
    assert_eq!(
        content.notice.as_deref(),
        Some("Host keys: the store is busy")
    );
}

#[gpui::test]
fn unpinning_asks_first_with_cancel_focused_and_removes_only_that_key(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    *h.trust.keys.borrow_mut() = vec![
        key("r1.example", 22, "AAAA1111", 0),
        key("r1.example", 22, "BBBB2222", 0),
    ];
    ssh_tab(&h, cx);
    h.perform(ChromeAction::ShowHostKey, cx);
    cx.simulate_keystrokes("delete");
    flush(cx);

    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.unpin_dialog())
        .expect("the confirmation");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let accessibility = modal.read_with(cx, |modal, _| modal.accessibility());
    assert_eq!(accessibility.role, gpui::Role::AlertDialog);
    assert_eq!(
        accessibility.label.as_str(),
        "Unpin the host key of r1.example:22?"
    );
    let cancel = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(cancel.is_focused(window), "Cancel is focused first"));
    let unpin = modal
        .read_with(cx, |modal, _| modal.confirm_focus_handle())
        .expect("a confirm button");
    cx.update(|window, _| assert!(!unpin.is_focused(window)));

    // Enter on the opening focus cancels: nothing is unpinned.
    press("enter", cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.unpin_dialog())
            .is_none()
    );
    assert_eq!(h.trust.keys.borrow().len(), 2);

    // Asking again and confirming removes that key only.
    h.perform(ChromeAction::ShowHostKey, cx);
    press("delete", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.unpin_dialog())
        .expect("the confirmation again");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    assert_eq!(
        h.trust
            .keys
            .borrow()
            .iter()
            .map(|key| key.fingerprint_sha256.to_string())
            .collect::<Vec<_>>(),
        ["SHA256:BBBB2222"]
    );
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.unpin_dialog())
            .is_none()
    );
    let status = h
        .shell
        .read_with(cx, |shell, cx| shell.status_text(cx).to_string());
    assert!(
        status.contains("Unpinned the host key of r1.example:22"),
        "{status}"
    );
}

#[gpui::test]
fn popovers_follow_the_keyboard_rules(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    ssh_tab(&h, cx);
    let details = h
        .shell
        .read_with(cx, |shell, _| shell.session_details_popover());
    let keys = h.shell.read_with(cx, |shell, _| shell.host_key_popover());

    // One popover per window: opening the second closes the first.
    h.perform(ChromeAction::ShowSessionDetails, cx);
    assert!(is_open(&details, cx));
    h.perform(ChromeAction::ShowHostKey, cx);
    assert!(is_open(&keys, cx));
    assert!(!is_open(&details, cx));

    // Escape closes it and returns focus to its anchor.
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(!is_open(&keys, cx));
    let anchor = keys.read_with(cx, |popover, _| popover.anchor_focus_handle());
    cx.update(|window, _| assert!(anchor.is_focused(window)));

    // Activating an open popover's action again closes it.
    h.perform(ChromeAction::ShowSessionDetails, cx);
    h.perform(ChromeAction::ShowSessionDetails, cx);
    assert!(!is_open(&details, cx));
    let accessibility = details.read_with(cx, |popover, _| popover.accessibility());
    assert!(!accessibility.expanded);
}

#[gpui::test]
fn the_anchors_appear_only_when_their_action_works(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx);
    let names = |h: &Harness, cx: &mut VisualTestContext| -> Vec<String> {
        h.shell.read_with(cx, |shell, cx| {
            shell
                .available_actions(cx)
                .iter()
                .map(|action| action.label().to_owned())
                .collect()
        })
    };
    let local = names(&h, cx);
    assert!(local.contains(&"Session Details".to_owned()));
    assert!(!local.contains(&"Host Key".to_owned()));
    assert!(!local.contains(&"Edit Session…".to_owned()));
    assert!(
        !local.contains(&"Move Tab to New Window".to_owned()),
        "one tab"
    );
    ssh_tab(&h, cx);
    let ssh = names(&h, cx);
    assert!(ssh.contains(&"Host Key".to_owned()));
    assert!(ssh.contains(&"Move Tab to New Window".to_owned()));
}
