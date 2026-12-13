//! The command palette of M1.5-T2: how it opens, what it lists, how it ranks,
//! its keys, what choosing a row does and what it tells assistive technology.
//!
//! Fakes only: a tab source and a catalogue that answer before they return.
//! No threads, PTYs or sockets.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};

use gpui::{
    AppContext, Entity, FocusHandle, Focusable, Keystroke, Role, TestAppContext, VisualTestContext,
};
use nsn_backend::SessionCatalogSnapshot;
use nsn_core::{
    BackendIdentity, ConnectTarget, Folder, Osc52Policy, SavedSession, SessionProtocol,
};
use nsn_ui::dialogs::{PaletteAccessibility, PaletteDialog};
use nsn_ui::palette::{History, ItemKey};
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceFailure,
    SourceReply,
};
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ActionState, ChromeAction, install_chrome, menu_tree, shortcut};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::{IconName, Modal};
use tokio::sync::oneshot;

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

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

fn press(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    flush(cx);
}

fn type_text(text: &str, cx: &mut VisualTestContext) {
    for letter in text.chars() {
        let key = if letter == ' ' {
            "space".to_owned()
        } else {
            letter.to_string()
        };
        cx.simulate_keystrokes(&key);
    }
    flush(cx);
}

// ----- fakes ---------------------------------------------------------------

struct OpenedTab {
    target: ConnectTarget,
    _commands: Receiver<TabCommand>,
    _events: TabEventSender,
}

#[derive(Default)]
struct FakeTabs {
    opened: RefCell<Vec<OpenedTab>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.opened.borrow_mut().push(OpenedTab {
            target: request.target,
            _commands: commands,
            _events: events,
        });
        Ok(input)
    }
}

impl FakeTabs {
    fn targets(&self) -> Vec<ConnectTarget> {
        self.opened
            .borrow()
            .iter()
            .map(|tab| tab.target.clone())
            .collect()
    }
}

fn answered<T: Send + 'static>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (sender, receiver) = oneshot::channel();
    assert!(sender.send(value).is_ok());
    receiver
}

/// A catalogue that only serves `load`; the palette changes nothing in it.
struct FakeCatalogue(CatalogData);

impl SessionsSource for FakeCatalogue {
    fn load(&self) -> SourceReply<CatalogData> {
        answered(Ok(self.0.clone()))
    }

    fn save_session(&self, _id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        answered(Ok("saved".to_owned()))
    }

    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn rename(&self, _node: nsn_core::TreeNode, _name: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn arrange(&self, _placements: Vec<nsn_core::Placement>) -> SourceReply<()> {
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

fn saved(id: &str, name: &str, host: &str) -> SavedSession {
    SavedSession {
        id: id.to_owned(),
        name: name.to_owned(),
        folder_id: None,
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some(host.to_owned()),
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

fn catalogue() -> CatalogData {
    CatalogData {
        snapshot: SessionCatalogSnapshot {
            folders: Vec::<Folder>::new(),
            sessions: vec![
                saved("s1", "core-rtr-01", "core.example.net"),
                saved("s2", "edge-fw", "fw.example.net"),
            ],
            recents: vec![nsn_backend::RecentConnection {
                key: "s2".to_owned(),
                saved_session_id: Some("s2".to_owned()),
                host: "core-rtr-02".to_owned(),
                port: 22,
                user: None,
                credential_profile_id: None,
                connected_at: 0,
            }],
            jump_hosts: Vec::new(),
        },
        profiles: Vec::new(),
    }
}

struct Harness {
    shell: Entity<ShellView>,
    tabs: Rc<FakeTabs>,
    skin: Skin,
}

fn harness(
    skin: Skin,
    with_sessions: bool,
    cx: &mut TestAppContext,
) -> (Harness, &mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let shell_tabs = Rc::clone(&tabs);
    let actions = if with_sessions {
        ActionSet::local_shell(skin, false).with_sessions()
    } else {
        ActionSet::local_shell(skin, false)
    };
    let installed = actions.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(skin, theme(skin), actions, shell_tabs, None, window, cx);
        if with_sessions {
            shell.set_sessions_source(Rc::new(FakeCatalogue(catalogue())), window, cx);
        }
        shell
    });
    cx.update(|_, app| install_chrome(app, skin, &installed).expect("chrome installs"));
    flush(cx);
    (Harness { shell, tabs, skin }, cx)
}

impl Harness {
    fn palette(&self, cx: &mut VisualTestContext) -> Option<Entity<PaletteDialog>> {
        self.shell.read_with(cx, |shell, _| shell.palette_dialog())
    }

    fn open(&self, cx: &mut VisualTestContext) -> Entity<PaletteDialog> {
        self.shell.update_in(cx, |shell, window, cx| {
            shell.perform(ChromeAction::CommandPalette, window, cx);
        });
        flush(cx);
        self.palette(cx).expect("the palette opened")
    }

    fn chord(&self) -> &'static str {
        shortcut(ChromeAction::CommandPalette, self.skin)
            .expect("the palette has a chord")
            .gpui
    }

    fn state(&self, cx: &mut VisualTestContext) -> ActionState {
        self.shell
            .update_in(cx, |shell, window, cx| shell.menu_state(window, cx))
    }

    fn active_terminal_focus(&self, cx: &mut VisualTestContext) -> FocusHandle {
        let terminal = self
            .shell
            .read_with(cx, ShellView::active_terminal)
            .expect("an active terminal");
        terminal.read_with(cx, gpui::Focusable::focus_handle)
    }

    fn titles(&self, cx: &mut VisualTestContext) -> Vec<String> {
        let strip = self.shell.read_with(cx, |shell, _| shell.tab_strip());
        strip.read_with(cx, |strip, _| {
            strip
                .tabs()
                .iter()
                .map(|tab| tab.title.to_string())
                .collect()
        })
    }
}

fn view(palette: &Entity<PaletteDialog>, cx: &mut VisualTestContext) -> PaletteAccessibility {
    palette.read_with(cx, PaletteDialog::accessibility)
}

fn names(palette: &Entity<PaletteDialog>, cx: &mut VisualTestContext) -> Vec<String> {
    view(palette, cx)
        .rows
        .iter()
        .map(|row| row.name.to_string())
        .collect()
}

fn selected(palette: &Entity<PaletteDialog>, cx: &mut VisualTestContext) -> Option<String> {
    view(palette, cx)
        .rows
        .iter()
        .find(|row| row.selected)
        .map(|row| row.name.to_string())
}

fn query(palette: &Entity<PaletteDialog>, text: &str, cx: &mut VisualTestContext) {
    let field = palette.read_with(cx, |palette, _| palette.search_field());
    field.update(cx, |field, cx| field.set_text(text, cx));
    flush(cx);
}

fn modal_of(palette: &Entity<PaletteDialog>, cx: &mut VisualTestContext) -> Entity<Modal> {
    palette.read_with(cx, |palette, _| palette.modal())
}

// ----- opening -------------------------------------------------------------

#[gpui::test]
fn the_chord_and_the_buttons_open_it_on_every_skin(cx: &mut TestAppContext) {
    for skin in SKINS {
        let (h, cx) = harness(skin, true, cx);
        assert!(h.palette(cx).is_none());
        // The chord opens it from the terminal, and Escape closes it.
        press(h.chord(), cx);
        let palette = h.palette(cx).expect("the chord opens the palette");
        assert!(modal_of(&palette, cx).read_with(cx, |modal, _| modal.is_open()));
        let field = palette.read_with(cx, |palette, _| palette.search_field());
        let focus = field.read_with(cx, Focusable::focus_handle);
        assert!(cx.update(|window, _| focus.is_focused(window)), "{skin:?}");
        press("escape", cx);
        assert!(h.palette(cx).is_none(), "{skin:?}");
        // The chord again while it is open leaves one palette.
        press(h.chord(), cx);
        press(h.chord(), cx);
        assert!(h.palette(cx).is_some());
        press("escape", cx);
        // The status line's button.
        let status = cx
            .debug_bounds("button: Open command palette")
            .unwrap_or_else(|| panic!("the status line has the button on {skin:?}"));
        cx.simulate_click(status.center(), gpui::Modifiers::none());
        flush(cx);
        assert!(h.palette(cx).is_some(), "{skin:?}");
        press("escape", cx);
        // The header's icon button, named for the command. GNOME's header bar
        // starts a window move on any press, which the test platform lacks, so
        // there the button is only checked to be drawn.
        let header = cx
            .debug_bounds("button: Command Palette")
            .unwrap_or_else(|| panic!("the header has the button on {skin:?}"));
        if skin != Skin::Gnome {
            cx.simulate_click(header.center(), gpui::Modifiers::none());
            flush(cx);
            assert!(h.palette(cx).is_some(), "{skin:?}");
        }
    }
}

#[gpui::test]
fn the_chords_are_command_p_and_control_shift_p_and_conflict_with_nothing(cx: &mut TestAppContext) {
    let _ = cx;
    let chord = |skin| shortcut(ChromeAction::CommandPalette, skin).expect("a chord");
    assert_eq!(chord(Skin::MacOs).display, "⇧⌘P");
    assert_eq!(chord(Skin::Windows11).display, "Ctrl+Shift+P");
    assert_eq!(chord(Skin::Gnome).display, "Ctrl+Shift+P");
    for skin in SKINS {
        let owners: Vec<ChromeAction> = ChromeAction::every()
            .into_iter()
            .filter(|action| {
                shortcut(*action, skin).is_some_and(|other| other.gpui == chord(skin).gpui)
            })
            .collect();
        assert_eq!(owners, [ChromeAction::CommandPalette], "{skin:?}");
        // Cmd+K is Clear Scrollback on macOS: the palette never takes it.
        assert_ne!(chord(skin).gpui, "cmd-k");
    }
    assert_eq!(
        shortcut(ChromeAction::ClearScrollback, Skin::MacOs).map(|chord| chord.gpui),
        Some("cmd-k")
    );
}

#[gpui::test]
fn it_opens_without_a_catalogue(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, false, cx);
    let palette = h.open(cx);
    assert!(
        names(&palette, cx)
            .iter()
            .all(|name| name != "core-rtr-01" && name != "edge-fw")
    );
}

// ----- what it lists ---------------------------------------------------------

/// `(label, chord)` of every enabled item of the menus, once each.
fn enabled_menu_items(state: &ActionState, skin: Skin) -> Vec<(String, Option<&'static str>)> {
    let mut seen: Vec<(String, Option<&'static str>)> = Vec::new();
    for group in menu_tree(state, skin) {
        for entry in group.items {
            let item = (
                entry.label.to_string(),
                entry.accelerator.map(|chord| chord.display),
            );
            if entry.enabled
                && entry.action != ChromeAction::CommandPalette
                && !seen.contains(&item)
            {
                seen.push(item);
            }
        }
    }
    seen
}

#[gpui::test]
fn it_lists_exactly_the_enabled_commands_with_their_labels_and_chords(cx: &mut TestAppContext) {
    for skin in SKINS {
        let (h, cx) = harness(skin, true, cx);
        // Two tabs: next and previous exist; the first of two is active after a switch.
        h.shell.update_in(cx, |shell, window, cx| {
            shell.perform(ChromeAction::NewTab, window, cx);
        });
        flush(cx);
        let state = h.state(cx);
        let palette = h.open(cx);
        query(&palette, "", cx);
        // Every enabled menu item is searchable: type each label and find it
        // with its chord.
        let expected = enabled_menu_items(&state, skin);
        assert!(expected.len() > 10, "{skin:?}");
        for (label, chord) in &expected {
            query(&palette, label, cx);
            let shown = view(&palette, cx);
            let row = shown
                .rows
                .iter()
                .find(|row| row.name == label.as_str())
                .unwrap_or_else(|| panic!("{label} is listed on {skin:?}"));
            assert_eq!(row.shortcut, *chord, "{label} on {skin:?}");
            assert_eq!(row.role, Role::ListBoxOption);
        }
        // And nothing that no menu offers is: every action row is a menu item.
        query(&palette, "e", cx);
        let known: Vec<String> = expected.iter().map(|(label, _)| label.clone()).collect();
        for row in view(&palette, cx).rows {
            let session = matches!(row.group, "Sessions" | "Recent" | "Settings");
            assert!(
                session || known.contains(&row.name.to_string()),
                "{} is no enabled menu item on {skin:?}",
                row.name
            );
        }
    }
}

#[gpui::test]
fn disabled_and_missing_actions_are_absent(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let state = h.state(cx);
    // With one tab: no Next Tab (disabled), no Reopen (nothing closed), no
    // Host Key (no trust store), no windows (no host).
    for action in [
        ChromeAction::NextTab,
        ChromeAction::PreviousTab,
        ChromeAction::ReopenClosedTab,
        ChromeAction::CloseTabsToRight,
        ChromeAction::ShowHostKey,
        ChromeAction::NewWindow,
        ChromeAction::ClosePane,
        ChromeAction::Cut,
        ChromeAction::UnlockVault,
    ] {
        assert!(!state.is_enabled(action), "{action:?} is not enabled");
    }
    let palette = h.open(cx);
    for label in [
        "Next Tab",
        "Previous Tab",
        "Reopen Closed Tab",
        "Close Tabs to the Right",
        "Host Key",
        "New Window",
        "Close Pane",
        "Cut",
        "Unlock Vault…",
        "Go to Tab 2",
        // The terminal's link commands are in its context menu only.
        "Copy Link",
        "Open Link",
    ] {
        query(&palette, label, cx);
        assert!(
            !names(&palette, cx).contains(&label.to_owned()),
            "{label} is not listed"
        );
    }
    // The palette does not list itself.
    query(&palette, "Command Palette", cx);
    assert!(!names(&palette, cx).contains(&"Command Palette".to_owned()));
    // An enabled one is.
    query(&palette, "Close Tab", cx);
    assert!(names(&palette, cx).contains(&"Close Tab".to_owned()));
    // So are the terminal commands that work.
    assert!(state.is_enabled(ChromeAction::ZoomIn));
    query(&palette, "Zoom In", cx);
    assert_eq!(names(&palette, cx)[0], "Zoom In");
    assert_eq!(view(&palette, cx).rows[0].group, "View");
}

#[gpui::test]
fn an_action_that_becomes_enabled_is_listed_the_next_time(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    query(&palette, "Next Tab", cx);
    assert!(!names(&palette, cx).contains(&"Next Tab".to_owned()));
    press("escape", cx);
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::NewTab, window, cx);
    });
    flush(cx);
    let palette = h.open(cx);
    query(&palette, "Next Tab", cx);
    assert_eq!(names(&palette, cx)[0], "Next Tab");
}

#[gpui::test]
fn sessions_are_listed_and_found_by_name_or_host(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    query(&palette, "core", cx);
    assert_eq!(names(&palette, cx)[0], "core-rtr-01");
    assert_eq!(view(&palette, cx).rows[0].group, "Sessions");
    query(&palette, "fw.example", cx);
    assert_eq!(names(&palette, cx), ["edge-fw"]);
}

// ----- ranking and the empty state --------------------------------------------

#[gpui::test]
fn a_prefix_beats_a_substring_and_use_breaks_a_tie(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    // "ed" starts the session edge-fw and is inside other words.
    query(&palette, "ed", cx);
    assert_eq!(names(&palette, cx)[0], "edge-fw");
    // Prefixes of "ne" are listed before anything else.
    query(&palette, "ne", cx);
    let prefixes = names(&palette, cx);
    assert!(prefixes[0].starts_with("Ne"), "{prefixes:?}");
    // Among equal matches the one used lately comes first.
    query(&palette, "tab", cx);
    let plain = names(&palette, cx);
    assert_eq!(plain[0], "New Tab");
    press("escape", cx);
    cx.update(|_, app| History::record(app, ItemKey::Action(ChromeAction::CloseTab)));
    let palette = h.open(cx);
    query(&palette, "tab", cx);
    assert_eq!(names(&palette, cx)[0], "Close Tab");
}

#[gpui::test]
fn the_empty_query_shows_recent_items_then_common_commands(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    let shown = view(&palette, cx);
    // The catalogue's recent connection comes first, under Recent.
    assert_eq!(shown.rows[0].name, "edge-fw");
    assert_eq!(shown.rows[0].group, "Recent");
    assert!(shown.rows.iter().skip(1).all(|row| row.group != "Recent"));
    // Then the common commands, under their own headings.
    let rest: Vec<&str> = shown
        .rows
        .iter()
        .skip(1)
        .map(|row| row.name.as_ref())
        .collect();
    assert!(rest.contains(&"New Tab"), "{rest:?}");
    assert!(rest.contains(&"Quick Connect…"), "{rest:?}");
    assert!(!rest.contains(&"Quit NetStacks"), "{rest:?}");
    assert_eq!(shown.rows.iter().filter(|row| row.selected).count(), 1);
    assert!(shown.rows[0].selected);
}

#[gpui::test]
fn what_was_run_comes_back_first_in_the_empty_palette(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    query(&palette, "Quick Connect", cx);
    press("enter", cx);
    // Quick connect opened its own modal; close it.
    press("escape", cx);
    let used = cx.update(|_, app| History::used(app));
    assert_eq!(used, [ItemKey::Action(ChromeAction::QuickConnect)]);
    let palette = h.open(cx);
    assert_eq!(names(&palette, cx)[0], "Quick Connect…");
    assert_eq!(view(&palette, cx).rows[0].group, "Recent");
}

// ----- keys --------------------------------------------------------------------

#[gpui::test]
fn the_keys_move_run_and_close(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    query(&palette, "tab", cx);
    let rows = names(&palette, cx);
    assert!(rows.len() >= 3, "{rows:?}");
    assert_eq!(selected(&palette, cx).as_deref(), Some(rows[0].as_str()));
    press("down", cx);
    assert_eq!(selected(&palette, cx).as_deref(), Some(rows[1].as_str()));
    press("tab", cx);
    assert_eq!(selected(&palette, cx).as_deref(), Some(rows[2].as_str()));
    press("up", cx);
    assert_eq!(selected(&palette, cx).as_deref(), Some(rows[1].as_str()));
    press("shift-tab", cx);
    assert_eq!(selected(&palette, cx).as_deref(), Some(rows[0].as_str()));
    // Up from the first wraps to the last; down from the last wraps to the first.
    press("up", cx);
    assert_eq!(
        selected(&palette, cx).as_deref(),
        rows.last().map(String::as_str)
    );
    press("down", cx);
    assert_eq!(selected(&palette, cx).as_deref(), Some(rows[0].as_str()));
    // The keyboard never leaves the search field.
    let field = palette.read_with(cx, |palette, _| palette.search_field());
    let focus = field.read_with(cx, Focusable::focus_handle);
    assert!(cx.update(|window, _| focus.is_focused(window)));
    // Typing changes the query and puts the selection on the first row.
    press("down", cx);
    type_text("x", cx);
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "tabx"
    );
    assert_eq!(
        selected(&palette, cx).as_deref(),
        names(&palette, cx).first().map(String::as_str)
    );
    press("escape", cx);
    assert!(h.palette(cx).is_none());
}

#[gpui::test]
fn no_match_says_so_and_enter_does_nothing(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    query(&palette, "qqqqq", cx);
    assert_eq!(names(&palette, cx).len(), 0);
    press("down", cx);
    press("enter", cx);
    assert!(h.palette(cx).is_some(), "nothing was chosen");
    assert_eq!(h.tabs.targets().len(), 1);
}

// ----- running -------------------------------------------------------------------

#[gpui::test]
fn enter_runs_the_action_closes_the_palette_and_returns_the_keyboard(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let terminal = h.active_terminal_focus(cx);
    assert!(cx.update(|window, _| terminal.is_focused(window)));
    let palette = h.open(cx);
    assert!(!cx.update(|window, _| terminal.is_focused(window)));
    query(&palette, "New Tab", cx);
    assert_eq!(names(&palette, cx)[0], "New Tab");
    press("enter", cx);
    assert!(h.palette(cx).is_none());
    assert_eq!(h.titles(cx).len(), 2, "New Tab ran");
    let terminal = h.active_terminal_focus(cx);
    assert!(
        cx.update(|window, _| terminal.is_focused(window)),
        "the new tab's terminal has the keyboard"
    );
}

#[gpui::test]
fn a_click_runs_a_row(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    query(&palette, "New Tab", cx);
    let row = cx
        .debug_bounds("list-row: New Tab")
        .expect("the row is drawn");
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    flush(cx);
    assert!(h.palette(cx).is_none());
    assert_eq!(h.titles(cx).len(), 2);
}

#[gpui::test]
fn a_session_hit_connects_through_open_target_and_a_command_that_opens_a_dialog_keeps_it(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    query(&palette, "core", cx);
    press("enter", cx);
    assert!(h.palette(cx).is_none());
    assert_eq!(
        h.tabs.targets().last(),
        Some(&ConnectTarget::Saved {
            backend: BackendIdentity::Local,
            id: "s1".to_owned()
        })
    );
    assert_eq!(h.titles(cx).last().map(String::as_str), Some("core-rtr-01"));
    let terminal = h.active_terminal_focus(cx);
    assert!(cx.update(|window, _| terminal.is_focused(window)));
    // A command that opens a modal leaves the keyboard in that modal.
    let palette = h.open(cx);
    query(&palette, "Quick Connect", cx);
    press("enter", cx);
    assert!(h.palette(cx).is_none());
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.quick_connect_dialog().is_some())
    );
    press("escape", cx);
    let terminal = h.active_terminal_focus(cx);
    assert!(cx.update(|window, _| terminal.is_focused(window)));
}

#[gpui::test]
fn escape_returns_the_keyboard_to_where_it_was(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let sidebar = h
        .shell
        .read_with(cx, |shell, _| shell.sidebar())
        .expect("a sidebar");
    let handle = sidebar.read_with(cx, |sidebar, _| sidebar.focus_handle());
    cx.update(|window, app| window.focus(&handle, app));
    flush(cx);
    let _palette = h.open(cx);
    press("escape", cx);
    assert!(h.palette(cx).is_none());
    assert!(
        cx.update(|window, _| handle.is_focused(window)),
        "the sidebar"
    );
    // Running a command from the sidebar returns the keyboard there first.
    let palette = h.open(cx);
    query(&palette, "Find", cx);
    press("enter", cx);
    let find = h
        .shell
        .read_with(cx, ShellView::active_find_bar)
        .expect("a find bar");
    assert!(
        cx.update(|window, app| find.read(app).owns_focus(window, app)),
        "the find bar has the keyboard, not the terminal"
    );
}

// ----- accessibility ------------------------------------------------------------

#[gpui::test]
fn it_is_a_modal_dialog_with_a_list_of_options(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, true, cx);
    let palette = h.open(cx);
    let shown = view(&palette, cx);
    assert_eq!(shown.dialog.role, Role::Dialog);
    assert_eq!(shown.dialog.label, "Command palette");
    assert!(shown.dialog.modal);
    assert!(shown.dialog.page_hidden);
    assert_eq!(shown.list_role, Role::ListBox);
    assert_eq!(shown.list_name, "Command palette");
    assert!(shown.rows.iter().all(|row| row.role == Role::ListBoxOption));
    assert!(shown.rows.iter().all(|row| !row.name.is_empty()));
    assert_eq!(shown.rows.iter().filter(|row| row.selected).count(), 1);
    // A chord is announced with its row.
    query(&palette, "New Tab", cx);
    let row = &view(&palette, cx).rows[0];
    assert_eq!(row.shortcut, Some("Ctrl+Shift+T"));
    assert_eq!(row.group, "File");
}

#[gpui::test]
fn the_icons_are_the_buttons_icons(cx: &mut TestAppContext) {
    let _ = cx;
    assert_eq!(IconName::Command.path(), "icons/command.svg");
}

#[gpui::test]
fn the_palette_is_in_the_view_menu_on_every_skin(cx: &mut TestAppContext) {
    let _ = cx;
    for skin in SKINS {
        let tree = menu_tree(ActionSet::local_shell(skin, false), skin);
        let view = tree
            .iter()
            .find(|group| group.name == "View")
            .expect("a View menu");
        let entry = view
            .items
            .iter()
            .find(|entry| entry.action == ChromeAction::CommandPalette)
            .expect("the palette is in View");
        assert_eq!(entry.label, "Command Palette");
        assert_eq!(
            entry.accelerator,
            shortcut(ChromeAction::CommandPalette, skin)
        );
        let _ = Keystroke::parse(entry.accelerator.expect("a chord").gpui).expect("parses");
    }
}

// ----- workspace state (docs/11 M2-T14) ---------------------------------------

fn workspace_harness<'a>(
    skin: Skin,
    source: &Rc<nsn_ui::workspace_source::FakeWorkspaceSource>,
    cx: &'a mut TestAppContext,
) -> (Harness, &'a mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let shell_tabs = Rc::clone(&tabs);
    let actions = ActionSet::local_shell(skin, false)
        .with_sessions()
        .with_settings()
        .with_workspace();
    let installed = actions.clone();
    let workspace = Rc::clone(source);
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(skin, theme(skin), actions, shell_tabs, None, window, cx);
        shell.set_sessions_source(Rc::new(FakeCatalogue(catalogue())), window, cx);
        shell.set_workspace_source(workspace, window, cx);
        shell.set_served(nsn_ui::settings::Served {
            sessions: true,
            ..nsn_ui::settings::Served::default()
        });
        shell
    });
    cx.update(|_, app| {
        install_chrome(app, skin, &installed).expect("chrome installs");
        app.set_global(History::default());
    });
    flush(cx);
    (Harness { shell, tabs, skin }, cx)
}

#[gpui::test]
fn the_palette_lists_settings_rows_and_saved_layouts(cx: &mut TestAppContext) {
    let source = Rc::new(nsn_ui::workspace_source::FakeWorkspaceSource::new());
    source.seed_layout("Core site", "{}");
    source.seed_layout("Branch rollout", "{}");
    let (h, cx) = workspace_harness(Skin::Gnome, &source, cx);
    let palette = h.open(cx);
    query(&palette, "text size", cx);
    let shown = view(&palette, cx);
    let row = shown
        .rows
        .iter()
        .find(|row| row.name == "Text size")
        .expect("the setting is found");
    assert_eq!(row.group, "Settings");
    press("escape", cx);
    // Open Layout… opens the palette on the layouts alone.
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::OpenLayout, window, cx);
    });
    flush(cx);
    let palette = h.palette(cx).expect("the palette opened");
    assert_eq!(
        names(&palette, cx),
        ["Open Layout: Core site", "Open Layout: Branch rollout"]
    );
}

#[gpui::test]
fn choosing_a_command_keeps_it_for_the_next_run(cx: &mut TestAppContext) {
    let source = Rc::new(nsn_ui::workspace_source::FakeWorkspaceSource::new());
    let (h, cx) = workspace_harness(Skin::Gnome, &source, cx);
    assert_eq!(source.kept("palette.history"), None);
    let palette = h.open(cx);
    query(&palette, "New Tab", cx);
    press("enter", cx);
    let kept = source.kept("palette.history").expect("the history is kept");
    assert!(kept.contains("action:"), "{kept}");
    assert!(!kept.contains("Close Tab"), "no typed text: {kept}");
}

#[gpui::test]
fn save_layout_asks_for_a_name_and_keeps_targets_only(cx: &mut TestAppContext) {
    let source = Rc::new(nsn_ui::workspace_source::FakeWorkspaceSource::new());
    let (h, cx) = workspace_harness(Skin::Gnome, &source, cx);
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::NewTab, window, cx);
    });
    flush(cx);
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::SaveLayout, window, cx);
    });
    flush(cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.layout_name_dialog())
        .expect("the name dialog");
    let field = dialog.read_with(cx, |dialog, _| dialog.name_field());
    field.update(cx, |field, cx| field.set_text("Lab", cx));
    dialog.update_in(cx, nsn_ui::dialogs::LayoutNameDialog::submit);
    flush(cx);
    let definition = source.definition_of("Lab").expect("the layout is kept");
    assert!(definition.contains("\"tabs\""), "{definition}");
    assert!(!definition.to_lowercase().contains("password"));
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.layout_name_dialog().is_none())
    );
}

#[gpui::test]
fn the_status_line_follows_its_settings(cx: &mut TestAppContext) {
    use nsn_ui::settings::{Registry, SettingsModel, Value, keys};
    let source = Rc::new(nsn_ui::workspace_source::FakeWorkspaceSource::new());
    let (h, cx) = workspace_harness(Skin::Windows11, &source, cx);
    let actions = ActionSet::local_shell(Skin::Windows11, false)
        .with_sessions()
        .with_settings()
        .with_workspace();
    let model = cx.update(|_, app| {
        app.new(|cx| {
            SettingsModel::new(
                Rc::new(Registry::new(Skin::Windows11, &actions)),
                Some(Rc::new(FakeSettings::default())
                    as Rc<dyn nsn_ui::settings_source::SettingsSource>),
                cx,
            )
        })
    });
    h.shell
        .update(cx, |shell, cx| shell.set_settings(model.clone(), cx));
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::NewTab, window, cx);
    });
    flush(cx);
    assert!(h.shell.read_with(cx, |shell, _| shell.status_line_shown()));
    assert!(
        cx.debug_bounds("button: Settings").is_some(),
        "the Settings button"
    );
    let set = |key: &str, value: bool, cx: &mut VisualTestContext| {
        model.update(cx, |model, cx| {
            model.set(key, &Value::Bool(value), cx).expect("a setting");
        });
        flush(cx);
    };
    // The connection state alone, then the session's name too.
    let with_state = h.shell.read_with(cx, nsn_ui::shell::ShellView::status_text);
    assert!(!with_state.is_empty());
    set(keys::STATUS_CONNECTION, false, cx);
    assert_eq!(
        h.shell.read_with(cx, nsn_ui::shell::ShellView::status_text),
        ""
    );
    set(keys::STATUS_SESSION, true, cx);
    let title = h.titles(cx).last().cloned().expect("a tab");
    assert_eq!(
        h.shell.read_with(cx, nsn_ui::shell::ShellView::status_text),
        title
    );
    set(keys::STATUS_SETTINGS_BUTTON, false, cx);
    assert!(cx.debug_bounds("button: Settings").is_none());
    set(keys::STATUS_BAR, false, cx);
    assert!(!h.shell.read_with(cx, |shell, _| shell.status_line_shown()));
    assert!(cx.debug_bounds("status-line").is_none());
}

/// Settings kept in memory that announce every write, as the backend does.
#[derive(Default)]
struct FakeSettings {
    rows: RefCell<Vec<(String, String)>>,
    watchers: RefCell<Vec<nsn_ui::inbox::EventSender<Vec<String>>>>,
}

impl FakeSettings {
    fn announce(&self, keys: &[String]) {
        for watcher in self.watchers.borrow().iter() {
            watcher.send(keys.to_vec());
        }
    }
}

impl nsn_ui::settings_source::SettingsSource for FakeSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        answered(Ok(self
            .rows
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect()))
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        {
            let mut rows = self.rows.borrow_mut();
            rows.retain(|(stored, _)| stored != key);
            rows.push((key.to_owned(), value.to_owned()));
        }
        self.announce(&[key.to_owned()]);
        answered(Ok(()))
    }

    fn reset(&self, keys: Vec<String>) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .retain(|(stored, _)| !keys.contains(stored));
        self.announce(&keys);
        answered(Ok(()))
    }

    fn watch(&self, changes: nsn_ui::inbox::EventSender<Vec<String>>) {
        self.watchers.borrow_mut().push(changes);
    }
}
