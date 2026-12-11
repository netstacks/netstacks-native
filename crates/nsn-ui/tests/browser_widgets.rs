//! The widgets of the Files tab (`docs/11` M2-T10): the progress bar, the
//! path bar and the tree table.

use gpui::{Entity, Focusable, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext, px};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::{
    IconName, PathBar, PathBarEvent, ProgressBar, SortDirection, TreeColumn, TreeRow, TreeTable,
    TreeTableEvent,
};

fn theme() -> Theme {
    tokens(Skin::Gnome, Theme::dark())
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

fn press(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("keystroke"),
    });
    flush(cx);
}

#[test]
fn a_progress_bar_keeps_its_fraction_between_zero_and_one() {
    let bar = |fraction| ProgressBar::new("bar", "Upload", fraction, theme()).fraction();
    assert_eq!(bar(Some(0.25)), Some(0.25));
    assert_eq!(bar(Some(1.5)), Some(1.));
    assert_eq!(bar(Some(-0.5)), Some(0.));
    assert_eq!(bar(None), None, "an unknown total stays unknown");
}

#[gpui::test]
fn the_path_bar_edits_and_restores(cx: &mut TestAppContext) {
    let (bar, cx) = cx.add_window_view(|window, cx| {
        PathBar::new("path", "Location", "/var/log/nginx", theme(), window, cx)
    });
    flush(cx);
    let crumbs = bar.read_with(cx, |bar, _cx| bar.crumbs());
    assert_eq!(
        crumbs
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        ["/", "var", "log", "nginx"]
    );
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = std::rc::Rc::clone(&heard);
    cx.update(|_window, app| {
        app.subscribe(&bar, move |_bar, event: &PathBarEvent, _app| {
            log.borrow_mut().push(match event {
                PathBarEvent::Navigate(path) => format!("go {path}"),
                PathBarEvent::EditEnded => "ended".to_owned(),
            });
        })
        .detach();
    });

    bar.update_in(cx, PathBar::begin_edit);
    flush(cx);
    assert!(bar.read_with(cx, |bar, _cx| bar.is_editing()));
    press("escape", cx);
    assert!(
        !bar.read_with(cx, |bar, _cx| bar.is_editing()),
        "Escape restores"
    );
    assert_eq!(
        bar.read_with(cx, |bar, _cx| bar.path().to_owned()),
        "/var/log/nginx"
    );

    bar.update_in(cx, PathBar::begin_edit);
    flush(cx);
    let field = bar.read_with(cx, |bar, _cx| bar.field());
    field.update(cx, |field, cx| field.set_text("flash:/", cx));
    press("enter", cx);
    assert_eq!(
        *heard.borrow(),
        ["ended", "go flash:/"],
        "Enter loads the typed path"
    );
}

fn table(cx: &mut TestAppContext) -> (Entity<TreeTable>, &mut VisualTestContext) {
    let (table, cx) = cx.add_window_view(|_window, cx| {
        let mut table = TreeTable::new(
            "table",
            "Files",
            vec![
                TreeColumn::flexible("Name"),
                TreeColumn::fixed("Size", px(80.)),
            ],
            theme(),
            cx,
        );
        let rows = ["alpha", "beta", "gamma", "delta"]
            .into_iter()
            .map(|name| TreeRow::item(name, 0, IconName::File, vec![name.into(), "1 KB".into()]))
            .collect();
        table.set_rows(rows, cx);
        table
    });
    flush(cx);
    (table, cx)
}

fn selection(table: &Entity<TreeTable>, cx: &mut VisualTestContext) -> Vec<String> {
    table.read_with(cx, |table, _cx| {
        table.selection().iter().map(ToString::to_string).collect()
    })
}

#[gpui::test]
fn the_tree_table_selects_one_a_range_or_one_more(cx: &mut TestAppContext) {
    let (table, cx) = table(cx);
    table.update(cx, |table, cx| {
        table.select_only(&"beta".into(), cx);
        table.select_range(&"delta".into(), cx);
    });
    assert_eq!(selection(&table, cx), ["beta", "gamma", "delta"]);
    table.update(cx, |table, cx| table.toggle_selected(&"gamma".into(), cx));
    assert_eq!(selection(&table, cx), ["beta", "delta"]);
    table.update(cx, TreeTable::select_all);
    assert_eq!(selection(&table, cx).len(), 4);
    // Rows that come back keep their selection.
    table.update(cx, |table, cx| {
        let rows = table.rows().to_vec();
        table.set_rows(rows, cx);
    });
    assert_eq!(selection(&table, cx).len(), 4);
}

#[gpui::test]
fn the_tree_table_moves_with_the_keys_and_by_typing(cx: &mut TestAppContext) {
    let (table, cx) = table(cx);
    cx.update(|window, app| {
        let handle = table.read(app).focus_handle(app);
        window.focus(&handle, app);
    });
    press("down", cx);
    assert_eq!(selection(&table, cx), ["alpha"]);
    press("end", cx);
    assert_eq!(selection(&table, cx), ["delta"]);
    press("shift-up", cx);
    assert_eq!(selection(&table, cx), ["gamma", "delta"]);
    press("b", cx);
    assert_eq!(selection(&table, cx), ["beta"], "typing a name selects it");
}

#[gpui::test]
fn a_header_click_asks_to_sort(cx: &mut TestAppContext) {
    let (table, cx) = table(cx);
    let heard = std::rc::Rc::new(std::cell::Cell::new(None));
    let log = std::rc::Rc::clone(&heard);
    cx.update(|_window, app| {
        app.subscribe(&table, move |_table, event: &TreeTableEvent, _app| {
            if let TreeTableEvent::Sort(column) = event {
                log.set(Some(*column));
            }
        })
        .detach();
    });
    let header = cx
        .debug_bounds("tree-header-1")
        .expect("the Size header is drawn");
    cx.simulate_click(header.center(), gpui::Modifiers::none());
    flush(cx);
    assert_eq!(heard.get(), Some(1));
    table.update(cx, |table, cx| {
        table.set_sort(1, SortDirection::Descending, cx);
    });
    assert_eq!(
        table.read_with(cx, |table, _cx| table.sort()),
        (1, SortDirection::Descending)
    );
}
