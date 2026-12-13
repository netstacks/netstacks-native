//! M2-T16: the shared Import dialog, the other tools' importers in the chrome
//! and the `known_hosts` import.
//!
//! Fakes only: a data source that records its calls and can hold an answer, so
//! a test can stop the dialog in the middle of an import.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{Entity, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};
use nsn_core::{CredentialKind, CredentialProfile};
use nsn_core::{HostKeyEndpoint, HostKeyRecord};
use nsn_import::{Source, parse_securecrt, parse_ssh_config};
use nsn_ui::data_source::{DataCall, DataSource, FakeDataSource};
use nsn_ui::dialogs::{
    DialogEvent, ImportDialog, ImportRequest, ImportStep, KnownHostsImportDialog, KnownHostsStep,
};
use nsn_ui::host_key_source::{HostKeySource, KnownHostsOutcome};
use nsn_ui::sessions_source::{SourceFailure, SourceReply};
use nsn_ui::skin::{ActionSet, ActionState, menu_tree};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::Modal;
use tokio::sync::oneshot;

const SKIN: Skin = Skin::Gnome;

fn flush(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, app| {
            window.simulate_next_frame(app);
            window.draw(app).clear(app);
        });
    }
    cx.run_until_parked();
}

const SECURECRT: &str = r#"<VanDyke version="3.0"><key name="Sessions">
  <key name="Lab"><key name="Core">
    <key name="core1"><dword name="Is Session">1</dword><string name="Hostname">10.0.0.1</string>
      <string name="Protocol Name">SSH2</string><dword name="[SSH2] Port">000008ae</dword></key>
    <key name="core2"><dword name="Is Session">1</dword><string name="Hostname">10.0.0.2</string>
      <string name="Protocol Name">Telnet</string></key></key>
    <key name="lab1"><dword name="Is Session">1</dword><string name="Hostname">10.0.1.1</string></key>
  </key>
  <key name="root1"><dword name="Is Session">1</dword><string name="Hostname">192.0.2.9</string></key>
  <key name="no-host"><dword name="Is Session">1</dword></key>
</key></VanDyke>"#;

fn profile() -> CredentialProfile {
    CredentialProfile {
        id: "prof".to_owned(),
        name: "Lab admin".to_owned(),
        kind: CredentialKind::Password,
        username: Some("netops".to_owned()),
        vault_record_id: None,
        snmp_version: None,
        snmp_community_record_id: None,
        auto_commands: None,
        jump_host_id: None,
        jump_session_id: None,
        certificate_public_key: None,
        settings: nsn_core::ProfileSettings::default(),
        created_at: 0,
        updated_at: 0,
    }
}

fn request(preview: nsn_import::Preview) -> ImportRequest {
    ImportRequest {
        source: Source::SecureCrt,
        path: PathBuf::from("/home/casey/export.xml"),
        preview,
        profiles: vec![profile()],
        into_folder: None,
    }
}

struct Rig {
    dialog: Entity<ImportDialog>,
    modal: Entity<Modal>,
    data: Rc<FakeDataSource>,
    events: Rc<RefCell<Vec<DialogEvent>>>,
    _watching: gpui::Subscription,
}

fn rig(preview: nsn_import::Preview, cx: &mut TestAppContext) -> (Rig, &mut VisualTestContext) {
    let data = Rc::new(FakeDataSource::new("/data/store.db"));
    let source: Rc<dyn DataSource> = data.clone();
    let (dialog, cx) = cx.add_window_view(move |window, cx| {
        ImportDialog::new(
            request(preview),
            source,
            tokens(SKIN, Theme::dark()),
            window,
            cx,
        )
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let watching = cx.cx.update(|app| {
        app.subscribe(&dialog, {
            let events = events.clone();
            move |_dialog, event: &DialogEvent, _cx| events.borrow_mut().push(event.clone())
        })
    });
    cx.update(|window, app| {
        let opener = app.focus_handle();
        dialog.update(app, |dialog, cx| dialog.open(&opener, window, cx));
    });
    flush(cx);
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    (
        Rig {
            dialog,
            modal,
            data,
            events,
            _watching: watching,
        },
        cx,
    )
}

fn labels(rig: &Rig, cx: &mut VisualTestContext) -> (String, Option<String>) {
    let (dismiss, confirm) = rig.modal.read_with(cx, |modal, _| modal.button_labels());
    (dismiss.to_string(), confirm.map(|label| label.to_string()))
}

fn focus(handle: &gpui::FocusHandle, cx: &mut VisualTestContext) {
    cx.update(|window, app| window.focus(handle, app));
    flush(cx);
}

/// Enter, as a person presses it: down, then up, which is when a button acts.
fn press_enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("Enter keystroke"),
    });
    flush(cx);
}

fn press(key: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    flush(cx);
}

fn securecrt() -> nsn_import::Preview {
    parse_securecrt(SECURECRT).expect("parses")
}

// ----- the preview ----------------------------------------------------------

#[gpui::test]
fn the_preview_is_a_tree_with_a_count_and_an_import_button_that_follows_it(
    cx: &mut TestAppContext,
) {
    let (rig, cx) = rig(securecrt(), cx);
    let shown = rig.dialog.read_with(cx, |dialog, _| dialog.labels());
    assert_eq!(
        shown,
        vec![
            "Lab (3)",
            "Core (2)",
            "core1 \u{b7} ssh 10.0.0.1:2222",
            "core2 \u{b7} telnet 10.0.0.2:23",
            "lab1 \u{b7} ssh 10.0.1.1:22",
            "root1 \u{b7} ssh 192.0.2.9:22",
        ]
    );
    assert_eq!(rig.dialog.read_with(cx, |d, _| d.selected_count()), 4);
    assert_eq!(
        labels(&rig, cx),
        ("Cancel".to_owned(), Some("Import (4)".to_owned()))
    );

    rig.dialog
        .update(cx, |dialog, dcx| dialog.select_all(false, dcx));
    flush(cx);
    assert_eq!(rig.dialog.read_with(cx, |d, _| d.selected_count()), 0);
    assert_eq!(labels(&rig, cx).1.as_deref(), Some("Import (0)"));
    assert!(
        !rig.modal.read_with(cx, |modal, _| modal.confirm_enabled()),
        "Import is disabled until something is chosen"
    );

    rig.dialog
        .update(cx, |dialog, dcx| dialog.set_selected(2, true, dcx));
    flush(cx);
    assert_eq!(labels(&rig, cx).1.as_deref(), Some("Import (1)"));
    assert!(rig.modal.read_with(cx, |modal, _| modal.confirm_enabled()));

    rig.dialog
        .update(cx, |dialog, dcx| dialog.select_all(true, dcx));
    assert_eq!(labels(&rig, cx).1.as_deref(), Some("Import (4)"));
}

#[gpui::test]
fn a_session_that_goes_through_a_jump_session_brings_it_along(cx: &mut TestAppContext) {
    let preview = parse_ssh_config(
        "Host target\n  HostName 10.9.9.9\n  ProxyJump bastion\nHost bastion\n  HostName 192.0.2.1\nHost other\n",
        &mut |_| Vec::new(),
    );
    let (rig, cx) = rig(preview, cx);
    rig.dialog.update(cx, |dialog, dcx| {
        dialog.select_all(false, dcx);
        dialog.set_selected(0, true, dcx);
    });
    flush(cx);
    assert_eq!(rig.dialog.read_with(cx, |d, _| d.selected_count()), 1);
    assert_eq!(rig.dialog.read_with(cx, |d, _| d.import_count()), 2);
    assert_eq!(labels(&rig, cx).1.as_deref(), Some("Import (2)"));
}

#[gpui::test]
fn nothing_in_the_file_leaves_import_disabled(cx: &mut TestAppContext) {
    let (rig, cx) = rig(nsn_import::Preview::default(), cx);
    assert!(!rig.modal.read_with(cx, |modal, _| modal.confirm_enabled()));
    assert_eq!(labels(&rig, cx).1.as_deref(), Some("Import (0)"));
}

// ----- importing ------------------------------------------------------------

#[gpui::test]
fn import_creates_one_row_at_a_time_with_the_profile_and_ends_in_the_results(
    cx: &mut TestAppContext,
) {
    let (rig, cx) = rig(securecrt(), cx);
    rig.dialog
        .read_with(cx, |dialog, _| dialog.profile_picker())
        .update(cx, |picker, pcx| picker.choose("prof", pcx));
    rig.dialog
        .update(cx, |dialog, dcx| dialog.set_selected(3, false, dcx));
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);

    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Finished
    );
    assert_eq!(
        rig.data.calls(),
        vec![
            DataCall::ImportRows(vec!["core1".into()], None, Some("prof".into())),
            DataCall::ImportRows(vec!["core2".into()], None, Some("prof".into())),
            DataCall::ImportRows(vec!["lab1".into()], None, Some("prof".into())),
        ]
    );
    assert!(
        rig.modal
            .read_with(cx, |modal, _| modal.description().is_none()),
        "the results step drops the subtitle about choosing sessions"
    );
    let report = rig.dialog.read_with(cx, |d, _| d.report());
    assert_eq!(report.sessions_created, 3);
    assert_eq!(report.folders_created, 3);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("no-host") && warning.contains("no hostname")),
        "what the source left out comes first: {:?}",
        report.warnings
    );
    assert_eq!(labels(&rig, cx), ("Close".to_owned(), None));

    rig.modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert!(!rig.modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(
        *rig.events.borrow(),
        vec![DialogEvent::Answered {
            note: Some("Imported 3 sessions and 3 folders".to_owned())
        }]
    );
}

#[gpui::test]
fn cancel_finishes_the_row_under_way_and_stops_before_the_next(cx: &mut TestAppContext) {
    let (rig, cx) = rig(securecrt(), cx);
    rig.data.hold_rows_after(1);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);

    // One row is done and the second is under way, held by the fake.
    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Importing
    );
    assert_eq!(rig.dialog.read_with(cx, |d, _| d.progress()), (1, 4));
    assert_eq!(rig.data.calls().len(), 2);
    assert_eq!(labels(&rig, cx), ("Cancel".to_owned(), None));
    assert!(
        rig.modal
            .read_with(cx, |modal, _| modal.description().is_none()),
        "the progress step drops the subtitle about choosing sessions"
    );

    rig.modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert!(
        rig.modal.read_with(cx, |modal, _| modal.is_open()),
        "Cancel does not close the dialog: the row under way finishes first"
    );
    assert!(rig.modal.read_with(cx, |modal, _| modal.is_busy()));
    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Importing
    );

    rig.data.release_row();
    flush(cx);

    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Finished
    );
    assert_eq!(rig.data.calls().len(), 2, "the third row was never started");
    let report = rig.dialog.read_with(cx, |d, _| d.report());
    assert_eq!(report.sessions_created, 2);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("cancelled after 2 of 4 sessions")),
        "{:?}",
        report.warnings
    );
    assert!(!rig.modal.read_with(cx, |modal, _| modal.is_busy()));
    assert_eq!(labels(&rig, cx), ("Close".to_owned(), None));
}

#[gpui::test]
fn a_failed_row_stops_the_import_and_says_why(cx: &mut TestAppContext) {
    let (rig, cx) = rig(securecrt(), cx);
    rig.data.refuse_with("The catalogue is locked");
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Finished
    );
    assert_eq!(rig.data.calls().len(), 1);
    let report = rig.dialog.read_with(cx, |d, _| d.report());
    assert_eq!(report.sessions_created, 0);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("stopped after 1 of 4") && warning.contains("locked")),
        "{:?}",
        report.warnings
    );
    rig.modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert_eq!(*rig.events.borrow(), vec![DialogEvent::Cancelled]);
}

// ----- keyboard and focus ---------------------------------------------------

#[gpui::test]
fn enter_on_a_checkbox_never_imports_and_enter_on_the_button_does(cx: &mut TestAppContext) {
    let (rig, cx) = rig(securecrt(), cx);
    let first = rig
        .modal
        .read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(first.is_focused(window), "opens on the first checkbox"));
    press_enter(cx);
    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Preview
    );
    assert_eq!(rig.data.calls(), vec![]);

    let import = rig
        .modal
        .read_with(cx, |modal, _| modal.confirm_focus_handle())
        .expect("an Import button");
    focus(&import, cx);
    press_enter(cx);
    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Finished
    );
}

#[gpui::test]
fn escape_cancels_the_preview(cx: &mut TestAppContext) {
    let (rig, cx) = rig(securecrt(), cx);
    press("escape", cx);
    assert!(!rig.modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(*rig.events.borrow(), vec![DialogEvent::Cancelled]);
}

#[gpui::test]
fn escape_asks_a_running_import_to_stop_and_the_results_open_on_close(cx: &mut TestAppContext) {
    let (rig, cx) = rig(securecrt(), cx);
    rig.data.hold_rows_after(0);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Importing
    );
    // The progress opens on Cancel.
    let cancel = rig
        .modal
        .read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(cancel.is_focused(window)));
    press("escape", cx);
    assert!(rig.modal.read_with(cx, |modal, _| modal.is_open()));
    assert!(rig.modal.read_with(cx, |modal, _| modal.is_busy()));
    rig.data.release_row();
    flush(cx);
    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.step()),
        ImportStep::Finished
    );
    let close = rig
        .modal
        .read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(close.is_focused(window), "the results open on Close"));
    press_enter(cx);
    assert!(!rig.modal.read_with(cx, |modal, _| modal.is_open()));
}

// ----- the chrome -----------------------------------------------------------

fn tools_labels(actions: ActionSet) -> Vec<String> {
    let state = ActionState::new(actions, |_| true);
    menu_tree(&state, SKIN)
        .iter()
        .filter(|group| group.name == "Tools")
        .flat_map(|group| group.items.iter().map(|item| item.label.to_string()))
        .collect()
}

#[test]
fn the_tools_menu_lists_the_importers_only_when_session_files_are_served() {
    let without = tools_labels(ActionSet::local_shell(SKIN, false).with_sessions());
    assert!(!without.iter().any(|label| label.starts_with("Import from")));
    let with = tools_labels(
        ActionSet::local_shell(SKIN, false)
            .with_sessions()
            .with_data_files(),
    );
    for expected in [
        "Import from SecureCRT\u{2026}",
        "Import from PuTTY .reg File\u{2026}",
        "Import from PuTTY Sessions Folder\u{2026}",
        "Import from OpenSSH Config\u{2026}",
    ] {
        assert!(with.iter().any(|label| label == expected), "{with:?}");
    }
}

#[gpui::test]
async fn the_fake_source_loads_a_preview_and_records_the_path(cx: &mut TestAppContext) {
    let source = FakeDataSource::new("/data/store.db");
    source.preview_for_loads(securecrt());
    let path = Path::new("/home/casey/export.xml");
    let preview = source
        .load_import(Source::SecureCrt, path)
        .await
        .expect("answered")
        .expect("served");
    assert_eq!(preview.sessions.len(), 4);
    assert_eq!(
        source.calls(),
        vec![DataCall::LoadImport(Source::SecureCrt, path.to_owned())]
    );
    let _ = cx;
}

// ----- known_hosts ----------------------------------------------------------

#[derive(Default)]
struct FakeTrust {
    asked: RefCell<Vec<PathBuf>>,
    refuse: RefCell<Option<String>>,
}

impl HostKeySource for FakeTrust {
    fn trusted(&self, _endpoint: &HostKeyEndpoint) -> SourceReply<Vec<HostKeyRecord>> {
        answer(Ok(Vec::new()))
    }

    fn unpin(&self, _key: &HostKeyRecord) -> SourceReply<()> {
        answer(Ok(()))
    }

    fn all(&self) -> SourceReply<Vec<HostKeyRecord>> {
        answer(Ok(Vec::new()))
    }

    fn clear(&self) -> SourceReply<()> {
        answer(Ok(()))
    }

    fn import_known_hosts(&self, path: &Path) -> SourceReply<KnownHostsOutcome> {
        self.asked.borrow_mut().push(path.to_owned());
        match self.refuse.borrow().clone() {
            Some(text) => answer(Err(SourceFailure::other(text))),
            None => answer(Ok(KnownHostsOutcome {
                added: 2,
                already_trusted: 1,
                hashed: 3,
                warnings: vec!["1 line with @cert-authority was skipped".to_owned()],
            })),
        }
    }
}

fn answer<T>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

fn known_hosts_rig(
    cx: &mut TestAppContext,
) -> (
    Entity<KnownHostsImportDialog>,
    Rc<FakeTrust>,
    &mut VisualTestContext,
) {
    let trust = Rc::new(FakeTrust::default());
    let source: Rc<dyn HostKeySource> = trust.clone();
    let (dialog, cx) = cx.add_window_view(move |window, cx| {
        KnownHostsImportDialog::new(source, tokens(SKIN, Theme::dark()), window, cx)
    });
    cx.update(|window, app| {
        let opener = app.focus_handle();
        dialog.update(app, |dialog, cx| dialog.open(&opener, window, cx));
    });
    flush(cx);
    (dialog, trust, cx)
}

#[gpui::test]
fn the_known_hosts_dialog_defaults_to_the_openssh_file_and_reports_what_it_did(
    cx: &mut TestAppContext,
) {
    let (dialog, trust, cx) = known_hosts_rig(cx);
    let field = dialog.read_with(cx, |dialog, _| dialog.path_field());
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "~/.ssh/known_hosts"
    );
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(
        *trust.asked.borrow(),
        vec![
            std::env::home_dir()
                .unwrap_or_default()
                .join(".ssh/known_hosts")
        ]
    );
    assert_eq!(
        dialog.read_with(cx, |d, _| d.step()),
        KnownHostsStep::Finished
    );
    let outcome = dialog
        .read_with(cx, |d, _| d.outcome())
        .expect("an outcome");
    assert_eq!(
        (outcome.added, outcome.already_trusted, outcome.hashed),
        (2, 1, 3)
    );
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.button_labels().0.to_string()),
        "Close"
    );
}

#[gpui::test]
fn a_blank_path_or_a_refused_file_is_said_in_the_dialog(cx: &mut TestAppContext) {
    let (dialog, trust, cx) = known_hosts_rig(cx);
    let field = dialog.read_with(cx, |dialog, _| dialog.path_field());
    field.update(cx, |field, fcx| field.set_text("  ", fcx));
    dialog.update_in(cx, KnownHostsImportDialog::submit);
    flush(cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.error()).as_deref(),
        Some("Choose the file to import.")
    );
    assert!(trust.asked.borrow().is_empty());

    field.update(cx, |field, fcx| field.set_text("/nope/known_hosts", fcx));
    *trust.refuse.borrow_mut() = Some("Could not read /nope/known_hosts: NotFound".to_owned());
    dialog.update_in(cx, KnownHostsImportDialog::submit);
    flush(cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.step()),
        KnownHostsStep::Choose
    );
    assert!(
        dialog
            .read_with(cx, |d, _| d.error())
            .unwrap()
            .contains("NotFound")
    );
}

// ----- the window -----------------------------------------------------------

mod window {
    use std::cell::Cell;
    use std::io;
    use std::sync::mpsc;

    use nsn_backend::SessionCatalogSnapshot;
    use nsn_core::{Placement, TreeNode};
    use nsn_ui::sessions_source::{
        CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource,
    };
    use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
    use nsn_ui::skin::install_chrome;

    use super::*;

    struct NoTabs;

    impl TabSource for NoTabs {
        fn open(
            &self,
            _request: TabRequest,
            _events: TabEventSender,
        ) -> io::Result<mpsc::Sender<TabCommand>> {
            Ok(mpsc::channel().0)
        }
    }

    /// An empty catalogue that counts how often it is read.
    #[derive(Default)]
    struct Counting {
        loads: Cell<usize>,
    }

    impl SessionsSource for Counting {
        fn load(&self) -> SourceReply<CatalogData> {
            self.loads.set(self.loads.get() + 1);
            answer(Ok(CatalogData {
                snapshot: SessionCatalogSnapshot {
                    folders: Vec::new(),
                    sessions: Vec::new(),
                    recents: Vec::new(),
                    jump_hosts: Vec::new(),
                },
                profiles: vec![super::profile()],
            }))
        }
        fn save_session(&self, id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
            answer(Ok(id.unwrap_or("new").to_owned()))
        }
        fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn rename(&self, _node: TreeNode, _name: &str) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn arrange(&self, _placements: Vec<Placement>) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn remove_recent(&self, _key: &str) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn duplicate_session(&self, _id: &str) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn delete_session(&self, _id: &str) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn delete_folder(&self, _id: &str) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
            answer(Ok(()))
        }
        fn delete_profile(&self, _id: &str) -> SourceReply<()> {
            answer(Ok(()))
        }
    }

    #[gpui::test]
    fn an_import_from_the_window_reads_the_file_creates_the_sessions_and_reloads_the_tree(
        cx: &mut TestAppContext,
    ) {
        let data = Rc::new(FakeDataSource::new("/data/store.db"));
        data.preview_for_loads(securecrt());
        let sessions = Rc::new(Counting::default());
        let actions = ActionSet::local_shell(SKIN, false)
            .with_sessions()
            .with_data_files();
        let (shell_data, shell_sessions, chrome) =
            (Rc::clone(&data), Rc::clone(&sessions), actions.clone());
        let (shell, cx) = cx.add_window_view(move |window, cx| {
            let mut shell = ShellView::new(
                SKIN,
                tokens(SKIN, Theme::dark()),
                chrome,
                Rc::new(NoTabs),
                None,
                window,
                cx,
            );
            shell.set_sessions_source(shell_sessions, window, cx);
            shell.set_data_source(shell_data);
            shell
        });
        cx.update(|_, app| install_chrome(app, SKIN, &actions).expect("chrome installs"));
        flush(cx);
        let loads = sessions.loads.get();

        shell.update_in(cx, |shell, window, cx| {
            shell.preview_import(
                Source::SecureCrt,
                Path::new("/home/casey/export.xml"),
                None,
                window,
                cx,
            );
        });
        flush(cx);
        let dialog = shell
            .read_with(cx, |shell, _| shell.import_dialog())
            .expect("the Import dialog opens over the window");
        let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
        assert!(modal.read_with(cx, |modal, _| modal.is_open()));
        assert_eq!(dialog.read_with(cx, |d, _| d.import_count()), 4);

        modal.update_in(cx, Modal::confirm);
        flush(cx);
        modal.update_in(cx, Modal::dismiss);
        flush(cx);
        assert!(
            shell
                .read_with(cx, |shell, _| shell.import_dialog())
                .is_none()
        );
        assert!(
            sessions.loads.get() > loads,
            "the sidebar reads the catalogue again after an import"
        );
        let status = shell.read_with(cx, |shell, cx| shell.status_text(cx).to_string());
        assert!(status.contains("Imported 4 sessions"), "{status}");
    }

    fn netstacks_shell<'a>(
        data: &Rc<FakeDataSource>,
        cx: &'a mut TestAppContext,
    ) -> (Entity<ShellView>, &'a mut VisualTestContext) {
        let actions = ActionSet::local_shell(SKIN, false)
            .with_sessions()
            .with_data_files()
            .with_netstacks_import();
        let (shell_data, chrome) = (Rc::clone(data), actions.clone());
        let (shell, cx) = cx.add_window_view(move |window, cx| {
            let mut shell = ShellView::new(
                SKIN,
                tokens(SKIN, Theme::dark()),
                chrome,
                Rc::new(NoTabs),
                None,
                window,
                cx,
            );
            shell.set_sessions_source(Rc::new(Counting::default()), window, cx);
            shell.set_data_source(shell_data);
            shell
        });
        cx.update(|_, app| install_chrome(app, SKIN, &actions).expect("chrome installs"));
        flush(cx);
        (shell, cx)
    }

    fn old_database() -> PathBuf {
        PathBuf::from("/home/casey/.local/share/netstacks/netstacks.db")
    }

    #[gpui::test]
    fn the_offer_on_a_first_start_opens_on_not_now_and_declining_is_remembered(
        cx: &mut TestAppContext,
    ) {
        let data = Rc::new(FakeDataSource::new("/data/store.db"));
        data.netstacks_first_run(Some(old_database()));
        let (shell, cx) = netstacks_shell(&data, cx);
        shell.update_in(cx, |shell, window, cx| {
            shell.offer_netstacks_import(window, cx);
        });
        flush(cx);
        let offer = shell
            .read_with(cx, |shell, _| shell.netstacks_offer_dialog())
            .expect("the first-start sheet opens");
        assert_eq!(
            offer.read_with(cx, |offer, _| offer.path().to_owned()),
            old_database()
        );
        let modal = offer.read_with(cx, |offer, _| offer.modal());
        let focus = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
        cx.update(|window, _| assert!(focus.is_focused(window), "opens on Not Now"));
        press("escape", cx);
        assert!(
            shell
                .read_with(cx, |shell, _| shell.netstacks_offer_dialog())
                .is_none()
        );
        assert!(data.calls().contains(&DataCall::DeclineNetStacksOffer));
        assert!(
            !data
                .calls()
                .iter()
                .any(|call| matches!(call, DataCall::PreviewNetStacks(_)))
        );
    }

    #[gpui::test]
    fn import_on_the_offer_opens_the_import_dialog_on_the_found_database(cx: &mut TestAppContext) {
        let data = Rc::new(FakeDataSource::new("/data/store.db"));
        let (shell, cx) = netstacks_shell(&data, cx);
        shell.update_in(cx, |shell, window, cx| {
            shell.show_netstacks_offer(old_database(), window, cx);
        });
        flush(cx);
        let offer = shell
            .read_with(cx, |shell, _| shell.netstacks_offer_dialog())
            .expect("the sheet");
        let modal = offer.read_with(cx, |offer, _| offer.modal());
        modal.update_in(cx, Modal::confirm);
        flush(cx);
        assert!(
            shell
                .read_with(cx, |shell, _| shell.netstacks_import_dialog())
                .is_some(),
            "Import… opens the dialog"
        );
        assert!(!data.calls().contains(&DataCall::DeclineNetStacksOffer));
    }

    #[gpui::test]
    fn the_command_opens_the_dialog_on_the_database_the_backend_finds(cx: &mut TestAppContext) {
        let data = Rc::new(FakeDataSource::new("/data/store.db"));
        data.netstacks_database(Some(old_database()));
        let (shell, cx) = netstacks_shell(&data, cx);
        shell.update_in(cx, |shell, window, cx| {
            shell.perform(nsn_ui::skin::ChromeAction::ImportNetStacks, window, cx);
        });
        flush(cx);
        assert!(
            shell
                .read_with(cx, |shell, _| shell.netstacks_import_dialog())
                .is_some()
        );
        assert!(data.calls().contains(&DataCall::FindNetStacksDatabase));
    }
}
