//! The Unpin confirmation: an alert modal that opens on Cancel.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, Subscription, Window, div,
    prelude::*, px,
};
use nsn_core::HostKeyRecord;

use super::DialogEvent;
use super::form::{FormState, Saving, SharedForm, await_save, error_line};
use crate::host_key_source::HostKeySource;
use crate::tokens::Theme;
use crate::widgets::{Modal, ModalEvent, ModalSize};

/// The alert modal that confirms unpinning a trusted host key.
///
/// It says what confirming does and opens on **Cancel**; Enter activates only
/// the focused button (`docs/06` §6).
pub struct UnpinDialog {
    modal: Entity<Modal>,
    key: HostKeyRecord,
    form: SharedForm,
    source: Rc<dyn HostKeySource>,
    outcome: Option<DialogEvent>,
    _subscription: Subscription,
}

impl UnpinDialog {
    /// Build the confirmation for `key`.
    pub fn new(
        key: HostKeyRecord,
        source: Rc<dyn HostKeySource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let body_form = Rc::clone(&form);
        let consequence = format!(
            "{} stops being trusted for {}:{}. The next connection asks about its host key again.",
            key.fingerprint_sha256, key.endpoint_host, key.endpoint_port
        );
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "unpin-confirm",
                format!(
                    "Unpin the host key of {}:{}?",
                    key.endpoint_host, key.endpoint_port
                ),
                "Cancel",
                "Unpin",
                move |_window, _cx| {
                    let gap = px(f32::from(theme.spacing.space_3));
                    div()
                        .flex()
                        .flex_col()
                        .gap(gap)
                        .pb(gap)
                        .child(consequence.clone())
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
            key,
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

    /// The key this confirmation unpins.
    #[must_use]
    pub const fn key(&self) -> &HostKeyRecord {
        &self.key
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
        let reply = self.source.unpin(&self.key);
        let note = format!(
            "Unpinned the host key of {}:{}",
            self.key.endpoint_host, self.key.endpoint_port
        );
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

impl Saving for UnpinDialog {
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

impl EventEmitter<DialogEvent> for UnpinDialog {}

impl Render for UnpinDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
