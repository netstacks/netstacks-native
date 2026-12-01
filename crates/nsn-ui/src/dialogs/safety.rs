//! The command warning and the Guard hold: the two alerts that stand between a
//! line and the device (`docs/06` §6).
//!
//! Both are alert modals. **Cancel** is focused and nothing is the default
//! action, so an Enter typed into the terminal a moment before the alert opened
//! cancels it, and an Enter pressed in it does nothing but activate the focused
//! button. Escape cancels. The danger button is the only way to go ahead.

use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, SharedString,
    Subscription, Task, WeakEntity, Window,
};
use nsn_backend::{GuardAnswer, GuardPrompt};
use nsn_term::safety::{Analysis, Level, Severity};
use tokio::sync::mpsc;

use super::DialogEvent;
use crate::tokens::Theme;
use crate::widgets::{Button, ButtonVariant, Code, Form, Modal, ModalEvent, ModalSize, Tone};

/// The alert that asks before a risky line is sent.
///
/// It shows the line and why it was flagged, offers commands that look before
/// they act, and ends one of three ways: **Cancel**, which the owner turns into
/// a Ctrl-U that clears the line; **Proceed Anyway** (or **Continue** for a
/// mere warning), which sends the Enter; or one of the alternatives, which the
/// owner types in place of the line, without Return.
pub struct CommandWarningDialog {
    modal: Entity<Modal>,
    alternatives: Vec<&'static str>,
    outcome: Option<DialogEvent>,
    _subscription: Subscription,
}

impl CommandWarningDialog {
    /// Build the alert for `analysis`. Open it with [`CommandWarningDialog::open`].
    pub fn new(
        analysis: &Analysis,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dangerous = analysis.level == Level::Dangerous;
        let alternatives = analysis.alternatives.clone();
        let focuses = alternatives
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect::<Vec<_>>();
        let this = cx.weak_entity();
        let body_analysis = analysis.clone();
        let body_focuses = focuses.clone();
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::alert(
                "command-warning",
                if dangerous {
                    "Dangerous Command"
                } else {
                    "Command Warning"
                },
                "Cancel",
                if dangerous {
                    "Proceed Anyway"
                } else {
                    "Continue"
                },
                move |_window, _cx| warning_body(&body_analysis, &body_focuses, &this, theme),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("This line may be risky; check it before it is sent");
            if dangerous {
                modal = modal.with_danger();
            }
            for focus in focuses {
                modal = modal.with_action(focus);
            }
            modal
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, _window, cx| this.on_modal_event(*event, cx),
        );
        Self {
            modal,
            alternatives,
            outcome: None,
            _subscription: subscription,
        }
    }

    /// Show the alert with **Cancel** focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// Close the alert as a cancel, for example because its tab closed.
    pub fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The commands offered instead.
    #[must_use]
    pub fn alternatives(&self) -> &[&'static str] {
        &self.alternatives
    }

    /// Choose the alternative at `index`: the alert closes and the owner types it.
    pub fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(alternative) = self.alternatives.get(index) {
            self.outcome = Some(DialogEvent::Alternative((*alternative).to_owned()));
            self.cancel(window, cx);
        }
    }

    fn on_modal_event(&mut self, event: ModalEvent, cx: &mut Context<Self>) {
        cx.emit(match event {
            ModalEvent::Confirmed => DialogEvent::Answered { note: None },
            ModalEvent::Dismissed => DialogEvent::Cancelled,
            ModalEvent::Closed => self.outcome.take().unwrap_or(DialogEvent::Cancelled),
        });
    }
}

impl EventEmitter<DialogEvent> for CommandWarningDialog {}

impl Render for CommandWarningDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

fn warning_body(
    analysis: &Analysis,
    focuses: &[FocusHandle],
    dialog: &WeakEntity<CommandWarningDialog>,
    theme: Theme,
) -> Form {
    let tone = if analysis.level == Level::Dangerous {
        Tone::Danger
    } else {
        Tone::Warning
    };
    let mut body = Form::new().code(
        None::<SharedString>,
        Code::new(
            "command-warning-line",
            "The line to be sent",
            analysis.command.clone(),
        )
        .tone(tone),
    );
    for reason in &analysis.reasons {
        let tone = match reason.severity {
            Severity::High => Tone::Danger,
            Severity::Medium => Tone::Warning,
            Severity::Low => Tone::Muted,
        };
        body = body.toned(tone, format!("\u{2022} {}", reason.message));
    }
    if analysis.alternatives.is_empty() {
        return body;
    }
    body = body.help("Consider instead:");
    for (index, (alternative, focus)) in analysis.alternatives.iter().zip(focuses).enumerate() {
        let dialog = dialog.clone();
        body = body.custom(
            Button::new(("command-warning-alternative", index), *alternative, theme)
                .variant(ButtonVariant::Secondary)
                .focus(focus)
                .on_click(move |_event, window, cx| {
                    let _ = dialog.update(cx, |dialog, dialog_cx| {
                        dialog.choose(index, window, dialog_cx);
                    });
                }),
        );
    }
    body
}

/// The alert that shows a line Session Guard held.
///
/// It names the command, why it was held, the objects it acts on and, for a
/// pasted block, how many lines were held with it. **Cancel** answers Cancel
/// and **Send anyway** (danger) answers Proceed on the hold's own channel. When
/// nobody answers the session task cancels the hold after 60 seconds, which
/// closes its channel, and the alert closes with it.
pub struct GuardHoldDialog {
    modal: Entity<Modal>,
    respond: mpsc::Sender<GuardAnswer>,
    outcome: Option<DialogEvent>,
    _subscription: Subscription,
    _expiry: Task<()>,
}

impl GuardHoldDialog {
    /// Build the alert for `prompt`. Open it with [`GuardHoldDialog::open`].
    pub fn new(
        prompt: &GuardPrompt,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let held = Rc::new(prompt.clone());
        let body = Rc::clone(&held);
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "guard-hold",
                "Session Guard: this will sever your session",
                "Cancel",
                "Send anyway",
                move |_window, _cx| hold_body(&body),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("Session Guard held this command before it was sent")
            .with_danger()
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, _window, cx| this.on_modal_event(*event, cx),
        );
        let respond = prompt.respond.clone();
        let closed = respond.clone();
        let expiry = cx.spawn_in(window, async move |this, cx| {
            closed.closed().await;
            let _ = this.update_in(cx, |dialog, window, cx| dialog.cancel(window, cx));
        });
        Self {
            modal,
            respond,
            outcome: None,
            _subscription: subscription,
            _expiry: expiry,
        }
    }

    /// Show the alert with **Cancel** focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// Close the alert without answering, because its tab closed or the hold ended.
    pub fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    fn on_modal_event(&mut self, event: ModalEvent, cx: &mut Context<Self>) {
        let proceed = event == ModalEvent::Confirmed;
        // The session task may have ended the hold already (its 60 s wait).
        let _ = self.respond.try_send(if proceed {
            GuardAnswer::Proceed
        } else {
            GuardAnswer::Cancel
        });
        cx.emit(if proceed {
            DialogEvent::Answered { note: None }
        } else {
            self.outcome.take().unwrap_or(DialogEvent::Cancelled)
        });
    }
}

impl EventEmitter<DialogEvent> for GuardHoldDialog {}

impl Render for GuardHoldDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

fn hold_body(prompt: &GuardPrompt) -> Form {
    let mut body = Form::new().code(
        None::<SharedString>,
        Code::new("guard-hold-line", "The held line", prompt.line.clone()).tone(Tone::Danger),
    );
    if prompt.block_lines > 1 {
        body = body.toned(
            Tone::Muted,
            format!("In a pasted block of {} lines", prompt.block_lines),
        );
    }
    body = body.toned(Tone::Danger, format!("\u{2022} {}", prompt.rule));
    for object in &prompt.objects {
        body = body.mono_value("Affects", object.clone());
    }
    body
}
