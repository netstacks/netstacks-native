//! The action model, the shared context menu, the global Edit menu, text-field
//! editing and the window and tab actions of M1.5-T1.
//!
//! Everything runs on fakes: a tab source the test drives and a window
//! spawner that opens test windows. No threads, PTYs or sockets are involved.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::io;
use std::rc::Rc;
use std::sync::mpsc;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable, IntoElement,
    Modifiers, MouseButton, OwnedMenuItem, Pixels, Point, Render, Role, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, point, prelude::*, px,
};
use nsn_core::{BackendIdentity, ConnectTarget};
use nsn_ui::shell::{
    ShellEvent, ShellView, TabCommand, TabEventSender, TabRequest, TabSource, WindowSeed,
    WindowSpawner,
};
use nsn_ui::skin::actions::{CopySelection, Cut, NextTab, Paste, SelectAll};
use nsn_ui::skin::{
    ActionSet, ActionState, ChromeAction, context_items, install_chrome, install_menus, menu_tree,
    shortcut,
};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::{
    ContextMenu, ContextMenuItem, Form, MenuPlacement, Modal, Popover, PopoverItem, PopoverKind,
    TextField,
};

const SKIN: Skin = Skin::Gnome;
const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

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

fn press(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    flush(cx);
}

fn center(bounds: Bounds<Pixels>) -> Point<Pixels> {
    bounds.center()
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()))
}

// ----- the widget on its own --------------------------------------------------

/// A window with a text field, a popover, a modal and two context menus.
struct Host {
    field: Entity<TextField>,
    popover: Entity<Popover>,
    modal: Entity<Modal>,
    menu: Entity<ContextMenu>,
    second: Entity<ContextMenu>,
    focus: FocusHandle,
}

impl Host {
    fn new(cx: &mut Context<Self>) -> Self {
        let theme = theme();
        Self {
            field: cx.new(|cx| TextField::new("field", "Name", "Name", theme, cx)),
            popover: cx.new(|cx| {
                let item = PopoverItem::new("Item", cx, |_window, _cx| {});
                Popover::new(
                    "popover",
                    "Popover",
                    "Popover",
                    gpui::size(px(200.), px(120.)),
                    theme,
                    cx,
                )
                .with_kind(PopoverKind::List)
                .with_items([item])
            }),
            modal: cx
                .new(|cx| Modal::new("modal", "Modal", "Close", |_, _| Form::new(), theme, cx)),
            menu: cx.new(|cx| ContextMenu::new("menu", theme, cx)),
            second: cx.new(|cx| ContextMenu::new("second", theme, cx)),
            focus: cx.focus_handle(),
        }
    }
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("host")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(self.field.clone())
            .child(self.popover.clone())
            .child(self.modal.clone())
            .child(self.menu.clone())
            .child(self.second.clone())
    }
}

type Chosen = Rc<RefCell<Vec<&'static str>>>;

/// Copy, a disabled Cut, Paste, a separator, a Split submenu, a checked item
/// and Select All.
fn sample(chosen: &Chosen) -> Vec<ContextMenuItem> {
    let pick = |name: &'static str| {
        let chosen = Rc::clone(chosen);
        move |_window: &mut Window, _cx: &mut App| chosen.borrow_mut().push(name)
    };
    vec![
        ContextMenuItem::entry("copy", "Copy", pick("copy")).with_accelerator("Ctrl+Shift+C"),
        ContextMenuItem::entry("cut", "Cut", pick("cut")).with_enabled(false),
        ContextMenuItem::entry("paste", "Paste", pick("paste")),
        ContextMenuItem::separator(),
        ContextMenuItem::submenu(
            "split",
            "Split",
            [
                ContextMenuItem::entry("right", "Split Right", pick("right")),
                ContextMenuItem::entry("down", "Split Down", pick("down")),
            ],
        ),
        ContextMenuItem::entry("wrap", "Wrap Lines", pick("wrap")).with_checked(true),
        ContextMenuItem::entry("all", "Select All", pick("all")),
    ]
}

fn host(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    let (host, cx) = cx.add_window_view(|_window, cx| Host::new(cx));
    flush(cx);
    (host, cx)
}

fn open_at(
    host: &Entity<Host>,
    items: Vec<ContextMenuItem>,
    at: Point<Pixels>,
    cx: &mut VisualTestContext,
) {
    let menu = host.read_with(cx, |host, _| host.menu.clone());
    menu.update_in(cx, |menu, window, cx| {
        menu.open("Actions", items, MenuPlacement::Pointer(at), window, cx);
    });
    flush(cx);
}

/// The name of the highlighted row of each open level.
fn highlighted(menu: &Entity<ContextMenu>, cx: &mut VisualTestContext) -> Vec<Option<String>> {
    menu.read_with(cx, |menu, _| {
        menu.accessibility()
            .levels
            .iter()
            .map(|level| {
                level
                    .iter()
                    .find(|item| item.highlighted)
                    .map(|item| item.name.to_string())
            })
            .collect()
    })
}

fn menu_of(host: &Entity<Host>, cx: &mut VisualTestContext) -> Entity<ContextMenu> {
    host.read_with(cx, |host, _| host.menu.clone())
}

fn focus_field(host: &Entity<Host>, cx: &mut VisualTestContext) -> FocusHandle {
    let field = host.read_with(cx, |host, cx| host.field.read(cx).focus_handle(cx));
    cx.update(|window, app| window.focus(&field, app));
    flush(cx);
    field
}

#[gpui::test]
fn the_menu_reports_menu_roles_names_shortcuts_and_states(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    let menu = menu_of(&host, cx);
    let accessibility = menu.read_with(cx, |menu, _| menu.accessibility());
    assert!(accessibility.open);
    assert_eq!(accessibility.label.as_ref(), "Actions");
    let root = &accessibility.levels[0];
    assert_eq!(
        root.iter().map(|item| item.role).collect::<Vec<_>>(),
        [
            Role::MenuItem,
            Role::MenuItem,
            Role::MenuItem,
            Role::Splitter,
            Role::MenuItem,
            Role::MenuItemCheckBox,
            Role::MenuItem,
        ]
    );
    assert_eq!(
        root.iter()
            .map(|item| item.name.to_string())
            .collect::<Vec<_>>(),
        [
            "Copy",
            "Cut",
            "Paste",
            "",
            "Split",
            "Wrap Lines",
            "Select All"
        ]
    );
    assert_eq!(root[0].shortcut.as_deref(), Some("Ctrl+Shift+C"));
    assert!(!root[1].enabled, "Cut is disabled");
    assert_eq!(root[4].submenu, Some(false));
    assert_eq!(root[5].checked, Some(true));
    assert_eq!(root[0].checked, None);
    // Every row is drawn, and the menu is a panel of its own.
    for selector in [
        "menu-item:Copy",
        "menu-item:Cut",
        "menu-item:Split",
        "menu-item:Wrap Lines",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    assert!(cx.debug_bounds("context-menu-panel-0").is_some());

    press("down", cx);
    press("down", cx);
    press("down", cx);
    press("right", cx);
    let accessibility = menu.read_with(cx, |menu, _| menu.accessibility());
    assert_eq!(accessibility.levels.len(), 2);
    assert_eq!(accessibility.levels[0][4].submenu, Some(true));
    assert_eq!(
        accessibility.levels[1]
            .iter()
            .map(|item| (item.role, item.name.to_string()))
            .collect::<Vec<_>>(),
        [
            (Role::MenuItem, "Split Right".to_owned()),
            (Role::MenuItem, "Split Down".to_owned()),
        ]
    );
    assert!(cx.debug_bounds("context-menu-panel-1").is_some());
}

#[gpui::test]
fn arrows_skip_separators_and_disabled_items_and_wrap(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    let menu = menu_of(&host, cx);
    assert_eq!(
        highlighted(&menu, cx),
        [None],
        "nothing is highlighted on open"
    );
    press("down", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Copy".to_owned())]);
    press("down", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Paste".to_owned())]);
    press("down", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Split".to_owned())]);
    press("end", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Select All".to_owned())]);
    press("down", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Copy".to_owned())], "wraps");
    press("up", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Select All".to_owned())]);
    press("home", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Copy".to_owned())]);
}

#[gpui::test]
fn submenus_open_with_right_and_enter_and_close_with_left_and_escape(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    let field = focus_field(&host, cx);
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    let menu = menu_of(&host, cx);
    press("down down down", cx);
    press("right", cx);
    assert_eq!(
        highlighted(&menu, cx),
        [Some("Split".to_owned()), Some("Split Right".to_owned())]
    );
    press("left", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Split".to_owned())]);
    press("enter", cx);
    assert_eq!(
        highlighted(&menu, cx),
        [Some("Split".to_owned()), Some("Split Right".to_owned())]
    );
    press("escape", cx);
    assert!(
        menu.read_with(cx, |menu, _| menu.is_open()),
        "Escape closes the submenu first"
    );
    assert_eq!(highlighted(&menu, cx), [Some("Split".to_owned())]);
    press("right down enter", cx);
    assert_eq!(*chosen.borrow(), ["down"]);
    assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
    cx.update(|window, _| assert!(field.is_focused(window), "the keyboard goes back"));
}

#[gpui::test]
fn type_ahead_selects_by_first_letter_and_cycles(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    let menu = menu_of(&host, cx);
    press("s", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Split".to_owned())]);
    press("s", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Select All".to_owned())]);
    press("s", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Split".to_owned())], "wraps");
    // Cut starts with c too, but it is disabled.
    press("c", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Copy".to_owned())]);
    press("c", cx);
    assert_eq!(highlighted(&menu, cx), [Some("Copy".to_owned())]);
    press("enter", cx);
    assert_eq!(*chosen.borrow(), ["copy"]);
}

#[gpui::test]
fn a_disabled_item_cannot_run_by_click_or_hover(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    let menu = menu_of(&host, cx);
    let cut = cx.debug_bounds("menu-item:Cut").expect("the Cut row");
    cx.simulate_mouse_move(center(cut), None, Modifiers::none());
    flush(cx);
    assert_eq!(highlighted(&menu, cx), [None]);
    cx.simulate_click(center(cut), Modifiers::none());
    flush(cx);
    assert!(chosen.borrow().is_empty());
    assert!(menu.read_with(cx, |menu, _| menu.is_open()));

    // An enabled row runs on a click and closes the menu.
    let paste = cx.debug_bounds("menu-item:Paste").expect("the Paste row");
    cx.simulate_click(center(paste), Modifiers::none());
    flush(cx);
    assert_eq!(*chosen.borrow(), ["paste"]);
    assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
}

#[gpui::test]
fn hovering_a_submenu_row_opens_it(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    let menu = menu_of(&host, cx);
    let split = cx.debug_bounds("menu-item:Split").expect("the Split row");
    cx.simulate_mouse_move(center(split), None, Modifiers::none());
    flush(cx);
    let accessibility = menu.read_with(cx, |menu, _| menu.accessibility());
    assert_eq!(accessibility.levels.len(), 2);
    let right = cx
        .debug_bounds("menu-item:Split Right")
        .expect("the submenu row");
    assert!(
        right.left() >= split.right() - px(1.),
        "the submenu opens beside its row"
    );
    cx.simulate_click(center(right), Modifiers::none());
    flush(cx);
    assert_eq!(*chosen.borrow(), ["right"]);
}

#[gpui::test]
fn escape_closes_and_returns_the_keyboard_but_an_outside_click_leaves_it(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    let field = focus_field(&host, cx);
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    let menu = menu_of(&host, cx);
    let menu_focus = menu.read_with(cx, |menu, _| menu.focus_handle());
    cx.update(|window, _| assert!(menu_focus.is_focused(window), "the menu has the keyboard"));
    press("escape", cx);
    assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
    cx.update(|window, _| assert!(field.is_focused(window)));

    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    let panel = menu.read_with(cx, |menu, _| menu.panel_bounds()[0]);
    let outside = point(panel.right() + px(100.), panel.bottom() + px(100.));
    cx.simulate_mouse_down(outside, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::none());
    flush(cx);
    assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
    assert!(chosen.borrow().is_empty());
    let host_focus = host.read_with(cx, |host, _| host.focus.clone());
    cx.update(|window, _| {
        assert!(
            host_focus.is_focused(window),
            "the click put the keyboard where it landed"
        );
    });

    // Tab closes it too.
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    press("tab", cx);
    assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
}

#[gpui::test]
fn one_menu_per_window_and_popovers_and_modals_close_it(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    let (menu, second, popover, modal, focus) = host.read_with(cx, |host, _| {
        (
            host.menu.clone(),
            host.second.clone(),
            host.popover.clone(),
            host.modal.clone(),
            host.focus.clone(),
        )
    });
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    second.update_in(cx, |second, window, cx| {
        second.open(
            "Other",
            sample(&chosen),
            MenuPlacement::Pointer(point(px(80.), px(80.))),
            window,
            cx,
        );
    });
    flush(cx);
    assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
    assert!(second.read_with(cx, |menu, _| menu.is_open()));

    popover.update_in(cx, Popover::open);
    flush(cx);
    assert!(
        !second.read_with(cx, |menu, _| menu.is_open()),
        "a popover closes it"
    );
    open_at(&host, sample(&chosen), point(px(40.), px(40.)), cx);
    assert!(
        !popover.read_with(cx, |popover, _| popover.is_open()),
        "and it closes a popover"
    );

    modal.update_in(cx, |modal, window, cx| modal.open(&focus, window, cx));
    flush(cx);
    assert!(
        !menu.read_with(cx, |menu, _| menu.is_open()),
        "a modal closes it"
    );
}

#[gpui::test]
fn the_menu_stays_inside_the_window(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let chosen = Chosen::default();
    let viewport = cx.update(|window, _| window.viewport_size());
    let corner = point(viewport.width - px(4.), viewport.height - px(4.));
    open_at(&host, sample(&chosen), corner, cx);
    let menu = menu_of(&host, cx);
    let panel = menu.read_with(cx, |menu, _| menu.panel_bounds()[0]);
    assert!(panel.size.width > px(0.) && panel.size.height > px(0.));
    assert!(panel.left() >= px(0.) && panel.top() >= px(0.), "{panel:?}");
    assert!(
        panel.right() <= viewport.width && panel.bottom() <= viewport.height,
        "{panel:?} in {viewport:?}"
    );
    // At the corner it opens up and to the left of the pointer.
    assert!(panel.right() <= corner.x + px(1.), "{panel:?}");

    // Under an anchor, its top-left corner is at the anchor's bottom-left one.
    let anchor = Bounds::new(point(px(20.), px(20.)), gpui::size(px(60.), px(24.)));
    menu.update_in(cx, |menu, window, cx| {
        menu.open(
            "Actions",
            sample(&chosen),
            MenuPlacement::Below(anchor),
            window,
            cx,
        );
    });
    flush(cx);
    let panel = menu.read_with(cx, |menu, _| menu.panel_bounds()[0]);
    assert_eq!(panel.origin, point(anchor.left(), anchor.bottom()));
}

// ----- text fields ------------------------------------------------------------

fn field_text(host: &Entity<Host>, cx: &mut VisualTestContext) -> String {
    host.read_with(cx, |host, cx| host.field.read(cx).text().to_owned())
}

fn dispatch(action: &dyn gpui::Action, cx: &mut VisualTestContext) {
    cx.update(|window, app| window.dispatch_action(action.boxed_clone(), app));
    flush(cx);
}

fn available(action: &dyn gpui::Action, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, app| window.is_action_available(action, app))
}

#[gpui::test]
fn a_text_field_selects_cuts_copies_and_pastes(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    focus_field(&host, cx);
    cx.simulate_input("hello");
    flush(cx);
    assert!(!available(&CopySelection, cx), "nothing selected");
    assert!(!available(&Cut, cx));
    assert!(available(&Paste, cx));
    assert!(available(&SelectAll, cx));

    press("shift-left shift-left", cx);
    let selected = host.read_with(cx, |host, cx| {
        host.field.read(cx).selected_text().map(str::to_owned)
    });
    assert_eq!(selected.as_deref(), Some("lo"));
    assert!(available(&CopySelection, cx) && available(&Cut, cx));
    dispatch(&CopySelection, cx);
    assert_eq!(clipboard(cx).as_deref(), Some("lo"));
    dispatch(&Cut, cx);
    assert_eq!(field_text(&host, cx), "hel");
    assert_eq!(clipboard(cx).as_deref(), Some("lo"));

    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("p!".to_owned())));
    dispatch(&Paste, cx);
    assert_eq!(field_text(&host, cx), "help!");

    // Select All, then typing replaces the selection.
    dispatch(&SelectAll, cx);
    cx.simulate_input("new");
    flush(cx);
    assert_eq!(field_text(&host, cx), "new");

    // Left without Shift collapses a selection to its start.
    dispatch(&SelectAll, cx);
    press("left", cx);
    press("backspace", cx);
    assert_eq!(field_text(&host, cx), "new", "the cursor is at the start");
    press("delete", cx);
    assert_eq!(field_text(&host, cx), "ew");
}

#[gpui::test]
fn a_masked_field_never_puts_its_text_on_the_clipboard(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    host.update(cx, |host, cx| {
        host.field
            .update(cx, |field, cx| field.set_masked(true, cx));
    });
    focus_field(&host, cx);
    cx.simulate_input("secret");
    flush(cx);
    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("before".to_owned())));
    dispatch(&SelectAll, cx);
    assert!(
        !available(&CopySelection, cx),
        "Copy is disabled in a masked field"
    );
    assert!(!available(&Cut, cx));
    dispatch(&CopySelection, cx);
    dispatch(&Cut, cx);
    assert_eq!(clipboard(cx).as_deref(), Some("before"));
    assert_eq!(field_text(&host, cx), "secret");
    // Typing still replaces the selection.
    cx.simulate_input("x");
    flush(cx);
    assert_eq!(field_text(&host, cx), "x");
}

// ----- the action model ---------------------------------------------------------

/// Every action of `actions` shown, enabled for every other one.
fn mixed_state(actions: &ActionSet) -> ActionState {
    let enabled = actions
        .iter()
        .enumerate()
        .filter(|(index, _)| index % 2 == 0)
        .map(|(_, action)| action)
        .collect::<BTreeSet<_>>();
    ActionState::new(actions.clone(), |action| enabled.contains(&action))
}

/// `(label, enabled)` of every action item of the installed native menus.
fn native_items(cx: &mut TestAppContext) -> Vec<(String, bool)> {
    cx.update(|app| {
        app.get_menus()
            .expect("installed menus")
            .into_iter()
            .flat_map(|menu| menu.items)
            .filter_map(|item| match item {
                OwnedMenuItem::Action { name, disabled, .. } => Some((name, !disabled)),
                _ => None,
            })
            .collect()
    })
}

#[gpui::test]
fn native_drawn_and_context_menus_are_built_from_one_model(cx: &mut TestAppContext) {
    for skin in SKINS {
        let actions = ActionSet::local_shell(skin, true)
            .with_clipboard_history()
            .with_sessions()
            .with_vault()
            .with_windows()
            .with_host_keys();
        let state = mixed_state(&actions);
        let tree = menu_tree(&state, skin);
        let entries = tree
            .iter()
            .flat_map(|group| &group.items)
            .collect::<Vec<_>>();
        assert_eq!(
            entries.len(),
            actions.iter().count(),
            "every shown action is listed"
        );
        for entry in &entries {
            assert_eq!(entry.label, entry.action.menu_label());
            assert_eq!(entry.accelerator, shortcut(entry.action, skin));
            assert_eq!(entry.enabled, state.is_enabled(entry.action));
        }

        // The native menu bar.
        cx.update(|app| install_menus(app, skin, &state));
        let expected = entries
            .iter()
            .map(|entry| (entry.label.to_string(), entry.enabled))
            .collect::<Vec<_>>();
        assert_eq!(native_items(cx), expected, "{skin:?} native menus");

        // Context menus of the same actions, group by group, separators where
        // the menu bar has them.
        for group in &tree {
            let actions = group
                .items
                .iter()
                .map(|entry| entry.action)
                .collect::<Vec<_>>();
            let items = context_items(&[&actions], &state, skin);
            let rows = items
                .iter()
                .filter(|item| !item.is_separator())
                .map(|item| {
                    (
                        item.label().map(ToString::to_string),
                        item.accelerator().map(ToString::to_string),
                        item.is_enabled(),
                    )
                })
                .collect::<Vec<_>>();
            let expected = group
                .items
                .iter()
                .map(|entry| {
                    (
                        Some(entry.label.to_string()),
                        entry.accelerator.map(|chord| chord.display.to_owned()),
                        entry.enabled,
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(rows, expected, "{skin:?} {}", group.name);
        }
    }
}

#[test]
fn a_missing_feature_is_hidden_and_a_temporary_one_is_disabled() {
    let shown = ActionSet::local_shell(SKIN, false);
    let state = ActionState::new(shown, |action| action != ChromeAction::CloseTabsToRight);
    let tree = menu_tree(&state, SKIN);
    let window = tree
        .iter()
        .find(|group| group.name == "Window")
        .expect("Window menu");
    let entry = |action| window.items.iter().find(|entry| entry.action == action);
    let right = entry(ChromeAction::CloseTabsToRight).expect("shown");
    assert!(!right.enabled, "not applicable now: shown disabled");
    assert!(entry(ChromeAction::CloseAllTabs).is_some_and(|entry| entry.enabled));
    assert!(entry(ChromeAction::ReopenClosedTab).is_some());
    assert!(entry(ChromeAction::GoToLastTab).is_some());
    // No host to open windows: New Window and Move Tab do not exist.
    assert!(entry(ChromeAction::NewWindow).is_none());
    assert!(entry(ChromeAction::PopOutTab).is_none());
    // Close All Tabs is menu-only (owner); Close Tabs to the Right has no chord.
    for skin in SKINS {
        assert!(shortcut(ChromeAction::CloseAllTabs, skin).is_none());
        assert!(shortcut(ChromeAction::CloseTabsToRight, skin).is_none());
        assert!(shortcut(ChromeAction::NewWindow, skin).is_some());
        assert!(shortcut(ChromeAction::ReopenClosedTab, skin).is_some());
        assert!(shortcut(ChromeAction::Cut, skin).is_some());
        assert!(shortcut(ChromeAction::SelectAll, skin).is_some());
    }
    // GNOME's Ctrl+Shift+T is New Tab, so Reopen Closed Tab adds Alt there.
    assert_eq!(
        shortcut(ChromeAction::ReopenClosedTab, Skin::Gnome)
            .expect("a chord")
            .gpui,
        "ctrl-shift-alt-t"
    );
    // A separator divides the Window menu's sections.
    assert!(entry(ChromeAction::CloseOtherTabs).is_some_and(|other| other.separated));
    assert!(!right.separated);
}

// ----- the shell ----------------------------------------------------------------

struct FakeTab {
    target: ConnectTarget,
    _events: TabEventSender,
    _commands: mpsc::Receiver<TabCommand>,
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
            _events: events,
            _commands: commands,
        });
        Ok(input)
    }
}

/// Opens test windows for New Window.
struct FakeSpawner {
    source: Rc<FakeSource>,
    seeds: RefCell<Vec<&'static str>>,
    opened: RefCell<Vec<WindowHandle<ShellView>>>,
    settings_opened: Cell<usize>,
}

impl WindowSpawner for FakeSpawner {
    fn open_settings(&self, _cx: &mut App) {
        self.settings_opened.set(self.settings_opened.get() + 1);
    }

    fn open_saved_layout(&self, _id: &str, _cx: &mut App) {
        panic!("the menu tests never open a saved layout");
    }

    fn open_window(&self, seed: WindowSeed, cx: &mut App) -> Result<(), WindowSeed> {
        self.seeds.borrow_mut().push(match seed {
            WindowSeed::Fresh => "fresh",
            WindowSeed::Moved { .. } => "moved",
            WindowSeed::Restored(_) => "restored",
            WindowSeed::Layout(_) => "layout",
        });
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

struct Harness {
    shell: Entity<ShellView>,
    source: Rc<FakeSource>,
    spawner: Rc<FakeSpawner>,
    events: Rc<RefCell<Vec<ShellEvent>>>,
}

fn harness(cx: &mut TestAppContext, windows: bool) -> (Harness, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let spawner = Rc::new(FakeSpawner {
        source: Rc::clone(&source),
        seeds: RefCell::default(),
        opened: RefCell::default(),
        settings_opened: Cell::new(0),
    });
    let (shell_source, shell_spawner) = (Rc::clone(&source), Rc::clone(&spawner));
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let actions = ActionSet::local_shell(SKIN, false)
            .with_windows()
            .with_settings();
        let mut shell = ShellView::new(SKIN, theme(), actions, shell_source, None, window, cx);
        if windows {
            shell.set_window_spawner(shell_spawner);
        }
        shell
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&events);
    cx.update(|_, app| {
        app.subscribe(&shell, move |_shell, event: &ShellEvent, _cx| {
            recorded.borrow_mut().push(*event);
        })
        .detach();
    });
    flush(cx);
    (
        Harness {
            shell,
            source,
            spawner,
            events,
        },
        cx,
    )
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

impl Harness {
    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn open(&self, host: &str, cx: &mut VisualTestContext) {
        let target = ssh(host);
        let title = host.to_owned();
        self.shell.update_in(cx, |shell, window, cx| {
            shell.open_target(target, title, window, cx);
        });
        flush(cx);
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

    fn active_title(&self, cx: &mut VisualTestContext) -> Option<String> {
        let strip = self.shell.read_with(cx, |shell, _| shell.tab_strip());
        strip.read_with(cx, |strip, _| {
            strip.active_tab().map(|tab| tab.title.to_string())
        })
    }

    fn state(&self, cx: &mut VisualTestContext) -> ActionState {
        self.shell
            .update_in(cx, |shell, window, cx| shell.menu_state(window, cx))
    }

    fn context_menu(&self, cx: &mut VisualTestContext) -> Entity<ContextMenu> {
        self.shell.read_with(cx, |shell, _| shell.context_menu())
    }

    /// `(name, enabled)` of the open context menu's rows.
    fn context_rows(&self, cx: &mut VisualTestContext) -> Vec<(String, bool)> {
        let menu = self.context_menu(cx);
        menu.read_with(cx, |menu, _| {
            menu.accessibility()
                .levels
                .first()
                .map_or_else(Vec::new, |level| {
                    level
                        .iter()
                        .map(|item| (item.name.to_string(), item.enabled))
                        .collect()
                })
        })
    }

    fn right_click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx.debug_bounds(selector).expect("the element is drawn");
        cx.simulate_mouse_down(center(bounds), MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(center(bounds), MouseButton::Right, Modifiers::none());
        flush(cx);
    }
}

fn rows(expected: [(&str, bool); 4]) -> Vec<(String, bool)> {
    expected
        .iter()
        .map(|(name, enabled)| ((*name).to_owned(), *enabled))
        .collect()
}

#[gpui::test]
fn the_shell_menus_agree_and_follow_the_state(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, true);
    h.perform(ChromeAction::NewTab, cx);
    let state = h.state(cx);
    let tree = menu_tree(&state, SKIN);
    // The drawn application menu lists the same items, chords and states:
    // one submenu row per group, a separator between sections.
    h.perform(ChromeAction::OpenMenu, cx);
    let menu = h.shell.read_with(cx, |shell, _| shell.application_menu());
    let (rows, drawn) = menu.read_with(cx, |menu, _| {
        let rows = menu
            .items()
            .iter()
            .map(|item| item.label().map(ToString::to_string))
            .collect::<Vec<_>>();
        let drawn = menu
            .items()
            .iter()
            .filter_map(ContextMenuItem::submenu_items)
            .flatten()
            .filter(|item| !item.is_separator())
            .map(|item| {
                (
                    item.label().expect("a label").to_string(),
                    item.accelerator().map(ToString::to_string),
                    item.is_enabled(),
                )
            })
            .collect::<Vec<_>>();
        (rows, drawn)
    });
    let groups = tree
        .iter()
        .map(|group| Some(group.name.to_string()))
        .collect::<Vec<_>>();
    assert_eq!(rows, groups);
    let expected = tree
        .iter()
        .flat_map(|group| &group.items)
        .map(|entry| {
            (
                entry.label.to_string(),
                entry.accelerator.map(|chord| chord.display.to_owned()),
                entry.enabled,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(drawn, expected);
    h.perform(ChromeAction::OpenMenu, cx);
    assert!(!h.shell.read_with(cx, ShellView::is_menu_open));
    // So does the native menu bar, kept in step as the state changes.
    let native = |cx: &mut VisualTestContext, label: &str| {
        cx.update(|_, app| {
            app.get_menus()
                .expect("installed menus")
                .into_iter()
                .flat_map(|menu| menu.items)
                .find_map(|item| match item {
                    OwnedMenuItem::Action { name, disabled, .. } if name == label => {
                        Some(!disabled)
                    }
                    _ => None,
                })
        })
    };
    assert_eq!(
        native(cx, "Close Tabs to the Right"),
        Some(false),
        "on the last tab"
    );
    assert!(!state.is_enabled(ChromeAction::ReopenClosedTab));
    // With the keyboard in the terminal, the Edit actions are the terminal's;
    // Copy waits for a selection.
    assert!(!state.is_enabled(ChromeAction::Cut));
    assert!(!state.is_enabled(ChromeAction::Copy));
    for action in [
        ChromeAction::Paste,
        ChromeAction::PasteRaw,
        ChromeAction::SelectAll,
    ] {
        assert!(state.is_enabled(action), "{action:?}");
    }
    h.perform(ChromeAction::GoToTab(1), cx);
    assert_eq!(native(cx, "Close Tabs to the Right"), Some(true));
    assert!(h.state(cx).is_enabled(ChromeAction::CloseTabsToRight));
    h.perform(ChromeAction::CloseTabsToRight, cx);
    assert_eq!(native(cx, "Reopen Closed Tab"), Some(true));
    assert_eq!(native(cx, "Close Tabs to the Right"), Some(false));

    // A disabled action has no handler, which is how macOS greys it.
    assert!(!available(&NextTab, cx), "one tab: Next Tab does nothing");
    h.perform(ChromeAction::NewTab, cx);
    assert!(available(&NextTab, cx));
}

#[gpui::test]
fn close_tabs_to_the_right_go_to_last_and_reopen_closed_tabs(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, true);
    for host in ["r1", "r2", "r3"] {
        h.open(host, cx);
    }
    assert_eq!(h.titles(cx).len(), 4);
    h.perform(ChromeAction::GoToTab(2), cx);
    assert_eq!(h.active_title(cx).as_deref(), Some("r1"));
    h.perform(ChromeAction::GoToLastTab, cx);
    assert_eq!(h.active_title(cx).as_deref(), Some("r3"));

    h.perform(ChromeAction::GoToTab(2), cx);
    h.perform(ChromeAction::CloseTabsToRight, cx);
    assert_eq!(h.titles(cx).len(), 2);
    assert_eq!(
        h.active_title(cx).as_deref(),
        Some("r1"),
        "the selected tab stays"
    );

    // Reopen brings back the most recently closed first, to the same target.
    let opened = h.source.tabs.borrow().len();
    h.perform(ChromeAction::ReopenClosedTab, cx);
    assert_eq!(h.active_title(cx).as_deref(), Some("r2"));
    assert_eq!(h.source.tabs.borrow().len(), opened + 1, "a fresh session");
    assert_eq!(
        h.source.tabs.borrow().last().map(|tab| tab.target.clone()),
        Some(ssh("r2"))
    );
    h.perform(ChromeAction::ReopenClosedTab, cx);
    assert_eq!(h.active_title(cx).as_deref(), Some("r3"));
    assert!(
        !h.state(cx).is_enabled(ChromeAction::ReopenClosedTab),
        "nothing left"
    );
}

#[gpui::test]
fn the_closed_tab_stack_keeps_the_last_ten(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, true);
    for index in 0..12 {
        h.open(&format!("h{index}"), cx);
    }
    for _ in 0..12 {
        h.perform(ChromeAction::CloseTab, cx);
    }
    let mut reopened = Vec::new();
    while h.state(cx).is_enabled(ChromeAction::ReopenClosedTab) {
        h.perform(ChromeAction::ReopenClosedTab, cx);
        reopened.push(h.active_title(cx).unwrap_or_default());
    }
    assert_eq!(reopened.len(), 10);
    assert_eq!(
        reopened.first().map(String::as_str),
        Some("h0"),
        "newest first"
    );
    assert_eq!(reopened.last().map(String::as_str), Some("h9"));
}

#[gpui::test]
fn close_all_tabs_closes_the_window(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, true);
    h.open("r1", cx);
    assert!(h.state(cx).is_enabled(ChromeAction::CloseAllTabs));
    let window = cx.window_handle();
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::CloseAllTabs, window, cx);
    });
    cx.run_until_parked();
    assert!(
        cx.update_window(window, |_, _, _| ()).is_err(),
        "the window is gone"
    );
    assert!(
        h.events
            .borrow()
            .contains(&ShellEvent::WindowCloseRequested),
        "closing the last tab closes the window"
    );
}

#[gpui::test]
fn new_window_opens_a_fresh_window_through_the_host(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, true);
    assert!(h.state(cx).is_enabled(ChromeAction::NewWindow));
    h.perform(ChromeAction::NewWindow, cx);
    assert_eq!(*h.spawner.seeds.borrow(), ["fresh"]);
    let opened = h.spawner.opened.borrow()[0];
    let tabs = cx.update(|_, app| {
        opened
            .read_with(app, |shell, _| shell.tab_count())
            .expect("the new window")
    });
    assert_eq!(tabs, 1, "one local shell");
}

#[gpui::test]
fn without_a_host_for_windows_new_window_does_not_exist(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, false);
    let state = h.state(cx);
    assert!(!state.is_shown(ChromeAction::NewWindow));
    assert!(!state.is_shown(ChromeAction::PopOutTab));
}

#[gpui::test]
fn settings_opens_the_settings_window_through_the_host(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, true);
    let state = h.state(cx);
    assert!(state.is_enabled(ChromeAction::Settings));
    let tree = menu_tree(&state, SKIN);
    let entry = tree
        .iter()
        .flat_map(|group| group.items.iter())
        .find(|entry| entry.action == ChromeAction::Settings)
        .expect("Settings is in a menu");
    assert_eq!(entry.accelerator.map(|chord| chord.display), Some("Ctrl+,"));
    h.perform(ChromeAction::Settings, cx);
    assert_eq!(h.spawner.settings_opened.get(), 1);
}

#[gpui::test]
fn without_a_host_settings_does_not_exist(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, false);
    assert!(!h.state(cx).is_shown(ChromeAction::Settings));
}

#[gpui::test]
fn the_global_menu_follows_what_was_right_clicked(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, true);
    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("a terminal");
    terminal.update(cx, |terminal, cx| terminal.feed(b"hello world", cx));
    flush(cx);

    // A right-click on the terminal opens the terminal's own menu: it has no
    // Cut, and Copy waits for a selection.
    Harness::right_click("terminal-view", cx);
    let terminal_rows = h
        .context_rows(cx)
        .into_iter()
        .filter(|(name, _)| !name.is_empty())
        .collect::<Vec<_>>();
    assert!(terminal_rows.contains(&("Copy".to_owned(), false)));
    assert!(terminal_rows.contains(&("Paste".to_owned(), true)));
    assert!(terminal_rows.contains(&("Select All".to_owned(), true)));
    assert!(!terminal_rows.iter().any(|(name, _)| name == "Cut"));
    press("escape", cx);
    Harness::right_click("terminal-view", cx);
    // Select All from the menu selects the terminal's text.
    press("s enter", cx);
    let selection = terminal.read_with(cx, |terminal, _| terminal.copy_selection());
    assert!(
        selection
            .as_deref()
            .is_some_and(|text| text.contains("hello world")),
        "{selection:?}"
    );
    let terminal_focus = terminal.read_with(cx, Focusable::focus_handle);
    cx.update(|window, _| assert!(terminal_focus.is_focused(window)));

    // A text field takes all four, each while it applies.
    h.perform(ChromeAction::Find, cx);
    cx.simulate_input("abc");
    flush(cx);
    // The menu bar follows the field too: nothing to cut or copy yet.
    let state = h.state(cx);
    assert!(!state.is_enabled(ChromeAction::Cut) && !state.is_enabled(ChromeAction::Copy));
    assert!(state.is_enabled(ChromeAction::Paste) && state.is_enabled(ChromeAction::PasteRaw));
    Harness::right_click("text-field: Find in terminal", cx);
    assert_eq!(
        h.context_rows(cx),
        rows([
            ("Cut", false),
            ("Copy", false),
            ("Paste", true),
            ("Select All", true)
        ])
    );
    press("escape", cx);
    dispatch(&SelectAll, cx);
    Harness::right_click("text-field: Find in terminal", cx);
    assert_eq!(
        h.context_rows(cx),
        rows([
            ("Cut", true),
            ("Copy", true),
            ("Paste", true),
            ("Select All", true)
        ])
    );
    // Copy runs on the field, not the terminal (the first `c` is Cut).
    press("c c enter", cx);
    assert_eq!(clipboard(cx).as_deref(), Some("abc"));

    // Bare chrome takes no keyboard and has nothing to edit.
    h.shell.update_in(cx, |shell, window, cx| {
        shell.open_fallback_menu(point(px(4.), px(4.)), window, cx);
    });
    flush(cx);
    assert_eq!(
        h.context_rows(cx),
        rows([
            ("Cut", false),
            ("Copy", false),
            ("Paste", false),
            ("Select All", false)
        ])
    );
}

#[gpui::test]
fn opening_a_modal_closes_the_shell_context_menu(cx: &mut TestAppContext) {
    let (h, cx) = harness(cx, true);
    Harness::right_click("terminal-view", cx);
    let menu = h.context_menu(cx);
    assert!(menu.read_with(cx, |menu, _| menu.is_open()));
    // Paste of two lines opens the Paste review modal.
    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("a\nb\n".to_owned())));
    h.perform(ChromeAction::Paste, cx);
    assert!(!menu.read_with(cx, |menu, _| menu.is_open()));
}

#[gpui::test]
fn the_macos_skin_draws_its_menu_where_the_host_has_no_menu_bar(cx: &mut TestAppContext) {
    let skin = Skin::MacOs;
    for native in [false, true] {
        let source = Rc::new(FakeSource::default());
        let spawner = Rc::new(FakeSpawner {
            source: Rc::clone(&source),
            seeds: RefCell::default(),
            opened: RefCell::default(),
            settings_opened: Cell::new(0),
        });
        let actions = ActionSet::local_shell(skin, false)
            .with_windows()
            .with_settings();
        cx.update(|app| install_chrome(app, skin, &actions).expect("chrome installs"));
        let (shell_source, shell_spawner) = (Rc::clone(&source), Rc::clone(&spawner));
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            let mut shell = ShellView::new(
                skin,
                tokens(skin, Theme::dark()),
                actions,
                shell_source,
                None,
                window,
                cx,
            );
            shell.set_window_spawner(shell_spawner);
            shell.set_native_menu_bar(native, cx);
            shell
        });
        flush(vcx);
        let button = vcx.debug_bounds("button: Application menu");
        assert_eq!(button.is_some(), !native, "native menu bar: {native}");
        if native {
            continue;
        }
        // The button opens the whole tree, with Settings… in it.
        vcx.simulate_click(center(button.expect("the button")), Modifiers::none());
        flush(vcx);
        assert!(shell.read_with(vcx, ShellView::is_menu_open));
        let menu = shell.read_with(vcx, |shell, _| shell.application_menu());
        let labels = menu.read_with(vcx, |menu, _| {
            menu.items()
                .iter()
                .filter_map(ContextMenuItem::submenu_items)
                .flatten()
                .filter_map(|item| item.label().map(ToString::to_string))
                .collect::<Vec<_>>()
        });
        for label in ["Settings…", "Quit NetStacks"] {
            assert!(
                labels.iter().any(|item| item == label),
                "{label}: {labels:?}"
            );
        }
        vcx.simulate_keystrokes("escape");
        assert!(!shell.read_with(vcx, ShellView::is_menu_open));
        // Both chords open Settings: ⌘, and the Ctrl+, a Linux desktop leaves alone.
        press("ctrl-,", vcx);
        assert_eq!(spawner.settings_opened.get(), 1);
    }
}
