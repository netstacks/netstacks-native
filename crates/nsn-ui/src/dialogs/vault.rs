//! The vault create and unlock modals (`docs/03` §2.4).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Role,
    Subscription, Window, div, prelude::*, px,
};
use nsn_backend::{DeviceKeyAvailability, VaultFailure, VaultFailureKind};
use nsn_core::Secret;
use nsn_core::UserFacing;

use super::{DialogEvent, captioned};
use crate::tokens::Theme;
use crate::vault_source::{VaultInfo, VaultSource};
use crate::widgets::{Modal, ModalEvent, ModalSize, TextField, TextFieldEvent, gpui_color};

/// Which vault modal to show.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VaultDialogKind {
    /// Choose a master password and create the vault.
    Create,
    /// Enter the master password to unlock the vault.
    Unlock,
}

/// What the body shows besides the fields.
struct Form {
    kind: VaultDialogKind,
    availability: DeviceKeyAvailability,
    remember: bool,
    busy: bool,
    error: Option<String>,
    cooldown: Option<u64>,
}

/// The modal that creates or unlocks the vault.
///
/// It is a form: it opens on the master-password field, **Continue** stays in the
/// modal until the work succeeds, and a refusal (a weak or common password, a
/// wrong one, a cooldown) is shown in the body. While Argon2 runs the modal is
/// busy and cannot be closed. **Remember on this device** is offered only when the
/// OS keychain can hold the device key; otherwise the reason is shown as text.
pub struct VaultDialog {
    kind: VaultDialogKind,
    modal: Entity<Modal>,
    password: Entity<TextField>,
    confirm: Option<Entity<TextField>>,
    form: Rc<RefCell<Form>>,
    source: Rc<dyn VaultSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl VaultDialog {
    /// Build the dialog for `kind` from the vault's current `info`.
    pub fn new(
        kind: VaultDialogKind,
        info: &VaultInfo,
        source: Rc<dyn VaultSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let creating = kind == VaultDialogKind::Create;
        let form = Rc::new(RefCell::new(Form {
            kind,
            availability: info.device_key.clone(),
            remember: !creating && info.state.device_key_enabled,
            busy: false,
            error: None,
            cooldown: None,
        }));
        let password = master_field(
            "vault-password",
            if creating {
                "New master password"
            } else {
                "Master password"
            },
            theme,
            cx,
        );
        let confirm = creating.then(|| {
            master_field(
                "vault-password-confirm",
                "Repeat the master password",
                theme,
                cx,
            )
        });
        let remember_focus = cx.focus_handle().tab_stop(true);
        let offers_remember = info.device_key == DeviceKeyAvailability::Available;
        let body_form = Rc::clone(&form);
        let body_password = password.clone();
        let body_confirm = confirm.clone();
        let body_remember = remember_focus.clone();
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::form(
                "vault",
                if creating {
                    "Create vault"
                } else {
                    "Unlock vault"
                },
                "Cancel",
                if creating { "Create vault" } else { "Unlock" },
                move |_window, _cx| {
                    vault_body(
                        &body_form,
                        &body_password,
                        body_confirm.as_ref(),
                        &body_remember,
                        theme,
                    )
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("The vault keeps saved passwords and key passphrases encrypted")
            .with_confirm_keeps_open()
            .with_focusable(password.read(modal_cx).focus_handle(modal_cx));
            if let Some(confirm) = &confirm {
                modal = modal.with_focusable(confirm.read(modal_cx).focus_handle(modal_cx));
            }
            if offers_remember {
                modal = modal.with_action(remember_focus.clone());
            }
            modal
        });
        let mut subscriptions = vec![cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        )];
        for field in std::iter::once(&password).chain(confirm.as_ref()) {
            subscriptions.push(cx.subscribe_in(
                field,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => this.submit(window, cx),
                    TextFieldEvent::Changed => this.on_edited(cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        Self {
            kind,
            modal,
            password,
            confirm,
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the password field focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// Which modal this is.
    #[must_use]
    pub const fn kind(&self) -> VaultDialogKind {
        self.kind
    }

    /// The master-password field.
    #[must_use]
    pub fn password_field(&self) -> Entity<TextField> {
        self.password.clone()
    }

    /// The repeat field of the create modal.
    #[must_use]
    pub fn confirm_field(&self) -> Option<Entity<TextField>> {
        self.confirm.clone()
    }

    /// Whether the dialog offers **Remember on this device**.
    #[must_use]
    pub fn offers_remember(&self) -> bool {
        self.form.borrow().availability == DeviceKeyAvailability::Available
    }

    /// Why **Remember on this device** is not offered, when it is not.
    #[must_use]
    pub fn remember_unavailable_reason(&self) -> Option<String> {
        match &self.form.borrow().availability {
            DeviceKeyAvailability::Available => None,
            DeviceKeyAvailability::Unavailable { reason } => Some(reason.clone()),
        }
    }

    /// Whether **Remember on this device** is ticked.
    #[must_use]
    pub fn remember(&self) -> bool {
        self.form.borrow().remember
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Seconds left of the unlock cooldown, while one runs.
    #[must_use]
    pub fn cooldown(&self) -> Option<u64> {
        self.form.borrow().cooldown
    }

    /// Whether Argon2 is running for this dialog.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.form.borrow().busy
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }

    fn on_edited(&mut self, cx: &mut Context<Self>) {
        // Clearing the fields after a refusal is not an edit; typing is.
        let typed = std::iter::once(&self.password)
            .chain(self.confirm.as_ref())
            .any(|field| !field.read(cx).text().is_empty());
        if !typed {
            return;
        }
        let cleared = {
            let mut form = self.form.borrow_mut();
            if form.cooldown.is_none() && form.error.is_some() {
                form.error = None;
                true
            } else {
                false
            }
        };
        if cleared {
            self.redraw(cx);
        }
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                self.clear_fields(cx);
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }

    fn clear_fields(&self, cx: &mut Context<Self>) {
        for field in std::iter::once(&self.password).chain(self.confirm.as_ref()) {
            field.update(cx, TextField::clear);
        }
    }

    /// Check the fields and start the create or unlock on the runtime.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        {
            let form = self.form.borrow();
            if form.busy || form.cooldown.is_some() {
                return;
            }
        }
        let password = self.password.read(cx).text().to_owned();
        if let Some(confirm) = &self.confirm
            && confirm.read(cx).text() != password
        {
            self.form.borrow_mut().error = Some("The two passwords do not match.".to_owned());
            confirm.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            self.redraw(cx);
            return;
        }
        let remember = {
            let mut form = self.form.borrow_mut();
            form.busy = true;
            form.error = None;
            form.remember && form.availability == DeviceKeyAvailability::Available
        };
        self.modal
            .update(cx, |modal, modal_cx| modal.set_busy(true, modal_cx));
        let secret = Secret::new(password);
        let reply = match self.kind {
            VaultDialogKind::Create => self.source.create(secret, remember),
            VaultDialogKind::Unlock => self.source.unlock(secret, remember),
        };
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(outcome) => this.finished(outcome, window, cx),
                Err(_) => this.refused(
                    &VaultFailure {
                        kind: VaultFailureKind::Other,
                        title: "Vault unavailable",
                        detail: "The vault did not answer.".to_owned(),
                        code: "vault.no-answer",
                        acted: nsn_core::Acted::Nothing,
                        next: None,
                    },
                    window,
                    cx,
                ),
            });
        })
        .detach();
        self.redraw(cx);
    }

    fn finished(
        &mut self,
        outcome: Result<Option<VaultFailure>, VaultFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            Ok(remember_failure) => {
                let done = match self.kind {
                    VaultDialogKind::Create => "Vault created and unlocked",
                    VaultDialogKind::Unlock => "Vault unlocked",
                };
                self.outcome = Some(DialogEvent::Answered {
                    note: Some(match remember_failure {
                        Some(failure) => format!(
                            "{done}. It could not be remembered on this device: {}",
                            failure.detail()
                        ),
                        None => done.to_owned(),
                    }),
                });
                self.form.borrow_mut().busy = false;
                self.modal.update(cx, |modal, modal_cx| {
                    modal.set_busy(false, modal_cx);
                    modal.close(window, modal_cx);
                });
            }
            Err(failure) => self.refused(&failure, window, cx),
        }
    }

    /// Stay open and say why the vault refused.
    fn refused(&mut self, failure: &VaultFailure, window: &mut Window, cx: &mut Context<Self>) {
        self.form.borrow_mut().busy = false;
        self.modal
            .update(cx, |modal, modal_cx| modal.set_busy(false, modal_cx));
        match failure.kind {
            VaultFailureKind::Cooldown { retry_after_secs } => {
                self.clear_fields(cx);
                self.start_cooldown(retry_after_secs.max(1), window, cx);
            }
            VaultFailureKind::PasswordWrong => {
                self.form.borrow_mut().error = Some(failure.detail());
                self.clear_fields(cx);
                let focus = self.password.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
            VaultFailureKind::PasswordWeak(_) => {
                self.form.borrow_mut().error = Some(failure.detail());
                self.password
                    .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            }
            _ => self.form.borrow_mut().error = Some(failure.detail()),
        }
        self.redraw(cx);
    }

    fn start_cooldown(&mut self, seconds: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.form.borrow_mut().cooldown = Some(seconds);
        self.modal.update(cx, |modal, modal_cx| {
            modal.set_confirm_blocked(true, modal_cx);
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if !matches!(this.update(cx, Self::tick), Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// One second of the cooldown. Returns whether more remain.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let remaining = {
            let mut form = self.form.borrow_mut();
            let remaining = form.cooldown.unwrap_or(0).saturating_sub(1);
            form.cooldown = (remaining > 0).then_some(remaining);
            remaining
        };
        if remaining == 0 {
            self.modal.update(cx, |modal, modal_cx| {
                modal.set_confirm_blocked(false, modal_cx);
            });
        }
        self.redraw(cx);
        remaining > 0
    }
}

impl EventEmitter<DialogEvent> for VaultDialog {}

impl Render for VaultDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

/// A masked field for a master password.
fn master_field(
    id: &'static str,
    label: &'static str,
    theme: Theme,
    cx: &mut Context<VaultDialog>,
) -> Entity<TextField> {
    cx.new(|field_cx| TextField::new(id, label, "", theme, field_cx).with_masked(true))
}

fn vault_body(
    form: &Rc<RefCell<Form>>,
    password: &Entity<TextField>,
    confirm: Option<&Entity<TextField>>,
    remember_focus: &FocusHandle,
    theme: Theme,
) -> AnyElement {
    let colors = theme.colors;
    let gap = px(f32::from(theme.spacing.space_3));
    let current = form.borrow();
    let creating = current.kind == VaultDialogKind::Create;
    let mut body = div().flex().flex_col().gap(gap).pb(gap).child(if creating {
        "Choose a master password of at least 12 characters. It protects every saved password \
         and key passphrase, and it cannot be recovered if you forget it."
    } else {
        "Enter the master password to use saved passwords and key passphrases."
    });
    body = body.child(captioned(
        theme,
        if creating {
            "New master password"
        } else {
            "Master password"
        },
        password.clone(),
    ));
    if let Some(confirm) = confirm {
        body = body.child(captioned(
            theme,
            "Repeat the master password",
            confirm.clone(),
        ));
    }
    match &current.availability {
        DeviceKeyAvailability::Available => {
            body = body.child(remember_row(form, current.remember, remember_focus, theme));
        }
        DeviceKeyAvailability::Unavailable { reason } => {
            body = body.child(
                div()
                    .id("vault-remember-unavailable")
                    .role(Role::Status)
                    .text_color(gpui_color(colors.fg.muted))
                    .child(format!("Remember on this device is unavailable: {reason}")),
            );
        }
    }
    if current.busy {
        body = body.child(
            div()
                .id("vault-progress")
                .role(Role::Status)
                .aria_label("Working")
                .text_color(gpui_color(colors.fg.muted))
                .child(if creating {
                    "Creating the vault… deriving the key takes a few seconds."
                } else {
                    "Unlocking… deriving the key takes a few seconds."
                }),
        );
    }
    if let Some(seconds) = current.cooldown {
        body = body.child(
            div()
                .id("vault-cooldown")
                .role(Role::Status)
                .text_color(gpui_color(colors.danger))
                .child(format!(
                    "Too many wrong passwords. Try again in {seconds} s."
                )),
        );
    } else if let Some(error) = &current.error {
        body = body.child(
            div()
                .id("vault-error")
                .role(Role::Alert)
                .text_color(gpui_color(colors.danger))
                .child(error.clone()),
        );
    }
    body.into_any_element()
}

/// The **Remember on this device** checkbox, a toggle on the form's state.
fn remember_row(
    form: &Rc<RefCell<Form>>,
    on: bool,
    focus: &FocusHandle,
    theme: Theme,
) -> AnyElement {
    let shared = Rc::clone(form);
    let focus_color = gpui_color(theme.focus.color);
    div()
        .id("vault-remember")
        .role(Role::CheckBox)
        .aria_label("Remember on this device")
        .aria_toggled(gpui::accesskit::Toggled::from(on))
        .track_focus(focus)
        .flex()
        .flex_row()
        .gap(px(f32::from(theme.spacing.space_2)))
        .px(px(f32::from(theme.spacing.space_2)))
        .py(px(f32::from(theme.spacing.space_1)))
        .rounded(px(f32::from(theme.radius.control)))
        .border(px(f32::from(theme.focus.width)))
        .border_color(gpui_color(theme.colors.bg.panel))
        .focus(move |style| style.border_color(focus_color))
        .cursor_pointer()
        .on_click(move |_event, window, _cx| {
            let mut form = shared.borrow_mut();
            form.remember = !form.remember;
            window.refresh();
        })
        .child(if on { "☑" } else { "☐" })
        .child("Remember on this device")
        .into_any_element()
}
