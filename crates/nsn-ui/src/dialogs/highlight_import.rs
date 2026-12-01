//! The Import Preset, Import from `SecureCRT` and Import from JSON modals: a
//! list of rules to choose from, with Select All and an "Already exists" mark.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, SharedString,
    Subscription, Window,
};
use nsn_backend::HighlightRuleDraft;

use super::DialogEvent;
use super::form::{FormState, Saving, SharedForm, await_save};
use crate::highlights_source::HighlightsSource;
use crate::tokens::Theme;
use crate::widgets::{Checkbox, Form, Modal, ModalEvent, ModalSize, Tone};

/// A titled run of rules the user can pick from: one preset, or one file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportGroup {
    /// The preset's name, or the file's.
    pub title: String,
    /// What it holds, shown under the title.
    pub description: Option<String>,
    /// The rules, each with whether a rule with its pattern already exists.
    pub rules: Vec<(HighlightRuleDraft, bool)>,
}

/// One rule's checkbox.
struct Row {
    id: SharedString,
    label: SharedString,
    on: Rc<Cell<bool>>,
    focus: FocusHandle,
}

/// The modal that imports chosen rules.
pub struct HighlightImportDialog {
    modal: Entity<Modal>,
    groups: Vec<ImportGroup>,
    rows: Rc<Vec<Vec<Row>>>,
    select_all: Rc<Cell<bool>>,
    form: SharedForm,
    source: Rc<dyn HighlightsSource>,
    outcome: Option<DialogEvent>,
    _subscription: Subscription,
}

impl HighlightImportDialog {
    /// A modal titled `title`, listing `groups`, with `warnings` (lines the
    /// file held that were not rules) under them. Rules that already exist
    /// start unchecked.
    // The rows, the body and the subscription are one build.
    #[allow(clippy::too_many_lines)]
    pub fn new(
        title: impl Into<SharedString>,
        groups: Vec<ImportGroup>,
        warnings: Vec<String>,
        source: Rc<dyn HighlightsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(std::cell::RefCell::new(FormState::default()));
        let rows = Rc::new(
            groups
                .iter()
                .enumerate()
                .map(|(group, import)| {
                    import
                        .rules
                        .iter()
                        .enumerate()
                        .map(|(index, (draft, exists))| Row {
                            id: SharedString::from(format!("highlight-import-{group}-{index}")),
                            label: SharedString::from(if *exists {
                                format!("{} (Already exists)", draft.name)
                            } else {
                                draft.name.clone()
                            }),
                            on: Rc::new(Cell::new(!exists)),
                            focus: cx.focus_handle().tab_stop(true),
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
        );
        let select_all_focus = cx.focus_handle().tab_stop(true);
        let select_all = Rc::new(Cell::new(false));
        let body = (
            Rc::clone(&form),
            Rc::clone(&rows),
            Rc::clone(&select_all),
            groups.clone(),
            select_all_focus.clone(),
        );
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::form(
                "highlight-import",
                title,
                "Cancel",
                "Import",
                move |_window, _cx| {
                    let (form, rows, select_all, groups, select_all_focus) = &body;
                    let everything = rows.iter().flatten().all(|row| row.on.get());
                    select_all.set(everything);
                    let toggle_rows = Rc::clone(rows);
                    let toggle_state = Rc::clone(select_all);
                    let mut list =
                        Form::new()
                            .error(form.borrow().form_error())
                            .checkbox(Checkbox::new(
                                "highlight-import-all",
                                "Select All",
                                everything,
                                select_all_focus,
                                move |_window, _cx| {
                                    let on = !toggle_state.get();
                                    toggle_state.set(on);
                                    for row in toggle_rows.iter().flatten() {
                                        row.on.set(on);
                                    }
                                },
                            ));
                    for (group, import) in groups.iter().enumerate() {
                        let mut section = Form::new();
                        if let Some(description) = &import.description {
                            section = section.toned(Tone::Muted, description.clone());
                        }
                        for row in &rows[group] {
                            let state = Rc::clone(&row.on);
                            section = section.checkbox(Checkbox::new(
                                row.id.clone(),
                                row.label.clone(),
                                row.on.get(),
                                &row.focus,
                                move |_window, _cx| state.set(!state.get()),
                            ));
                        }
                        list = list.section(Some(import.title.clone()), section);
                    }
                    for warning in &warnings {
                        list = list.toned(Tone::Warning, warning.clone());
                    }
                    list
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_confirm_keeps_open()
            .with_focusable(select_all_focus);
            for row in rows.iter().flatten() {
                modal = modal.with_focusable(row.focus.clone());
            }
            modal
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| match event {
                ModalEvent::Confirmed => this.submit(window, cx),
                ModalEvent::Dismissed | ModalEvent::Closed => {
                    cx.emit(this.outcome.take().unwrap_or(DialogEvent::Cancelled));
                }
            },
        );
        Self {
            modal,
            groups,
            rows,
            select_all,
            form,
            source,
            outcome: None,
            _subscription: subscription,
        }
    }

    /// Show the dialog. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the settings window's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// How many rules are checked.
    #[must_use]
    pub fn selected_count(&self) -> usize {
        self.rows
            .iter()
            .flatten()
            .filter(|row| row.on.get())
            .count()
    }

    /// Check or uncheck the rule `index` of group `group`, as the user would.
    pub fn set_selected(&self, group: usize, index: usize, on: bool) {
        if let Some(row) = self.rows.get(group).and_then(|rows| rows.get(index)) {
            row.on.set(on);
        }
    }

    /// Check or uncheck every rule, as Select All does.
    pub fn select_all(&self, on: bool) {
        self.select_all.set(on);
        for row in self.rows.iter().flatten() {
            row.on.set(on);
        }
    }

    /// The label of every rule, with its Already exists mark.
    #[must_use]
    pub fn labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .flatten()
            .map(|row| row.label.to_string())
            .collect()
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Import the checked rules.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let chosen = self
            .groups
            .iter()
            .zip(self.rows.iter())
            .flat_map(|(group, rows)| {
                group
                    .rules
                    .iter()
                    .zip(rows)
                    .filter(|(_, row)| row.on.get())
                    .map(|((draft, _), _)| draft.clone())
            })
            .collect::<Vec<_>>();
        if chosen.is_empty() {
            self.form.borrow_mut().refuse("Choose at least one rule.");
            self.redraw(cx);
            return;
        }
        let note = match chosen.len() {
            1 => "Imported 1 highlight rule".to_owned(),
            count => format!("Imported {count} highlight rules"),
        };
        let reply = self.source.import(chosen);
        await_save(self, reply, note, window, cx);
    }
}

impl Saving for HighlightImportDialog {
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

impl EventEmitter<DialogEvent> for HighlightImportDialog {}

impl Render for HighlightImportDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
