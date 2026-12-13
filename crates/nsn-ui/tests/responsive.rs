//! The responsive layout of `docs/06` §8 at narrow, wide and 200 % sizes:
//! the sidebar collapses below its breakpoint and stays toggleable, tabs
//! shrink and then overflow, header and command-row actions overflow into
//! the "…" menu, and icon-only buttons are named.

use std::io;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{AppContext, Entity, TestAppContext, VisualTestContext, px, size};
use nsn_backend::SessionCatalogSnapshot;
use nsn_core::{Folder, Osc52Policy, SavedSession, SessionProtocol};
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceReply,
};
use nsn_ui::settings::{Registry, SettingsModel, Value, keys};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome, menu_tree};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::TerminalViewEvent;
use nsn_ui::widgets::{Button, ButtonVariant, IconName};
use tokio::sync::oneshot;

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

fn flush(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, app| {
            window.simulate_next_frame(app);
            window.draw(app).clear(app);
        });
    }
    cx.run_until_parked();
}

/// Tabs whose sessions never say anything.
struct QuietTabs;

impl TabSource for QuietTabs {
    fn open(
        &self,
        _request: TabRequest,
        _events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        Ok(mpsc::channel().0)
    }
}

fn reply<T: Send + 'static>(value: T) -> oneshot::Receiver<T> {
    let (sender, receiver) = oneshot::channel();
    assert!(sender.send(value).is_ok());
    receiver
}

fn saved(id: &str, name: &str) -> SavedSession {
    SavedSession {
        id: id.to_owned(),
        name: name.to_owned(),
        folder_id: None,
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some(format!("{name}.example.net")),
        port: Some(22),
        credential_profile_id: None,
        credential_override_id: None,
        jump_host_id: None,
        jump_session_id: None,
        jump_direct: false,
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

/// A catalogue of two sessions that never changes.
struct TwoSessions;

impl SessionsSource for TwoSessions {
    fn load(&self) -> SourceReply<CatalogData> {
        reply(Ok(CatalogData {
            snapshot: SessionCatalogSnapshot {
                folders: Vec::<Folder>::new(),
                sessions: vec![saved("s1", "core-rtr-01"), saved("s2", "core-rtr-02")],
                recents: Vec::new(),
                jump_hosts: Vec::new(),
            },
            profiles: Vec::new(),
        }))
    }

    fn save_session(&self, _id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        reply(Ok("saved".to_owned()))
    }

    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn rename(&self, _node: nsn_core::TreeNode, _name: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn arrange(&self, _placements: Vec<nsn_core::Placement>) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn remove_recent(&self, _key: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn duplicate_session(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_session(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_folder(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_profile(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }
}

fn shell(
    skin: Skin,
    width: f32,
    height: f32,
    cx: &mut TestAppContext,
) -> (Entity<ShellView>, &mut VisualTestContext) {
    let actions = ActionSet::local_shell(skin, false).with_sessions();
    cx.update(|cx| install_chrome(cx, skin, &actions).expect("chrome installs"));
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            skin,
            tokens(skin, Theme::dark()),
            actions,
            Rc::new(QuietTabs),
            None,
            window,
            cx,
        );
        shell.set_sessions_source(Rc::new(TwoSessions), window, cx);
        shell
    });
    cx.simulate_resize(size(px(width), px(height)));
    flush(cx);
    (shell, cx)
}

fn perform(shell: &Entity<ShellView>, action: ChromeAction, cx: &mut VisualTestContext) {
    shell.update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
    flush(cx);
}

fn resize(width: f32, height: f32, cx: &mut VisualTestContext) {
    cx.simulate_resize(size(px(width), px(height)));
    flush(cx);
}

#[gpui::test]
fn the_sidebar_collapses_below_the_breakpoint_and_stays_toggleable(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (shell, cx) = shell(skin, 1440., 900., &mut app);
        let shown = |cx: &mut VisualTestContext| shell.read_with(cx, ShellView::sidebar_shown);
        assert!(shown(cx), "{skin:?}: wide windows show the sidebar");

        resize(760., 600., cx);
        assert!(!shown(cx), "{skin:?}: narrow windows collapse it");
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(shown(cx), "{skin:?}: it can be opened while narrow");
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(!shown(cx), "{skin:?}: and closed again");

        resize(1440., 900., cx);
        assert!(shown(cx), "{skin:?}: wide again, it comes back");
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(!shown(cx), "{skin:?}: hidden by the user while wide");
        resize(760., 600., cx);
        resize(1440., 900., cx);
        assert!(!shown(cx), "{skin:?}: the user's choice survives a resize");
    }
}

#[gpui::test]
fn tabs_shrink_then_overflow_into_a_menu(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (shell, cx) = shell(skin, 1440., 900., &mut app);
        for _ in 0..3 {
            perform(&shell, ChromeAction::NewTab, cx);
        }
        let strip = shell.read_with(cx, |shell, _| shell.tab_strip());
        let overflow =
            |cx: &mut VisualTestContext| strip.read_with(cx, |strip, _| strip.overflow_count());
        assert_eq!(overflow(cx), 0, "{skin:?}: four tabs fit a wide window");
        for _ in 0..12 {
            perform(&shell, ChromeAction::NewTab, cx);
        }
        assert!(overflow(cx) > 0, "{skin:?}: sixteen tabs do not");
        let at_wide = overflow(cx);
        resize(700., 500., cx);
        assert!(
            overflow(cx) > at_wide,
            "{skin:?}: a narrower window holds fewer tabs"
        );
        let active = strip.read_with(cx, |strip, _| strip.active_id());
        assert!(active.is_some(), "{skin:?}: the active tab stays selected");
    }
}

#[gpui::test]
fn command_row_actions_overflow_into_the_menu_that_holds_them(cx: &mut TestAppContext) {
    let (shell, cx) = shell(Skin::Windows11, 1440., 900., cx);
    let overflowed = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, _| shell.overflowed_actions().to_vec())
    };
    assert!(
        overflowed(cx).is_empty(),
        "a wide window has room for every command"
    );

    // 200 % of a 1440 × 900 display is a 720 × 450 window in logical pixels.
    resize(720., 450., cx);
    let narrow = overflowed(cx);
    assert!(
        !narrow.is_empty(),
        "a window at 200 % zoom overflows the command row"
    );
    let available = shell.read_with(cx, ShellView::available_actions);
    let menu = menu_tree(&available, Skin::Windows11)
        .into_iter()
        .flat_map(|group| group.items.into_iter().map(|item| item.action))
        .collect::<Vec<_>>();
    for action in narrow {
        assert!(menu.contains(&action), "{action:?} is still in the … menu");
    }
}

#[gpui::test]
fn the_macos_header_keeps_its_actions_at_200_percent(cx: &mut TestAppContext) {
    let (shell, cx) = shell(Skin::MacOs, 720., 450., cx);
    let shown = shell.read_with(cx, ShellView::sidebar_shown);
    assert!(!shown, "the sidebar is collapsed at 200 %");
    let overflowed = shell.read_with(cx, |shell, _| shell.overflowed_actions().to_vec());
    assert!(overflowed.is_empty(), "{overflowed:?}");
    resize(640., 420., cx);
    let strip = shell.read_with(cx, |shell, _| shell.tab_strip());
    assert!(strip.read_with(cx, |strip, _| strip.active_tab().is_some()));
}

#[test]
fn icon_only_buttons_carry_their_accessible_name() {
    let theme = tokens(Skin::MacOs, Theme::dark());
    let icon =
        Button::icon("new-tab", IconName::Plus, "New tab", theme).variant(ButtonVariant::Capsule);
    assert_eq!(icon.name().as_ref(), "New tab");
    let labelled = Button::labelled("history", "History", "Clipboard history", theme);
    assert_eq!(labelled.name().as_ref(), "Clipboard history");
    let plain = Button::new("save", "Save", theme);
    assert_eq!(plain.name().as_ref(), "Save");
}

// ----- the sidebar's buttons and auto-hide ------------------------------------------

#[gpui::test]
fn every_skin_has_a_visible_control_that_hides_and_shows_the_sidebar(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (shell, cx) = shell(skin, 1440., 900., &mut app);
        let shown = |cx: &mut VisualTestContext| shell.read_with(cx, ShellView::sidebar_shown);
        let click = |selector: &'static str, cx: &mut VisualTestContext| {
            let at = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{skin:?}: {selector} is drawn"))
                .center();
            cx.simulate_click(at, gpui::Modifiers::none());
            flush(cx);
        };
        assert!(shown(cx));
        click("button: Hide sidebar", cx);
        assert!(!shown(cx), "{skin:?}: the sidebar's own button hides it");
        click("button: Show sidebar", cx);
        assert!(shown(cx), "{skin:?}: the header's button shows it again");
        // A narrow window keeps the same buttons.
        resize(760., 600., cx);
        assert!(!shown(cx));
        click("button: Show sidebar", cx);
        assert!(shown(cx), "{skin:?}: and opens it while narrow");
        click("button: Hide sidebar", cx);
        assert!(!shown(cx));
    }
}

#[derive(Default)]
struct MemorySettings {
    rows: std::cell::RefCell<Vec<(String, String)>>,
}

impl SettingsSource for MemorySettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        reply(Ok(self
            .rows
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect()))
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .push((key.to_owned(), value.to_owned()));
        reply(Ok(()))
    }

    fn reset(&self, _keys: Vec<String>) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn watch(&self, _changes: EventSender<Vec<String>>) {}
}

fn auto_hide(model: &Entity<SettingsModel>, on: bool, cx: &mut VisualTestContext) {
    model.update(cx, |model, model_cx| {
        model
            .set(keys::SIDEBAR_AUTO_HIDE, &Value::Bool(on), model_cx)
            .expect("a flag");
    });
    flush(cx);
}

fn move_to(x: f32, cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(gpui::point(px(x), px(450.)), None, gpui::Modifiers::none());
    flush(cx);
}

fn wait(millis: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    flush(cx);
}

#[gpui::test]
fn the_auto_hidden_sidebar_shows_over_the_content_and_hides_after_the_pointer_leaves(
    cx: &mut TestAppContext,
) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (shell, cx) = shell(skin, 1440., 900., &mut app);
        let source: Rc<dyn SettingsSource> = Rc::new(MemorySettings::default());
        let actions = ActionSet::local_shell(skin, false).with_sessions();
        let model = cx.update(|_, app| {
            app.new(|cx| {
                SettingsModel::new(Rc::new(Registry::new(skin, &actions)), Some(source), cx)
            })
        });
        shell.update(cx, |shell, shell_cx| {
            shell.set_settings(model.clone(), shell_cx);
        });
        flush(cx);
        let shown = |cx: &mut VisualTestContext| shell.read_with(cx, ShellView::sidebar_shown);
        assert!(shown(cx), "{skin:?}: pinned while the setting is off");

        auto_hide(&model, true, cx);
        assert!(!shown(cx), "{skin:?}: hidden by default with it on");

        // The edge strip shows it; the pointer inside keeps it.
        move_to(2., cx);
        assert!(shown(cx), "{skin:?}: the hot zone shows it");
        // The overlay slides in; the test clock moves only when told.
        wait(300, cx);
        move_to(100., cx);
        wait(1000, cx);
        assert!(shown(cx), "{skin:?}: the pointer on it keeps it");

        // Leaving hides it after the delay, and coming back cancels that.
        move_to(900., cx);
        wait(100, cx);
        assert!(shown(cx), "{skin:?}: not before the delay");
        move_to(100., cx);
        wait(1000, cx);
        assert!(shown(cx), "{skin:?}: re-entering cancelled the hide");
        move_to(900., cx);
        wait(400, cx);
        assert!(!shown(cx), "{skin:?}: it hides after the delay");

        // The keyboard keeps it open while the sidebar has the focus.
        perform(&shell, ChromeAction::ShowSessions, cx);
        assert!(shown(cx));
        wait(1000, cx);
        assert!(shown(cx), "{skin:?}: focus in the sidebar keeps it open");
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(!shown(cx), "{skin:?}: Toggle Sidebar hides it");
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(shown(cx), "{skin:?}: and shows it");

        auto_hide(&model, false, cx);
        assert!(shown(cx), "{skin:?}: off restores the pinned sidebar");
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(!shown(cx), "{skin:?}: the pinned sidebar toggles as before");
    }
}

// ----- the sidebar's slide -------------------------------------------------------------

fn openness(shell: &Entity<ShellView>, cx: &mut VisualTestContext) -> f32 {
    shell.read_with(cx, |shell, _| shell.sidebar_openness())
}

fn resizes_of(shell: &Entity<ShellView>, cx: &mut VisualTestContext) -> Rc<std::cell::Cell<usize>> {
    let count = Rc::new(std::cell::Cell::new(0));
    let terminal = shell
        .read_with(cx, ShellView::active_terminal)
        .expect("a terminal");
    let seen = count.clone();
    cx.update(|_, app| {
        app.subscribe(&terminal, move |_, event: &TerminalViewEvent, _| {
            if matches!(event, TerminalViewEvent::Resized { .. }) {
                seen.set(seen.get() + 1);
            }
        })
        .detach();
    });
    count
}

#[gpui::test]
fn the_pinned_sidebar_slides_and_the_terminal_resizes_once_per_toggle(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (shell, cx) = shell(skin, 1440., 900., &mut app);
        let resizes = resizes_of(&shell, cx);
        assert!((openness(&shell, cx) - 1.).abs() < 1e-6, "{skin:?}");

        // Input state follows the target at once; the slide trails it.
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(!shell.read_with(cx, ShellView::sidebar_shown));
        assert!(openness(&shell, cx) > 0.9, "{skin:?}: starts at open");
        assert!(shell.read_with(cx, |shell, _| shell.terminal_fit_held()));
        wait(40, cx);
        let middle = openness(&shell, cx);
        assert!(middle > 0. && middle < 1., "{skin:?}: mid-slide {middle}");
        assert_eq!(resizes.get(), 0, "{skin:?}: no resize while it moves");

        // Turning round mid-slide goes on from here, not from an end.
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!((openness(&shell, cx) - middle).abs() < 0.05, "{skin:?}");
        wait(400, cx);
        assert!((openness(&shell, cx) - 1.).abs() < 1e-6, "{skin:?}");
        assert!(shell.read_with(cx, ShellView::sidebar_shown));
        assert!(!shell.read_with(cx, |shell, _| shell.terminal_fit_held()));
        assert_eq!(resizes.get(), 0, "{skin:?}: it ended where it began");

        // Closing for good: one refit, when the slide has settled.
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        wait(60, cx);
        assert_eq!(resizes.get(), 0, "{skin:?}");
        wait(400, cx);
        assert!(openness(&shell, cx).abs() < 1e-6, "{skin:?}");
        assert_eq!(resizes.get(), 1, "{skin:?}: one resize for the toggle");
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        wait(400, cx);
        assert!((openness(&shell, cx) - 1.).abs() < 1e-6, "{skin:?}");
        assert_eq!(resizes.get(), 2, "{skin:?}: and one for the way back");
    }
}

#[gpui::test]
fn reduced_motion_and_auto_hide_change_the_sidebar_at_once(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (shell, cx) = shell(skin, 1440., 900., &mut app);
        shell.update_in(cx, |shell, window, cx| {
            shell.set_theme(
                tokens(skin, Theme::dark()).with_reduced_motion(),
                window,
                cx,
            );
        });
        flush(cx);
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(openness(&shell, cx).abs() < 1e-6, "{skin:?}: instant");
        assert!(!shell.read_with(cx, |shell, _| shell.terminal_fit_held()));
        perform(&shell, ChromeAction::ToggleSidebar, cx);
        assert!(
            (openness(&shell, cx) - 1.).abs() < 1e-6,
            "{skin:?}: instant"
        );
    }

    // The auto-hide overlay slides too, without holding the terminals.
    let mut app = cx.clone();
    let (shell, cx) = shell(Skin::Gnome, 1440., 900., &mut app);
    let source: Rc<dyn SettingsSource> = Rc::new(MemorySettings::default());
    let actions = ActionSet::local_shell(Skin::Gnome, false).with_sessions();
    let model = cx.update(|_, app| {
        app.new(|cx| {
            SettingsModel::new(
                Rc::new(Registry::new(Skin::Gnome, &actions)),
                Some(source),
                cx,
            )
        })
    });
    shell.update(cx, |shell, shell_cx| {
        shell.set_settings(model.clone(), shell_cx);
    });
    flush(cx);
    auto_hide(&model, true, cx);
    assert!(openness(&shell, cx).abs() < 1e-6, "hidden at once when set");
    perform(&shell, ChromeAction::ToggleSidebar, cx);
    wait(30, cx);
    let middle = openness(&shell, cx);
    assert!(middle > 0. && middle < 1., "{middle}");
    assert!(!shell.read_with(cx, |shell, _| shell.terminal_fit_held()));
    wait(400, cx);
    assert!((openness(&shell, cx) - 1.).abs() < 1e-6);
}
