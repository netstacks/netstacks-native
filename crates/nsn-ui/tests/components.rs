//! The owner's one-component rule (`docs/06` §10), checked in the source.
//!
//! Feature code declares content; only the shared widgets draw containers,
//! borders, radii, shadows and buttons. This test reads the feature modules
//! and fails on any styling call, so a one-off dialog, popover, form layout
//! or button cannot come back unnoticed.

use std::fs;
use std::path::{Path, PathBuf};

/// Feature modules: dialogs, views, the shell and the settings window, which
/// only lay out chrome.
const FEATURE_ROOTS: &[&str] = &[
    "src/dialogs",
    "src/views",
    "src/shell",
    "src/shell.rs",
    "src/settings",
];

/// Shared widgets that live outside `widgets/`: the terminal view and the
/// virtualized table are in the widget set of `docs/06` §1 and draw their own
/// cells.
const WIDGETS_OUTSIDE_WIDGETS: &[&str] = &["src/views/terminal.rs", "src/views/table.rs"];

/// Feature modules that are pure declarations: not even a layout `div()`.
const DECLARATIVE: &[&str] = &[
    "src/dialogs",
    "src/views/clip_history.rs",
    "src/views/find_bar.rs",
];

/// Calls that style a container, a border, a radius, a shadow or a button.
const STYLING: &[&str] = &[
    ".rounded",
    ".border",
    ".shadow(",
    ".bg(",
    ".text_color(",
    ".font_weight(",
    "gpui_color(",
    "gpui_shadow(",
    "Role::Button",
];

/// Chrome modules may lay out but must use `widgets::Button` for every button.
const CHROME_ROOTS: &[&str] = &["src/skin"];

/// The shortcut table writes key chords as the platforms print them (`⌘⇧K`,
/// `Ctrl+Alt+←`): text, not icons.
const CHORD_NOTATION: &[&str] = &["src/skin/actions.rs"];

/// Whether `character` is a pictograph or symbol used as an icon: arrows,
/// technical and geometric shapes, dingbats, symbols and emoji. Typographic
/// marks such as `·`, `×`, `…` and `•` are text and stay allowed.
fn is_glyph_icon(character: char) -> bool {
    matches!(u32::from(character), 0x2190..=0x2BFF | 0x1F000..=0x1FAFF)
}

/// Every glyph icon in `line`, written as a character or as a `\u{…}` escape.
fn glyph_icons(line: &str) -> Vec<char> {
    let mut found = line
        .chars()
        .filter(|character| is_glyph_icon(*character))
        .collect::<Vec<_>>();
    let mut rest = line;
    while let Some(start) = rest.find("\\u{") {
        rest = &rest[start + 3..];
        let Some(end) = rest.find('}') else {
            break;
        };
        if let Some(character) = u32::from_str_radix(&rest[..end], 16)
            .ok()
            .and_then(char::from_u32)
            .filter(|character| is_glyph_icon(*character))
        {
            found.push(character);
        }
    }
    found
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(root: &Path, output: &mut Vec<PathBuf>) {
    if root.is_file() {
        output.push(root.to_owned());
        return;
    }
    let mut entries = fs::read_dir(root)
        .unwrap_or_else(|error| panic!("reading {}: {error}", root.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .collect::<Vec<_>>();
    entries.sort();
    for entry in entries {
        if entry.is_dir() {
            rust_files(&entry, output);
        } else if entry.extension().is_some_and(|extension| extension == "rs") {
            output.push(entry);
        }
    }
}

fn relative(path: &Path) -> String {
    path.strip_prefix(crate_dir())
        .expect("a path in the crate")
        .to_string_lossy()
        .replace('\\', "/")
}

fn under(path: &str, roots: &[&str]) -> bool {
    roots
        .iter()
        .any(|root| path == *root || path.starts_with(&format!("{root}/")))
}

/// The code of `source` without comments and without its `#[cfg(test)]`
/// module, which may build fixtures however it likes.
fn code(source: &str) -> String {
    let source = source.split("#[cfg(test)]").next().unwrap_or_default();
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every `(line, pattern)` in `source` that breaks the rule.
fn violations(source: &str, patterns: &[&str]) -> Vec<(usize, String)> {
    code(source)
        .lines()
        .enumerate()
        .flat_map(|(index, line)| {
            patterns
                .iter()
                .filter(move |pattern| line.contains(**pattern))
                .map(move |pattern| (index + 1, (*pattern).to_owned()))
        })
        .collect()
}

fn scan(roots: &[&str], patterns: impl Fn(&str) -> Vec<&'static str>) -> Vec<String> {
    let mut files = Vec::new();
    for root in roots {
        rust_files(&crate_dir().join(root), &mut files);
    }
    let mut found = Vec::new();
    for file in files {
        let path = relative(&file);
        if WIDGETS_OUTSIDE_WIDGETS.contains(&path.as_str()) {
            continue;
        }
        let source = fs::read_to_string(&file).expect("a readable source file");
        for (line, pattern) in violations(&source, &patterns(&path)) {
            found.push(format!("{path}:{line}: {pattern}"));
        }
    }
    found
}

#[test]
fn feature_modules_declare_content_and_never_style_it() {
    let found = scan(FEATURE_ROOTS, |path| {
        let mut patterns = STYLING.to_vec();
        if under(path, DECLARATIVE) {
            patterns.push("div()");
        }
        patterns
    });
    assert!(
        found.is_empty(),
        "feature code styles its own UI; use or extend nsn_ui::widgets instead (docs/06 §10):\n{}",
        found.join("\n")
    );
}

#[test]
fn chrome_buttons_are_shared_buttons() {
    let found = scan(CHROME_ROOTS, |_| vec!["Role::Button"]);
    assert!(
        found.is_empty(),
        "chrome draws its own button; use nsn_ui::widgets::Button:\n{}",
        found.join("\n")
    );
}

#[test]
fn feature_code_draws_icons_from_the_icon_set_not_glyphs() {
    let mut files = Vec::new();
    for root in FEATURE_ROOTS.iter().chain(CHROME_ROOTS) {
        rust_files(&crate_dir().join(root), &mut files);
    }
    let mut found = Vec::new();
    for file in files {
        let path = relative(&file);
        if CHORD_NOTATION.contains(&path.as_str())
            || WIDGETS_OUTSIDE_WIDGETS.contains(&path.as_str())
        {
            continue;
        }
        let source = fs::read_to_string(&file).expect("a readable source file");
        for (index, line) in code(&source).lines().enumerate() {
            for glyph in glyph_icons(line) {
                found.push(format!("{path}:{}: {glyph:?}", index + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "feature code draws a Unicode glyph as an icon; use widgets::Icon (docs/06 §10):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_glyph_scan_finds_literals_and_escapes_and_allows_typography() {
    assert_eq!(glyph_icons(r#"Button::icon("x", "✕", "Close")"#), ['✕']);
    assert_eq!(glyph_icons(r#"(ChromeAction::Find, "\u{2315}")"#), ['⌕']);
    assert_eq!(glyph_icons(r#""\u{1f513}""#), ['\u{1f513}']);
    assert_eq!(
        glyph_icons(r#"format!("{a} \u{b7} {b} × {c}…")"#),
        Vec::<char>::new()
    );
}

#[test]
fn the_scan_finds_what_it_looks_for() {
    let sample = "fn body() {\n    div()\n        .rounded(px(4.))\n        // .bg(red) in a comment is fine\n        .role(Role::Button)\n}\n#[cfg(test)]\nmod tests { fn fixture() { div().bg(red); } }\n";
    let found = violations(sample, &[".rounded", ".bg(", "Role::Button", "div()"]);
    assert_eq!(
        found,
        vec![
            (2, "div()".to_owned()),
            (3, ".rounded".to_owned()),
            (5, "Role::Button".to_owned()),
        ]
    );
}

#[test]
fn every_feature_root_exists() {
    for root in FEATURE_ROOTS
        .iter()
        .chain(CHROME_ROOTS)
        .chain(CHORD_NOTATION)
        .chain(DECLARATIVE)
        .chain(WIDGETS_OUTSIDE_WIDGETS)
    {
        assert!(crate_dir().join(root).exists(), "{root} is missing");
    }
}

/// What only the shared menus may write: the menu roles and free-floating
/// overlays (`docs/10` ground rules: no feature draws its own menu).
const MENU_DRAWING: &[&str] = &["Role::Menu", "anchored("];

#[test]
fn no_feature_draws_its_own_menu() {
    let roots = FEATURE_ROOTS
        .iter()
        .chain(CHROME_ROOTS)
        .copied()
        .collect::<Vec<_>>();
    let found = scan(&roots, |_| MENU_DRAWING.to_vec());
    assert!(
        found.is_empty(),
        "feature code draws its own menu; use widgets::ContextMenu or a Popover menu:\n{}",
        found.join("\n")
    );
    // The scan sees every menu role.
    let sample = "div().role(Role::MenuItemCheckBox)\ndeferred(anchored().child(x))\n";
    assert_eq!(
        violations(sample, MENU_DRAWING),
        vec![(1, "Role::Menu".to_owned()), (2, "anchored(".to_owned())]
    );
}
