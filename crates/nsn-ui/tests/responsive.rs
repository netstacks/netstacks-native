//! The responsive layout of `docs/06` §8 at narrow, wide and 200 % sizes:
//! the sidebar collapses below its breakpoint and stays toggleable, tabs
//! shrink and then overflow, header and command-row actions overflow into
//! the "…" menu, and icon-only buttons are named.

use std::io;
use std::rc::Rc;
use std::sync::mpsc;

use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use nsn_backend::SessionCatalogSnapshot;
use nsn_core::{Folder, Osc52Policy, SavedSession, SessionProtocol};
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceReply,
};
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome, menu_tree};
use nsn_ui::tokens::{Skin, Theme, tokens};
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
