//! Saved layouts and the palette's history in the window (`docs/11`
//! M2-T14): Save Layout…, Open Layout… and what the palette keeps between
//! runs.
//!
//! A layout holds targets only, as the layout of the last run does: no
//! secret, no password and no terminal content.

use std::rc::Rc;

use gpui::{App, AppContext, Context, SharedString, Window};
use nsn_backend::PALETTE_HISTORY_KEY;

use super::{DialogKind, ShellView};
use crate::dialogs::LayoutNameDialog;
use crate::layout::SavedLayout;
use crate::palette::History;
use crate::settings::Served;
use crate::workspace_source::WorkspaceSource;

/// The name Save Layout… suggests.
const SUGGESTED_NAME: &str = "My layout";

impl ShellView {
    /// Give the window the application state and saved layouts: Save Layout…,
    /// Open Layout… and Saved Layouts… exist from now on.
    pub fn set_workspace_source(
        &mut self,
        source: Rc<dyn WorkspaceSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace = Some(source);
        self.refresh_actions(window, cx);
    }

    /// Tell the window which settings pages exist, so the palette lists
    /// exactly the pages and rows the settings window shows.
    pub fn set_served(&mut self, served: Served) {
        self.served = served;
    }

    /// Ask for a name, then save the window's tabs and splits under it.
    pub(super) fn save_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.workspace.clone() else {
            return;
        };
        if !self.can_open_dialog(cx) {
            return;
        }
        let mut saved = self.layout_snapshot(window, cx);
        if saved.tabs.is_empty() {
            self.note = Some(SharedString::new_static(
                "There is nothing in this window to save",
            ));
            cx.notify();
            return;
        }
        // A layout opens where a new window would; the window's place is not part of it.
        saved.bounds = None;
        let Ok(definition) = SavedLayout::new(vec![saved]).to_definition() else {
            self.note = Some(SharedString::new_static("The layout could not be saved"));
            cx.notify();
            return;
        };
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| {
            LayoutNameDialog::new(definition, SUGGESTED_NAME, source, theme, window, dialog_cx)
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::LayoutName(dialog), subscription, window, cx);
    }

    /// Keep what the palette remembers for the next run.
    pub(super) fn save_palette_history(&self, cx: &mut Context<Self>) {
        if let Some(source) = &self.workspace {
            drop(source.set_state(PALETTE_HISTORY_KEY, History::encoded(cx)));
        }
    }
}

/// Read what the last run's palette remembered, once, before the first window.
pub fn restore_palette_history(source: &Rc<dyn WorkspaceSource>, cx: &mut App) {
    let reply = source.state(PALETTE_HISTORY_KEY);
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(stored))) = reply.await {
            cx.update(|cx| History::restore(cx, &stored));
        }
    })
    .detach();
}
