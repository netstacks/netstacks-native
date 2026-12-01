//! The Save as session modal: it asks for a session name, then saves the host
//! of a connection that was typed into Quick connect.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_core::ConnectTarget;

use super::DialogEvent;
use super::form::{FormState, Saving, SharedForm, await_save, field};
use crate::sessions_source::{SessionDraft, SessionsSource};
use crate::tokens::Theme;
use crate::widgets::{Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent};

/// The label of the name field, which a refusal names.
const NAME: &str = "Session name";

/// The modal that names a new saved session and saves it.
///
/// Quick connect's **Connect & Save…** hands it the connection too: the tab
/// opens once the session is saved ([`DialogEvent::Connect`]). From the Recent
/// section there is nothing to open, and it ends with [`DialogEvent::Answered`].
pub struct SaveSessionDialog {
    modal: Entity<Modal>,
    name: Entity<TextField>,
    draft: SessionDraft,
    then_connect: Option<(ConnectTarget, String)>,
    form: SharedForm,
    source: Rc<dyn SessionsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl SaveSessionDialog {
    /// Build the dialog. `draft` holds everything but the name, which starts as
    /// `suggested`; `then_connect` is what to open after the save.
    pub fn new(
        draft: SessionDraft,
        suggested: &str,
        then_connect: Option<(ConnectTarget, String)>,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let name = field("save-session-name", NAME, "My Server", theme, cx);
        name.update(cx, |field, field_cx| {
            field.set_text(suggested, field_cx);
            field.select_all(field_cx);
        });
        let (body_form, body_name) = (Rc::clone(&form), name.clone());
        let confirm = if then_connect.is_some() {
            "Save & Connect"
        } else {
            "Save"
        };
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "save-session",
                "Save as session",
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
            .with_description("The session keeps the host, port and authentication")
            .with_confirm_keeps_open()
            .with_focusable(name.read(modal_cx).focus_handle(modal_cx))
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
                &name,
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
            name,
            draft,
            then_connect,
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the name selected. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The name field.
    #[must_use]
    pub fn name_field(&self) -> Entity<TextField> {
        self.name.clone()
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the name and save.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            self.name
                .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            self.form
                .borrow_mut()
                .refuse_field(NAME, "Give the session a name.");
            self.redraw(cx);
            return;
        }
        let note = format!("Saved session {name}");
        let draft = SessionDraft {
            name,
            ..self.draft.clone()
        };
        let reply = self.source.save_session(None, draft);
        await_save(self, reply, note, window, cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error() {
            self.name
                .update(cx, |field, field_cx| field.set_invalid(false, field_cx));
        }
        self.redraw(cx);
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

impl Saving for SaveSessionDialog {
    fn form(&self) -> &SharedForm {
        &self.form
    }

    fn modal_entity(&self) -> &Entity<Modal> {
        &self.modal
    }

    fn set_outcome(&mut self, outcome: DialogEvent) {
        self.outcome = Some(match (outcome, &self.then_connect) {
            (DialogEvent::Answered { .. }, Some((target, title))) => DialogEvent::Connect {
                target: target.clone(),
                title: title.clone(),
            },
            (outcome, _) => outcome,
        });
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

impl EventEmitter<DialogEvent> for SaveSessionDialog {}

impl Render for SaveSessionDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
