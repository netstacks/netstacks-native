//! The Broadcast confirm: the alert that stands between a tab and everything
//! typed into it going to other tabs too (`docs/06` §6, `docs/11` M2-T12).

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, SharedString,
    Subscription, Window,
};

use super::DialogEvent;
use crate::tokens::Theme;
use crate::widgets::{Form, Modal, ModalEvent, ModalSize, Tone};

/// What the confirmation lists: the panes that will receive input and the tabs
/// that will not, each with the reason.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MultiSendPlan {
    /// The panes that turn multi-send on if the user confirms.
    pub enable: Vec<u64>,
    /// The names of every tab that will take part, those already on included.
    pub targets: Vec<String>,
    /// The tabs that cannot take part, each with why.
    pub excluded: Vec<(String, String)>,
}

/// The alert that asks before multi-send turns on.
///
/// It names every tab that will receive input and every tab left out, with the
/// reason. **Cancel** is focused and nothing is the default action, as in every
/// alert; **Enable Multi-Send** turns it on.
pub struct MultiSendDialog {
    modal: Entity<Modal>,
    plan: MultiSendPlan,
    _subscription: Subscription,
}

impl MultiSendDialog {
    /// Build the alert for `plan`. Open it with [`MultiSendDialog::open`].
    pub fn new(
        plan: MultiSendPlan,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let body_plan = plan.clone();
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "multi-send-confirm",
                "Enable Multi-Send?",
                "Cancel",
                "Enable Multi-Send",
                move |_window, _cx| body(&body_plan),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("What you type in a tab with multi-send on goes to every one of them")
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
            plan,
            _subscription: subscription,
        }
    }

    /// Show the alert with **Cancel** focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// What the alert lists.
    #[must_use]
    pub const fn plan(&self) -> &MultiSendPlan {
        &self.plan
    }
}

impl EventEmitter<DialogEvent> for MultiSendDialog {}

impl Render for MultiSendDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

fn body(plan: &MultiSendPlan) -> Form {
    let mut form = Form::new().help("Input typed in any of these tabs is sent to all of them:");
    for target in &plan.targets {
        form = form.text(SharedString::from(format!("\u{2022} {target}")));
    }
    if plan.excluded.is_empty() {
        return form;
    }
    form = form.help("Not included:");
    for (tab, reason) in &plan.excluded {
        form = form.toned(Tone::Muted, format!("\u{2022} {tab}: {reason}"));
    }
    form
}
