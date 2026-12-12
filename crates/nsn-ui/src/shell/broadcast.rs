//! Broadcast Command (`docs/11` M2-T12): one command run on the sessions
//! selected in the sidebar, each over its own connection.
//!
//! **Broadcast Command…** needs two or more saved sessions in the selection.
//! The modal asks for the command and a timeout. Before anything is sent the
//! command passes the command warning once, judged against every target's
//! flavour and name; Session Guard then judges each target in the backend, and
//! a target it holds in Enforce mode is listed and not run. The results modal
//! fills as targets finish.

use std::rc::Rc;
use std::time::Duration;

use gpui::{AppContext, Context, Window};
use nsn_backend::iso8601_utc;
use nsn_core::BulkRequest;
use nsn_term::CliFlavour;
use nsn_term::safety::{Analysis, analyse};

use super::{DialogKind, ShellView};
use crate::broadcast::DEFAULT_TIMEOUT;
use crate::bulk_source::BulkSource;
use crate::dialogs::{
    BroadcastDialog, BroadcastDraft, BroadcastResultsDialog, BroadcastRun, CommandWarningDialog,
    DialogEvent,
};
use crate::skin::ChromeAction;

/// The saved sessions a broadcast goes to, as id and name.
pub(super) type Targets = Vec<(String, String)>;

impl ShellView {
    /// Give the window Broadcast Command. Call it once, right after
    /// [`ShellView::new`], only when the backend serves it: a window without
    /// it shows no Broadcast Command item (`docs/06` §10).
    pub fn set_bulk_source(
        &mut self,
        source: Rc<dyn BulkSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bulk = Some(source);
        self.refresh_actions(window, cx);
    }

    /// Whether Broadcast Command works now (two or more saved sessions are
    /// selected), or `None` for any other action.
    pub(super) fn broadcast_action_works(
        &self,
        action: ChromeAction,
        cx: &gpui::App,
    ) -> Option<bool> {
        (action == ChromeAction::BroadcastCommand).then(|| self.selected_sessions(cx).len() > 1)
    }

    /// Open the modal for the sessions selected in the sidebar.
    pub(super) fn open_broadcast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_dialog(cx) || self.bulk.is_none() {
            return;
        }
        let targets = self.broadcast_targets(&self.selected_sessions(cx));
        if targets.len() > 1 {
            self.show_broadcast(targets, "", DEFAULT_TIMEOUT, window, cx);
        }
    }

    fn broadcast_targets(&self, ids: &[String]) -> Targets {
        ids.iter()
            .map(|id| {
                let name = self
                    .session(id)
                    .map_or_else(|| id.clone(), |session| session.name.clone());
                (id.clone(), name)
            })
            .collect()
    }

    fn show_broadcast(
        &mut self,
        targets: Targets,
        command: &str,
        timeout_secs: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| {
            BroadcastDialog::new(targets, command, timeout_secs, theme, window, dialog_cx)
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::Broadcast(dialog), subscription, window, cx);
    }

    /// The command warning's worst finding over every line and every target,
    /// or `None` when it is off or finds nothing.
    fn broadcast_warning(&self, targets: &Targets, command: &str) -> Option<Analysis> {
        if !self.command_safety_on() {
            return None;
        }
        let mut worst: Option<Analysis> = None;
        for (id, name) in targets {
            let flavour = CliFlavour::from_id(
                self.session(id)
                    .and_then(|session| session.cli_flavour.as_deref()),
            );
            for line in command.lines() {
                let found = analyse(line, flavour, Some(name));
                let outranks = |held: &Analysis| found.level > held.level;
                if found.flagged() && worst.as_ref().is_none_or(outranks) {
                    worst = Some(found);
                }
            }
        }
        worst
    }

    /// Execute was chosen: ask the command warning once, or run.
    pub(super) fn on_broadcast_composed(
        &mut self,
        targets: Targets,
        draft: BroadcastDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(analysis) = self.broadcast_warning(&targets, &draft.command) else {
            self.run_broadcast(&targets, &draft, window, cx);
            return;
        };
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog =
            cx.new(|dialog_cx| CommandWarningDialog::new(&analysis, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(
            DialogKind::BroadcastWarning(dialog, targets, draft),
            subscription,
            window,
            cx,
        );
    }

    /// The command warning over a broadcast ended: **Proceed Anyway** runs it;
    /// Cancel, or a safer command chosen from its alternatives, brings the
    /// first modal back with that command in it.
    pub(super) fn on_broadcast_warning_answer(
        &mut self,
        targets: &Targets,
        draft: &BroadcastDraft,
        event: &DialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DialogEvent::Answered { .. } => self.run_broadcast(targets, draft, window, cx),
            DialogEvent::Alternative(command) => {
                self.show_broadcast(targets.clone(), command, draft.timeout_secs, window, cx);
            }
            _ => {
                self.show_broadcast(
                    targets.clone(),
                    &draft.command,
                    draft.timeout_secs,
                    window,
                    cx,
                );
            }
        }
    }

    fn run_broadcast(
        &mut self,
        targets: &Targets,
        draft: &BroadcastDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.bulk.clone() else {
            return;
        };
        let reply = source.run(BulkRequest {
            sessions: targets.iter().map(|(id, _)| id.clone()).collect(),
            command: draft.command.clone(),
            timeout: Duration::from_secs(draft.timeout_secs),
        });
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let count = targets.len();
        let run = BroadcastRun {
            title: format!("Broadcast Results ({count})"),
            command: draft.command.clone(),
            executed: iso8601_utc(crate::ago::unix_now()),
            total: count,
        };
        let dialog =
            cx.new(|dialog_cx| BroadcastResultsDialog::new(run, source, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        let weak = dialog.downgrade();
        // Dropping the task drops the stream, which stops the targets still running.
        self.broadcast_run = Some(cx.spawn_in(window, async move |_this, cx| {
            let mut events = match reply.await {
                Ok(Ok(events)) => events,
                Ok(Err(failure)) => {
                    let _ =
                        weak.update(cx, |dialog, dialog_cx| dialog.fail(failure.text, dialog_cx));
                    return;
                }
                Err(_) => {
                    let _ = weak.update(cx, |dialog, dialog_cx| {
                        dialog.fail("Broadcast Command did not answer.".to_owned(), dialog_cx);
                    });
                    return;
                }
            };
            while let Some(event) = events.recv().await {
                if weak
                    .update(cx, |dialog, dialog_cx| dialog.push(event, dialog_cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = weak.update(cx, BroadcastResultsDialog::finish);
        }));
        self.present(
            DialogKind::BroadcastResults(dialog),
            subscription,
            window,
            cx,
        );
    }

    /// The open Broadcast Command modal, for tests and tools.
    #[must_use]
    pub fn broadcast_dialog(&self) -> Option<gpui::Entity<BroadcastDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Broadcast(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The command warning over a broadcast, for tests and tools.
    #[must_use]
    pub fn broadcast_warning_dialog(&self) -> Option<gpui::Entity<CommandWarningDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::BroadcastWarning(dialog, ..)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open results modal, for tests and tools.
    #[must_use]
    pub fn broadcast_results_dialog(&self) -> Option<gpui::Entity<BroadcastResultsDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::BroadcastResults(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }
}
