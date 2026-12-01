//! Highlight rules in the window: read from the source, compiled per tab and
//! given to each tab's terminal model (`docs/11` M2-T3).

use std::rc::Rc;

use gpui::{Context, Window};
use nsn_backend::{HighlightRule, compile_rules};
use nsn_core::ConnectTarget;

use super::ShellView;
use crate::highlights_source::HighlightsSource;
use crate::settings::keys as setting_keys;

/// The rules a window applies, and where they are read from.
pub(super) struct HighlightState {
    source: Rc<dyn HighlightsSource>,
    rules: Vec<HighlightRule>,
}

impl ShellView {
    /// Give the window highlight rules: they are read now and again whenever
    /// the settings window changes them.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// keeps highlight rules.
    pub fn set_highlights_source(
        &mut self,
        source: Rc<dyn HighlightsSource>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.highlights = Some(HighlightState {
            source,
            rules: Vec::new(),
        });
        self.reload_highlights(window, cx);
    }

    /// Read the rules again and apply them to every tab.
    pub(super) fn reload_highlights(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(state) = &self.highlights else {
            return;
        };
        let reply = state.source.list();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(rules)) = reply.await else {
                return;
            };
            let _ = this.update(cx, |shell, cx| {
                if let Some(state) = shell.highlights.as_mut() {
                    state.rules = rules;
                }
                shell.apply_highlights(cx);
            });
        })
        .detach();
    }

    /// The rules for a tab opened for `target`: the global ones and those
    /// limited to its saved session. None while the Highlight output setting
    /// is off.
    pub(super) fn highlights_for(&self, target: &ConnectTarget) -> Vec<nsn_term::HighlightRule> {
        let Some(state) = &self.highlights else {
            return Vec::new();
        };
        if !self.current.flag(setting_keys::HIGHLIGHT_ENABLED) {
            return Vec::new();
        }
        let session = match target {
            ConnectTarget::Saved { id, .. } => Some(id.as_str()),
            _ => None,
        };
        compile_rules(&state.rules, session)
    }

    /// Give every tab's terminal the rules that suit it.
    pub(super) fn apply_highlights(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            let rules = self.highlights_for(&tab.target);
            tab.terminal.update(cx, |terminal, terminal_cx| {
                terminal.model().lock().set_highlight_rules(rules);
                terminal_cx.notify();
            });
        }
    }
}
