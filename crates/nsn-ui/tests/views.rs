//! Integration tests for terminal and virtualized table views.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{Focusable as _, Role, TestAppContext, prelude::*};
use nsn_term::TerminalModel;
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::{
    TableColumn, TableCursor, TablePage, TablePageRequest, TablePageResult, TableRow, TableSource,
    TableView, TerminalAccessibility, TerminalView, TerminalViewEvent,
};

const TABLE_ROWS: usize = 10_000;
const TABLE_COLUMNS: [&str; 6] = ["ID", "Hostname", "Address", "Site", "Platform", "State"];

struct FixtureSource {
    rows: Vec<TableRow>,
    requests: Rc<RefCell<Vec<TablePageRequest>>>,
    ready: Rc<Cell<bool>>,
    cursor_only: bool,
}

impl TableSource for FixtureSource {
    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn load_page(&mut self, request: TablePageRequest) -> TablePageResult {
        self.requests.borrow_mut().push(request.clone());
        if !self.ready.get() {
            return TablePageResult::Pending;
        }
        if self.cursor_only
            && request.start_row != 0
            && request.after != Some(TableCursor(request.start_row.to_string()))
        {
            return TablePageResult::Pending;
        }
        let end = (request.start_row + request.limit).min(self.rows.len());
        let rows = self
            .rows
            .get(request.start_row..end)
            .unwrap_or_default()
            .to_vec();
        let next = request.start_row + rows.len();
        TablePageResult::Ready(TablePage {
            rows,
            next_cursor: (next < self.rows.len()).then(|| TableCursor(next.to_string())),
        })
    }
}

fn fixture_source() -> (FixtureSource, Rc<RefCell<Vec<TablePageRequest>>>) {
    const SITES: [&str; 6] = ["ams1", "fra2", "lhr1", "iad3", "sjc1", "sin2"];
    const PLATFORMS: [&str; 4] = [
        "Cisco IOS XE",
        "Cisco IOS XR",
        "Juniper Junos",
        "Arista EOS",
    ];
    const STATES: [&str; 3] = ["active", "stale", "unreachable"];
    let rows = (0..TABLE_ROWS)
        .map(|index| {
            TableRow::new([
                index.to_string(),
                format!("{}-core-{index:04}", SITES[index % 6]),
                format!(
                    "10.{}.{}.{}",
                    (index / 65536) % 256,
                    (index / 256) % 256,
                    index % 256
                ),
                SITES[index % 6].to_owned(),
                PLATFORMS[index % 4].to_owned(),
                STATES[index % 11 % 3].to_owned(),
            ])
        })
        .collect();
    let requests = Rc::new(RefCell::new(Vec::new()));
    (
        FixtureSource {
            rows,
            requests: requests.clone(),
            ready: Rc::new(Cell::new(true)),
            cursor_only: false,
        },
        requests,
    )
}

fn columns() -> Vec<TableColumn> {
    let widths = [70., 180., 140., 80., 140., 110.];
    TABLE_COLUMNS
        .iter()
        .zip(widths)
        .map(|(name, width)| TableColumn::new(*name, gpui::px(width)))
        .collect()
}

fn table_view(source: impl TableSource, cx: &mut gpui::Context<TableView>) -> TableView {
    TableView::new(
        Box::new(source),
        columns(),
        "Device inventory",
        gpui::px(24.),
        tokens(Skin::Gnome, Theme::dark()),
        cx,
    )
}

#[gpui::test]
fn table_accessibility_projection_is_visible_only_and_complete(cx: &mut TestAppContext) {
    let (source, requests) = fixture_source();
    assert_eq!(source.row_count(), TABLE_ROWS);
    let (view, cx) = cx.add_window_view(|_window, cx| table_view(source, cx));

    let grid = view.read_with(cx, |view, _| view.grid_accessibility());
    assert_eq!(grid.role, Role::Grid);
    assert_eq!(grid.label.as_str(), "Device inventory");
    assert_eq!(grid.row_count, 10_001);
    assert_eq!(grid.column_count, 6);

    let header = view.read_with(cx, |view, _| view.header_accessibility());
    assert_eq!(header.role, Role::Row);
    assert_eq!(header.row_index, 1);
    assert_eq!(header.cells.len(), 6);
    for (cell, name) in header.cells.iter().zip(TABLE_COLUMNS) {
        assert_eq!(cell.role, Role::ColumnHeader);
        assert_eq!(cell.label.as_str(), name);
    }
    for (index, cell) in header.cells.iter().enumerate() {
        assert_eq!(cell.column_index, index + 1);
    }

    requests.borrow_mut().clear();
    let rows = view.update(cx, |view, cx| {
        view.select_row(5_001, cx);
        let rows = view.accessibility_rows(5_000..5_003);
        assert_eq!(requests.borrow().len(), 1);
        assert_eq!(requests.borrow()[0].start_row, 4_992);
        rows
    });
    assert_eq!(rows.len(), 3, "constructed off-range accessibility rows");
    assert!(requests.borrow().len() <= 2);
    for (offset, row) in rows.iter().enumerate() {
        let index = 5_000 + offset;
        assert_eq!(row.index, index);
        assert_eq!(row.role, Role::Row);
        assert_eq!(row.row_index, index + 2);
        assert_eq!(row.selected, index == 5_001);
        assert_eq!(row.active_descendant, index == 5_001);
        assert_eq!(row.cells.len(), 6);
        assert_eq!(row.cells[0].label.as_str(), index.to_string());
        for (column, cell) in row.cells.iter().enumerate() {
            assert_eq!(cell.role, Role::GridCell);
            assert_eq!(cell.column_index, column + 1);
        }
    }
    let labels: Vec<_> = rows[1]
        .cells
        .iter()
        .map(|cell| cell.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "5001",
            "iad3-core-5001",
            "10.0.19.137",
            "iad3",
            "Cisco IOS XR",
            "stale",
        ]
    );
}

#[gpui::test]
fn table_visible_pages_carry_cursors(cx: &mut TestAppContext) {
    let (source, requests) = fixture_source();
    let (view, cx) = cx.add_window_view(|_window, cx| table_view(source, cx));
    assert!(
        requests
            .borrow()
            .iter()
            .any(|request| { request.start_row == 0 && request.after.is_none() })
    );
    requests.borrow_mut().clear();

    view.update(cx, |view, cx| {
        view.scroll_to_row(64);
        cx.notify();
    });
    cx.run_until_parked();

    let requests = requests.borrow();
    assert!(requests.iter().any(|request| {
        request.start_row == 64 && request.after == Some(TableCursor("64".into()))
    }));
    assert!(requests.len() <= 2, "page loading was not range-bounded");
}

#[gpui::test]
fn table_evicts_the_least_recently_used_page(cx: &mut TestAppContext) {
    let (source, requests) = fixture_source();
    let (view, cx) = cx.add_window_view(|_window, cx| table_view(source, cx));
    requests.borrow_mut().clear();

    for page in 0..=32 {
        let start = page * 64;
        view.update(cx, |view, _cx| {
            let rows = view.accessibility_rows(start..start + 1);
            assert_eq!(rows[0].cells[0].label.as_str(), start.to_string());
        });
    }
    assert_eq!(requests.borrow().len(), 32);
    requests.borrow_mut().clear();

    view.update(cx, |view, _cx| {
        view.accessibility_rows((32 * 64)..(32 * 64 + 1));
    });
    assert!(requests.borrow().is_empty(), "newest page was evicted");
    view.update(cx, |view, _cx| {
        view.accessibility_rows(0..1);
    });
    assert_eq!(requests.borrow().len(), 1, "oldest page was not reloaded");
    assert_eq!(requests.borrow()[0].start_row, 0);
}

#[gpui::test]
fn table_pending_rows_become_ready_and_have_loading_names(cx: &mut TestAppContext) {
    let (source, requests) = fixture_source();
    let ready = source.ready.clone();
    ready.set(false);
    let (view, cx) = cx.add_window_view(|_window, cx| table_view(source, cx));

    let pending = view.update(cx, |view, _cx| view.accessibility_rows(0..1));
    assert!(!requests.borrow().is_empty());
    assert_eq!(pending.len(), 1);
    for cell in &pending[0].cells {
        assert_eq!(cell.label.as_str(), "Loading…");
        assert!(!cell.label.is_empty());
    }

    ready.set(true);
    let ready_rows = view.update(cx, |view, cx| {
        view.invalidate(cx);
        view.accessibility_rows(0..1)
    });
    assert_eq!(ready_rows[0].cells[0].label.as_str(), "0");
    assert_eq!(ready_rows[0].cells[1].label.as_str(), "ams1-core-0000");
    assert!(
        ready_rows[0]
            .cells
            .iter()
            .all(|cell| cell.label.as_str() != "Loading…")
    );
}

#[gpui::test]
fn table_pure_cursor_source_walks_non_neighbouring_jump(cx: &mut TestAppContext) {
    let (mut source, requests) = fixture_source();
    source.cursor_only = true;
    let (view, cx) = cx.add_window_view(|_window, cx| table_view(source, cx));
    requests.borrow_mut().clear();

    let pending = view.update(cx, |view, _cx| view.accessibility_rows(256..257));
    assert!(
        pending[0]
            .cells
            .iter()
            .all(|cell| cell.label.as_str() == "Loading…")
    );
    assert_eq!(requests.borrow()[0].start_row, 256);
    assert_eq!(requests.borrow()[0].after, None);

    for start in [64, 128, 192] {
        view.update(cx, |view, _cx| {
            view.accessibility_rows(start..start + 1);
        });
    }
    let ready = view.update(cx, |view, _cx| view.accessibility_rows(256..257));
    assert_eq!(ready[0].cells[0].label.as_str(), "256");

    let requests = requests.borrow();
    let walked: Vec<_> = requests
        .iter()
        .skip(1)
        .map(|request| (request.start_row, request.after.clone()))
        .collect();
    assert_eq!(
        walked,
        [
            (64, Some(TableCursor("64".into()))),
            (128, Some(TableCursor("128".into()))),
            (192, Some(TableCursor("192".into()))),
            (256, Some(TableCursor("256".into()))),
        ]
    );
}

#[gpui::test]
fn table_virtualizes_10k_rows_and_scrolls_the_visible_range(cx: &mut TestAppContext) {
    let (source, requests) = fixture_source();
    assert_eq!(source.row_count(), TABLE_ROWS);
    let (view, cx) = cx.add_window_view(|_window, cx| table_view(source, cx));

    let initial = view.read_with(cx, |view, _| view.visible_range());
    assert!(!initial.is_empty());
    assert!(
        initial.len() < 100,
        "created {} row elements",
        initial.len()
    );
    assert!(requests.borrow().len() <= 2);

    view.update(cx, |view, cx| {
        view.scroll_to_row(5_000);
        cx.notify();
    });
    cx.run_until_parked();

    let scrolled = view.read_with(cx, |view, _| view.visible_range());
    assert!(!scrolled.is_empty());
    assert!(
        scrolled.len() < 100,
        "created {} row elements",
        scrolled.len()
    );
    assert!(scrolled.contains(&5_000), "wrong range: {scrolled:?}");
    assert_ne!(initial, scrolled);
}

#[gpui::test]
fn table_up_down_keep_grid_focus_and_update_selection(cx: &mut TestAppContext) {
    let (source, _requests) = fixture_source();
    let (view, cx) = cx.add_window_view(|_window, cx| table_view(source, cx));
    cx.focus(&view);
    cx.run_until_parked();

    cx.simulate_keystrokes("down");
    assert_eq!(view.read_with(cx, |view, _| view.selected_index()), Some(1));
    cx.update(|window, app| {
        assert!(view.read(app).focus_handle(app).is_focused(window));
    });

    cx.simulate_keystrokes("up");
    assert_eq!(view.read_with(cx, |view, _| view.selected_index()), Some(0));
    cx.update(|window, app| {
        assert!(view.read(app).focus_handle(app).is_focused(window));
    });
}

#[gpui::test]
fn table_resolved_font_family_is_cached_across_renders(cx: &mut TestAppContext) {
    let (source, _requests) = fixture_source();
    let (view, cx) = cx.add_window_view(|_window, cx| table_view(source, cx));
    let initial = view.read_with(cx, |view, _| view.resolved_font_family().clone());

    for _ in 0..8 {
        view.update(cx, |_view, cx| cx.notify());
        cx.run_until_parked();
        let cached = view.read_with(cx, |view, _| view.resolved_font_family().clone());
        assert_eq!(cached, initial);
    }

    view.update(cx, |view, cx| {
        view.set_theme(tokens(Skin::Gnome, Theme::light()), cx);
    });
    let changed = view.read_with(cx, |view, _| view.resolved_font_family().clone());
    assert_eq!(changed, initial);
}

#[gpui::test]
fn terminal_resolved_font_family_is_cached_across_renders(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_window, cx| {
        TerminalView::new(
            TerminalModel::new(40, 8, 100),
            tokens(Skin::Gnome, Theme::dark()),
            cx,
        )
    });
    let initial = view.read_with(cx, |view, _| view.resolved_font_family().clone());

    for _ in 0..8 {
        view.update(cx, |_view, cx| cx.notify());
        cx.run_until_parked();
        let cached = view.read_with(cx, |view, _| view.resolved_font_family().clone());
        assert_eq!(cached, initial);
    }

    view.update(cx, |view, cx| {
        view.set_theme(tokens(Skin::Gnome, Theme::light()), cx);
    });
    let changed = view.read_with(cx, |view, _| view.resolved_font_family().clone());
    assert_eq!(changed, initial);
}

#[gpui::test]
fn terminal_accessibility_projection_is_current_read_only_and_not_live(cx: &mut TestAppContext) {
    let mut model = TerminalModel::new(40, 8, 100);
    model.feed(b"\x1b[31mred\x1b[0m plain\r\nsecond");
    let (view, cx) = cx.add_window_view(|_window, cx| {
        TerminalView::new(model, tokens(Skin::Gnome, Theme::dark()), cx)
    });
    let model = view.read_with(cx, |view, _| view.model());
    let (initial, initial_lines) = {
        let mut model = model.lock();
        let snapshot = model.snapshot();
        (
            TerminalAccessibility::from_snapshot(&snapshot),
            snapshot.lines.len(),
        )
    };
    assert_eq!(initial.role, Role::Terminal);
    assert_ne!(initial.role, Role::Status);
    assert_eq!(
        initial.label,
        format!(
            "red plain\nsecond{}",
            "\n".repeat(initial_lines.saturating_sub(2))
        )
    );
    assert!(
        initial
            .description
            .starts_with("Read-only visible terminal text")
    );
    assert!(initial.description.contains("Cursor at row 2, column 7"));

    view.update(cx, |view, cx| view.feed(b" update", cx));
    cx.run_until_parked();
    let (updated, updated_lines) = {
        let mut model = model.lock();
        let snapshot = model.snapshot();
        (
            TerminalAccessibility::from_snapshot(&snapshot),
            snapshot.lines.len(),
        )
    };
    assert_eq!(updated.role, Role::Terminal);
    assert_ne!(updated.role, Role::Status);
    assert_eq!(
        updated.label,
        format!(
            "red plain\nsecond update{}",
            "\n".repeat(updated_lines.saturating_sub(2))
        )
    );
    assert!(
        updated
            .description
            .starts_with("Read-only visible terminal text")
    );
}

#[gpui::test]
fn terminal_bounds_change_resizes_model_and_emits_once(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_window, cx| {
        TerminalView::new(
            TerminalModel::new(2, 1, 100),
            tokens(Skin::Gnome, Theme::dark()),
            cx,
        )
    });
    view.update(cx, |_view, cx| cx.notify());
    cx.run_until_parked();
    let initial = view.read_with(cx, |view, _| view.grid_size());
    let events = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.cx.update(|app| {
        app.subscribe(&view, {
            let events = events.clone();
            move |_view, event: &TerminalViewEvent, _cx| {
                events.borrow_mut().push(event.clone());
            }
        })
    });

    let new_bounds = gpui::size(gpui::px(640.), gpui::px(480.));
    cx.run_until_parked();
    cx.cx.update(|_app| {});
    events.borrow_mut().clear();
    cx.simulate_resize(new_bounds);
    cx.run_until_parked();
    view.update(cx, |_view, cx| cx.notify());
    cx.run_until_parked();
    cx.cx.update(|_app| {});

    let resized = view.read_with(cx, |view, _| view.grid_size());
    assert_ne!(resized, initial);
    assert_eq!(events.borrow().len(), 1);
    assert!(
        matches!(
            events.borrow()[0],
            TerminalViewEvent::Resized {
                columns,
                lines,
                ..
            } if columns == resized.columns && lines == resized.lines
        ),
        "unexpected resize event: {:?}",
        events.borrow()[0]
    );

    for _ in 0..4 {
        view.update(cx, |_view, cx| cx.notify());
        cx.run_until_parked();
    }
    assert_eq!(
        events.borrow().len(),
        1,
        "resize repeated without new geometry: {:?}",
        events.borrow()
    );
    assert_eq!(view.read_with(cx, |view, _| view.grid_size()), resized);
}

#[gpui::test]
fn terminal_scroll_and_pointer_selection_are_event_driven(cx: &mut TestAppContext) {
    let mut model = TerminalModel::new(40, 8, 100);
    model.feed(b"red plain\r\n");
    for _ in 0..30 {
        model.feed(b"filler\r\n");
    }
    let (view, cx) = cx.add_window_view(|_window, cx| {
        TerminalView::new(model, tokens(Skin::Gnome, Theme::dark()), cx)
    });
    let model = view.read_with(cx, |view, _| view.model());
    let visible_lines = view.read_with(cx, |view, _| view.grid_size().lines);
    view.update(cx, |view, cx| {
        for _ in 0..visible_lines + 30 {
            view.feed(b"more filler\r\n", cx);
        }
    });
    cx.focus(&view);
    cx.run_until_parked();
    assert_eq!(model.lock().display_offset(), 0);

    cx.simulate_keystrokes("shift-home");
    assert!(model.lock().display_offset() > 0);

    // The grid starts inside the terminal's padding.
    let layout = tokens(Skin::Gnome, Theme::dark()).layout;
    let (left, top) = (
        f32::from(layout.terminal_pad_x),
        f32::from(layout.terminal_pad_y),
    );
    cx.simulate_mouse_down(
        gpui::point(gpui::px(left + 4.), gpui::px(top + 4.)),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    cx.simulate_mouse_move(
        gpui::point(gpui::px(left + 40.), gpui::px(top + 4.)),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::none(),
    );
    cx.simulate_mouse_up(
        gpui::point(gpui::px(left + 40.), gpui::px(top + 4.)),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    let selection = view.read_with(cx, |view, _| view.copy_selection());
    assert!(
        selection
            .as_ref()
            .is_some_and(|text| text.starts_with("red")),
        "{selection:?}"
    );
}

#[gpui::test]
fn mouse_clicks_reach_the_device_when_it_enabled_reporting(cx: &mut TestAppContext) {
    // vttest 11.8.5 found that clicks were swallowed in mouse mode and never reported.
    let mut model = TerminalModel::new(40, 8, 100);
    model.feed(b"\x1b[?1000h\x1b[?1006h");
    let (view, cx) = cx.add_window_view(|_window, cx| {
        TerminalView::new(model, tokens(Skin::Gnome, Theme::dark()), cx)
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.cx.update(|app| {
        app.subscribe(&view, {
            let events = events.clone();
            move |_view, event: &TerminalViewEvent, _cx| {
                if let TerminalViewEvent::Input(bytes) = event {
                    events.borrow_mut().push(bytes.clone());
                }
            }
        })
    });
    cx.run_until_parked();
    let layout = tokens(Skin::Gnome, Theme::dark()).layout;
    let at = gpui::point(
        gpui::px(f32::from(layout.terminal_pad_x) + 4.),
        gpui::px(f32::from(layout.terminal_pad_y) + 4.),
    );
    let none = gpui::Modifiers::none();
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, none);
    cx.simulate_mouse_up(at, gpui::MouseButton::Left, none);
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, none);
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, none);
    assert_eq!(
        *events.borrow(),
        [
            b"\x1b[<0;1;1M".to_vec(),
            b"\x1b[<0;1;1m".to_vec(),
            b"\x1b[<2;1;1M".to_vec(),
            b"\x1b[<2;1;1m".to_vec(),
        ]
    );
    assert_eq!(view.read_with(cx, |view, _| view.copy_selection()), None);

    // Shift keeps selection local even while the device tracks the mouse.
    events.borrow_mut().clear();
    cx.simulate_mouse_down(
        at,
        gpui::MouseButton::Left,
        gpui::Modifiers {
            shift: true,
            ..none
        },
    );
    assert!(events.borrow().is_empty());
}
