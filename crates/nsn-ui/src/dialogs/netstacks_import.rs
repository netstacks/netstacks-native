//! Import from `NetStacks` Terminal… (`docs/11` M2-T17): the old application's
//! master password, a preview of what the old database holds, then what was
//! created.
//!
//! The old password is typed here and goes to the backend as a `Secret`; the
//! decrypted values never come back (`docs/03` §2.6). The field is cleared when
//! the dialog closes. The sheet that offers the import on a first start is
//! [`NetStacksOfferDialog`].

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_backend::{NetStacksPreview, NetStacksReport};
use nsn_core::Secret;

use super::DialogEvent;
use super::form::FormState;
use super::import_results::counted;
use super::vault::VaultDialogKind;
use crate::data_source::DataSource;
use crate::sessions_source::{FailureKind, SourceFailure};
use crate::tokens::Theme;
use crate::widgets::{
    Code, Control, Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent, Tone,
};

/// The label of the password field, which a refusal names.
const PASSWORD: &str = "Master password of NetStacks Terminal";
/// The tallest the lists of lines grow before they scroll, in logical pixels.
const LINES_HEIGHT: f32 = 160.;

/// Where the dialog is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetStacksStep {
    /// Asking for the old master password; checking it reads the database.
    Password,
    /// Showing what the database holds.
    Preview,
    /// Creating it.
    Importing,
    /// Showing what was created and what was left out.
    Finished,
}

struct State {
    step: NetStacksStep,
    form: FormState,
    preview: Option<NetStacksPreview>,
    report: Option<NetStacksReport>,
}

/// The modal behind Import from `NetStacks` Terminal….
pub struct NetStacksImportDialog {
    modal: Entity<Modal>,
    password: Entity<TextField>,
    path: PathBuf,
    state: Rc<RefCell<State>>,
    data: Rc<dyn DataSource>,
    _subscriptions: Vec<Subscription>,
}

impl NetStacksImportDialog {
    /// A dialog over the old database at `path`, importing through `data`.
    pub fn new(
        path: PathBuf,
        data: Rc<dyn DataSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = Rc::new(RefCell::new(State {
            step: NetStacksStep::Password,
            form: FormState::default(),
            preview: None,
            report: None,
        }));
        let password = cx.new(|field_cx| {
            TextField::new("netstacks-old-password", PASSWORD, "", theme, field_cx)
                .with_masked(true)
        });
        let body = (Rc::clone(&state), password.clone(), path.clone());
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "netstacks-import",
                "Import from NetStacks Terminal",
                "Cancel",
                "Continue",
                move |_window, _cx| {
                    let (state, password, path) = &body;
                    body_form(&state.borrow(), password, path)
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description(
                "Brings sessions, credentials and settings from the old application. Its files are only read.",
            )
            .with_confirm_keeps_open()
            .with_focusable(password.read(modal_cx).focus_handle(modal_cx))
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &modal,
                window,
                |this, _modal, event: &ModalEvent, window, cx| {
                    this.on_modal_event(*event, window, cx);
                },
            ),
            cx.subscribe_in(
                &password,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => this.submit(window, cx),
                    TextFieldEvent::Changed => this.edited(cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ),
        ];
        Self {
            modal,
            password,
            path,
            state,
            data,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog on the password field. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the owner's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The old master password field.
    #[must_use]
    pub fn password_field(&self) -> Entity<TextField> {
        self.password.clone()
    }

    /// Which step the dialog is in.
    #[must_use]
    pub fn step(&self) -> NetStacksStep {
        self.state.borrow().step
    }

    /// What the old database holds, once the password opened it.
    #[must_use]
    pub fn preview(&self) -> Option<NetStacksPreview> {
        self.state.borrow().preview.clone()
    }

    /// What the import created, once it ran.
    #[must_use]
    pub fn report(&self) -> Option<NetStacksReport> {
        self.state.borrow().report.clone()
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.state.borrow().form.error.clone()
    }

    fn edited(&self, cx: &mut Context<Self>) {
        if self.state.borrow_mut().form.clear_error() {
            self.password
                .update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            self.redraw(cx);
        }
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                self.password.update(cx, TextField::clear);
                cx.emit(self.ending());
            }
        }
    }

    fn ending(&self) -> DialogEvent {
        match &self.state.borrow().report {
            Some(report) if report.total() > 0 => DialogEvent::Answered {
                note: Some(format!(
                    "Imported {} from NetStacks Terminal",
                    counted(report.total(), "item")
                )),
            },
            _ => DialogEvent::Cancelled,
        }
    }

    /// Do what the current step's confirm button does: read the database with
    /// the password, or import.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step() {
            NetStacksStep::Password => self.read(window, cx),
            NetStacksStep::Preview => self.import(window, cx),
            NetStacksStep::Importing | NetStacksStep::Finished => {}
        }
    }

    fn typed(&self, cx: &Context<Self>) -> Secret<String> {
        Secret::new(self.password.read(cx).text().to_owned())
    }

    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.borrow().form.busy {
            return;
        }
        if self.password.read(cx).text().is_empty() {
            self.refuse_password("Enter the master password of NetStacks Terminal.", cx);
            return;
        }
        self.begin(cx);
        let reply = self.data.preview_netstacks(&self.path, self.typed(cx));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |dialog, window, dialog_cx| {
                dialog.read_answered(outcome, window, dialog_cx);
            });
        })
        .detach();
    }

    fn begin(&self, cx: &mut Context<Self>) {
        {
            let mut state = self.state.borrow_mut();
            state.form.clear_error();
            state.form.busy = true;
        }
        self.modal
            .update(cx, |modal, modal_cx| modal.set_busy(true, modal_cx));
        self.redraw(cx);
    }

    fn end_busy(&self, cx: &mut Context<Self>) {
        self.state.borrow_mut().form.busy = false;
        self.modal
            .update(cx, |modal, modal_cx| modal.set_busy(false, modal_cx));
    }

    fn refuse_password(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.state.borrow_mut().form.refuse_field(PASSWORD, text);
        self.password
            .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
        self.redraw(cx);
    }

    fn read_answered(
        &mut self,
        outcome: Result<
            Result<NetStacksPreview, SourceFailure>,
            tokio::sync::oneshot::error::RecvError,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_busy(cx);
        match outcome {
            Ok(Ok(preview)) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.step = NetStacksStep::Preview;
                    state.preview = Some(preview);
                }
                self.modal.update(cx, |modal, modal_cx| {
                    modal.set_focusables([], modal_cx);
                    modal.set_buttons("Cancel", Some("Import".into()), modal_cx);
                    modal.refocus(window, modal_cx);
                });
                self.redraw(cx);
            }
            Ok(Err(failure)) => {
                if failure.kind == FailureKind::OldPasswordWrong {
                    self.refuse_password(failure.text, cx);
                    let focus = self.password.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                } else {
                    self.state.borrow_mut().form.refuse(failure.text);
                    self.redraw(cx);
                }
            }
            Err(_) => {
                self.state
                    .borrow_mut()
                    .form
                    .refuse("The old database did not answer.");
                self.redraw(cx);
            }
        }
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.borrow().form.busy {
            return;
        }
        self.state.borrow_mut().step = NetStacksStep::Importing;
        self.begin(cx);
        let reply = self.data.import_netstacks(&self.path, self.typed(cx));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |dialog, window, dialog_cx| {
                dialog.import_answered(outcome, window, dialog_cx);
            });
        })
        .detach();
    }

    fn import_answered(
        &mut self,
        outcome: Result<
            Result<NetStacksReport, SourceFailure>,
            tokio::sync::oneshot::error::RecvError,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_busy(cx);
        match outcome {
            Ok(Ok(report)) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.step = NetStacksStep::Finished;
                    state.report = Some(report);
                }
                self.modal.update(cx, |modal, modal_cx| {
                    modal.set_buttons("Close", None, modal_cx);
                    modal.refocus(window, modal_cx);
                });
            }
            Ok(Err(failure)) => {
                self.state.borrow_mut().step = NetStacksStep::Preview;
                let (kind, text) = match failure.kind {
                    FailureKind::VaultLocked => (
                        Some(VaultDialogKind::Unlock),
                        "The vault is locked. Unlock it to keep the old secrets.".to_owned(),
                    ),
                    FailureKind::VaultMissing => (
                        Some(VaultDialogKind::Create),
                        "There is no vault yet. Create one to keep the old secrets.".to_owned(),
                    ),
                    FailureKind::OldPasswordWrong | FailureKind::Other => (None, failure.text),
                };
                self.state.borrow_mut().form.refuse(text);
                if let Some(kind) = kind {
                    cx.emit(DialogEvent::NeedsVault(kind));
                }
            }
            Err(_) => {
                let mut state = self.state.borrow_mut();
                state.step = NetStacksStep::Preview;
                state.form.refuse("The import did not answer.");
            }
        }
        self.redraw(cx);
    }

    /// The vault modal ended: bring this dialog back. When the vault is now
    /// open the import is tried again.
    pub fn resume(&mut self, vault_opened: bool, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.modal.read(cx).initial_focus_handle();
        window.focus(&focus, cx);
        if vault_opened && self.step() == NetStacksStep::Preview {
            self.import(window, cx);
        }
    }
}

fn body_form(state: &State, password: &Entity<TextField>, path: &std::path::Path) -> Form {
    let form = Form::new()
        .error(state.form.form_error())
        .value("Database", path.display().to_string());
    match (state.step, &state.preview, &state.report) {
        (NetStacksStep::Finished, _, Some(report)) => results(form, report),
        (NetStacksStep::Preview | NetStacksStep::Importing, Some(preview), _) => {
            let form = previewed(form, preview);
            if state.step == NetStacksStep::Importing {
                form.status(
                    "netstacks-import-busy",
                    Tone::Muted,
                    "Importing\u{2026} the secrets are moved into the vault.",
                )
            } else {
                form
            }
        }
        _ => {
            let form = form
                .text("Secrets are decrypted with the old master password and saved in the vault of this application. The old password is not kept.")
                .field(
                    Field::new(PASSWORD, password.clone()).error(state.form.field_error(PASSWORD)),
                );
            if state.form.busy {
                form.status(
                    "netstacks-read-busy",
                    Tone::Muted,
                    "Checking the password\u{2026} deriving the key takes a few seconds.",
                )
            } else {
                form
            }
        }
    }
}

fn previewed(form: Form, preview: &NetStacksPreview) -> Form {
    let mut rows = Form::new();
    for (item, count) in &preview.found {
        rows = rows.value(item.label(), count.to_string());
    }
    let form = form.section(Some("Will be imported"), rows);
    let form = if preview.existing > 0 {
        form.toned(
            Tone::Muted,
            format!(
                "{} here already and will be skipped.",
                counted(preview.existing, "item")
            ),
        )
    } else {
        form
    };
    not_imported(form, &preview.not_imported)
}

fn results(form: Form, report: &NetStacksReport) -> Form {
    let mut rows = Form::new();
    for (item, count) in &report.created {
        rows = rows.value(item.label(), count.to_string());
    }
    let form = form
        .section(Some("Created"), rows)
        .value("Skipped, already here", report.skipped.to_string());
    let form = not_imported(form, &report.not_imported);
    if report.warnings.is_empty() {
        return form.toned(Tone::Muted, "Nothing was changed on the way.");
    }
    form.section(
        Some(counted(report.warnings.len(), "warning")),
        Form::new().code(
            None::<&str>,
            Code::new(
                "netstacks-warnings",
                "Import warnings",
                report.warnings.join("\n"),
            )
            .max_height(LINES_HEIGHT),
        ),
    )
}

fn not_imported(form: Form, lines: &[String]) -> Form {
    if lines.is_empty() {
        return form;
    }
    form.section(
        Some("Not imported"),
        Form::new().code(
            None::<&str>,
            Code::new("netstacks-not-imported", "Not imported", lines.join("\n"))
                .max_height(LINES_HEIGHT),
        ),
    )
}

impl EventEmitter<DialogEvent> for NetStacksImportDialog {}

impl Render for NetStacksImportDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

/// The sheet that offers the import on a first start: **Import…** or **Not Now**.
/// It opens on Not Now, as an alert does (`docs/06` §6).
pub struct NetStacksOfferDialog {
    modal: Entity<Modal>,
    path: PathBuf,
    _subscription: Subscription,
}

impl NetStacksOfferDialog {
    /// The offer for the old database at `path`.
    pub fn new(path: PathBuf, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shown = path.display().to_string();
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "netstacks-offer",
                "Bring your sessions from NetStacks Terminal?",
                "Not Now",
                "Import\u{2026}",
                move |_window, _cx| {
                    Form::new()
                        .text("NetStacks Terminal data was found on this computer. Its sessions, credentials and settings can be brought here. You can do this later from Tools.")
                        .field(Field::new("Database", Control::Short(shown.clone().into())))
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            |_this, _modal, event: &ModalEvent, _window, cx| {
                cx.emit(match event {
                    ModalEvent::Confirmed => DialogEvent::Answered { note: None },
                    ModalEvent::Dismissed | ModalEvent::Closed => DialogEvent::Cancelled,
                });
            },
        );
        Self {
            modal,
            path,
            _subscription: subscription,
        }
    }

    /// Show the sheet with **Not Now** focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the owner's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The old database the offer is about.
    #[must_use]
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl EventEmitter<DialogEvent> for NetStacksOfferDialog {}

impl Render for NetStacksOfferDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
