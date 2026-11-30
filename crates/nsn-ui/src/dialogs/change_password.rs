//! The Change master password modal (Settings > Security, `docs/03` §2.4).

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_backend::{VaultFailure, VaultFailureKind};
use nsn_core::{Secret, UserFacing};

use super::DialogEvent;
use crate::tokens::Theme;
use crate::vault_source::VaultSource;
use crate::widgets::{Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent, Tone};

const CURRENT: &str = "Current master password";
const NEW: &str = "New master password";
const REPEAT: &str = "Repeat the new password";

/// What the body shows besides the fields.
#[derive(Default)]
struct State {
    busy: bool,
    error: Option<String>,
    /// The label of the field the error is about; none for the whole form.
    error_field: Option<&'static str>,
}

impl State {
    fn error_for(&self, field: Option<&str>) -> Option<String> {
        self.error.clone().filter(|_| self.error_field == field)
    }
}

/// The modal that replaces the master password.
///
/// A form of three masked fields: the current password, the new one and the
/// new one again. **Change password** stays in the modal until the vault
/// accepts; a wrong current password, a weak new one or a cooldown is shown in
/// the body. While the key is re-wrapped the modal is busy. The fields are
/// overwritten when it closes.
pub struct ChangePasswordDialog {
    modal: Entity<Modal>,
    current: Entity<TextField>,
    new: Entity<TextField>,
    repeat: Entity<TextField>,
    form: Rc<RefCell<State>>,
    source: Rc<dyn VaultSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl ChangePasswordDialog {
    /// Build the dialog over `source`.
    pub fn new(
        source: Rc<dyn VaultSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form = Rc::new(RefCell::new(State::default()));
        let masked = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            cx.new(|field_cx| TextField::new(id, label, "", theme, field_cx).with_masked(true))
        };
        let current = masked("vault-current", CURRENT, cx);
        let new = masked("vault-new", NEW, cx);
        let repeat = masked("vault-repeat", REPEAT, cx);
        let (body_form, fields) = (
            Rc::clone(&form),
            [current.clone(), new.clone(), repeat.clone()],
        );
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::form(
                "change-password",
                "Change master password",
                "Cancel",
                "Change password",
                move |_window, _cx| body(&body_form.borrow(), &fields),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("Only the master password changes; saved secrets stay as they are")
            .with_confirm_keeps_open();
            for field in [&current, &new, &repeat] {
                modal = modal.with_focusable(field.read(modal_cx).focus_handle(modal_cx));
            }
            modal
        });
        let mut subscriptions = vec![cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        )];
        for field in [&current, &new, &repeat] {
            subscriptions.push(cx.subscribe_in(
                field,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => this.submit(window, cx),
                    TextFieldEvent::Changed => this.edited(cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        Self {
            modal,
            current,
            new,
            repeat,
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog on its first field. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the owner's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The current, new and repeat fields, in that order, for tests.
    #[must_use]
    pub fn fields(&self) -> [Entity<TextField>; 3] {
        [self.current.clone(), self.new.clone(), self.repeat.clone()]
    }

    /// The refusal the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let typed = [&self.current, &self.new, &self.repeat]
            .iter()
            .any(|field| !field.read(cx).text().is_empty());
        if typed && self.form.borrow().error.is_some() {
            {
                let mut form = self.form.borrow_mut();
                form.error = None;
                form.error_field = None;
            }
            for field in [&self.current, &self.new, &self.repeat] {
                field.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
            self.redraw(cx);
        }
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                for field in [&self.current, &self.new, &self.repeat] {
                    field.update(cx, TextField::clear);
                }
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }

    fn refuse(&mut self, field: Option<&'static str>, text: String, cx: &mut Context<Self>) {
        {
            let mut form = self.form.borrow_mut();
            form.busy = false;
            form.error = Some(text);
            form.error_field = field;
        }
        let target = match field {
            Some(NEW) => Some(&self.new),
            Some(REPEAT) => Some(&self.repeat),
            Some(_) => Some(&self.current),
            None => None,
        };
        if let Some(target) = target {
            target.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
        }
        self.modal
            .update(cx, |modal, modal_cx| modal.set_busy(false, modal_cx));
        self.redraw(cx);
    }

    /// Check the fields and start the change on the runtime.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let current = self.current.read(cx).text().to_owned();
        let new = self.new.read(cx).text().to_owned();
        if current.is_empty() {
            self.refuse(
                Some(CURRENT),
                "Enter the current master password.".to_owned(),
                cx,
            );
            return;
        }
        if self.repeat.read(cx).text() != new {
            self.refuse(
                Some(REPEAT),
                "The two new passwords do not match.".to_owned(),
                cx,
            );
            return;
        }
        {
            let mut form = self.form.borrow_mut();
            form.busy = true;
            form.error = None;
            form.error_field = None;
        }
        self.modal
            .update(cx, |modal, modal_cx| modal.set_busy(true, modal_cx));
        let reply = self
            .source
            .change_password(Secret::new(current), Secret::new(new));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(Ok(())) => this.finished(window, cx),
                Ok(Err(failure)) => this.refused(&failure, cx),
                Err(_) => this.refuse(None, "The vault did not answer.".to_owned(), cx),
            });
        })
        .detach();
        self.redraw(cx);
    }

    fn finished(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.borrow_mut().busy = false;
        self.outcome = Some(DialogEvent::Answered {
            note: Some("Master password changed".to_owned()),
        });
        self.modal.update(cx, |modal, modal_cx| {
            modal.set_busy(false, modal_cx);
            modal.close(window, modal_cx);
        });
    }

    fn refused(&mut self, failure: &VaultFailure, cx: &mut Context<Self>) {
        let field = match failure.kind {
            VaultFailureKind::PasswordWrong => Some(CURRENT),
            VaultFailureKind::PasswordWeak(_) => Some(NEW),
            _ => None,
        };
        self.refuse(field, failure.detail(), cx);
    }
}

impl EventEmitter<DialogEvent> for ChangePasswordDialog {}

impl Render for ChangePasswordDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

fn body(state: &State, fields: &[Entity<TextField>; 3]) -> Form {
    let [current, new, repeat] = fields;
    let mut form = Form::new()
        .error(state.error_for(None))
        .text(
            "The new master password needs at least 12 characters. It cannot be recovered if you \
             forget it.",
        )
        .field(Field::new(CURRENT, current.clone()).error(state.error_for(Some(CURRENT))))
        .field(Field::new(NEW, new.clone()).error(state.error_for(Some(NEW))))
        .field(Field::new(REPEAT, repeat.clone()).error(state.error_for(Some(REPEAT))));
    if state.busy {
        form = form.status(
            "change-password-progress",
            Tone::Muted,
            "Changing the master password… deriving the key takes a few seconds.",
        );
    }
    form
}
