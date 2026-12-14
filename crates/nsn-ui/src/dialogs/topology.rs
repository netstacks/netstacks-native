//! The topology library's dialogs: New Topology, New Folder and the Delete
//! confirmations (`docs/12` M3-T10). One dialog, three jobs; the name form is
//! the Save Layout form, the confirmation is the Delete confirmation.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_topology::{LibraryListing, Topology, TopologyEntry, TopologyLocation};
use tokio::sync::oneshot;

use super::DialogEvent;
use super::form::{FormState, Saving, SharedForm, await_save, field};
use crate::sessions_source::{SourceFailure, SourceReply};
use crate::tokens::Theme;
use crate::topology_source::TopologySource;
use crate::widgets::{Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent};

/// The label of the name field, which a refusal names.
const NAME: &str = "Name";
/// How many names the delete confirmation lists before "and N more".
const LISTED: usize = 8;

/// What the dialog is for.
#[derive(Clone, Debug, PartialEq)]
pub enum TopologyJob {
    /// Make an empty topology in a folder (empty for the top).
    NewTopology {
        /// The library folder.
        folder: String,
    },
    /// Make a folder inside a folder (empty for the top).
    NewFolder {
        /// The library folder.
        parent: String,
    },
    /// Delete topologies and folders after showing what they hold.
    Delete(Vec<TopologyDelete>),
    /// Save an unsaved topology under a name, in a folder (empty for the top).
    Save {
        /// The strip id of the topology's tab.
        tab: u64,
        /// The library folder.
        folder: String,
        /// What to write, devices already placed.
        topology: Box<Topology>,
    },
    /// Ask before closing the tab of an unsaved topology.
    Discard {
        /// The strip id of the topology's tab.
        tab: u64,
        /// The topology's name.
        name: String,
    },
}

/// Which name form to build.
#[derive(Clone, Copy)]
enum NameKind {
    Topology,
    Folder,
    Save,
}

/// One thing a delete confirmation removes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopologyDelete {
    /// A topology file, by its library path.
    Topology {
        /// The library path with the extension.
        path: String,
        /// The name shown.
        name: String,
    },
    /// A folder with what it holds.
    Folder {
        /// The library path.
        path: String,
        /// The name shown.
        name: String,
        /// What the folder holds.
        holds: LibraryListing,
    },
}

impl TopologyDelete {
    fn name(&self) -> &str {
        match self {
            Self::Topology { name, .. } | Self::Folder { name, .. } => name,
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Topology { name, .. } => format!("Delete topology {name}?"),
            Self::Folder { name, .. } => format!("Delete folder {name}?"),
        }
    }

    /// What confirming does, in words, and for a folder what it holds.
    fn lines(&self) -> Vec<String> {
        match self {
            Self::Topology { .. } => vec![
                "The .drawio file is deleted from the topologies folder. This cannot be undone."
                    .to_owned(),
            ],
            Self::Folder { holds, .. } => {
                let mut lines = vec![if holds.topologies.is_empty() && holds.folders.is_empty() {
                    "The folder is empty and is removed.".to_owned()
                } else {
                    "The folder and everything in it are deleted. This cannot be undone. It holds:"
                        .to_owned()
                }];
                lines.extend(
                    holds
                        .topologies
                        .iter()
                        .map(|entry| entry.path.clone())
                        .chain(holds.folders.iter().map(|folder| format!("{folder}/")))
                        .take(LISTED),
                );
                let total = holds.topologies.len() + holds.folders.len();
                if total > LISTED {
                    lines.push(format!("and {} more", total - LISTED));
                }
                lines
            }
        }
    }

    fn done(&self) -> String {
        match self {
            Self::Topology { name, .. } => format!("Deleted topology {name}"),
            Self::Folder { name, .. } => format!("Deleted folder {name}"),
        }
    }
}

/// The modal of the topology library: a name form, or a delete confirmation
/// that opens on **Cancel**. It ends with [`DialogEvent::Answered`] once done.
pub struct TopologyDialog {
    modal: Entity<Modal>,
    name: Option<Entity<TextField>>,
    job: TopologyJob,
    form: SharedForm,
    source: Rc<dyn TopologySource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl TopologyDialog {
    /// Build the dialog for `job`.
    pub fn new(
        job: TopologyJob,
        source: Rc<dyn TopologySource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let mut subscriptions = Vec::new();
        let (modal, name) = match &job {
            TopologyJob::NewTopology { .. }
            | TopologyJob::NewFolder { .. }
            | TopologyJob::Save { .. } => {
                let kind = match &job {
                    TopologyJob::NewFolder { .. } => NameKind::Folder,
                    TopologyJob::Save { .. } => NameKind::Save,
                    _ => NameKind::Topology,
                };
                let (modal, name) = Self::name_form(kind, &form, theme, cx);
                if let TopologyJob::Save { topology, .. } = &job {
                    name.update(cx, |field, field_cx| {
                        field.set_text(&topology.name, field_cx);
                    });
                }
                subscriptions.push(cx.subscribe_in(
                    &name,
                    window,
                    |this, _field, event: &TextFieldEvent, window, cx| match event {
                        TextFieldEvent::Submit => this.confirm(window, cx),
                        TextFieldEvent::Changed => this.edited(cx),
                        TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                    },
                ));
                (modal, Some(name))
            }
            TopologyJob::Delete(items) => (Self::confirmation(items, &form, theme, cx), None),
            TopologyJob::Discard { name, .. } => (Self::discard(name, &form, theme, cx), None),
        };
        subscriptions.push(cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        ));
        Self {
            modal,
            name,
            job,
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// The modal that asks for the name of a topology, or of a folder.
    fn name_form(
        kind: NameKind,
        form: &SharedForm,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> (Entity<Modal>, Entity<TextField>) {
        let (title, id, placeholder, description, confirm) = match kind {
            NameKind::Folder => (
                "New topology folder",
                "new-topology-folder",
                "Sites",
                "The folder is made in the topologies folder",
                "Create",
            ),
            NameKind::Topology => (
                "New topology",
                "new-topology",
                "Core site",
                "It is saved as a .drawio file in the topologies folder",
                "Create",
            ),
            NameKind::Save => (
                "Save topology",
                "save-topology",
                "Core site",
                "It is saved as a .drawio file in the topologies folder",
                "Save",
            ),
        };
        let name = field(format!("{id}-name"), NAME, placeholder, theme, cx);
        let (body_form, body_name) = (Rc::clone(form), name.clone());
        let modal = cx.new(|modal_cx| {
            Modal::form(
                id,
                title,
                "Cancel",
                confirm,
                move |_window, _cx| {
                    let form = body_form.borrow();
                    Form::new()
                        .error(form.form_error())
                        .field(Field::new(NAME, body_name.clone()).error(form.field_error(NAME)))
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_description(description)
            .with_confirm_keeps_open()
            .with_focusable(name.read(modal_cx).focus_handle(modal_cx))
        });
        (modal, name)
    }

    /// The alert that says what a delete removes and opens on Cancel.
    fn confirmation(
        items: &[TopologyDelete],
        form: &SharedForm,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Entity<Modal> {
        let (title, lines) = match items {
            [only] => (only.title(), only.lines()),
            many => {
                let mut lines = vec![
                    "These are deleted from the topologies folder. This cannot be undone."
                        .to_owned(),
                ];
                lines.extend(many.iter().take(LISTED).map(|item| item.name().to_owned()));
                if many.len() > LISTED {
                    lines.push(format!("and {} more", many.len() - LISTED));
                }
                (format!("Delete {} items?", many.len()), lines)
            }
        };
        let body_form = Rc::clone(form);
        cx.new(|modal_cx| {
            Modal::alert(
                "delete-topology",
                title,
                "Cancel",
                "Delete",
                move |_window, _cx| {
                    let mut body = Form::new();
                    for line in &lines {
                        body = body.text(line.clone());
                    }
                    body.error(body_form.borrow().form_error())
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_danger()
            .with_confirm_keeps_open()
        })
    }

    /// The alert that asks before an unsaved topology is discarded; it opens on Cancel.
    fn discard(
        name: &str,
        form: &SharedForm,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Entity<Modal> {
        let line = format!(
            "{name} was made by discovery and has not been saved. Closing the tab discards it; nothing is kept on disk."
        );
        let body_form = Rc::clone(form);
        cx.new(|modal_cx| {
            Modal::alert(
                "discard-topology",
                "Discard changes?",
                "Keep",
                "Discard",
                move |_window, _cx| {
                    Form::new()
                        .text(line.clone())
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

    /// Show the dialog: a name form with the name field focused, a
    /// confirmation with **Cancel** focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The name field of a name form.
    #[must_use]
    pub fn name_field(&self) -> Option<Entity<TextField>> {
        self.name.clone()
    }

    /// What the dialog is for.
    #[must_use]
    pub const fn job(&self) -> &TopologyJob {
        &self.job
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the name and save, or delete.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        match self.job.clone() {
            TopologyJob::NewTopology { folder } => {
                let Some(name) = self.checked_name(cx) else {
                    return;
                };
                let note = format!("Created topology {name}");
                let reply = self.source.create(&folder, &name);
                await_save(self, reply, note, window, cx);
            }
            TopologyJob::NewFolder { parent } => {
                let Some(name) = self.checked_name(cx) else {
                    return;
                };
                let note = format!("Created folder {name}");
                let reply = self.source.create_folder(&parent, &name);
                await_save(self, reply, note, window, cx);
            }
            TopologyJob::Save {
                folder, topology, ..
            } => {
                let Some(name) = self.checked_name(cx) else {
                    return;
                };
                let note = format!("Saved topology {name}");
                let reply = self.save_new(&folder, &name, *topology, cx);
                await_save(self, reply, note, window, cx);
            }
            TopologyJob::Discard { name, .. } => {
                let (reply, answered) = oneshot::channel::<Result<(), SourceFailure>>();
                // The receiver is held below; nothing is written.
                let _ = reply.send(Ok(()));
                await_save(self, answered, format!("Discarded {name}"), window, cx);
            }
            TopologyJob::Delete(items) => self.delete(&items, window, cx),
        }
    }

    /// Make the file through the library, which refuses a name in use whatever its
    /// case, then write the topology into it. A file that was made and could not be
    /// filled is removed again, so a failed save leaves nothing behind.
    fn save_new(
        &self,
        folder: &str,
        name: &str,
        mut topology: Topology,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<Result<(), SourceFailure>> {
        name.clone_into(&mut topology.name);
        let created = self.source.create(folder, name);
        let source = Rc::clone(&self.source);
        let (sender, receiver) = oneshot::channel();
        cx.spawn(async move |_this, _cx| {
            let outcome = Self::fill_new(&source, created, topology).await;
            let _ = sender.send(outcome);
        })
        .detach();
        receiver
    }

    async fn fill_new(
        source: &Rc<dyn TopologySource>,
        created: SourceReply<TopologyEntry>,
        topology: Topology,
    ) -> Result<(), SourceFailure> {
        let entry = answer(created.await)?;
        let location = TopologyLocation::Library(entry.path.clone());
        let filled = async {
            let loaded = answer(source.read(location.clone()).await)?;
            answer(source.write(location, topology, Some(loaded.version)).await)
        }
        .await;
        if let Err(failure) = filled {
            let _ = source.delete(&entry.path).await;
            return Err(failure);
        }
        Ok(())
    }

    fn checked_name(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let field = self.name.clone()?;
        let name = field.read(cx).text().trim().to_owned();
        if name.is_empty() {
            field.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            self.form.borrow_mut().refuse_field(NAME, "Give it a name.");
            self.redraw(cx);
            return None;
        }
        Some(name)
    }

    fn delete(&mut self, items: &[TopologyDelete], window: &mut Window, cx: &mut Context<Self>) {
        let replies = items
            .iter()
            .map(|item| match item {
                TopologyDelete::Topology { path, .. } => self.source.delete(path),
                TopologyDelete::Folder { path, .. } => self.source.delete_folder(path),
            })
            .collect::<Vec<_>>();
        let note = match items {
            [only] => only.done(),
            many => format!("Deleted {} items", many.len()),
        };
        // One reply for the lot: it fails with the first failure, after every
        // delete has been tried.
        let (all, combined) = oneshot::channel::<Result<(), SourceFailure>>();
        cx.spawn(async move |_this, _cx| {
            let mut outcome = Ok(());
            for reply in replies {
                let result = match reply.await {
                    Ok(result) => result,
                    Err(_) => Err(SourceFailure::other("The topology library did not answer.")),
                };
                if outcome.is_ok() {
                    outcome = result;
                }
            }
            let _ = all.send(outcome);
        })
        .detach();
        await_save(self, combined, note, window, cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error()
            && let Some(name) = &self.name
        {
            name.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
        }
        self.redraw(cx);
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.confirm(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

impl Saving for TopologyDialog {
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

impl EventEmitter<DialogEvent> for TopologyDialog {}

impl Render for TopologyDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

/// A library answer as a result: a reply that never came is a failure.
fn answer<T>(
    reply: Result<Result<T, SourceFailure>, oneshot::error::RecvError>,
) -> Result<T, SourceFailure> {
    reply.unwrap_or_else(|_| Err(SourceFailure::other("The topology library did not answer.")))
}
