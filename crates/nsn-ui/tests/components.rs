//! The owner's one-component rule (`docs/06` §10), checked in the source.
//!
//! Feature code declares content; only the shared widgets draw containers,
//! borders, radii, shadows and buttons. This test reads the feature modules
//! and fails on any styling call, so a one-off dialog, popover, form layout
//! or button cannot come back unnoticed.

use std::fs;
use std::path::{Path, PathBuf};

/// Feature modules: dialogs, views and the shell, which only lay out chrome.
const FEATURE_ROOTS: &[&str] = &["src/dialogs", "src/views", "src/shell", "src/shell.rs"];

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
        .chain(DECLARATIVE)
        .chain(WIDGETS_OUTSIDE_WIDGETS)
    {
        assert!(crate_dir().join(root).exists(), "{root} is missing");
    }
}
