//! M1-T8c: icons, titles, tab close, window background, focus and contrast.
//!
//! Every test runs on fakes: no threads, PTYs or sockets.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};

use gpui::{
    AssetSource, Bounds, Entity, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels,
    TestAppContext, VisualTestContext, WindowOptions,
};
use nsn_core::{BackendIdentity, ConnectTarget};
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome, native_menu_bar};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::{Assets, IconName};
use nsn_ui::workspace::{Services, Workspace};

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

/// One tab opened through `FakeSource`, driven by the test.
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
    fn send(&self, index: usize, event: TabEvent) {
        assert!(self.tabs.borrow()[index].events.send(event));
    }

    fn typed(&self, index: usize) -> Vec<u8> {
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
            .flatten()
            .collect()
    }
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

fn shell(
    skin: Skin,
    cx: &mut TestAppContext,
) -> (Entity<ShellView>, Rc<FakeSource>, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let shell_source = Rc::clone(&source);
    cx.update(|app| {
        install_chrome(app, skin, &ActionSet::local_shell(skin, false)).expect("chrome");
    });
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            skin,
            tokens(skin, Theme::dark()),
            ActionSet::local_shell(skin, false),
            shell_source,
            None,
            window,
            cx,
        )
    });
    flush(cx);
    (shell, source, cx)
}

fn titles(shell: &Entity<ShellView>, cx: &mut VisualTestContext) -> Vec<String> {
    shell.read_with(cx, |shell, cx| {
        shell
            .tab_strip()
            .read(cx)
            .tabs()
            .iter()
            .map(|tab| tab.title.to_string())
            .collect()
    })
}

fn center(bounds: Bounds<Pixels>) -> gpui::Point<Pixels> {
    bounds.center()
}

// ----- icons ------------------------------------------------------------------

#[test]
fn every_icon_is_an_authored_stroke_svg_served_by_the_assets() {
    let listed = Assets.list("icons/").expect("the icon list");
    assert_eq!(listed.len(), IconName::ALL.len());
    for icon in IconName::ALL {
        let bytes = Assets
            .load(icon.path())
            .expect("loading never fails")
            .unwrap_or_else(|| panic!("{icon:?} has no asset"));
        let svg = std::str::from_utf8(&bytes).expect("UTF-8 SVG");
        assert!(svg.starts_with("<svg"), "{icon:?}");
        assert!(svg.contains(r#"viewBox="0 0 16 16""#), "{icon:?}");
        assert!(svg.contains(r#"stroke-linecap="round""#), "{icon:?}");
        assert!(listed.iter().any(|path| path.as_ref() == icon.path()));
    }
    assert!(Assets.load("icons/none.svg").expect("no error").is_none());
}

#[gpui::test]
fn icon_buttons_are_drawn_with_their_accessible_names(cx: &mut TestAppContext) {
    for skin in SKINS {
        let (_shell, _source, cx) = shell(skin, cx);
        let mut names = vec![
            "button: New Tab",
            "button: Session details",
            "button: Split",
            // The active tab's close button.
            "button: Close Local shell",
        ];
        match skin {
            Skin::MacOs => {
                names.push("button: Find");
                if !native_menu_bar() {
                    names.push("button: Application menu");
                }
            }
            Skin::Windows11 => names.extend([
                "button: Minimize",
                "button: Maximize",
                "button: Close Window",
                "button: Application menu",
            ]),
            Skin::Gnome => names.push("button: Application menu"),
        }
        for name in names {
            assert!(cx.debug_bounds(name).is_some(), "{skin:?}: {name} is drawn");
        }
    }
}

// ----- titles -----------------------------------------------------------------

#[gpui::test]
fn a_local_shell_is_named_by_its_folder_from_osc7_or_its_title(cx: &mut TestAppContext) {
    let (shell, source, cx) = shell(Skin::MacOs, cx);
    assert_eq!(titles(&shell, cx), ["Local shell"]);
    source.send(0, TabEvent::Running);

    // The title's user@host prefix is taken off; the tab shows the last folder.
    source.send(
        0,
        TabEvent::Title("cwdavis@DNWLHW5C:~/src/netstacks-native".to_owned()),
    );
    flush(cx);
    assert_eq!(titles(&shell, cx), ["Local shell \u{b7} netstacks-native"]);

    // An OSC 7 report wins over the title, and the subtitle has the whole path.
    source.send(
        0,
        TabEvent::WorkingDirectory("file://mac.local/tmp/build%20dir".to_owned()),
    );
    flush(cx);
    assert_eq!(titles(&shell, cx), ["Local shell \u{b7} build dir"]);
    let (title, subtitle) = shell.read_with(cx, ShellView::heading);
    assert_eq!(title.as_ref(), "Local shell \u{b7} build dir");
    assert_eq!(subtitle.as_ref(), "Local shell \u{b7} /tmp/build dir");
    source.send(0, TabEvent::Title("me@mac:~/elsewhere".to_owned()));
    source.send(0, TabEvent::ResetTitle);
    flush(cx);
    assert_eq!(titles(&shell, cx), ["Local shell \u{b7} build dir"]);
}

#[gpui::test]
fn a_saved_session_keeps_its_name_whatever_the_device_sets(cx: &mut TestAppContext) {
    let (shell, source, cx) = shell(Skin::MacOs, cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.open_target(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: "s1".to_owned(),
            },
            "core-rtr-01",
            window,
            cx,
        );
    });
    source.send(1, TabEvent::Running);
    source.send(1, TabEvent::Title("root@devbot-01:~".to_owned()));
    flush(cx);
    assert_eq!(titles(&shell, cx), ["Local shell", "core-rtr-01"]);
    let (title, _) = shell.read_with(cx, ShellView::heading);
    assert_eq!(title.as_ref(), "core-rtr-01");
}

#[gpui::test]
fn two_tabs_never_read_the_same(cx: &mut TestAppContext) {
    let (shell, source, cx) = shell(Skin::MacOs, cx);
    for _ in 0..2 {
        shell.update_in(cx, |shell, window, cx| {
            shell.perform(ChromeAction::NewTab, window, cx);
        });
    }
    flush(cx);
    assert_eq!(
        titles(&shell, cx),
        ["Local shell", "Local shell (2)", "Local shell (3)"]
    );
    // When the second moves to another folder, the third takes its number.
    source.send(1, TabEvent::Title("me@mac:/var/log".to_owned()));
    flush(cx);
    assert_eq!(
        titles(&shell, cx),
        ["Local shell", "Local shell \u{b7} log", "Local shell (2)"]
    );
    // Closing the first leaves the third without a number.
    shell.update_in(cx, |shell, _window, cx| {
        shell.tab_strip().update(cx, |strip, cx| strip.close(1, cx));
    });
    flush(cx);
    assert_eq!(
        titles(&shell, cx),
        ["Local shell \u{b7} log", "Local shell"]
    );
}

// ----- tab close --------------------------------------------------------------

#[gpui::test]
fn close_shows_on_the_active_and_hovered_tab_and_a_middle_click_closes(cx: &mut TestAppContext) {
    let (shell, _source, cx) = shell(Skin::MacOs, cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::NewTab, window, cx);
    });
    flush(cx);
    let strip = shell.read_with(cx, |shell, _| shell.tab_strip());
    let shown = |cx: &mut VisualTestContext| {
        strip.read_with(cx, |strip, _| {
            strip
                .accessibility()
                .tabs
                .iter()
                .map(|tab| tab.close_shown)
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(shown(cx), [false, true], "only the active tab shows close");
    assert!(cx.debug_bounds("button: Close Local shell").is_none());

    let first = cx.debug_bounds("terminal-tab-1").expect("the first tab");
    cx.simulate_mouse_move(center(first), None, Modifiers::none());
    flush(cx);
    assert_eq!(shown(cx), [true, true], "the hovered tab shows close too");
    assert!(cx.debug_bounds("button: Close Local shell").is_some());

    cx.simulate_mouse_down(center(first), MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(center(first), MouseButton::Middle, Modifiers::none());
    flush(cx);
    let left = strip.read_with(cx, |strip, _| {
        strip.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>()
    });
    assert_eq!(left, [2], "a middle click closes the tab under the pointer");
    assert_eq!(shown(cx), [true]);
}

#[gpui::test]
fn typing_works_after_launch_and_after_the_window_is_active_again(cx: &mut TestAppContext) {
    let source = Rc::new(FakeSource::default());
    let workspace = Workspace::new(
        Skin::MacOs,
        tokens(Skin::MacOs, Theme::dark()),
        ActionSet::local_shell(Skin::MacOs, false).with_windows(),
        Services {
            tabs: source.clone(),
            clips: None,
            snippets: None,
            highlights: None,
            vault: None,
            sessions: None,
            host_keys: None,
            layouts: None,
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
    );
    cx.update(|app| workspace.start(app));
    cx.run_until_parked();
    let handle = workspace.windows()[0];
    let cx = &mut VisualTestContext::from_window(handle.into(), cx);
    handle
        .update(cx, |_, window, _| window.activate_window())
        .expect("the window");
    flush(cx);
    source.send(0, TabEvent::Running);
    flush(cx);

    // No click: the keys reach the terminal, whose cursor is filled.
    cx.simulate_input("a");
    flush(cx);
    assert_eq!(source.typed(0), b"a");
    let terminal = handle
        .read_with(cx, ShellView::active_terminal)
        .expect("the window")
        .expect("a terminal");
    let filled = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| terminal.read(cx).cursor_is_filled(window))
    };
    assert!(filled(cx));

    // Away from the window the cursor is hollow, whatever has the keyboard.
    cx.deactivate_window();
    flush(cx);
    assert!(!filled(cx), "an inactive window draws a hollow cursor");

    // Back again with nothing focused, typing works with no click.
    cx.update(gpui::Window::blur);
    handle
        .update(cx, |_, window, _| window.activate_window())
        .expect("the window");
    flush(cx);
    assert!(filled(cx));
    cx.simulate_input("b");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("b").expect("keystroke"),
    });
    flush(cx);
    assert_eq!(source.typed(0), b"b");
}

// ----- colour -------------------------------------------------------------------

#[gpui::test]
fn the_default_terminal_background_is_the_content_token(cx: &mut TestAppContext) {
    let (shell, _source, cx) = shell(Skin::MacOs, cx);
    let theme = tokens(Skin::MacOs, Theme::dark());
    let content = theme.colors.bg.content;
    let background = shell.read_with(cx, |shell, cx| {
        let terminal = shell.active_terminal(cx).expect("a terminal");
        let model = terminal.read(cx).model();
        model.lock().theme().background
    });
    assert_eq!(
        (background.r, background.g, background.b),
        (content.red, content.green, content.blue)
    );
}
