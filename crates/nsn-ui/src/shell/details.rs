//! The Session details and Host key popovers (`docs/06` §7) and what feeds them.

use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext, ClipboardItem, Context, SharedString, Window};
use nsn_core::{ConnectTarget, HostKeyEndpoint, HostKeyRecord, SessionProtocol};

use super::{ActiveDialog, DialogKind, HostKeysUi, LocalTab, ShellView};
use crate::dialogs::UnpinDialog;
use crate::host_key_source::HostKeySource;
use crate::sessions_source::{SourceFailure, SourceReply};
use crate::skin::{ChromeAction, TabConnectionState};
use crate::titles;
use crate::widgets::{InfoContent, InfoRow, PopoverItem};

/// How often an open Session details popover refreshes its uptime and counts.
const REFRESH: Duration = Duration::from_secs(1);

/// Where a pane's session goes, as far as the details can tell.
pub(super) enum Endpoint {
    /// A shell on this computer.
    Local,
    /// An SSH server.
    Ssh {
        host: String,
        port: u16,
        user: Option<String>,
    },
    /// A saved session that is gone or is not one of these.
    Unknown,
}

impl ShellView {
    /// Give the window the trust store behind the Host key popover.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// serves host-key pinning, and build the action set with
    /// [`ActionSet::with_host_keys`](crate::skin::ActionSet::with_host_keys).
    pub fn set_host_key_source(&mut self, source: Rc<dyn HostKeySource>) {
        self.host_keys = Some(HostKeysUi {
            source,
            keys: Vec::new(),
        });
    }

    /// The Session details popover.
    #[must_use]
    pub fn session_details_popover(&self) -> gpui::Entity<crate::widgets::Popover> {
        self.details.popover()
    }

    /// The Host key popover.
    #[must_use]
    pub fn host_key_popover(&self) -> gpui::Entity<crate::widgets::Popover> {
        self.host_key_popover.popover()
    }

    /// The Split menu of the chrome.
    #[must_use]
    pub fn split_menu(&self) -> gpui::Entity<crate::widgets::Popover> {
        self.split_menu.clone()
    }

    /// What the Session details popover shows now.
    #[must_use]
    pub fn session_details(&self) -> InfoContent {
        self.details.content()
    }

    /// What the Host key popover shows now.
    #[must_use]
    pub fn host_key_content(&self) -> InfoContent {
        self.host_key_popover.content()
    }

    /// The trusted keys the Host key popover lists, in order.
    #[must_use]
    pub fn trusted_keys(&self) -> &[HostKeyRecord] {
        self.host_keys.as_ref().map_or(&[], |ui| ui.keys.as_slice())
    }

    // ----- the active pane's endpoint -----------------------------------------

    /// The header's subtitle for the active pane, its parts joined by " · ":
    /// "SSH · admin@core-rtr-01:2200", "Local shell · ~/src", and the state
    /// when the session is not connected.
    pub(super) fn active_subtitle(&self, cx: &App) -> SharedString {
        // A topology is a file: its subtitle is where the file is.
        if let Some(view) = self.active_topology_view(cx) {
            let Some(location) = view.read(cx).location() else {
                return SharedString::new_static("Unsaved \u{b7} not on disk");
            };
            return self
                .topology_path(location)
                .map_or_else(SharedString::default, |path| {
                    SharedString::from(path.display().to_string())
                });
        }
        if let Some(view) = self.active_files_view(cx) {
            let view = view.read(cx);
            return SharedString::from(match view.cwd() {
                "" => format!("SFTP \u{b7} {}", view.host()),
                cwd => format!("SFTP \u{b7} {} \u{b7} {cwd}", view.host()),
            });
        }
        let Some(pane) = self.active_pane(cx) else {
            return self.status_text(cx);
        };
        // A playback tab replays a recording file and runs no shell, so its
        // header names the kind of tab instead of a protocol and a host.
        if pane.playback.is_some() {
            return SharedString::new_static("Playback");
        }
        let mut parts = Vec::new();
        match self.endpoint_of(&pane.target) {
            Endpoint::Local => {
                parts.push("Local shell".to_owned());
                // The whole folder: from OSC 7, or else from the shell's title.
                parts.extend(pane.place.clone().or_else(|| {
                    pane.device_title
                        .as_deref()
                        .and_then(titles::place_from_title)
                }));
            }
            Endpoint::Ssh { host, port, user } => {
                parts.push("SSH".to_owned());
                let user = pane
                    .stats
                    .as_ref()
                    .and_then(|stats| stats.connection())
                    .map(|connection| connection.user)
                    .or(user);
                let port = if port == 22 {
                    String::new()
                } else {
                    format!(":{port}")
                };
                parts.push(match user {
                    Some(user) => format!("{user}@{host}{port}"),
                    None => format!("{host}{port}"),
                });
                if let Some(first) = self.jump_chain_of(pane).first() {
                    parts.push(format!("via {first}"));
                }
            }
            Endpoint::Unknown => parts.push(protocol_name(&pane.target).to_owned()),
        }
        if pane.state != TabConnectionState::Connected {
            parts.push(pane.state.label().to_owned());
        }
        SharedString::from(parts.join(" \u{b7} "))
    }

    pub(super) fn endpoint_of(&self, target: &ConnectTarget) -> Endpoint {
        match target {
            ConnectTarget::LocalShell { .. } => Endpoint::Local,
            ConnectTarget::Ssh {
                host, port, user, ..
            } => Endpoint::Ssh {
                host: host.clone(),
                port: *port,
                user: user.clone(),
            },
            ConnectTarget::Saved { id, .. } => match self.session(id) {
                Some(session) if session.protocol == SessionProtocol::Local => Endpoint::Local,
                Some(session) if session.protocol == SessionProtocol::Ssh => Endpoint::Ssh {
                    host: session.host.clone().unwrap_or_default(),
                    port: session
                        .port
                        .and_then(|port| u16::try_from(port).ok())
                        .unwrap_or(22),
                    user: session
                        .credential_profile_id
                        .as_deref()
                        .and_then(|profile| self.profile(profile))
                        .and_then(|profile| profile.username.clone()),
                },
                _ => Endpoint::Unknown,
            },
            _ => Endpoint::Unknown,
        }
    }

    fn active_pane<'a>(&'a self, cx: &App) -> Option<&'a LocalTab> {
        let id = self.active_pane_id(cx)?;
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Intermediate jump hop names for `pane`, in connection order: from the
    /// live connection stats once connected, else inferred from the catalogue.
    pub(super) fn jump_chain_of(&self, pane: &LocalTab) -> Vec<String> {
        enum Ref<'a> {
            Host(&'a str),
            Session(&'a str),
        }
        if let Some(chain) = pane
            .stats
            .as_ref()
            .and_then(|stats| stats.connection())
            .map(|connection| connection.jump_chain)
            .filter(|chain| !chain.is_empty())
        {
            return chain;
        }
        let Some(sessions_ui) = &self.sessions else {
            return Vec::new();
        };
        let catalog = &sessions_ui.data;
        let first = match &pane.target {
            ConnectTarget::Saved { id, .. } => {
                let Some(session) = catalog.snapshot.sessions.iter().find(|s| s.id == *id) else {
                    return Vec::new();
                };
                if session.jump_direct {
                    None
                } else if let Some(jh) = session.jump_host_id.as_deref() {
                    Some(Ref::Host(jh))
                } else if let Some(js) = session.jump_session_id.as_deref() {
                    Some(Ref::Session(js))
                } else {
                    session
                        .credential_profile_id
                        .as_deref()
                        .and_then(|pid| catalog.profiles.iter().find(|p| p.id == pid))
                        .and_then(|p| {
                            p.jump_host_id
                                .as_deref()
                                .map(Ref::Host)
                                .or_else(|| p.jump_session_id.as_deref().map(Ref::Session))
                        })
                }
            }
            ConnectTarget::Ssh {
                credential: Some(cref),
                ..
            } => catalog
                .profiles
                .iter()
                .find(|p| p.id == cref.as_str())
                .and_then(|p| {
                    p.jump_host_id
                        .as_deref()
                        .map(Ref::Host)
                        .or_else(|| p.jump_session_id.as_deref().map(Ref::Session))
                }),
            _ => None,
        };
        let mut names = Vec::new();
        let mut cursor = first;
        for _ in 0..nsn_core::limits::MAX_JUMP_HOPS {
            let Some(node) = cursor else {
                break;
            };
            match node {
                Ref::Host(id) => {
                    let Some(hop) = catalog.snapshot.jump_hosts.iter().find(|h| h.id == id) else {
                        break;
                    };
                    names.push(hop.name.clone());
                    cursor = hop.parent_jump_host_id.as_deref().map(Ref::Host);
                }
                Ref::Session(id) => {
                    let Some(sess) = catalog.snapshot.sessions.iter().find(|s| s.id == id) else {
                        break;
                    };
                    names.push(sess.name.clone());
                    cursor = if sess.jump_direct {
                        None
                    } else if let Some(jh) = sess.jump_host_id.as_deref() {
                        Some(Ref::Host(jh))
                    } else {
                        sess.jump_session_id.as_deref().map(Ref::Session)
                    };
                }
            }
        }
        names.reverse();
        names
    }

    /// The host the active pane connects to, when it is an SSH one: what a
    /// snippet's host filter is matched with.
    pub(super) fn active_host(&self, cx: &App) -> Option<String> {
        match self.endpoint_of(&self.active_pane(cx)?.target) {
            Endpoint::Ssh { host, .. } if !host.is_empty() => Some(host),
            _ => None,
        }
    }

    /// The host key endpoint of the active pane, when it is an SSH one.
    pub(super) fn active_host_key_endpoint(&self, cx: &App) -> Option<HostKeyEndpoint> {
        match self.endpoint_of(&self.active_pane(cx)?.target) {
            Endpoint::Ssh { host, port, .. } if !host.is_empty() => {
                Some(HostKeyEndpoint::new(host, port))
            }
            _ => None,
        }
    }

    /// The saved session the active pane was opened from, when it is an SSH one
    /// the catalogue still has.
    pub(super) fn active_saved_session(&self, cx: &App) -> Option<nsn_core::SavedSession> {
        let ConnectTarget::Saved { id, .. } = &self.active_pane(cx)?.target else {
            return None;
        };
        self.session(id)
            .filter(|session| session.protocol == SessionProtocol::Ssh)
            .cloned()
    }

    // ----- Session details ----------------------------------------------------

    /// What the Session details popover lists for the active pane at `now`.
    pub(super) fn details_content(&self, now: Instant, cx: &App) -> InfoContent {
        let Some(pane) = self.active_pane(cx) else {
            return InfoContent {
                notice: Some("There is no session.".into()),
                ..InfoContent::default()
            };
        };
        let endpoint = self.endpoint_of(&pane.target);
        let connection = pane.stats.as_ref().and_then(|stats| stats.connection());
        let mut rows = Vec::new();
        match &endpoint {
            Endpoint::Local => {
                rows.push(InfoRow::new("Host", "This computer"));
                rows.push(InfoRow::new("Protocol", "Local shell"));
            }
            Endpoint::Ssh { host, port, user } => {
                rows.push(InfoRow::new("Host", format!("{host}:{port}")));
                rows.push(InfoRow::new("Protocol", "SSH"));
                let user = connection
                    .as_ref()
                    .map(|connection| connection.user.clone())
                    .or_else(|| user.clone());
                if let Some(user) = user {
                    rows.push(InfoRow::new("User", user));
                }
                let cipher = connection.as_ref().map_or_else(
                    || "Not negotiated yet".to_owned(),
                    |connection| connection.cipher.clone(),
                );
                let kex = connection.as_ref().map_or_else(
                    || "Not negotiated yet".to_owned(),
                    |connection| connection.kex.clone(),
                );
                rows.push(InfoRow::new("Cipher", cipher));
                rows.push(InfoRow::new("Key exchange", kex));
                let jump_chain = self.jump_chain_of(pane);
                if !jump_chain.is_empty() {
                    rows.push(InfoRow::new("Jump chain", jump_chain.join(" -> ")));
                }
            }
            Endpoint::Unknown => {
                rows.push(InfoRow::new("Host", pane.title.clone()));
                rows.push(InfoRow::new("Protocol", "Unknown"));
            }
        }
        rows.push(InfoRow::new("State", pane.state.label()));
        if pane.playback.is_some() {
            if let Some(time) = self.playback_time(pane.id) {
                rows.push(InfoRow::new("Playback", time));
            }
        } else if self.recordings.is_some() {
            rows.push(InfoRow::new(
                "Recording",
                pane.recording
                    .as_ref()
                    .map_or_else(|| "Off".to_owned(), |name| format!("On, as {name}")),
            ));
        }
        if self.session_logs.is_some() {
            rows.push(InfoRow::new(
                "Log file",
                pane.session_log
                    .as_ref()
                    .map_or_else(|| "Off".to_owned(), |log| format!("On, as {}", log.name)),
            ));
        }
        let uptime = pane
            .connected_at
            .filter(|_| pane.state == TabConnectionState::Connected)
            .map_or_else(
                || "Not connected".to_owned(),
                |since| format_uptime(now.saturating_duration_since(since)),
            );
        rows.push(InfoRow::new("Uptime", uptime));
        let (received, sent) = pane
            .stats
            .as_ref()
            .map_or((0, 0), |stats| (stats.received(), stats.sent()));
        rows.push(InfoRow::new("Received", format_bytes(received)));
        rows.push(InfoRow::new("Sent", format_bytes(sent)));
        InfoContent {
            heading: Some(pane.title.clone()),
            rows,
            notice: None,
        }
    }

    /// Open the Session details popover for the active pane, or close it.
    pub(super) fn show_session_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let popover = self.details.popover();
        if popover.read(cx).is_open() {
            popover.update(cx, |popover, popover_cx| popover.close(window, popover_cx));
            return;
        }
        self.details
            .set_content(self.details_content(Instant::now(), cx));
        let items = self.details_items(cx);
        popover.update(cx, |popover, popover_cx| {
            popover.set_items(items, window, popover_cx);
            popover.open(window, popover_cx);
        });
        Self::keep_details_fresh(window, cx);
    }

    /// The actions under the facts: only those that work for this pane.
    fn details_items(&self, cx: &App) -> Vec<PopoverItem> {
        let available = self.available_actions(cx);
        let mut items = Vec::new();
        let weak = self.weak_self.clone();
        let item =
            |label: &'static str, run: fn(&mut ShellView, &mut Window, &mut Context<ShellView>)| {
                let weak = weak.clone();
                PopoverItem::new(label, cx, move |window, cx| {
                    let _ = weak.update(cx, |shell, shell_cx| run(shell, window, shell_cx));
                })
            };
        if available.contains(ChromeAction::Reconnect) {
            items.push(item("Reconnect", |shell, window, cx| {
                shell.perform(ChromeAction::Reconnect, window, cx);
            }));
        }
        items.push(item("Copy details", |shell, _window, cx| {
            shell.copy_session_details(cx);
        }));
        if available.contains(ChromeAction::EditSession) {
            items.push(item("Edit session", |shell, window, cx| {
                shell.perform(ChromeAction::EditSession, window, cx);
            }));
        }
        items
    }

    /// Put the details, as lines of text, on the clipboard.
    pub(super) fn copy_session_details(&mut self, cx: &mut Context<Self>) {
        let content = self.details.content();
        let mut text = String::new();
        if let Some(heading) = &content.heading {
            text.push_str(heading);
            text.push('\n');
        }
        for row in &content.rows {
            let _ = writeln!(text, "{}: {}", row.label, row.value);
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.note = Some(SharedString::new_static("Copied the session details"));
        cx.notify();
    }

    /// Refresh the uptime and counts once a second while the popover is open.
    fn keep_details_fresh(window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let open = this
                    .update_in(cx, |shell, _window, cx| shell.refresh_details(cx))
                    .unwrap_or(false);
                if !open {
                    return;
                }
            }
        })
        .detach();
    }

    /// Update the open popover's facts. Returns whether it is still open.
    fn refresh_details(&mut self, cx: &mut Context<Self>) -> bool {
        let popover = self.details.popover();
        if !popover.read(cx).is_open() {
            return false;
        }
        self.details
            .set_content(self.details_content(Instant::now(), cx));
        popover.update(cx, |_popover, popover_cx| popover_cx.notify());
        true
    }

    /// Edit the saved session the active pane was opened from.
    pub(super) fn edit_tab_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.active_saved_session(cx) {
            self.open_session_form(Some(&session), None, window, cx);
        }
    }

    // ----- Host key -----------------------------------------------------------

    /// Open the Host key popover for the active pane's endpoint, or close it.
    pub(super) fn show_host_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let popover = self.host_key_popover.popover();
        if popover.read(cx).is_open() {
            popover.update(cx, |popover, popover_cx| popover.close(window, popover_cx));
            return;
        }
        let (Some(ui), Some(endpoint)) = (&self.host_keys, self.active_host_key_endpoint(cx))
        else {
            return;
        };
        let reply: SourceReply<Vec<HostKeyRecord>> = ui.source.trusted(&endpoint);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.apply_host_keys(&endpoint, outcome, window, cx);
            });
        })
        .detach();
    }

    fn apply_host_keys(
        &mut self,
        endpoint: &HostKeyEndpoint,
        outcome: Result<
            Result<Vec<HostKeyRecord>, SourceFailure>,
            tokio::sync::oneshot::error::RecvError,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let heading = SharedString::from(format!("Trusted host keys for {endpoint}"));
        let (keys, notice) = match outcome {
            Ok(Ok(keys)) if keys.is_empty() => (
                keys,
                Some(
                    "No key is trusted yet. You are asked about it when you first connect."
                        .to_owned(),
                ),
            ),
            Ok(Ok(keys)) => (keys, None),
            Ok(Err(failure)) => (Vec::new(), Some(failure.text)),
            Err(_) => (
                Vec::new(),
                Some("The trust store did not answer.".to_owned()),
            ),
        };
        if let Some(ui) = &mut self.host_keys {
            ui.keys.clone_from(&keys);
        }
        self.host_key_popover.set_content(InfoContent {
            heading: Some(heading),
            rows: Vec::new(),
            notice: notice.map(SharedString::from),
        });
        let items = keys
            .iter()
            .map(|key| self.host_key_item(key, cx))
            .collect::<Vec<_>>();
        let popover = self.host_key_popover.popover();
        popover.update(cx, |popover, popover_cx| {
            popover.set_items(items, window, popover_cx);
            popover.open(window, popover_cx);
        });
    }

    fn host_key_item(&self, key: &HostKeyRecord, cx: &App) -> PopoverItem {
        let (copy_weak, unpin_weak) = (self.weak_self.clone(), self.weak_self.clone());
        let (copy_key, unpin_key) = (key.clone(), key.clone());
        PopoverItem::new(
            key.fingerprint_sha256.as_str().to_owned(),
            cx,
            move |_window, cx| {
                let _ = copy_weak.update(cx, |shell, shell_cx| {
                    shell_cx.write_to_clipboard(ClipboardItem::new_string(
                        copy_key.fingerprint_sha256.as_str().to_owned(),
                    ));
                    shell.note = Some(SharedString::new_static("Copied the fingerprint"));
                    shell_cx.notify();
                });
            },
        )
        .with_detail(format!(
            "{} \u{b7} first seen {}",
            key.key_type,
            format_date(key.first_seen)
        ))
        .with_action("Unpin", &["delete", "backspace"], move |window, cx| {
            // The popover is mid-update while its action runs; the modal closes
            // popovers, so it opens once that update is over.
            let _ = unpin_weak.update(cx, |_shell, shell_cx| {
                let key = unpin_key.clone();
                shell_cx.defer_in(window, move |shell, window, cx| {
                    shell.open_unpin(key, window, cx);
                });
            });
        })
    }

    /// Ask whether to stop trusting `key`.
    pub(super) fn open_unpin(
        &mut self,
        key: HostKeyRecord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || self.paste_modal.read(cx).is_open() {
            return;
        }
        let Some(source) = self.host_keys.as_ref().map(|ui| Rc::clone(&ui.source)) else {
            return;
        };
        let theme = self.theme;
        let opener = self.host_key_popover.anchor_focus_handle();
        let dialog = cx.new(|dialog_cx| UnpinDialog::new(key, source, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.dialog = Some(ActiveDialog {
            tab: None,
            kind: DialogKind::Unpin(dialog),
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The open Unpin confirmation, for tests and tools.
    #[must_use]
    pub fn unpin_dialog(&self) -> Option<gpui::Entity<UnpinDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Unpin(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }
}

/// `3 min 05 s` style text for how long a session has been up.
#[must_use]
pub fn format_uptime(uptime: Duration) -> String {
    let seconds = uptime.as_secs();
    let (days, hours, minutes, seconds) = (
        seconds / 86_400,
        seconds % 86_400 / 3_600,
        seconds % 3_600 / 60,
        seconds % 60,
    );
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds} s"),
        (0, 0, _) => format!("{minutes} min {seconds:02} s"),
        (0, _, _) => format!("{hours} h {minutes:02} min"),
        _ => format!("{days} d {hours} h"),
    }
}

/// `1.5 KB` style text for a byte count.
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1_000 {
        return format!("{bytes} B");
    }
    // Tenths of the current unit, starting with kilobytes.
    let mut tenths = bytes / 100;
    let mut unit = 0;
    while tenths >= 10_000 && unit + 1 < UNITS.len() {
        tenths /= 1_000;
        unit += 1;
    }
    format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit])
}

/// `2026-11-30` for seconds since the Unix epoch, in UTC.
#[must_use]
pub fn format_date(epoch_seconds: i64) -> String {
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let days = epoch_seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The protocol of a target the details cannot describe further.
const fn protocol_name(target: &ConnectTarget) -> &'static str {
    match target {
        ConnectTarget::LocalShell { .. } => "Local shell",
        ConnectTarget::Ssh { .. } | ConnectTarget::Saved { .. } => "SSH",
        ConnectTarget::Telnet { .. } => "Telnet",
        ConnectTarget::Serial { .. } => "Serial",
        ConnectTarget::Console { .. } => "Console",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_reads_in_the_two_largest_units() {
        assert_eq!(format_uptime(Duration::from_secs(0)), "0 s");
        assert_eq!(format_uptime(Duration::from_secs(59)), "59 s");
        assert_eq!(format_uptime(Duration::from_secs(185)), "3 min 05 s");
        assert_eq!(format_uptime(Duration::from_mins(125)), "2 h 05 min");
        assert_eq!(format_uptime(Duration::from_hours(26)), "1 d 2 h");
    }

    #[test]
    fn byte_counts_use_decimal_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(999), "999 B");
        assert_eq!(format_bytes(1_000), "1.0 KB");
        assert_eq!(format_bytes(1_536_000), "1.5 MB");
        assert_eq!(format_bytes(3_000_000_000), "3.0 GB");
        assert_eq!(format_bytes(u64::MAX), "18446744.0 TB");
    }

    #[test]
    fn dates_are_civil_utc() {
        assert_eq!(format_date(0), "1970-01-01");
        assert_eq!(format_date(951_782_400), "2000-02-29");
        assert_eq!(format_date(1_795_996_800), "2026-11-30");
        assert_eq!(format_date(-86_400), "1969-12-31");
    }
}
