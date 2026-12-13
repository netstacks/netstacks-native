//! The New and Edit paste preset modal (`docs/11` M2-T13): a name, the CLI
//! flavours the preset is picked for, and the steps it runs, in their fixed order.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_backend::PastePresetDraft;
use nsn_core::PastePreset;
use nsn_term::{CliFlavour, PasteStep};

use super::DialogEvent;
use super::form::{CheckRow, DirtyHook, FormState, Saving, SharedForm, await_save, field};
use crate::paste_presets_source::PastePresetsSource;
use crate::tokens::Theme;
use crate::widgets::{Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent};

/// The label of the name field, which a refusal names.
const NAME: &str = "Name";

/// The flavours a preset can be picked for: every one but Auto.
fn flavours() -> impl Iterator<Item = CliFlavour> {
    CliFlavour::ALL
        .into_iter()
        .filter(|flavour| *flavour != CliFlavour::Auto)
}

/// The fields of the form.
#[derive(Clone)]
struct Fields {
    name: Entity<TextField>,
    flavours: Vec<(CliFlavour, CheckRow)>,
    steps: Vec<(PasteStep, CheckRow)>,
}

/// The modal that creates or edits a paste preset.
pub struct PastePresetDialog {
    modal: Entity<Modal>,
    preset: Option<PastePreset>,
    fields: Fields,
    form: SharedForm,
    source: Rc<dyn PastePresetsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl PastePresetDialog {
    /// The form for a new preset (`edit` is none) or for changing `edit`.
    pub fn edit(
        edit: Option<PastePreset>,
        source: Rc<dyn PastePresetsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let hook = DirtyHook::default();
        let fields = Fields::new(edit.as_ref(), &hook, theme, cx);
        let (body_form, body_fields) = (Rc::clone(&form), fields.clone());
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::form(
                "paste-preset",
                if edit.is_some() {
                    "Edit paste preset"
                } else {
                    "New paste preset"
                },
                "Cancel",
                "Save",
                move |_window, _cx| body(&body_form, &body_fields),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_confirm_keeps_open();
            for handle in fields.handles(modal_cx) {
                modal = modal.with_focusable(handle);
            }
            modal
        });
        hook.attach(&modal);
        let mut subscriptions = vec![cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        )];
        subscriptions.push(cx.subscribe_in(
            &fields.name,
            window,
            |this, _field, event: &TextFieldEvent, window, cx| match event {
                TextFieldEvent::Submit => this.submit(window, cx),
                TextFieldEvent::Changed => this.edited(cx),
                TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
            },
        ));
        Self {
            modal,
            preset: edit,
            fields,
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog on its name field. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the settings window's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The name field of the form.
    #[must_use]
    pub fn name_field(&self) -> Entity<TextField> {
        self.fields.name.clone()
    }

    /// Whether the checkbox for `step` is on.
    #[must_use]
    pub fn step_on(&self, step: PasteStep) -> bool {
        self.fields
            .steps
            .iter()
            .any(|(candidate, row)| *candidate == step && row.is_on())
    }

    /// Turn the checkbox for `step` on or off, as a click does.
    pub fn set_step(&self, step: PasteStep, on: bool) {
        for (candidate, row) in &self.fields.steps {
            if *candidate == step {
                row.set(on);
            }
        }
    }

    /// Whether the checkbox for `flavour` is on.
    #[must_use]
    pub fn flavour_on(&self, flavour: CliFlavour) -> bool {
        self.fields
            .flavours
            .iter()
            .any(|(candidate, row)| *candidate == flavour && row.is_on())
    }

    /// Turn the checkbox for `flavour` on or off, as a click does.
    pub fn set_flavour(&self, flavour: CliFlavour, on: bool) {
        for (candidate, row) in &self.fields.flavours {
            if *candidate == flavour {
                row.set(on);
            }
        }
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the form and save.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let name = self.fields.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            self.fields
                .name
                .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            self.form
                .borrow_mut()
                .refuse_field(NAME, "Give the preset a name.");
            self.redraw(cx);
            return;
        }
        let draft = PastePresetDraft {
            name,
            steps: self
                .fields
                .steps
                .iter()
                .filter(|(_, row)| row.is_on())
                .map(|(step, _)| step.id().to_owned())
                .collect(),
            auto_for: self
                .fields
                .flavours
                .iter()
                .filter(|(_, row)| row.is_on())
                .map(|(flavour, _)| flavour.id().to_owned())
                .collect(),
        };
        let note = format!("Saved the paste preset {}", draft.name);
        let id = self.preset.as_ref().map(|preset| preset.id.clone());
        let reply = self.source.save(id.as_deref(), draft);
        await_save(self, reply, note, window, cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error() {
            self.fields
                .name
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

fn body(form: &SharedForm, fields: &Fields) -> Form {
    let form = form.borrow();
    let mut flavours = Form::new();
    for (_, row) in &fields.flavours {
        flavours = flavours.checkbox(row.checkbox());
    }
    let mut steps = Form::new();
    for (step, row) in &fields.steps {
        steps = steps.checkbox(row.checkbox()).help(step.description());
    }
    Form::new()
        .error(form.form_error())
        .field(Field::new(NAME, fields.name.clone()).error(form.field_error(NAME)))
        .section(
            Some("Auto for"),
            flavours.help(
                "A flavour picks one preset: choosing it here takes it from the preset that had it.",
            ),
        )
        .section(Some("Steps, run in this order"), steps)
}

impl Fields {
    fn new<T: 'static>(
        preset: Option<&PastePreset>,
        hook: &DirtyHook,
        theme: Theme,
        cx: &mut Context<T>,
    ) -> Self {
        let name = field("paste-preset-name", NAME, "IOS clean paste", theme, cx);
        if let Some(preset) = preset {
            name.update(cx, |field, field_cx| field.set_text(&preset.name, field_cx));
        }
        let has = |list: &[String], id: &str| list.iter().any(|item| item == id);
        Self {
            name,
            flavours: flavours()
                .map(|flavour| {
                    let on = preset.is_some_and(|preset| has(&preset.auto_for, flavour.id()));
                    (
                        flavour,
                        CheckRow::new(flavour.id(), flavour.label(), on, cx).with_hook(hook),
                    )
                })
                .collect(),
            steps: PasteStep::ALL
                .into_iter()
                .map(|step| {
                    let on = preset.is_some_and(|preset| has(&preset.steps, step.id()));
                    (
                        step,
                        CheckRow::new(step.id(), step.label(), on, cx).with_hook(hook),
                    )
                })
                .collect(),
        }
    }

    /// The focus handles in tab order: the name, the flavours, the steps.
    fn handles(&self, cx: &gpui::App) -> Vec<FocusHandle> {
        std::iter::once(self.name.read(cx).focus_handle(cx))
            .chain(self.flavours.iter().map(|(_, row)| row.focus()))
            .chain(self.steps.iter().map(|(_, row)| row.focus()))
            .collect()
    }
}

impl Saving for PastePresetDialog {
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

impl EventEmitter<DialogEvent> for PastePresetDialog {}

impl Render for PastePresetDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
