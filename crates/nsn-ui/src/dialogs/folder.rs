//! The New folder and Rename folder modal.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    Window, div, prelude::*, px,
};
use nsn_core::Folder;

use super::form::{FormState, Saving, SharedForm, await_save, error_line, field, folder_options};
use super::{DialogEvent, captioned};
use crate::sessions_source::{CatalogData, FolderDraft, SessionsSource};
use crate::tokens::Theme;
use crate::widgets::{
    Modal, ModalEvent, ModalSize, Picker, PickerEvent, TextField, TextFieldEvent,
};

/// The modal that creates a folder or edits one: its name and its parent.
///
/// The parent picker is the folder picker popover; when a folder is edited it
/// leaves out the folder itself and everything below it.
pub struct FolderDialog {
    modal: Entity<Modal>,
    id: Option<String>,
    name: Entity<TextField>,
    parent: Entity<Picker>,
    form: SharedForm,
    source: Rc<dyn SessionsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl FolderDialog {
    /// Build the dialog. `edit` is the folder to change, or none for a new one;
    /// `parent` is the parent a new folder starts under.
    pub fn new(
        edit: Option<&Folder>,
        parent: Option<&str>,
        catalog: &CatalogData,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let name = field("folder-name", "Name", "Production", theme, cx);
        let start = edit
            .and_then(|folder| folder.parent_id.as_deref())
            .or(parent)
            .unwrap_or("");
        let parent_picker = cx.new(|picker_cx| {
            Picker::new(
                "folder-parent",
                "Parent folder",
                folder_options(
                    &catalog.snapshot.folders,
                    edit.map(|folder| folder.id.as_str()),
                    "Top level",
                ),
                start,
                theme,
                picker_cx,
            )
        });
        if let Some(folder) = edit {
            name.update(cx, |field, field_cx| field.set_text(&folder.name, field_cx));
        }
        let (body_form, body_name, body_parent) =
            (Rc::clone(&form), name.clone(), parent_picker.clone());
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "folder",
                if edit.is_some() {
                    "Edit folder"
                } else {
                    "New folder"
                },
                "Cancel",
                "Save",
                move |_window, _cx| {
                    let gap = px(f32::from(theme.spacing.space_3));
                    div()
                        .flex()
                        .flex_col()
                        .gap(gap)
                        .pb(gap)
                        .child(captioned(theme, "Name", body_name.clone()))
                        .child(captioned(theme, "Parent folder", body_parent.clone()))
                        .children(error_line(theme, &body_form.borrow()))
                        .into_any_element()
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_description("A folder groups saved sessions in the sidebar")
            .with_confirm_keeps_open()
            .with_focusable(name.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(parent_picker.read(modal_cx).focus_handle(modal_cx))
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
                &parent_picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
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
            id: edit.map(|folder| folder.id.clone()),
            name,
            parent: parent_picker,
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the name field focused. `opener` gets focus back afterwards.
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

    /// The parent folder picker.
    #[must_use]
    pub fn parent_picker(&self) -> Entity<Picker> {
        self.parent.clone()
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
            self.form.borrow_mut().error = Some("Give the folder a name.".to_owned());
            self.redraw(cx);
            return;
        }
        let parent = self.parent.read(cx).selected();
        let draft = FolderDraft {
            name,
            parent_id: (!parent.is_empty()).then(|| parent.to_owned()),
        };
        let note = format!("Saved folder {}", draft.name);
        let reply = self.source.save_folder(self.id.as_deref(), draft);
        await_save(self, reply, note, window, cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().error.take().is_some() {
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

impl Saving for FolderDialog {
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

impl EventEmitter<DialogEvent> for FolderDialog {}

impl Render for FolderDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
