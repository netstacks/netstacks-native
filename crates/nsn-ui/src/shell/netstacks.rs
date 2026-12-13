//! Import from `NetStacks` Terminal… in the window (`docs/11` M2-T17): the
//! command, and the sheet that offers it on a first start.
//!
//! The old database is found by the backend by the old application's own
//! rules; when it is not there, the user chooses the file.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AppContext, Context, PathPromptOptions, Window};

use super::{DialogKind, ShellView};
use crate::dialogs::{NetStacksImportDialog, NetStacksOfferDialog};

/// Whether this process already offered the import, so a second window does
/// not offer it again before the answer is recorded.
static OFFERED: AtomicBool = AtomicBool::new(false);

impl ShellView {
    /// Import from `NetStacks` Terminal…: open the dialog on the old database, or
    /// ask for the file when the old application's database is not found.
    pub(super) fn open_netstacks_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let reply = data.find_netstacks_database();
        cx.spawn_in(window, async move |this, cx| {
            let found = match reply.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            let _ = this.update_in(cx, |shell, window, cx| match found {
                Some(path) => shell.show_netstacks_import(path, window, cx),
                None => Self::choose_netstacks_database(window, cx),
            });
        })
        .detach();
    }

    fn choose_netstacks_database(window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose netstacks.db".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.show_netstacks_import(path, window, cx);
            });
        })
        .detach();
    }

    /// Open the import dialog over the old database at `path`.
    pub fn show_netstacks_import(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if !self.can_open_dialog(cx) {
            return;
        }
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog =
            cx.new(|dialog_cx| NetStacksImportDialog::new(path, data, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(
            DialogKind::NetStacksImport(dialog),
            subscription,
            window,
            cx,
        );
    }

    /// On a first start, offer to bring the sessions from `NetStacks` Terminal:
    /// the backend says whether there is something to bring and whether the
    /// offer was declined. Call it once the window has its data source.
    pub fn offer_netstacks_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if !data.can_import_netstacks() || OFFERED.swap(true, Ordering::SeqCst) {
            return;
        }
        let reply = data.netstacks_offer();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = reply.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.show_netstacks_offer(path, window, cx);
            });
        })
        .detach();
    }

    /// Open the first-start sheet for the old database at `path`.
    pub fn show_netstacks_offer(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || self.paste_modal.read(cx).is_open() {
            return;
        }
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| NetStacksOfferDialog::new(path, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::NetStacksOffer(dialog), subscription, window, cx);
    }

    /// The sheet was answered: Import… opens the dialog, Not Now remembers it.
    pub(super) fn on_netstacks_offer_answer(
        &mut self,
        path: PathBuf,
        imports: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if imports {
            self.show_netstacks_import(path, window, cx);
        } else if let Some(data) = self.data.clone() {
            let reply = data.decline_netstacks_offer();
            cx.spawn(async move |_this, _cx| {
                let _ = reply.await;
            })
            .detach();
        }
    }

    /// The open Import from `NetStacks` Terminal dialog, for tests and tools.
    #[must_use]
    pub fn netstacks_import_dialog(&self) -> Option<gpui::Entity<NetStacksImportDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::NetStacksImport(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open first-start sheet, for tests and tools.
    #[must_use]
    pub fn netstacks_offer_dialog(&self) -> Option<gpui::Entity<NetStacksOfferDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::NetStacksOffer(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }
}
