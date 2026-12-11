//! Settings > Recordings (`docs/11` M2-T8): every recording with its date,
//! length and size, a filter by name or date, and per row Play, Rename in
//! place (Enter saves, Escape keeps the name), Export .cast… and Delete….

use gpui::{AppContext, Context, Entity, Focusable, SharedString, Window};
use nsn_core::Recording;

use super::{Hosted, HostedDialog, SettingsWindow, SettingsWindowEvent};
use crate::shell::{clock_time, format_bytes, format_date};
use crate::widgets::{
    Button, ButtonVariant, Field, Form, Modal, ModalEvent, TextField, TextFieldEvent, Tone,
};

/// Whether `recording` matches the lower-case `filter` by name or date.
fn matches(recording: &Recording, filter: &str) -> bool {
    filter.is_empty()
        || recording.name.to_lowercase().contains(filter)
        || format_date(recording.started_at)
            .to_lowercase()
            .contains(filter)
}

/// What a row says under the name: when, how long, how big.
fn row_detail(recording: &Recording) -> String {
    let length = if recording.ended_at.is_some() {
        clock_time(u64::try_from(recording.duration_ms).unwrap_or(0))
    } else {
        "recording now".to_owned()
    };
    format!(
        "{} · {length} · {}",
        format_date(recording.started_at),
        format_bytes(u64::try_from(recording.size_bytes).unwrap_or(0))
    )
}

impl SettingsWindow {
    /// The recordings as last read.
    #[must_use]
    pub fn recordings(&self) -> &[Recording] {
        &self.recordings
    }

    /// The field that narrows the Recordings list.
    #[must_use]
    pub fn recording_filter(&self) -> Entity<TextField> {
        self.recording_filter.clone()
    }

    /// The name field of the recording being renamed, if one is.
    #[must_use]
    pub fn recording_rename_field(&self) -> Option<Entity<TextField>> {
        self.renaming.as_ref().map(|(_, field)| field.clone())
    }

    /// The Recordings page.
    pub(super) fn recordings_form(&mut self, cx: &mut Context<Self>) -> Form {
        let mut rows = Form::new();
        if self.recordings.is_empty() {
            rows = rows.status(
                "settings-no-recordings",
                Tone::Muted,
                "No recordings yet. Choose Start Recording in a terminal's menu; the recording is listed here.",
            );
            return Form::new().section(Some("Recordings"), rows);
        }
        rows = rows.field(Field::new("Filter", self.recording_filter.clone()));
        let filter = self.recording_filter.read(cx).text().trim().to_lowercase();
        let shown = self
            .recordings
            .iter()
            .filter(|recording| matches(recording, &filter))
            .cloned()
            .collect::<Vec<_>>();
        if shown.is_empty() {
            rows = rows.status(
                "settings-no-recording-match",
                Tone::Muted,
                "No recording matches the filter.",
            );
        }
        for recording in shown {
            rows = rows.field(self.recording_row(&recording, cx));
        }
        Form::new().section(Some("Recordings"), rows)
    }

    /// One row of the list: the name with Play, Rename, Export .cast… and
    /// Delete…, or the name field while that recording is being renamed.
    fn recording_row(&mut self, recording: &Recording, cx: &mut Context<Self>) -> Field {
        let theme = self.theme;
        let id = recording.id.clone();
        let renaming = self
            .renaming
            .as_ref()
            .filter(|(editing, _)| *editing == id)
            .map(|(_, field)| field.clone());
        let button = |key: &str, label: &'static str, name: SharedString| {
            Button::labelled(
                SharedString::from(format!("recording-{key}-{id}")),
                label,
                name,
                theme,
            )
        };
        if let Some(field) = renaming {
            Field::new("Name", field)
                .help("Enter saves the name; Escape keeps the old one.")
                .accessory(
                    button("save", "Save", "Save".into())
                        .variant(ButtonVariant::Primary)
                        .on_click(cx.listener(move |this, _event, window, cx| {
                            this.save_recording_name(window, cx);
                        })),
                )
                .accessory(
                    button("cancel", "Cancel", "Cancel".into()).on_click(cx.listener(
                        |this, _event, window, cx| {
                            this.cancel_recording_rename(window, cx);
                        },
                    )),
                )
        } else {
            let (play, rename, export, delete) = (
                recording.clone(),
                recording.clone(),
                recording.clone(),
                recording.clone(),
            );
            // The rows repeat every button, so each one's accessible name
            // carries the recording's: a screen reader hears which row a Play
            // or a Rename belongs to, and a selector picks one row instead of
            // the last drawn of its kind.
            Field::row(recording.name.clone())
                .help(row_detail(recording))
                .accessory(
                    button("play", "Play", format!("Play {}", recording.name).into()).on_click(
                        cx.listener(move |_this, _event, _window, cx| {
                            cx.emit(SettingsWindowEvent::Playback(play.clone()));
                        }),
                    ),
                )
                .accessory(
                    button(
                        "rename",
                        "Rename",
                        format!("Rename {}", recording.name).into(),
                    )
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.rename_recording(&rename, window, cx);
                    })),
                )
                .accessory(
                    button(
                        "export",
                        "Export .cast…",
                        format!("Export {} as .cast", recording.name).into(),
                    )
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.export_recording(&export, window, cx);
                    })),
                )
                .accessory(
                    button(
                        "delete",
                        "Delete…",
                        format!("Delete {}", recording.name).into(),
                    )
                    .variant(ButtonVariant::Danger)
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.confirm_delete_recording(&delete, window, cx);
                    })),
                )
        }
    }

    /// Read the recordings again.
    pub(super) fn reload_recordings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.recordings.clone() else {
            return;
        };
        let reply = source.list();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Ok(recordings)) => this.recordings = recordings,
                    Ok(Err(failure)) => this.list_error = Some(failure.text),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Put a name field in `recording`'s row, with the keyboard in it.
    fn rename_recording(
        &mut self,
        recording: &Recording,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let field = cx.new(|field_cx| {
            let mut field = TextField::new(
                format!("recording-name-{}", recording.id),
                "Recording name",
                "",
                theme,
                field_cx,
            );
            field.set_text(&recording.name, field_cx);
            field
        });
        cx.subscribe_in(
            &field,
            window,
            |this, _field, event: &TextFieldEvent, window, cx| match event {
                TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {
                    this.save_recording_name(window, cx);
                }
                TextFieldEvent::Cancelled => this.cancel_recording_rename(window, cx),
                TextFieldEvent::Changed => {}
            },
        )
        .detach();
        let focus = field.read(cx).focus_handle(cx);
        self.renaming = Some((recording.id.clone(), field));
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Save the name being typed, when it is a new one.
    fn save_recording_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, field)) = self.renaming.take() else {
            return;
        };
        let name = field.read(cx).text().trim().to_owned();
        let unchanged = self
            .recordings
            .iter()
            .any(|recording| recording.id == id && recording.name == name);
        let focus = self.root_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
        let Some(source) = self.services.recordings.clone() else {
            return;
        };
        if name.is_empty() || unchanged {
            return;
        }
        let reply = source.rename(&id, &name);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.note = Some(SharedString::from(match outcome {
                    Ok(Ok(())) => format!("Renamed the recording to {name}"),
                    Ok(Err(failure)) => failure.text,
                    Err(_) => "The recordings did not answer.".to_owned(),
                }));
                this.reload_recordings(window, cx);
            });
        })
        .detach();
    }

    /// Leave the name field and keep the old name.
    fn cancel_recording_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        let focus = self.root_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Ask where to save a copy of `recording`'s `.cast` file, then copy it.
    fn export_recording(
        &mut self,
        recording: &Recording,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.recordings.clone() else {
            return;
        };
        let (id, name) = (recording.id.clone(), recording.name.clone());
        let start = std::env::home_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some(&format!("{name}.cast")));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let outcome = source.export(&id, &path).await;
            let _ = this.update(cx, |this, cx| {
                this.note = Some(SharedString::from(match outcome {
                    Ok(Ok(())) => format!("Exported {name} to {}", path.display()),
                    Ok(Err(failure)) => failure.text,
                    Err(_) => "The recordings did not answer.".to_owned(),
                }));
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask before deleting `recording` and its file.
    fn confirm_delete_recording(
        &mut self,
        recording: &Recording,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.recordings.clone() else {
            return;
        };
        let (id, name) = (recording.id.clone(), recording.name.clone());
        let consequence = format!("{name} and its .cast file are deleted. This cannot be undone.");
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                format!("settings-delete-recording-{id}"),
                "Delete this recording?",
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
                    let reply = source.delete(&id);
                    let name = name.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = reply.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.note = Some(SharedString::from(match outcome {
                                Ok(Ok(())) => format!("Deleted the recording {name}"),
                                Ok(Err(failure)) => failure.text,
                                Err(_) => "The recordings did not answer.".to_owned(),
                            }));
                            this.reload_recordings(window, cx);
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
