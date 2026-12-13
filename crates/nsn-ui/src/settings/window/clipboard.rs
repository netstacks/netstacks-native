//! Settings > Clipboard (`docs/11` M2-T13): the history's own rows (the
//! registry's, above), Clear History…, the paste presets with Add Preset and
//! Restore Built-in Presets, and what the scrubber does.
//!
//! Each part is shown only when the backend serves it.

use gpui::{AppContext, Context, Entity, SharedString, Window};
use nsn_core::PastePreset;
use nsn_term::{CliFlavour, PasteStep};

use super::{Hosted, HostedDialog, SettingsWindow, SettingsWindowEvent};
use crate::dialogs::PastePresetDialog;
use crate::widgets::{Button, ButtonVariant, Chip, Control, Field, Form, Modal, ModalEvent, Tone};

/// How a count of clips reads.
fn clips_text(count: usize) -> String {
    if count == 1 {
        "1 unpinned clip".to_owned()
    } else {
        format!("{count} unpinned clips")
    }
}

impl SettingsWindow {
    /// The paste presets as last read.
    #[must_use]
    pub fn paste_presets(&self) -> &[PastePreset] {
        &self.paste_presets
    }

    /// How many unpinned clips the history holds, as last read.
    #[must_use]
    pub const fn unpinned_clips(&self) -> usize {
        self.unpinned_clips
    }

    /// The open New or Edit preset dialog, for tests.
    #[must_use]
    pub fn paste_preset_dialog(&self) -> Option<Entity<PastePresetDialog>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::PastePreset(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// Read the clip count and the presets again.
    pub(super) fn reload_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(clips) = self.services.clips.clone() {
            let reply = clips.list();
            cx.spawn_in(window, async move |this, cx| {
                let outcome = reply.await;
                let _ = this.update(cx, |this, cx| {
                    match outcome {
                        Ok(Ok(entries)) => {
                            this.unpinned_clips =
                                entries.iter().filter(|entry| !entry.pinned).count();
                        }
                        Ok(Err(text)) => this.list_error = Some(text),
                        Err(_) => {}
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        if let Some(source) = self.services.paste_presets.clone() {
            let reply = source.list();
            cx.spawn_in(window, async move |this, cx| {
                let outcome = reply.await;
                let _ = this.update(cx, |this, cx| {
                    match outcome {
                        Ok(Ok(presets)) => this.paste_presets = presets,
                        Ok(Err(failure)) => this.list_error = Some(failure.text),
                        Err(_) => {}
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The parts of the page under the registry's rows.
    pub(super) fn clipboard_extras(&mut self, mut form: Form, cx: &mut Context<Self>) -> Form {
        if self.services.clips.is_some() {
            form = form.section(Some("Clear"), self.clear_history_rows(cx));
        }
        if self.services.paste_presets.is_some() {
            form = form.section(Some("Paste presets"), self.paste_preset_rows(cx));
        }
        form.section(
            Some("Privacy"),
            Form::new().field(
                Field::new("Credential scrubbing", Control::Short("Always on".into()))
                    .help("Passwords, secrets and keys are removed from a copy before it is kept."),
            ),
        )
    }

    fn clear_history_rows(&mut self, cx: &mut Context<Self>) -> Form {
        let count = self.unpinned_clips;
        Form::new().field(
            Field::row("Clear history")
                .help(format!("Delete {}. Pinned clips stay.", clips_text(count)))
                .accessory(
                    Button::new("clipboard-clear", "Clear History…", self.theme)
                        .variant(ButtonVariant::Danger)
                        .enabled(count > 0)
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.confirm_clear_history(window, cx);
                        })),
                ),
        )
    }

    fn paste_preset_rows(&mut self, cx: &mut Context<Self>) -> Form {
        let theme = self.theme;
        let mut rows = Form::new().help(
            "The paste review cleans multi-line text with a preset before it is sent. \
             Review always opens for text with a line break.",
        );
        for preset in self.paste_presets.clone() {
            rows = rows.field(self.paste_preset_row(&preset, cx));
        }
        rows.field(
            Field::row("Presets")
                .accessory(
                    Button::new("paste-preset-add", "Add Preset", theme).on_click(cx.listener(
                        |this, _event, window, cx| this.open_paste_preset(None, window, cx),
                    )),
                )
                .accessory(
                    Button::new("paste-preset-restore", "Restore Built-in Presets…", theme)
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.confirm_restore_presets(window, cx);
                        })),
                ),
        )
    }

    /// One row: the name, the steps in order, the flavours it is picked for as
    /// chips, and Edit… and Delete… (not for a built-in preset).
    fn paste_preset_row(&mut self, preset: &PastePreset, cx: &mut Context<Self>) -> Field {
        let theme = self.theme;
        let steps = preset
            .steps
            .iter()
            .filter_map(|id| PasteStep::from_id(id))
            .map(PasteStep::label)
            .collect::<Vec<_>>();
        let help = if steps.is_empty() {
            "No steps: the text goes as copied.".to_owned()
        } else {
            steps.join(", ")
        };
        let id = preset.id.clone();
        let (edit, delete) = (preset.clone(), preset.clone());
        let mut row = Field::row(preset.name.clone()).help(help);
        for flavour in &preset.auto_for {
            let label = CliFlavour::from_id(Some(flavour)).label();
            row = row.accessory(Chip::tag(label, Some(Tone::Muted), theme));
        }
        row = row.accessory(
            Button::labelled(
                SharedString::from(format!("paste-preset-edit-{id}")),
                "Edit…",
                format!("Edit the preset {}", preset.name),
                theme,
            )
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.open_paste_preset(Some(edit.clone()), window, cx);
            })),
        );
        if !preset.built_in {
            row = row.accessory(
                Button::labelled(
                    SharedString::from(format!("paste-preset-delete-{id}")),
                    "Delete…",
                    format!("Delete the preset {}", preset.name),
                    theme,
                )
                .variant(ButtonVariant::Danger)
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.confirm_delete_preset(&delete, window, cx);
                })),
            );
        }
        row
    }

    /// Open the form for a new preset (`edit` is none) or for changing `edit`.
    pub fn open_paste_preset(
        &mut self,
        edit: Option<PastePreset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.paste_presets.clone() else {
            return;
        };
        if self.dialog.is_some() {
            return;
        }
        let theme = self.theme;
        let dialog =
            cx.new(|dialog_cx| PastePresetDialog::edit(edit, source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::PastePreset(dialog.clone()), window, cx);
    }

    /// Ask before deleting every unpinned clip.
    pub fn confirm_clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.unpinned_clips;
        if self.services.clips.is_none() || count == 0 {
            return;
        }
        let shown = clips_text(count);
        self.confirm_clipboard_action(
            Prompt {
                id: "settings-clear-history",
                title: "Clear the clipboard history?".to_owned(),
                confirm: format!("Delete {shown}"),
                consequence: "Pinned clips stay. This cannot be undone.".to_owned(),
            },
            window,
            cx,
            |this, window, cx| {
                let Some(clips) = this.services.clips.clone() else {
                    return;
                };
                let reply = clips.clear_unpinned();
                cx.spawn_in(window, async move |this, cx| {
                    let outcome = reply.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.note = Some(SharedString::from(match outcome {
                            Ok(Ok(count)) => format!("Deleted {}", clips_text(count)),
                            Ok(Err(text)) => text,
                            Err(_) => "The clipboard history did not answer.".to_owned(),
                        }));
                        this.reload_clipboard(window, cx);
                    });
                })
                .detach();
            },
        );
    }

    /// Ask before deleting `preset`.
    pub fn confirm_delete_preset(
        &mut self,
        preset: &PastePreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, name) = (preset.id.clone(), preset.name.clone());
        self.confirm_clipboard_action(
            Prompt {
                id: "settings-delete-paste-preset",
                title: format!("Delete the preset {name}?"),
                confirm: "Delete".to_owned(),
                consequence: "Tabs that use it for their flavour start on Raw instead.".to_owned(),
            },
            window,
            cx,
            move |this, window, cx| {
                let Some(source) = this.services.paste_presets.clone() else {
                    return;
                };
                Self::finish_preset_change(
                    source.delete(&id),
                    format!("Deleted the preset {name}"),
                    window,
                    cx,
                );
            },
        );
    }

    /// Ask before putting the built-in presets back as shipped.
    pub fn confirm_restore_presets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_clipboard_action(
            Prompt {
                id: "settings-restore-paste-presets",
                title: "Restore the built-in presets?".to_owned(),
                confirm: "Restore".to_owned(),
                consequence: "IOS clean paste, Junos set-mode, PAN-OS, Linux shell and Raw go \
                              back to their shipped steps and flavours. Your own presets stay."
                    .to_owned(),
            },
            window,
            cx,
            |this, window, cx| {
                let Some(source) = this.services.paste_presets.clone() else {
                    return;
                };
                Self::finish_preset_change(
                    source.restore_built_ins(),
                    "Restored the built-in presets".to_owned(),
                    window,
                    cx,
                );
            },
        );
    }

    /// Wait for a preset change, say how it went and tell the windows.
    fn finish_preset_change(
        reply: crate::sessions_source::SourceReply<()>,
        done: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.note = Some(SharedString::from(match outcome {
                    Ok(Ok(())) => done,
                    Ok(Err(failure)) => failure.text,
                    Err(_) => "The paste presets did not answer.".to_owned(),
                }));
                this.reload_clipboard(window, cx);
                cx.emit(SettingsWindowEvent::CatalogChanged);
            });
        })
        .detach();
    }

    /// A danger alert whose confirm runs `run`.
    fn confirm_clipboard_action(
        &mut self,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.dialog.is_some() {
            return;
        }
        let Prompt {
            id,
            title,
            confirm,
            consequence,
        } = prompt;
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                id,
                title,
                "Cancel",
                confirm,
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
                    run(this, window, cx);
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

/// What a confirmation alert says.
struct Prompt {
    id: &'static str,
    title: String,
    confirm: String,
    consequence: String,
}
