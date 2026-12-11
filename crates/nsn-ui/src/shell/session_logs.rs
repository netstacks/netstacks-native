//! Session logs: a session's output written to a file as it runs
//! (`docs/11` M2-T11).
//!
//! Start Session Log… acts on the active pane's session through a modal that
//! asks for the file's name, its format and whether lines carry timestamps; a
//! saved session with "Log to file automatically" starts when it connects. A
//! running log shows as the LOG badge and in the session details.

use std::rc::Rc;

use gpui::{App, AppContext, Context, SharedString, Window};
use nsn_core::{ConnectTarget, LogRequest, SessionLog, SessionLogFormat};

use super::{ActiveDialog, DialogKind, ShellView};
use crate::dialogs::SessionLogDialog;
use crate::session_logs_source::SessionLogSource;
use crate::settings::keys as setting_keys;
use crate::skin::TabConnectionState;

impl ShellView {
    /// Give the window the session logs a backend keeps. Call it once, right
    /// after [`ShellView::new`], only when session logs work: a window without
    /// them shows no log control (`docs/06` §10).
    pub fn set_session_logs_source(
        &mut self,
        source: Rc<dyn SessionLogSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.session_logs = Some(source);
        self.refresh_actions(window, cx);
    }

    /// Whether `target`'s saved session logs itself when it connects.
    pub(super) fn auto_log_for(&self, target: &ConnectTarget) -> bool {
        let ConnectTarget::Saved { id, .. } = target else {
            return false;
        };
        self.session(id).is_some_and(|session| session.log_to_file)
    }

    /// The log running in `pane`, if one is.
    #[must_use]
    pub fn log_in(&self, pane: u64) -> Option<SessionLog> {
        self.tabs
            .iter()
            .find(|tab| tab.id == pane)
            .and_then(|tab| tab.session_log.clone())
    }

    /// Whether Start Session Log applies to the active pane: a live session
    /// that is not logging yet.
    pub(super) fn can_start_log(&self, cx: &App) -> bool {
        self.session_logs.is_some()
            && self.active_pane_id(cx).is_some_and(|pane| {
                self.tabs.iter().any(|tab| {
                    tab.id == pane
                        && tab.playback.is_none()
                        && tab.session_log.is_none()
                        && tab.session.is_some()
                        && tab.state == TabConnectionState::Connected
                })
            })
    }

    /// Whether Stop Session Log applies to the active pane.
    pub(super) fn can_stop_log(&self, cx: &App) -> bool {
        self.active_pane_id(cx)
            .is_some_and(|pane| self.log_in(pane).is_some())
    }

    /// The format and timestamps a new log starts with, from the settings.
    pub(super) fn log_defaults(&self) -> (SessionLogFormat, bool) {
        let format = match self
            .current
            .text(setting_keys::SESSION_LOGS_FORMAT)
            .as_str()
        {
            "raw" => SessionLogFormat::Raw,
            "html" => SessionLogFormat::Html,
            _ => SessionLogFormat::Plain,
        };
        (
            format,
            self.current.flag(setting_keys::SESSION_LOGS_TIMESTAMPS),
        )
    }

    /// The request a log of `pane`'s session starts with: the pane's title and
    /// the settings' defaults. The directory comes from the settings when the
    /// log starts.
    fn log_request(&self, pane: u64) -> Option<LogRequest> {
        let tab = self.tabs.iter().find(|tab| tab.id == pane)?;
        let (format, timestamps) = self.log_defaults();
        Some(LogRequest {
            name: tab.title.to_string(),
            format,
            timestamps,
            directory: None,
        })
    }

    /// Stop logging the active pane's session.
    pub(super) fn stop_session_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active_pane_id(cx) {
            self.stop_session_log_pane(pane, window, cx);
        }
    }

    /// Open the Start Session Log modal for the active pane.
    pub(super) fn open_session_log_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() || !self.can_start_log(cx) {
            return;
        }
        let Some(pane) = self.active_pane_id(cx) else {
            return;
        };
        let title = self
            .tabs
            .iter()
            .find(|tab| tab.id == pane)
            .map_or_else(String::new, |tab| tab.title.to_string());
        let (format, timestamps) = self.log_defaults();
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| {
            SessionLogDialog::new(&title, format, timestamps, theme, window, dialog_cx)
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.dialog = Some(ActiveDialog {
            tab: Some(pane),
            kind: DialogKind::SessionLog(dialog),
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Start `pane`'s session logging under `request`.
    pub(super) fn start_session_log_pane(
        &mut self,
        pane: u64,
        mut request: LogRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.session_logs.clone() else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == pane) else {
            return;
        };
        let Some(session) = tab.session.clone() else {
            return;
        };
        if request.directory.is_none() {
            let directory = self.current.text(setting_keys::SESSION_LOGS_DIRECTORY);
            request.directory = (!directory.is_empty()).then_some(directory);
        }
        let reply = source.start(&session, request);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let note =
                    match outcome {
                        Ok(Ok(log)) => {
                            // The tab may have moved on to another session meanwhile.
                            if let Some(tab) = this.tabs.iter_mut().find(|tab| {
                                tab.id == pane && tab.session.as_ref() == Some(&session)
                            }) {
                                tab.session_log = Some(log.clone());
                            }
                            format!("Logging to {}", log.path)
                        }
                        Ok(Err(failure)) => format!("Session log did not start: {}", failure.text),
                        Err(_) => {
                            "Session log did not start: the session logs did not answer.".to_owned()
                        }
                    };
                this.note = Some(SharedString::from(note));
                this.refresh_actions(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Stop logging `pane`'s session.
    fn stop_session_log_pane(&mut self, pane: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.session_logs.clone() else {
            return;
        };
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == pane) else {
            return;
        };
        let Some(session) = tab.session.clone() else {
            return;
        };
        let Some(log) = tab.session_log.take() else {
            return;
        };
        let name = log.name.clone();
        let reply = source.stop(&session);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.note = Some(SharedString::from(match outcome {
                    Ok(Ok(Some(log))) => format!("Saved the log {}", log.path),
                    Ok(Ok(None)) => format!("Stopped the log {name}"),
                    Ok(Err(failure)) => format!("Log {name} did not stop: {}", failure.text),
                    Err(_) => format!("Log {name} did not stop: the session logs did not answer."),
                }));
                this.refresh_actions(window, cx);
                cx.notify();
            });
        })
        .detach();
        self.refresh_actions(window, cx);
        cx.notify();
    }

    /// A session came up in `pane`: start its automatic log.
    pub(super) fn on_session_log_running(
        &mut self,
        pane: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wants = self
            .tabs
            .iter()
            .any(|tab| tab.id == pane && tab.auto_log && tab.session_log.is_none());
        if !wants || self.session_logs.is_none() {
            return;
        }
        if let Some(request) = self.log_request(pane) {
            self.start_session_log_pane(pane, request, window, cx);
        }
    }

    /// `pane`'s session ended, and the backend ended its log with it.
    pub(super) fn log_session_ended(&mut self, pane: u64) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == pane) {
            tab.session_log = None;
        }
    }
}
