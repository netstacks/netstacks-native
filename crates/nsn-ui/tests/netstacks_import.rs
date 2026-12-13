//! M2-T17: the Import from `NetStacks` Terminal dialog and the first-start
//! sheet, against the fake data source. The old database, its decryption and
//! the vault are the backend's and are tested there.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{Entity, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};
use nsn_backend::{ImportItem, NetStacksPreview, NetStacksReport, OLD_KEYBINDING_ACTIONS};
use nsn_ui::data_source::{DataCall, DataSource, FakeDataSource};
use nsn_ui::dialogs::{
    DialogEvent, NetStacksImportDialog, NetStacksOfferDialog, NetStacksStep, VaultDialogKind,
};
use nsn_ui::sessions_source::FailureKind;
use nsn_ui::skin::{ActionSet, ActionState, ChromeAction, menu_tree};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::Modal;

const SKIN: Skin = Skin::Gnome;
const PASSWORD: &str = "invented-old-password";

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

fn press_enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("Enter keystroke"),
    });
    flush(cx);
}

fn path() -> PathBuf {
    PathBuf::from("/home/casey/.local/share/netstacks/netstacks.db")
}

fn preview() -> NetStacksPreview {
    NetStacksPreview {
        path: path(),
        found: vec![
            (ImportItem::Sessions, 4),
            (ImportItem::CredentialProfiles, 2),
        ],
        existing: 1,
        not_imported: vec!["Session colours and icons are dropped".to_owned()],
    }
}

fn report() -> NetStacksReport {
    NetStacksReport {
        created: vec![
            (ImportItem::Sessions, 4),
            (ImportItem::CredentialProfiles, 2),
        ],
        skipped: 1,
        not_imported: vec!["Session colours and icons are dropped".to_owned()],
        warnings: vec!["Profile 'Lab': the key file id_lab was not found".to_owned()],
    }
}

struct Rig {
    dialog: Entity<NetStacksImportDialog>,
    modal: Entity<Modal>,
    data: Rc<FakeDataSource>,
    events: Rc<RefCell<Vec<DialogEvent>>>,
    _watching: gpui::Subscription,
}

fn rig(cx: &mut TestAppContext) -> (Rig, &mut VisualTestContext) {
    let data = Rc::new(FakeDataSource::new("/data/store.db"));
    data.netstacks_password(PASSWORD);
    data.netstacks_answers(preview(), report());
    let source: Rc<dyn DataSource> = data.clone();
    let (dialog, cx) = cx.add_window_view(move |window, cx| {
        NetStacksImportDialog::new(path(), source, tokens(SKIN, Theme::dark()), window, cx)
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

fn type_password(rig: &Rig, text: &str, cx: &mut VisualTestContext) {
    let field = rig
        .dialog
        .read_with(cx, |dialog, _| dialog.password_field());
    field.update(cx, |field, field_cx| field.set_text(text, field_cx));
}

fn step(rig: &Rig, cx: &mut VisualTestContext) -> NetStacksStep {
    rig.dialog.read_with(cx, |dialog, _| dialog.step())
}

fn buttons(rig: &Rig, cx: &mut VisualTestContext) -> (String, Option<String>) {
    let (dismiss, confirm) = rig.modal.read_with(cx, |modal, _| modal.button_labels());
    (dismiss.to_string(), confirm.map(|label| label.to_string()))
}

#[gpui::test]
fn the_dialog_opens_on_the_password_field_and_an_empty_password_is_refused(
    cx: &mut TestAppContext,
) {
    let (rig, cx) = rig(cx);
    let focus = rig
        .modal
        .read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(focus.is_focused(window)));
    assert_eq!(step(&rig, cx), NetStacksStep::Password);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(step(&rig, cx), NetStacksStep::Password);
    assert!(rig.dialog.read_with(cx, |d, _| d.error()).is_some());
    assert_eq!(
        rig.data.calls(),
        vec![],
        "nothing was asked of the old database"
    );
    type_password(&rig, "x", cx);
    assert!(
        rig.dialog.read_with(cx, |d, _| d.error()).is_none(),
        "typing clears the refusal"
    );
}

#[gpui::test]
fn a_wrong_old_password_is_refused_on_its_field_and_the_field_keeps_the_focus(
    cx: &mut TestAppContext,
) {
    let (rig, cx) = rig(cx);
    type_password(&rig, "not the password", cx);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(step(&rig, cx), NetStacksStep::Password);
    let error = rig
        .dialog
        .read_with(cx, |d, _| d.error())
        .expect("a refusal");
    assert!(error.contains("master password"), "{error}");
    assert!(!error.contains("not the password"));
    assert_eq!(rig.data.calls(), vec![DataCall::PreviewNetStacks(path())]);
    let focus = rig
        .modal
        .read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(focus.is_focused(window)));
    assert!(rig.modal.read_with(cx, |modal, _| modal.is_open()));
}

#[gpui::test]
fn the_right_password_shows_what_would_be_imported_and_nothing_is_written(cx: &mut TestAppContext) {
    let (rig, cx) = rig(cx);
    type_password(&rig, PASSWORD, cx);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(step(&rig, cx), NetStacksStep::Preview);
    assert_eq!(
        rig.dialog.read_with(cx, |d, _| d.preview()),
        Some(preview())
    );
    assert_eq!(
        buttons(&rig, cx),
        ("Cancel".to_owned(), Some("Import".to_owned()))
    );
    assert_eq!(rig.data.calls(), vec![DataCall::PreviewNetStacks(path())]);
}

#[gpui::test]
fn the_preview_opens_on_cancel_and_enter_there_never_imports(cx: &mut TestAppContext) {
    let (rig, cx) = rig(cx);
    type_password(&rig, PASSWORD, cx);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    let focus = rig
        .modal
        .read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(focus.is_focused(window), "focus is on Cancel"));
    press_enter(cx);
    assert!(!rig.modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(rig.data.calls(), vec![DataCall::PreviewNetStacks(path())]);
    assert_eq!(*rig.events.borrow(), vec![DialogEvent::Cancelled]);
}

#[gpui::test]
fn importing_shows_what_was_created_and_closing_answers_with_a_note(cx: &mut TestAppContext) {
    let (rig, cx) = rig(cx);
    type_password(&rig, PASSWORD, cx);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    let import = rig
        .modal
        .read_with(cx, |modal, _| modal.confirm_focus_handle())
        .expect("an Import button");
    cx.update(|window, app| window.focus(&import, app));
    flush(cx);
    press_enter(cx);
    assert_eq!(step(&rig, cx), NetStacksStep::Finished);
    assert_eq!(rig.dialog.read_with(cx, |d, _| d.report()), Some(report()));
    assert_eq!(buttons(&rig, cx), ("Close".to_owned(), None));
    assert_eq!(
        rig.data.calls(),
        vec![
            DataCall::PreviewNetStacks(path()),
            DataCall::ImportNetStacks(path())
        ]
    );
    rig.modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert_eq!(
        *rig.events.borrow(),
        vec![DialogEvent::Answered {
            note: Some("Imported 6 items from NetStacks Terminal".to_owned())
        }]
    );
    let field = rig
        .dialog
        .read_with(cx, |dialog, _| dialog.password_field());
    assert_eq!(
        field.read_with(cx, |field, _| field.text().to_owned()),
        "",
        "the old password is cleared when the dialog closes"
    );
}

#[gpui::test]
fn a_locked_vault_asks_the_owner_for_it_and_the_import_runs_again_when_it_opens(
    cx: &mut TestAppContext,
) {
    let (rig, cx) = rig(cx);
    rig.data.netstacks_vault_needed(FailureKind::VaultLocked);
    type_password(&rig, PASSWORD, cx);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(step(&rig, cx), NetStacksStep::Preview);
    assert_eq!(
        *rig.events.borrow(),
        vec![DialogEvent::NeedsVault(VaultDialogKind::Unlock)]
    );
    assert!(rig.dialog.read_with(cx, |d, _| d.error()).is_some());

    rig.dialog
        .update_in(cx, |dialog, window, cx| dialog.resume(true, window, cx));
    flush(cx);
    assert_eq!(step(&rig, cx), NetStacksStep::Finished);
    assert_eq!(rig.dialog.read_with(cx, |d, _| d.report()), Some(report()));
}

#[gpui::test]
fn a_missing_vault_asks_for_one_to_be_created(cx: &mut TestAppContext) {
    let (rig, cx) = rig(cx);
    rig.data.netstacks_vault_needed(FailureKind::VaultMissing);
    type_password(&rig, PASSWORD, cx);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    rig.modal.update_in(cx, Modal::confirm);
    flush(cx);
    assert_eq!(
        *rig.events.borrow(),
        vec![DialogEvent::NeedsVault(VaultDialogKind::Create)]
    );
    rig.dialog
        .update_in(cx, |dialog, window, cx| dialog.resume(false, window, cx));
    flush(cx);
    assert_eq!(
        step(&rig, cx),
        NetStacksStep::Preview,
        "a vault that stayed closed imports nothing"
    );
    assert_eq!(rig.data.calls().len(), 2);
}

#[gpui::test]
fn the_first_start_sheet_opens_on_not_now(cx: &mut TestAppContext) {
    let (dialog, cx) = cx.add_window_view(|window, cx| {
        NetStacksOfferDialog::new(path(), tokens(SKIN, Theme::dark()), window, cx)
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let _watching = cx.cx.update(|app| {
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
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.button_labels().0.to_string()),
        "Not Now"
    );
    assert_eq!(
        modal.read_with(cx, |modal, _| modal
            .button_labels()
            .1
            .map(|label| label.to_string())),
        Some("Import\u{2026}".to_owned())
    );
    let focus = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.update(|window, _| assert!(focus.is_focused(window)));
    press_enter(cx);
    assert_eq!(*events.borrow(), vec![DialogEvent::Cancelled]);
}

#[test]
fn the_file_and_tools_menus_list_the_import_only_when_it_is_served() {
    let skin = SKIN;
    let items = |actions: ActionSet| -> Vec<String> {
        let state = ActionState::new(actions, |_| true);
        menu_tree(&state, skin)
            .iter()
            .flat_map(|group| group.items.iter().map(|item| item.label.to_string()))
            .collect()
    };
    let without = items(
        ActionSet::local_shell(skin, false)
            .with_sessions()
            .with_data_files(),
    );
    assert!(
        !without
            .iter()
            .any(|label| label.contains("NetStacks Terminal"))
    );
    let with = items(
        ActionSet::local_shell(skin, false)
            .with_sessions()
            .with_data_files()
            .with_netstacks_import(),
    );
    assert!(
        with.iter()
            .any(|label| label == "Import from NetStacks Terminal\u{2026}"),
        "{with:?}"
    );
}

#[test]
fn every_old_shortcut_maps_to_a_rebindable_action_here() {
    let ids = ChromeAction::every()
        .into_iter()
        .filter(|action| action.rebindable())
        .filter_map(ChromeAction::id)
        .collect::<Vec<_>>();
    for (old, action) in OLD_KEYBINDING_ACTIONS {
        assert!(
            ids.contains(&action),
            "{old} maps to {action}, which is not a rebindable action"
        );
    }
}
