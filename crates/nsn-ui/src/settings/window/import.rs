//! Importing from other tools in the settings window (`docs/11` M2-T16):
//! Settings > General > Import (`SecureCRT`…, `PuTTY`…, OpenSSH Config…) and
//! Settings > Trusted Hosts > Import from `known_hosts`….

use std::path::Path;

use gpui::{AppContext, Context, Entity, PathPromptOptions, Window};
use nsn_import::Source;

use super::{Hosted, SettingsWindow};
use crate::dialogs::{
    ImportDialog, ImportRequest, KnownHostsImportDialog, NetStacksImportDialog, import_prompt,
};
use crate::widgets::{Button, Field, Form};

impl SettingsWindow {
    /// The Import group of the General page, when the backend keeps session files.
    pub(super) fn import_extras(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        if self.services.data.is_none() {
            return form;
        }
        let theme = self.theme;
        let mut rows = Form::new();
        for (source, folder, id, label, help) in [
            (
                Source::SecureCrt,
                false,
                "import-securecrt",
                "SecureCRT\u{2026}",
                "Read a SecureCRT XML export: folders, hosts, ports and protocols. Passwords are never read.",
            ),
            (
                Source::Putty,
                false,
                "import-putty",
                "PuTTY .reg File\u{2026}",
                "Read a PuTTY .reg export from any system.",
            ),
            (
                Source::Putty,
                true,
                "import-putty-folder",
                "PuTTY Sessions Folder\u{2026}",
                "Read PuTTY session files, normally ~/.putty/sessions.",
            ),
            (
                Source::OpenSsh,
                false,
                "import-openssh",
                "OpenSSH Config\u{2026}",
                "Read an OpenSSH client configuration: Host blocks, ProxyJump chains and Include files.",
            ),
        ] {
            rows = rows.field(
                Field::row(label.trim_end_matches('\u{2026}'))
                    .help(help)
                    .accessory(Button::new(id, label, theme).on_click(cx.listener(
                        move |_this, _event, window, cx| {
                            Self::choose_import(source, folder, window, cx);
                        },
                    ))),
            );
        }
        if self
            .services
            .data
            .as_ref()
            .is_some_and(|data| data.can_import_netstacks())
        {
            rows = rows.field(
                Field::row("NetStacks Terminal")
                    .help("Bring sessions, credentials, snippets and shortcuts from the old application. Its files are only read; secrets move into the vault.")
                    .accessory(
                        Button::new("import-netstacks", "NetStacks Terminal\u{2026}", theme).on_click(
                            cx.listener(|this, _event, window, cx| {
                                this.open_netstacks_import(window, cx);
                            }),
                        ),
                    ),
            );
        }
        form.section(Some("Import"), rows)
    }

    /// The Import from `known_hosts`… row of the Trusted Hosts page, when the
    /// backend can import host keys.
    pub(super) fn known_hosts_extras(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        if self.services.host_keys.is_none() {
            return form;
        }
        let theme = self.theme;
        form.section(
            Some("Import"),
            Form::new().field(
                Field::row("known_hosts")
                    .help("Trust the keys of an OpenSSH known_hosts file. The file is only read, never changed.")
                    .accessory(
                        Button::new("hosts-import", "Import from known_hosts\u{2026}", theme)
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.open_known_hosts_import(window, cx);
                            })),
                    ),
            ),
        )
    }

    /// Ask for a file or folder of `source`'s sessions, then preview it.
    fn choose_import(source: Source, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(import_prompt(folder));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.preview_import(source, &path, window, cx);
            });
        })
        .detach();
    }

    /// Read what `source` keeps at `path`, then open the Import dialog over it.
    pub fn preview_import(
        &mut self,
        source: Source,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.services.data.clone() else {
            return;
        };
        let reply = data.load_import(source, path);
        let path = path.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(Ok(preview)) => {
                    if !this.can_open() {
                        return;
                    }
                    let request = ImportRequest {
                        source,
                        path,
                        preview,
                        profiles: this.profiles.clone(),
                        into_folder: None,
                    };
                    let theme = this.theme;
                    let dialog = cx.new(|dialog_cx| {
                        ImportDialog::new(request, data, theme, window, dialog_cx)
                    });
                    let opener = this.root_focus.clone();
                    dialog.update(cx, |dialog, dialog_cx| {
                        dialog.open(&opener, window, dialog_cx);
                    });
                    this.present(&dialog, Hosted::Import(dialog.clone()), window, cx);
                }
                Ok(Err(failure)) => this.say(failure.text, cx),
                Err(_) => this.say("The import did not answer.", cx),
            });
        })
        .detach();
    }

    /// Open Import from `known_hosts`….
    pub fn open_known_hosts_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.host_keys.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let dialog =
            cx.new(|dialog_cx| KnownHostsImportDialog::new(source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(
            &dialog,
            Hosted::KnownHostsImport(dialog.clone()),
            window,
            cx,
        );
    }

    /// Open Import from `NetStacks` Terminal… on the old database the backend
    /// finds, or on the file the user chooses when it finds none.
    pub fn open_netstacks_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = self.services.data.clone() else {
            return;
        };
        let found = data.find_netstacks_database();
        cx.spawn_in(window, async move |this, cx| {
            let path = if let Ok(Ok(Some(path))) = found.await {
                Some(path)
            } else {
                let Ok(picked) = this.update(cx, |_this, cx| {
                    cx.prompt_for_paths(PathPromptOptions {
                        files: true,
                        directories: false,
                        multiple: false,
                        prompt: Some("Choose netstacks.db".into()),
                    })
                }) else {
                    return;
                };
                match picked.await {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    _ => None,
                }
            };
            let Some(path) = path else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.show_netstacks_import(path, data, window, cx);
            });
        })
        .detach();
    }

    fn show_netstacks_import(
        &mut self,
        path: std::path::PathBuf,
        data: std::rc::Rc<dyn crate::data_source::DataSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let dialog =
            cx.new(|dialog_cx| NetStacksImportDialog::new(path, data, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::NetStacksImport(dialog.clone()), window, cx);
    }

    /// The open Import dialog, for tests.
    #[must_use]
    pub fn import_dialog(&self) -> Option<Entity<ImportDialog>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::Import(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open Import from `NetStacks` Terminal dialog, for tests.
    #[must_use]
    pub fn netstacks_import_dialog(&self) -> Option<Entity<NetStacksImportDialog>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::NetStacksImport(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open Import from `known_hosts` dialog, for tests.
    #[must_use]
    pub fn known_hosts_import_dialog(&self) -> Option<Entity<KnownHostsImportDialog>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::KnownHostsImport(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }
}
