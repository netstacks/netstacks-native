//! Settings > Keyboard > Mapped Keys (`docs/11` M2-T13): the keys that type a
//! command, one row each with the shortcut, what it is for and its command (or
//! Secret, with Reveal…), and Edit… and Delete…, then New Mapped Key….

use gpui::{AppContext, Context, Entity, SharedString, Window};
use nsn_core::MappedKey;

use super::{Hosted, HostedDialog, SettingsWindow, SettingsWindowEvent};
use crate::dialogs::{ChordContext, MappedKeyDialog};
use crate::skin::mapped_chord_from_text;
use crate::widgets::{Button, ButtonVariant, Field, Form, Modal, ModalEvent, Tone};

impl SettingsWindow {
    /// The mapped keys as last read.
    #[must_use]
    pub fn mapped_keys(&self) -> &[MappedKey] {
        &self.mapped_keys
    }

    /// The open New, Edit or Reveal dialog, for tests.
    #[must_use]
    pub fn mapped_key_dialog(&self) -> Option<Entity<MappedKeyDialog>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::MappedKey(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// Read the mapped keys again.
    pub(super) fn reload_mapped_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.mapped_keys.clone() else {
            return;
        };
        let reply = source.list();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Ok(keys)) => this.mapped_keys = keys,
                    Ok(Err(failure)) => this.list_error = Some(failure.text),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// How a stored chord reads in this window's skin.
    fn chord_text(&self, key: &MappedKey) -> String {
        mapped_chord_from_text(&key.chord, self.skin)
            .map_or_else(|| key.chord.clone(), |chord| chord.display.to_owned())
    }

    /// The Mapped Keys group under the shortcuts, when the backend keeps
    /// mapped keys.
    pub(super) fn mapped_keys_extras(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        if self.services.mapped_keys.is_none() {
            return form;
        }
        let theme = self.theme;
        let mut rows = Form::new();
        if self.mapped_keys.is_empty() {
            rows = rows.status(
                "settings-no-mapped-keys",
                Tone::Muted,
                "No mapped keys yet. A mapped key types a command into the focused tab and presses Enter.",
            );
        }
        for key in self.mapped_keys.clone() {
            rows = rows.field(self.mapped_key_row(&key, cx));
        }
        rows = rows.field(
            Field::row("New mapped key")
                .help("A secret command is kept in the vault and never shown here until you reveal it.")
                .accessory(
                    Button::new("mapped-key-new", "New Mapped Key…", theme).on_click(cx.listener(
                        |this, _event, window, cx| this.open_mapped_key(None, window, cx),
                    )),
                ),
        );
        form.section(Some("Mapped Keys"), rows)
    }

    /// One row: the shortcut, then what it is for and its command, with Edit…
    /// and Delete…, and Reveal… for a secret command.
    fn mapped_key_row(&mut self, key: &MappedKey, cx: &mut Context<Self>) -> Field {
        let theme = self.theme;
        let command = key.command.clone().unwrap_or_else(|| {
            if key.cleared {
                "Command cleared by Wipe Vault".to_owned()
            } else {
                "Secret".to_owned()
            }
        });
        let detail = if key.description.is_empty() {
            command
        } else {
            format!("{} \u{b7} {command}", key.description)
        };
        let (reveal, edit, delete) = (key.clone(), key.clone(), key.clone());
        let id = key.id.clone();
        let mut row = Field::row(self.chord_text(key)).help(detail);
        let reveals = key.is_secret()
            && !key.cleared
            && self
                .services
                .mapped_keys
                .as_ref()
                .is_some_and(|source| source.can_reveal());
        if reveals {
            row = row.accessory(
                Button::new(
                    SharedString::from(format!("mapped-key-reveal-{id}")),
                    "Reveal…",
                    theme,
                )
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.reveal_mapped_key(reveal.clone(), window, cx);
                })),
            );
        }
        row.accessory(
            Button::new(
                SharedString::from(format!("mapped-key-edit-{id}")),
                "Edit…",
                theme,
            )
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.open_mapped_key(Some(edit.clone()), window, cx);
            })),
        )
        .accessory(
            Button::new(
                SharedString::from(format!("mapped-key-delete-{id}")),
                "Delete…",
                theme,
            )
            .variant(ButtonVariant::Danger)
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.confirm_delete_mapped_key(&delete, window, cx);
            })),
        )
    }

    /// Open the form for a new mapped key (`edit` is none) or for changing `edit`.
    pub fn open_mapped_key(
        &mut self,
        edit: Option<MappedKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.mapped_keys.clone() else {
            return;
        };
        if self.dialog.is_some() {
            return;
        }
        let theme = self.theme;
        let editing = edit.as_ref().map(|key| key.id.clone());
        let context = ChordContext {
            skin: self.skin,
            actions: self.actions.clone(),
            shortcuts: self.model.read(cx).settings().shortcuts(),
            others: self
                .mapped_keys
                .iter()
                .filter(|key| Some(&key.id) != editing.as_ref())
                .cloned()
                .collect(),
        };
        let dialog = cx.new(|dialog_cx| {
            MappedKeyDialog::edit(edit, context, source, theme, window, dialog_cx)
        });
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::MappedKey(dialog.clone()), window, cx);
    }

    /// Open Reveal…: the secret command of `key` in a masked field.
    pub fn reveal_mapped_key(
        &mut self,
        key: MappedKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.mapped_keys.clone() else {
            return;
        };
        if self.dialog.is_some() {
            return;
        }
        let theme = self.theme;
        let dialog =
            cx.new(|dialog_cx| MappedKeyDialog::reveal(key, source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::MappedKey(dialog.clone()), window, cx);
    }

    /// Ask before deleting `key`.
    pub fn confirm_delete_mapped_key(
        &mut self,
        key: &MappedKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.mapped_keys.clone() else {
            return;
        };
        if self.dialog.is_some() {
            return;
        }
        let (id, shown) = (key.id.clone(), self.chord_text(key));
        let consequence = format!(
            "{shown} no longer types a command. A secret command is removed from the vault."
        );
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                format!("settings-delete-mapped-key-{id}"),
                format!("Delete the mapped key {shown}?"),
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
                    let shown = shown.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = reply.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.note = Some(SharedString::from(match outcome {
                                Ok(Ok(())) => format!("Deleted the mapped key {shown}"),
                                Ok(Err(failure)) => failure.text,
                                Err(_) => "The mapped keys did not answer.".to_owned(),
                            }));
                            this.reload_mapped_keys(window, cx);
                            cx.emit(SettingsWindowEvent::CatalogChanged);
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
