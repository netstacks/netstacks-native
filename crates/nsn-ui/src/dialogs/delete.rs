//! The Delete confirmation: an alert modal that opens on Cancel.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, Subscription, Window, div,
    prelude::*, px,
};

use super::DialogEvent;
use super::form::{FormState, Saving, SharedForm, await_save, error_line};
use crate::sessions_source::SessionsSource;
use crate::tokens::Theme;
use crate::widgets::{Modal, ModalEvent, ModalSize};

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
}

impl DeleteTarget {
    fn title(&self) -> String {
        match self {
            Self::Session { name, .. } => format!("Delete session {name}?"),
            Self::Folder { name, .. } => format!("Delete folder {name}?"),
            Self::Profile { name, .. } => format!("Delete credential profile {name}?"),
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
        }
    }

    fn done(&self) -> String {
        match self {
            Self::Session { name, .. } => format!("Deleted session {name}"),
            Self::Folder { name, .. } => format!("Deleted folder {name}"),
            Self::Profile { name, .. } => format!("Deleted credential profile {name}"),
        }
    }
}

/// The alert modal that confirms a delete.
///
/// It says what confirming does and opens on **Cancel**; Enter activates only
/// the focused button (`docs/06` §6).
pub struct DeleteDialog {
    modal: Entity<Modal>,
    target: DeleteTarget,
    form: SharedForm,
    source: Rc<dyn SessionsSource>,
    outcome: Option<DialogEvent>,
    _subscription: Subscription,
}

impl DeleteDialog {
    /// Build the confirmation for `target`.
    pub fn new(
        target: DeleteTarget,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let (body_form, consequence) = (Rc::clone(&form), target.consequence());
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "delete-confirm",
                target.title(),
                "Cancel",
                "Delete",
                move |_window, _cx| {
                    let gap = px(f32::from(theme.spacing.space_3));
                    div()
                        .flex()
                        .flex_col()
                        .gap(gap)
                        .pb(gap)
                        .child(consequence)
                        .children(error_line(theme, &body_form.borrow()))
                        .into_any_element()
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
            target,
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
    pub const fn target(&self) -> &DeleteTarget {
        &self.target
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
        let reply = match &self.target {
            DeleteTarget::Session { id, .. } => self.source.delete_session(id),
            DeleteTarget::Folder { id, .. } => self.source.delete_folder(id),
            DeleteTarget::Profile { id, .. } => self.source.delete_profile(id),
        };
        let note = self.target.done();
        await_save(self, reply, note, window, cx);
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
