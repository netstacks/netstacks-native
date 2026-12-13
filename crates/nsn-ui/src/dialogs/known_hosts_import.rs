//! Import from `known_hosts`… (`docs/11` M2-T16): the file to read, then what
//! was trusted. The file is only read, never written (`docs/03` §5.1).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    PathPromptOptions, Render, Subscription, WeakEntity, Window,
};

use super::DialogEvent;
use super::form::{FormState, field};
use super::import_results::{counted, known_hosts_form};
use crate::host_key_source::{HostKeySource, KnownHostsOutcome};
use crate::tokens::Theme;
use crate::widgets::{
    Button, ButtonVariant, Field, Form, Modal, ModalEvent, ModalSize, TextField, TextFieldEvent,
    Tone,
};

/// The label of the path field, which a refusal names.
const PATH: &str = "known_hosts file";
/// What the path field starts with: OpenSSH's own file, expanded on import.
const DEFAULT_PATH: &str = "~/.ssh/known_hosts";

/// Where the dialog is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KnownHostsStep {
    /// Asking which file to read.
    Choose,
    /// Reading it and trusting its keys.
    Importing,
    /// Showing what was trusted.
    Finished,
}

struct State {
    step: KnownHostsStep,
    form: FormState,
    outcome: Option<KnownHostsOutcome>,
}

/// The modal behind Settings > Trusted Hosts > Import from `known_hosts`….
pub struct KnownHostsImportDialog {
    modal: Entity<Modal>,
    path: Entity<TextField>,
    state: Rc<RefCell<State>>,
    source: Rc<dyn HostKeySource>,
    _subscriptions: Vec<Subscription>,
}

impl KnownHostsImportDialog {
    /// A dialog with OpenSSH's own file, `~/.ssh/known_hosts`, in the path field.
    pub fn new(
        source: Rc<dyn HostKeySource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = Rc::new(RefCell::new(State {
            step: KnownHostsStep::Choose,
            form: FormState::default(),
            outcome: None,
        }));
        let path = field("known-hosts-path", PATH, "~/.ssh/known_hosts", theme, cx);
        path.update(cx, |path, path_cx| path.set_text(DEFAULT_PATH, path_cx));
        let browse_focus = cx.focus_handle().tab_stop(true);
        let body = (
            Rc::clone(&state),
            path.clone(),
            browse_focus.clone(),
            cx.weak_entity(),
        );
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "known-hosts-import",
                "Import from known_hosts",
                "Cancel",
                "Import",
                move |_window, _cx| {
                    let (state, path, browse_focus, dialog) = &body;
                    body_form(&state.borrow(), path, browse_focus, dialog, theme)
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description(
                "Trust the host keys of an OpenSSH known_hosts file. The file is only read.",
            )
            .with_confirm_keeps_open()
            .with_focusable(path.read(modal_cx).focus_handle(modal_cx))
            .with_action(browse_focus.clone())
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
                &path,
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
            path,
            state,
            source,
            _subscriptions: subscriptions,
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

    /// The path field.
    #[must_use]
    pub fn path_field(&self) -> Entity<TextField> {
        self.path.clone()
    }

    /// Which step the dialog is in.
    #[must_use]
    pub fn step(&self) -> KnownHostsStep {
        self.state.borrow().step
    }

    /// What the import did, once it has.
    #[must_use]
    pub fn outcome(&self) -> Option<KnownHostsOutcome> {
        self.state.borrow().outcome.clone()
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.state.borrow().form.error.clone()
    }

    fn edited(&self, cx: &mut Context<Self>) {
        if self.state.borrow_mut().form.clear_error() {
            self.redraw(cx);
        }
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }

    /// Ask for a file with the toolkit's chooser and put it in the path field.
    pub fn browse(&self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(file) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |dialog, dialog_cx| {
                dialog.path.update(dialog_cx, |path, path_cx| {
                    path.set_text(&file.display().to_string(), path_cx);
                });
                dialog.edited(dialog_cx);
            });
        })
        .detach();
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => cx.emit(self.ending()),
        }
    }

    fn ending(&self) -> DialogEvent {
        match &self.state.borrow().outcome {
            Some(outcome) if outcome.added > 0 => DialogEvent::Answered {
                note: Some(format!("Trusted {}", counted(outcome.added, "host key"))),
            },
            _ => DialogEvent::Cancelled,
        }
    }

    /// Read the file in the path field and trust its keys.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step() != KnownHostsStep::Choose {
            return;
        }
        let text = self.path.read(cx).text().trim().to_owned();
        if text.is_empty() {
            self.path
                .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            self.state
                .borrow_mut()
                .form
                .refuse_field(PATH, "Choose the file to import.");
            self.redraw(cx);
            return;
        }
        let path = match text.strip_prefix("~/") {
            Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
            None => PathBuf::from(&text),
        };
        {
            let mut state = self.state.borrow_mut();
            state.step = KnownHostsStep::Importing;
            state.form.clear_error();
        }
        self.modal
            .update(cx, |modal, modal_cx| modal.set_busy(true, modal_cx));
        let reply = self.source.import_known_hosts(&path);
        self.redraw(cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |dialog, window, dialog_cx| {
                dialog.finish(outcome, window, dialog_cx);
            });
        })
        .detach();
    }

    fn finish(
        &mut self,
        outcome: Result<
            Result<KnownHostsOutcome, crate::sessions_source::SourceFailure>,
            tokio::sync::oneshot::error::RecvError,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_busy(false, modal_cx));
        match outcome {
            Ok(Ok(outcome)) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.step = KnownHostsStep::Finished;
                    state.outcome = Some(outcome);
                }
                self.modal.update(cx, |modal, modal_cx| {
                    modal.set_focusables([], modal_cx);
                    modal.set_body_actions([], modal_cx);
                    modal.set_buttons("Close", None, modal_cx);
                    modal.refocus(window, modal_cx);
                });
            }
            failed => {
                let text = match failed {
                    Ok(Err(failure)) => failure.text,
                    _ => "The import did not answer.".to_owned(),
                };
                let mut state = self.state.borrow_mut();
                state.step = KnownHostsStep::Choose;
                state.form.refuse_field(PATH, text);
            }
        }
        self.redraw(cx);
    }
}

fn body_form(
    state: &State,
    path: &Entity<TextField>,
    browse_focus: &FocusHandle,
    dialog: &WeakEntity<KnownHostsImportDialog>,
    theme: Theme,
) -> Form {
    if let (KnownHostsStep::Finished, Some(outcome)) = (state.step, &state.outcome) {
        return known_hosts_form(outcome);
    }
    let browser = dialog.clone();
    let busy = state.step == KnownHostsStep::Importing;
    let form = Form::new()
        .error(state.form.form_error())
        .field(
            Field::new(PATH, path.clone())
                .help("Plain hosts and [host]:port entries are imported. Hashed hosts are skipped and counted.")
                .error(state.form.field_error(PATH))
                .accessory(
                    Button::new("known-hosts-browse", "Browse\u{2026}", theme)
                        .variant(ButtonVariant::Secondary)
                        .focus(browse_focus)
                        .enabled(!busy)
                        .on_click(move |_event, window, cx| {
                            let _ = browser.update(cx, |dialog, dialog_cx| {
                                dialog.browse(window, dialog_cx);
                            });
                        }),
                ),
        );
    if busy {
        form.status("known-hosts-busy", Tone::Muted, "Reading the file\u{2026}")
    } else {
        form
    }
}

impl EventEmitter<DialogEvent> for KnownHostsImportDialog {}

impl Render for KnownHostsImportDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
