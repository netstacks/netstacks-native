//! The New Mapped Key, Edit Mapped Key and Reveal Command modals
//! (`docs/11` M2-T13).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Keystroke,
    Render, SharedString, Subscription, Window,
};
use nsn_backend::{MappedCommand, MappedKeyDraft};
use nsn_core::{MappedKey, Secret};

use super::DialogEvent;
use super::form::{DirtyHook, FormState, Saving, SharedForm, await_save, field};
use crate::mapped_keys_source::MappedKeysSource;
use crate::sessions_source::{FailureKind, SourceFailure};
use crate::skin::{ActionSet, KeyChord, UserShortcuts, mapped_chord, mapped_chord_from_text};
use crate::tokens::{Skin, Theme};
use crate::widgets::{
    Button, Checkbox, Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent,
};

/// The labels of the fields, which a refusal names.
const CHORD: &str = "Shortcut";
const COMMAND: &str = "Command";
const DESCRIPTION: &str = "Description";

/// What the shortcut recorder knows.
#[derive(Default)]
struct ChordState {
    /// The chosen chord in GPUI's syntax, and how it reads.
    chosen: Option<(String, SharedString)>,
    /// Whether the next keystroke is the chord.
    recording: bool,
    /// Why the last recorded chord was refused.
    note: Option<String>,
}

/// What a recorded chord is checked against.
pub struct ChordContext {
    /// The skin, for how chords read.
    pub skin: Skin,
    /// The actions that exist in the window, and so own chords.
    pub actions: ActionSet,
    /// The chords the user chose in Settings > Keyboard.
    pub shortcuts: UserShortcuts,
    /// The other mapped keys, whose chords are taken.
    pub others: Vec<MappedKey>,
}

/// The fields of the New and Edit form.
struct Fields {
    command: Entity<TextField>,
    description: Entity<TextField>,
    secret: Rc<Cell<bool>>,
    secret_focus: FocusHandle,
    chord_focus: FocusHandle,
}

enum Mode {
    /// Create (`key` is none) or change a mapped key.
    Edit {
        key: Option<MappedKey>,
        fields: Fields,
    },
    /// Show a secret command until the modal closes.
    Reveal {
        key: MappedKey,
        command: Entity<TextField>,
    },
}

/// The modal that creates, edits or reveals a mapped key.
///
/// The shortcut is recorded the way Settings > Keyboard records one, and a
/// chord an app shortcut or another mapped key holds is refused with the same
/// message. A secret command is typed into a masked field and goes to the vault
/// in the runtime; Reveal shows it in a masked field that is cleared on close.
pub struct MappedKeyDialog {
    modal: Entity<Modal>,
    mode: Mode,
    form: SharedForm,
    source: Rc<dyn MappedKeysSource>,
    /// The shortcut recorder, in the forms that have one.
    recorder: Option<Recorder>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl MappedKeyDialog {
    /// The form for a new mapped key (`edit` is none) or for changing `edit`.
    pub fn edit(
        edit: Option<MappedKey>,
        context: ChordContext,
        source: Rc<dyn MappedKeysSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let chord = Rc::new(RefCell::new(ChordState {
            chosen: edit.as_ref().and_then(|key| {
                mapped_chord_from_text(&key.chord, context.skin)
                    .map(|shown| (key.chord.clone(), SharedString::from(shown.display)))
            }),
            ..ChordState::default()
        }));
        let fields = Fields::new(edit.as_ref(), theme, cx);
        let hook = DirtyHook::default();
        let body = Body {
            form: Rc::clone(&form),
            chord: Rc::clone(&chord),
            fields: fields.share(),
            hook: hook.clone(),
            editing: edit.is_some(),
            theme,
        };
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::form(
                "mapped-key",
                if edit.is_some() {
                    "Edit mapped key"
                } else {
                    "New mapped key"
                },
                "Cancel",
                "Save",
                move |_window, _cx| body.form(),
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
        let mut subscriptions = vec![
            Self::subscribe_modal(&modal, window, cx),
            Self::watch_keystrokes(window, cx),
        ];
        for field in [&fields.command, &fields.description] {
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
            mode: Mode::Edit { key: edit, fields },
            form,
            source,
            recorder: Some(Recorder {
                state: chord,
                context,
            }),
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// The modal that shows the secret command of `key` in a masked field.
    pub fn reveal(
        key: MappedKey,
        source: Rc<dyn MappedKeysSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let command = field("mapped-key-reveal", COMMAND, "", theme, cx);
        command.update(cx, |field, field_cx| field.set_masked(true, field_cx));
        let shown = Rc::new(Cell::new(false));
        let focus = cx.focus_handle().tab_stop(true);
        let (body_form, body_command, body_shown, body_focus) = (
            Rc::clone(&form),
            command.clone(),
            Rc::clone(&shown),
            focus.clone(),
        );
        let title = format!("Command of {}", key.description);
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "mapped-key-reveal-modal",
                if key.description.is_empty() {
                    "Command of this mapped key".to_owned()
                } else {
                    title
                },
                "Close",
                "Done",
                move |_window, _cx| {
                    let toggled = Rc::clone(&body_shown);
                    let field = body_command.clone();
                    Form::new()
                        .error(body_form.borrow().form_error())
                        .field(Field::new(COMMAND, body_command.clone()))
                        .checkbox(Checkbox::new(
                            "mapped-key-show",
                            "Show the command",
                            body_shown.get(),
                            &body_focus,
                            move |window, cx| {
                                toggled.set(!toggled.get());
                                field.update(cx, |field, field_cx| {
                                    field.set_masked(!toggled.get(), field_cx);
                                });
                                window.refresh();
                            },
                        ))
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_focusable(focus)
        });
        let subscriptions = vec![Self::subscribe_modal(&modal, window, cx)];
        let reply = source.reveal(&key.id);
        let field = command.clone();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Ok(secret)) => field.update(cx, |field, field_cx| {
                        field.set_text(secret.expose_secret(), field_cx);
                    }),
                    Ok(Err(failure)) => this.form.borrow_mut().refuse(failure.text),
                    Err(_) => this
                        .form
                        .borrow_mut()
                        .refuse("The mapped keys did not answer."),
                }
                this.redraw(cx);
            });
        })
        .detach();
        Self {
            modal,
            mode: Mode::Reveal { key, command },
            form,
            source,
            recorder: None,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    fn subscribe_modal(
        modal: &Entity<Modal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        )
    }

    /// Every keystroke reaches the recorder first while it records, so the
    /// chord it records never runs the command it is bound to.
    fn watch_keystrokes(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let this = cx.weak_entity();
        let own = window.window_handle().window_id();
        cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != own {
                return;
            }
            let consumed = this
                .update(cx, |this, cx| this.record(&event.keystroke, cx))
                .unwrap_or(false);
            if consumed {
                cx.stop_propagation();
            }
        })
    }

    /// Show the dialog. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the host's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The mapped key this dialog changes or reveals, if it has one.
    #[must_use]
    pub fn key(&self) -> Option<&MappedKey> {
        match &self.mode {
            Mode::Edit { key, .. } => key.as_ref(),
            Mode::Reveal { key, .. } => Some(key),
        }
    }

    /// The command field of the form, or the masked field of Reveal.
    #[must_use]
    pub fn command_field(&self) -> Entity<TextField> {
        match &self.mode {
            Mode::Edit { fields, .. } => fields.command.clone(),
            Mode::Reveal { command, .. } => command.clone(),
        }
    }

    /// The description field of the form.
    #[must_use]
    pub fn description_field(&self) -> Option<Entity<TextField>> {
        match &self.mode {
            Mode::Edit { fields, .. } => Some(fields.description.clone()),
            Mode::Reveal { .. } => None,
        }
    }

    /// The chord as it will be saved, in GPUI's syntax.
    #[must_use]
    pub fn chosen_chord(&self) -> Option<String> {
        let recorder = self.recorder.as_ref()?;
        let state = recorder.state.borrow();
        state.chosen.as_ref().map(|(text, _)| text.clone())
    }

    /// Whether the recorder waits for the shortcut.
    #[must_use]
    pub fn is_recording(&self) -> bool {
        self.recorder
            .as_ref()
            .is_some_and(|recorder| recorder.state.borrow().recording)
    }

    /// Wait for the shortcut, as clicking its button does.
    pub fn start_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(recorder) = &self.recorder {
            let mut state = recorder.state.borrow_mut();
            state.recording = true;
            state.note = None;
        }
        self.redraw(cx);
    }

    /// Why the last recorded shortcut was refused.
    #[must_use]
    pub fn chord_note(&self) -> Option<String> {
        self.recorder
            .as_ref()
            .and_then(|recorder| recorder.state.borrow().note.clone())
    }

    /// Whether the command is secret.
    #[must_use]
    pub fn is_secret(&self) -> bool {
        match &self.mode {
            Mode::Edit { fields, .. } => fields.secret.get(),
            Mode::Reveal { .. } => true,
        }
    }

    /// Mark the command secret or not, as its checkbox does.
    pub fn set_secret(&mut self, secret: bool, cx: &mut Context<Self>) {
        if let Mode::Edit { fields, .. } = &self.mode {
            fields.secret.set(secret);
            fields
                .command
                .update(cx, |field, field_cx| field.set_masked(secret, field_cx));
        }
        self.edited(cx);
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Take `keystroke` as the recorded chord. Returns whether it was the
    /// recorder's.
    fn record(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(recorder) = &self.recorder else {
            return false;
        };
        if !recorder.state.borrow().recording {
            return false;
        }
        if keystroke.is_modifier_key() {
            return true;
        }
        let modifiers = keystroke.modifiers;
        let bare = !(modifiers.control || modifiers.alt || modifiers.platform || modifiers.shift);
        let skin = recorder.context.skin;
        if bare && keystroke.key == "escape" {
            recorder.state.borrow_mut().recording = false;
        } else if bare && matches!(keystroke.key.as_str(), "backspace" | "delete") {
            let mut state = recorder.state.borrow_mut();
            state.recording = false;
            state.chosen = None;
            state.note = None;
        } else if let Some(chord) = mapped_chord(keystroke, skin) {
            let refusal = recorder.context.refusal(&chord);
            let mut state = recorder.state.borrow_mut();
            state.recording = false;
            if refusal.is_none() {
                state.chosen = Some((chord.gpui.to_owned(), SharedString::from(chord.display)));
            }
            state.note = refusal;
            drop(state);
            self.edited(cx);
        } else {
            recorder.state.borrow_mut().note = Some(
                match skin {
                    Skin::MacOs => "Hold Command, Option or Control with the key.",
                    Skin::Windows11 | Skin::Gnome => "Hold Ctrl or Alt with the key.",
                }
                .to_owned(),
            );
        }
        self.redraw(cx);
        true
    }

    /// Check the form and save.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Mode::Edit { key, fields }, Some(recorder)) = (&self.mode, &self.recorder) else {
            return;
        };
        if self.form.borrow().busy {
            return;
        }
        let chosen = recorder.state.borrow().chosen.clone();
        let Some((chord, shown)) = chosen else {
            self.form
                .borrow_mut()
                .refuse_field(CHORD, "Record a shortcut for the key.");
            self.redraw(cx);
            return;
        };
        let typed = fields.command.read(cx).text().to_owned();
        let secret = fields.secret.get();
        let keeps = secret
            && typed.is_empty()
            && key
                .as_ref()
                .is_some_and(|key| key.is_secret() && !key.cleared);
        if typed.trim().is_empty() && !keeps {
            fields
                .command
                .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            self.form
                .borrow_mut()
                .refuse_field(COMMAND, "Give the key a command to type.");
            self.redraw(cx);
            return;
        }
        let command = if keeps {
            MappedCommand::KeepSecret
        } else if secret {
            MappedCommand::Secret(Secret::new(typed))
        } else {
            MappedCommand::Plain(typed)
        };
        let description = fields.description.read(cx).text().trim().to_owned();
        let id = key.as_ref().map(|key| key.id.clone());
        let note = format!("Saved the mapped key {shown}");
        let draft = MappedKeyDraft {
            chord,
            description,
            command,
        };
        let reply = self.source.save(id.as_deref(), draft);
        await_save(self, reply, note, window, cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error()
            && let Mode::Edit { fields, .. } = &self.mode
        {
            fields
                .command
                .update(cx, |field, field_cx| field.set_invalid(false, field_cx));
        }
        self.redraw(cx);
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                // A revealed command does not outlive the modal.
                if let Mode::Reveal { command, .. } = &self.mode {
                    command.update(cx, TextField::clear);
                }
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

/// What the form's body draws from.
struct Body {
    form: SharedForm,
    chord: Rc<RefCell<ChordState>>,
    fields: Fields,
    hook: DirtyHook,
    editing: bool,
    theme: Theme,
}

impl Body {
    fn form(&self) -> Form {
        let form = self.form.borrow();
        let state = self.chord.borrow();
        let caption: SharedString = if state.recording {
            SharedString::new_static("Press keys…")
        } else {
            state.chosen.as_ref().map_or_else(
                || SharedString::new_static("Not set"),
                |(_, shown)| shown.clone(),
            )
        };
        let (recording, hook, chord) = (state.recording, self.hook.clone(), Rc::clone(&self.chord));
        let button = Button::labelled(
            "mapped-key-chord",
            caption.clone(),
            format!("Shortcut: {caption}"),
            self.theme,
        )
        .toggled(recording)
        .focus(&self.fields.chord_focus)
        .on_click(move |_event, window, cx| {
            {
                let mut state = chord.borrow_mut();
                state.recording = true;
                state.note = None;
            }
            hook.mark(window, cx);
        });
        let secret = Rc::clone(&self.fields.secret);
        let (command, hook) = (self.fields.command.clone(), self.hook.clone());
        let command_help = if self.editing {
            "Typed into the terminal, then Enter. Leave a secret command empty to keep it."
        } else {
            "Typed into the terminal, then Enter."
        };
        Form::new()
            .error(form.form_error())
            .field(
                Field::row(CHORD)
                    .help("Click, then press the keys. Backspace clears; Esc keeps it.")
                    .error(state.note.clone().or_else(|| form.field_error(CHORD)))
                    .accessory(button),
            )
            .field(
                Field::new(COMMAND, self.fields.command.clone())
                    .help(command_help)
                    .error(form.field_error(COMMAND)),
            )
            .field(Field::new(DESCRIPTION, self.fields.description.clone()))
            .checkbox(Checkbox::new(
                "mapped-key-secret",
                "Secret: keep the command in the vault",
                secret.get(),
                &self.fields.secret_focus,
                move |window, cx| {
                    secret.set(!secret.get());
                    command.update(cx, |field, field_cx| {
                        field.set_masked(secret.get(), field_cx);
                    });
                    hook.mark(window, cx);
                },
            ))
    }
}

impl Fields {
    fn new<T: 'static>(key: Option<&MappedKey>, theme: Theme, cx: &mut Context<T>) -> Self {
        let secret = key.is_some_and(MappedKey::is_secret);
        let command = field("mapped-key-command", COMMAND, "show version", theme, cx);
        let description = field(
            "mapped-key-description",
            DESCRIPTION,
            "Show version",
            theme,
            cx,
        );
        command.update(cx, |field, field_cx| field.set_masked(secret, field_cx));
        if let Some(key) = key {
            command.update(cx, |field, field_cx| {
                field.set_text(key.command.as_deref().unwrap_or(""), field_cx);
            });
            description.update(cx, |field, field_cx| {
                field.set_text(&key.description, field_cx);
            });
        }
        Self {
            command,
            description,
            secret: Rc::new(Cell::new(secret)),
            secret_focus: cx.focus_handle().tab_stop(true),
            chord_focus: cx.focus_handle().tab_stop(true),
        }
    }

    fn share(&self) -> Self {
        Self {
            command: self.command.clone(),
            description: self.description.clone(),
            secret: Rc::clone(&self.secret),
            secret_focus: self.secret_focus.clone(),
            chord_focus: self.chord_focus.clone(),
        }
    }

    fn handles(&self, cx: &gpui::App) -> Vec<FocusHandle> {
        vec![
            self.chord_focus.clone(),
            self.command.read(cx).focus_handle(cx),
            self.description.read(cx).focus_handle(cx),
            self.secret_focus.clone(),
        ]
    }
}

impl Saving for MappedKeyDialog {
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

    fn refused(&mut self, failure: SourceFailure, _window: &mut Window, cx: &mut Context<Self>) {
        let text = match failure.kind {
            FailureKind::VaultLocked => "Unlock the vault to save a secret command.".to_owned(),
            FailureKind::VaultMissing => "Create the vault to save a secret command.".to_owned(),
            FailureKind::Other | FailureKind::OldPasswordWrong => failure.text,
        };
        self.form.borrow_mut().refuse(text);
        self.redraw(cx);
    }
}

impl EventEmitter<DialogEvent> for MappedKeyDialog {}

impl Render for MappedKeyDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

/// The shortcut being recorded and what it is checked against.
struct Recorder {
    state: Rc<RefCell<ChordState>>,
    context: ChordContext,
}

impl ChordContext {
    /// Why `chord` cannot be this key's, when an app shortcut or another
    /// mapped key already has it.
    fn refusal(&self, chord: &KeyChord) -> Option<String> {
        if let Some(action) = self.shortcuts.holder(None, chord, self.skin, &self.actions) {
            let label = action.menu_label();
            return Some(format!(
                "{} is already {label}. Choose another shortcut, or change {label} first.",
                chord.display
            ));
        }
        self.others
            .iter()
            .find(|other| other.chord == chord.gpui)
            .map(|other| {
                let name = if other.description.is_empty() {
                    "another mapped key".to_owned()
                } else {
                    format!("the mapped key {}", other.description)
                };
                format!(
                    "{} is already {name}. Choose another shortcut, or change {name} first.",
                    chord.display
                )
            })
    }
}
