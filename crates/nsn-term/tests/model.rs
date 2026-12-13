//! Terminal model integration tests.

// Hex colours are clearer in the same notation as terminal theme definitions.
#![allow(clippy::unreadable_literal)]

use nsn_term::{
    Damage, HighlightRule, HighlightStyle, MAX_MATCHES_PER_LINE, Osc52Policy, PatternMode, Scroll,
    SearchOptions, SelectionSide, TerminalEvent, TerminalModel, TerminalTheme, rgb,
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
fn scrollback_snapshot_translates_history_lines_into_viewport_rows() {
    let mut terminal = TerminalModel::new(16, 3, 50);
    terminal.feed(b"zero\r\none\r\ntwo\r\nthree\r\nfour\r\nfive");
    assert_eq!(terminal.snapshot().plain_text(), "three\nfour\nfive");

    terminal.scroll(Scroll::Top);
    assert_eq!(terminal.display_offset(), 3);
    assert_eq!(terminal.snapshot().plain_text(), "zero\none\ntwo");

    terminal.scroll(Scroll::Delta(-1));
    assert_eq!(terminal.snapshot().plain_text(), "one\ntwo\nthree");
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

    terminal.select_click(6, 0, 1, SelectionSide::Left);
    terminal.select_drag(9, 0, SelectionSide::Right);
    assert_eq!(terminal.copy_selection().as_deref(), Some("beta"));
    let snapshot = terminal.snapshot();
    let selected = run_containing(&snapshot, "beta");
    assert_eq!(
        selected.style.background,
        TerminalTheme::default().selection
    );

    terminal.select_click(7, 0, 2, SelectionSide::Left);
    assert_eq!(terminal.copy_selection().as_deref(), Some("beta"));
    terminal.select_click(4, 1, 3, SelectionSide::Left);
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
    assert_eq!(terminal.encode_paste("a\x1bb"), "ab");
    terminal.feed(b"\x1b[?2004h");
    assert_eq!(terminal.encode_paste("a\x1bb"), "\x1b[200~ab\x1b[201~");
    terminal.feed(b"\x1b[?2004l");
    assert_eq!(terminal.encode_paste("a\x1bb"), "ab");
}

#[test]
fn backward_drag_uses_pointer_cell_edges() {
    let mut terminal = TerminalModel::new(40, 2, 100);
    terminal.feed(b"alpha beta gamma");
    terminal.select_click(9, 0, 1, SelectionSide::Right);
    terminal.select_drag(6, 0, SelectionSide::Left);
    assert_eq!(terminal.copy_selection().as_deref(), Some("beta"));
}

#[test]
fn search_current_match_survives_grid_scrolling() {
    let mut terminal = TerminalModel::new(20, 3, 100);
    terminal.feed(b"alpha beta alpha\r\nbeta alpha");
    terminal.set_search("alpha").expect("valid regex");
    assert_eq!(terminal.search_next().expect("first").start.column, 0);
    assert_eq!(terminal.search_next().expect("second").start.column, 11);

    for line in 0..8 {
        terminal.feed(format!("line-{line}\r\n").as_bytes());
    }
    assert!(terminal.history_lines() > 0);
    let expected = terminal.search_matches()[2];
    assert_eq!(terminal.search_next(), Some(expected));
}

#[test]
fn adjacent_wide_glyphs_have_independent_two_column_runs() {
    let mut terminal = TerminalModel::new(20, 2, 100);
    terminal.feed("界界".as_bytes());
    let snapshot = terminal.snapshot();
    let wide: Vec<_> = snapshot.lines[0]
        .runs
        .iter()
        .filter(|run| run.style.wide)
        .collect();
    assert_eq!(wide.len(), 2);
    assert_eq!(wide[0].text, "界");
    assert_eq!(wide[0].column, 0);
    assert_eq!(wide[0].columns, 2);
    assert_eq!(wide[1].text, "界");
    assert_eq!(wide[1].column, 2);
    assert_eq!(wide[1].columns, 2);
}

#[test]
fn feed_adds_no_synthetic_wakeup_and_retains_all_pty_writes() {
    let mut terminal = TerminalModel::new(20, 2, 100);
    terminal.feed(b"plain");
    assert!(
        !terminal
            .drain_events()
            .iter()
            .any(|event| matches!(event, TerminalEvent::Wakeup))
    );

    let query_count = 1100;
    terminal.feed("\x1b[6n".repeat(query_count).as_bytes());
    let events = terminal.drain_events();
    assert!(events.len() <= 1024);
    let writes = events
        .iter()
        .filter_map(|event| match event {
            TerminalEvent::PtyWrite(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(writes, "\x1b[1;6R".repeat(query_count));
}

#[test]
fn cursor_position_burst_stays_capped_and_retains_ordered_replies() {
    let mut terminal = TerminalModel::new(20, 2, 100);
    let query_count = 5000;
    terminal.feed("\x1b[6n".repeat(query_count).as_bytes());

    let events = terminal.drain_events();
    assert!(events.len() <= 1024);
    let writes = events
        .iter()
        .filter_map(|event| match event {
            TerminalEvent::PtyWrite(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(writes.matches("\x1b[1;1R").count(), query_count);
    assert_eq!(writes, "\x1b[1;1R".repeat(query_count));
}

#[test]
fn hyperlinks_with_same_uri_and_different_ids_do_not_coalesce() {
    let mut terminal = TerminalModel::new(40, 2, 100);
    terminal.feed(
        b"\x1b]8;id=first;https://example.com\x1b\\one\x1b]8;id=second;https://example.com\x1b\\two\x1b]8;;\x1b\\",
    );
    let snapshot = terminal.snapshot();
    let linked: Vec<_> = snapshot.lines[0]
        .runs
        .iter()
        .filter(|run| run.hyperlink.is_some())
        .collect();
    assert_eq!(linked.len(), 2);
    assert_eq!(linked[0].text, "one");
    assert_eq!(linked[1].text, "two");
    assert!(
        linked
            .iter()
            .all(|run| run.hyperlink.as_deref() == Some("https://example.com"))
    );
}

#[test]
fn sgr_dim_scales_only_foreground_channels() {
    let mut terminal = TerminalModel::new(20, 2, 100);
    terminal.set_theme(TerminalTheme {
        foreground: rgb(0xcc9966),
        background: rgb(0x102030),
        ..TerminalTheme::default()
    });
    terminal.feed(b"\x1b[2mD\x1b[0m\x1b[2;31;41mR");
    let snapshot = terminal.snapshot();

    let default_dim = run_containing(&snapshot, "D");
    assert!(default_dim.style.dim);
    assert_eq!(default_dim.style.foreground, rgb(0x886644));
    assert_eq!(default_dim.style.background, rgb(0x102030));

    let red_dim = run_containing(&snapshot, "R");
    assert!(red_dim.style.dim);
    assert_eq!(red_dim.style.foreground, rgb(0x882020));
    assert_eq!(red_dim.style.background, rgb(0xcd3131));
}

#[test]
fn search_query_options_cover_case_regex_and_literals() {
    let mut terminal = TerminalModel::new(40, 4, 10);
    terminal.feed(b"Foo foo FOO a.b axb");
    let insensitive = SearchOptions::default();
    let sensitive = SearchOptions {
        case_sensitive: true,
        regex: false,
    };
    let regex = SearchOptions {
        case_sensitive: true,
        regex: true,
    };
    assert_eq!(
        terminal
            .set_search_query("foo", insensitive)
            .expect("literal")
            .match_count,
        3
    );
    assert_eq!(
        terminal
            .set_search_query("foo", sensitive)
            .expect("literal")
            .match_count,
        1
    );
    assert_eq!(
        terminal
            .set_search_query("a.b", sensitive)
            .expect("literal")
            .match_count,
        1,
        "a literal query does not treat the dot as a wildcard"
    );
    assert_eq!(
        terminal
            .set_search_query("a.b", regex)
            .expect("regex")
            .match_count,
        2
    );
    assert!(terminal.set_search_query("(", regex).is_err());
    assert_eq!(
        terminal
            .set_search_query("(", sensitive)
            .expect("literal paren")
            .match_count,
        0
    );
    assert_eq!(
        terminal
            .set_search_query("", insensitive)
            .expect("empty")
            .match_count,
        0
    );
    assert_eq!(terminal.search_pattern(), None);
}

#[test]
fn search_marks_matches_and_the_current_match_in_the_snapshot() {
    let mut terminal = TerminalModel::new(20, 2, 10);
    terminal.feed(b"ab ab");
    let plain = terminal.snapshot().lines[0].runs.clone();
    assert_eq!(plain.len(), 1);
    terminal
        .set_search_query("ab", SearchOptions::default())
        .expect("literal");
    let marked = terminal.snapshot().lines[0].runs.clone();
    assert!(marked.iter().any(|run| run.column == 0 && run.text == "ab"));
    assert_ne!(marked[0].style, plain[0].style, "matches are highlighted");
    let first = marked[0].style.clone();
    terminal.search_next();
    let navigated = terminal.snapshot().lines[0].runs.clone();
    assert_ne!(navigated[0].style, first, "the current match differs");
    assert_eq!(
        navigated
            .iter()
            .find(|run| run.column == 3)
            .map(|run| run.style.clone()),
        Some(first),
        "the other match keeps the plain match style"
    );
}

#[test]
fn select_all_covers_the_scrollback_and_the_screen() {
    let mut terminal = TerminalModel::new(20, 2, 100);
    terminal.feed(b"first\r\nsecond\r\nthird");
    terminal.select_all();
    let copied = terminal.copy_selection().expect("a selection");
    assert!(copied.starts_with("first"), "{copied:?}");
    assert!(copied.contains("second"), "{copied:?}");
    assert!(copied.trim_end().ends_with("third"), "{copied:?}");
    terminal.clear_selection();
    assert_eq!(terminal.copy_selection(), None);
}

fn numbered_lines(count: usize) -> Vec<u8> {
    (0..count).fold(Vec::new(), |mut bytes, number| {
        bytes.extend_from_slice(format!("line {number}\r\n").as_bytes());
        bytes
    })
}

#[test]
fn clear_scrollback_keeps_the_screen_and_drops_the_history() {
    let mut terminal = TerminalModel::new(20, 4, 100);
    terminal.feed(&numbered_lines(30));
    terminal.scroll(Scroll::Top);
    assert!(terminal.history_lines() > 0);
    terminal.clear_scrollback();
    assert_eq!(terminal.history_lines(), 0);
    assert_eq!(terminal.display_offset(), 0);
    assert!(terminal.snapshot().plain_text().contains("line 29"));
    assert!(matches!(terminal.take_damage(), Damage::Full));
}

#[test]
fn reset_clears_screen_history_modes_and_selection() {
    let mut terminal = TerminalModel::new(20, 4, 100);
    terminal.feed(&numbered_lines(30));
    terminal.feed(b"\x1b[?1000h\x1b[?2004h\x1b[?25l\x1b[31m");
    terminal.select_all();
    assert!(terminal.mode().intersects(nsn_term::TermMode::MOUSE_MODE));
    let fed = terminal.bytes_fed();
    terminal.reset();
    assert_eq!(terminal.history_lines(), 0);
    assert_eq!(terminal.snapshot().plain_text().trim(), "");
    assert!(!terminal.mode().intersects(nsn_term::TermMode::MOUSE_MODE));
    assert!(
        !terminal
            .mode()
            .contains(nsn_term::TermMode::BRACKETED_PASTE)
    );
    assert!(terminal.copy_selection().is_none());
    assert_eq!(
        terminal.bytes_fed(),
        fed,
        "a local command is not device output"
    );
}

#[test]
fn block_selection_copies_a_rectangle() {
    let mut terminal = TerminalModel::new(20, 4, 10);
    terminal.feed(b"abcdef\r\nghijkl\r\nmnopqr");
    terminal.select_block(1, 0, SelectionSide::Left);
    terminal.select_drag(3, 2, SelectionSide::Right);
    assert_eq!(terminal.copy_selection().as_deref(), Some("bcd\nhij\nnop"));
}

#[test]
fn the_default_cursor_applies_until_a_program_picks_its_own() {
    let mut terminal = TerminalModel::new(20, 4, 10);
    terminal.set_default_cursor(nsn_term::CursorShape::Beam, true);
    let cursor = terminal.snapshot().cursor.expect("cursor");
    assert_eq!(cursor.shape, nsn_term::CursorShape::Beam);
    assert!(cursor.blinking);
    // DECSCUSR 4: steady underline.
    terminal.feed(b"\x1b[4 q");
    let cursor = terminal.snapshot().cursor.expect("cursor");
    assert_eq!(cursor.shape, nsn_term::CursorShape::Underline);
    assert!(!cursor.blinking);
}

#[test]
fn has_selection_ignores_a_click_without_a_drag() {
    let mut terminal = TerminalModel::new(20, 4, 10);
    terminal.feed(b"hello world");
    terminal.select_click(2, 0, 1, SelectionSide::Left);
    assert!(!terminal.has_selection());
    terminal.select_drag(5, 0, SelectionSide::Right);
    assert!(terminal.has_selection());
    terminal.clear_selection();
    assert!(!terminal.has_selection());
    terminal.select_click(2, 0, 2, SelectionSide::Left);
    assert!(terminal.has_selection(), "a double-click selects a word");
    terminal.redraw();
    assert!(matches!(terminal.take_damage(), Damage::Full));
}

#[test]
fn the_text_before_the_cursor_ends_at_the_cursor_without_trailing_space() {
    let mut terminal = TerminalModel::new(20, 4, 10);
    assert_eq!(terminal.text_before_cursor(), "");
    terminal.feed(b"banner line\r\nrouter-1> ");
    assert_eq!(terminal.text_before_cursor(), "router-1>");
    terminal.feed(b"show\r\n");
    assert_eq!(terminal.text_before_cursor(), "");
    // A wide character counts once.
    terminal.feed("\u{3042}# ".as_bytes());
    assert_eq!(terminal.text_before_cursor(), "\u{3042}#");
}

fn word_rule(
    pattern: &str,
    whole_word: bool,
    case_sensitive: bool,
    priority: i64,
) -> HighlightRule {
    HighlightRule::from_pattern(
        pattern,
        PatternMode {
            regex: false,
            case_sensitive,
            whole_word,
        },
        HighlightStyle {
            foreground: Some(rgb(0x00ff00)),
            ..HighlightStyle::default()
        },
    )
    .expect("rule")
    .with_identity(pattern, pattern, priority)
}

#[test]
fn a_match_split_across_reads_and_wrapped_rows_is_highlighted() {
    let mut terminal = TerminalModel::new(10, 4, 100);
    terminal.set_highlight_rules(vec![word_rule("interface down", false, false, 10)]);
    // Eight columns of padding, then the match, which wraps over two more rows.
    terminal.feed(b"12345678 inter");
    terminal.feed(b"face ");
    terminal.feed(b"down");
    let snapshot = terminal.snapshot();
    let highlighted = |line: usize, column: usize| snapshot.highlight_at(line, column).is_some();
    assert!(!highlighted(0, 7));
    assert!(highlighted(0, 9), "first row of the wrapped match");
    assert!(highlighted(1, 0) && highlighted(1, 9), "second row, whole");
    assert!(
        highlighted(2, 0) && highlighted(2, 2) && !highlighted(2, 3),
        "third row"
    );
    assert_eq!(
        snapshot
            .highlights
            .iter()
            .map(|span| span.line)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
}

#[test]
fn rules_cover_scrollback_when_the_view_is_scrolled_back() {
    let mut terminal = TerminalModel::new(20, 3, 100);
    terminal.set_highlight_rules(vec![word_rule("needle", false, false, 10)]);
    terminal.feed(b"needle\r\nb\r\nc\r\nd\r\ne");
    assert_eq!(terminal.snapshot().highlights.len(), 0);
    terminal.scroll(Scroll::Delta(10));
    let snapshot = terminal.snapshot();
    assert_eq!(snapshot.highlights.len(), 1);
    assert_eq!(snapshot.highlights[0].rule_name, "needle");
}

#[test]
fn whole_word_and_case_modes_are_honoured() {
    let mut terminal = TerminalModel::new(40, 2, 0);
    terminal.feed(b"up update UP up.");
    terminal.set_highlight_rules(vec![word_rule("up", true, true, 10)]);
    let columns = terminal
        .snapshot()
        .highlights
        .iter()
        .map(|span| span.start)
        .collect::<Vec<_>>();
    assert_eq!(columns, vec![0, 13]);
    terminal.set_highlight_rules(vec![word_rule("up", true, false, 10)]);
    let columns = terminal
        .snapshot()
        .highlights
        .iter()
        .map(|span| span.start)
        .collect::<Vec<_>>();
    assert_eq!(columns, vec![0, 10, 13]);
}

#[test]
fn the_lowest_priority_number_wins_where_rules_overlap() {
    let mut terminal = TerminalModel::new(30, 2, 0);
    terminal.feed(b"interface down");
    let loud = HighlightRule::from_pattern(
        "down",
        PatternMode {
            regex: false,
            case_sensitive: false,
            whole_word: false,
        },
        HighlightStyle {
            foreground: Some(rgb(0xff0000)),
            ..HighlightStyle::default()
        },
    )
    .expect("rule")
    .with_identity("loud", "Loud", 1);
    let broad = HighlightRule::from_pattern(
        "interface down",
        PatternMode {
            regex: false,
            case_sensitive: false,
            whole_word: false,
        },
        HighlightStyle {
            foreground: Some(rgb(0x0000ff)),
            bold: Some(true),
            ..HighlightStyle::default()
        },
    )
    .expect("rule")
    .with_identity("broad", "Broad", 50);
    // Order of the list does not matter, priority does.
    for rules in [vec![loud.clone(), broad.clone()], vec![broad, loud]] {
        terminal.set_highlight_rules(rules);
        let snapshot = terminal.snapshot();
        assert_eq!(snapshot.highlight_at(0, 12).expect("span").rule_id, "loud");
        assert_eq!(snapshot.highlight_at(0, 2).expect("span").rule_id, "broad");
        let down = run_containing(&snapshot, "down");
        assert_eq!(down.style.foreground, rgb(0xff0000));
        assert!(
            down.style.bold,
            "attributes the winner leaves alone come from the other rule"
        );
    }
}

#[test]
fn at_most_sixty_four_matches_are_applied_on_a_line() {
    let mut terminal = TerminalModel::new(200, 2, 0);
    terminal.feed("x ".repeat(90).as_bytes());
    terminal.set_highlight_rules(vec![word_rule("x", true, false, 10)]);
    let snapshot = terminal.snapshot();
    assert_eq!(snapshot.highlights.len(), MAX_MATCHES_PER_LINE);
    assert_eq!(MAX_MATCHES_PER_LINE, 64);
}

#[test]
fn a_tinted_background_blends_with_the_cell_background() {
    let mut terminal = TerminalModel::new(20, 2, 0);
    terminal.feed(b"error");
    terminal.set_highlight_rules(vec![
        HighlightRule::new(
            "error",
            HighlightStyle {
                background: Some(rgb(0xff0000)),
                background_tint: Some(0),
                ..HighlightStyle::default()
            },
        )
        .expect("rule"),
    ]);
    let snapshot = terminal.snapshot();
    assert_eq!(
        run_containing(&snapshot, "error").style.background,
        TerminalTheme::default().background
    );
    terminal.set_highlight_rules(vec![
        HighlightRule::new(
            "error",
            HighlightStyle {
                background: Some(rgb(0xff0000)),
                background_tint: Some(255),
                ..HighlightStyle::default()
            },
        )
        .expect("rule"),
    ]);
    let snapshot = terminal.snapshot();
    assert_eq!(
        run_containing(&snapshot, "error").style.background,
        rgb(0xff0000)
    );
}

#[test]
fn a_highlight_colour_is_kept_readable_on_the_themes_background() {
    let pale_yellow = rgb(0xffcc00);
    let rule = || {
        HighlightRule::new(
            "up",
            HighlightStyle {
                foreground: Some(pale_yellow),
                ..HighlightStyle::default()
            },
        )
        .expect("valid regex")
    };
    let styled = |theme: TerminalTheme| {
        let mut terminal = TerminalModel::new(20, 2, 0);
        terminal.set_theme(theme);
        terminal.feed(b"link up");
        terminal.set_highlight_rules(vec![rule()]);
        run_containing(&terminal.snapshot(), "up").style.clone()
    };
    let dark = styled(TerminalTheme::default());
    assert_eq!(
        dark.foreground, pale_yellow,
        "a colour that reads is not touched"
    );
    let light = styled(TerminalTheme {
        background: rgb(0xffffff),
        foreground: rgb(0x222222),
        ..TerminalTheme::default()
    });
    assert_ne!(light.foreground, pale_yellow);
    assert!(
        light.foreground.r < pale_yellow.r,
        "it is darkened on white: {:?}",
        light.foreground
    );
    assert_eq!(
        (
            light.foreground.r > light.foreground.b,
            light.foreground.g > light.foreground.b
        ),
        (true, true),
        "and keeps its hue"
    );
}
