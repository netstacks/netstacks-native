//! Terminal model integration tests.

// Hex colours are clearer in the same notation as terminal theme definitions.
#![allow(clippy::unreadable_literal)]

use nsn_term::{
    Damage, HighlightRule, HighlightStyle, Osc52Policy, Scroll, TerminalEvent, TerminalModel,
    TerminalTheme, rgb,
};

fn run_containing<'a>(
    snapshot: &'a nsn_term::TerminalSnapshot,
    text: &str,
) -> &'a nsn_term::RenderRun {
    snapshot
        .lines
        .iter()
        .flat_map(|line| &line.runs)
        .find(|run| run.text.contains(text))
        .unwrap_or_else(|| panic!("missing run containing {text:?} in {snapshot:#?}"))
}

#[test]
fn emits_parser_events_and_secure_osc52_policy() {
    let mut terminal = TerminalModel::new(80, 6, 100);
    terminal.feed(b"\x1b]2;core-rtr-01\x07hello\x1b[6n");
    let events = terminal.drain_events();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TerminalEvent::Title(title) if title == "core-rtr-01"))
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TerminalEvent::PtyWrite(reply) if reply == "\x1b[1;6R"))
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TerminalEvent::Wakeup))
    );

    terminal.feed(b"\x1b]52;c;aGVsbG8=\x07");
    assert!(
        !terminal
            .drain_events()
            .iter()
            .any(|event| matches!(event, TerminalEvent::ClipboardStore(..)))
    );

    terminal.set_osc52_policy(Osc52Policy::OnlyCopy);
    terminal.feed(b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;Pw==\x07");
    let events = terminal.drain_events();
    assert!(
        events.iter().any(
            |event| matches!(event, TerminalEvent::ClipboardStore(_, text) if text == "hello")
        )
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, TerminalEvent::ClipboardLoad(..)))
    );

    terminal.set_osc52_policy(Osc52Policy::Disabled);
    terminal.feed(b"\x1b]52;c;d29ybGQ=\x07");
    assert!(
        !terminal
            .drain_events()
            .iter()
            .any(|event| matches!(event, TerminalEvent::ClipboardStore(..)))
    );
}

#[test]
fn dynamic_colors_styles_wide_cells_and_hyperlinks_are_owned() {
    let mut terminal = TerminalModel::new(40, 4, 100);
    terminal.set_theme(TerminalTheme::builtin("dracula").expect("built-in"));
    terminal.feed(
        "\x1b]10;#112233\x07\x1b]11;#445566\x07plain \x1b[1;3;4mX\x1b[0m 界e\u{301} \x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\"
            .as_bytes(),
    );
    let snapshot = terminal.snapshot();
    assert_eq!(
        run_containing(&snapshot, "plain").style.foreground,
        rgb(0x112233)
    );
    assert_eq!(
        run_containing(&snapshot, "plain").style.background,
        rgb(0x445566)
    );
    let styled = run_containing(&snapshot, "X");
    assert!(styled.style.bold);
    assert!(styled.style.italic);
    assert_eq!(styled.style.underline, nsn_term::UnderlineStyle::Single);
    let wide = run_containing(&snapshot, "界");
    assert_eq!(wide.columns, 2);
    assert!(wide.style.wide);
    assert!(
        snapshot.lines[0]
            .runs
            .iter()
            .any(|run| run.text.contains('e') && run.text.contains('\u{301}'))
    );
    assert_eq!(
        run_containing(&snapshot, "link").hyperlink.as_deref(),
        Some("https://example.com")
    );

    let owned = snapshot.clone();
    terminal.feed(b"changed");
    assert_eq!(owned, snapshot);
}

#[test]
fn resize_scroll_and_damage_remain_consistent() {
    let mut terminal = TerminalModel::new(20, 4, 100);
    assert_eq!(terminal.take_damage(), Damage::Full);
    for line in 0..10 {
        terminal.feed(format!("line-{line:02}\r\n").as_bytes());
    }
    assert!(terminal.history_lines() >= 6);
    terminal.scroll(Scroll::Delta(2));
    assert_eq!(terminal.display_offset(), 2);
    assert_eq!(terminal.snapshot().cursor, None);
    let damage = terminal.take_damage();
    assert_eq!(damage, Damage::Full);

    terminal.resize(30, 5);
    assert_eq!(terminal.size().columns, 30);
    assert_eq!(terminal.size().lines, 5);
    assert_eq!(terminal.take_damage(), Damage::Full);
    terminal.resize(1, 0);
    assert_eq!(terminal.size().columns, 30);
    terminal.scroll_to_bottom();
    assert_eq!(terminal.display_offset(), 0);
}

#[test]
fn partial_damage_is_owned_and_coalesced() {
    let mut terminal = TerminalModel::new(20, 3, 100);
    assert_eq!(terminal.take_damage(), Damage::Full);
    terminal.feed(b"abc");
    let damage = terminal.take_damage();
    let Damage::Partial(lines) = &damage else {
        panic!("expected partial damage, got {damage:?}");
    };
    assert!(
        lines
            .iter()
            .any(|line| line.line == 0 && line.left == 0 && line.right >= 2)
    );
    let owned = damage.clone();
    terminal.feed(b"more output");
    assert_eq!(owned, damage);
}

#[test]
fn highlight_rules_are_overlays_not_grid_mutations() {
    let mut terminal = TerminalModel::new(40, 3, 100);
    terminal.feed(b"ERROR error OK");
    let before = terminal.snapshot().plain_text();
    terminal.set_highlight_rules(vec![
        HighlightRule::new(
            "error",
            HighlightStyle {
                foreground: Some(rgb(0x101010)),
                background: Some(rgb(0xff00aa)),
                bold: Some(true),
                ..HighlightStyle::default()
            },
        )
        .expect("valid regex"),
    ]);
    let snapshot = terminal.snapshot();
    assert_eq!(snapshot.plain_text(), before);
    for text in ["ERROR", "error"] {
        let run = run_containing(&snapshot, text);
        assert_eq!(run.style.foreground, rgb(0x101010));
        assert!(run.style.bold);
    }
    assert_eq!(
        run_containing(&snapshot, "OK").style.background,
        TerminalTheme::default().background
    );
}

#[test]
fn selection_supports_drag_word_line_and_plain_text_copy() {
    let mut terminal = TerminalModel::new(40, 4, 100);
    terminal.feed(b"alpha beta gamma\r\nsecond line");

    terminal.select_click(6, 0, 1);
    terminal.select_drag(9, 0);
    assert_eq!(terminal.copy_selection().as_deref(), Some("beta"));
    let snapshot = terminal.snapshot();
    let selected = run_containing(&snapshot, "beta");
    assert_eq!(
        selected.style.background,
        TerminalTheme::default().selection
    );

    terminal.select_click(7, 0, 2);
    assert_eq!(terminal.copy_selection().as_deref(), Some("beta"));
    terminal.select_click(4, 1, 3);
    assert_eq!(terminal.copy_selection().as_deref(), Some("second line\n"));
    terminal.clear_selection();
    assert_eq!(terminal.copy_selection(), None);
}

#[test]
fn search_handles_invalid_empty_navigation_wrap_and_invalidation() {
    let mut terminal = TerminalModel::new(80, 6, 100);
    terminal.feed(b"alpha beta alpha\r\nbeta alpha");
    assert_eq!(
        terminal
            .set_search("alpha")
            .expect("valid regex")
            .match_count,
        3
    );
    assert_eq!(terminal.search_next().expect("first").start.column, 0);
    assert_eq!(terminal.search_next().expect("second").start.column, 11);
    assert_eq!(terminal.search_previous().expect("back").start.column, 0);
    assert_eq!(terminal.search_previous().expect("wrapped").start.line, 1);
    assert_eq!(
        terminal
            .search_next()
            .expect("wrapped forward")
            .start
            .column,
        0
    );

    terminal.feed(b"\r\nalpha");
    assert_eq!(terminal.search_status().match_count, 4);
    assert!(terminal.set_search("not-present").is_ok());
    assert_eq!(terminal.search_status().match_count, 0);
    assert_eq!(terminal.search_next(), None);
    assert!(terminal.set_search("(").is_err());
    assert_eq!(terminal.search_pattern(), None);
}

#[test]
fn model_paste_follows_device_mode() {
    let mut terminal = TerminalModel::new(20, 2, 10);
    assert_eq!(terminal.encode_paste("a\x1bb"), "a\x1bb");
    terminal.feed(b"\x1b[?2004h");
    assert_eq!(terminal.encode_paste("a\x1bb"), "\x1b[200~ab\x1b[201~");
    terminal.feed(b"\x1b[?2004l");
    assert_eq!(terminal.encode_paste("a\x1bb"), "a\x1bb");
}
