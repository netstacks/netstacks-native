//! Integration tests for native window chrome and the local-shell shell.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use gpui::{
    Context, Entity, FocusHandle, Focusable, KeyUpEvent, Keystroke, Render, Role, TestAppContext,
    VisualTestContext, Window, WindowBackgroundAppearance, WindowDecorations, div, point,
    prelude::*, px,
};
use nsn_term::TerminalModel;
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{
    ActionSet, ChromeAction, Sidebar, SidebarRow, SidebarSection, TabConnectionState, TabData,
    TabStrip, TabStripEvent, install_chrome, menu_tree, shortcut, window_options,
};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::TerminalView;
use nsn_ui::widgets::Modal;

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

fn theme(skin: Skin) -> Theme {
    tokens(skin, Theme::dark())
}

/// One tab opened through `FakeSource`, driven entirely by the test.
struct FakeTab {
    model: Arc<Mutex<TerminalModel>>,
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
    assert_eq!(mac.window_background, WindowBackgroundAppearance::Blurred);
    assert_eq!(mac.window_decorations, None);
    let mac_titlebar = mac.titlebar.as_ref().expect("macOS titlebar options");
    assert!(mac_titlebar.appears_transparent);
    assert_eq!(
        mac_titlebar.traffic_light_position,
        Some(point(px(12.), px(12.)))
    );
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
            "Find",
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
        for number in 1..=9 {
            assert!(shortcut(ChromeAction::GoToTab(number), skin).is_some());
        }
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
fn tab_accessibility_has_roles_names_state_glyphs_and_close_names(cx: &mut TestAppContext) {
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
    assert_eq!(
        accessibility.tabs[0].label.as_str(),
        "Router, Local shell connected"
    );
    assert_eq!(accessibility.tabs[0].state_glyph, "✓");
    assert_eq!(accessibility.tabs[0].close_label.as_str(), "Close Router");
    assert!(!accessibility.tabs[0].selected);
    assert_eq!(accessibility.tabs[1].state_glyph, "!");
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
    cx.simulate_keystrokes("down");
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
                    div()
                        .id("focus-guard-field")
                        .role(Role::TextInput)
                        .aria_label("Modal field")
                        .track_focus(&body_field)
                        .w(px(160.))
                        .h(px(30.))
                        .into_any_element()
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
    model
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .snapshot()
        .plain_text()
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
        tab.model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .feed(b"t8-ok\r\n");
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
