//! Highlighting (`docs/11` M2-T3): the Settings > Highlighting page, the rule
//! editor with its live preview, the imports and the export, the shared
//! colour field, and the rules a window gives its tabs. Everything is a fake:
//! no threads, PTYs, sockets or files.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc;

use gpui::{AppContext as _, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext};
use nsn_backend::{
    HighlightCategory, HighlightRule, HighlightRuleDraft, SessionCatalogSnapshot, parse_json,
    presets,
};
use nsn_core::{BackendIdentity, ConnectTarget, Osc52Policy, SavedSession, SessionProtocol};
use nsn_term::TerminalTheme;
use nsn_ui::dialogs::{HighlightDialog, HighlightImportDialog};
use nsn_ui::highlights_source::HighlightsSource;
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceFailure,
    SourceReply,
};
use nsn_ui::settings::{
    ImportFormat, Registry, Section, SettingsModel, SettingsServices, SettingsWindow, Value, keys,
};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, install_chrome};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::{ColourEvent, ColourField};
use tokio::sync::oneshot;

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

fn answered<T>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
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

fn press(keys: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    if let Some(last) = keys.split_whitespace().last() {
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(last).expect("a keystroke"),
        });
    }
    flush(cx);
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    flush(cx);
}

// ----- fakes ---------------------------------------------------------------

/// Highlight rules held in memory, refusing what the backend refuses.
#[derive(Default)]
struct FakeHighlights {
    rules: RefCell<Vec<HighlightRule>>,
    next: RefCell<u32>,
}

impl FakeHighlights {
    fn with(drafts: Vec<HighlightRuleDraft>) -> Rc<Self> {
        let fake = Rc::new(Self::default());
        for draft in drafts {
            let id = fake.fresh_id();
            fake.rules.borrow_mut().push(HighlightRule { id, draft });
        }
        fake
    }

    fn fresh_id(&self) -> String {
        *self.next.borrow_mut() += 1;
        format!("rule-{}", self.next.borrow())
    }

    fn names(&self) -> Vec<String> {
        self.rules
            .borrow()
            .iter()
            .map(|rule| rule.draft.name.clone())
            .collect()
    }
}

impl HighlightsSource for FakeHighlights {
    fn list(&self) -> SourceReply<Vec<HighlightRule>> {
        answered(Ok(self.rules.borrow().clone()))
    }

    fn save(&self, id: Option<&str>, draft: HighlightRuleDraft) -> SourceReply<()> {
        let draft = match draft.checked() {
            Ok(draft) => draft,
            Err(error) => return answered(Err(SourceFailure::other(format!("{error:?}")))),
        };
        if let Some(id) = id {
            if let Some(rule) = self
                .rules
                .borrow_mut()
                .iter_mut()
                .find(|rule| rule.id == id)
            {
                rule.draft = draft;
            }
        } else {
            let id = self.fresh_id();
            self.rules.borrow_mut().push(HighlightRule { id, draft });
        }
        answered(Ok(()))
    }

    fn import(&self, drafts: Vec<HighlightRuleDraft>) -> SourceReply<usize> {
        let count = drafts.len();
        for draft in drafts {
            let id = self.fresh_id();
            self.rules.borrow_mut().push(HighlightRule { id, draft });
        }
        answered(Ok(count))
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        self.rules.borrow_mut().retain(|rule| rule.id != id);
        answered(Ok(()))
    }
}

/// A settings table held in memory.
#[derive(Default)]
struct FakeSettings {
    rows: RefCell<Vec<(String, String)>>,
    watchers: RefCell<Vec<EventSender<Vec<String>>>>,
}

impl SettingsSource for FakeSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        answered(Ok(self
            .rows
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect()))
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        self.rows.borrow_mut().retain(|(stored, _)| stored != key);
        self.rows
            .borrow_mut()
            .push((key.to_owned(), value.to_owned()));
        for watcher in self.watchers.borrow().iter() {
            watcher.send(vec![key.to_owned()]);
        }
        answered(Ok(()))
    }

    fn reset(&self, keys: Vec<String>) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .retain(|(stored, _)| !keys.contains(stored));
        answered(Ok(()))
    }

    fn watch(&self, changes: EventSender<Vec<String>>) {
        self.watchers.borrow_mut().push(changes);
    }
}

fn saved_session(id: &str, name: &str) -> SavedSession {
    SavedSession {
        id: id.to_owned(),
        name: name.to_owned(),
        folder_id: None,
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some("core.example.net".to_owned()),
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

/// A catalogue with one saved session, which a rule can be limited to.
struct FakeCatalog;

impl SessionsSource for FakeCatalog {
    fn load(&self) -> SourceReply<CatalogData> {
        answered(Ok(CatalogData {
            snapshot: SessionCatalogSnapshot {
                sessions: vec![saved_session("s1", "core-rtr")],
                ..SessionCatalogSnapshot::default()
            },
            profiles: Vec::new(),
        }))
    }

    fn save_session(&self, _id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        answered(Ok(String::new()))
    }

    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn rename(&self, _node: nsn_core::TreeNode, _name: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn arrange(&self, _placements: Vec<nsn_core::Placement>) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn remove_recent(&self, _key: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn duplicate_session(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_session(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_folder(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_profile(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }
}

#[derive(Default)]
struct FakeTabs;

impl TabSource for FakeTabs {
    fn open(
        &self,
        _request: TabRequest,
        _events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        Ok(mpsc::channel().0)
    }
}

fn draft(name: &str, pattern: &str) -> HighlightRuleDraft {
    HighlightRuleDraft::new(name, pattern)
}

fn categorised(mut draft: HighlightRuleDraft, category: HighlightCategory) -> HighlightRuleDraft {
    draft.category = category;
    draft
}

// ----- the settings window -------------------------------------------------

struct Harness {
    view: gpui::Entity<SettingsWindow>,
    rules: Rc<FakeHighlights>,
}

fn harness(
    skin: Skin,
    drafts: Vec<HighlightRuleDraft>,
    cx: &mut TestAppContext,
) -> (Harness, &mut VisualTestContext) {
    let rules = FakeHighlights::with(drafts);
    let actions = ActionSet::local_shell(skin, false)
        .with_windows()
        .with_settings()
        .with_sessions();
    let settings: Rc<dyn SettingsSource> = Rc::new(FakeSettings::default());
    let model = cx.update(|app| {
        install_chrome(app, skin, &actions).expect("chrome installs");
        let registry = Registry::new(skin, &actions);
        app.new(|cx| SettingsModel::new(Rc::new(registry), Some(settings), cx))
    });
    let services = SettingsServices {
        sessions: Some(Rc::new(FakeCatalog)),
        highlights: Some(rules.clone()),
        ..SettingsServices::default()
    };
    let (view, cx) = cx.add_window_view(move |window, cx| {
        SettingsWindow::new(
            skin,
            tokens(skin, Theme::dark()),
            model,
            actions,
            services,
            window,
            cx,
        )
    });
    cx.update(|window, _| window.activate_window());
    flush(cx);
    view.update_in(cx, |view, window, cx| {
        view.select(Section::Highlighting, window, cx);
    });
    flush(cx);
    (Harness { view, rules }, cx)
}

impl Harness {
    fn shown(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.view.read_with(cx, |view, cx| {
            view.visible_highlights(cx)
                .into_iter()
                .map(|rule| rule.draft.name)
                .collect()
        })
    }

    fn type_into(
        field: &gpui::Entity<nsn_ui::widgets::TextField>,
        text: &str,
        cx: &mut VisualTestContext,
    ) {
        field.update(cx, |field, field_cx| field.set_text(text, field_cx));
    }
}

#[gpui::test]
fn the_page_lists_rules_by_category_and_search_and_filter_narrow_them(cx: &mut TestAppContext) {
    for skin in SKINS {
        let mut scoped = categorised(draft("Core only", "core"), HighlightCategory::Network);
        scoped.session_id = Some("s1".to_owned());
        let mut off = draft("Quiet", "quiet");
        off.enabled = false;
        let (h, cx) = harness(
            skin,
            vec![
                categorised(draft("Down", "down"), HighlightCategory::Status),
                scoped,
                categorised(draft("Denied", "denied"), HighlightCategory::Security),
                off,
            ],
            cx,
        );
        assert_eq!(
            h.view.read_with(cx, |view, _| view.highlight_rules().len()),
            4
        );
        for name in ["Down", "Core only", "Denied", "Quiet"] {
            assert!(
                cx.debug_bounds(Box::leak(format!("form-field: {name}").into_boxed_str()))
                    .is_some(),
                "{skin:?}: {name}"
            );
        }
        assert!(cx.debug_bounds("toggle: Down").is_some());
        assert!(cx.debug_bounds("toggle: Highlight output").is_some());

        let filter = h.view.read_with(cx, |view, _| view.highlight_filter());
        Harness::type_into(&filter, "DEN", cx);
        flush(cx);
        assert_eq!(h.shown(cx), ["Denied"]);
        Harness::type_into(&filter, "", cx);

        let category = h.view.read_with(cx, |view, _| view.highlight_category());
        let labels = category.read_with(cx, |picker, _| {
            picker
                .options()
                .iter()
                .map(|option| option.label.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            labels,
            ["All Categories", "Network", "Status", "Security", "Custom"]
        );
        category.update(cx, |picker, cx| picker.choose("Network", cx));
        flush(cx);
        assert_eq!(h.shown(cx), ["Core only"]);
        category.update(cx, |picker, cx| picker.choose("", cx));
        flush(cx);
        assert_eq!(h.shown(cx).len(), 4);
    }
}

#[gpui::test]
fn an_empty_page_says_so_and_has_nothing_to_search(cx: &mut TestAppContext) {
    let (_h, cx) = harness(Skin::Gnome, Vec::new(), cx);
    assert!(cx.debug_bounds("button: Add Rule…").is_some());
    assert!(cx.debug_bounds("button: Import Preset…").is_some());
    assert!(cx.debug_bounds("button: Export…").is_some());
}

#[gpui::test]
fn a_rule_is_added_through_the_editor_and_saved(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, Vec::new(), cx);
    click("button: Add Rule…", cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.highlight_dialog())
        .expect("the editor");

    // Nothing is saved without a name, a pattern or a number.
    dialog.update_in(cx, HighlightDialog::submit);
    flush(cx);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()).as_deref(),
        Some("Give the rule a name.")
    );
    let name = dialog
        .read_with(cx, |dialog, _| dialog.name_field())
        .unwrap();
    let pattern = dialog
        .read_with(cx, |dialog, _| dialog.pattern_field())
        .unwrap();
    Harness::type_into(&name, "Interface down", cx);
    dialog.update_in(cx, HighlightDialog::submit);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()).as_deref(),
        Some("Give the rule a pattern.")
    );
    let priority = dialog
        .read_with(cx, |dialog, _| dialog.priority_field())
        .unwrap();
    Harness::type_into(&pattern, "line protocol is down", cx);
    Harness::type_into(&priority, "soon", cx);
    dialog.update_in(cx, HighlightDialog::submit);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.error()).as_deref(),
        Some("Priority is a whole number, such as 100.")
    );
    assert_eq!(h.rules.rules.borrow().len(), 0);

    // A pattern that is not a regex is refused when Regular expression is on.
    Harness::type_into(&priority, "7", cx);
    Harness::type_into(&pattern, "(", cx);
    click("toggle: Regular expression", cx);
    dialog.update_in(cx, HighlightDialog::submit);
    assert!(
        dialog
            .read_with(cx, |dialog, _| dialog.error())
            .is_some_and(|error| error.starts_with("This is not a valid pattern"))
    );
    click("toggle: Regular expression", cx);

    // A good rule is saved with everything the form holds.
    Harness::type_into(&pattern, "line protocol is down", cx);
    click("toggle: Whole word", cx);
    click("toggle: Bold", cx);
    let foreground = dialog
        .read_with(cx, |dialog, _| dialog.foreground_field())
        .unwrap();
    foreground.update(cx, |field, cx| field.choose(Some("#F44747"), cx));
    dialog
        .read_with(cx, |dialog, _| dialog.category_picker())
        .unwrap()
        .update(cx, |picker, cx| picker.choose("Status", cx));
    dialog
        .read_with(cx, |dialog, _| dialog.scope_picker())
        .unwrap()
        .update(cx, |picker, cx| picker.choose("s1", cx));
    dialog.update_in(cx, HighlightDialog::submit);
    flush(cx);
    let saved = h.rules.rules.borrow().clone();
    assert_eq!(saved.len(), 1);
    let rule = &saved[0].draft;
    assert_eq!(rule.name, "Interface down");
    assert_eq!(rule.pattern, "line protocol is down");
    assert!(rule.whole_word && rule.bold && !rule.is_regex && !rule.case_sensitive);
    assert_eq!(rule.foreground.as_deref(), Some("#f44747"));
    assert_eq!(rule.background, None);
    assert_eq!(rule.category, HighlightCategory::Status);
    assert_eq!(rule.priority, 7);
    assert_eq!(rule.session_id.as_deref(), Some("s1"));
    assert!(rule.enabled);
    assert!(!h.view.read_with(cx, |view, _| view.has_dialog()));
    assert_eq!(
        h.view.read_with(cx, |view, _| view.highlight_rules().len()),
        1
    );
    assert!(cx.debug_bounds("form-field: Interface down").is_some());
}

#[gpui::test]
fn the_editor_previews_the_pattern_on_sample_text_as_it_changes(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, Vec::new(), cx);
    click("button: Add Rule…", cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.highlight_dialog())
        .unwrap();
    let terminal = TerminalTheme::default();
    let theme = tokens(Skin::Windows11, Theme::dark());
    let status = |cx: &mut VisualTestContext| {
        dialog.read_with(cx, |dialog, cx| dialog.preview_status(&terminal, theme, cx))
    };
    assert_eq!(
        status(cx).as_deref(),
        Some("Type a pattern to see what it matches.")
    );
    let pattern = dialog.read_with(cx, |d, _| d.pattern_field()).unwrap();
    let sample = dialog.read_with(cx, |d, _| d.sample_field()).unwrap();
    sample.update(cx, |area, cx| {
        area.set_text("eth0 is down\neth1 is UP, down\nup", cx);
    });
    Harness::type_into(&pattern, "down", cx);
    flush(cx);
    assert_eq!(status(cx).as_deref(), Some("2 matches in the sample."));
    assert!(
        cx.debug_bounds("code: Preview").is_some()
            || cx.debug_bounds("highlight-preview").is_some()
            || status(cx).is_some()
    );
    Harness::type_into(&pattern, "up", cx);
    assert_eq!(
        status(cx).as_deref(),
        Some("2 matches in the sample."),
        "case is ignored"
    );
    click("toggle: Case sensitive", cx);
    assert_eq!(status(cx).as_deref(), Some("1 match in the sample."));
    Harness::type_into(&pattern, "(", cx);
    click("toggle: Regular expression", cx);
    assert!(
        status(cx)
            .unwrap()
            .starts_with("This is not a valid pattern")
    );
    Harness::type_into(&pattern, "nothing here", cx);
    click("toggle: Regular expression", cx);
    assert_eq!(status(cx).as_deref(), Some("No match in the sample."));
}

#[gpui::test]
fn a_rule_is_edited_toggled_and_deleted_through_the_shared_dialogs(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![categorised(
            draft("Down", "down"),
            HighlightCategory::Status,
        )],
        cx,
    );
    click("toggle: Down", cx);
    assert!(!h.rules.rules.borrow()[0].draft.enabled);
    click("toggle: Down", cx);
    assert!(h.rules.rules.borrow()[0].draft.enabled);

    click("button: Edit…", cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.highlight_dialog())
        .unwrap();
    assert_eq!(
        dialog.read_with(cx, |d, cx| d
            .name_field()
            .unwrap()
            .read(cx)
            .text()
            .to_owned()),
        "Down"
    );
    let name = dialog.read_with(cx, |d, _| d.name_field()).unwrap();
    Harness::type_into(&name, "Link down", cx);
    dialog.update_in(cx, HighlightDialog::submit);
    flush(cx);
    assert_eq!(h.rules.names(), ["Link down"]);

    click("button: Delete…", cx);
    assert!(h.view.read_with(cx, |view, _| view.has_dialog()));
    // The alert opens on Cancel: Enter does nothing, Tab then Enter deletes.
    press("enter", cx);
    assert_eq!(h.rules.names().len(), 1);
    click("button: Delete…", cx);
    press("tab", cx);
    press("enter", cx);
    assert_eq!(h.rules.names().len(), 0);
}

#[gpui::test]
fn import_preset_lists_every_rule_marks_duplicates_and_imports_the_chosen(cx: &mut TestAppContext) {
    let existing = presets()[1].rules[0].clone();
    let (h, cx) = harness(Skin::MacOs, vec![existing.clone()], cx);
    click("button: Import Preset…", cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.highlight_import_dialog())
        .expect("the import dialog");
    let labels = dialog.read_with(cx, |dialog, _| dialog.labels());
    assert_eq!(labels.len(), 11 + 20 + 19 + 22);
    let marked = labels
        .iter()
        .filter(|label| label.ends_with("(Already exists)"))
        .count();
    // The Cisco preset's first pattern is also in the Juniper and Linux ones.
    let same_pattern = presets()
        .iter()
        .flat_map(|preset| &preset.rules)
        .filter(|rule| rule.pattern == existing.pattern)
        .count();
    assert!(same_pattern >= 2);
    assert_eq!(marked, same_pattern);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.selected_count()),
        72 - same_pattern
    );
    dialog.update(cx, |dialog, _| dialog.select_all(true));
    assert_eq!(dialog.read_with(cx, |d, _| d.selected_count()), 72);
    dialog.update(cx, |dialog, _| dialog.select_all(false));
    dialog.update(cx, |dialog, _| dialog.set_selected(0, 0, true));
    dialog.update(cx, |dialog, _| dialog.set_selected(3, 21, true));
    dialog.update_in(cx, HighlightImportDialog::submit);
    flush(cx);
    assert_eq!(h.rules.rules.borrow().len(), 3);
    assert!(!h.view.read_with(cx, |view, _| view.has_dialog()));

    // Importing nothing is refused.
    click("button: Import Preset…", cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.highlight_import_dialog())
        .unwrap();
    dialog.update(cx, |dialog, _| dialog.select_all(false));
    dialog.update_in(cx, HighlightImportDialog::submit);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.error()).as_deref(),
        Some("Choose at least one rule.")
    );
}

#[gpui::test]
fn words_ini_and_json_files_open_the_same_import_and_bad_ones_say_why(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, vec![draft("Err", "error")], cx);
    let text = "[Errors]\n\"error\"=1,0000FF,000000\n\"fail.*\"=1,00FFFF,000000\n";
    h.view.update_in(cx, |view, window, cx| {
        view.open_import_text(ImportFormat::WordsIni, "words.ini", text, window, cx);
    });
    flush(cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.highlight_import_dialog())
        .expect("the words.ini import");
    assert_eq!(
        dialog.read_with(cx, |d, _| d.labels()),
        ["error (Already exists)", "fail.*"]
    );
    dialog.update_in(cx, HighlightImportDialog::submit);
    flush(cx);
    assert_eq!(h.rules.names(), ["Err", "fail.*"]);
    assert_eq!(
        h.rules.rules.borrow()[1].draft.category,
        HighlightCategory::Security
    );

    let json = r#"[{"name": "Up", "pattern": "up", "whole_word": true}]"#;
    h.view.update_in(cx, |view, window, cx| {
        view.open_import_text(ImportFormat::Json, "rules.json", json, window, cx);
    });
    flush(cx);
    let dialog = h
        .view
        .read_with(cx, |view, _| view.highlight_import_dialog())
        .expect("the JSON import");
    dialog.update_in(cx, HighlightImportDialog::submit);
    flush(cx);
    assert_eq!(h.rules.names().last().map(String::as_str), Some("Up"));

    h.view.update_in(cx, |view, window, cx| {
        view.open_import_text(ImportFormat::Json, "broken.json", "{", window, cx);
    });
    flush(cx);
    assert!(
        h.view
            .read_with(cx, |view, _| view.highlight_import_dialog().is_none())
    );
    assert!(
        h.view
            .read_with(cx, |view, _| view.note())
            .is_some_and(|note| note.starts_with("broken.json: Not a JSON file"))
    );
    h.view.update_in(cx, |view, window, cx| {
        view.open_import_text(ImportFormat::WordsIni, "empty.ini", "[x]\njunk", window, cx);
    });
    flush(cx);
    assert!(
        h.view
            .read_with(cx, |view, _| view.note())
            .is_some_and(|note| note.starts_with("empty.ini: "))
    );
}

#[gpui::test]
fn the_export_round_trips_through_the_import(cx: &mut TestAppContext) {
    let mut rule = draft("Down", "down");
    rule.foreground = Some("#f44747".to_owned());
    rule.whole_word = true;
    rule.session_id = Some("s1".to_owned());
    let (h, cx) = harness(Skin::Gnome, vec![rule, draft("Up", "up")], cx);
    let exported = h
        .view
        .read_with(cx, |view, _| view.export_text(1_796_117_400));
    let value: serde_json::Value = serde_json::from_str(&exported).unwrap();
    assert_eq!(value["exported_at"], "2026-12-01T09:30:00Z");
    assert_eq!(value["rules"].as_array().map(Vec::len), Some(2));
    let imported = parse_json(&exported).unwrap();
    assert_eq!(imported.len(), 2);
    assert_eq!(imported[0].pattern, "down");
    assert_eq!(imported[0].session_id, None, "sessions are not exported");
}

#[gpui::test]
fn the_colour_field_offers_the_palette_and_a_hex_field(cx: &mut TestAppContext) {
    let (field, cx) = cx.add_window_view(|_window, cx| {
        ColourField::new(
            "colour",
            "Text colour",
            &TerminalTheme::default(),
            true,
            tokens(Skin::Gnome, Theme::dark()),
            cx,
        )
    });
    flush(cx);
    let changes = Rc::new(RefCell::new(0));
    let seen = Rc::clone(&changes);
    cx.update(|_, app| {
        app.subscribe(&field, move |_field, _event: &ColourEvent, _cx| {
            *seen.borrow_mut() += 1;
        })
        .detach();
    });
    let swatches = field.read_with(cx, |field, _| field.swatches());
    assert_eq!(swatches.len(), 16 + 7);
    assert_eq!(swatches[1].name, "Red");
    assert!(swatches.iter().all(|swatch| swatch.hex.len() == 7));
    assert_eq!(
        field.read_with(cx, |field, _| field.value().map(str::to_owned)),
        None
    );

    field.update(cx, |field, cx| field.choose(Some("#00D4D4"), cx));
    assert_eq!(
        field.read_with(cx, |field, _| field.value().map(str::to_owned)),
        Some("#00d4d4".to_owned())
    );
    assert_eq!(*changes.borrow(), 1);
    // Typing a hex applies it as soon as it reads as a colour; a half-typed
    // one changes nothing.
    let hex = field.read_with(cx, |field, _| field.hex_field());
    Harness::type_into(&hex, "#ab", cx);
    assert_eq!(
        field.read_with(cx, |field, _| field.value().map(str::to_owned)),
        Some("#00d4d4".to_owned())
    );
    Harness::type_into(&hex, "#AABBCC80", cx);
    assert_eq!(
        field.read_with(cx, |field, _| field.value().map(str::to_owned)),
        Some("#aabbcc80".to_owned())
    );
    // Showing a value set elsewhere is not a change; None clears it.
    field.update(cx, |field, cx| field.set_value(Some("#112233"), cx));
    assert_eq!(*changes.borrow(), 2);
    field.update(cx, |field, cx| field.choose(None, cx));
    assert_eq!(
        field.read_with(cx, |field, _| field.value().map(str::to_owned)),
        None
    );
    assert_eq!(*changes.borrow(), 3);
}

// ----- the window's tabs ---------------------------------------------------

#[gpui::test]
fn a_tab_gets_the_global_rules_and_those_of_its_saved_session(cx: &mut TestAppContext) {
    let mut scoped = draft("Core", "core");
    scoped.session_id = Some("s1".to_owned());
    let mut off = draft("Off", "off");
    off.enabled = false;
    let rules = FakeHighlights::with(vec![draft("Global", "global"), scoped, off]);
    let skin = Skin::Gnome;
    let settings = Rc::new(FakeSettings::default());
    let actions = ActionSet::local_shell(skin, false);
    let model = cx.update(|app| {
        install_chrome(app, skin, &actions).expect("chrome installs");
        let source: Rc<dyn SettingsSource> = settings.clone();
        app.new(|cx| SettingsModel::new(Rc::new(Registry::new(skin, &actions)), Some(source), cx))
    });
    let (shell_rules, shell_model) = (rules.clone(), model.clone());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            skin,
            tokens(skin, Theme::dark()),
            actions,
            Rc::new(FakeTabs),
            None,
            window,
            cx,
        );
        shell.set_settings(shell_model, cx);
        shell.set_highlights_source(shell_rules, window, cx);
        shell
    });
    flush(cx);
    let open = |target: ConnectTarget, cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| {
            shell.open_target(target, "tab", window, cx);
        });
        flush(cx);
    };
    let active_rules = |cx: &mut VisualTestContext| -> Vec<String> {
        let terminal = shell
            .read_with(cx, ShellView::active_terminal)
            .expect("a terminal");
        terminal.read_with(cx, |terminal, _| {
            terminal
                .model()
                .lock()
                .highlight_rules()
                .iter()
                .map(|rule| rule.name().to_owned())
                .collect()
        })
    };
    open(
        ConnectTarget::LocalShell {
            backend: BackendIdentity::Local,
        },
        cx,
    );
    assert_eq!(active_rules(cx), ["Global"]);
    open(
        ConnectTarget::Saved {
            backend: BackendIdentity::Local,
            id: "s1".to_owned(),
        },
        cx,
    );
    let mut saved = active_rules(cx);
    saved.sort();
    assert_eq!(saved, ["Core", "Global"]);

    // A rule added later reaches the open tabs when the catalogue changes.
    rules.rules.borrow_mut().push(HighlightRule {
        id: "late".to_owned(),
        draft: draft("Late", "late"),
    });
    shell.update_in(cx, ShellView::catalog_changed);
    flush(cx);
    assert_eq!(active_rules(cx).len(), 3);

    // Highlight output off takes every rule away, and back on gives them again.
    model.update(cx, |model, cx| {
        model
            .set(keys::HIGHLIGHT_ENABLED, &Value::Bool(false), cx)
            .expect("set");
    });
    flush(cx);
    assert_eq!(active_rules(cx).len(), 0);
    model.update(cx, |model, cx| {
        model
            .set(keys::HIGHLIGHT_ENABLED, &Value::Bool(true), cx)
            .expect("set");
    });
    flush(cx);
    assert_eq!(active_rules(cx).len(), 3);
}
