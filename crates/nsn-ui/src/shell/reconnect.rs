//! Auto-reconnect (`docs/11` M2-T12): a tab that was up and lost its transport
//! waits the saved session's delay and opens its target again, until it is up,
//! the user stops it, or a failure needs the user.

use std::time::Duration;

use gpui::{App, Context, SharedString, Task, Window};
use nsn_core::{ConnectTarget, NextAction};

use super::{ChromeAction, ShellView, TabConnectionState, TabFailure};
use crate::session_settings;

/// How often the countdown in the banner moves.
const TICK: Duration = Duration::from_secs(1);

/// The text of a tab whose connection was lost and that is closed, not reconnecting.
const LOST: &str = "The connection was lost";

/// Whether a tab reconnects by itself when it loses its transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Standing {
    /// It has not been up in this run, so there is nothing to reconnect: a
    /// restored tab starts here.
    NeverUp,
    /// It has been up.
    Up,
    /// The user turned it off for this tab, for good.
    Disabled,
}

impl Standing {
    /// The standing once a session of the tab is up.
    pub(super) const fn up(self) -> Self {
        match self {
            Self::NeverUp => Self::Up,
            other => other,
        }
    }
}

/// A tab's reconnect cycle.
pub(super) struct Reconnect {
    /// The attempt the tab waits for or is making, from 1.
    pub(super) attempt: u32,
    /// Seconds until the attempt starts, or `None` while it is under way.
    pub(super) wait: Option<u32>,
    /// The countdown; dropping it ends the countdown, so a timer of a cycle
    /// that was cancelled, replaced or skipped never fires.
    timer: Option<Task<()>>,
}

impl ShellView {
    /// Whether `pane` waits to reconnect.
    pub(super) fn is_reconnecting(&self, pane: u64) -> bool {
        self.tab_state(pane) == Some(TabConnectionState::Reconnecting)
    }

    /// The reconnect cycle of `pane`, if it is in one.
    pub(super) fn reconnect_of(&self, pane: u64) -> Option<&Reconnect> {
        self.tabs
            .iter()
            .find(|tab| tab.id == pane)
            .and_then(|tab| tab.reconnect.as_ref())
    }

    /// End `pane`'s cycle, if any.
    pub(super) fn clear_reconnect(&mut self, pane: u64) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == pane) {
            tab.reconnect = None;
        }
    }

    /// The seconds `pane` waits between attempts, when it reconnects by itself:
    /// it has been up, the user has not turned it off for the tab, and its
    /// saved session (or that session's profile) asks for it.
    fn reconnect_delay_of(&self, pane: u64) -> Option<u32> {
        let tab = self.tabs.iter().find(|tab| tab.id == pane)?;
        if tab.standing != Standing::Up {
            return None;
        }
        let ConnectTarget::Saved { id, .. } = &tab.target else {
            return None;
        };
        let session = self.session(id)?;
        let profile = session
            .credential_profile_id
            .as_deref()
            .and_then(|profile| self.profile(profile));
        session_settings::auto_reconnect(session, profile).then(|| {
            u32::try_from(session_settings::reconnect_delay(session, profile).clamp(1, 60))
                .unwrap_or(1)
        })
    }

    /// An up session of `pane` lost its transport: wait to reconnect when the
    /// tab does, else show it closed.
    pub(super) fn on_connection_lost(
        &mut self,
        pane: u64,
        detail: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attempt = self
            .reconnect_of(pane)
            .map_or(1, |cycle| cycle.attempt.saturating_add(1));
        if let Some(delay) = self.reconnect_delay_of(pane) {
            self.wait_to_reconnect(pane, attempt, delay, window, cx);
        } else {
            self.clear_reconnect(pane);
            self.set_connection_state(
                pane,
                TabConnectionState::Closed,
                Some(SharedString::from(detail)),
                cx,
            );
        }
    }

    /// An attempt of `pane`'s cycle failed. Returns whether another is
    /// scheduled: it is unless the failure needs the user (a host key, the
    /// vault, a sign-in, a setting) or the tab no longer reconnects by itself.
    pub(super) fn retry_after_failure(
        &mut self,
        pane: u64,
        failure: &TabFailure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(cycle) = self.reconnect_of(pane) else {
            return false;
        };
        let attempt = cycle.attempt.saturating_add(1);
        let retryable = matches!(failure.next, None | Some(NextAction::Retry));
        if let Some(delay) = self.reconnect_delay_of(pane).filter(|_| retryable) {
            self.wait_to_reconnect(pane, attempt, delay, window, cx);
            true
        } else {
            self.clear_reconnect(pane);
            false
        }
    }

    /// Show `pane` as reconnecting and count `delay` seconds down to `attempt`.
    fn wait_to_reconnect(
        &mut self,
        pane: u64,
        attempt: u32,
        delay: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let timer = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let done = this
                    .update_in(cx, |shell, window, cx| {
                        shell.reconnect_tick(pane, window, cx)
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        });
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == pane) {
            tab.reconnect = Some(Reconnect {
                attempt,
                wait: Some(delay),
                timer: Some(timer),
            });
        }
        self.set_connection_state(
            pane,
            TabConnectionState::Reconnecting,
            Some(SharedString::new_static(LOST)),
            cx,
        );
        cx.notify();
    }

    /// One second passed for `pane`. Returns whether the countdown is over.
    fn reconnect_tick(&mut self, pane: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(cycle) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.id == pane)
            .and_then(|tab| tab.reconnect.as_mut())
        else {
            return true;
        };
        let Some(wait) = cycle.wait.as_mut() else {
            return true;
        };
        *wait = wait.saturating_sub(1);
        if *wait == 0 {
            self.reconnect(pane, window, cx);
            return true;
        }
        cx.notify();
        false
    }

    /// The cycle's attempt starts now: the countdown is over or was skipped.
    pub(super) fn begin_reconnect_attempt(&mut self, pane: u64) {
        if let Some(cycle) = self
            .tabs
            .iter_mut()
            .find(|tab| tab.id == pane)
            .and_then(|tab| tab.reconnect.as_mut())
        {
            cycle.wait = None;
            cycle.timer = None;
        }
    }

    /// Stop waiting to reconnect: the tab is closed and keeps its Reconnect button.
    pub(super) fn cancel_reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.active_pane_id(cx) else {
            return;
        };
        if !self.is_reconnecting(pane) {
            return;
        }
        self.clear_reconnect(pane);
        self.set_connection_state(
            pane,
            TabConnectionState::Closed,
            Some(SharedString::new_static(LOST)),
            cx,
        );
        self.refresh_actions(window, cx);
        cx.notify();
    }

    /// Stop waiting to reconnect, and never reconnect this tab by itself again.
    /// The saved session is unchanged.
    pub(super) fn disable_auto_reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active_pane_id(cx)
            && self.is_reconnecting(pane)
            && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == pane)
        {
            tab.standing = Standing::Disabled;
        }
        self.cancel_reconnect(window, cx);
    }

    /// The banner text of a tab waiting to reconnect.
    pub(super) fn reconnect_message(&self, pane: u64) -> Option<SharedString> {
        let cycle = self.reconnect_of(pane)?;
        Some(SharedString::from(format!(
            "Connection lost \u{b7} Reconnecting in {} s \u{b7} attempt {}",
            cycle.wait?, cycle.attempt
        )))
    }
}

impl ShellView {
    /// Whether a reconnect action works now, or `None` for any other action.
    /// Cancel and Don't Auto-Reconnect are disabled, not hidden, outside a
    /// reconnect cycle, so the Session menu does not jump.
    pub(super) fn reconnect_action_works(&self, action: ChromeAction, cx: &App) -> Option<bool> {
        let state = self.tab_strip.read(cx).active_tab().map(|tab| tab.state);
        match action {
            ChromeAction::Reconnect => Some(matches!(
                state,
                Some(
                    TabConnectionState::Closed
                        | TabConnectionState::Failed
                        | TabConnectionState::Reconnecting
                )
            )),
            ChromeAction::CancelReconnect | ChromeAction::DisableAutoReconnect => Some(
                self.active_pane_id(cx)
                    .is_some_and(|pane| self.is_reconnecting(pane)),
            ),
            _ => None,
        }
    }
}
