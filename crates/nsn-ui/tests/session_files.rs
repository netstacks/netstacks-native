//! Session files in the chrome (`docs/11` M2-T15): the menu entries, the
//! fake source's record, and the import results modal.

use gpui::TestAppContext;
use nsn_backend::{ExportScope, ImportReport};
use nsn_ui::data_source::{DataCall, DataSource, FakeDataSource};
use nsn_ui::dialogs::ImportResultsDialog;
use nsn_ui::skin::{ActionSet, ActionState, menu_tree};
use nsn_ui::tokens::{Skin, Theme};

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

fn labels_of(actions: ActionSet, skin: Skin, menu: &str) -> Vec<String> {
    let state = ActionState::new(actions, |_| true);
    menu_tree(&state, skin)
        .iter()
        .filter(|group| group.name == menu)
        .flat_map(|group| group.items.iter().map(|item| item.label.to_string()))
        .collect()
}

#[test]
fn the_file_menu_lists_the_session_files_only_when_they_are_served() {
    for skin in SKINS {
        let without = labels_of(ActionSet::local_shell(skin, false), skin, "File");
        assert!(
            !without
                .iter()
                .any(|label| label.starts_with("Import Sessions")),
            "{skin:?}"
        );
        let served = ActionSet::local_shell(skin, false)
            .with_sessions()
            .with_data_files();
        let with = labels_of(served, skin, "File");
        for expected in [
            "Import Sessions…",
            "Export Sessions as JSON…",
            "Export Sessions as CSV…",
            "Download Example CSV Template…",
        ] {
            assert!(
                with.iter().any(|label| label == expected),
                "{skin:?}: {with:?}"
            );
        }
    }
}

#[test]
fn a_session_and_a_folder_export_from_the_sessions_menu() {
    let skin = Skin::Gnome;
    let served = ActionSet::local_shell(skin, false)
        .with_sessions()
        .with_data_files();
    let labels = labels_of(served, skin, "Sessions");
    assert!(
        labels.iter().any(|label| label == "Export Session…"),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "Export Folder…"),
        "{labels:?}"
    );
}

#[gpui::test]
async fn the_fake_source_records_what_it_was_asked(cx: &mut TestAppContext) {
    let source = FakeDataSource::new("/data/store.db");
    source.report_for_imports(ImportReport {
        sessions_created: 2,
        ..ImportReport::default()
    });
    let path = std::path::Path::new("/tmp/sessions.json");
    source
        .export_sessions(ExportScope::Folder("Lab".to_owned()), path)
        .await
        .expect("exported")
        .expect("served");
    let report = source
        .import_sessions(path, Some("folder-1".to_owned()))
        .await
        .expect("imported")
        .expect("served");
    assert_eq!(report.sessions_created, 2);
    assert_eq!(
        source.calls(),
        vec![
            DataCall::ExportSessions(ExportScope::Folder("Lab".to_owned()), path.to_owned()),
            DataCall::ImportSessions(path.to_owned(), Some("folder-1".to_owned())),
        ]
    );
    let _ = cx;
}

#[gpui::test]
fn the_results_modal_shows_counts_and_warnings(cx: &mut TestAppContext) {
    let report = ImportReport {
        sessions_created: 3,
        folders_created: 1,
        warnings: vec!["Row 2: skipped, it has no name or no host".to_owned()],
    };
    let (dialog, cx) = cx.add_window_view(|window, cx| {
        ImportResultsDialog::new(report.clone(), Theme::dark(), window, cx)
    });
    cx.update(|window, app| {
        let opener = app.focus_handle();
        dialog.update(app, |dialog, cx| dialog.open(&opener, window, cx));
    });
    cx.run_until_parked();
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.report().clone()),
        report
    );
    modal.update_in(cx, nsn_ui::widgets::Modal::dismiss);
    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
}
