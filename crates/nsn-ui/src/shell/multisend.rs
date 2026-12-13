//! Multi-send (`docs/11` M2-T12): what is typed or pasted into a tab with it on
//! goes to every other tab of the window with it on, each through that tab's own
//! input, so each target's Session Guard judges the line in its own session.
//!
//! Turning it on asks first: the Broadcast confirm lists the tabs that will
//! receive input and those left out, with why. Turning it off needs no
//! confirmation. A tab stays on while it closes, fails or reconnects, and
//! receives input only while it is connected; a tab that goes away leaves the
//! set with it.

use gpui::{App, AppContext, Context, Window};

use super::{ActiveDialog, DialogKind, LocalTab, ShellView, TabConnectionState};
use crate::dialogs::{DialogEvent, MultiSendDialog, MultiSendPlan};
use crate::skin::ChromeAction;

/// Why a tab cannot take part in multi-send now, or `None` when it can.
fn exclusion(tab: &LocalTab) -> Option<&'static str> {
    if tab.playback.is_some() {
        Some("playback takes no input")
    } else if tab.state == TabConnectionState::Connected {
        None
    } else {
        Some("not connected")
    }
}

impl ShellView {
    /// Whether multi-send is on for `pane`.
    #[must_use]
    pub fn is_multi_send(&self, pane: u64) -> bool {
        self.tabs.iter().any(|tab| tab.id == pane && tab.multi_send)
    }

    /// Whether `pane` could take part now.
    fn multi_send_eligible(&self, pane: u64) -> bool {
        self.tabs
            .iter()
            .any(|tab| tab.id == pane && exclusion(tab).is_none())
    }

    /// The panes of the selected tab that are on or could be turned on.
    fn multi_send_candidates(&self, cx: &App) -> Vec<u64> {
        let Some(group) = self.active_group(cx) else {
            return Vec::new();
        };
        group
            .panes
            .iter()
            .copied()
            .filter(|pane| self.is_multi_send(*pane) || self.multi_send_eligible(*pane))
            .collect()
    }

    /// Whether every pane of the selected tab that takes part is on, and one does.
    fn multi_send_all_on(&self, cx: &App) -> bool {
        let candidates = self.multi_send_candidates(cx);
        !candidates.is_empty() && candidates.iter().all(|pane| self.is_multi_send(*pane))
    }

    /// The multi-send actions that are on now, for the labels that say what
    /// choosing them does.
    pub(super) fn multi_send_on(&self, cx: &App) -> Vec<ChromeAction> {
        let mut on = Vec::new();
        if self
            .active_pane_id(cx)
            .is_some_and(|pane| self.is_multi_send(pane))
        {
            on.push(ChromeAction::ToggleMultiSend);
        }
        if self.multi_send_all_on(cx) {
            on.push(ChromeAction::ToggleMultiSendAll);
        }
        on
    }

    /// Whether a multi-send action works now, or `None` for any other action.
    /// Both are disabled, not hidden, while nothing applies.
    pub(super) fn multi_send_action_works(&self, action: ChromeAction, cx: &App) -> Option<bool> {
        match action {
            ChromeAction::ToggleMultiSend => Some(
                self.active_pane_id(cx)
                    .is_some_and(|pane| self.is_multi_send(pane) || self.multi_send_eligible(pane)),
            ),
            ChromeAction::ToggleMultiSendAll => Some(!self.multi_send_candidates(cx).is_empty()),
            _ => None,
        }
    }

    /// Turn multi-send off for the selected tab, or ask to turn it on.
    pub(super) fn toggle_multi_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.active_pane_id(cx) else {
            return;
        };
        if self.is_multi_send(pane) {
            self.set_multi_send(&[pane], false, window, cx);
        } else if self.multi_send_eligible(pane) {
            self.ask_multi_send(vec![pane], window, cx);
        }
    }

    /// Turn multi-send off for every pane of the selected tab, or ask to turn
    /// it on for every pane that can take part.
    pub(super) fn toggle_multi_send_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let candidates = self.multi_send_candidates(cx);
        if self.multi_send_all_on(cx) {
            self.set_multi_send(&candidates, false, window, cx);
        } else {
            let enable = candidates
                .into_iter()
                .filter(|pane| !self.is_multi_send(*pane))
                .collect::<Vec<_>>();
            if !enable.is_empty() {
                self.ask_multi_send(enable, window, cx);
            }
        }
    }

    fn set_multi_send(
        &mut self,
        panes: &[u64],
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for tab in self.tabs.iter_mut().filter(|tab| panes.contains(&tab.id)) {
            tab.multi_send = on;
        }
        for pane in panes {
            self.sync_strip_for_pane(*pane, cx);
        }
        self.refresh_actions(window, cx);
        cx.notify();
    }

    /// What the Broadcast confirm lists if `enable` turns on.
    fn multi_send_plan(&self, enable: Vec<u64>, cx: &App) -> MultiSendPlan {
        let panes = self.groups.iter().flat_map(|group| group.panes.iter());
        let mut targets = Vec::new();
        let mut excluded = Vec::new();
        for tab in panes.filter_map(|pane| self.tabs.iter().find(|tab| tab.id == *pane)) {
            if let Some(reason) = exclusion(tab) {
                excluded.push((tab.title.to_string(), reason.to_owned()));
            } else if tab.multi_send || enable.contains(&tab.id) {
                targets.push(tab.title.to_string());
            }
        }
        let files = self
            .tab_strip
            .read(cx)
            .tabs()
            .iter()
            .filter(|data| self.is_files_tab(data.id))
            .map(|data| (data.title.to_string(), "file browser".to_owned()));
        excluded.extend(files);
        let topologies = self
            .tab_strip
            .read(cx)
            .tabs()
            .iter()
            .filter(|data| self.is_topology_tab(data.id))
            .map(|data| (data.title.to_string(), "topology".to_owned()));
        excluded.extend(topologies);
        MultiSendPlan {
            enable,
            targets,
            excluded,
        }
    }

    fn ask_multi_send(&mut self, enable: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() || self.paste_modal.read(cx).is_open() {
            return;
        }
        let plan = self.multi_send_plan(enable, cx);
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| MultiSendDialog::new(plan, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.dialog = Some(ActiveDialog {
            tab: None,
            kind: DialogKind::MultiSend(dialog),
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The Broadcast confirm ended: confirming turns multi-send on for the
    /// panes it listed that can still take part; anything else changes nothing.
    pub(super) fn on_multi_send_answer(
        &mut self,
        plan: &MultiSendPlan,
        event: &DialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, DialogEvent::Answered { .. }) {
            return;
        }
        let panes = plan
            .enable
            .iter()
            .copied()
            .filter(|pane| self.multi_send_eligible(*pane))
            .collect::<Vec<_>>();
        self.set_multi_send(&panes, true, window, cx);
    }

    /// The open Broadcast confirm, for tests and tools.
    #[must_use]
    pub fn multi_send_dialog(&self) -> Option<gpui::Entity<MultiSendDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::MultiSend(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The other panes that receive what `source` is sent: those with
    /// multi-send on that are connected, when `source` has it on too.
    fn multi_send_targets(&self, source: u64) -> Vec<u64> {
        if !self.is_multi_send(source) {
            return Vec::new();
        }
        self.tabs
            .iter()
            .filter(|tab| tab.id != source && tab.multi_send && exclusion(tab).is_none())
            .map(|tab| tab.id)
            .collect()
    }

    /// Write `bytes` the user typed to `source`, and to the panes multi-send
    /// adds, each through its own input.
    pub(super) fn send_typed(&self, source: u64, bytes: Vec<u8>) {
        for target in self.multi_send_targets(source) {
            self.write_tab(target, bytes.clone());
        }
        self.write_tab(source, bytes);
    }

    /// Paste `text` into the panes multi-send adds to `source`, each encoded
    /// by its own terminal.
    pub(super) fn mirror_paste(&self, source: u64, text: &str, cx: &App) {
        for target in self.multi_send_targets(source) {
            self.write_paste(target, text, cx);
        }
    }
}
