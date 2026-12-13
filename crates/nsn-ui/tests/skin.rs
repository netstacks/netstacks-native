//! Integration tests for native window chrome and the local-shell shell.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use gpui::{
    Bounds, Context, Entity, FocusHandle, Focusable, KeyUpEvent, Keystroke, Render, Role,
    TestAppContext, VisualTestContext, Window, WindowBackgroundAppearance, WindowDecorations, div,
    point, prelude::*, px, size,
};
use nsn_term::{FairMutex, TerminalModel};
use nsn_ui::shell::{
    AttachedModel, ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource,
};
use nsn_ui::skin::{
    ActionSet, ChromeAction, GO_TO_TAB_COUNT, Sidebar, SidebarRow, SidebarSection,
    TabConnectionState, TabData, TabStrip, TabStripEvent, install_chrome, menu_tree, shortcut,
    window_background, window_options,
};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::TerminalView;
use nsn_ui::widgets::{ContextMenuItem, Form, IconName, MenuPlacement, Modal};

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

fn theme(skin: Skin) -> Theme {
    tokens(skin, Theme::dark())
}

/// One tab opened through `FakeSource`, driven entirely by the test.
struct FakeTab {
    model: Arc<FairMutex<TerminalModel>>,
    events: TabEventSender,
    commands: Receiver<TabCommand>,
}

/// A tab source with no threads, PTYs or sockets. The test feeds output and
/// reads writes on the GPUI foreground, so the scheduler stays deterministic.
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

#[test]
fn window_options_match_all_three_skins_on_every_host() {
    let mac = window_options(Skin::MacOs);
    // macOS and Windows ask for their window material and paint the chrome at
    // partial alpha; GNOME opens opaque and is frosted only by the desktop (docs/06 §9).
    assert_eq!(mac.window_background, WindowBackgroundAppearance::Blurred);
    assert_eq!(mac.window_decorations, None);
    let mac_titlebar = mac.titlebar.as_ref().expect("macOS titlebar options");
    assert!(mac_titlebar.appears_transparent);
    assert_eq!(
        mac_titlebar.traffic_light_position,
        Some(point(px(26.), px(27.)))
    );
    for options in [
        &mac,
        &window_options(Skin::Windows11),
        &window_options(Skin::Gnome),
    ] {
        assert_eq!(
            options.window_min_size,
            Some(gpui::size(px(640.), px(420.)))
        );
    }
    assert_eq!(
        mac_titlebar.title.as_ref().map(AsRef::as_ref),
        Some("NetStacks")
    );

    let windows = window_options(Skin::Windows11);
    assert_eq!(
        windows.window_background,
        WindowBackgroundAppearance::MicaBackdrop
    );
    assert_eq!(windows.window_decorations, None);
    let windows_titlebar = windows.titlebar.as_ref().expect("Windows titlebar options");
    assert!(windows_titlebar.appears_transparent);
    assert_eq!(windows_titlebar.traffic_light_position, None);

    let gnome = window_options(Skin::Gnome);
    assert_eq!(gnome.window_background, WindowBackgroundAppearance::Opaque);
    assert_eq!(gnome.window_decorations, Some(WindowDecorations::Client));
    let gnome_titlebar = gnome.titlebar.as_ref().expect("GNOME title options");
    assert!(!gnome_titlebar.appears_transparent);
    assert_eq!(gnome_titlebar.traffic_light_position, None);
}

#[test]
fn translucent_panels_off_makes_every_window_opaque() {
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        assert_eq!(
            window_background(skin, false),
            WindowBackgroundAppearance::Opaque
        );
    }
    for skin in [Skin::MacOs, Skin::Windows11] {
        assert_eq!(
            window_background(skin, true),
            window_options(skin).window_background
        );
    }
}

#[test]
fn gnome_is_blurred_only_when_the_desktop_frosts_it() {
    assert_eq!(
        window_background(Skin::Gnome, true),
        WindowBackgroundAppearance::Blurred
    );
    assert_eq!(
        window_background(Skin::MacOs, true),
        WindowBackgroundAppearance::Blurred
    );
    assert_eq!(
        window_background(Skin::Windows11, true),
        WindowBackgroundAppearance::MicaBackdrop
    );
    for base in [Theme::light(), Theme::dark()] {
        let opaque = tokens(Skin::Gnome, base);
        assert!(!opaque.has_material());
        // At the macOS skin's root alpha the chrome lands on the macOS chrome alpha.
        let frosted = opaque.frosted(204);
        assert!(frosted.has_material());
        assert_eq!(frosted.material, tokens(Skin::MacOs, base).material);
        // COSMIC's default Medium blur paints its windows at 0xC2.
        let cosmic = opaque.frosted(0xC2);
        assert_eq!((cosmic.material.root, cosmic.material.chrome), (0xC2, 145));
        assert!(!frosted.without_material().has_material());
    }
}

#[test]
fn chrome_alpha_follows_the_window_material() {
    for base in [Theme::light(), Theme::dark()] {
        for skin in [Skin::MacOs, Skin::Windows11] {
            let theme = tokens(skin, base);
            assert!(theme.has_material(), "{skin:?}");
            assert!(theme.material.chrome < theme.material.root, "{skin:?}");
            assert!(!theme.without_material().has_material(), "{skin:?}");
        }
        assert!(!tokens(Skin::Gnome, base).has_material());
    }
}

#[test]
fn menu_tree_has_exactly_available_menu_actions_and_no_unavailable_features() {
    for skin in SKINS {
        let actions = ActionSet::local_shell(skin, false);
        let tree = menu_tree(&actions, skin);
        let actual = tree
            .iter()
            .flat_map(|group| &group.items)
            .map(|entry| entry.action)
            .collect::<BTreeSet<_>>();
        let expected = actions.iter().collect::<BTreeSet<_>>();
        assert_eq!(actual, expected, "wrong menu actions for {skin:?}");
        assert!(!actual.contains(&ChromeAction::ToggleSidebar));

        let labels = tree
            .iter()
            .flat_map(|group| &group.items)
            .map(|entry| entry.label.as_str())
            .collect::<Vec<_>>();
        for unavailable in [
            "Quick connect",
            "Session details",
            "Host key",
            "Assistant",
            "Split",
            "Files",
            "Topology",
            "Settings",
            "Command palette",
        ] {
            assert!(!labels.contains(&unavailable), "showed {unavailable}");
        }
        for entry in tree.iter().flat_map(|group| &group.items) {
            assert_eq!(entry.accelerator, shortcut(entry.action, skin));
        }
    }

    let with_sidebar = ActionSet::local_shell(Skin::Gnome, true);
    let actions = menu_tree(&with_sidebar, Skin::Gnome)
        .into_iter()
        .flat_map(|group| group.items)
        .map(|entry| entry.action)
        .collect::<BTreeSet<_>>();
    assert!(actions.contains(&ChromeAction::ToggleSidebar));
}

#[gpui::test]
fn native_menu_installation_uses_the_same_filtered_tree(cx: &mut TestAppContext) {
    let actions = ActionSet::local_shell(Skin::Gnome, false);
    cx.update(|app| {
        install_chrome(app, Skin::Gnome, &actions).expect("static chords are valid");
        let menus = app.get_menus().expect("stored application menus");
        let native_actions = menus
            .iter()
            .flat_map(|menu| &menu.items)
            .filter_map(|item| match item {
                gpui::OwnedMenuItem::Action { action, .. } => Some(action.name()),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        assert!(native_actions.contains("netstacks::NewTab"));
        assert!(native_actions.contains("netstacks::Paste"));
        assert!(native_actions.contains("netstacks::Quit"));
        assert!(!native_actions.contains("netstacks::ToggleSidebar"));
        assert!(!native_actions.contains("netstacks::OpenMenu"));
    });
}

#[test]
fn shortcuts_match_docs_and_do_not_collide_per_skin() {
    for skin in SKINS {
        let actions = ActionSet::local_shell(skin, true);
        let mut chords = BTreeSet::new();
        let menu_control = (skin != Skin::MacOs).then_some(ChromeAction::OpenMenu);
        for action in actions.iter().chain(menu_control) {
            if let Some(chord) = shortcut(action, skin) {
                assert!(chords.insert(chord.gpui), "duplicate {chord:?} on {skin:?}");
            }
        }
    }

    assert_eq!(
        shortcut(ChromeAction::NewTab, Skin::MacOs).unwrap().gpui,
        "cmd-t"
    );
    assert_eq!(
        shortcut(ChromeAction::NewTab, Skin::Windows11)
            .unwrap()
            .gpui,
        "ctrl-t"
    );
    assert_eq!(
        shortcut(ChromeAction::NewTab, Skin::Gnome).unwrap().gpui,
        "ctrl-shift-t"
    );
    assert_eq!(
        shortcut(ChromeAction::CloseTab, Skin::MacOs).unwrap().gpui,
        "cmd-w"
    );
    assert_eq!(
        shortcut(ChromeAction::CloseTab, Skin::Windows11)
            .unwrap()
            .gpui,
        "ctrl-w"
    );
    assert_eq!(
        shortcut(ChromeAction::CloseTab, Skin::Gnome).unwrap().gpui,
        "ctrl-shift-w"
    );
    assert_eq!(
        shortcut(ChromeAction::Copy, Skin::MacOs).unwrap().gpui,
        "cmd-c"
    );
    assert_eq!(
        shortcut(ChromeAction::Copy, Skin::Windows11).unwrap().gpui,
        "ctrl-shift-c"
    );
    assert_eq!(
        shortcut(ChromeAction::Copy, Skin::Gnome).unwrap().gpui,
        "ctrl-shift-c"
    );
    assert_eq!(
        shortcut(ChromeAction::Paste, Skin::MacOs).unwrap().gpui,
        "cmd-v"
    );
    assert_eq!(
        shortcut(ChromeAction::Paste, Skin::Windows11).unwrap().gpui,
        "ctrl-shift-v"
    );
    assert_eq!(
        shortcut(ChromeAction::Paste, Skin::Gnome).unwrap().gpui,
        "ctrl-shift-v"
    );
    assert_eq!(
        shortcut(ChromeAction::NextTab, Skin::MacOs).unwrap().gpui,
        "cmd-shift-]"
    );
    assert_eq!(
        shortcut(ChromeAction::PreviousTab, Skin::MacOs)
            .unwrap()
            .gpui,
        "cmd-shift-["
    );
    assert_eq!(
        shortcut(ChromeAction::NextTab, Skin::Windows11)
            .unwrap()
            .gpui,
        "ctrl-tab"
    );
    assert_eq!(
        shortcut(ChromeAction::NextTab, Skin::Gnome).unwrap().gpui,
        "ctrl-tab"
    );
    assert_eq!(
        shortcut(ChromeAction::FullScreen, Skin::Gnome)
            .unwrap()
            .gpui,
        "f11"
    );
    assert_eq!(
        shortcut(ChromeAction::OpenMenu, Skin::Gnome).unwrap().gpui,
        "f10"
    );
    for skin in SKINS {
        for number in 1..=GO_TO_TAB_COUNT {
            assert!(shortcut(ChromeAction::GoToTab(number), skin).is_some());
        }
        // The ninth chord goes to the last tab, as in browsers (`docs/00` §16.2).
        let last = shortcut(ChromeAction::GoToLastTab, skin).expect("a chord");
        assert!(last.gpui.ends_with('9'), "{last:?}");
        assert!(shortcut(ChromeAction::GoToTab(9), skin).is_none());
    }
}

#[gpui::test]
fn tab_strip_add_navigate_close_and_last_tab_event(cx: &mut TestAppContext) {
    let (strip, cx) =
        cx.add_window_view(|_window, cx| TabStrip::new(Skin::Gnome, theme(Skin::Gnome), cx));
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let _subscription = cx.cx.update(|app| {
        app.subscribe(&strip, {
            let events = events.clone();
            move |_strip, event: &TabStripEvent, _cx| events.borrow_mut().push(*event)
        })
    });
    strip.update(cx, |strip, cx| {
        for id in 1..=3 {
            strip.add(
                TabData::new(id, format!("Shell {id}"), TabConnectionState::Connected),
                cx,
            );
        }
        assert_eq!(strip.active_id(), Some(3));
        strip.next(cx);
        assert_eq!(strip.active_id(), Some(1));
        strip.previous(cx);
        assert_eq!(strip.active_id(), Some(3));
        strip.go_to(2, cx);
        assert_eq!(strip.active_id(), Some(2));
        strip.close(2, cx);
        assert_eq!(strip.active_id(), Some(3));
        strip.close(3, cx);
        assert_eq!(strip.active_id(), Some(1));
        strip.close(1, cx);
        assert_eq!(strip.active_id(), None);
        assert_eq!(strip.tabs(), []);
    });
    assert_eq!(events.borrow().last(), Some(&TabStripEvent::LastTabClosed));
}

#[gpui::test]
fn tab_accessibility_has_roles_names_state_icons_and_close_names(cx: &mut TestAppContext) {
    let (strip, cx) =
        cx.add_window_view(|_window, cx| TabStrip::new(Skin::MacOs, theme(Skin::MacOs), cx));
    strip.update(cx, |strip, cx| {
        strip.add(TabData::new(7, "Router", TabConnectionState::Connected), cx);
        strip.add(TabData::new(8, "Switch", TabConnectionState::Failed), cx);
    });
    let accessibility = strip.read_with(cx, |strip, _cx| strip.accessibility());
    assert_eq!(accessibility.role, Role::TabList);
    assert_eq!(accessibility.label.as_str(), "Terminal tabs");
    assert_eq!(accessibility.tabs.len(), 2);
    assert_eq!(accessibility.tabs[0].role, Role::Tab);
    assert_eq!(accessibility.tabs[0].label.as_str(), "Router, Connected");
    assert_eq!(accessibility.tabs[0].state_icon, IconName::Ok);
    assert_eq!(accessibility.tabs[0].close_label.as_str(), "Close Router");
    assert!(!accessibility.tabs[0].selected);
    assert_eq!(accessibility.tabs[1].state_icon, IconName::Error);
    assert!(accessibility.tabs[1].selected);
}

fn fake_sections() -> Vec<SidebarSection> {
    vec![SidebarSection::new(
        "sessions",
        "Sessions",
        vec![
            SidebarRow::new("folder", "Production")
                .with_children(vec![SidebarRow::new("router", "core-rtr-01")])
                .expanded(true),
            SidebarRow::new("lab", "Lab"),
        ],
    )]
}

#[gpui::test]
fn empty_sidebar_is_hidden_and_fake_rows_form_a_tree(cx: &mut TestAppContext) {
    let (sidebar, cx) = cx.add_window_view(|_window, cx| {
        Sidebar::new(Skin::Gnome, Vec::new(), theme(Skin::Gnome), cx)
    });
    assert!(!sidebar.read_with(cx, |sidebar, _cx| sidebar.has_rows()));
    assert!(
        !sidebar
            .read_with(cx, |sidebar, _cx| sidebar.accessibility())
            .visible
    );

    sidebar.update(cx, |sidebar, cx| sidebar.set_sections(fake_sections(), cx));
    let initial = sidebar.read_with(cx, |sidebar, _cx| sidebar.accessibility());
    assert!(initial.visible);
    assert_eq!(initial.role, Role::Tree);
    assert_eq!(initial.label.as_str(), "Navigation");
    assert_eq!(initial.rows.len(), 3);
    assert!(initial.rows.iter().all(|row| row.role == Role::TreeItem));
    assert_eq!(initial.rows[0].label.as_str(), "Production");
    assert_eq!(initial.rows[0].expanded, Some(true));
    assert_eq!(initial.rows[1].label.as_str(), "core-rtr-01");
    assert_eq!(initial.rows[1].level, 2);
    assert_eq!(initial.rows[2].level, 1);

    sidebar.update(cx, |sidebar, cx| {
        sidebar.select("router", cx);
        sidebar.toggle("folder", cx);
    });
    let collapsed = sidebar.read_with(cx, |sidebar, _cx| sidebar.accessibility());
    assert_eq!(collapsed.rows.len(), 2);
    assert_eq!(collapsed.rows[0].expanded, Some(false));
    assert_eq!(
        sidebar
            .read_with(cx, |sidebar, _cx| sidebar.selected().cloned())
            .map(|id| id.to_string()),
        Some("router".to_owned())
    );
}

#[gpui::test]
fn shell_hamburger_and_f10_open_the_gnome_menu(cx: &mut TestAppContext) {
    let actions = ActionSet::local_shell(Skin::Gnome, false);
    cx.update(|app| install_chrome(app, Skin::Gnome, &actions).expect("valid keymap"));
    let (shell, cx) = cx.add_window_view(|window, cx| {
        ShellView::new(
            Skin::Gnome,
            theme(Skin::Gnome),
            actions,
            Rc::new(FakeSource::default()),
            None,
            window,
            cx,
        )
    });
    cx.focus(&shell);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::OpenMenu, window, cx);
    });
    assert!(shell.read_with(cx, ShellView::is_menu_open));
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::OpenMenu, window, cx);
    });
    assert!(!shell.read_with(cx, ShellView::is_menu_open));

    cx.simulate_keystrokes("f10");
    assert!(shell.read_with(cx, ShellView::is_menu_open));
}

#[gpui::test]
fn a_click_on_the_menu_button_closes_the_open_menu(cx: &mut TestAppContext) {
    let actions = ActionSet::local_shell(Skin::Gnome, false);
    cx.update(|app| install_chrome(app, Skin::Gnome, &actions).expect("valid keymap"));
    let (shell, cx) = cx.add_window_view(|window, cx| {
        ShellView::new(
            Skin::Gnome,
            theme(Skin::Gnome),
            actions,
            Rc::new(FakeSource::default()),
            None,
            window,
            cx,
        )
    });
    cx.focus(&shell);
    cx.run_until_parked();
    let button = cx
        .debug_bounds("button: Application menu")
        .expect("the menu button is drawn")
        .center();
    cx.simulate_click(button, gpui::Modifiers::none());
    assert!(shell.read_with(cx, ShellView::is_menu_open));
    cx.simulate_click(button, gpui::Modifiers::none());
    assert!(
        !shell.read_with(cx, ShellView::is_menu_open),
        "the press closes it and the click does not open it again"
    );
    cx.simulate_click(button, gpui::Modifiers::none());
    assert!(shell.read_with(cx, ShellView::is_menu_open));
}

#[gpui::test]
fn gnome_tabs_share_the_header_and_new_tab_follows_them(cx: &mut TestAppContext) {
    let actions = ActionSet::local_shell(Skin::Gnome, false);
    cx.update(|app| install_chrome(app, Skin::Gnome, &actions).expect("valid keymap"));
    let (shell, cx) = cx.add_window_view(|window, cx| {
        ShellView::new(
            Skin::Gnome,
            theme(Skin::Gnome),
            actions,
            Rc::new(FakeSource::default()),
            None,
            window,
            cx,
        )
    });
    cx.focus(&shell);
    cx.run_until_parked();
    let header = cx.debug_bounds("gnome-header").expect("the header bar");
    let strip = shell.read_with(cx, |shell, _| shell.tab_strip());
    let count = |cx: &mut VisualTestContext| strip.read_with(cx, |strip, _| strip.tabs().len());
    let before = count(cx);
    let plus = cx
        .debug_bounds("button: New Tab")
        .expect("New Tab follows the tabs");
    assert!(header.contains(&plus.center()), "in the header bar");
    let first = strip.read_with(cx, |strip, _| strip.tabs()[0].id);
    let tab = cx
        .debug_bounds(Box::leak(format!("terminal-tab-{first}").into_boxed_str()))
        .expect("the first tab");
    assert!(header.contains(&tab.center()), "the tabs sit in the header");
    assert!(tab.right() <= plus.left(), "New Tab comes after the tabs");
    // A press on a tab is the tab's, not the header's window move (the test
    // window panics on a move).
    cx.simulate_click(tab.center(), gpui::Modifiers::none());
    cx.simulate_click(plus.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(count(cx), before + 1);
}

#[gpui::test]
fn windows_alt_opens_the_command_overflow(cx: &mut TestAppContext) {
    let actions = ActionSet::local_shell(Skin::Windows11, false);
    cx.update(|app| install_chrome(app, Skin::Windows11, &actions).expect("valid keymap"));
    let (shell, cx) = cx.add_window_view(|window, cx| {
        ShellView::new(
            Skin::Windows11,
            theme(Skin::Windows11),
            actions,
            Rc::new(FakeSource::default()),
            None,
            window,
            cx,
        )
    });
    cx.focus(&shell);
    cx.simulate_keystrokes("alt");
    assert!(shell.read_with(cx, ShellView::is_menu_open));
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

fn shell_window(cx: &mut TestAppContext) -> (Entity<ShellView>, &mut VisualTestContext) {
    cx.add_window_view(|window, cx| {
        ShellView::new(
            Skin::Gnome,
            theme(Skin::Gnome),
            ActionSet::local_shell(Skin::Gnome, false),
            Rc::new(FakeSource::default()),
            None,
            window,
            cx,
        )
    })
}

fn active_terminal(shell: &Entity<ShellView>, cx: &mut VisualTestContext) -> Entity<TerminalView> {
    shell.read_with(cx, |shell, cx| {
        shell.active_terminal(cx).expect("an active terminal")
    })
}

fn assert_terminal_focused(terminal: &Entity<TerminalView>, cx: &mut VisualTestContext) {
    cx.update(|window, app| {
        let focus = terminal.read(app).focus_handle(app);
        assert!(
            focus.is_focused(window),
            "terminal did not have keyboard focus"
        );
    });
}

fn assert_active_terminal_focused(shell: &Entity<ShellView>, cx: &mut VisualTestContext) {
    let terminal = active_terminal(shell, cx);
    assert_terminal_focused(&terminal, cx);
}

#[gpui::test]
fn window_open_and_new_tab_focus_the_active_terminal(cx: &mut TestAppContext) {
    let (shell, cx) = shell_window(cx);
    flush(cx);
    let first = active_terminal(&shell, cx);
    assert_terminal_focused(&first, cx);

    shell.update_in(cx, |shell, window, cx| {
        shell.new_local_tab(None, window, cx);
    });
    flush(cx);
    let second = active_terminal(&shell, cx);
    assert_ne!(first, second);
    assert_terminal_focused(&second, cx);
}

#[gpui::test]
fn every_tab_selection_path_and_active_close_focus_the_surviving_terminal(cx: &mut TestAppContext) {
    let (shell, cx) = shell_window(cx);
    let first = active_terminal(&shell, cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.new_local_tab(None, window, cx);
    });
    let second = active_terminal(&shell, cx);

    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::NextTab, window, cx);
    });
    assert_terminal_focused(&first, cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::PreviousTab, window, cx);
    });
    assert_terminal_focused(&second, cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::GoToTab(1), window, cx);
    });
    assert_terminal_focused(&first, cx);

    let strip = shell.read_with(cx, |shell, _cx| shell.tab_strip());
    let second_id = strip.read_with(cx, |strip, _cx| strip.tabs()[1].id);
    strip.update(cx, |strip, cx| strip.select(second_id, cx));
    assert_terminal_focused(&second, cx);

    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::CloseTab, window, cx);
    });
    flush(cx);
    assert_terminal_focused(&first, cx);
    assert_active_terminal_focused(&shell, cx);
}

#[gpui::test]
fn menu_selection_restores_terminal_focus_but_escape_restores_the_anchor(cx: &mut TestAppContext) {
    let (shell, cx) = shell_window(cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::OpenMenu, window, cx);
    });
    flush(cx);
    cx.simulate_keystrokes("down right");
    press_enter(cx);

    assert!(!shell.read_with(cx, ShellView::is_menu_open));
    assert_active_terminal_focused(&shell, cx);

    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::OpenMenu, window, cx);
    });
    flush(cx);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(!shell.read_with(cx, ShellView::is_menu_open));
    let anchor = shell.read_with(cx, ShellView::menu_anchor_focus_handle);
    cx.update(|window, _app| assert!(anchor.is_focused(window)));
}

struct ModalFocusFixture {
    shell: Entity<ShellView>,
    modal: Entity<Modal>,
    field: FocusHandle,
    opener: FocusHandle,
}

impl ModalFocusFixture {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shell = cx.new(|shell_cx| {
            ShellView::new(
                Skin::Gnome,
                theme(Skin::Gnome),
                ActionSet::local_shell(Skin::Gnome, false),
                Rc::new(FakeSource::default()),
                None,
                window,
                shell_cx,
            )
        });
        let field = cx.focus_handle().tab_stop(true);
        let body_field = field.clone();
        let registered_field = body_field.clone();
        let modal = cx.new(|modal_cx| {
            Modal::new(
                "focus-guard",
                "Focus guard",
                "Close",
                move |_, _| {
                    Form::new().custom(
                        div()
                            .id("focus-guard-field")
                            .role(Role::TextInput)
                            .aria_label("Modal field")
                            .track_focus(&body_field)
                            .w(px(160.))
                            .h(px(30.)),
                    )
                },
                theme(Skin::Gnome),
                modal_cx,
            )
            .with_focusable(registered_field)
        });
        Self {
            shell,
            modal,
            field,
            opener: cx.focus_handle().tab_stop(true),
        }
    }
}

impl Render for ModalFocusFixture {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self
            .modal
            .read(cx)
            .inert_page("focus-guard-page", "Page", self.shell.clone());
        div().size_full().child(page).child(self.modal.clone())
    }
}

#[gpui::test]
fn tab_changes_do_not_steal_focus_from_an_open_modal(cx: &mut TestAppContext) {
    let (fixture, cx) = cx.add_window_view(ModalFocusFixture::new);
    let (shell, modal, field, opener) = fixture.read_with(cx, |fixture, _cx| {
        (
            fixture.shell.clone(),
            fixture.modal.clone(),
            fixture.field.clone(),
            fixture.opener.clone(),
        )
    });
    modal.update_in(cx, |modal, window, cx| {
        modal.open(&opener, window, cx);
    });
    flush(cx);
    cx.update(|window, _app| assert!(field.is_focused(window)));

    shell.update_in(cx, |shell, window, cx| {
        shell.new_local_tab(None, window, cx);
        shell.perform(ChromeAction::NextTab, window, cx);
        shell.perform(ChromeAction::CloseTab, window, cx);
    });
    flush(cx);
    cx.update(|window, _app| assert!(field.is_focused(window)));
}

fn terminal_text(
    terminal: &gpui::Entity<nsn_ui::views::TerminalView>,
    cx: &mut VisualTestContext,
) -> String {
    let model = terminal.read_with(cx, |terminal, _cx| terminal.model());
    model.lock().snapshot().plain_text()
}

#[gpui::test]
fn tab_source_output_reaches_the_model_and_writes_reach_the_source(cx: &mut TestAppContext) {
    let source = Rc::new(FakeSource::default());
    let shell_source = source.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            Skin::Gnome,
            theme(Skin::Gnome),
            ActionSet::local_shell(Skin::Gnome, false),
            shell_source,
            None,
            window,
            cx,
        )
    });
    let terminal = shell.read_with(cx, |shell, cx| {
        shell.active_terminal(cx).expect("initial tab")
    });
    {
        let tabs = source.tabs.borrow();
        let tab = tabs.first().expect("the shell opened one tab");
        tab.model.lock().feed(b"t8-ok\r\n");
        assert!(tab.events.send(TabEvent::Running));
        assert!(tab.events.send(TabEvent::Output));
    }
    flush(cx);
    let output = terminal_text(&terminal, cx);
    assert!(output.contains("t8-ok"), "terminal output was {output:?}");

    cx.simulate_input("a");
    flush(cx);
    let tabs = source.tabs.borrow();
    let wrote = tabs[0]
        .commands
        .try_iter()
        .any(|command| matches!(command, TabCommand::Write(bytes) if bytes == b"a"));
    assert!(wrote, "typed input reaches the source");
}

/// The five built-in presets, read only.
struct FakePresets;

fn built_in(id: &str, name: &str, steps: &[&str], auto_for: &[&str]) -> nsn_core::PastePreset {
    let own = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
    nsn_core::PastePreset {
        id: id.to_owned(),
        name: name.to_owned(),
        steps: own(steps),
        auto_for: own(auto_for),
        built_in: true,
    }
}

fn answered_ok<T: Send + 'static>(value: T) -> nsn_ui::sessions_source::SourceReply<T> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    assert!(sender.send(Ok(value)).is_ok());
    receiver
}

impl nsn_ui::paste_presets_source::PastePresetsSource for FakePresets {
    fn list(&self) -> nsn_ui::sessions_source::SourceReply<Vec<nsn_core::PastePreset>> {
        answered_ok(vec![
            built_in(
                "ios-clean",
                "IOS clean paste",
                &[
                    "normalize-lf",
                    "strip-trailing-ws",
                    "collapse-blank-lines",
                    "strip-comments",
                ],
                &["cisco-ios"],
            ),
            built_in("linux-shell", "Linux shell", &["normalize-lf"], &["linux"]),
            built_in("raw", "Raw", &[], &[]),
        ])
    }

    fn save(
        &self,
        _id: Option<&str>,
        _draft: nsn_backend::PastePresetDraft,
    ) -> nsn_ui::sessions_source::SourceReply<()> {
        answered_ok(())
    }

    fn delete(&self, _id: &str) -> nsn_ui::sessions_source::SourceReply<()> {
        answered_ok(())
    }

    fn restore_built_ins(&self) -> nsn_ui::sessions_source::SourceReply<()> {
        answered_ok(())
    }
}
/// Open a shell on a fake source and return the pieces the find, copy and paste tests drive.
fn fake_shell(
    skin: Skin,
    cx: &mut TestAppContext,
) -> (Entity<ShellView>, Rc<FakeSource>, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let shell_source = source.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            skin,
            theme(skin),
            ActionSet::local_shell(skin, false),
            shell_source,
            None,
            window,
            cx,
        );
        shell.set_paste_presets_source(Rc::new(FakePresets), window, cx);
        shell
    });
    (shell, source, cx)
}

fn feed_tab(source: &FakeSource, bytes: &[u8]) {
    let tabs = source.tabs.borrow();
    let tab = tabs.first().expect("the shell opened one tab");
    tab.model.lock().feed(bytes);
    assert!(tab.events.send(TabEvent::Output));
}

fn written(source: &FakeSource) -> Vec<Vec<u8>> {
    source.tabs.borrow()[0]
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

fn set_clipboard(text: &str, cx: &mut VisualTestContext) {
    let text = text.to_owned();
    cx.update(|_, app| app.write_to_clipboard(gpui::ClipboardItem::new_string(text)));
}

fn clipboard_text(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()))
}

#[gpui::test]
fn find_navigates_matches_and_reports_the_count(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(Skin::Gnome, cx);
    feed_tab(&source, b"alpha beta alpha\r\nbeta alpha");
    flush(cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Find, window, cx);
    });
    flush(cx);
    let find = shell.read_with(cx, |shell, cx| shell.active_find_bar(cx).expect("find bar"));
    assert!(find.read_with(cx, |find, _| find.is_open()));
    cx.update(|window, app| {
        assert!(find.read(app).field_focus_handle(app).is_focused(window));
    });

    cx.simulate_input("alpha");
    flush(cx);
    let state = find.read_with(cx, |find, _| find.state());
    assert_eq!(state.match_count, 3);
    assert_eq!(state.current, Some(0), "typing selects the first match");
    assert_eq!(state.label(), "1 of 3");

    let step = |forward: bool, cx: &mut VisualTestContext| {
        find.update(cx, |find, cx| find.step(forward, cx));
        flush(cx);
        find.read_with(cx, |find, cx| {
            let _ = find.query(cx);
            find.state()
        })
    };
    assert_eq!(step(true, cx).current, Some(1));
    assert_eq!(step(true, cx).current, Some(2));
    assert_eq!(step(true, cx).current, Some(0), "next wraps");
    assert_eq!(step(false, cx).current, Some(2), "previous wraps");

    cx.simulate_keystrokes("backspace");
    flush(cx);
    assert_eq!(
        find.read_with(cx, |find, cx| find.query(cx).to_owned()),
        "alph"
    );

    find.update(cx, |find, cx| {
        find.set_query("ALPHA", cx);
    });
    flush(cx);
    assert_eq!(find.read_with(cx, |find, _| find.state().match_count), 3);
    find.update(cx, nsn_ui::views::FindBar::toggle_case);
    flush(cx);
    assert_eq!(
        find.read_with(cx, |find, _| find.state().label()),
        "No matches"
    );
    find.update(cx, |find, cx| {
        find.toggle_case(cx);
        find.set_query("al.ha", cx);
    });
    flush(cx);
    assert_eq!(find.read_with(cx, |find, _| find.state().match_count), 0);
    find.update(cx, nsn_ui::views::FindBar::toggle_regex);
    flush(cx);
    assert_eq!(find.read_with(cx, |find, _| find.state().match_count), 3);
    find.update(cx, |find, cx| find.set_query("(", cx));
    flush(cx);
    assert_eq!(
        find.read_with(cx, |find, _| find.state().label()),
        "Invalid regular expression"
    );
}

#[gpui::test]
fn escape_closes_find_clears_highlights_and_focuses_the_terminal(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(Skin::MacOs, cx);
    feed_tab(&source, b"needle in hay");
    flush(cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Find, window, cx);
    });
    flush(cx);
    cx.simulate_input("needle");
    flush(cx);
    let terminal = active_terminal(&shell, cx);
    let model = terminal.read_with(cx, |terminal, _| terminal.model());
    assert!(model.lock().search_pattern().is_some());

    cx.simulate_keystrokes("escape");
    flush(cx);
    let find = shell.read_with(cx, |shell, cx| shell.active_find_bar(cx).expect("find bar"));
    assert!(!find.read_with(cx, |find, _| find.is_open()));
    assert_terminal_focused(&terminal, cx);
    assert!(model.lock().search_pattern().is_none());
}

#[gpui::test]
fn copy_places_the_selection_text_on_the_clipboard(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(Skin::Windows11, cx);
    feed_tab(&source, b"alpha beta");
    flush(cx);
    set_clipboard("old", cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Copy, window, cx);
    });
    flush(cx);
    assert_eq!(
        clipboard_text(cx).as_deref(),
        Some("old"),
        "copy without a selection leaves the clipboard alone"
    );

    let terminal = active_terminal(&shell, cx);
    let model = terminal.read_with(cx, |terminal, _| terminal.model());
    {
        let mut model = model.lock();
        model.select_click(0, 0, 1, nsn_term::SelectionSide::Left);
        model.update_selection(4, 0, nsn_term::SelectionSide::Right);
    }
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Copy, window, cx);
    });
    flush(cx);
    assert_eq!(clipboard_text(cx).as_deref(), Some("alpha"));
}

#[gpui::test]
fn a_single_line_pastes_directly_without_the_modal(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(Skin::Gnome, cx);
    set_clipboard("ls -la", cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Paste, window, cx);
    });
    flush(cx);
    assert_eq!(written(&source), vec![b"ls -la".to_vec()]);
    assert!(
        shell
            .read_with(cx, |shell, _| shell.paste_review())
            .is_none()
    );
    let modal = shell.read_with(cx, |shell, _| shell.paste_modal());
    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
}

fn open_paste_review(
    shell: &Entity<ShellView>,
    action: ChromeAction,
    text: &str,
    cx: &mut VisualTestContext,
) -> Entity<Modal> {
    set_clipboard(text, cx);
    shell.update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
    flush(cx);
    let modal = shell.read_with(cx, |shell, _| shell.paste_modal());
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    modal
}

#[gpui::test]
fn two_lines_open_the_review_with_cancel_focused_and_enter_on_cancel_sends_nothing(
    cx: &mut TestAppContext,
) {
    let (shell, source, cx) = fake_shell(Skin::Gnome, cx);
    let modal = open_paste_review(&shell, ChromeAction::Paste, "echo a  \necho b\n", cx);
    let initial = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(initial.is_focused(window), "Cancel is focused"));
    let review = shell
        .read_with(cx, |shell, _| shell.paste_review())
        .expect("review state");
    assert_eq!(review.line_count(), 2);
    assert_eq!(review.cleaned(), "echo a  \necho b\n");

    press_enter(cx);
    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
    assert!(written(&source).is_empty(), "Enter on Cancel sends nothing");
    assert!(
        shell
            .read_with(cx, |shell, _| shell.paste_review())
            .is_none()
    );
    assert_active_terminal_focused(&shell, cx);
}

#[gpui::test]
fn choosing_a_preset_changes_the_preview_and_confirm_sends_the_encoded_bytes(
    cx: &mut TestAppContext,
) {
    let (shell, source, cx) = fake_shell(Skin::Gnome, cx);
    let text = "echo a  \necho b\n";
    let _modal = open_paste_review(&shell, ChromeAction::Paste, text, cx);
    let cleaned = |cx: &mut VisualTestContext| {
        shell
            .read_with(cx, |shell, _| shell.paste_review())
            .expect("review state")
            .cleaned()
    };
    // No flavour names a preset, so the review starts on Raw.
    assert_eq!(cleaned(cx), text);
    let picker = shell.read_with(cx, |shell, _| shell.paste_picker());
    assert_eq!(
        picker.read_with(cx, |picker, _| picker.selected().to_owned()),
        "raw"
    );

    // Shift+Tab from Cancel reaches the picker; Enter opens its list.
    cx.simulate_keystrokes("shift-tab");
    flush(cx);
    let anchor = cx.update(|_, app| picker.read(app).focus_handle(app));
    cx.update(|window, _| assert!(anchor.is_focused(window), "the picker is focused"));
    press_enter(cx);
    assert!(picker.read_with(cx, |picker, cx| picker.popover().read(cx).is_open()));
    cx.simulate_keystrokes("escape");
    flush(cx);

    picker.update(cx, |picker, cx| picker.choose("ios-clean", cx));
    flush(cx);
    assert_eq!(cleaned(cx), "echo a\necho b");
    picker.update(cx, |picker, cx| picker.choose("raw", cx));
    flush(cx);
    assert_eq!(cleaned(cx), text, "Raw gives the text as copied");
    picker.update(cx, |picker, cx| picker.choose("linux-shell", cx));
    flush(cx);

    // Picker, Cancel, Paste: Tab twice from the picker reaches Paste.
    for _ in 0..2 {
        cx.simulate_keystrokes("tab");
        flush(cx);
    }
    press_enter(cx);
    assert_eq!(written(&source), vec![b"echo a  \recho b\r".to_vec()]);
    assert!(
        shell
            .read_with(cx, |shell, _| shell.paste_review())
            .is_none()
    );
    assert_active_terminal_focused(&shell, cx);
}

#[gpui::test]
fn confirm_uses_bracketed_paste_when_the_device_asked_for_it(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(Skin::MacOs, cx);
    feed_tab(&source, b"\x1b[?2004h");
    flush(cx);
    let _modal = open_paste_review(&shell, ChromeAction::Paste, "one\ntwo\n", cx);
    cx.simulate_keystrokes("tab");
    flush(cx);
    press_enter(cx);
    assert_eq!(
        written(&source),
        vec![b"\x1b[200~one\ntwo\n\x1b[201~".to_vec()]
    );
}

#[gpui::test]
fn raw_paste_skips_the_presets_but_not_the_modal(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(Skin::Windows11, cx);
    let text = "echo a  \necho b\n";
    let _modal = open_paste_review(&shell, ChromeAction::PasteRaw, text, cx);
    let review = shell
        .read_with(cx, |shell, _| shell.paste_review())
        .expect("review state");
    assert_eq!(review.preset.as_deref(), Some("raw"));
    assert_eq!(review.cleaned(), text);
    cx.simulate_keystrokes("tab");
    flush(cx);
    press_enter(cx);
    assert_eq!(written(&source), vec![b"echo a  \recho b\r".to_vec()]);

    set_clipboard("pwd", cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::PasteRaw, window, cx);
    });
    flush(cx);
    assert_eq!(
        written(&source),
        vec![b"pwd".to_vec()],
        "one line is direct"
    );
}

#[test]
fn find_and_paste_shortcuts_follow_the_skin_table() {
    let gpui = |action, skin| shortcut(action, skin).expect("a chord").gpui;
    assert_eq!(gpui(ChromeAction::Find, Skin::MacOs), "cmd-f");
    assert_eq!(gpui(ChromeAction::Find, Skin::Windows11), "ctrl-f");
    assert_eq!(gpui(ChromeAction::Find, Skin::Gnome), "ctrl-shift-f");
    assert_eq!(gpui(ChromeAction::PasteRaw, Skin::MacOs), "cmd-shift-v");
    assert_eq!(
        gpui(ChromeAction::PasteRaw, Skin::Gnome),
        "ctrl-alt-shift-v"
    );
    for skin in SKINS {
        let tree = menu_tree(ActionSet::local_shell(skin, false), skin);
        let edit = tree
            .iter()
            .find(|group| group.name == "Edit")
            .expect("Edit menu");
        let labels = edit
            .items
            .iter()
            .map(|entry| entry.label.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            ["Cut", "Copy", "Paste", "Paste Raw", "Select All", "Find"]
        );
    }
}

#[gpui::test]
fn an_attached_session_model_replaces_the_placeholder_and_is_what_renders(cx: &mut TestAppContext) {
    let (shell, source, cx) = fake_shell(Skin::Gnome, cx);
    let terminal = shell.read_with(cx, |shell, cx| {
        shell.active_terminal(cx).expect("initial tab")
    });
    // A backend creates its own model; the tab shows it once it is attached.
    let session_model = Arc::new(FairMutex::new(TerminalModel::new(80, 24, 100)));
    session_model.lock().feed(b"from-the-session\r\n");
    {
        let tabs = source.tabs.borrow();
        let tab = tabs.first().expect("the shell opened one tab");
        assert!(
            tab.events
                .send(TabEvent::Attached(AttachedModel(session_model.clone())))
        );
        assert!(tab.events.send(TabEvent::Output));
    }
    flush(cx);
    let attached = terminal.read_with(cx, |terminal, _cx| terminal.model());
    assert!(Arc::ptr_eq(&attached, &session_model));
    let output = terminal_text(&terminal, cx);
    assert!(
        output.contains("from-the-session"),
        "terminal output was {output:?}"
    );
}

#[gpui::test]
fn the_application_menu_cascades_by_keyboard(cx: &mut TestAppContext) {
    let (shell, cx) = shell_window(cx);
    flush(cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::OpenMenu, window, cx);
    });
    flush(cx);
    let menu = shell.read_with(cx, |shell, _| shell.application_menu());
    // Nothing is highlighted until a key moves it; Down then Right reaches
    // the first group's first entry.
    cx.simulate_keystrokes("down right");
    flush(cx);
    let levels = menu.read_with(cx, |menu, _| menu.accessibility().levels);
    assert_eq!(levels.len(), 2, "a submenu is open");
    assert!(levels[0][0].highlighted);
    assert_eq!(levels[0][0].submenu, Some(true));
    assert!(levels[1].iter().any(|item| item.highlighted));
    // Expanding a group by name shows its entries too.
    menu.update(cx, |menu, cx| assert!(menu.expand("File", cx)));
    flush(cx);
    assert_eq!(menu.read_with(cx, |menu, _| menu.panel_bounds().len()), 2);
    cx.simulate_keystrokes("escape escape");
    flush(cx);
    assert!(!shell.read_with(cx, ShellView::is_menu_open));
}

#[gpui::test]
fn a_menu_under_a_button_at_the_right_edge_stays_in_the_window(cx: &mut TestAppContext) {
    let (shell, cx) = shell_window(cx);
    flush(cx);
    let viewport = cx.update(|window, _| window.viewport_size());
    let button = Bounds::new(
        point(viewport.width - px(40.), px(4.)),
        size(px(32.), px(32.)),
    );
    let menu = shell.read_with(cx, |shell, _| shell.application_menu());
    let items = vec![ContextMenuItem::submenu(
        "File",
        "File",
        [ContextMenuItem::entry(
            "open",
            "Open the long entry",
            |_, _| {},
        )],
    )];
    cx.update(|window, app| {
        menu.update(app, |menu, cx| {
            menu.open(
                "Application menu",
                items,
                MenuPlacement::Below(button),
                window,
                cx,
            );
            assert!(menu.expand("File", cx));
        });
    });
    flush(cx);
    let panels = menu.read_with(cx, |menu, _| menu.panel_bounds());
    assert_eq!(panels.len(), 2);
    for bounds in &panels {
        assert!(bounds.left() >= px(0.) && bounds.right() <= viewport.width);
    }
    let (menu_panel, submenu) = (panels[0], panels[1]);
    assert!(
        (submenu.right() - menu_panel.left()).abs() <= px(2.),
        "with no room on the right the submenu opens on the menu's left: {menu_panel:?} {submenu:?}"
    );
    assert!(
        submenu.top() >= menu_panel.top() - px(8.) && submenu.top() < menu_panel.bottom(),
        "level with the row that opened it: {menu_panel:?} {submenu:?}"
    );
}
