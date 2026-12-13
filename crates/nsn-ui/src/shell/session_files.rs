//! Session files in the window (`docs/11` M2-T15): Import Sessions…, the
//! exports of everything, one session or one folder, and the example CSV.
//!
//! The file is chosen with the toolkit's own chooser. A file's name picks its
//! format: `.csv` is CSV, anything else JSON. An import ends with a modal that
//! says what it created and what it skipped.

use std::path::Path;
use std::rc::Rc;

use gpui::{AppContext, Context, PathPromptOptions, SharedString, Window};
use nsn_backend::{ExportScope, ImportReport};
use nsn_import::{Preview, Source};

use super::{DialogKind, ShellView};
use crate::data_source::DataSource;
use crate::dialogs::{ImportDialog, ImportRequest, ImportResultsDialog};

/// The name an export of JSON suggests.
pub const JSON_NAME: &str = "netstacks-sessions.json";
/// The name an export of CSV suggests.
pub const CSV_NAME: &str = "netstacks-sessions.csv";
/// The name the example CSV suggests.
pub const TEMPLATE_NAME: &str = "netstacks-sessions-template.csv";

impl ShellView {
    /// Give the window session files: Import Sessions…, the exports and the
    /// example CSV exist from now on.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// serves session files, and build the action set with
    /// [`ActionSet::with_data_files`](crate::skin::ActionSet::with_data_files).
    pub fn set_data_source(&mut self, source: Rc<dyn DataSource>) {
        self.data = Some(source);
    }

    /// Ask where to save the sessions of `scope`, then write them.
    pub(super) fn choose_export(
        &mut self,
        scope: ExportScope,
        suggested: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.data.is_none() {
            return;
        }
        let start = std::env::home_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some(suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |shell, cx| shell.write_sessions(scope, &path, cx));
        })
        .detach();
    }

    /// Ask where to save the example CSV, then write it.
    pub(super) fn choose_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.data.is_none() {
            return;
        }
        let start = std::env::home_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some(TEMPLATE_NAME));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |shell, cx| shell.write_template(&path, cx));
        })
        .detach();
    }

    /// Ask for a sessions file, then import it into `into_folder`.
    pub(super) fn choose_import(
        &mut self,
        into_folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.data.is_none() {
            return;
        }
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
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.import_sessions_from(&path, into_folder, window, cx);
            });
        })
        .detach();
    }

    /// Ask for a file or folder of another tool's sessions, then preview it.
    /// A folder that is the only selection takes the import (`into_folder`).
    pub(super) fn choose_foreign_import(
        &mut self,
        source: Source,
        into_folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.data.is_none() {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: source != Source::OpenSsh,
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
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.preview_import(source, &path, into_folder, window, cx);
            });
        })
        .detach();
    }

    /// Read what `source` keeps at `path`, then open the Import dialog over it.
    pub fn preview_import(
        &mut self,
        source: Source,
        path: &Path,
        into_folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let reply = data.load_import(source, path);
        let path = path.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |shell, window, cx| match outcome {
                Ok(Ok(preview)) => {
                    shell.show_import(source, path, preview, into_folder, window, cx);
                }
                Ok(Err(failure)) => shell.set_status_note(failure.text, cx),
                Err(_) => shell.set_status_note("The import did not answer.", cx),
            });
        })
        .detach();
    }

    /// Open the Import dialog over `preview`, read from `path`.
    pub fn show_import(
        &mut self,
        source: Source,
        path: std::path::PathBuf,
        preview: Preview,
        into_folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if !self.can_open_dialog(cx) {
            return;
        }
        let profiles = self.catalog().map_or_default(|data| data.profiles.clone());
        let request = ImportRequest {
            source,
            path,
            preview,
            profiles,
            into_folder,
        };
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| ImportDialog::new(request, data, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::Import(dialog), subscription, window, cx);
    }

    /// Ask for what the importer `action` reads, into the folder that is the
    /// only selection (else the root).
    pub(super) fn perform_foreign_import(
        &mut self,
        action: crate::skin::ChromeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::skin::ChromeAction;
        let source = match action {
            ChromeAction::ImportSecureCrt => Source::SecureCrt,
            ChromeAction::ImportPutty => Source::Putty,
            ChromeAction::ImportOpenSshConfig => Source::OpenSsh,
            _ => return,
        };
        let into = self.import_folder(cx);
        self.choose_foreign_import(source, into, window, cx);
    }

    /// The open Import dialog, for tests and tools.
    #[must_use]
    pub fn import_dialog(&self) -> Option<gpui::Entity<ImportDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Import(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// Write the sessions of `scope` to `path`, saying so in the status line.
    pub fn write_sessions(&mut self, scope: ExportScope, path: &Path, cx: &mut Context<Self>) {
        let Some(source) = self.data.clone() else {
            return;
        };
        let reply = source.export_sessions(scope, path);
        let shown = path.display().to_string();
        cx.spawn(async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |shell, cx| {
                shell.set_status_note(
                    match outcome {
                        Ok(Ok(())) => format!("Exported sessions to {shown}"),
                        Ok(Err(failure)) => failure.text,
                        Err(_) => "The sessions were not written.".to_owned(),
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Write the example CSV to `path`, saying so in the status line.
    pub fn write_template(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(source) = self.data.clone() else {
            return;
        };
        let reply = source.write_template(path);
        let shown = path.display().to_string();
        cx.spawn(async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |shell, cx| {
                shell.set_status_note(
                    match outcome {
                        Ok(Ok(())) => format!("Wrote the example CSV to {shown}"),
                        Ok(Err(failure)) => failure.text,
                        Err(_) => "The example CSV was not written.".to_owned(),
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Import the sessions file at `path` into `into_folder` (the root when
    /// none), then show what it did.
    pub fn import_sessions_from(
        &mut self,
        path: &Path,
        into_folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.data.clone() else {
            return;
        };
        let reply = source.import_sessions(path, into_folder);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |shell, window, cx| match outcome {
                Ok(Ok(report)) => {
                    shell.reload_sessions(window, cx);
                    shell.show_import_results(report, window, cx);
                }
                Ok(Err(failure)) => shell.set_status_note(failure.text, cx),
                Err(_) => shell.set_status_note("The import did not answer.", cx),
            });
        })
        .detach();
    }

    /// Show what an import did, in a modal that closes with Close.
    pub fn show_import_results(
        &mut self,
        report: ImportReport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note = Some(SharedString::from(format!(
            "Imported {} and {}",
            plural(report.sessions_created, "session"),
            plural(report.folders_created, "folder"),
        )));
        if !self.can_open_dialog(cx) {
            cx.notify();
            return;
        }
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| ImportResultsDialog::new(report, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::ImportResults(dialog), subscription, window, cx);
    }

    /// The open import results, for tests and tools.
    #[must_use]
    pub fn import_results_dialog(&self) -> Option<gpui::Entity<ImportResultsDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::ImportResults(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }
}

/// `1 session`, `2 sessions`.
fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}
