//! Settings > Session logs (`docs/11` M2-T11): the directory, format and
//! timestamps of new logs (the registry's own rows, above), then every log
//! file in the directory with its date and size, a filter by name or date,
//! and per row Open, Export… and Delete….

use std::path::Path;

use gpui::{App, AppContext, Context, Entity, SharedString, Window};
use nsn_core::LogFile;

use super::{Hosted, HostedDialog, SettingsWindow};
use crate::settings::keys;
use crate::shell::{format_bytes, format_date};
use crate::widgets::{Button, ButtonVariant, Field, Form, Modal, ModalEvent, TextField, Tone};

/// Whether `log` matches the lower-case `filter` by name or date.
fn matches(log: &LogFile, filter: &str) -> bool {
    filter.is_empty()
        || log.name.to_lowercase().contains(filter)
        || format_date(log.modified_at).to_lowercase().contains(filter)
}

/// What a row says under the name: when, how big.
fn row_detail(log: &LogFile) -> String {
    format!(
        "{} · {}",
        format_date(log.modified_at),
        format_bytes(u64::try_from(log.size_bytes).unwrap_or(0))
    )
}

impl SettingsWindow {
    /// The session log files as last read.
    #[must_use]
    pub fn session_logs(&self) -> &[LogFile] {
        &self.session_logs
    }

    /// The field that narrows the Session logs list.
    #[must_use]
    pub fn session_log_filter(&self) -> Entity<TextField> {
        self.session_log_filter.clone()
    }

    /// The log files under the registry rows: a filter and one row per file,
    /// each with Open, Export… and Delete….
    pub(super) fn session_logs_extras(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        let mut rows = Form::new();
        if self.session_logs.is_empty() {
            rows = rows.status(
                "settings-no-session-logs",
                Tone::Muted,
                "No session logs yet. Choose Start Session Log… in a terminal's menu; the log is listed here.",
            );
            return form.section(Some("Log files"), rows);
        }
        rows = rows.field(Field::new("Filter", self.session_log_filter.clone()));
        let filter = self
            .session_log_filter
            .read(cx)
            .text()
            .trim()
            .to_lowercase();
        let shown = self
            .session_logs
            .iter()
            .filter(|log| matches(log, &filter))
            .cloned()
            .collect::<Vec<_>>();
        if shown.is_empty() {
            rows = rows.status(
                "settings-no-session-log-match",
                Tone::Muted,
                "No log matches the filter.",
            );
        }
        for log in shown {
            rows = rows.field(self.session_log_row(&log, cx));
        }
        form.section(Some("Log files"), rows)
    }

    /// One row of the list: the name with Open, Export… and Delete….
    fn session_log_row(&mut self, log: &LogFile, cx: &mut Context<Self>) -> Field {
        let theme = self.theme;
        let name = log.name.clone();
        let path = log.path.clone();
        let (export, delete) = (log.clone(), log.clone());
        let button = |key: &'static str, label: &'static str, accessible: String| {
            Button::labelled(
                SharedString::from(format!("session-log-{key}-{name}")),
                label,
                accessible,
                theme,
            )
        };
        Field::row(log.name.clone())
            .help(row_detail(log))
            .accessory(
                button(
                    "open",
                    "Open",
                    format!("Open {} with the system's app", log.name),
                )
                .on_click(cx.listener(move |_this, _event, _window, cx| {
                    cx.open_with_system(Path::new(&path));
                })),
            )
            .accessory(
                button("export", "Export…", format!("Export {}", log.name)).on_click(cx.listener(
                    move |this, _event, window, cx| {
                        this.export_session_log(&export, window, cx);
                    },
                )),
            )
            .accessory(
                button("delete", "Delete…", format!("Delete {}", log.name))
                    .variant(ButtonVariant::Danger)
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.confirm_delete_session_log(&delete, window, cx);
                    })),
            )
    }

    /// The directory the page lists and works in: the setting's, or the
    /// backend's default when it is empty.
    fn log_directory(&self, cx: &App) -> Option<String> {
        let settings = self.model.read(cx).settings();
        let directory = settings.text(keys::SESSION_LOGS_DIRECTORY);
        (!directory.is_empty()).then_some(directory)
    }

    /// Read the log files again, from the directory the setting names.
    pub(super) fn reload_session_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.session_logs.clone() else {
            return;
        };
        let directory = self.log_directory(cx);
        let reply = source.files(directory.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Ok(logs)) => this.session_logs = logs,
                    Ok(Err(failure)) => this.list_error = Some(failure.text),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask where to save a copy of the log, then copy it.
    fn export_session_log(&mut self, log: &LogFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.session_logs.clone() else {
            return;
        };
        let (name, directory) = (log.name.clone(), self.log_directory(cx));
        let start = std::env::home_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let outcome = source.export(directory.as_deref(), &name, &path).await;
            let _ = this.update(cx, |this, cx| {
                this.note = Some(SharedString::from(match outcome {
                    Ok(Ok(())) => format!("Exported {name} to {}", path.display()),
                    Ok(Err(failure)) => failure.text,
                    Err(_) => "The session logs did not answer.".to_owned(),
                }));
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask before deleting the log file.
    fn confirm_delete_session_log(
        &mut self,
        log: &LogFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.session_logs.clone() else {
            return;
        };
        let (name, directory) = (log.name.clone(), self.log_directory(cx));
        let consequence = format!("{name} is deleted. This cannot be undone.");
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                format!("settings-delete-session-log-{name}"),
                "Delete this log?",
                "Cancel",
                "Delete",
                move |_window, _cx| Form::new().text(consequence.clone()),
                self.theme,
                modal_cx,
            )
            .with_danger()
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            move |this, _modal, event: &ModalEvent, window, cx| {
                if *event == ModalEvent::Confirmed {
                    let reply = source.delete(directory.as_deref(), &name);
                    let name = name.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = reply.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.note = Some(SharedString::from(match outcome {
                                Ok(Ok(())) => format!("Deleted the log {name}"),
                                Ok(Err(failure)) => failure.text,
                                Err(_) => "The session logs did not answer.".to_owned(),
                            }));
                            this.reload_session_logs(window, cx);
                        });
                    })
                    .detach();
                }
                this.dialog_finished(window, cx);
            },
        );
        let opener = self.root_focus.clone();
        modal.update(cx, |modal, modal_cx| modal.open(&opener, window, modal_cx));
        self.dialog = Some(HostedDialog {
            kind: Hosted::Alert(modal),
            _subscription: subscription,
        });
        cx.notify();
    }
}
