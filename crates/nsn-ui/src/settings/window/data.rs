//! Settings > General > Data (`docs/11` M2-T15): where the database is, a
//! backup, a shareable seed, importing a database and the factory reset.
//!
//! An imported database and a factory reset are staged and take effect when the
//! application next starts, so the status line says "Quit and reopen to finish".

use std::path::{Path, PathBuf};

use gpui::{AppContext, Context, PathPromptOptions, SharedString, Window};

use super::{Hosted, HostedDialog, SettingsWindow};
use crate::widgets::{Button, ButtonVariant, Field, Form, Modal, ModalEvent};

/// What the user types to confirm a factory reset.
pub const RESET_CONFIRMATION: &str = "factory reset";

/// What the status line says once something is staged.
pub const FINISH_NOTE: &str = "Quit and reopen to finish.";

/// The suggested name of a backup file.
pub const BACKUP_NAME: &str = "netstacks-backup.db";

/// The suggested name of a seed file.
pub const SEED_NAME: &str = "netstacks-seed.db";

/// What the host's file manager is called, for the button that shows the
/// database there: "Show in Finder", "Show in Explorer" or "Show in Files".
#[must_use]
pub const fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(target_os = "windows") {
        "Show in Explorer"
    } else {
        "Show in Files"
    }
}

impl SettingsWindow {
    /// The Data group of the General page, when the backend keeps files.
    pub(super) fn data_extras(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        let Some(source) = self.services.data.clone() else {
            return form;
        };
        let theme = self.theme;
        let mut rows = Form::new();
        if let Some(location) = source.database_location() {
            let shown = location.display().to_string();
            rows = rows.field(Field::row("Database location").help(shown).accessory(
                Button::new("data-reveal", reveal_label(), theme).on_click(cx.listener(
                    move |_this, _event, _window, cx| {
                        cx.reveal_path(&location);
                    },
                )),
            ));
        }
        rows = rows
            .field(
                Field::row("Backup")
                    .help("Save a copy of the whole database. Passwords and keys stay encrypted, and the key kept in the system keychain is not in it, so restoring it needs your master password.")
                    .accessory(
                        Button::new("data-backup", "Export Backup…", theme).on_click(cx.listener(
                            |_this, _event, window, cx| Self::choose_backup(window, cx),
                        )),
                    ),
            )
            .field(
                Field::row("Seed")
                    .help("Save a copy to share with a team: sessions, folders, profiles, host keys and settings, with no vault, clipboard history or recent connections.")
                    .accessory(
                        Button::new("data-seed", "Export Seed…", theme).on_click(cx.listener(
                            |_this, _event, window, cx| Self::choose_seed(window, cx),
                        )),
                    ),
            )
            .field(
                Field::row("Import")
                    .help("Replace this database with a backup or a seed. The current one is kept beside it as store.db.bak-… when NetStacks next starts.")
                    .accessory(
                        Button::new("data-import", "Import Database…", theme).on_click(
                            cx.listener(|_this, _event, window, cx| {
                                Self::choose_database(window, cx);
                            }),
                        ),
                    ),
            )
            .field(
                Field::row("Factory reset")
                    .help("Start again with an empty database. The current one is kept beside it as store.db.bak-… when NetStacks next starts.")
                    .accessory(
                        Button::new("data-reset", "Factory Reset…", theme)
                            .variant(ButtonVariant::Danger)
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.confirm_factory_reset(window, cx);
                            })),
                    ),
            );
        form.section(Some("Data"), rows)
    }

    /// Say `note` in the status line of the window.
    pub(super) fn say(&mut self, note: impl Into<String>, cx: &mut Context<Self>) {
        self.note = Some(SharedString::from(note.into()));
        cx.notify();
    }

    /// Ask where to save the backup, then write it.
    fn choose_backup(window: &mut Window, cx: &mut Context<Self>) {
        let start = std::env::home_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some(BACKUP_NAME));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| this.write_backup(&path, window, cx));
        })
        .detach();
    }

    /// Ask where to save the seed, then write it.
    fn choose_seed(window: &mut Window, cx: &mut Context<Self>) {
        let start = std::env::home_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some(SEED_NAME));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| this.write_seed(&path, window, cx));
        })
        .detach();
    }

    /// Ask for a database file, then stage it.
    fn choose_database(window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.stage_database(&path, window, cx);
            });
        })
        .detach();
    }

    /// Write a full backup to `path`.
    pub fn write_backup(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.data.clone() else {
            return;
        };
        let reply = source.export_backup(path);
        let shown = path.display().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.say(
                    match outcome {
                        Ok(Ok(())) => format!(
                            "Wrote a backup to {shown}. Its secrets stay encrypted; restoring it needs your master password."
                        ),
                        Ok(Err(failure)) => failure.text,
                        Err(_) => "The backup was not written.".to_owned(),
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Write a shareable seed to `path`.
    pub fn write_seed(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.data.clone() else {
            return;
        };
        let reply = source.export_seed(path);
        let shown = path.display().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.say(
                    match outcome {
                        Ok(Ok(())) => format!(
                            "Wrote a seed to {shown}. It holds no vault, clipboard history or recent connections."
                        ),
                        Ok(Err(failure)) => failure.text,
                        Err(_) => "The seed was not written.".to_owned(),
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Check the database at `path` and stage it for the next start.
    pub fn stage_database(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.data.clone() else {
            return;
        };
        let reply = source.stage_database(path);
        let name = path.file_name().map_or_default(PathBuf::from);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.say(
                    match outcome {
                        Ok(Ok(())) => format!(
                            "Staged {} to replace the database. {FINISH_NOTE}",
                            name.display()
                        ),
                        Ok(Err(failure)) => failure.text,
                        Err(_) => "The database was not staged.".to_owned(),
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Ask, with a typed confirmation, before staging an empty database.
    pub fn confirm_factory_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.data.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let consequence = format!(
            "Every saved session, folder, credential profile, setting, trusted host key, vault record and clipboard entry is removed the next time NetStacks starts. The current database is kept beside it as store.db.bak-…, and its vault still needs your master password. Type \u{201c}{RESET_CONFIRMATION}\u{201d} to confirm."
        );
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "settings-factory-reset",
                "Reset NetStacks to factory settings?",
                "Cancel",
                "Factory Reset",
                move |_window, _cx| Form::new().text(consequence.clone()),
                self.theme,
                modal_cx,
            )
            .with_danger()
            .with_typed_confirmation(
                RESET_CONFIRMATION,
                format!("Type \u{201c}{RESET_CONFIRMATION}\u{201d} to confirm"),
                RESET_CONFIRMATION,
                modal_cx,
            )
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            move |this, _modal, event: &ModalEvent, window, cx| {
                if *event == ModalEvent::Confirmed {
                    let reply = source.stage_factory_reset();
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = reply.await;
                        let _ = this.update(cx, |this, cx| {
                            this.say(
                                match outcome {
                                    Ok(Ok(())) => {
                                        format!("An empty database is staged. {FINISH_NOTE}")
                                    }
                                    Ok(Err(failure)) => failure.text,
                                    Err(_) => "The reset was not staged.".to_owned(),
                                },
                                cx,
                            );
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
