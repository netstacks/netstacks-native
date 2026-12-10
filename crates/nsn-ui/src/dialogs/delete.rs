//! The Delete confirmation: an alert modal that opens on Cancel.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, Subscription,
    Window,
};
use tokio::sync::oneshot;

use super::DialogEvent;
use super::form::{FormState, Saving, SharedForm, await_save};
use crate::sessions_source::{SessionsSource, SourceFailure};
use crate::tokens::Theme;
use crate::widgets::{Form, Modal, ModalEvent, ModalSize};

/// How many names the confirmation lists before "and N more".
const LISTED: usize = 8;

/// What a delete confirmation is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteTarget {
    /// A saved session.
    Session {
        /// Its identifier.
        id: String,
        /// Its name.
        name: String,
    },
    /// A folder; its sessions and subfolders move to the top level.
    Folder {
        /// Its identifier.
        id: String,
        /// Its name.
        name: String,
    },
    /// A credential profile and its vault record.
    Profile {
        /// Its identifier.
        id: String,
        /// Its name.
        name: String,
    },
    /// A dedicated SSH jump host.
    JumpHost {
        /// Its identifier.
        id: String,
        /// Its name.
        name: String,
    },
}

impl DeleteTarget {
    fn name(&self) -> &str {
        match self {
            Self::Session { name, .. }
            | Self::Folder { name, .. }
            | Self::Profile { name, .. }
            | Self::JumpHost { name, .. } => name,
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Session { name, .. } => format!("Delete session {name}?"),
            Self::Folder { name, .. } => format!("Delete folder {name}?"),
            Self::Profile { name, .. } => format!("Delete credential profile {name}?"),
            Self::JumpHost { name, .. } => format!("Delete jump host {name}?"),
        }
    }

    /// What confirming does, in words.
    fn consequence(&self) -> &'static str {
        match self {
            Self::Session { .. } => {
                "The saved session is removed from the sidebar. Tabs that are open stay open."
            }
            Self::Folder { .. } => {
                "The folder is removed. Its sessions and subfolders move to the top level; none of them is deleted."
            }
            Self::Profile { .. } => {
                "The profile and the password or key stored for it in the vault are removed. Sessions that used it fall back to the default authentication."
            }
            Self::JumpHost { .. } => {
                "The jump host is removed. If any session, profile or other jump host still uses it, the deletion will be refused."
            }
        }
    }

    fn done(&self) -> String {
        match self {
            Self::Session { name, .. } => format!("Deleted session {name}"),
            Self::Folder { name, .. } => format!("Deleted folder {name}"),
            Self::Profile { name, .. } => format!("Deleted credential profile {name}"),
            Self::JumpHost { name, .. } => format!("Deleted jump host {name}"),
        }
    }
}

/// The title of the confirmation for `targets`.
fn title(targets: &[DeleteTarget]) -> String {
    match targets {
        [only] => only.title(),
        many => format!("Delete {} items?", many.len()),
    }
}

/// The text of the body: what happens, and for several items which they are.
fn body_text(targets: &[DeleteTarget]) -> Vec<String> {
    match targets {
        [only] => vec![only.consequence().to_owned()],
        many => {
            let mut lines = vec![
                "These are removed. Folders give their sessions to the top level, deleted profiles lose their stored secret, and tabs that are open stay open."
                    .to_owned(),
            ];
            lines.extend(
                many.iter()
                    .take(LISTED)
                    .map(|target| target.name().to_owned()),
            );
            if many.len() > LISTED {
                lines.push(format!("and {} more", many.len() - LISTED));
            }
            lines
        }
    }
}

/// The alert modal that confirms a delete.
///
/// It says what confirming does and opens on **Cancel**; Enter activates only
/// the focused button (`docs/06` §6). With several targets it lists them.
pub struct DeleteDialog {
    modal: Entity<Modal>,
    targets: Vec<DeleteTarget>,
    form: SharedForm,
    source: Rc<dyn SessionsSource>,
    outcome: Option<DialogEvent>,
    _subscription: Subscription,
}

impl DeleteDialog {
    /// Build the confirmation for `targets`, which are not empty.
    pub fn new(
        targets: Vec<DeleteTarget>,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let (body_form, lines) = (Rc::clone(&form), body_text(&targets));
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "delete-confirm",
                title(&targets),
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
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        );
        Self {
            modal,
            targets,
            form,
            source,
            outcome: None,
            _subscription: subscription,
        }
    }

    /// Show the dialog with **Cancel** focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// What this confirmation deletes.
    #[must_use]
    pub fn targets(&self) -> &[DeleteTarget] {
        &self.targets
    }

    /// The failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let replies = self
            .targets
            .iter()
            .map(|target| match target {
                DeleteTarget::Session { id, .. } => self.source.delete_session(id),
                DeleteTarget::Folder { id, .. } => self.source.delete_folder(id),
                DeleteTarget::Profile { id, .. } => self.source.delete_profile(id),
                DeleteTarget::JumpHost { id, .. } => self.source.delete_jump_host(id),
            })
            .collect::<Vec<_>>();
        let note = match self.targets.as_slice() {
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
                    Err(_) => Err(SourceFailure::other("The catalogue did not answer.")),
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

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.confirm(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

impl Saving for DeleteDialog {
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

impl EventEmitter<DialogEvent> for DeleteDialog {}

impl Render for DeleteDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
