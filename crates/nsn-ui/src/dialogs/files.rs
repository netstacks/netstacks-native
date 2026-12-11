//! The Files tab's modals (`docs/11` M2-T10): New Folder, the Delete alert
//! that counts what it removes, Replace or Skip for a transfer whose
//! destination exists, the alert for an edited copy whose remote file changed,
//! and the question a drop of files on a terminal asks before uploading.
//!
//! Each acts on its [`FilesView`] through a weak handle, so the shell only
//! opens it and reacts to its [`DialogEvent`] like any other dialog.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, WeakEntity, Window,
};
use nsn_backend::{ConflictAnswer, ConflictPrompt, TransferDirection};
use nsn_core::{TreeCount, remote_name};

use super::DialogEvent;
use super::form::{CheckRow, FormState, Saving, SharedForm, await_save, field};
use crate::tokens::Theme;
use crate::views::{FilesRequest, FilesView};
use crate::widgets::{Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent};

/// The New Folder field's label.
const NAME: &str = "Name";

/// What a [`FilesDialog`] asks.
#[derive(Clone, Debug)]
pub enum FilesQuestion {
    /// A view's own request.
    View(FilesRequest),
    /// Files dropped on a terminal: upload them to `folder` on `host`? The
    /// dialog acts on no view: its owner uploads when it is answered.
    UploadDrop {
        /// The host, as the question names it.
        host: String,
        /// The remote folder as the question names it.
        folder: String,
        /// The dropped files and folders.
        paths: Vec<PathBuf>,
    },
}

/// One of the Files tab's modals.
pub struct FilesDialog {
    modal: Entity<Modal>,
    question: FilesQuestion,
    view: WeakEntity<FilesView>,
    name: Option<Entity<TextField>>,
    all: Option<CheckRow>,
    answered: Rc<Cell<bool>>,
    form: SharedForm,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

/// "3 files and 2 folders".
#[must_use]
pub fn count_text(count: TreeCount) -> String {
    let files = match count.files {
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    };
    let folders = match count.folders {
        1 => "1 folder".to_owned(),
        n => format!("{n} folders"),
    };
    match (count.files, count.folders) {
        (_, 0) => files,
        (0, _) => folders,
        _ => format!("{files} and {folders}"),
    }
}

impl FilesDialog {
    /// Build the modal for `question`, acting on `view`. An
    /// [`FilesQuestion::UploadDrop`] acts on no view yet; its owner passes
    /// `WeakEntity::new_invalid()`.
    #[allow(clippy::too_many_lines)]
    pub fn new(
        question: FilesQuestion,
        view: WeakEntity<FilesView>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let mut name = None;
        let mut all = None;
        let modal = match &question {
            FilesQuestion::View(FilesRequest::NewFolder { parent }) => {
                let field = field("files-new-folder-name", NAME, "untitled folder", theme, cx);
                let (body_form, body_field) = (Rc::clone(&form), field.clone());
                let description = format!("A new folder inside {parent}");
                let modal = cx.new(|modal_cx| {
                    Modal::form(
                        "files-new-folder",
                        "New Folder",
                        "Cancel",
                        "Create",
                        move |_window, _cx| {
                            let form = body_form.borrow();
                            Form::new().error(form.form_error()).field(
                                Field::new(NAME, body_field.clone()).error(form.field_error(NAME)),
                            )
                        },
                        theme,
                        modal_cx,
                    )
                    .with_size(ModalSize::Small)
                    .with_description(description)
                    .with_confirm_keeps_open()
                    .with_focusable(field.read(modal_cx).focus_handle(modal_cx))
                });
                name = Some(field);
                modal
            }
            FilesQuestion::View(FilesRequest::Delete { paths, count }) => {
                let title = match paths.as_slice() {
                    [only] => format!("Delete {}?", remote_name(only)),
                    many => format!("Delete {} items?", many.len()),
                };
                let consequence = format!(
                    "{} will be removed from the server for good. This cannot be undone.",
                    count_text(*count)
                );
                let body_form = Rc::clone(&form);
                cx.new(|modal_cx| {
                    Modal::alert(
                        "files-delete",
                        title,
                        "Cancel",
                        "Delete",
                        move |_window, _cx| {
                            Form::new()
                                .text(consequence.clone())
                                .error(body_form.borrow().form_error())
                        },
                        theme,
                        modal_cx,
                    )
                    .with_size(ModalSize::Small)
                    .with_danger()
                    .with_confirm_keeps_open()
                })
            }
            FilesQuestion::View(FilesRequest::Conflict(prompt)) => {
                let check = CheckRow::new("files-conflict-all", "Apply to all", false, cx);
                let body_check = check.clone();
                let (what, place) = match prompt.direction {
                    TransferDirection::Upload => ("The server", "on the server"),
                    TransferDirection::Download => ("This computer", "on this computer"),
                };
                let text = format!(
                    "{what} already has {}. Replace it with the one being transferred, or skip it and leave the one {place} as it is.",
                    prompt.destination
                );
                let title = format!("Replace {}?", file_name(&prompt.destination));
                let modal = cx.new(|modal_cx| {
                    Modal::alert(
                        "files-conflict",
                        title,
                        "Skip",
                        "Replace",
                        move |_window, _cx| {
                            Form::new()
                                .text(text.clone())
                                .checkbox(body_check.checkbox())
                        },
                        theme,
                        modal_cx,
                    )
                    .with_size(ModalSize::Small)
                    .with_focusable(check.focus())
                });
                all = Some(check);
                modal
            }
            FilesQuestion::View(FilesRequest::EditChanged { remote }) => {
                let text = format!(
                    "{remote} changed on the server since you opened it. Uploading your copy replaces those changes."
                );
                cx.new(|modal_cx| {
                    Modal::alert(
                        "files-edit-changed",
                        format!("Upload {} anyway?", remote_name(remote)),
                        "Don't Upload",
                        "Upload",
                        move |_window, _cx| Form::new().text(text.clone()),
                        theme,
                        modal_cx,
                    )
                    .with_size(ModalSize::Small)
                })
            }
            FilesQuestion::UploadDrop {
                host,
                folder,
                paths,
            } => {
                let items = match paths.len() {
                    1 => "1 item".to_owned(),
                    n => format!("{n} items"),
                };
                let names = paths
                    .iter()
                    .take(6)
                    .filter_map(|path| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(", ");
                let text = format!("{names}. Existing files ask before they are replaced.");
                cx.new(|modal_cx| {
                    Modal::alert(
                        "files-upload-drop",
                        format!("Upload {items} to {host}:{folder}?"),
                        "Cancel",
                        "Upload",
                        move |_window, _cx| Form::new().text(text.clone()),
                        theme,
                        modal_cx,
                    )
                    .with_size(ModalSize::Small)
                })
            }
        };
        let mut subscriptions = vec![cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        )];
        if let Some(field) = &name {
            subscriptions.push(cx.subscribe_in(
                field,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => this.confirm(window, cx),
                    TextFieldEvent::Changed => this.edited(cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        Self {
            modal,
            question,
            view,
            name,
            all,
            answered: Rc::new(Cell::new(false)),
            form,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// What the dialog asks.
    #[must_use]
    pub const fn question(&self) -> &FilesQuestion {
        &self.question
    }

    /// The New Folder name field.
    #[must_use]
    pub fn name_field(&self) -> Option<Entity<TextField>> {
        self.name.clone()
    }

    /// Tick or clear **Apply to all** (a conflict's checkbox).
    pub fn set_apply_to_all(&self, on: bool) {
        if let Some(all) = self.all.as_ref().filter(|all| all.is_on() != on) {
            all.toggle();
        }
    }

    /// The failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        if self.form.borrow_mut().clear_error()
            && let Some(field) = &self.name
        {
            field.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
        }
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        self.redraw(cx);
    }

    /// Do what the confirm button says.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        match self.question.clone() {
            FilesQuestion::View(FilesRequest::NewFolder { parent }) => {
                let Some(field) = self.name.clone() else {
                    return;
                };
                let name = field.read(cx).text().trim().to_owned();
                let refusal = if name.is_empty() {
                    Some("Give the folder a name.")
                } else if name.contains('/') || name == "." || name == ".." {
                    Some("A folder name cannot contain / or be . or ..")
                } else {
                    None
                };
                if let Some(text) = refusal {
                    field.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
                    self.form.borrow_mut().refuse_field(NAME, text);
                    self.redraw(cx);
                    return;
                }
                let Ok(reply) = self
                    .view
                    .update(cx, |view, cx| view.create_folder(&parent, &name, cx))
                else {
                    return;
                };
                await_save(self, reply, format!("Created folder {name}"), window, cx);
            }
            FilesQuestion::View(FilesRequest::Delete { paths, count }) => {
                let Ok(reply) = self.view.update(cx, |view, cx| view.delete(paths, cx)) else {
                    return;
                };
                await_save(
                    self,
                    reply,
                    format!("Deleted {}", count_text(count)),
                    window,
                    cx,
                );
            }
            FilesQuestion::View(FilesRequest::Conflict(prompt)) => {
                self.answer_conflict(&prompt, ConflictAnswer::Replace, cx);
                self.close(window, cx);
            }
            FilesQuestion::View(FilesRequest::EditChanged { remote }) => {
                self.answered.set(true);
                let _ = self
                    .view
                    .update(cx, |view, cx| view.answer_edit_changed(&remote, true, cx));
                self.close(window, cx);
            }
            // The shell opens the session's Files tab and uploads once the
            // dialog reports the answer; no view exists before that.
            FilesQuestion::UploadDrop { .. } => self.close(window, cx),
        }
    }

    fn answer_conflict(
        &self,
        prompt: &ConflictPrompt,
        answer: ConflictAnswer,
        cx: &mut Context<Self>,
    ) {
        if self.answered.replace(true) {
            return;
        }
        let all = self.all.as_ref().is_some_and(CheckRow::is_on);
        let _ = self
            .view
            .update(cx, |view, cx| view.answer_conflict(prompt, answer, all, cx));
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.outcome = Some(DialogEvent::Answered { note: None });
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.confirm(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                // Dismissing a conflict is Skip; anything else is no change.
                if let FilesQuestion::View(FilesRequest::Conflict(prompt)) = self.question.clone() {
                    self.answer_conflict(&prompt, ConflictAnswer::Skip, cx);
                }
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

/// The last component of a remote or local path.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
}

impl Saving for FilesDialog {
    fn form(&self) -> &SharedForm {
        &self.form
    }

    fn modal_entity(&self) -> &Entity<Modal> {
        &self.modal
    }

    fn set_outcome(&mut self, outcome: DialogEvent) {
        self.outcome = Some(outcome);
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

impl EventEmitter<DialogEvent> for FilesDialog {}

impl Render for FilesDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
