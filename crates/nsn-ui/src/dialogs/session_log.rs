//! The Start Session Log modal (`docs/11` M2-T11).

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_core::{LogRequest, SessionLogFormat};

use super::DialogEvent;
use super::form::{CheckRow, DirtyHook, FormState, field};
use crate::settings::SESSION_LOG_FORMATS;
use crate::tokens::Theme;
use crate::widgets::{
    Field, Form, Modal, ModalEvent, ModalSize, Picker, PickerEvent, PickerOption, TextField,
    TextFieldEvent,
};

/// The label of the name field, which a refusal names.
const NAME: &str = "Name";

/// The modal Start Session Log… opens: the file's name, its format and
/// whether every line carries its timestamp. The shell starts the log with
/// the [`DialogEvent::SessionLog`] request the dialog emits.
pub struct SessionLogDialog {
    modal: Entity<Modal>,
    name: Entity<TextField>,
    format: Entity<Picker>,
    timestamps: CheckRow,
    form: Rc<RefCell<FormState>>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl SessionLogDialog {
    /// Build the dialog. `name` prefills the file name (the pane's title);
    /// `format` and `timestamps` are the settings' defaults.
    pub fn new(
        name: &str,
        format: SessionLogFormat,
        timestamps: bool,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: Rc<RefCell<FormState>> = Rc::new(RefCell::new(FormState::default()));
        let name_field = field("session-log-name", NAME, "core-rtr-01", theme, cx);
        name_field.update(cx, |field, field_cx| field.set_text(name, field_cx));
        let hook = DirtyHook::default();
        let timestamps = CheckRow::new(
            "session-log-timestamps",
            "Timestamp every line",
            timestamps,
            cx,
        )
        .with_hook(&hook);
        let format = cx.new(|picker_cx| {
            Picker::new(
                "session-log-format",
                "Format",
                format_options(),
                format.as_str(),
                theme,
                picker_cx,
            )
        });
        let (body_form, body_name, body_format) =
            (Rc::clone(&form), name_field.clone(), format.clone());
        let body_timestamps = timestamps.clone();
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "session-log",
                "Start Session Log",
                "Cancel",
                "Start",
                move |_window, _cx| {
                    let form = body_form.borrow();
                    Form::new()
                        .error(form.form_error())
                        .field(Field::new(NAME, body_name.clone()).error(form.field_error(NAME)))
                        .field(Field::new("Format", body_format.clone()))
                        .checkbox(body_timestamps.checkbox())
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_confirm_keeps_open()
            .with_description("Writes the session's output to a log file as it runs")
            .with_focusable(name_field.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(format.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(timestamps.focus())
        });
        hook.attach(&modal);
        let subscriptions = vec![
            cx.subscribe_in(
                &modal,
                window,
                |this, _modal, event: &ModalEvent, window, cx| {
                    this.on_modal_event(*event, window, cx);
                },
            ),
            cx.subscribe_in(
                &format,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
            ),
            cx.subscribe_in(
                &name_field,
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
            name: name_field,
            format,
            timestamps,
            form,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the name field focused. `opener` gets focus back
    /// afterwards.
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

    /// Check the name and hand the request to the shell.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            self.name
                .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            self.form
                .borrow_mut()
                .refuse_field(NAME, "Give the log a name.");
            self.redraw(cx);
            return;
        }
        let format = match self.format.read(cx).selected() {
            "raw" => SessionLogFormat::Raw,
            "html" => SessionLogFormat::Html,
            _ => SessionLogFormat::Plain,
        };
        self.outcome = Some(DialogEvent::SessionLog(LogRequest {
            name,
            format,
            timestamps: self.timestamps.is_on(),
            directory: None,
        }));
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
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

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

impl EventEmitter<DialogEvent> for SessionLogDialog {}

impl Render for SessionLogDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

/// The format picker's choices, from the settings registry's own list.
fn format_options() -> Vec<PickerOption> {
    SESSION_LOG_FORMATS
        .iter()
        .map(|choice| PickerOption::new(choice.value, choice.label))
        .collect()
}
