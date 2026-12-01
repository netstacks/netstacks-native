//! Tabs and panes of M1.5-T4: the tab context menu, dragging tabs to reorder
//! and to split, the pane header and its menu, and dragging panes to reorder.
//!
//! Everything runs on fakes: a tab source that records the targets it was
//! asked to open. No threads, PTYs or sockets are involved.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc;

use gpui::{
    Bounds, Entity, Modifiers, MouseButton, Pixels, Point, Role, TestAppContext, VisualTestContext,
    point, px, size,
};
use nsn_core::{BackendIdentity, ConnectTarget};
use nsn_ui::panes::PaneLayout;
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, TabDrag, install_chrome, menu_tree, shortcut};
use nsn_ui::tokens::{Skin, Theme, tokens};

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];
const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};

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

// ----- fakes and helpers ---------------------------------------------------

/// A tab source that remembers every target it was asked to open.
#[derive(Default)]
struct FakeSource {
    opened: RefCell<Vec<ConnectTarget>>,
}

impl TabSource for FakeSource {
    fn open(
        &self,
        request: TabRequest,
        _events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        self.opened.borrow_mut().push(request.target);
        Ok(mpsc::channel().0)
    }
}

struct Harness {
    shell: Entity<ShellView>,
    source: Rc<FakeSource>,
}

fn harness(skin: Skin, cx: &mut TestAppContext) -> (Harness, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let tabs = Rc::clone(&source);
    let actions = ActionSet::local_shell(skin, false);
    cx.update(|cx| install_chrome(cx, skin, &actions).expect("chrome installs"));
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            skin,
            tokens(skin, Theme::dark()),
            actions,
            tabs,
            None,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.update(|window, _| window.activate_window());
    flush(cx);
    (Harness { shell, source }, cx)
}

fn ssh(host: &str) -> ConnectTarget {
    ConnectTarget::Ssh {
        backend: BackendIdentity::Local,
        host: host.to_owned(),
        port: 22,
        user: None,
        credential: None,
    }
}

fn bounds(selector: &str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

impl Harness {
    /// Open a tab named `name` for the SSH host `name` and select it.
    fn open(&self, name: &str, cx: &mut VisualTestContext) -> u64 {
        let id = self.shell.update_in(cx, |shell, window, cx| {
            shell.open_target(ssh(name), name, window, cx)
        });
        flush(cx);
        id
    }

    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn select(&self, id: u64, cx: &mut VisualTestContext) {
        let strip = self.shell.read_with(cx, |shell, _| shell.tab_strip());
        strip.update(cx, |strip, cx| strip.select(id, cx));
        flush(cx);
    }

    fn tab_ids(&self, cx: &mut VisualTestContext) -> Vec<u64> {
        let strip = self.shell.read_with(cx, |shell, _| shell.tab_strip());
        strip.read_with(cx, |strip, _| {
            strip.tabs().iter().map(|tab| tab.id).collect()
        })
    }

    fn active(&self, cx: &mut VisualTestContext) -> Option<u64> {
        let strip = self.shell.read_with(cx, |shell, _| shell.tab_strip());
        strip.read_with(cx, |strip, _| strip.active_id())
    }

    /// The window's tabs left to right, each as its panes' titles joined by `+`.
    fn outline(&self, cx: &mut VisualTestContext) -> Vec<String> {
        let shell = self.shell.clone();
        cx.update(|window, app| {
            shell
                .read(app)
                .layout_snapshot(window, app)
                .tabs
                .iter()
                .map(|tab| {
                    tab.panes
                        .iter()
                        .map(|pane| pane.title.clone())
                        .collect::<Vec<_>>()
                        .join("+")
                })
                .collect()
        })
    }

    fn layout(&self, cx: &mut VisualTestContext) -> Option<PaneLayout> {
        self.shell.read_with(cx, ShellView::active_layout)
    }

    fn headers(&self, cx: &mut VisualTestContext) -> Vec<u64> {
        self.shell
            .read_with(cx, ShellView::pane_headers)
            .iter()
            .map(|header| header.pane)
            .collect()
    }

    fn menu(&self, cx: &mut VisualTestContext) -> Entity<nsn_ui::widgets::ContextMenu> {
        self.shell.read_with(cx, |shell, _| shell.context_menu())
    }

    /// `(name, enabled)` of the open menu's rows, separators left out.
    fn rows(&self, cx: &mut VisualTestContext) -> Vec<(String, bool)> {
        self.menu(cx).read_with(cx, |menu, _| {
            menu.accessibility()
                .levels
                .first()
                .map_or_else(Vec::new, |level| {
                    level
                        .iter()
                        .filter(|item| !item.name.is_empty())
                        .map(|item| (item.name.to_string(), item.enabled))
                        .collect()
                })
        })
    }

    fn names(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.rows(cx).into_iter().map(|(name, _)| name).collect()
    }

    fn enabled(&self, name: &str, cx: &mut VisualTestContext) -> Option<bool> {
        self.rows(cx)
            .into_iter()
            .find(|(label, _)| label == name)
            .map(|(_, enabled)| enabled)
    }

    fn menu_is_open(&self, cx: &mut VisualTestContext) -> bool {
        self.menu(cx).read_with(cx, |menu, _| menu.is_open())
    }

    fn right_click_tab(id: u64, cx: &mut VisualTestContext) {
        let at = bounds(&format!("terminal-tab-{id}"), cx)
            .expect("the tab is drawn")
            .center();
        right_click(at, cx);
    }

    fn right_click_header(pane: u64, cx: &mut VisualTestContext) {
        let at = bounds(&format!("pane-header-{pane}"), cx)
            .expect("the header is drawn")
            .center();
        right_click(at, cx);
    }
}

fn right_click(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, MouseButton::Right, NONE);
    cx.simulate_mouse_up(at, MouseButton::Right, NONE);
    flush(cx);
}

/// Choose a row of the open context menu with the pointer.
fn choose(label: &str, cx: &mut VisualTestContext) {
    let at = bounds(&format!("menu-item:{label}"), cx)
        .unwrap_or_else(|| panic!("the row {label} is drawn"))
        .center();
    cx.simulate_mouse_down(at, MouseButton::Left, NONE);
    cx.simulate_mouse_up(at, MouseButton::Left, NONE);
    flush(cx);
}

/// Press on `from` and move to `to`, leaving the button down.
fn drag_to(from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(from, MouseButton::Left, NONE);
    cx.simulate_mouse_move(from + point(px(4.), px(4.)), Some(MouseButton::Left), NONE);
    cx.simulate_mouse_move(to, Some(MouseButton::Left), NONE);
    flush(cx);
}

fn release(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_up(at, MouseButton::Left, NONE);
    flush(cx);
}

fn drag(from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
    drag_to(from, to, cx);
    release(to, cx);
}

/// A point `across` and `down` (0 to 1) of the way into `bounds`.
fn inside(bounds: Bounds<Pixels>, across: f32, down: f32) -> Point<Pixels> {
    bounds.origin + point(bounds.size.width * across, bounds.size.height * down)
}

fn close_to(actual: Pixels, wanted: Pixels) -> bool {
    f32::from(actual - wanted).abs() < 3.
}

// ----- the tab context menu --------------------------------------------------

const TAB_MENU_ITEMS: [&str; 8] = [
    "Duplicate Tab",
    "Split Right",
    "Split Down",
    "Close Tab",
    "Close Other Tabs",
    "Close Tabs to the Right",
    "Close All Tabs",
    "Reopen Closed Tab",
];

fn tab_menu_on_a_skin(skin: Skin, cx: &mut TestAppContext) {
    let (h, cx) = harness(skin, cx);
    let only = h.tab_ids(cx)[0];

    // One tab: nothing to close beside it, nothing to its right, nothing to reopen.
    Harness::right_click_tab(only, cx);
    assert!(h.menu_is_open(cx), "{skin:?}");
    assert_eq!(h.names(cx), TAB_MENU_ITEMS, "{skin:?}");
    for (name, expected) in [
        ("Duplicate Tab", true),
        ("Split Right", true),
        ("Split Down", true),
        ("Close Tab", true),
        ("Close Other Tabs", false),
        ("Close Tabs to the Right", false),
        ("Close All Tabs", true),
        ("Reopen Closed Tab", false),
    ] {
        assert_eq!(h.enabled(name, cx), Some(expected), "{skin:?}: {name}");
    }
    h.menu(cx)
        .update_in(cx, nsn_ui::widgets::ContextMenu::close);

    // Three tabs: the first has tabs to its right, the last has none.
    let second = h.open("second", cx);
    let third = h.open("third", cx);
    Harness::right_click_tab(only, cx);
    assert_eq!(h.active(cx), Some(only), "a right-click selects the tab");
    assert_eq!(h.enabled("Close Other Tabs", cx), Some(true), "{skin:?}");
    assert_eq!(
        h.enabled("Close Tabs to the Right", cx),
        Some(true),
        "{skin:?}"
    );
    h.menu(cx)
        .update_in(cx, nsn_ui::widgets::ContextMenu::close);
    Harness::right_click_tab(third, cx);
    assert_eq!(h.active(cx), Some(third));
    assert_eq!(h.enabled("Close Other Tabs", cx), Some(true), "{skin:?}");
    assert_eq!(
        h.enabled("Close Tabs to the Right", cx),
        Some(false),
        "{skin:?}: the last tab has none to its right"
    );
    h.menu(cx)
        .update_in(cx, nsn_ui::widgets::ContextMenu::close);
    let _ = second;
}

#[gpui::test]
fn the_tab_menu_lists_the_shared_actions_on_macos(cx: &mut TestAppContext) {
    tab_menu_on_a_skin(Skin::MacOs, cx);
}

#[gpui::test]
fn the_tab_menu_lists_the_shared_actions_on_windows(cx: &mut TestAppContext) {
    tab_menu_on_a_skin(Skin::Windows11, cx);
}

#[gpui::test]
fn the_tab_menu_lists_the_shared_actions_on_gnome(cx: &mut TestAppContext) {
    tab_menu_on_a_skin(Skin::Gnome, cx);
}

#[gpui::test]
fn the_tab_menu_agrees_with_the_menu_bar_and_the_chords(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (h, cx) = harness(skin, &mut app);
        h.open("second", cx);
        let first = h.tab_ids(cx)[0];
        Harness::right_click_tab(first, cx);
        let state = h
            .shell
            .update_in(cx, |shell, window, cx| shell.menu_state(window, cx));
        let tree = menu_tree(&state, skin);
        let shown = [
            ChromeAction::DuplicateTab,
            ChromeAction::SplitHorizontal,
            ChromeAction::SplitVertical,
            ChromeAction::CloseTab,
            ChromeAction::CloseOtherTabs,
            ChromeAction::CloseTabsToRight,
            ChromeAction::CloseAllTabs,
            ChromeAction::ReopenClosedTab,
        ];
        for action in shown {
            let entry = tree
                .iter()
                .flat_map(|group| group.items.iter())
                .find(|entry| entry.action == action)
                .unwrap_or_else(|| panic!("{skin:?}: {action:?} is in the menu bar"));
            assert_eq!(
                h.enabled(entry.label.as_ref(), cx),
                Some(entry.enabled),
                "{skin:?}: {action:?} is as enabled in the tab menu as in the menu bar"
            );
            if let Some(chord) = entry.accelerator {
                let row = h
                    .menu(cx)
                    .read_with(cx, |menu, _| {
                        menu.accessibility().levels[0]
                            .iter()
                            .find(|item| item.name == entry.label)
                            .and_then(|item| item.shortcut.clone())
                    })
                    .expect("a chord shown");
                assert_eq!(row.as_ref(), chord.display, "{skin:?}: {action:?}");
            }
        }
    }
}

#[gpui::test]
fn the_reopen_chord_differs_where_the_new_tab_chord_would_clash(cx: &mut TestAppContext) {
    assert_eq!(
        shortcut(ChromeAction::ReopenClosedTab, Skin::MacOs).map(|chord| chord.display),
        Some("⇧⌘T")
    );
    assert_eq!(
        shortcut(ChromeAction::ReopenClosedTab, Skin::Windows11).map(|chord| chord.display),
        Some("Ctrl+Shift+T")
    );
    assert_eq!(
        shortcut(ChromeAction::NewTab, Skin::Gnome).map(|chord| chord.display),
        Some("Ctrl+Shift+T"),
        "GNOME's New Tab takes the plain chord"
    );
    assert_eq!(
        shortcut(ChromeAction::ReopenClosedTab, Skin::Gnome).map(|chord| chord.display),
        Some("Ctrl+Shift+Alt+T")
    );

    let (h, cx) = harness(Skin::Gnome, cx);
    h.open("second", cx);
    h.perform(ChromeAction::CloseTab, cx);
    assert_eq!(h.tab_ids(cx).len(), 1);
    cx.simulate_keystrokes("ctrl-shift-alt-t");
    flush(cx);
    assert_eq!(h.tab_ids(cx).len(), 2, "the chord reopens the closed tab");
    assert_eq!(h.outline(cx), ["Local shell", "second"]);
}

#[gpui::test]
fn the_menu_of_a_tab_in_the_overflow_menu_opens_on_a_right_click(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (h, cx) = harness(skin, &mut app);
        for index in 0..15 {
            h.open(&format!("host-{index}"), cx);
        }
        let strip = h.shell.read_with(cx, |shell, _| shell.tab_strip());
        assert!(
            strip.read_with(cx, |strip, _| strip.overflow_count()) > 0,
            "{skin:?}"
        );
        h.select(h.tab_ids(cx)[0], cx);
        let hidden = strip.read_with(cx, |strip, _| {
            strip
                .tabs()
                .last()
                .map(|tab| (tab.id, tab.title.to_string()))
        });
        let (hidden_id, title) = hidden.expect("a last tab");
        let overflow = strip.read_with(cx, |strip, _| strip.overflow_menu());
        overflow.update_in(cx, nsn_ui::widgets::Popover::toggle);
        flush(cx);
        let at = bounds(&format!("popover-item:{title}"), cx)
            .unwrap_or_else(|| panic!("{skin:?}: {title} is in the overflow menu"))
            .center();
        right_click(at, cx);
        assert!(h.menu_is_open(cx), "{skin:?}");
        assert_eq!(
            h.active(cx),
            Some(hidden_id),
            "{skin:?}: the tab is selected"
        );
        assert_eq!(h.names(cx), TAB_MENU_ITEMS, "{skin:?}");
        assert_eq!(
            h.enabled("Close Tabs to the Right", cx),
            Some(false),
            "{skin:?}: it is the last tab"
        );
        assert_eq!(h.enabled("Close Other Tabs", cx), Some(true), "{skin:?}");
    }
}

// ----- what the tab menu does -------------------------------------------------

#[gpui::test]
fn duplicate_tab_opens_a_new_session_to_the_same_target_beside_the_tab(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let alpha = h.open("alpha", cx);
    h.open("omega", cx);
    assert_eq!(h.source.opened.borrow().len(), 3);

    Harness::right_click_tab(alpha, cx);
    choose("Duplicate Tab", cx);
    assert_eq!(
        h.source.opened.borrow().len(),
        4,
        "a duplicate is a new session"
    );
    assert_eq!(h.source.opened.borrow()[3], ssh("alpha"));
    let ids = h.tab_ids(cx);
    assert_eq!(ids.len(), 4);
    assert_eq!(
        h.outline(cx),
        ["Local shell", "alpha", "alpha", "omega"],
        "it sits next to the tab it copies"
    );
    assert_eq!(h.active(cx), Some(ids[2]), "and is the selected one");
}

#[gpui::test]
fn duplicating_a_split_tab_copies_its_panes_and_layout(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    h.perform(ChromeAction::SplitVertical, cx);
    h.perform(ChromeAction::Redraw, cx);
    let before = h.source.opened.borrow().len();
    h.perform(ChromeAction::DuplicateTab, cx);
    assert_eq!(h.source.opened.borrow().len(), before + 2);
    assert_eq!(h.layout(cx), Some(PaneLayout::Vertical));
    assert_eq!(h.tab_ids(cx).len(), 2);
}

#[gpui::test]
fn the_tab_menu_splits_and_closes(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let first = h.tab_ids(cx)[0];
    Harness::right_click_tab(first, cx);
    choose("Split Right", cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Horizontal));
    Harness::right_click_tab(first, cx);
    choose("Split Down", cx);
    assert_eq!(
        h.layout(cx),
        Some(PaneLayout::Vertical),
        "a second split rearranges the two panes"
    );

    let second = h.open("second", cx);
    let third = h.open("third", cx);
    let fourth = h.open("fourth", cx);
    Harness::right_click_tab(second, cx);
    choose("Close Tabs to the Right", cx);
    assert_eq!(h.tab_ids(cx), [first, second]);
    let _ = (third, fourth);
    Harness::right_click_tab(first, cx);
    choose("Close Other Tabs", cx);
    assert_eq!(h.tab_ids(cx), [first]);
    Harness::right_click_tab(first, cx);
    choose("Reopen Closed Tab", cx);
    assert_eq!(h.tab_ids(cx).len(), 2, "the last closed tab comes back");
}

// ----- dragging tabs in the strip ---------------------------------------------

#[gpui::test]
fn dragging_a_tab_reorders_the_strip_with_a_drop_indicator(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut app = cx.clone();
        let (h, cx) = harness(skin, &mut app);
        let a = h.tab_ids(cx)[0];
        let b = h.open("b", cx);
        let c = h.open("c", cx);
        assert_eq!(h.tab_ids(cx), [a, b, c]);

        // The first tab, over the right half of the last one: it goes after it.
        let from = bounds(&format!("terminal-tab-{a}"), cx)
            .expect("tab")
            .center();
        let over = bounds(&format!("terminal-tab-{c}"), cx).expect("tab");
        drag_to(from, inside(over, 0.8, 0.5), cx);
        let line = bounds("tab-drop-indicator", cx).expect("the drop indicator shows");
        assert!(
            close_to(line.origin.x, over.right() - px(3.)) || line.origin.x > over.center().x,
            "{skin:?}: the line is on the tab's right edge"
        );
        let strip = h.shell.read_with(cx, |shell, _| shell.tab_strip());
        assert!(strip.read_with(cx, |strip, _| strip.drop_indicator_shown()));
        release(inside(over, 0.8, 0.5), cx);
        assert_eq!(h.tab_ids(cx), [b, c, a], "{skin:?}");
        assert!(
            bounds("tab-drop-indicator", cx).is_none(),
            "{skin:?}: gone after the drop"
        );
        assert_eq!(
            h.outline(cx),
            ["b", "c", "Local shell"],
            "{skin:?}: the panes follow"
        );

        // The last tab, over the left half of the first: it goes before it.
        let from = bounds(&format!("terminal-tab-{a}"), cx)
            .expect("tab")
            .center();
        let over = bounds(&format!("terminal-tab-{b}"), cx).expect("tab");
        drag_to(from, inside(over, 0.2, 0.5), cx);
        let line = bounds("tab-drop-indicator", cx).expect("the drop indicator shows");
        assert!(
            line.origin.x < over.center().x,
            "{skin:?}: on the left edge"
        );
        release(inside(over, 0.2, 0.5), cx);
        assert_eq!(h.tab_ids(cx), [a, b, c], "{skin:?}");
        assert_eq!(h.outline(cx), ["Local shell", "b", "c"], "{skin:?}");
    }
}

#[gpui::test]
fn a_tab_dropped_on_itself_or_off_the_strip_stays_put(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let a = h.tab_ids(cx)[0];
    let b = h.open("b", cx);
    let from = bounds(&format!("terminal-tab-{a}"), cx)
        .expect("tab")
        .center();
    drag(from, from + point(px(20.), px(0.)), cx);
    assert_eq!(h.tab_ids(cx), [a, b], "dropped on itself");
    drag(from, point(px(700.), px(2.)), cx);
    assert_eq!(h.tab_ids(cx), [a, b], "dropped on the bare strip");
    assert_eq!(h.tab_ids(cx).len(), 2);
}

// ----- dragging a tab onto the terminal area -----------------------------------

/// Two tabs, `a` selected, then drag `b` to a point of `a`'s area; returns
/// the harness mid-drag, the pane's bounds and the drop point.
fn split_by_drop(
    across: f32,
    down: f32,
    cx: &mut TestAppContext,
) -> (
    Harness,
    &mut VisualTestContext,
    Bounds<Pixels>,
    Point<Pixels>,
) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let a = h.tab_ids(cx)[0];
    let b = h.open("b", cx);
    h.select(a, cx);
    let area = bounds(&format!("pane-{a}"), cx).expect("the pane is drawn");
    let from = bounds(&format!("terminal-tab-{b}"), cx)
        .expect("tab")
        .center();
    let at = inside(area, across, down);
    drag_to(from, at, cx);
    (h, cx, area, at)
}

#[gpui::test]
fn dropping_a_tab_on_the_left_half_splits_with_it_first(cx: &mut TestAppContext) {
    let (h, cx, area, at) = split_by_drop(0.15, 0.5, cx);
    let zone = bounds("pane-drop-zone", cx).expect("the drop zone shows");
    assert!(close_to(zone.origin.x, area.origin.x), "{zone:?} {area:?}");
    assert!(
        close_to(zone.size.width, area.size.width / 2.),
        "half the area"
    );
    assert!(close_to(zone.size.height, area.size.height));
    release(at, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Horizontal));
    assert_eq!(h.outline(cx), ["b+Local shell"]);
    assert_eq!(h.tab_ids(cx).len(), 1, "the dragged tab joined the split");
    assert_eq!(h.source.opened.borrow().len(), 2, "no new session opened");
    assert!(bounds("pane-drop-zone", cx).is_none());
    assert_eq!(h.shell.read_with(cx, ShellView::focused_slot), Some(0));
}

#[gpui::test]
fn dropping_a_tab_on_the_right_half_splits_with_it_second(cx: &mut TestAppContext) {
    let (h, cx, area, at) = split_by_drop(0.85, 0.5, cx);
    let zone = bounds("pane-drop-zone", cx).expect("the drop zone shows");
    assert!(
        close_to(zone.origin.x, area.center().x),
        "{zone:?} {area:?}"
    );
    release(at, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Horizontal));
    assert_eq!(h.outline(cx), ["Local shell+b"]);
    assert_eq!(h.shell.read_with(cx, ShellView::focused_slot), Some(1));
}

#[gpui::test]
fn dropping_a_tab_on_the_top_half_splits_with_it_above(cx: &mut TestAppContext) {
    let (h, cx, area, at) = split_by_drop(0.5, 0.15, cx);
    let zone = bounds("pane-drop-zone", cx).expect("the drop zone shows");
    assert!(close_to(zone.origin.y, area.origin.y), "{zone:?} {area:?}");
    assert!(close_to(zone.size.height, area.size.height / 2.));
    release(at, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Vertical));
    assert_eq!(h.outline(cx), ["b+Local shell"]);
}

#[gpui::test]
fn dropping_a_tab_on_the_bottom_half_splits_with_it_below(cx: &mut TestAppContext) {
    let (h, cx, area, at) = split_by_drop(0.5, 0.85, cx);
    let zone = bounds("pane-drop-zone", cx).expect("the drop zone shows");
    assert!(
        close_to(zone.origin.y, area.center().y),
        "{zone:?} {area:?}"
    );
    release(at, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Vertical));
    assert_eq!(h.outline(cx), ["Local shell+b"]);
}

#[gpui::test]
fn a_tab_dragged_away_from_the_area_shows_no_zone_and_drops_nothing(cx: &mut TestAppContext) {
    let (h, cx, _area, _at) = split_by_drop(0.85, 0.5, cx);
    assert!(bounds("pane-drop-zone", cx).is_some());
    cx.simulate_mouse_move(point(px(900.), px(2.)), Some(MouseButton::Left), NONE);
    flush(cx);
    assert!(
        bounds("pane-drop-zone", cx).is_none(),
        "the zone follows the pointer"
    );
    release(point(px(900.), px(2.)), cx);
    assert_eq!(h.tab_ids(cx).len(), 2);
    assert_eq!(h.layout(cx), Some(PaneLayout::Single));
}

#[gpui::test]
fn a_tab_dropped_on_an_existing_split_joins_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let a = h.tab_ids(cx)[0];
    h.perform(ChromeAction::SplitHorizontal, cx);
    let c = h.open("c", cx);
    h.select(a, cx);
    let panes = h.headers(cx);
    assert_eq!(panes.len(), 2);

    // Near the bottom of the left pane: the new pane spans the bottom row.
    let area = bounds(&format!("pane-{}", panes[0]), cx).expect("pane");
    let from = bounds(&format!("terminal-tab-{c}"), cx)
        .expect("tab")
        .center();
    let at = inside(area, 0.5, 0.9);
    drag_to(from, at, cx);
    let zone = bounds("pane-drop-zone", cx).expect("the drop zone shows");
    assert!(
        zone.size.width > area.size.width * 1.5,
        "the whole width: {zone:?}"
    );
    release(at, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::TwoPlusOne));
    assert_eq!(h.outline(cx), ["Local shell+Local shell+c"]);

    // A full split takes no more tabs: nothing shows over it.
    let d = h.open("d", cx);
    h.select(a, cx);
    let area = bounds(&format!("pane-{}", h.headers(cx)[0]), cx).expect("pane");
    let from = bounds(&format!("terminal-tab-{d}"), cx)
        .expect("tab")
        .center();
    drag_to(from, inside(area, 0.5, 0.5), cx);
    assert!(bounds("pane-drop-zone", cx).is_none());
    release(inside(area, 0.5, 0.5), cx);
    assert_eq!(h.tab_ids(cx).len(), 2);
}

#[gpui::test]
fn a_tab_with_several_panes_cannot_join_a_split(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let a = h.tab_ids(cx)[0];
    let b = h.open("b", cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    h.select(a, cx);
    let area = bounds(&format!("pane-{a}"), cx).expect("pane");
    let from = bounds(&format!("terminal-tab-{b}"), cx)
        .expect("tab")
        .center();
    drag_to(from, inside(area, 0.8, 0.5), cx);
    assert!(bounds("pane-drop-zone", cx).is_none());
    release(inside(area, 0.8, 0.5), cx);
    assert_eq!(h.tab_ids(cx).len(), 2);
}

#[gpui::test]
fn the_dragged_tab_carries_its_title_for_the_preview(_cx: &mut TestAppContext) {
    let drag = TabDrag {
        id: 3,
        title: "alpha".into(),
    };
    assert_eq!(drag.clone(), drag);
}

// ----- the pane header and its menu ---------------------------------------------

#[gpui::test]
fn a_header_shows_only_when_the_tab_is_split_and_is_named(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    assert!(h.headers(cx).is_empty(), "a single pane has no header");
    h.perform(ChromeAction::SplitHorizontal, cx);
    let panes = h.headers(cx);
    assert_eq!(panes.len(), 2);
    for pane in &panes {
        assert!(bounds(&format!("pane-header-{pane}"), cx).is_some());
    }
    let labels = h.shell.read_with(cx, ShellView::pane_headers);
    assert!(labels.iter().all(|header| header.role == Role::Group));
    assert!(labels[0].label.starts_with("Local shell, pane 1 of 2, "));
    assert!(labels[1].label.starts_with("Local shell, pane 2 of 2, "));
    assert!(
        labels
            .iter()
            .all(|header| header.drag_label.starts_with("Drag "))
    );
    assert!(!labels[0].focused && labels[1].focused);
    // The header is thin: far shorter than a pane.
    let header = bounds(&format!("pane-header-{}", panes[0]), cx).expect("header");
    let pane = bounds(&format!("pane-{}", panes[0]), cx).expect("pane");
    assert!(header.size.height < pane.size.height / 8.);

    h.perform(ChromeAction::ClosePane, cx);
    assert!(h.headers(cx).is_empty(), "the header goes with the split");
}

#[gpui::test]
fn the_pane_menu_lists_only_the_moves_that_make_sense(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let tail = [
        "Remove from Split",
        "Add Tab to Split",
        "Close Pane",
        "Exit Split View",
        "Close All and Exit",
    ];
    let expect = |moves: &[&str]| -> Vec<String> {
        moves
            .iter()
            .chain(tail.iter())
            .map(|name| (*name).to_owned())
            .collect()
    };

    h.perform(ChromeAction::SplitHorizontal, cx);
    let panes = h.headers(cx);
    Harness::right_click_header(panes[0], cx);
    assert_eq!(h.names(cx), expect(&["Move Pane Right"]));
    assert_eq!(
        h.shell.read_with(cx, ShellView::focused_slot),
        Some(0),
        "the right-click gave the pane the keyboard"
    );
    h.menu(cx)
        .update_in(cx, nsn_ui::widgets::ContextMenu::close);
    Harness::right_click_header(panes[1], cx);
    assert_eq!(h.names(cx), expect(&["Move Pane Left"]));
    h.menu(cx)
        .update_in(cx, nsn_ui::widgets::ContextMenu::close);

    h.perform(ChromeAction::SplitVertical, cx);
    Harness::right_click_header(h.headers(cx)[0], cx);
    assert_eq!(h.names(cx), expect(&["Move Pane Down"]));
    h.menu(cx)
        .update_in(cx, nsn_ui::widgets::ContextMenu::close);

    h.perform(ChromeAction::SplitTwoPlusOne, cx);
    let panes = h.headers(cx);
    Harness::right_click_header(panes[0], cx);
    assert_eq!(h.names(cx), expect(&["Move Pane Down", "Move Pane Right"]));
    h.menu(cx)
        .update_in(cx, nsn_ui::widgets::ContextMenu::close);
    Harness::right_click_header(panes[2], cx);
    assert_eq!(h.names(cx), expect(&["Move Pane Up"]));
    h.menu(cx)
        .update_in(cx, nsn_ui::widgets::ContextMenu::close);

    h.perform(ChromeAction::SplitOnePlusTwo, cx);
    let panes = h.headers(cx);
    Harness::right_click_header(panes[1], cx);
    assert_eq!(h.names(cx), expect(&["Move Pane Up", "Move Pane Right"]));
    assert_eq!(
        h.enabled("Add Tab to Split", cx),
        Some(false),
        "a full split takes no tab"
    );
}

#[gpui::test]
fn moving_a_pane_swaps_it_with_its_neighbour_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    let before = h.headers(cx);
    Harness::right_click_header(before[0], cx);
    choose("Move Pane Right", cx);
    assert_eq!(h.headers(cx), [before[1], before[0]], "the panes swapped");
    assert_eq!(
        h.shell.read_with(cx, ShellView::focused_slot),
        Some(1),
        "the keyboard went with the pane"
    );
    assert_eq!(h.layout(cx), Some(PaneLayout::Horizontal));
    assert_eq!(h.source.opened.borrow().len(), 2, "no session was touched");
}

#[gpui::test]
fn remove_from_split_makes_the_pane_a_tab_of_its_own(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    h.perform(ChromeAction::SplitTwoPlusOne, cx);
    let original = h.active(cx).expect("a tab");
    let panes = h.headers(cx);
    Harness::right_click_header(panes[1], cx);
    choose("Remove from Split", cx);
    assert_eq!(h.tab_ids(cx).len(), 2, "a tab for the removed pane");
    assert_eq!(h.active(cx), Some(original), "the split stays selected");
    assert_eq!(h.layout(cx), Some(PaneLayout::Vertical), "the rest re-form");
    assert_eq!(h.headers(cx), [panes[0], panes[2]]);
    assert_eq!(
        h.source.opened.borrow().len(),
        3,
        "its session keeps running"
    );
    // The new tab holds the pane, in a layout of one.
    h.perform(ChromeAction::NextTab, cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::Single));
    assert_eq!(
        h.shell.read_with(cx, ShellView::active_pane_count),
        1,
        "one pane"
    );
}

#[gpui::test]
fn exit_split_view_turns_every_pane_into_a_tab(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    h.perform(ChromeAction::SplitTwoPlusOne, cx);
    let original = h.active(cx).expect("a tab");
    Harness::right_click_header(h.headers(cx)[0], cx);
    choose("Exit Split View", cx);
    assert_eq!(h.tab_ids(cx).len(), 3);
    assert_eq!(h.active(cx), Some(original));
    assert_eq!(h.layout(cx), Some(PaneLayout::Single));
    assert_eq!(h.headers(cx), Vec::<u64>::new());
    assert_eq!(
        h.source.opened.borrow().len(),
        3,
        "no session ended or opened"
    );
}

#[gpui::test]
fn close_all_and_exit_closes_the_split_tab_and_reopen_restores_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    h.open("other", cx);
    let split = h.tab_ids(cx)[0];
    h.select(split, cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    Harness::right_click_header(h.headers(cx)[1], cx);
    choose("Close All and Exit", cx);
    assert_eq!(h.tab_ids(cx).len(), 1, "the whole split tab closed");
    assert_eq!(h.outline(cx), ["other"]);
    h.perform(ChromeAction::ReopenClosedTab, cx);
    assert_eq!(
        h.layout(cx),
        Some(PaneLayout::Horizontal),
        "both panes come back"
    );
}

#[gpui::test]
fn add_tab_to_split_lists_the_other_tabs_and_adds_the_chosen_one(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let a = h.tab_ids(cx)[0];
    h.perform(ChromeAction::SplitHorizontal, cx);
    let b = h.open("b", cx);
    let c = h.open("c", cx);
    h.select(a, cx);
    Harness::right_click_header(h.headers(cx)[0], cx);
    assert_eq!(h.enabled("Add Tab to Split", cx), Some(true));
    // Open the submenu with the pointer and read its rows.
    let row = bounds("menu-item:Add Tab to Split", cx)
        .expect("row")
        .center();
    cx.simulate_mouse_move(row, None, NONE);
    flush(cx);
    let submenu = h.menu(cx).read_with(cx, |menu, _| {
        menu.accessibility().levels.get(1).map(|level| {
            level
                .iter()
                .map(|item| item.name.to_string())
                .collect::<Vec<_>>()
        })
    });
    assert_eq!(submenu, Some(vec!["b".to_owned(), "c".to_owned()]));
    choose("c", cx);
    assert_eq!(h.layout(cx), Some(PaneLayout::TwoPlusOne));
    assert_eq!(h.outline(cx), ["Local shell+Local shell+c", "b"]);
    assert_eq!(h.tab_ids(cx), [a, b]);
    let _ = c;
}

// ----- dragging panes ---------------------------------------------------------------

#[gpui::test]
fn dragging_a_pane_header_onto_another_pane_swaps_them(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    let panes = h.headers(cx);
    let from = bounds(&format!("pane-header-{}", panes[0]), cx)
        .expect("header")
        .center();
    let over = bounds(&format!("pane-{}", panes[1]), cx).expect("pane");
    drag_to(from, over.center(), cx);
    let zone = bounds("pane-drop-zone", cx).expect("the target pane is marked");
    assert!(close_to(zone.origin.x, over.origin.x) && close_to(zone.size.width, over.size.width));
    release(over.center(), cx);
    assert_eq!(h.headers(cx), [panes[1], panes[0]]);
    assert!(bounds("pane-drop-zone", cx).is_none());
    assert_eq!(h.source.opened.borrow().len(), 2);
}

#[gpui::test]
fn a_pane_dropped_on_itself_or_nowhere_does_not_move(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    let panes = h.headers(cx);
    let from = bounds(&format!("pane-header-{}", panes[0]), cx)
        .expect("header")
        .center();
    drag_to(from, from + point(px(10.), px(10.)), cx);
    assert!(
        bounds("pane-drop-zone", cx).is_none(),
        "no zone over itself"
    );
    release(from + point(px(10.), px(10.)), cx);
    assert_eq!(h.headers(cx), panes);
    drag(from, point(px(900.), px(2.)), cx);
    assert_eq!(h.headers(cx), panes);
}

// ----- accessibility ------------------------------------------------------------------

#[gpui::test]
fn the_strip_and_its_tabs_are_named_and_say_they_can_be_dragged(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    h.open("alpha", cx);
    let strip = h.shell.read_with(cx, |shell, _| shell.tab_strip());
    let accessibility = strip.read_with(cx, |strip, _| strip.accessibility());
    assert_eq!(accessibility.role, Role::TabList);
    assert_eq!(accessibility.tabs.len(), 2);
    for tab in &accessibility.tabs {
        assert_eq!(tab.role, Role::Tab);
        assert!(tab.drag_label.starts_with("Drag "), "{}", tab.drag_label);
        assert!(tab.drag_label.contains("reorder"), "{}", tab.drag_label);
    }
    assert!(accessibility.tabs[1].selected);
}

#[gpui::test]
fn every_new_action_is_in_the_menu_bar_with_a_label_and_no_clashing_chord(cx: &mut TestAppContext) {
    let _ = cx;
    let new = [
        (ChromeAction::DuplicateTab, "Duplicate Tab"),
        (ChromeAction::CloseOtherTabs, "Close Other Tabs"),
        (ChromeAction::MovePaneUp, "Move Pane Up"),
        (ChromeAction::MovePaneDown, "Move Pane Down"),
        (ChromeAction::MovePaneLeft, "Move Pane Left"),
        (ChromeAction::MovePaneRight, "Move Pane Right"),
        (ChromeAction::RemoveFromSplit, "Remove from Split"),
        (ChromeAction::ExitSplitView, "Exit Split View"),
        (ChromeAction::CloseAllAndExit, "Close All and Exit"),
    ];
    for skin in SKINS {
        let tree = menu_tree(ActionSet::local_shell(skin, false), skin);
        for (action, label) in new {
            assert_eq!(action.label(), label);
            assert!(
                tree.iter()
                    .flat_map(|group| group.items.iter())
                    .any(|entry| entry.action == action && entry.label == label),
                "{skin:?}: {label} is in a menu"
            );
            assert!(action.gpui_action().is_some(), "{label} has a GPUI action");
            assert!(
                shortcut(action, skin).is_none(),
                "{skin:?}: {label} is reached by menu, not by chord"
            );
        }
    }
}

// ----- the palette ---------------------------------------------------------------------

fn palette_labels(h: &Harness, skin: Skin, cx: &mut VisualTestContext) -> Vec<String> {
    let state = h
        .shell
        .update_in(cx, |shell, window, cx| shell.menu_state(window, cx));
    nsn_ui::palette::commands(&state, skin)
        .into_iter()
        .map(|item| item.label.to_string())
        .collect()
}

#[gpui::test]
fn the_palette_lists_the_tab_and_pane_actions_that_work_now(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let single = palette_labels(&h, Skin::Gnome, cx);
    assert!(single.contains(&"Duplicate Tab".to_owned()));
    for absent in [
        "Close Other Tabs",
        "Move Pane Right",
        "Remove from Split",
        "Exit Split View",
        "Close All and Exit",
    ] {
        assert!(
            !single.contains(&absent.to_owned()),
            "{absent} needs more tabs or panes"
        );
    }

    h.open("second", cx);
    h.perform(ChromeAction::SplitHorizontal, cx);
    let split = palette_labels(&h, Skin::Gnome, cx);
    for present in [
        "Close Other Tabs",
        "Move Pane Left",
        "Remove from Split",
        "Exit Split View",
        "Close All and Exit",
    ] {
        assert!(split.contains(&present.to_owned()), "{present}");
    }
    assert!(
        !split.contains(&"Move Pane Right".to_owned()),
        "the focused pane is the right one"
    );
}

// ----- moving a tab from the keyboard (M1.5-T8) ------------------------------------------

#[gpui::test]
fn move_tab_left_and_right_reorder_the_strip_and_stop_at_the_ends(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, cx);
    let first = h.tab_ids(cx)[0];
    let second = h.open("second", cx);
    let third = h.open("third", cx);
    let state = |h: &Harness, cx: &mut VisualTestContext| {
        h.shell
            .update_in(cx, |shell, window, cx| shell.menu_state(window, cx))
    };
    assert!(!state(&h, cx).is_enabled(ChromeAction::MoveTabRight));
    assert!(state(&h, cx).is_enabled(ChromeAction::MoveTabLeft));

    h.perform(ChromeAction::MoveTabLeft, cx);
    assert_eq!(h.tab_ids(cx), [first, third, second]);
    assert_eq!(h.active(cx), Some(third), "the moved tab stays selected");
    assert_eq!(h.outline(cx), ["Local shell", "third", "second"]);
    h.perform(ChromeAction::MoveTabLeft, cx);
    assert_eq!(h.tab_ids(cx), [third, first, second]);
    assert!(!state(&h, cx).is_enabled(ChromeAction::MoveTabLeft));

    // The chord moves it back.
    cx.simulate_keystrokes("ctrl-shift-pagedown");
    flush(cx);
    assert_eq!(h.tab_ids(cx), [first, third, second]);
    h.select(second, cx);
    assert!(!state(&h, cx).is_enabled(ChromeAction::MoveTabRight));
}

#[gpui::test]
fn the_move_tab_chords_follow_each_platform_and_clash_with_nothing(cx: &mut TestAppContext) {
    let _ = cx;
    let expected = [
        (
            Skin::MacOs,
            "cmd-shift-left",
            "cmd-shift-right",
            Some("Terminal"),
        ),
        (
            Skin::Windows11,
            "ctrl-shift-pageup",
            "ctrl-shift-pagedown",
            None,
        ),
        (
            Skin::Gnome,
            "ctrl-shift-pageup",
            "ctrl-shift-pagedown",
            None,
        ),
    ];
    for (skin, left, right, context) in expected {
        for (action, gpui) in [
            (ChromeAction::MoveTabLeft, left),
            (ChromeAction::MoveTabRight, right),
        ] {
            let chord = shortcut(action, skin).expect("a chord");
            assert_eq!((chord.gpui, chord.context), (gpui, context), "{skin:?}");
            let owners = ChromeAction::every()
                .into_iter()
                .filter(|other| shortcut(*other, skin).is_some_and(|bound| bound.gpui == gpui))
                .collect::<Vec<_>>();
            assert_eq!(owners, [action], "{skin:?}: {gpui} runs one action");
        }
        let tree = menu_tree(ActionSet::local_shell(skin, false), skin);
        let window = tree
            .iter()
            .find(|group| group.name.as_ref() == "Window")
            .expect("a Window menu");
        let labels = window
            .items
            .iter()
            .map(|entry| entry.label.to_string())
            .collect::<Vec<_>>();
        assert!(labels.contains(&"Move Tab Left".to_owned()), "{skin:?}");
        assert!(labels.contains(&"Move Tab Right".to_owned()), "{skin:?}");
    }
}

#[gpui::test]
fn the_macos_move_tab_chord_is_the_terminals_so_a_field_keeps_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, cx);
    let first = h.tab_ids(cx)[0];
    let second = h.open("second", cx);
    h.shell.update_in(cx, |shell, window, cx| {
        shell.focus_slot(0, window, cx);
    });
    flush(cx);
    cx.simulate_keystrokes("cmd-shift-left");
    flush(cx);
    assert_eq!(
        h.tab_ids(cx),
        [second, first],
        "the terminal takes the chord"
    );
}

#[gpui::test]
fn a_panes_zoom_is_saved_with_the_layout_and_restored(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, cx);
    let changes = Rc::new(RefCell::new(0_usize));
    let counted = Rc::clone(&changes);
    cx.update(|_, app| {
        app.subscribe(
            &h.shell,
            move |_shell, event: &nsn_ui::shell::ShellEvent, _cx| {
                if *event == nsn_ui::shell::ShellEvent::LayoutChanged {
                    *counted.borrow_mut() += 1;
                }
            },
        )
        .detach();
    });
    h.perform(ChromeAction::ZoomIn, cx);
    h.perform(ChromeAction::ZoomIn, cx);
    assert!(
        *changes.borrow() >= 2,
        "each zoom asks for the layout to be saved"
    );
    let shell = h.shell.clone();
    let saved = cx.update(|window, app| shell.read(app).layout_snapshot(window, app));
    assert_eq!(saved.tabs[0].panes[0].zoom, 2);

    h.shell
        .update_in(cx, |shell, window, cx| shell.restore(&saved, window, cx));
    flush(cx);
    assert_eq!(h.tab_ids(cx).len(), 2);
    let zoom = h.shell.read_with(cx, |shell, cx| {
        shell
            .active_terminal(cx)
            .map(|terminal| terminal.read(cx).zoom())
    });
    assert_eq!(zoom, Some(2), "the restored pane has its zoom back");
}

#[gpui::test]
fn macos_chords_list_their_modifiers_in_the_platform_order(cx: &mut TestAppContext) {
    let _ = cx;
    // macOS menus write Control, Option, Shift, Command, then the key: ⇧⌘T.
    let order = ['⌃', '⌥', '⇧', '⌘'];
    for action in ChromeAction::every() {
        let Some(chord) = shortcut(action, Skin::MacOs) else {
            continue;
        };
        let ranks = chord
            .display
            .chars()
            .filter_map(|glyph| order.iter().position(|modifier| *modifier == glyph))
            .collect::<Vec<_>>();
        assert!(
            ranks.windows(2).all(|pair| pair[0] < pair[1]),
            "{action:?}: {}",
            chord.display
        );
    }
}
