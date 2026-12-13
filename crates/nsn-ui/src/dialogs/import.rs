//! The Import dialog, shared by every importer (`docs/11` M2-T16): a preview
//! tree to choose sessions from, a credential profile, progress with Cancel and
//! the results.
//!
//! The file or folder is chosen before the dialog opens, with the toolkit's own
//! chooser, and read by the data source. The dialog creates one session per call
//! so Cancel can end the import after the row that is under way.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, SharedString,
    Subscription, WeakEntity, Window,
};
use nsn_backend::{ImportReport, ImportRow};
use nsn_core::CredentialProfile;
use nsn_import::{Preview, Source};

use super::DialogEvent;
use super::import_results::{counted, results_form};
use super::import_tree::{Entry, layout};
use crate::data_source::DataSource;
use crate::tokens::Theme;
use crate::widgets::{
    Button, ButtonVariant, Checkbox, Control, Field, Form, Modal, ModalEvent, ModalSize, Picker,
    PickerEvent, PickerOption, ProgressBar, Tone,
};

/// The system chooser for an import: one file, or one folder when `folder`.
/// Never both at once, because the Linux portal chooser then accepts folders
/// only.
pub(crate) fn import_prompt(folder: bool) -> gpui::PathPromptOptions {
    gpui::PathPromptOptions {
        files: !folder,
        directories: folder,
        multiple: false,
        prompt: Some("Import".into()),
    }
}

/// Where the dialog is in its steps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportStep {
    /// Choosing sessions and a credential profile.
    Preview,
    /// Creating the sessions, one row at a time.
    Importing,
    /// Showing what was created and what was left out.
    Finished,
}

/// What the steps share between the dialog and its body.
struct State {
    step: ImportStep,
    checked: Vec<bool>,
    queue: VecDeque<ImportRow>,
    total: usize,
    done: usize,
    current: Option<String>,
    stopping: bool,
    stopped: Option<String>,
    report: ImportReport,
}

/// One row of the tree and its checkbox.
struct Row {
    entry: Entry,
    id: SharedString,
    label: SharedString,
    focus: FocusHandle,
}

/// What the body draws from, beside the state.
struct Body {
    state: Rc<RefCell<State>>,
    preview: Rc<Preview>,
    rows: Vec<Row>,
    picker: Entity<Picker>,
    source_name: &'static str,
    path_text: SharedString,
    all_focus: FocusHandle,
    none_focus: FocusHandle,
    dialog: WeakEntity<ImportDialog>,
    theme: Theme,
}

/// What an Import dialog is opened over.
pub struct ImportRequest {
    /// The tool the sessions come from.
    pub source: Source,
    /// The file or folder that was read.
    pub path: PathBuf,
    /// What it holds.
    pub preview: Preview,
    /// The credential profiles to choose a login from.
    pub profiles: Vec<CredentialProfile>,
    /// The folder the sessions go into, or the root.
    pub into_folder: Option<String>,
}

/// The shared Import modal.
pub struct ImportDialog {
    modal: Entity<Modal>,
    body: Rc<Body>,
    data: Rc<dyn DataSource>,
    into_folder: Option<String>,
    profile: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl ImportDialog {
    /// A dialog over what `request` read, creating sessions through `data`.
    /// Every session starts checked.
    pub fn new(
        request: ImportRequest,
        data: Rc<dyn DataSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ImportRequest {
            source,
            path,
            preview,
            profiles,
            into_folder,
        } = request;
        let preview = Rc::new(preview);
        let state = Rc::new(RefCell::new(State {
            step: ImportStep::Preview,
            checked: vec![true; preview.sessions.len()],
            queue: VecDeque::new(),
            total: 0,
            done: 0,
            current: None,
            stopping: false,
            stopped: None,
            report: ImportReport::default(),
        }));
        let rows = tree_rows(&preview, cx);
        let options = std::iter::once(PickerOption::new("", "None"))
            .chain(
                profiles
                    .iter()
                    .map(|profile| PickerOption::new(profile.id.clone(), profile.name.clone())),
            )
            .collect();
        let picker = cx.new(|picker_cx| {
            Picker::new(
                "import-profile",
                "Credential profile",
                options,
                "",
                theme,
                picker_cx,
            )
        });
        let body = Rc::new(Body {
            state: Rc::clone(&state),
            preview: Rc::clone(&preview),
            rows,
            picker: picker.clone(),
            source_name: source.name(),
            path_text: SharedString::from(path.display().to_string()),
            all_focus: cx.focus_handle().tab_stop(true),
            none_focus: cx.focus_handle().tab_stop(true),
            dialog: cx.weak_entity(),
            theme,
        });
        let modal = cx.new(|modal_cx| {
            let drawn = Rc::clone(&body);
            let count = preview.row_count(&all_indexes(&preview));
            let mut modal = Modal::form(
                "import-dialog",
                format!("Import from {}", source.name()),
                "Cancel",
                format!("Import ({count})"),
                move |_window, cx| drawn.form(cx),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Large)
            .with_confirm_keeps_open()
            .with_description("Choose the sessions to import and the login they use")
            .with_action(body.all_focus.clone())
            .with_action(body.none_focus.clone());
            for row in &body.rows {
                modal = modal.with_focusable(row.focus.clone());
            }
            modal = modal.with_focusable(picker.read(modal_cx).focus_handle(modal_cx));
            modal.set_confirm_blocked(count == 0, modal_cx);
            modal
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &modal,
                window,
                |this, _modal, event: &ModalEvent, window, cx| {
                    this.on_modal_event(*event, window, cx);
                },
            ),
            // The help under the picker depends on whether a profile is chosen.
            cx.subscribe_in(
                &body.picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.redraw(cx),
            ),
        ];
        Self {
            modal,
            body,
            data,
            into_folder,
            profile: None,
            _subscriptions: subscriptions,
        }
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

    /// Which step the dialog is in.
    #[must_use]
    pub fn step(&self) -> ImportStep {
        self.body.state.borrow().step
    }

    /// How many sessions are checked.
    #[must_use]
    pub fn selected_count(&self) -> usize {
        self.body
            .state
            .borrow()
            .checked
            .iter()
            .filter(|on| **on)
            .count()
    }

    /// How many sessions Import creates: the checked ones and the jump
    /// sessions they go through.
    #[must_use]
    pub fn import_count(&self) -> usize {
        self.body.preview.row_count(&self.chosen())
    }

    /// The label of every row of the tree: folders, then sessions.
    #[must_use]
    pub fn labels(&self) -> Vec<String> {
        self.body
            .rows
            .iter()
            .map(|row| row.label.to_string())
            .collect()
    }

    /// The credential profile picker.
    #[must_use]
    pub fn profile_picker(&self) -> Entity<Picker> {
        self.body.picker.clone()
    }

    /// How far the import is: rows done, and rows in all.
    #[must_use]
    pub fn progress(&self) -> (usize, usize) {
        let state = self.body.state.borrow();
        (state.done, state.total)
    }

    /// What the import did so far.
    #[must_use]
    pub fn report(&self) -> ImportReport {
        self.body.state.borrow().report.clone()
    }

    /// Check or uncheck the session `index` of the preview, as its checkbox does.
    pub fn set_selected(&self, index: usize, on: bool, cx: &mut Context<Self>) {
        if self.step() != ImportStep::Preview {
            return;
        }
        if let Some(slot) = self.body.state.borrow_mut().checked.get_mut(index) {
            *slot = on;
        }
        self.sync(cx);
    }

    /// Check or uncheck every session, as Select All and Select None do.
    pub fn select_all(&self, on: bool, cx: &mut Context<Self>) {
        if self.step() != ImportStep::Preview {
            return;
        }
        self.body.state.borrow_mut().checked.fill(on);
        self.sync(cx);
    }

    fn chosen(&self) -> Vec<usize> {
        self.body
            .state
            .borrow()
            .checked
            .iter()
            .enumerate()
            .filter_map(|(index, on)| on.then_some(index))
            .collect()
    }

    /// The tree row `at` was clicked: a folder flips all it holds.
    fn toggle_row(&self, at: usize, cx: &mut Context<Self>) {
        let Some(row) = self.body.rows.get(at) else {
            return;
        };
        {
            let mut state = self.body.state.borrow_mut();
            match &row.entry {
                Entry::Session { index, .. } => {
                    if let Some(slot) = state.checked.get_mut(*index) {
                        *slot = !*slot;
                    }
                }
                Entry::Folder { sessions, .. } => {
                    let all = sessions.iter().all(|index| state.checked[*index]);
                    for index in sessions {
                        state.checked[*index] = !all;
                    }
                }
            }
        }
        self.sync(cx);
    }

    /// Show the choice in the Import button, and block it when nothing is chosen.
    fn sync(&self, cx: &mut Context<Self>) {
        let count = self.import_count();
        self.modal.update(cx, |modal, modal_cx| {
            modal.set_buttons("Cancel", Some(format!("Import ({count})").into()), modal_cx);
            modal.set_confirm_blocked(count == 0, modal_cx);
        });
        cx.notify();
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match (event, self.step()) {
            (ModalEvent::Confirmed, ImportStep::Preview) => self.start(window, cx),
            (ModalEvent::Dismissed, ImportStep::Importing) => self.request_stop(cx),
            (ModalEvent::Dismissed | ModalEvent::Closed, _) => cx.emit(self.outcome()),
            (ModalEvent::Confirmed, _) => {}
        }
    }

    fn outcome(&self) -> DialogEvent {
        let state = self.body.state.borrow();
        let report = &state.report;
        if report.sessions_created == 0 && report.folders_created == 0 {
            return DialogEvent::Cancelled;
        }
        DialogEvent::Answered {
            note: Some(format!(
                "Imported {} and {}",
                counted(report.sessions_created, "session"),
                counted(report.folders_created, "folder"),
            )),
        }
    }

    /// Start creating the sessions that are checked, with the profile chosen.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step() != ImportStep::Preview {
            return;
        }
        let rows = self.body.preview.rows(&self.chosen());
        if rows.is_empty() {
            return;
        }
        let profile = self.body.picker.read(cx).selected().to_owned();
        self.profile = (!profile.is_empty()).then_some(profile);
        {
            let mut state = self.body.state.borrow_mut();
            state.step = ImportStep::Importing;
            state.total = rows.len();
            state.queue = rows.into();
        }
        self.modal.update(cx, |modal, modal_cx| {
            modal.set_focusables([], modal_cx);
            modal.set_body_actions([], modal_cx);
            modal.set_description(None, modal_cx);
            modal.set_buttons("Cancel", None, modal_cx);
            modal.set_dismiss_keeps_open(true, modal_cx);
            modal.refocus(window, modal_cx);
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(Some(reply)) = this.update(cx, ImportDialog::begin_row) else {
                    break;
                };
                let outcome = reply.await;
                if this
                    .update(cx, |dialog, dialog_cx| {
                        dialog.finish_row(outcome, dialog_cx);
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update_in(cx, |dialog, window, dialog_cx| {
                dialog.complete(window, dialog_cx);
            });
        })
        .detach();
    }

    /// The next row's call, or none when the import is stopping or done.
    fn begin_row(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<crate::sessions_source::SourceReply<ImportReport>> {
        let row = {
            let mut state = self.body.state.borrow_mut();
            if state.stopping {
                return None;
            }
            let row = state.queue.pop_front()?;
            state.current = Some(row.name.clone());
            row
        };
        self.redraw(cx);
        Some(
            self.data
                .import_rows(vec![row], self.into_folder.clone(), self.profile.clone()),
        )
    }

    fn finish_row(
        &mut self,
        outcome: Result<
            Result<ImportReport, crate::sessions_source::SourceFailure>,
            tokio::sync::oneshot::error::RecvError,
        >,
        cx: &mut Context<Self>,
    ) {
        {
            let mut state = self.body.state.borrow_mut();
            state.done += 1;
            match outcome {
                Ok(Ok(report)) => {
                    state.report.sessions_created += report.sessions_created;
                    state.report.folders_created += report.folders_created;
                    state.report.warnings.extend(report.warnings);
                }
                Ok(Err(failure)) => {
                    state.stopping = true;
                    state.stopped = Some(failure.text);
                }
                Err(_) => {
                    state.stopping = true;
                    state.stopped = Some("The import did not answer.".to_owned());
                }
            }
        }
        self.redraw(cx);
    }

    /// Ask the import to stop after the row that is under way. Sessions
    /// already created stay.
    pub fn request_stop(&mut self, cx: &mut Context<Self>) {
        {
            let mut state = self.body.state.borrow_mut();
            if state.step != ImportStep::Importing || state.stopping {
                return;
            }
            state.stopping = true;
        }
        self.modal.update(cx, |modal, modal_cx| {
            modal.set_buttons("Stopping\u{2026}", None, modal_cx);
            modal.set_busy(true, modal_cx);
        });
        self.redraw(cx);
    }

    /// The last row ended: show the results.
    fn complete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        {
            let mut state = self.body.state.borrow_mut();
            let mut warnings = self.body.preview.warnings.clone();
            if state.stopping {
                warnings.push(match &state.stopped {
                    Some(text) => format!(
                        "The import stopped after {} of {} sessions: {text}",
                        state.done, state.total
                    ),
                    None => format!(
                        "The import was cancelled after {} of {} sessions",
                        state.done, state.total
                    ),
                });
            }
            warnings.append(&mut state.report.warnings);
            state.report.warnings = warnings;
            state.step = ImportStep::Finished;
            state.current = None;
        }
        self.modal.update(cx, |modal, modal_cx| {
            modal.set_busy(false, modal_cx);
            modal.set_description(None, modal_cx);
            modal.set_dismiss_keeps_open(false, modal_cx);
            modal.set_buttons("Close", None, modal_cx);
            modal.refocus(window, modal_cx);
        });
        cx.notify();
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

fn all_indexes(preview: &Preview) -> Vec<usize> {
    (0..preview.sessions.len()).collect()
}

/// The rows of the tree, each with its checkbox's focus handle.
fn tree_rows(preview: &Preview, cx: &mut Context<ImportDialog>) -> Vec<Row> {
    layout(preview)
        .into_iter()
        .enumerate()
        .map(|(at, entry)| {
            let label = match &entry {
                Entry::Folder { name, sessions, .. } => {
                    format!("{name} ({})", sessions.len())
                }
                Entry::Session { index, .. } => session_label(preview, *index),
            };
            Row {
                entry,
                id: SharedString::from(format!("import-row-{at}")),
                label: SharedString::from(label),
                focus: cx.focus_handle().tab_stop(true),
            }
        })
        .collect()
}

/// `name`, what it connects to, and the session it goes through.
fn session_label(preview: &Preview, index: usize) -> String {
    let session = &preview.sessions[index];
    let mut label = format!("{} \u{b7} {}", session.name, session.target.describe());
    if let Some(jump) = session.jump.and_then(|jump| preview.sessions.get(jump)) {
        label = format!("{label} \u{b7} through {}", jump.name);
    }
    label
}

impl Body {
    /// The body of the current step.
    fn form(&self, cx: &gpui::App) -> Form {
        let state = self.state.borrow();
        match state.step {
            ImportStep::Preview => self.choose_form(&state, cx),
            ImportStep::Importing => self.progress_form(&state),
            ImportStep::Finished => results_form(&state.report),
        }
    }

    fn progress_form(&self, state: &State) -> Form {
        let text = match (&state.current, state.stopping) {
            (_, true) => format!(
                "Stopping after the current session: {} of {} done",
                state.done, state.total
            ),
            (Some(name), false) => format!(
                "Importing {} of {}: {name}",
                (state.done + 1).min(state.total),
                state.total
            ),
            (None, false) => format!("Starting: {} sessions", state.total),
        };
        // Thousandths: a progress bar needs no more.
        let fraction = (state.total > 0).then(|| {
            let thousandths = state.done.saturating_mul(1000) / state.total;
            f32::from(u16::try_from(thousandths).unwrap_or(1000)) / 1000.
        });
        Form::new()
            .status("import-progress-text", Tone::Muted, text)
            .custom(ProgressBar::new(
                "import-progress",
                "Import progress",
                fraction,
                self.theme,
            ))
    }

    fn choose_form(&self, state: &State, cx: &gpui::App) -> Form {
        let chosen = state.checked.iter().filter(|on| **on).count();
        let rows = self.preview.row_count(
            &state
                .checked
                .iter()
                .enumerate()
                .filter_map(|(index, on)| on.then_some(index))
                .collect::<Vec<_>>(),
        );
        let mut form = Form::new().help(format!(
            "{} sessions found in {}",
            self.preview.sessions.len(),
            self.path_text
        ));
        for warning in &self.preview.warnings {
            form = form.toned(Tone::Warning, warning.clone());
        }
        let (all, none) = (self.dialog.clone(), self.dialog.clone());
        form = form.columns([
            Form::new().custom(self.pick_button(
                "import-select-all",
                "Select All",
                &self.all_focus,
                all,
                true,
            )),
            Form::new().custom(self.pick_button(
                "import-select-none",
                "Select None",
                &self.none_focus,
                none,
                false,
            )),
        ]);
        let mut tree = Form::new();
        for (at, row) in self.rows.iter().enumerate() {
            let (depth, on) = match &row.entry {
                Entry::Session { index, depth } => (*depth, state.checked[*index]),
                Entry::Folder {
                    depth, sessions, ..
                } => (*depth, sessions.iter().all(|index| state.checked[*index])),
            };
            let dialog = self.dialog.clone();
            tree = tree.checkbox(
                Checkbox::new(
                    row.id.clone(),
                    row.label.clone(),
                    on,
                    &row.focus,
                    move |_window, cx| {
                        let _ =
                            dialog.update(cx, |dialog, dialog_cx| dialog.toggle_row(at, dialog_cx));
                    },
                )
                .indent(depth),
            );
        }
        form = form.section(Some(format!("From {}", self.source_name)), tree);
        let mut count = format!("{} selected", counted(chosen, "session"));
        if rows > chosen {
            count = format!(
                "{count}, with {} they go through",
                counted(rows - chosen, "jump session")
            );
        }
        let help = if self.picker.read(cx).selected().is_empty() {
            "Without a profile, each session asks for its login when it connects. A login saved in the other tool is never read."
        } else {
            "The login of every imported session. A login saved in the other tool is never read."
        };
        form.status("import-selected", Tone::Muted, count).field(
            Field::new("Credential profile", Control::Picker(self.picker.clone())).help(help),
        )
    }

    fn pick_button(
        &self,
        id: &'static str,
        label: &'static str,
        focus: &FocusHandle,
        dialog: WeakEntity<ImportDialog>,
        on: bool,
    ) -> Button {
        Button::new(id, label, self.theme)
            .variant(ButtonVariant::Secondary)
            .focus(focus)
            .on_click(move |_event, _window, cx| {
                let _ = dialog.update(cx, |dialog, dialog_cx| dialog.select_all(on, dialog_cx));
            })
    }
}

impl EventEmitter<DialogEvent> for ImportDialog {}

impl Render for ImportDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::import_prompt;

    #[test]
    fn an_import_chooser_never_asks_for_files_and_folders_at_once() {
        let file = import_prompt(false);
        assert!(file.files && !file.directories);
        let folder = import_prompt(true);
        assert!(!folder.files && folder.directories);
        assert!(!file.multiple && !folder.multiple);
    }
}
