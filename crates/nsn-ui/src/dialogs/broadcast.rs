//! Broadcast Command's two modals (`docs/06` §6, `docs/11` M2-T12): the one
//! that asks for the command and its timeout, and the one that shows what
//! each target answered.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    AppContext, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    Render, SharedString, Subscription, Window,
};
use nsn_core::{BulkEvent, BulkOutcome, BulkResult};

use super::DialogEvent;
use super::form::{FormState, SharedForm};
use crate::broadcast::{self, Report, Skipped};
use crate::bulk_source::BulkSource;
use crate::tokens::Theme;
use crate::widgets::{
    Button, ButtonVariant, Field, Form, IconName, Modal, ModalEvent, ModalSize, Picker,
    PickerEvent, PickerOption, ResultRow, ResultRows, TextArea, TextAreaEvent, Tone,
};

/// The label of the command field, which a refusal names.
const COMMAND: &str = "Command";

/// What Execute asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BroadcastDraft {
    /// The command line, as typed.
    pub command: String,
    /// How long one target may take, in seconds.
    pub timeout_secs: u64,
}

/// The modal **Broadcast Command…** opens: the targets, the command and the
/// timeout. Execute (or Ctrl+Enter, ⌘Enter on macOS) hands the
/// [`BroadcastDraft`] to the shell, which checks it before anything is sent.
pub struct BroadcastDialog {
    modal: Entity<Modal>,
    command: Entity<TextArea>,
    timeout: Entity<Picker>,
    targets: Vec<(String, String)>,
    form: SharedForm,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl BroadcastDialog {
    /// Build the dialog for `targets` (saved-session id and name). `command`
    /// and `timeout_secs` prefill the fields.
    pub fn new(
        targets: Vec<(String, String)>,
        command: &str,
        timeout_secs: u64,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let area = command_area(command, theme, cx);
        let timeout = timeout_picker(timeout_secs, theme, cx);
        let names = targets
            .iter()
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>();
        let (body_form, body_area, body_timeout) =
            (Rc::clone(&form), area.clone(), timeout.clone());
        let this = cx.weak_entity();
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "broadcast-command-dialog",
                broadcast::dialog_title(names.len()),
                "Cancel",
                "Execute",
                move |_window, _cx| {
                    let form = body_form.borrow();
                    let (shown, more) = broadcast::listing(&names);
                    let mut body = Form::new()
                        .error(form.form_error())
                        .help("Runs on each SSH session over its own connection:");
                    for line in shown {
                        body = body.text(SharedString::from(line));
                    }
                    if let Some(more) = more {
                        body = body.toned(Tone::Muted, more);
                    }
                    body.field(
                        Field::new(COMMAND, body_area.clone())
                            .help("Ctrl+Enter (Cmd+Enter on macOS) runs it.")
                            .error(form.field_error(COMMAND)),
                    )
                    .field(Field::new("Timeout", body_timeout.clone()))
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_confirm_keeps_open()
            .with_description("Runs one command on every selected session and collects the output")
            .with_focusable(area.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(timeout.read(modal_cx).focus_handle(modal_cx))
            .with_key_handler(move |event, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if event.keystroke.key != "enter" || !modifiers.secondary(cx) {
                    return false;
                }
                // The modal is being updated while it calls this, so submit after it.
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    let _ = this.update(cx, |dialog, dialog_cx| dialog.submit(window, dialog_cx));
                });
                true
            })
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
                &timeout,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
            ),
            cx.subscribe_in(
                &area,
                window,
                |this, _area, event: &TextAreaEvent, _window, cx| {
                    if *event == TextAreaEvent::Changed {
                        this.edited(cx);
                    }
                },
            ),
        ];
        Self {
            modal,
            command: area,
            timeout,
            targets,
            form,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the command focused. `opener` gets focus back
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

    /// The command area.
    #[must_use]
    pub fn command_area(&self) -> Entity<TextArea> {
        self.command.clone()
    }

    /// The saved sessions the command goes to, as id and name.
    #[must_use]
    pub fn targets(&self) -> &[(String, String)] {
        &self.targets
    }

    /// The refusal text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// The lines that name the targets: the first five, then "+n more".
    #[must_use]
    pub fn listing(&self) -> (Vec<String>, Option<String>) {
        let names = self
            .targets
            .iter()
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>();
        broadcast::listing(&names)
    }

    /// Check the command and hand it to the shell.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.command.read(cx).text().trim().to_owned();
        if command.is_empty() {
            self.command
                .update(cx, |area, area_cx| area.set_invalid(true, area_cx));
            self.form
                .borrow_mut()
                .refuse_field(COMMAND, "Enter a command to run.");
            self.redraw(cx);
            return;
        }
        let timeout_secs = self
            .timeout
            .read(cx)
            .selected()
            .parse()
            .unwrap_or(broadcast::DEFAULT_TIMEOUT);
        self.outcome = Some(DialogEvent::Broadcast(BroadcastDraft {
            command,
            timeout_secs,
        }));
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error() {
            self.command
                .update(cx, |area, area_cx| area.set_invalid(false, area_cx));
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

impl EventEmitter<DialogEvent> for BroadcastDialog {}

impl Render for BroadcastDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

fn command_area(
    command: &str,
    theme: Theme,
    cx: &mut Context<BroadcastDialog>,
) -> Entity<TextArea> {
    let area = cx.new(|area_cx| {
        TextArea::new("broadcast-command", COMMAND, "show version", theme, area_cx)
            .with_monospace(true)
            .with_rows(4)
    });
    area.update(cx, |area, area_cx| area.set_text(command, area_cx));
    area
}

fn timeout_picker(
    timeout_secs: u64,
    theme: Theme,
    cx: &mut Context<BroadcastDialog>,
) -> Entity<Picker> {
    cx.new(|picker_cx| {
        Picker::new(
            "broadcast-timeout",
            "Timeout",
            broadcast::TIMEOUTS
                .iter()
                .map(|seconds| PickerOption::new(seconds.to_string(), format!("{seconds} s")))
                .collect(),
            &timeout_secs.to_string(),
            theme,
            picker_cx,
        )
    })
}

/// What a broadcast that is about to run tells its results modal.
#[derive(Clone, Debug)]
pub struct BroadcastRun {
    /// The modal's title.
    pub title: String,
    /// The command line that runs.
    pub command: String,
    /// When it runs, as ISO 8601 UTC, for the export.
    pub executed: String,
    /// How many targets it was asked of.
    pub total: usize,
}

/// What the results modal shows and keeps.
struct Results {
    report: Report,
    /// How many targets were asked, to say how many are still running.
    total: usize,
    /// The results whose rows are open, by position.
    open: HashSet<usize>,
    running: bool,
    /// Why the run did not start, or how an export ended.
    note: Option<String>,
}

/// The modal that follows Execute: a row for every target as it finishes, to
/// open for the output, with **Copy All** and **Export Results…**. Closing it
/// stops the targets still running.
pub struct BroadcastResultsDialog {
    modal: Entity<Modal>,
    state: Rc<RefCell<Results>>,
    source: Rc<dyn BulkSource>,
    _subscription: Subscription,
}

impl BroadcastResultsDialog {
    /// The modal for the broadcast `run` describes. `source` writes the
    /// export.
    pub fn new(
        run: BroadcastRun,
        source: Rc<dyn BulkSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let BroadcastRun {
            title,
            command,
            executed,
            total,
        } = run;
        let state = Rc::new(RefCell::new(Results {
            report: Report {
                command,
                executed,
                results: Vec::new(),
                held: Vec::new(),
                excluded: Vec::new(),
            },
            total,
            open: HashSet::new(),
            running: true,
            note: None,
        }));
        let copy_focus = cx.focus_handle().tab_stop(true);
        let export_focus = cx.focus_handle().tab_stop(true);
        let (body_state, this) = (Rc::clone(&state), cx.weak_entity());
        let (copy_body, export_body) = (copy_focus.clone(), export_focus.clone());
        let modal = cx.new(|modal_cx| {
            Modal::new(
                "broadcast-results",
                title,
                "Close",
                move |_window, _cx| {
                    results_body(&body_state.borrow(), &this, &copy_body, &export_body, theme)
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Large)
            .with_description("What each session answered")
            .with_action(copy_focus)
            .with_action(export_focus)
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
            state,
            source,
            _subscription: subscription,
        }
    }

    /// Show the modal. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// What has happened so far.
    #[must_use]
    pub fn report(&self) -> Report {
        self.state.borrow().report.clone()
    }

    /// Whether targets are still running.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.state.borrow().running
    }

    /// The note under the rows: why the run did not start, or how Copy All or
    /// an export ended.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        self.state.borrow().note.clone()
    }

    /// The rows the modal shows, one for each finished target.
    #[must_use]
    pub fn rows(&self) -> Vec<ResultRow> {
        rows_of(&self.state.borrow())
    }

    /// Whether the row at `index` shows its output.
    #[must_use]
    pub fn is_open(&self, index: usize) -> bool {
        self.state.borrow().open.contains(&index)
    }

    /// One more thing happened to a target.
    pub fn push(&mut self, event: BulkEvent, cx: &mut Context<Self>) {
        {
            let mut state = self.state.borrow_mut();
            match event {
                BulkEvent::Excluded { name, reason, .. } => {
                    state.report.excluded.push(Skipped { name, reason });
                }
                BulkEvent::Held { name, reason, .. } => {
                    state.report.held.push(Skipped { name, reason });
                }
                BulkEvent::Finished(result) => state.report.results.push(result),
            }
        }
        self.redraw(cx);
    }

    /// Every target has ended.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        self.state.borrow_mut().running = false;
        self.redraw(cx);
    }

    /// The run could not start, for `text`.
    pub fn fail(&mut self, text: String, cx: &mut Context<Self>) {
        {
            let mut state = self.state.borrow_mut();
            state.running = false;
            state.note = Some(text);
        }
        self.redraw(cx);
    }

    /// Open or close the row at `index`.
    pub fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        {
            let mut state = self.state.borrow_mut();
            if !state.open.remove(&index) {
                state.open.insert(index);
            }
        }
        self.redraw(cx);
    }

    /// Put every target's output on the clipboard.
    pub fn copy_all(&mut self, cx: &mut Context<Self>) {
        let report = self.report();
        cx.write_to_clipboard(ClipboardItem::new_string(report.copy_all()));
        let count = report.results.len();
        self.state.borrow_mut().note = Some(format!(
            "Copied {count} result{} to the clipboard",
            if count == 1 { "" } else { "s" }
        ));
        self.redraw(cx);
    }

    /// Ask where to save the results, then write them as Markdown.
    pub fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = std::env::home_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some("broadcast-results.md"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |dialog, dialog_cx| dialog.export_to(&path, dialog_cx));
        })
        .detach();
    }

    /// Write the results to `path` as Markdown, on the runtime.
    pub fn export_to(&mut self, path: &Path, cx: &mut Context<Self>) {
        let reply = self.source.export(path, self.report().markdown());
        let shown = path.display().to_string();
        cx.spawn(async move |this, cx| {
            let note = match reply.await {
                Ok(Ok(())) => format!("Exported the results to {shown}"),
                Ok(Err(failure)) => failure.text,
                Err(_) => "The results file was not written.".to_owned(),
            };
            let _ = this.update(cx, |dialog, dialog_cx| {
                dialog.state.borrow_mut().note = Some(note);
                dialog.redraw(dialog_cx);
            });
        })
        .detach();
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

impl EventEmitter<DialogEvent> for BroadcastResultsDialog {}

impl Render for BroadcastResultsDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

/// The icon that says how a target ended.
const fn icon_for(outcome: &BulkOutcome) -> IconName {
    match outcome {
        BulkOutcome::Success => IconName::Ok,
        BulkOutcome::Error(_) => IconName::Error,
        BulkOutcome::Timeout => IconName::History,
        BulkOutcome::AuthFailed => IconName::Lock,
    }
}

fn row_for(result: &BulkResult, expanded: bool) -> ResultRow {
    let body = if !result.output.is_empty() {
        result.output.trim_end().to_owned()
    } else if let BulkOutcome::Error(text) = &result.outcome {
        text.clone()
    } else if result.outcome == BulkOutcome::Success {
        "No output".to_owned()
    } else {
        broadcast::status_label(&result.outcome).to_owned()
    };
    ResultRow {
        icon: icon_for(&result.outcome),
        title: SharedString::from(format!("{} ({})", result.name, result.host)),
        status: SharedString::from(broadcast::status_label(&result.outcome)),
        body: SharedString::from(body),
        expanded,
    }
}

fn results_body(
    state: &Results,
    dialog: &gpui::WeakEntity<BroadcastResultsDialog>,
    copy_focus: &FocusHandle,
    export_focus: &FocusHandle,
    theme: Theme,
) -> Form {
    let (ok, failed) = state.report.counts();
    let finished = state.report.results.len();
    let skipped = state.report.held.len() + state.report.excluded.len();
    let progress = if state.running {
        format!(
            "{} of {} finished",
            finished + skipped,
            state.total.max(finished + skipped)
        )
    } else {
        format!("{ok} succeeded, {failed} failed")
    };
    let mut body = Form::new().status("broadcast-progress", Tone::Muted, progress);
    let rows = rows_of(state);
    if !rows.is_empty() {
        let toggler = dialog.clone();
        body = body.custom(ResultRows::new("broadcast-rows", rows, theme).on_toggle(
            move |index, _window, cx| {
                let _ = toggler.update(cx, |dialog, dialog_cx| dialog.toggle(index, dialog_cx));
            },
        ));
    }
    for (heading, list) in [
        (
            "Held by Session Guard, nothing was sent:",
            &state.report.held,
        ),
        ("Left out:", &state.report.excluded),
    ] {
        if list.is_empty() {
            continue;
        }
        body = body.help(heading);
        for target in list {
            body = body.toned(
                Tone::Warning,
                format!("\u{2022} {}: {}", target.name, target.reason),
            );
        }
    }
    if let Some(note) = &state.note {
        body = body.status("broadcast-note", Tone::Muted, note.clone());
    }
    let (copier, exporter) = (dialog.clone(), dialog.clone());
    let enabled = !state.report.results.is_empty();
    body.columns([
        Form::new().custom(
            Button::new("broadcast-copy-all", "Copy All", theme)
                .variant(ButtonVariant::Secondary)
                .focus(copy_focus)
                .enabled(enabled)
                .on_click(move |_event, _window, cx| {
                    let _ = copier.update(cx, BroadcastResultsDialog::copy_all);
                }),
        ),
        Form::new().custom(
            Button::new("broadcast-export", "Export Results\u{2026}", theme)
                .variant(ButtonVariant::Secondary)
                .focus(export_focus)
                .enabled(enabled)
                .on_click(move |_event, window, cx| {
                    let _ = exporter.update(cx, |dialog, dialog_cx| {
                        dialog.export(window, dialog_cx);
                    });
                }),
        ),
    ])
}

fn rows_of(state: &Results) -> Vec<ResultRow> {
    state
        .report
        .results
        .iter()
        .enumerate()
        .map(|(index, result)| row_for(result, state.open.contains(&index)))
        .collect()
}
