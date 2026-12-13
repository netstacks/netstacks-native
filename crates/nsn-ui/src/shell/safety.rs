//! Command safety in the shell: the command warning on Enter, its badge, and
//! Session Guard's hold.
//!
//! The terminal view reports every key as bytes. This module watches them per
//! tab ([`CommandWatch`]), reads the line back from the device's echo when Enter
//! comes, and either sends the Enter or opens the alert. Session Guard runs in
//! the session task; a line it holds arrives here as [`TabEvent::GuardHold`] and
//! is shown like any other prompt.

use gpui::{AppContext, Context, Window};
use nsn_backend::GuardPrompt;
use nsn_core::ConnectTarget;
use nsn_term::CliFlavour;
use nsn_term::command_line::{ECHO_TICK, echoed_command};
use nsn_term::safety::{Analysis, Level, analyse};

use super::{
    ActiveDialog, CommandWarningDialog, DialogEvent, DialogKind, PendingPrompt, PromptKind,
    ShellView, TabCommand,
};
use crate::command_safety::Typed;
use crate::settings::keys as setting_keys;
use crate::widgets::{Badge, IconName, Tone};

/// What the warning needs to know about a tab: its flavour and the device's name.
struct Device {
    flavour: CliFlavour,
    name: Option<String>,
}

impl ShellView {
    /// Whether the command warning is on.
    pub(super) fn command_safety_on(&self) -> bool {
        self.current.flag(setting_keys::COMMAND_SAFETY)
    }

    /// The CLI flavour the saved session behind `tab` declares.
    pub(super) fn flavour_of(&self, tab: u64) -> CliFlavour {
        self.device_of(tab).flavour
    }

    /// The CLI flavour of `tab`'s saved session and the name the production
    /// check reads: the session's name, or the host of a direct connection.
    fn device_of(&self, tab: u64) -> Device {
        let target = self
            .tabs
            .iter()
            .find(|pane| pane.id == tab)
            .map(|pane| &pane.target);
        match target {
            Some(ConnectTarget::Saved { id, .. }) => self.session(id).map_or(
                Device {
                    flavour: CliFlavour::Auto,
                    name: None,
                },
                |saved| Device {
                    flavour: CliFlavour::from_id(saved.cli_flavour.as_deref()),
                    name: Some(saved.name.clone()),
                },
            ),
            Some(ConnectTarget::Ssh { host, .. } | ConnectTarget::Telnet { host, .. }) => Device {
                flavour: CliFlavour::Auto,
                name: Some(host.clone()),
            },
            _ => Device {
                flavour: CliFlavour::Auto,
                name: None,
            },
        }
    }

    /// The command warning's table, for `tab`'s flavour and name.
    pub(super) fn analyser(&self, tab: u64) -> impl Fn(&str) -> Analysis + use<> {
        let Device { flavour, name } = self.device_of(tab);
        move |line: &str| analyse(line, flavour, name.as_deref())
    }

    /// The text the device has echoed after its prompt on `tab`'s cursor row.
    fn echo_of(&self, tab: u64, cx: &gpui::App) -> Option<String> {
        let terminal = self.terminal(tab)?;
        let model = terminal.read(cx).model();
        let model = model.lock();
        echoed_command(&model)
    }

    /// Write `bytes` to `tab` alone, whatever multi-send is doing.
    pub(super) fn write_tab(&self, tab: u64, bytes: Vec<u8>) {
        if let Some(pane) = self.tabs.iter().find(|pane| pane.id == tab) {
            let _ = pane.input.send(TabCommand::Write(bytes));
        }
    }

    /// The user typed `bytes` into `tab`.
    pub(super) fn on_typed(
        &mut self,
        tab: u64,
        bytes: &[u8],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.command_safety_on() {
            self.send_typed(tab, bytes.to_vec());
            return;
        }
        let check = self.analyser(tab);
        let echoed = self.echo_of(tab, cx);
        let Some(pane) = self.tabs.iter_mut().find(|pane| pane.id == tab) else {
            return;
        };
        let step = pane.watch.typed(bytes, echoed.as_deref(), &check);
        self.apply_typed(tab, step, window, cx);
        self.refresh_badge(tab, cx);
    }

    fn apply_typed(&mut self, tab: u64, step: Typed, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            Typed::Send(bytes) => self.send_typed(tab, bytes),
            Typed::Wait => self.start_enter_timer(tab, window, cx),
            Typed::Warn(analysis) => self.open_warning(tab, &analysis, window, cx),
        }
    }

    /// Look at the waiting Enter of `tab` every [`ECHO_TICK`] until it resolves.
    fn start_enter_timer(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.tabs.iter_mut().find(|pane| pane.id == tab) else {
            return;
        };
        if pane.enter_timer.is_some() {
            return;
        }
        pane.enter_timer = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(ECHO_TICK).await;
                let keep_going = this
                    .update_in(cx, |shell, window, cx| shell.tick_enter(tab, window, cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    /// One tick of a waiting Enter. Returns whether it still waits.
    fn tick_enter(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let check = self.analyser(tab);
        let echoed = self.echo_of(tab, cx);
        let Some(pane) = self.tabs.iter_mut().find(|pane| pane.id == tab) else {
            return false;
        };
        let Some(step) = pane.watch.tick(echoed.as_deref(), &check) else {
            pane.enter_timer = None;
            return false;
        };
        let waiting = step == Typed::Wait;
        if !waiting {
            pane.enter_timer = None;
        }
        if !waiting {
            self.apply_typed(tab, step, window, cx);
        }
        waiting
    }

    /// The device printed something into `tab`: a waiting Enter may be ready,
    /// and the line on the command line may have changed.
    pub(super) fn on_echo_output(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.command_safety_on() {
            return;
        }
        let check = self.analyser(tab);
        let echoed = self.echo_of(tab, cx);
        let Some(pane) = self.tabs.iter_mut().find(|pane| pane.id == tab) else {
            return;
        };
        pane.watch.output();
        if let Some(step) = pane.watch.recheck(echoed.as_deref(), &check)
            && step != Typed::Wait
        {
            pane.enter_timer = None;
            self.apply_typed(tab, step, window, cx);
        }
        self.refresh_badge(tab, cx);
    }

    /// Work out the badge for the line on `tab`'s command line, and redraw when it changed.
    fn refresh_badge(&mut self, tab: u64, cx: &mut Context<Self>) {
        let check = self.analyser(tab);
        let echoed = self.echo_of(tab, cx);
        let on = self.command_safety_on();
        let Some(pane) = self.tabs.iter_mut().find(|pane| pane.id == tab) else {
            return;
        };
        let changed = if on {
            pane.watch.badge(echoed.as_deref(), &check).1
        } else {
            pane.watch.badge(None, &check).1
        };
        if changed {
            cx.notify();
        }
    }

    /// The badges over `tab`'s terminal.
    pub(super) fn badges_of(&self, tab: u64) -> Vec<Badge> {
        let Some(pane) = self.tabs.iter().find(|pane| pane.id == tab) else {
            return Vec::new();
        };
        let mut badges = Vec::new();
        if let nsn_core::ConnectTarget::Console { host, port, .. } = &pane.target {
            let endpoint = format!("console {host}:{port}");
            badges.push(
                Badge::new(
                    "console-badge",
                    IconName::Terminal,
                    format!("Console session via {host}:{port}"),
                    Tone::Normal,
                    self.theme,
                )
                .label(endpoint),
            );
        }
        let jump_chain = self.jump_chain_of(pane);
        if let Some(first) = jump_chain.first() {
            let full = jump_chain.join(" -> ");
            badges.push(
                Badge::new(
                    "jump-via-badge",
                    IconName::Connect,
                    format!("Connected via {full}"),
                    Tone::Normal,
                    self.theme,
                )
                .label(format!("via {first}")),
            );
        }
        if let Some(level) = pane.watch.flagged() {
            let (name, tone) = match level {
                Level::Dangerous => ("This line is a dangerous command", Tone::Danger),
                Level::Warn | Level::Safe => {
                    ("This line will ask before it is sent", Tone::Warning)
                }
            };
            badges.push(Badge::new(
                "command-warning-badge",
                IconName::Warning,
                name,
                tone,
                self.theme,
            ));
        }
        if let Some(name) = pane.recording.as_deref() {
            badges.push(
                Badge::new(
                    "recording-badge",
                    IconName::Record,
                    format!("Recording this session as {name}"),
                    Tone::Danger,
                    self.theme,
                )
                .label("REC"),
            );
        }
        if let Some(log) = pane.session_log.as_ref() {
            badges.push(
                Badge::new(
                    "log-badge",
                    IconName::File,
                    format!("Logging this session to {}", log.path),
                    Tone::Normal,
                    self.theme,
                )
                .label("LOG"),
            );
        }
        badges
    }

    /// Open the command warning for the line the user pressed Enter on.
    fn open_warning(
        &mut self,
        tab: u64,
        analysis: &Analysis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() {
            // Another modal owns the keyboard; the safe answer is to wipe the line.
            self.cancel_warned_line(tab, None, cx);
            return;
        }
        let theme = self.theme;
        let opener = self.opener_for(tab, cx);
        let dialog =
            cx.new(|dialog_cx| CommandWarningDialog::new(analysis, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.dialog = Some(ActiveDialog {
            tab: Some(tab),
            kind: DialogKind::Warning(dialog),
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn cancel_warned_line(&mut self, tab: u64, instead: Option<&str>, cx: &mut Context<Self>) {
        let bytes = self
            .tabs
            .iter_mut()
            .find(|pane| pane.id == tab)
            .map(|pane| pane.watch.replaced(instead));
        if let Some(bytes) = bytes {
            self.write_tab(tab, bytes);
        }
        self.refresh_badge(tab, cx);
    }

    /// The command warning ended: send the Enter, wipe the line, or type the
    /// chosen alternative in its place.
    pub(super) fn on_warning_answer(
        &mut self,
        tab: Option<u64>,
        event: &DialogEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = tab else {
            return;
        };
        match event {
            DialogEvent::Answered { .. } => {
                let bytes = self
                    .tabs
                    .iter_mut()
                    .find(|pane| pane.id == tab)
                    .map(|pane| pane.watch.proceeded());
                if let Some(bytes) = bytes {
                    self.send_typed(tab, bytes);
                }
                self.refresh_badge(tab, cx);
            }
            DialogEvent::Alternative(command) => self.cancel_warned_line(tab, Some(command), cx),
            _ => self.cancel_warned_line(tab, None, cx),
        }
    }

    /// Session Guard held a line of `tab`'s session.
    pub(super) fn on_guard_hold(
        &mut self,
        tab: u64,
        generation: u64,
        prompt: GuardPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompts.push_back(PendingPrompt {
            tab,
            generation,
            prompt: PromptKind::Guard(prompt),
        });
        self.pump_prompts(window, cx);
    }

    /// The command warning that is open, for tests and tools.
    #[must_use]
    pub fn command_warning_dialog(&self) -> Option<gpui::Entity<CommandWarningDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Warning(dialog) | DialogKind::MappedKeyWarning(dialog, _)) => {
                Some(dialog.clone())
            }
            _ => None,
        }
    }

    /// The Session Guard hold that is open, for tests and tools.
    #[must_use]
    pub fn guard_hold_dialog(&self) -> Option<gpui::Entity<super::GuardHoldDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Hold(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// What paste review says about the lines it is about to send: the command
    /// warning's findings over each line of `text`, worst first.
    pub(super) fn paste_findings(&self, tab: u64, text: &str) -> (Vec<String>, bool) {
        if !self.command_safety_on() {
            return (Vec::new(), false);
        }
        let check = self.analyser(tab);
        let flagged = text
            .lines()
            .map(&check)
            .filter(Analysis::flagged)
            .collect::<Vec<_>>();
        let dangerous = flagged
            .iter()
            .any(|analysis| analysis.level == Level::Dangerous);
        let findings = flagged
            .iter()
            .map(|analysis| {
                let reasons = analysis
                    .reasons
                    .iter()
                    .map(|reason| reason.message.as_str())
                    .collect::<Vec<_>>()
                    .join("; ");
                format!("{}: {reasons}", analysis.command)
            })
            .collect();
        (findings, dangerous)
    }
}
