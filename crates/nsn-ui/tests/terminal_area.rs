//! The terminal area of M1.5-T3: the right-click menu, selection and paste by
//! mouse, links, zoom, the scrollback commands, the cursor and the bell.
//!
//! Everything runs on fakes: a tab source the test drives and a settings
//! source that answers at once. No threads, PTYs or sockets are involved.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use gpui::{
    AppContext as _, ClipboardItem, Modifiers, MouseButton, Pixels, Point, ScrollDelta,
    ScrollEvent, TestAppContext, TouchPhase, VisualContext as _, VisualTestContext, point, px,
};
use nsn_term::{CursorShape, TerminalModel};
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::SourceReply;
use nsn_ui::settings::{EnrichSettings, Registry, SettingsModel, Value, keys};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome, menu_tree, shortcut};
use nsn_ui::terminal_settings::{Bell, CursorStyle, RightClick, TerminalSettings, TextWeight};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::{TerminalView, TerminalViewEvent};
use nsn_ui::widgets::ContextMenu;
use tokio::sync::oneshot;

const SKIN: Skin = Skin::Gnome;
const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];
const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};
const CTRL: Modifiers = Modifiers {
    control: true,
    ..NONE
};
const ALT: Modifiers = Modifiers { alt: true, ..NONE };
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};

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

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()))
}

// ----- a bare terminal view ------------------------------------------------

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

/// Where the grid's cells are, learnt from the hovered link of the first row.
#[derive(Clone, Copy)]
struct Cells {
    origin: Point<Pixels>,
    width: Pixels,
    height: Pixels,
}

impl Cells {
    /// A point in the left half of a cell, where a selection starts before it.
    fn left(self, column: usize, line: usize) -> Point<Pixels> {
        self.at(column, line) - point(self.width / 4., px(0.))
    }

    /// A point in the right half of a cell, where a selection ends after it.
    fn right(self, column: usize, line: usize) -> Point<Pixels> {
        self.at(column, line) + point(self.width / 4., px(0.))
    }

    /// The middle of a cell.
    fn at(self, column: usize, line: usize) -> Point<Pixels> {
        point(
            self.origin.x + self.width * column + self.width / 2.,
            self.origin.y + self.height * line + self.height / 2.,
        )
    }
}

struct Bare {
    view: gpui::Entity<TerminalView>,
    events: Events,
}

fn bare(
    model: TerminalModel,
    settings: TerminalSettings,
    cx: &mut TestAppContext,
) -> (Bare, &mut VisualTestContext) {
    let (view, cx) = cx.add_window_view(move |_window, cx| {
        let mut view = TerminalView::new(model, theme(), cx);
        view.set_settings(settings, cx);
        view
    });
    let events = Events::default();
    let recorded = Rc::clone(&events);
    cx.update(|_, app| {
        app.subscribe(&view, move |_view, event: &TerminalViewEvent, _cx| {
            recorded.borrow_mut().push(event.clone());
        })
        .detach();
    });
    cx.update(|window, _| window.activate_window());
    cx.focus(&view);
    flush(cx);
    (Bare { view, events }, cx)
}

impl Bare {
    /// Learn the cell size by hovering the first cell of a link that starts
    /// the first row and is `length` cells long.
    fn cells(length: usize, cx: &mut VisualTestContext) -> Cells {
        let layout = theme().layout;
        let origin = point(
            px(f32::from(layout.terminal_pad_x)),
            px(f32::from(layout.terminal_pad_y)),
        );
        cx.simulate_mouse_move(origin + point(px(1.), px(1.)), None, NONE);
        flush(cx);
        let link = cx.debug_bounds("terminal-link").expect("a link overlay");
        #[allow(clippy::cast_precision_loss)]
        let width = link.size.width / length as f32;
        let cells = Cells {
            origin,
            width,
            height: link.size.height,
        };
        cx.simulate_mouse_move(point(px(2000.), px(2000.)), None, NONE);
        flush(cx);
        cells
    }

    fn click(
        at: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
        cx: &mut VisualTestContext,
    ) {
        cx.simulate_mouse_down(at, button, modifiers);
        cx.simulate_mouse_up(at, button, modifiers);
        flush(cx);
    }

    fn drag(
        from: Point<Pixels>,
        to: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut VisualTestContext,
    ) {
        cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
        cx.simulate_mouse_move(to, Some(MouseButton::Left), modifiers);
        cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
        flush(cx);
    }

    /// The events since the last call, without the PTY resizes.
    fn take(&self) -> Vec<TerminalViewEvent> {
        self.take_all()
            .into_iter()
            .filter(|event| !matches!(event, TerminalViewEvent::Resized { .. }))
            .collect()
    }

    fn take_all(&self) -> Vec<TerminalViewEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }

    fn selection(&self, cx: &mut VisualTestContext) -> Option<String> {
        self.view.read_with(cx, |view, _| view.copy_selection())
    }
}

fn link_model() -> TerminalModel {
    let mut model = TerminalModel::new(60, 6, 100);
    model.feed(b"https://example.com/docs\r\nplain words here\r\n");
    model.feed(b"\x1b]8;;file:///etc/passwd\x07local file\x1b]8;;\x07\r\n");
    model.feed(b"\x1b]8;;https://declared.test/a\x07declared\x1b]8;;\x07");
    model
}

#[gpui::test]
fn a_hovered_link_is_underlined_named_and_opens_only_on_a_modifier_click(cx: &mut TestAppContext) {
    let (t, cx) = bare(link_model(), TerminalSettings::default(), cx);
    let cells = Bare::cells("https://example.com/docs".len(), cx);

    // Hovering shows the URL (the tooltip's cells) and marks the link.
    cx.simulate_mouse_move(cells.at(5, 0), None, NONE);
    flush(cx);
    let hovered = t.view.read_with(cx, |view, _| view.hovered_link().cloned());
    assert_eq!(
        hovered.as_ref().map(|link| link.url.as_str()),
        Some("https://example.com/docs")
    );
    assert!(cx.debug_bounds("terminal-link").is_some());
    // Off the link, nothing is hovered.
    cx.simulate_mouse_move(cells.at(5, 1), None, NONE);
    flush(cx);
    assert!(
        t.view
            .read_with(cx, |view, _| view.hovered_link().is_none())
    );
    assert!(cx.debug_bounds("terminal-link").is_none());

    // A plain click selects; it never opens.
    Bare::click(cells.at(5, 0), MouseButton::Left, NONE, cx);
    assert_eq!(cx.opened_url(), None);
    // Ctrl-click opens through GPUI.
    Bare::click(cells.at(5, 0), MouseButton::Left, CTRL, cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/docs"));
}

#[gpui::test]
fn declared_links_open_when_safe_and_a_file_link_never_opens(cx: &mut TestAppContext) {
    let (t, cx) = bare(link_model(), TerminalSettings::default(), cx);
    let cells = Bare::cells("https://example.com/docs".len(), cx);
    // The OSC 8 link is hovered like any other, with its declared target.
    cx.simulate_mouse_move(cells.at(2, 3), None, NONE);
    flush(cx);
    let hovered = t.view.read_with(cx, |view, _| view.hovered_link().cloned());
    assert_eq!(
        hovered.map(|link| (link.url, link.declared)),
        Some(("https://declared.test/a".to_owned(), true))
    );
    Bare::click(cells.at(2, 3), MouseButton::Left, CTRL, cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://declared.test/a"));

    // A link to a file is shown, but the system never gets it.
    Bare::click(cells.at(2, 2), MouseButton::Left, CTRL, cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://declared.test/a"));
    cx.simulate_mouse_move(cells.at(2, 2), None, NONE);
    flush(cx);
    assert_eq!(
        t.view
            .read_with(cx, |view, _| view
                .hovered_link()
                .map(|link| link.url.clone()))
            .as_deref(),
        Some("file:///etc/passwd")
    );
}

#[gpui::test]
fn right_click_asks_for_the_menu_with_the_link_under_the_pointer(cx: &mut TestAppContext) {
    let (t, cx) = bare(link_model(), TerminalSettings::default(), cx);
    let cells = Bare::cells("https://example.com/docs".len(), cx);
    Bare::click(cells.at(3, 0), MouseButton::Right, NONE, cx);
    Bare::click(cells.at(3, 1), MouseButton::Right, NONE, cx);
    let menus = t
        .take()
        .into_iter()
        .filter_map(|event| match event {
            TerminalViewEvent::ContextMenu { link, .. } => Some(link.map(|link| link.url)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(menus, [Some("https://example.com/docs".to_owned()), None]);
}

#[gpui::test]
fn right_click_can_paste_like_putty_and_shift_still_opens_the_menu(cx: &mut TestAppContext) {
    let settings = TerminalSettings {
        right_click: RightClick::Paste,
        ..TerminalSettings::default()
    };
    let (t, cx) = bare(link_model(), settings, cx);
    let cells = Bare::cells("https://example.com/docs".len(), cx);
    Bare::click(cells.at(3, 1), MouseButton::Right, NONE, cx);
    assert_eq!(t.take(), [TerminalViewEvent::PasteRequested]);
    Bare::click(cells.at(3, 1), MouseButton::Right, SHIFT, cx);
    assert!(matches!(
        t.take().as_slice(),
        [TerminalViewEvent::ContextMenu { link: None, .. }]
    ));
}

#[gpui::test]
fn middle_click_pastes_unless_the_setting_is_off(cx: &mut TestAppContext) {
    let (t, cx) = bare(link_model(), TerminalSettings::default(), cx);
    let cells = Bare::cells("https://example.com/docs".len(), cx);
    Bare::click(cells.at(3, 1), MouseButton::Middle, NONE, cx);
    assert_eq!(t.take(), [TerminalViewEvent::PasteRequested]);
    t.view.update(cx, |view, cx| {
        view.set_settings(
            TerminalSettings {
                middle_click_paste: false,
                ..TerminalSettings::default()
            },
            cx,
        );
    });
    Bare::click(cells.at(3, 1), MouseButton::Middle, NONE, cx);
    assert_eq!(t.take(), vec![]);
}

#[gpui::test]
fn a_program_that_tracks_the_mouse_keeps_its_clicks(cx: &mut TestAppContext) {
    let mut model = link_model();
    model.feed(b"\x1b[?1000h\x1b[?1006h");
    let (t, cx) = bare(model, TerminalSettings::default(), cx);
    let layout = theme().layout;
    let at = point(
        px(f32::from(layout.terminal_pad_x) + 4.),
        px(f32::from(layout.terminal_pad_y) + 4.),
    );
    Bare::click(at, MouseButton::Right, NONE, cx);
    Bare::click(at, MouseButton::Middle, NONE, cx);
    Bare::click(at, MouseButton::Left, CTRL, cx);
    let events = t.take();
    assert!(
        events
            .iter()
            .all(|event| matches!(event, TerminalViewEvent::Input(_))),
        "no menu, paste or link: {events:?}"
    );
    assert_eq!(events.len(), 6, "each press and release was reported");
    assert_eq!(cx.opened_url(), None);
    // Shift takes the click back: the menu opens over a reporting program.
    Bare::click(at, MouseButton::Right, SHIFT, cx);
    assert!(
        t.take()
            .iter()
            .any(|event| matches!(event, TerminalViewEvent::ContextMenu { .. }))
    );
}

#[gpui::test]
fn copy_on_select_copies_on_release_only_when_on(cx: &mut TestAppContext) {
    let (t, cx) = bare(link_model(), TerminalSettings::default(), cx);
    let cells = Bare::cells("https://example.com/docs".len(), cx);
    Bare::drag(cells.left(0, 1), cells.right(4, 1), NONE, cx);
    assert!(t.selection(cx).is_some());
    assert!(
        !t.take()
            .iter()
            .any(|event| matches!(event, TerminalViewEvent::Copied(_))),
        "off by default"
    );

    t.view.update(cx, |view, cx| {
        view.set_settings(
            TerminalSettings {
                copy_on_select: true,
                ..TerminalSettings::default()
            },
            cx,
        );
    });
    Bare::drag(cells.left(0, 1), cells.right(4, 1), NONE, cx);
    let copied = t
        .take()
        .into_iter()
        .filter_map(|event| match event {
            TerminalViewEvent::Copied(text) => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(copied, ["plain"]);
    // A click without a drag copies nothing.
    Bare::click(cells.at(2, 1), MouseButton::Left, NONE, cx);
    assert!(
        !t.take()
            .iter()
            .any(|event| matches!(event, TerminalViewEvent::Copied(_)))
    );
}

#[gpui::test]
fn alt_drag_selects_a_rectangle(cx: &mut TestAppContext) {
    let mut model = TerminalModel::new(60, 6, 100);
    model.feed(b"https://example.com/docs\r\nabcdefghij\r\nklmnopqrst\r\nuvwxyz");
    let (t, cx) = bare(model, TerminalSettings::default(), cx);
    let cells = Bare::cells("https://example.com/docs".len(), cx);
    Bare::drag(cells.left(2, 1), cells.right(4, 2), ALT, cx);
    assert_eq!(t.selection(cx).as_deref(), Some("cde\nmno"));
    // Without Alt the same drag selects the flowing text.
    Bare::drag(cells.left(2, 1), cells.right(4, 2), NONE, cx);
    assert_eq!(t.selection(cx).as_deref(), Some("cdefghij\nklmno"));
}

#[gpui::test]
fn selection_changes_are_announced_once_each(cx: &mut TestAppContext) {
    let (t, cx) = bare(link_model(), TerminalSettings::default(), cx);
    let cells = Bare::cells("https://example.com/docs".len(), cx);
    Bare::drag(cells.left(0, 1), cells.right(4, 1), NONE, cx);
    let changes = |events: Vec<TerminalViewEvent>| {
        events
            .into_iter()
            .filter(|event| matches!(event, TerminalViewEvent::SelectionChanged))
            .count()
    };
    assert_eq!(changes(t.take()), 1, "it appeared");
    Bare::click(cells.at(8, 2), MouseButton::Left, NONE, cx);
    assert_eq!(changes(t.take()), 1, "a click elsewhere dropped it");
}

// ----- zoom -----------------------------------------------------------------

fn wheel(modifiers: Modifiers, lines: f32, at: Point<Pixels>) -> ScrollEvent {
    ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., lines)),
        modifiers,
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    }
}

#[gpui::test]
fn zoom_changes_the_font_size_and_resizes_the_grid(cx: &mut TestAppContext) {
    let (t, cx) = bare(link_model(), TerminalSettings::default(), cx);
    let base = t.view.read_with(cx, |view, _| view.font_size());
    let grid = t.view.read_with(cx, |view, _| view.grid_size());
    t.take();

    t.view.update(cx, |view, cx| view.zoom_by(2, cx));
    flush(cx);
    let zoomed = t.view.read_with(cx, |view, _| view.font_size());
    assert!((zoomed - (base + 2.)).abs() < f32::EPSILON);
    let bigger = t.view.read_with(cx, |view, _| view.grid_size());
    assert!(bigger.columns < grid.columns && bigger.lines < grid.lines);
    assert!(
        t.take_all().iter().any(|event| matches!(
            event,
            TerminalViewEvent::Resized { columns, lines, .. }
                if *columns == bigger.columns && *lines == bigger.lines
        )),
        "the PTY is told the new size"
    );

    t.view.update(cx, TerminalView::zoom_reset);
    flush(cx);
    assert_eq!(t.view.read_with(cx, |view, _| view.grid_size()), grid);
    assert!(!t.view.read_with(cx, |view, _| view.is_zoomed()));
    // Zooming stops at the limits.
    t.view.update(cx, |view, cx| view.zoom_by(100, cx));
    assert!((t.view.read_with(cx, |view, _| view.font_size()) - 32.).abs() < f32::EPSILON);
    assert!(!t.view.read_with(cx, |view, _| view.can_zoom_in()));
    t.view.update(cx, |view, cx| view.zoom_by(-100, cx));
    assert!((t.view.read_with(cx, |view, _| view.font_size()) - 8.).abs() < f32::EPSILON);
    assert!(!t.view.read_with(cx, |view, _| view.can_zoom_out()));
}

#[gpui::test]
fn control_wheel_zooms_one_pixel_a_notch_and_a_plain_wheel_scrolls(cx: &mut TestAppContext) {
    let mut model = TerminalModel::new(60, 6, 100);
    for line in 0..60 {
        model.feed(format!("line {line}\r\n").as_bytes());
    }
    let (t, cx) = bare(model, TerminalSettings::default(), cx);
    let base = t.view.read_with(cx, |view, _| view.font_size());
    let at = point(px(50.), px(50.));
    cx.simulate_event(wheel(CTRL, 1., at));
    flush(cx);
    assert!((t.view.read_with(cx, |view, _| view.font_size()) - (base + 1.)).abs() < f32::EPSILON);
    cx.simulate_event(wheel(CTRL, -2., at));
    flush(cx);
    assert!((t.view.read_with(cx, |view, _| view.font_size()) - (base - 1.)).abs() < f32::EPSILON);
    assert_eq!(t.view.read_with(cx, |view, _| view.scrollback().0), 0);
    // Without the modifier the wheel scrolls the history.
    cx.simulate_event(wheel(NONE, 3., at));
    flush(cx);
    assert!(t.view.read_with(cx, |view, _| view.scrollback().0) > 0);
    assert!((t.view.read_with(cx, |view, _| view.font_size()) - (base - 1.)).abs() < f32::EPSILON);
}

// ----- the scrollback commands ---------------------------------------------------

fn history_model() -> TerminalModel {
    let mut model = TerminalModel::new(40, 6, 1000);
    for line in 0..300 {
        model.feed(format!("line {line}\r\n").as_bytes());
    }
    model
}

#[gpui::test]
fn scroll_top_bottom_clear_reset_and_redraw(cx: &mut TestAppContext) {
    let (t, cx) = bare(history_model(), TerminalSettings::default(), cx);
    let state = |cx: &mut VisualTestContext| t.view.read_with(cx, |view, _| view.scrollback());
    let (offset, history) = state(cx);
    assert_eq!(offset, 0);
    assert!(history > 50);

    t.view.update(cx, TerminalView::scroll_to_top);
    assert_eq!(state(cx), (history, history));
    t.view.update(cx, TerminalView::scroll_to_bottom);
    assert_eq!(state(cx).0, 0);

    t.view.update(cx, TerminalView::clear_scrollback);
    flush(cx);
    assert_eq!(state(cx), (0, 0));
    let text = t
        .view
        .read_with(cx, |view, _| view.model().lock().snapshot().plain_text());
    assert!(text.contains("line 299"), "the screen stays: {text}");

    t.view.update(cx, TerminalView::reset_terminal);
    flush(cx);
    let text = t
        .view
        .read_with(cx, |view, _| view.model().lock().snapshot().plain_text());
    assert_eq!(text.trim(), "", "the screen is cleared");
    t.view.update(cx, TerminalView::redraw);
    flush(cx);
}

// ----- cursor and bell ---------------------------------------------------------------

#[gpui::test]
fn cursor_style_and_blink_follow_the_settings(cx: &mut TestAppContext) {
    let settings = TerminalSettings {
        cursor_style: CursorStyle::Bar,
        cursor_blink: true,
        ..TerminalSettings::default()
    };
    let (t, cx) = bare(history_model(), settings, cx);
    let cursor = t
        .view
        .read_with(cx, |view, _| view.model().lock().snapshot().cursor)
        .expect("a cursor");
    assert_eq!(cursor.shape, CursorShape::Beam);
    assert!(cursor.blinking);

    // The focused, blinking cursor goes off and on.
    let visible =
        |cx: &mut VisualTestContext| t.view.read_with(cx, |view, _| view.cursor_is_visible());
    assert!(visible(cx));
    cx.executor().advance_clock(Duration::from_millis(600));
    flush(cx);
    assert!(!visible(cx));
    cx.executor().advance_clock(Duration::from_millis(600));
    flush(cx);
    assert!(visible(cx));

    // Changed live: a steady underline does not blink.
    t.view.update(cx, |view, cx| {
        view.set_settings(
            TerminalSettings {
                cursor_style: CursorStyle::Underline,
                ..TerminalSettings::default()
            },
            cx,
        );
    });
    flush(cx);
    let cursor = t
        .view
        .read_with(cx, |view, _| view.model().lock().snapshot().cursor)
        .expect("a cursor");
    assert_eq!(cursor.shape, CursorShape::Underline);
    assert!(!cursor.blinking);
    cx.executor().advance_clock(Duration::from_millis(600));
    flush(cx);
    assert!(visible(cx));
}

#[gpui::test]
fn the_visual_bell_flashes_once_and_none_does_nothing(cx: &mut TestAppContext) {
    let (t, cx) = bare(history_model(), TerminalSettings::default(), cx);
    assert_eq!(
        t.view.read_with(cx, |view, _| view.settings().bell),
        Bell::Visual
    );
    t.view.update(cx, TerminalView::ring_bell);
    flush(cx);
    assert!(t.view.read_with(cx, |view, _| view.bell_is_flashing()));
    assert!(cx.debug_bounds("terminal-bell").is_some());
    cx.executor().advance_clock(Duration::from_millis(300));
    flush(cx);
    assert!(!t.view.read_with(cx, |view, _| view.bell_is_flashing()));
    assert!(cx.debug_bounds("terminal-bell").is_none());

    t.view.update(cx, |view, cx| {
        view.set_settings(
            TerminalSettings {
                bell: Bell::None,
                ..TerminalSettings::default()
            },
            cx,
        );
        view.ring_bell(cx);
    });
    flush(cx);
    assert!(!t.view.read_with(cx, |view, _| view.bell_is_flashing()));
}

// ----- the shell ---------------------------------------------------------------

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
        request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.tabs.borrow_mut().push(FakeTab { events, commands });
        let _ = request.target;
        Ok(input)
    }
}

impl FakeSource {
    fn send(&self, index: usize, event: TabEvent) {
        assert!(self.tabs.borrow()[index].events.send(event));
    }

    /// What the shell sent to the tab since the last call.
    fn commands(&self, index: usize) -> Vec<TabCommand> {
        self.tabs.borrow()[index].commands.try_iter().collect()
    }

    /// The text of the tab's writes, in order.
    fn written(&self, index: usize) -> String {
        self.commands(index)
            .into_iter()
            .filter_map(|command| match command {
                TabCommand::Write(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
                TabCommand::Resize(_)
                | TabCommand::Signal(_)
                | TabCommand::Break
                | TabCommand::MappedKey(_) => None,
            })
            .collect()
    }
}

/// A settings table held in memory that announces its writes, as the backend does.
#[derive(Default)]
struct FakeSettings {
    rows: RefCell<Vec<(String, String)>>,
    watchers: RefCell<Vec<EventSender<Vec<String>>>>,
}

impl FakeSettings {
    fn with(rows: &[(&str, &str)]) -> Rc<Self> {
        Rc::new(Self {
            rows: RefCell::new(
                rows.iter()
                    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                    .collect(),
            ),
            watchers: RefCell::default(),
        })
    }

    fn announce(&self, keys: &[String]) {
        for watcher in self.watchers.borrow().iter() {
            watcher.send(keys.to_vec());
        }
    }
}

impl SettingsSource for FakeSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        let (reply, receiver) = oneshot::channel();
        let stored = self
            .rows
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect();
        assert!(reply.send(Ok(stored)).is_ok());
        receiver
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        {
            let mut rows = self.rows.borrow_mut();
            rows.retain(|(stored, _)| stored != key);
            rows.push((key.to_owned(), value.to_owned()));
        }
        self.announce(&[key.to_owned()]);
        let (reply, receiver) = oneshot::channel();
        assert!(reply.send(Ok(())).is_ok());
        receiver
    }

    fn reset(&self, keys: Vec<String>) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .retain(|(stored, _)| !keys.contains(stored));
        self.announce(&keys);
        let (reply, receiver) = oneshot::channel();
        assert!(reply.send(Ok(())).is_ok());
        receiver
    }

    fn watch(&self, changes: EventSender<Vec<String>>) {
        self.watchers.borrow_mut().push(changes);
    }
}

struct Shell {
    shell: gpui::Entity<ShellView>,
    source: Rc<FakeSource>,
}

fn shell(cx: &mut TestAppContext) -> (Shell, &mut VisualTestContext) {
    let source = Rc::new(FakeSource::default());
    let tabs = Rc::clone(&source);
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            SKIN,
            theme(),
            ActionSet::local_shell(SKIN, false),
            tabs,
            None,
            window,
            cx,
        )
    });
    cx.update(|_, app| {
        install_chrome(app, SKIN, &ActionSet::local_shell(SKIN, false)).expect("chrome installs");
    });
    cx.update(|window, _| window.activate_window());
    flush(cx);
    (Shell { shell, source }, cx)
}

impl Shell {
    fn terminal(&self, cx: &mut VisualTestContext) -> gpui::Entity<TerminalView> {
        self.shell
            .read_with(cx, ShellView::active_terminal)
            .expect("a terminal")
    }

    fn feed(&self, bytes: &[u8], cx: &mut VisualTestContext) {
        let terminal = self.terminal(cx);
        terminal.update(cx, |terminal, cx| terminal.feed(bytes, cx));
        flush(cx);
    }

    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn apply(&self, settings: TerminalSettings, cx: &mut VisualTestContext) {
        self.shell
            .update(cx, |shell, cx| shell.apply_terminal_settings(settings, cx));
        flush(cx);
    }

    fn menu(&self, cx: &mut VisualTestContext) -> gpui::Entity<ContextMenu> {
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

    fn is_enabled(&self, name: &str, cx: &mut VisualTestContext) -> Option<bool> {
        self.rows(cx)
            .into_iter()
            .find(|(label, _)| label == name)
            .map(|(_, enabled)| enabled)
    }

    fn state(&self, action: ChromeAction, cx: &mut VisualTestContext) -> (bool, bool) {
        let state = self
            .shell
            .update_in(cx, |shell, window, cx| shell.menu_state(window, cx));
        (state.is_shown(action), state.is_enabled(action))
    }
}

/// The grid's cell size, from a link on the first row of the shell's terminal.
fn shell_cells(length: usize, cx: &mut VisualTestContext) -> Cells {
    let bounds = cx.debug_bounds("terminal-view").expect("terminal drawn");
    let layout = theme().layout;
    let origin = bounds.origin
        + point(
            px(f32::from(layout.terminal_pad_x)),
            px(f32::from(layout.terminal_pad_y)),
        );
    cx.simulate_mouse_move(origin + point(px(1.), px(1.)), None, NONE);
    flush(cx);
    let link = cx.debug_bounds("terminal-link").expect("a link overlay");
    #[allow(clippy::cast_precision_loss)]
    let cells = Cells {
        origin,
        width: link.size.width / length as f32,
        height: link.size.height,
    };
    cx.simulate_mouse_move(point(px(5.), px(5.)), None, NONE);
    flush(cx);
    cells
}

fn right_click(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, MouseButton::Right, NONE);
    cx.simulate_mouse_up(at, MouseButton::Right, NONE);
    flush(cx);
}

/// Choose a row of the open context menu with the pointer.
fn choose(label: &'static str, cx: &mut VisualTestContext) {
    let selector: &'static str = Box::leak(format!("menu-item:{label}").into_boxed_str());
    let bounds = cx.debug_bounds(selector).expect("the row is drawn");
    cx.simulate_mouse_down(bounds.center(), MouseButton::Left, NONE);
    cx.simulate_mouse_up(bounds.center(), MouseButton::Left, NONE);
    flush(cx);
}

const URL: &str = "https://example.com/docs";

#[gpui::test]
fn the_terminal_menu_has_the_shared_actions_and_follows_the_selection(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    s.feed(format!("{URL}\r\nsome plain words\r\n").as_bytes(), cx);
    let cells = shell_cells(URL.len(), cx);

    right_click(cells.at(3, 1), cx);
    assert_eq!(
        s.names(cx),
        [
            "Copy",
            "Paste",
            "Paste Raw",
            "Select All",
            "Find",
            "Clear Scrollback",
            "Reset Terminal",
            "Scroll to Top",
            "Scroll to Bottom",
            "Split Right",
            "Split Down",
        ]
    );
    // No selection, no history, nothing scrolled: those wait.
    for waiting in [
        "Copy",
        "Clear Scrollback",
        "Scroll to Top",
        "Scroll to Bottom",
    ] {
        assert_eq!(s.is_enabled(waiting, cx), Some(false), "{waiting}");
    }
    for working in [
        "Paste",
        "Paste Raw",
        "Select All",
        "Find",
        "Reset Terminal",
        "Split Right",
        "Split Down",
    ] {
        assert_eq!(s.is_enabled(working, cx), Some(true), "{working}");
    }
    // Labels and chords are the menu bar's.
    let rows = s.menu(cx).read_with(cx, |menu, _| {
        menu.items()
            .iter()
            .filter_map(|item| Some((item.label()?.to_string(), item.accelerator()?.to_string())))
            .collect::<Vec<_>>()
    });
    for (label, accelerator) in rows {
        let action = ChromeAction::every()
            .into_iter()
            .find(|action| action.menu_label() == label)
            .expect("an action");
        assert_eq!(
            Some(accelerator),
            shortcut(action, SKIN).map(|chord| chord.display.to_owned()),
            "{label}"
        );
    }
    cx.simulate_keystrokes("escape");
    flush(cx);

    // With a selection Copy works, and copying records it.
    let terminal = s.terminal(cx);
    terminal.update(cx, TerminalView::select_all);
    flush(cx);
    right_click(cells.at(3, 1), cx);
    assert_eq!(s.is_enabled("Copy", cx), Some(true));
    choose("Copy", cx);
    assert!(clipboard(cx).is_some_and(|text| text.contains("some plain words")));
}

#[gpui::test]
fn over_a_link_the_menu_adds_copy_link_and_open_link(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    s.feed(format!("{URL}\r\nsome plain words\r\n").as_bytes(), cx);
    let cells = shell_cells(URL.len(), cx);

    right_click(cells.at(3, 0), cx);
    let names = s.names(cx);
    assert_eq!(
        &names[..7],
        [
            "Copy",
            "Paste",
            "Paste Raw",
            "Select All",
            "Find",
            "Copy Link",
            "Open Link"
        ]
    );
    assert_eq!(s.is_enabled("Open Link", cx), Some(true));
    // Copy Link copies the address; Open Link goes through GPUI.
    choose("Copy Link", cx);
    assert_eq!(clipboard(cx).as_deref(), Some(URL));
    assert_eq!(cx.opened_url(), None);
    right_click(cells.at(3, 0), cx);
    choose("Open Link", cx);
    assert_eq!(cx.opened_url().as_deref(), Some(URL));

    // The link actions are gone once the menu has run, and are in no menu bar.
    assert_eq!(s.state(ChromeAction::OpenLink, cx), (false, false));
    for skin in SKINS {
        let actions = ActionSet::local_shell(skin, true);
        assert!(
            menu_tree(&actions, skin)
                .iter()
                .flat_map(|group| &group.items)
                .all(|entry| !matches!(
                    entry.action,
                    ChromeAction::CopyLink | ChromeAction::OpenLink
                ))
        );
    }
    right_click(cells.at(3, 1), cx);
    assert!(!s.names(cx).contains(&"Open Link".to_owned()));
}

#[gpui::test]
fn menu_items_run_the_scrollback_commands_and_splits(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    let mut text = String::from(URL);
    text.push_str("\r\n");
    for line in 0..80 {
        let _ = writeln!(text, "row {line}\r");
    }
    s.feed(text.as_bytes(), cx);
    // Scrolled back to the link's row, to learn the cells before clearing.
    s.perform(ChromeAction::ScrollToTop, cx);
    let cells = shell_cells(URL.len(), cx);
    s.perform(ChromeAction::ScrollToBottom, cx);
    let terminal = s.terminal(cx);
    let scrollback =
        |cx: &mut VisualTestContext| terminal.read_with(cx, |view, _| view.scrollback());

    // History exists: Scroll to Top works, Scroll to Bottom waits.
    assert_eq!(s.state(ChromeAction::ScrollToTop, cx), (true, true));
    assert_eq!(s.state(ChromeAction::ScrollToBottom, cx), (true, false));
    s.perform(ChromeAction::ScrollToTop, cx);
    let (offset, history) = scrollback(cx);
    assert_eq!(offset, history);
    assert_eq!(s.state(ChromeAction::ScrollToTop, cx), (true, false));
    assert_eq!(s.state(ChromeAction::ScrollToBottom, cx), (true, true));
    s.perform(ChromeAction::ScrollToBottom, cx);
    assert_eq!(scrollback(cx).0, 0);

    s.perform(ChromeAction::ClearScrollback, cx);
    assert_eq!(scrollback(cx), (0, 0));
    assert_eq!(s.state(ChromeAction::ClearScrollback, cx), (true, false));

    s.perform(ChromeAction::ResetTerminal, cx);
    let text = terminal.read_with(cx, |view, _| view.model().lock().snapshot().plain_text());
    assert_eq!(text.trim(), "");
    s.perform(ChromeAction::Redraw, cx);

    // Split Right is the split the menu bar has.
    right_click(cells.at(3, 3), cx);
    assert_eq!(s.is_enabled("Split Right", cx), Some(true));
    choose("Split Right", cx);
    assert_eq!(s.shell.read_with(cx, ShellView::active_pane_count), 2);
}

#[gpui::test]
fn zoom_actions_follow_the_focused_tab_and_resize_its_pty(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    s.feed(URL.as_bytes(), cx);
    let terminal = s.terminal(cx);
    let base = terminal.read_with(cx, |view, _| view.font_size());
    let grid = terminal.read_with(cx, |view, _| view.grid_size());
    drop(s.source.commands(0));

    assert_eq!(s.state(ChromeAction::ActualSize, cx), (true, false));
    s.perform(ChromeAction::ZoomIn, cx);
    assert!(
        (terminal.read_with(cx, |view, _| view.font_size()) - (base + 1.)).abs() < f32::EPSILON
    );
    assert_eq!(s.state(ChromeAction::ActualSize, cx), (true, true));
    let resized = s
        .source
        .commands(0)
        .into_iter()
        .filter_map(|command| match command {
            TabCommand::Resize(size) => Some(size),
            TabCommand::Write(_)
            | TabCommand::Signal(_)
            | TabCommand::Break
            | TabCommand::MappedKey(_) => None,
        })
        .next_back()
        .expect("the PTY was resized");
    assert!(usize::from(resized.num_cols) < grid.columns);

    s.perform(ChromeAction::ZoomOut, cx);
    s.perform(ChromeAction::ZoomOut, cx);
    assert!(
        (terminal.read_with(cx, |view, _| view.font_size()) - (base - 1.)).abs() < f32::EPSILON
    );
    s.perform(ChromeAction::ActualSize, cx);
    assert!((terminal.read_with(cx, |view, _| view.font_size()) - base).abs() < f32::EPSILON);
    assert_eq!(terminal.read_with(cx, |view, _| view.grid_size()), grid);

    // Another tab has its own zoom.
    s.perform(ChromeAction::NewTab, cx);
    s.perform(ChromeAction::ZoomIn, cx);
    s.perform(ChromeAction::GoToTab(1), cx);
    assert!((terminal.read_with(cx, |view, _| view.font_size()) - base).abs() < f32::EPSILON);
}

#[gpui::test]
fn the_zoom_and_scroll_chords_work_from_the_terminal(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    let mut text = String::new();
    for line in 0..80 {
        let _ = writeln!(text, "row {line}\r");
    }
    s.feed(text.as_bytes(), cx);
    let terminal = s.terminal(cx);
    cx.focus(&terminal);
    flush(cx);
    let base = terminal.read_with(cx, |view, _| view.font_size());
    for (keys, expected) in [
        ("ctrl-=", base + 1.),
        ("ctrl-+", base + 2.),
        ("ctrl--", base + 1.),
        ("ctrl-0", base),
    ] {
        cx.simulate_keystrokes(keys);
        flush(cx);
        assert!(
            (terminal.read_with(cx, |view, _| view.font_size()) - expected).abs() < f32::EPSILON,
            "{keys}"
        );
    }
    cx.simulate_keystrokes("shift-home");
    flush(cx);
    assert!(terminal.read_with(cx, |view, _| view.scrollback().0) > 0);
    cx.simulate_keystrokes("shift-end");
    flush(cx);
    assert_eq!(terminal.read_with(cx, |view, _| view.scrollback().0), 0);
}

#[gpui::test]
fn right_click_pastes_when_the_setting_says_so_and_a_line_break_asks_first(
    cx: &mut TestAppContext,
) {
    let (s, cx) = shell(cx);
    s.feed(URL.as_bytes(), cx);
    let cells = shell_cells(URL.len(), cx);
    s.apply(
        TerminalSettings {
            right_click: RightClick::Paste,
            ..TerminalSettings::default()
        },
        cx,
    );
    drop(s.source.commands(0));

    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("ls -l".to_owned())));
    right_click(cells.at(3, 0), cx);
    assert!(!s.menu(cx).read_with(cx, |menu, _| menu.is_open()));
    assert_eq!(s.source.written(0), "ls -l");

    // Two lines wait for the review; nothing is sent yet.
    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("a\nb\n".to_owned())));
    right_click(cells.at(3, 0), cx);
    assert_eq!(s.source.written(0), "");
    let review = s.shell.read_with(cx, |shell, _| shell.paste_review());
    assert_eq!(review.map(|review| review.text), Some("a\nb\n".to_owned()));
}

#[gpui::test]
fn middle_click_paste_goes_through_paste_review_for_a_line_break(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    s.feed(URL.as_bytes(), cx);
    let cells = shell_cells(URL.len(), cx);
    drop(s.source.commands(0));

    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("pwd".to_owned())));
    cx.simulate_mouse_down(cells.at(3, 0), MouseButton::Middle, NONE);
    cx.simulate_mouse_up(cells.at(3, 0), MouseButton::Middle, NONE);
    flush(cx);
    assert_eq!(s.source.written(0), "pwd");

    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("rm x\nrm y".to_owned())));
    cx.simulate_mouse_down(cells.at(3, 0), MouseButton::Middle, NONE);
    cx.simulate_mouse_up(cells.at(3, 0), MouseButton::Middle, NONE);
    flush(cx);
    assert_eq!(s.source.written(0), "");
    assert!(
        s.shell
            .read_with(cx, |shell, _| shell.paste_review())
            .is_some()
    );

    // Off: the click does nothing.
    cx.simulate_keystrokes("escape");
    flush(cx);
    s.apply(
        TerminalSettings {
            middle_click_paste: false,
            ..TerminalSettings::default()
        },
        cx,
    );
    cx.simulate_mouse_down(cells.at(3, 0), MouseButton::Middle, NONE);
    cx.simulate_mouse_up(cells.at(3, 0), MouseButton::Middle, NONE);
    flush(cx);
    assert!(
        s.shell
            .read_with(cx, |shell, _| shell.paste_review())
            .is_none()
    );
    assert_eq!(s.source.written(0), "");
}

#[gpui::test]
fn copy_on_select_puts_the_selection_on_the_clipboard(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    s.feed(format!("{URL}\r\nsome plain words").as_bytes(), cx);
    let cells = shell_cells(URL.len(), cx);
    cx.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("before".to_owned())));
    cx.simulate_mouse_down(cells.left(0, 1), MouseButton::Left, NONE);
    cx.simulate_mouse_move(cells.right(3, 1), Some(MouseButton::Left), NONE);
    cx.simulate_mouse_up(cells.right(3, 1), MouseButton::Left, NONE);
    flush(cx);
    assert_eq!(clipboard(cx).as_deref(), Some("before"), "off by default");

    s.apply(
        TerminalSettings {
            copy_on_select: true,
            ..TerminalSettings::default()
        },
        cx,
    );
    cx.simulate_mouse_down(cells.left(0, 1), MouseButton::Left, NONE);
    cx.simulate_mouse_move(cells.right(3, 1), Some(MouseButton::Left), NONE);
    cx.simulate_mouse_up(cells.right(3, 1), MouseButton::Left, NONE);
    flush(cx);
    assert_eq!(clipboard(cx).as_deref(), Some("some"));
}

#[gpui::test]
fn settings_are_read_from_the_model_and_apply_live(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    let terminal = s.terminal(cx);
    // The window has no enrichment to ask, so the terminal detects nothing.
    assert_eq!(
        terminal.read_with(cx, |view, _| view.settings().clone()),
        TerminalSettings {
            enrich: EnrichSettings {
                enabled: false,
                ..EnrichSettings::default()
            },
            ..TerminalSettings::default()
        }
    );
    let source = FakeSettings::with(&[
        (keys::COPY_ON_SELECT, "true"),
        (keys::CURSOR_STYLE, "underline"),
        (keys::BELL, "none"),
        ("clips.max_count", "3"),
    ]);
    let model = cx.update(|_, app| {
        let source: Rc<dyn SettingsSource> = source.clone();
        let registry = Registry::new(SKIN, &ActionSet::local_shell(SKIN, false));
        app.new(|cx| SettingsModel::new(Rc::new(registry), Some(source), cx))
    });
    s.shell
        .update(cx, |shell, cx| shell.set_settings(model.clone(), cx));
    flush(cx);
    let settings = terminal.read_with(cx, |view, _| view.settings().clone());
    assert!(settings.copy_on_select);
    assert_eq!(settings.cursor_style, CursorStyle::Underline);
    assert_eq!(settings.bell, Bell::None);
    assert!(settings.middle_click_paste, "the rest keep their defaults");

    // A tab opened later has them too, and a change applies at once.
    s.perform(ChromeAction::NewTab, cx);
    let second = s.terminal(cx);
    assert_eq!(
        second.read_with(cx, |view, _| view.settings().clone()),
        settings
    );
    model.update(cx, |model, cx| {
        model
            .set(keys::RIGHT_CLICK, &Value::Text("paste".to_owned()), cx)
            .expect("a right-click value");
        model
            .set(keys::FONT_SIZE, &Value::Int(18), cx)
            .expect("a size");
        model
            .set(keys::FONT_WEIGHT, &Value::Text("bold".to_owned()), cx)
            .expect("a weight");
        model
            .set(
                keys::FONT_FAMILY,
                &Value::Text("DejaVu Sans Mono".to_owned()),
                cx,
            )
            .expect("a family");
    });
    flush(cx);
    for view in [&terminal, &second] {
        let applied = view.read_with(cx, |view, _| view.settings().clone());
        assert_eq!(applied.right_click, RightClick::Paste);
        assert_eq!(applied.weight, TextWeight::Bold);
        assert_eq!(applied.font_family.as_deref(), Some("DejaVu Sans Mono"));
        assert!((view.read_with(cx, |view, _| view.font_size()) - 18.).abs() < f32::EPSILON);
    }
    assert!(
        source
            .rows
            .borrow()
            .contains(&(keys::FONT_SIZE.to_owned(), "18".to_owned())),
        "the write reached the table"
    );
    // A write by anything else arrives through the watch.
    source.set(keys::CURSOR_STYLE, "bar");
    flush(cx);
    assert_eq!(
        second.read_with(cx, |view, _| view.settings().cursor_style),
        CursorStyle::Bar
    );
    // A reset returns the default.
    model.update(cx, |model, cx| {
        model.reset(vec![keys::RIGHT_CLICK.to_owned()], cx);
    });
    flush(cx);
    assert_eq!(
        terminal.read_with(cx, |view, _| view.settings().right_click),
        RightClick::Menu
    );
}

#[gpui::test]
fn the_bell_event_flashes_the_tab_that_rang(cx: &mut TestAppContext) {
    let (s, cx) = shell(cx);
    let terminal = s.terminal(cx);
    s.source.send(0, TabEvent::Bell);
    flush(cx);
    assert!(terminal.read_with(cx, |view, _| view.bell_is_flashing()));
    cx.executor().advance_clock(Duration::from_millis(300));
    flush(cx);
    assert!(!terminal.read_with(cx, |view, _| view.bell_is_flashing()));
    s.apply(
        TerminalSettings {
            bell: Bell::None,
            ..TerminalSettings::default()
        },
        cx,
    );
    s.source.send(0, TabEvent::Bell);
    flush(cx);
    assert!(!terminal.read_with(cx, |view, _| view.bell_is_flashing()));
}

// ----- one model for every menu ---------------------------------------------------------

#[gpui::test]
fn the_view_actions_agree_in_the_native_drawn_and_context_menus(cx: &mut TestAppContext) {
    use gpui::OwnedMenuItem;
    let view_actions = [
        ChromeAction::ActualSize,
        ChromeAction::ZoomIn,
        ChromeAction::ZoomOut,
        ChromeAction::ScrollToTop,
        ChromeAction::ScrollToBottom,
        ChromeAction::ClearScrollback,
        ChromeAction::ResetTerminal,
        ChromeAction::Redraw,
    ];
    for skin in SKINS {
        let actions = ActionSet::local_shell(skin, false);
        let state = nsn_ui::skin::ActionState::new(actions.clone(), |action| {
            action != ChromeAction::ZoomOut
        });
        let tree = menu_tree(&state, skin);
        let view = tree
            .iter()
            .find(|group| group.name == "View")
            .expect("the View menu");
        let listed = view
            .items
            .iter()
            .map(|entry| entry.action)
            .collect::<Vec<_>>();
        for action in view_actions {
            assert!(listed.contains(&action), "{skin:?} {action:?} is in View");
        }
        cx.update(|app| nsn_ui::skin::install_menus(app, skin, &state));
        let native = cx.update(|app| {
            app.get_menus()
                .expect("menus")
                .into_iter()
                .find(|menu| menu.name == "View")
                .expect("native View")
                .items
                .into_iter()
                .filter_map(|item| match item {
                    OwnedMenuItem::Action { name, disabled, .. } => Some((name, !disabled)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        let drawn = view
            .items
            .iter()
            .map(|entry| (entry.label.to_string(), entry.enabled))
            .collect::<Vec<_>>();
        assert_eq!(native, drawn, "{skin:?}");
        let context = nsn_ui::skin::context_items(
            &[&view
                .items
                .iter()
                .map(|entry| entry.action)
                .collect::<Vec<_>>()],
            &state,
            skin,
        );
        let context = context
            .iter()
            .filter(|item| !item.is_separator())
            .map(|item| {
                (
                    item.label().map_or_else(String::new, ToString::to_string),
                    item.is_enabled(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(context, drawn, "{skin:?}");
        assert!(drawn.contains(&("Zoom Out".to_owned(), false)));
    }
}

#[test]
fn the_chords_of_the_terminal_area_follow_the_platforms() {
    let chord =
        |action: ChromeAction, skin: Skin| shortcut(action, skin).map(|chord| chord.display);
    assert_eq!(chord(ChromeAction::ZoomIn, Skin::MacOs), Some("⌘="));
    assert_eq!(chord(ChromeAction::ZoomOut, Skin::MacOs), Some("⌘-"));
    assert_eq!(chord(ChromeAction::ActualSize, Skin::MacOs), Some("⌘0"));
    assert_eq!(
        chord(ChromeAction::ClearScrollback, Skin::MacOs),
        Some("⌘K")
    );
    for skin in [Skin::Windows11, Skin::Gnome] {
        assert_eq!(chord(ChromeAction::ZoomIn, skin), Some("Ctrl+="));
        assert_eq!(chord(ChromeAction::ZoomOut, skin), Some("Ctrl+-"));
        assert_eq!(chord(ChromeAction::ActualSize, skin), Some("Ctrl+0"));
        // Ctrl+Shift+K is Quick connect there: menu and palette only.
        assert_eq!(chord(ChromeAction::ClearScrollback, skin), None);
    }
    for skin in SKINS {
        assert!(
            shortcut(ChromeAction::ScrollToTop, skin).is_some_and(|chord| chord.context.is_some())
        );
        for action in [ChromeAction::Redraw, ChromeAction::ResetTerminal] {
            assert!(shortcut(action, skin).is_none());
        }
    }
}

// ----- highlight tooltips ------------------------------------------------------

#[gpui::test]
fn a_hovered_highlight_names_its_rule_and_the_open_link_modifier_closes_it(
    cx: &mut TestAppContext,
) {
    let mut model = TerminalModel::new(40, 4, 0);
    model.feed(b"ERROR on the line\r\nsecond ERROR line");
    model.set_highlight_rules(vec![
        nsn_term::HighlightRule::new("ERROR", nsn_term::HighlightStyle::default())
            .expect("rule")
            .with_identity("r1", "Errors", 10),
    ]);
    let (t, cx) = bare(model, TerminalSettings::default(), cx);
    let layout = theme().layout;
    let origin = point(
        px(f32::from(layout.terminal_pad_x)),
        px(f32::from(layout.terminal_pad_y)),
    );
    cx.simulate_mouse_move(origin + point(px(1.), px(1.)), None, NONE);
    flush(cx);
    let overlay = cx
        .debug_bounds("terminal-highlight")
        .expect("a highlight overlay");
    let hovered = t
        .view
        .read_with(cx, |view, _| view.hovered_highlight().cloned());
    let span = hovered.expect("the highlighted stretch");
    assert_eq!(span.rule_name, "Errors");
    assert_eq!((span.line, span.start, span.end), (0, 0, 4));
    #[allow(clippy::cast_precision_loss)]
    let width = overlay.size.width / 5.;
    let cells = Cells {
        origin,
        width,
        height: overlay.size.height,
    };

    // Ctrl (or ⌘ on macOS) closes the tooltip's area.
    cx.simulate_mouse_move(cells.at(1, 0), None, CTRL);
    flush(cx);
    assert!(cx.debug_bounds("terminal-highlight").is_none());
    cx.simulate_mouse_move(cells.at(1, 0), None, NONE);
    flush(cx);
    assert!(cx.debug_bounds("terminal-highlight").is_some());

    // The match on the next line, and off any match.
    cx.simulate_mouse_move(cells.at(7, 1), None, NONE);
    flush(cx);
    let second = t
        .view
        .read_with(cx, |view, _| view.hovered_highlight().cloned())
        .expect("second match");
    assert_eq!((second.line, second.start), (1, 7));
    cx.simulate_mouse_move(cells.at(3, 1), None, NONE);
    flush(cx);
    assert!(
        t.view
            .read_with(cx, |view, _| view.hovered_highlight().is_none())
    );
    assert!(cx.debug_bounds("terminal-highlight").is_none());
}
