//! The New snippet, Edit snippet and Delete snippet modals.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_backend::{Snippet, SnippetDraft};

use super::DialogEvent;
use super::form::{FormState, Saving, SharedForm, await_save, field};
use crate::snippets_source::SnippetsSource;
use crate::tokens::Theme;
use crate::widgets::{Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent, Tone};

/// The labels of the fields, which a refusal names.
const NAME: &str = "Name";
const TEXT: &str = "Text";
const FOLDER: &str = "Folder";
const HOST: &str = "Only on host";

/// What the dialog says about where snippets are kept (`docs/10` M1.5-T6).
const UNENCRYPTED: &str =
    "Snippets are stored unencrypted. Do not put passwords, keys or other secrets in them.";

/// The fields of the New and Edit snippet form.
struct Fields {
    name: Entity<TextField>,
    text: Entity<TextField>,
    folder: Entity<TextField>,
    host: Entity<TextField>,
}

/// What the modal does.
enum Mode {
    /// Create (`snippet` is none) or change a snippet.
    Edit {
        snippet: Option<Snippet>,
        fields: Fields,
    },
    /// Confirm deleting a snippet.
    Delete(Snippet),
}

/// The modal that creates, edits or deletes a snippet.
///
/// The editing form is a shared [`Form`] of text fields. Delete is an alert
/// modal that opens on **Cancel** (`docs/06` §6). The text field is one line,
/// like every [`TextField`]; a snippet that has line breaks keeps them while its
/// text is left alone.
pub struct SnippetDialog {
    modal: Entity<Modal>,
    mode: Mode,
    form: SharedForm,
    source: Rc<dyn SnippetsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl SnippetDialog {
    /// The form for a new snippet (`edit` is none) or for changing `edit`.
    pub fn edit(
        edit: Option<Snippet>,
        source: Rc<dyn SnippetsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let fields = Fields::new(edit.as_ref(), theme, cx);
        let multi_line = edit
            .as_ref()
            .is_some_and(|snippet| has_line_break(&snippet.body));
        let (body_form, body_fields) = (Rc::clone(&form), clone_fields(&fields));
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::form(
                "snippet",
                if edit.is_some() {
                    "Edit snippet"
                } else {
                    "New snippet"
                },
                "Cancel",
                "Save",
                move |_window, _cx| {
                    let form = body_form.borrow();
                    let text_help = if multi_line {
                        "Line breaks show as spaces here and are kept until you change the text."
                    } else {
                        "Inserted at the prompt. It is never sent with Return."
                    };
                    Form::new()
                        .toned(Tone::Warning, UNENCRYPTED)
                        .error(form.form_error())
                        .field(
                            Field::new(NAME, body_fields.name.clone())
                                .error(form.field_error(NAME)),
                        )
                        .field(
                            Field::new(TEXT, body_fields.text.clone())
                                .help(text_help)
                                .error(form.field_error(TEXT)),
                        )
                        .field(
                            Field::new(FOLDER, body_fields.folder.clone())
                                .help("Groups snippets in the list."),
                        )
                        .field(
                            Field::new(HOST, body_fields.host.clone()).help(
                                "Offered only on tabs of this host. Leave empty for every tab.",
                            ),
                        )
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_confirm_keeps_open();
            for handle in focus_handles(&fields, modal_cx) {
                modal = modal.with_focusable(handle);
            }
            modal
        });
        let mut subscriptions = vec![Self::subscribe_modal(&modal, window, cx)];
        for field in [&fields.name, &fields.text, &fields.folder, &fields.host] {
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
            mode: Mode::Edit {
                snippet: edit,
                fields,
            },
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// The alert that confirms deleting `snippet`.
    pub fn delete(
        snippet: Snippet,
        source: Rc<dyn SnippetsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let body_form = Rc::clone(&form);
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "snippet-delete",
                format!("Delete snippet {}?", snippet.name),
                "Cancel",
                "Delete",
                move |_window, _cx| {
                    Form::new()
                        .text("The snippet is removed from the list. Text already typed at a prompt is not affected.")
                        .error(body_form.borrow().form_error())
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_danger()
            .with_confirm_keeps_open()
        });
        let subscriptions = vec![Self::subscribe_modal(&modal, window, cx)];
        Self {
            modal,
            mode: Mode::Delete(snippet),
            form,
            source,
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

    /// Show the dialog: the form on its name, the alert on **Cancel**. `opener`
    /// gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The snippet this dialog changes or deletes, if it has one.
    #[must_use]
    pub fn snippet(&self) -> Option<&Snippet> {
        match &self.mode {
            Mode::Edit { snippet, .. } => snippet.as_ref(),
            Mode::Delete(snippet) => Some(snippet),
        }
    }

    /// The name field of the form.
    #[must_use]
    pub fn name_field(&self) -> Option<Entity<TextField>> {
        self.fields().map(|fields| fields.name.clone())
    }

    /// The text field of the form.
    #[must_use]
    pub fn text_field(&self) -> Option<Entity<TextField>> {
        self.fields().map(|fields| fields.text.clone())
    }

    /// The folder field of the form.
    #[must_use]
    pub fn folder_field(&self) -> Option<Entity<TextField>> {
        self.fields().map(|fields| fields.folder.clone())
    }

    /// The host filter field of the form.
    #[must_use]
    pub fn host_field(&self) -> Option<Entity<TextField>> {
        self.fields().map(|fields| fields.host.clone())
    }

    fn fields(&self) -> Option<&Fields> {
        match &self.mode {
            Mode::Edit { fields, .. } => Some(fields),
            Mode::Delete(_) => None,
        }
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the form and save, or delete.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        match &self.mode {
            Mode::Delete(snippet) => {
                let (reply, note) = (
                    self.source.delete(&snippet.id),
                    format!("Deleted snippet {}", snippet.name),
                );
                await_save(self, reply, note, window, cx);
            }
            Mode::Edit { snippet, fields } => {
                let read = |field: &Entity<TextField>| field.read(cx).text().to_owned();
                let name = read(&fields.name).trim().to_owned();
                let mut text = read(&fields.text);
                // The field shows a multi-line body on one line; unchanged, it
                // keeps its line breaks.
                if let Some(original) = snippet
                    .as_ref()
                    .map(|snippet| &snippet.body)
                    .filter(|body| single_line(body) == text)
                {
                    text.clone_from(original);
                }
                let draft = SnippetDraft {
                    name,
                    body: text,
                    folder: Some(read(&fields.folder)),
                    host_filter: Some(read(&fields.host)),
                };
                let refusal = if draft.name.is_empty() {
                    Some((NAME, &fields.name, "Give the snippet a name."))
                } else if draft.body.trim().is_empty() {
                    Some((TEXT, &fields.text, "Give the snippet some text."))
                } else {
                    None
                };
                if let Some((label, target, text)) = refusal {
                    let target = target.clone();
                    target.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
                    self.form.borrow_mut().refuse_field(label, text);
                    self.redraw(cx);
                    return;
                }
                let note = format!("Saved snippet {}", draft.name);
                let id = snippet.as_ref().map(|snippet| snippet.id.clone());
                let reply = self.source.save(id.as_deref(), draft);
                await_save(self, reply, note, window, cx);
            }
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error()
            && let Some(fields) = clone_edit_fields(&self.mode)
        {
            for field in [&fields.name, &fields.text] {
                field.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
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

impl Fields {
    /// The four fields, filled from `snippet` when one is edited.
    fn new<T: 'static>(snippet: Option<&Snippet>, theme: Theme, cx: &mut Context<T>) -> Self {
        let fields = Self {
            name: field("snippet-name", NAME, "Show version", theme, cx),
            text: field("snippet-text", TEXT, "show version", theme, cx),
            folder: field("snippet-folder", "Folder (optional)", "Cisco", theme, cx),
            host: field(
                "snippet-host",
                "Only on host (optional)",
                "core-rtr",
                theme,
                cx,
            ),
        };
        if let Some(snippet) = snippet {
            let preset = |field: &Entity<TextField>, text: &str, cx: &mut Context<T>| {
                field.update(cx, |field, field_cx| field.set_text(text, field_cx));
            };
            preset(&fields.name, &snippet.name, cx);
            preset(&fields.text, &snippet.body, cx);
            preset(&fields.folder, snippet.folder.as_deref().unwrap_or(""), cx);
            preset(
                &fields.host,
                snippet.host_filter.as_deref().unwrap_or(""),
                cx,
            );
        }
        fields
    }
}

fn clone_fields(fields: &Fields) -> Fields {
    Fields {
        name: fields.name.clone(),
        text: fields.text.clone(),
        folder: fields.folder.clone(),
        host: fields.host.clone(),
    }
}

fn clone_edit_fields(mode: &Mode) -> Option<Fields> {
    match mode {
        Mode::Edit { fields, .. } => Some(clone_fields(fields)),
        Mode::Delete(_) => None,
    }
}

fn focus_handles(fields: &Fields, cx: &gpui::App) -> Vec<FocusHandle> {
    [&fields.name, &fields.text, &fields.folder, &fields.host]
        .into_iter()
        .map(|field| field.read(cx).focus_handle(cx))
        .collect()
}

fn has_line_break(text: &str) -> bool {
    text.contains(['\n', '\r'])
}

/// `text` as a text field shows it: each line break is a space.
fn single_line(text: &str) -> String {
    text.chars()
        .map(|character| {
            if matches!(character, '\n' | '\r') {
                ' '
            } else {
                character
            }
        })
        .collect()
}

impl Saving for SnippetDialog {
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

impl EventEmitter<DialogEvent> for SnippetDialog {}

impl Render for SnippetDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
