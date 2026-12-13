//! The clipboard history: copies are recorded, and the popover lists, inserts,
//! pins and deletes. Fakes only: no threads, PTYs or sockets (`docs/09` ground
//! rules), so GPUI's scheduler stays deterministic.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use gpui::{AppContext as _, Entity, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};
use nsn_backend::{ClipCopy, ClipEntry, ClipOrigin};
use nsn_term::{FairMutex, TerminalModel};
use nsn_ui::clip_source::{ClipReply, ClipSource};
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::SourceReply;
use nsn_ui::settings::{Registry, SettingsModel, keys};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome, menu_tree, shortcut};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::ClipHistoryView;
use nsn_ui::widgets::Popover;
use tokio::sync::oneshot;

struct FakeTab {
    model: Arc<FairMutex<TerminalModel>>,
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
            model: request.model,
            events,
            commands,
        });
        Ok(input)
    }
}

/// A history held in memory that answers every call before returning.
#[derive(Default)]
struct FakeClips {
    entries: RefCell<Vec<ClipEntry>>,
    recorded: RefCell<Vec<ClipCopy>>,
    failing: RefCell<bool>,
}

fn answered<T>(value: Result<T, String>) -> ClipReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

impl FakeClips {
    fn sorted(&self) -> Vec<ClipEntry> {
        let mut entries = self.entries.borrow().clone();
        entries.sort_by_key(|entry| (!entry.pinned, -entry.copied_at));
        entries
    }
}

impl ClipSource for FakeClips {
    fn record(&self, copy: ClipCopy) {
        self.recorded.borrow_mut().push(copy);
    }

    fn list(&self) -> ClipReply<Vec<ClipEntry>> {
        if *self.failing.borrow() {
            return answered(Err("Clipboard history: the store is busy".to_owned()));
        }
        answered(Ok(self.sorted()))
    }

    fn set_pinned(&self, id: &str, pinned: bool) -> ClipReply<()> {
        for entry in self.entries.borrow_mut().iter_mut().filter(|e| e.id == id) {
            entry.pinned = pinned;
        }
        answered(Ok(()))
    }

    fn delete(&self, id: &str) -> ClipReply<()> {
        self.entries.borrow_mut().retain(|entry| entry.id != id);
        answered(Ok(()))
    }

    fn clear_unpinned(&self) -> ClipReply<usize> {
        let mut entries = self.entries.borrow_mut();
        let before = entries.len();
        entries.retain(|entry| entry.pinned);
        answered(Ok(before - entries.len()))
    }
}

fn entry(id: &str, content: &str, copied_at: i64, pinned: bool) -> ClipEntry {
    ClipEntry {
        id: id.to_owned(),
        content: content.to_owned(),
        origin: ClipOrigin::Selection,
        tab: "core-rtr".to_owned(),
        copied_at,
        pinned,
    }
}

fn theme(skin: Skin) -> Theme {
    tokens(skin, Theme::dark())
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

fn press_enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("Enter keystroke"),
    });
    flush(cx);
}

struct Harness {
    shell: Entity<ShellView>,
    source: Rc<FakeSource>,
    clips: Rc<FakeClips>,
}

fn harness(
    skin: Skin,
    entries: Vec<ClipEntry>,
    cx: &mut TestAppContext,
) -> (Harness, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let clips = Rc::new(FakeClips {
        entries: RefCell::new(entries),
        ..FakeClips::default()
    });
    let (shell_source, shell_clips) = (source.clone(), clips.clone());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            skin,
            theme(skin),
            ActionSet::local_shell(skin, false).with_clipboard_history(),
            shell_source,
            None,
            window,
            cx,
        );
        shell.set_clip_source(shell_clips, cx);
        shell
    });
    (
        Harness {
            shell,
            source,
            clips,
        },
        cx,
    )
}

impl Harness {
    fn history(&self, cx: &mut VisualTestContext) -> Entity<ClipHistoryView> {
        self.shell
            .read_with(cx, |shell, _| shell.clip_history())
            .expect("the window has a history")
    }

    fn popover(&self, cx: &mut VisualTestContext) -> Entity<Popover> {
        let history = self.history(cx);
        history.read_with(cx, |history, _| history.popover())
    }

    fn open(&self, cx: &mut VisualTestContext) {
        self.shell.update_in(cx, |shell, window, cx| {
            shell.perform(ChromeAction::ClipboardHistory, window, cx);
        });
        flush(cx);
    }

    fn is_open(&self, cx: &mut VisualTestContext) -> bool {
        let popover = self.popover(cx);
        popover.read_with(cx, |popover, _| popover.is_open())
    }

    fn focused_item(&self, cx: &mut VisualTestContext) -> Option<usize> {
        let popover = self.popover(cx);
        cx.update(|window, app| popover.read(app).focused_item(window))
    }

    fn shown(&self, cx: &mut VisualTestContext) -> Vec<String> {
        let history = self.history(cx);
        history.read_with(cx, |history, _| {
            history
                .entries()
                .iter()
                .map(|entry| entry.id.clone())
                .collect()
        })
    }

    fn written(&self) -> Vec<Vec<u8>> {
        self.source.tabs.borrow()[0]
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
}

#[gpui::test]
fn a_copied_selection_is_recorded_with_its_tab_and_origin(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, Vec::new(), cx);
    h.source.tabs.borrow()[0].model.lock().feed(b"alpha beta");
    flush(cx);
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Copy, window, cx);
    });
    assert!(
        h.clips.recorded.borrow().is_empty(),
        "no selection records nothing"
    );

    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("terminal");
    let model = terminal.read_with(cx, |terminal, _| terminal.model());
    {
        let mut model = model.lock();
        model.select_click(0, 0, 1, nsn_term::SelectionSide::Left);
        model.update_selection(4, 0, nsn_term::SelectionSide::Right);
    }
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Copy, window, cx);
    });
    flush(cx);
    assert_eq!(
        *h.clips.recorded.borrow(),
        [ClipCopy {
            content: "alpha".to_owned(),
            origin: ClipOrigin::Selection,
            tab: "Local shell".to_owned(),
        }]
    );

    assert!(
        h.source.tabs.borrow()[0]
            .events
            .send(TabEvent::Clipboard("from the device".to_owned()))
    );
    flush(cx);
    let recorded = h.clips.recorded.borrow();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[1].origin, ClipOrigin::Osc52);
    assert_eq!(recorded[1].content, "from the device");
}

#[gpui::test]
fn the_popover_lists_pinned_first_and_opens_on_the_first_entry(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Windows11,
        vec![
            entry("old", "show clock", 10, false),
            entry("new", "show version", 30, false),
            entry("pin", "show run", 5, true),
        ],
        cx,
    );
    assert!(!h.is_open(cx), "closed until asked");
    h.open(cx);
    assert!(h.is_open(cx));
    assert_eq!(h.shown(cx), ["pin", "new", "old"]);
    assert_eq!(h.focused_item(cx), Some(0));

    cx.simulate_keystrokes("down");
    assert_eq!(h.focused_item(cx), Some(1));
    cx.simulate_keystrokes("end");
    assert_eq!(h.focused_item(cx), Some(2));
    cx.simulate_keystrokes("home");
    assert_eq!(h.focused_item(cx), Some(0));

    // The action toggles: a second press closes it.
    h.open(cx);
    assert!(!h.is_open(cx));
}

#[gpui::test]
fn enter_inserts_a_single_line_entry_through_the_paste_path(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![
            entry("a", "show version", 20, false),
            entry("b", "show clock", 10, false),
        ],
        cx,
    );
    h.open(cx);
    cx.simulate_keystrokes("down");
    press_enter(cx);
    assert!(!h.is_open(cx), "inserting closes the popover");
    assert_eq!(h.written(), vec![b"show clock".to_vec()]);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.paste_review())
            .is_none()
    );
    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("terminal");
    let focus = terminal.read_with(cx, |terminal, cx| {
        gpui::Focusable::focus_handle(terminal, cx)
    });
    cx.update(|window, _| assert!(focus.is_focused(window), "focus returns to the terminal"));
}

#[gpui::test]
fn a_multi_line_entry_goes_through_paste_review(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::MacOs,
        vec![entry("a", "conf t  \nhostname lab\n", 20, false)],
        cx,
    );
    h.open(cx);
    press_enter(cx);
    assert!(!h.is_open(cx));
    assert!(h.written().is_empty(), "nothing is sent before the review");
    let review = h
        .shell
        .read_with(cx, |shell, _| shell.paste_review())
        .expect("the review is open");
    assert_eq!(review.text, "conf t  \nhostname lab\n");
    assert_eq!(
        review.cleaned(),
        review.text,
        "no presets: the text goes as copied"
    );
    let modal = h.shell.read_with(cx, |shell, _| shell.paste_modal());
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
}

#[gpui::test]
fn p_pins_and_unpins_and_the_list_reorders_with_focus_kept_near(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![
            entry("a", "one", 30, false),
            entry("b", "two", 20, false),
            entry("c", "three", 10, false),
        ],
        cx,
    );
    h.open(cx);
    cx.simulate_keystrokes("down down");
    assert_eq!(h.focused_item(cx), Some(2));
    cx.simulate_keystrokes("p");
    flush(cx);
    assert_eq!(
        h.shown(cx),
        ["c", "a", "b"],
        "the pinned entry moves to the top"
    );
    assert!(h.is_open(cx), "pinning leaves the popover open");
    assert_eq!(h.focused_item(cx), Some(2), "focus stays on a row");
    assert!(
        h.clips
            .entries
            .borrow()
            .iter()
            .any(|e| e.id == "c" && e.pinned)
    );

    cx.simulate_keystrokes("home p");
    flush(cx);
    assert_eq!(h.shown(cx), ["a", "b", "c"], "unpinned again, newest first");
}

#[gpui::test]
fn delete_and_backspace_remove_the_focused_entry(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![
            entry("a", "one", 30, false),
            entry("b", "two", 20, false),
            entry("c", "three", 10, true),
        ],
        cx,
    );
    h.open(cx);
    assert_eq!(h.shown(cx), ["c", "a", "b"]);
    cx.simulate_keystrokes("delete");
    flush(cx);
    assert_eq!(h.shown(cx), ["a", "b"]);
    assert_eq!(
        h.focused_item(cx),
        Some(0),
        "focus stays at the same position"
    );
    cx.simulate_keystrokes("down backspace");
    flush(cx);
    assert_eq!(h.shown(cx), ["a"]);
    assert_eq!(h.focused_item(cx), Some(0));
    let remaining = h
        .clips
        .entries
        .borrow()
        .iter()
        .map(|e| e.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(remaining, ["a"]);

    cx.simulate_keystrokes("delete");
    flush(cx);
    assert_eq!(h.shown(cx).len(), 0);
    assert!(
        h.is_open(cx),
        "an emptied history stays open with its notice"
    );
}

#[gpui::test]
fn modified_keys_do_not_trigger_item_actions(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, vec![entry("a", "one", 1, false)], cx);
    h.open(cx);
    cx.simulate_keystrokes("ctrl-p");
    flush(cx);
    assert!(!h.clips.entries.borrow()[0].pinned);
}

#[gpui::test]
fn escape_closes_and_returns_focus_to_the_anchor(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, vec![entry("a", "one", 1, false)], cx);
    h.open(cx);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(!h.is_open(cx));
    let anchor = h
        .popover(cx)
        .read_with(cx, |popover, _| popover.anchor_focus_handle());
    cx.update(|window, _| assert!(anchor.is_focused(window)));
    assert_eq!(h.written().len(), 0);
}

#[gpui::test]
fn an_empty_or_failing_history_opens_with_a_notice_and_no_rows(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, Vec::new(), cx);
    h.open(cx);
    assert!(h.is_open(cx));
    assert_eq!(h.shown(cx).len(), 0);
    assert_eq!(h.focused_item(cx), None);
    cx.simulate_keystrokes("escape");
    flush(cx);

    *h.clips.failing.borrow_mut() = true;
    h.open(cx);
    assert!(h.is_open(cx), "an error is shown, not swallowed");
    assert_eq!(h.shown(cx).len(), 0);
}

#[gpui::test]
fn the_shortcut_opens_the_popover_from_the_terminal(cx: &mut TestAppContext) {
    let skin = Skin::Gnome;
    let (h, cx) = harness(skin, vec![entry("a", "one", 1, false)], cx);
    cx.update(|_, app| {
        install_chrome(
            app,
            skin,
            &ActionSet::local_shell(skin, false).with_clipboard_history(),
        )
        .expect("chrome");
    });
    cx.simulate_keystrokes("ctrl-shift-h");
    flush(cx);
    assert!(h.is_open(cx));
    assert_eq!(h.focused_item(cx), Some(0));
}

#[test]
fn the_shortcut_follows_the_skin_table_and_collides_with_nothing() {
    let gpui = |skin| shortcut(ChromeAction::ClipboardHistory, skin).expect("a chord");
    assert_eq!(gpui(Skin::MacOs).gpui, "cmd-shift-h");
    assert_eq!(gpui(Skin::MacOs).display, "⇧⌘H");
    assert_eq!(gpui(Skin::Windows11).gpui, "ctrl-shift-h");
    assert_eq!(gpui(Skin::Gnome).display, "Ctrl+Shift+H");
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        let actions = ActionSet::local_shell(skin, true).with_clipboard_history();
        let mut chords = BTreeSet::new();
        let menu_control = (skin != Skin::MacOs).then_some(ChromeAction::OpenMenu);
        for action in actions.iter().chain(menu_control) {
            if let Some(chord) = shortcut(action, skin) {
                assert!(chords.insert(chord.gpui), "duplicate {chord:?} on {skin:?}");
            }
        }
    }
}

#[test]
fn the_menu_lists_history_only_when_the_window_has_one() {
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        let labels = |actions: &ActionSet| {
            menu_tree(actions, skin)
                .into_iter()
                .find(|group| group.name == "Edit")
                .expect("Edit menu")
                .items
                .into_iter()
                .map(|entry| entry.label.to_string())
                .collect::<Vec<_>>()
        };
        let without = ActionSet::local_shell(skin, false);
        assert!(!without.contains(ChromeAction::ClipboardHistory));
        assert_eq!(
            labels(&without),
            ["Cut", "Copy", "Paste", "Paste Raw", "Select All", "Find"]
        );
        let with = without.with_clipboard_history();
        assert_eq!(
            labels(&with),
            [
                "Cut",
                "Copy",
                "Paste",
                "Paste Raw",
                "Select All",
                "Clipboard History",
                "Find"
            ]
        );
        let entry = menu_tree(&with, skin)
            .into_iter()
            .flat_map(|group| group.items)
            .find(|entry| entry.action == ChromeAction::ClipboardHistory)
            .expect("menu entry");
        assert_eq!(
            entry.accelerator,
            shortcut(ChromeAction::ClipboardHistory, skin)
        );
    }
}

#[gpui::test]
fn a_window_without_a_history_ignores_the_action_and_shows_no_control(cx: &mut TestAppContext) {
    let source = Rc::new(FakeSource::default());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            Skin::Gnome,
            theme(Skin::Gnome),
            ActionSet::local_shell(Skin::Gnome, false),
            source,
            None,
            window,
            cx,
        )
    });
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::ClipboardHistory, window, cx);
    });
    flush(cx);
    assert!(
        shell
            .read_with(cx, |shell, _| shell.clip_history())
            .is_none()
    );
}

/// A settings table that answers with fixed rows and accepts every write.
struct FixedSettings(Vec<(String, String)>);

impl SettingsSource for FixedSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        let (reply, receiver) = oneshot::channel();
        let rows = self
            .0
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

#[gpui::test]
fn turning_record_copies_off_stops_the_recording(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, Vec::new(), cx);
    let source: Rc<dyn SettingsSource> = Rc::new(FixedSettings(vec![(
        keys::CLIPS_RECORD.to_owned(),
        "false".to_owned(),
    )]));
    let model = cx.update(|_, app| {
        let registry = Registry::new(Skin::Gnome, &ActionSet::local_shell(Skin::Gnome, false));
        app.new(|cx| SettingsModel::new(Rc::new(registry), Some(source), cx))
    });
    h.shell
        .update(cx, |shell, cx| shell.set_settings(model, cx));
    flush(cx);
    assert!(
        h.source.tabs.borrow()[0]
            .events
            .send(TabEvent::Clipboard("from the device".to_owned()))
    );
    flush(cx);
    assert!(h.clips.recorded.borrow().is_empty(), "nothing is recorded");
}
