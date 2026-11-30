//! Snippets in the window: the popover, the insert path and the dialogs.

use std::rc::Rc;

use gpui::{App, AppContext, Context, Window};
use nsn_backend::Snippet;

use super::{ActiveDialog, DialogKind, ShellView};
use crate::dialogs::SnippetDialog;
use crate::snippets_source::SnippetsSource;
use crate::tokens::Skin;
use crate::views::{SnippetsView, snippet_menu_items};
use crate::widgets::{ButtonVariant, ContextMenuItem};

impl ShellView {
    /// Give the window snippets: the popover appears in the chrome and the
    /// terminal's menu gets a Snippets submenu.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// keeps snippets, and build the action set with
    /// [`ActionSet::with_snippets`](crate::skin::ActionSet::with_snippets): a
    /// window without snippets shows no snippets control (`docs/06` §10).
    pub fn set_snippets_source(
        &mut self,
        source: Rc<dyn SnippetsSource>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let shell = cx.weak_entity();
        // An icon like the other header buttons; the Windows command row adds its label.
        let (variant, labelled) = match self.skin {
            Skin::MacOs => (ButtonVariant::Capsule, false),
            Skin::Windows11 => (ButtonVariant::Quiet, true),
            Skin::Gnome => (ButtonVariant::Quiet, false),
        };
        let view = cx.new(|view_cx| {
            SnippetsView::new(theme, variant, labelled, source, shell, window, view_cx)
        });
        // The terminal's menu lists them, so they are read once now; the popover
        // and every change read them again.
        view.update(cx, |view, view_cx| view.load(false, window, view_cx));
        self.snippets = Some(view);
        cx.notify();
    }

    /// The snippets popover view, when the window has snippets.
    #[must_use]
    pub fn snippets_view(&self) -> Option<gpui::Entity<SnippetsView>> {
        self.snippets.clone()
    }

    /// The open New, Edit or Delete snippet dialog.
    #[must_use]
    pub fn snippet_dialog(&self) -> Option<gpui::Entity<SnippetDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Snippet(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The host of the active tab, for the popover's host filter.
    #[must_use]
    pub fn active_snippet_host(&self, cx: &App) -> Option<String> {
        self.active_host(cx)
    }

    /// Open the snippets popover for the active tab, or close it.
    pub(super) fn toggle_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.active_host(cx);
        if let Some(snippets) = self.snippets.clone() {
            snippets.update(cx, |view, view_cx| view.toggle(host, window, view_cx));
        }
    }

    /// Insert a snippet's text at the active tab's prompt through the paste
    /// path: one line goes straight in, text with a line break opens Paste
    /// review. It never sends Return by itself: line breaks at the end are
    /// dropped, so a snippet that ends with one does not run.
    pub fn insert_snippet_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.trim_end_matches(['\r', '\n']);
        if !text.is_empty() {
            self.insert_history_text(text.to_owned(), window, cx);
        }
    }

    /// Show the New snippet form (`snippet` is none), the Edit form for
    /// `snippet`, or, with `delete` set, the confirmation that deletes it.
    pub(crate) fn open_snippet_dialog(
        &mut self,
        snippet: Option<Snippet>,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || self.paste_modal.read(cx).is_open() {
            return;
        }
        let Some(snippets) = self.snippets.clone() else {
            return;
        };
        let (source, theme) = (snippets.read(cx).source(), self.theme);
        let opener = snippets.read(cx).popover().read(cx).anchor_focus_handle();
        let dialog = cx.new(|dialog_cx| match snippet {
            Some(snippet) if delete => {
                SnippetDialog::delete(snippet, source, theme, window, dialog_cx)
            }
            snippet => SnippetDialog::edit(snippet, source, theme, window, dialog_cx),
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.dialog = Some(ActiveDialog {
            tab: None,
            kind: DialogKind::Snippet(dialog),
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// A snippet dialog saved or deleted: the list shows what is stored now.
    pub(super) fn snippets_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(snippets) = self.snippets.clone() {
            snippets.update(cx, |view, view_cx| view.load(true, window, view_cx));
        }
    }

    /// The terminal menu's Snippets submenu: the snippets that suit the active
    /// tab's host, and Manage Snippets…. Empty when the window has no snippets.
    pub(super) fn snippet_context_items(&self, cx: &App) -> Vec<ContextMenuItem> {
        let Some(snippets) = &self.snippets else {
            return Vec::new();
        };
        let offered = snippets.read(cx).offered(self.active_host(cx).as_deref());
        let (insert_shell, manage_shell) = (self.weak_self.clone(), self.weak_self.clone());
        snippet_menu_items(
            &offered,
            true,
            move |text, window, cx| {
                let _ = insert_shell.update(cx, |shell, shell_cx| {
                    shell.insert_snippet_text(text, window, shell_cx);
                });
            },
            move |window, cx| {
                let _ = manage_shell.update(cx, |shell, shell_cx| {
                    shell.toggle_snippets(window, shell_cx);
                });
            },
        )
    }
}
