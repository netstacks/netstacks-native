//! The live guard against a simulated device: a terminal model that echoes what
//! it is sent, so the echo the guard reads is the one a real session would give.

use super::*;
use crate::command_line::{ECHO_MAX_WAIT, echoed_command};
use crate::model::TerminalModel;

const SHOW_USERS: &str = include_str!("../fixtures/ios_xe/show_users.txt");
const IP_ROUTE_SVI: &str = include_str!("../fixtures/ios_xe/ip_route_svi.txt");
const TRUNKS: &str = include_str!("../fixtures/ios_xe/interfaces_trunk.txt");
const LINE_VTY: &str = include_str!("../fixtures/ios_xe/run_line_vty.txt");
const STP_NO_ALT: &str = include_str!("../fixtures/ios_xe/spanning_tree_vlan10_no_alt.txt");
const STP_ALT: &str = include_str!("../fixtures/ios_xe/spanning_tree_vlan10_alt.txt");

const DEVICE: &str = "mgmt-sw-01";

/// A guard, the terminal model of the device it guards and what reached the device.
struct Rig {
    guard: Guard,
    model: TerminalModel,
    /// Everything the guard let through to the device.
    sent: Vec<u8>,
    /// Holds, traces and the other actions that are not bytes.
    events: Vec<Action>,
    at: Duration,
    /// Whether the device echoes what it is sent.
    echo: bool,
    prompt: String,
}

impl Rig {
    fn new(mode: GuardMode) -> Self {
        let mut rig = Self {
            guard: Guard::new(DEVICE, mode),
            model: TerminalModel::new(100, 24, 0),
            sent: Vec::new(),
            events: Vec::new(),
            at: Duration::from_secs(1),
            echo: true,
            prompt: "mgmt-sw-01#".to_owned(),
        };
        rig.device("mgmt-sw-01#");
        rig
    }

    fn echoed(&self) -> Option<String> {
        echoed_command(&self.model)
    }

    /// The device prints `text` (with `\n` as `\r\n`).
    fn device(&mut self, text: &str) {
        let bytes = text.replace('\n', "\r\n").into_bytes();
        self.model.feed(&bytes);
        let echoed = self.echoed();
        let actions = self.guard.on_output(&bytes, echoed.as_deref(), self.at);
        self.apply(actions);
    }

    fn apply(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Send(bytes) => {
                    self.sent.extend_from_slice(&bytes);
                    if self.echo {
                        self.echo_back(&bytes);
                    }
                }
                other => self.events.push(other),
            }
        }
    }

    /// What a device that echoes would print for `bytes`.
    fn echo_back(&mut self, bytes: &[u8]) {
        let mut printed = String::new();
        for &byte in bytes {
            match byte {
                b'\r' => printed.push_str("\r\n"),
                0x15 => {
                    printed.push_str("\r\x1b[2K");
                    printed.push_str(&self.prompt);
                }
                0x7f => printed.push_str("\x08 \x08"),
                byte => printed.push(char::from(byte)),
            }
        }
        self.device(&printed);
    }

    /// The user types `text`.
    fn key(&mut self, text: &str) {
        let echoed = self.echoed();
        let actions = self
            .guard
            .on_input(text.as_bytes(), echoed.as_deref(), self.at);
        self.apply(actions);
    }

    /// A tick of the echo wait.
    fn tick(&mut self) {
        self.at += ECHO_TICK;
        let echoed = self.echoed();
        let actions = self.guard.on_tick(echoed.as_deref(), self.at);
        self.apply(actions);
    }

    /// Run until the withheld Enter is resolved, as the session task's timer would.
    fn settle(&mut self) {
        while self.guard.is_awaiting_echo() {
            self.tick();
            assert!(
                self.at < Duration::from_secs(10),
                "the Enter never resolved"
            );
        }
    }

    /// The user runs `command` and the device answers with `output` and `prompt`.
    fn run(&mut self, command: &str, output: &str, prompt: &str) {
        self.key(command);
        self.key("\r");
        self.prompt = prompt.to_owned();
        self.device(&format!("{output}{prompt}"));
    }

    /// The user runs the five commands Guard learns the session path from.
    fn learn_the_path(&mut self, stp: &str) {
        self.run("show users", SHOW_USERS, "mgmt-sw-01#");
        self.run("show ip route 10.20.4.55", IP_ROUTE_SVI, "mgmt-sw-01#");
        self.run("show interfaces trunk", TRUNKS, "mgmt-sw-01#");
        self.run("show run | section line vty", LINE_VTY, "mgmt-sw-01#");
        self.run("show spanning-tree vlan 10", stp, "mgmt-sw-01#");
    }

    /// Get into the uplink's interface mode, with the device agreeing.
    fn enter_uplink(&mut self) {
        self.run(
            "conf t",
            "Enter configuration commands.\n",
            "mgmt-sw-01(config)#",
        );
        self.run("int gi1/0/24", "", "mgmt-sw-01(config-if)#");
    }

    fn holds(&self) -> Vec<&HoldNotice> {
        self.events
            .iter()
            .filter_map(|action| match action {
                Action::Hold(notice) => Some(notice),
                _ => None,
            })
            .collect()
    }

    fn traces(&self) -> Vec<&Trace> {
        self.events
            .iter()
            .filter_map(|action| match action {
                Action::Trace(trace) => Some(trace),
                _ => None,
            })
            .collect()
    }

    fn sent_text(&self) -> String {
        String::from_utf8_lossy(&self.sent).into_owned()
    }
}

#[test]
fn dry_run_sends_at_once_and_traces_what_enforce_would_hold() {
    let mut rig = Rig::new(GuardMode::DryRun);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    let before = rig.sent.len();
    rig.key("shut");
    rig.key("\r");
    assert!(!rig.guard.is_holding());
    assert_eq!(rig.holds().len(), 0);
    assert!(rig.sent_text()[before..].ends_with("shut\r"));
    let trace = rig.traces().into_iter().last().expect("a trace");
    assert_eq!(trace.verb, "interface.admin_down");
    assert_eq!(trace.verdict, "HOLD");
    assert_eq!(trace.choice, "dry-run (would hold)");
    assert_eq!(trace.line, "shut");
    assert!(trace.reason.contains("sever"));
}

#[test]
fn enforce_holds_the_enter_and_send_anyway_sends_it() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.key("shut");
    let before = rig.sent.len();
    rig.key("\r");
    // The line is on the device, the Enter is not.
    assert_eq!(rig.sent.len(), before);
    assert!(rig.guard.is_holding());
    let notice = rig.holds().into_iter().next().expect("a hold").clone();
    assert_eq!(notice.command, "shut");
    assert_eq!(notice.objects, ["iface:mgmt-sw-01:GigabitEthernet1/0/24"]);
    assert_eq!(notice.block_lines, 1);
    assert!(notice.reason.contains("sever"));

    let actions = rig.guard.on_decision(&notice.id, true);
    rig.apply(actions);
    assert_eq!(&rig.sent[before..], b"\r");
    assert!(!rig.guard.is_holding());
    assert_eq!(
        rig.traces().last().map(|trace| trace.choice.as_str()),
        Some("proceed")
    );
    // The stack moved on: the line was sent.
    rig.device("mgmt-sw-01(config-if)#");
}

#[test]
fn cancel_clears_the_device_line_and_sends_no_enter() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.key("shut");
    rig.key("\r");
    let notice = rig.holds().into_iter().next().expect("a hold").clone();
    let before = rig.sent.len();
    let actions = rig.guard.on_decision(&notice.id, false);
    rig.apply(actions);
    assert_eq!(&rig.sent[before..], [0x15]);
    assert_eq!(rig.echoed().as_deref(), Some(""));
    assert_eq!(
        rig.traces().last().map(|trace| trace.choice.as_str()),
        Some("cancel")
    );
}

#[test]
fn a_stale_decision_is_ignored() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.key("shut");
    rig.key("\r");
    assert!(rig.guard.on_decision("h99", true).is_empty());
    assert!(rig.guard.is_holding());
    assert!(rig.guard.on_hold_expired("h99").is_empty());
}

#[test]
fn an_unanswered_hold_times_out_as_cancel() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.key("shut");
    rig.key("\r");
    let notice = rig.holds().into_iter().next().expect("a hold").clone();
    assert_eq!(HOLD_TIMEOUT, Duration::from_secs(60));
    let actions = rig.guard.on_hold_expired(&notice.id);
    assert!(matches!(actions[0], Action::Send(ref bytes) if bytes == &[0x15]));
    assert!(matches!(&actions[1], Action::HoldExpired(id) if *id == notice.id));
    assert!(
        matches!(&actions[2], Action::Trace(trace) if trace.choice == "cancel (no decision within 60s)")
    );
    assert!(!rig.guard.is_holding());
    // Expiring twice does nothing.
    assert!(rig.guard.on_hold_expired(&notice.id).is_empty());
}

#[test]
fn nothing_typed_while_a_line_is_held_goes_anywhere() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.key("shut");
    rig.key("\r");
    let before = rig.sent.len();
    rig.key("abc");
    rig.key("\r");
    assert_eq!(rig.sent.len(), before);
}

#[test]
fn unknown_facts_pass_in_enforce() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.enter_uplink();
    rig.key("shut");
    rig.key("\r");
    assert_eq!(rig.holds().len(), 0);
    assert!(rig.sent_text().ends_with("shut\r"));
}

#[test]
fn a_spanning_tree_alternate_lets_the_line_through() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_ALT);
    rig.enter_uplink();
    rig.key("shut");
    rig.key("\r");
    assert_eq!(rig.holds().len(), 0);
}

#[test]
fn an_unrelated_port_passes() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.run("conf t", "", "mgmt-sw-01(config)#");
    rig.run("int gi1/0/5", "", "mgmt-sw-01(config-if)#");
    rig.key("shut");
    rig.key("\r");
    assert_eq!(rig.holds().len(), 0);
}

#[test]
fn the_prompt_wins_over_the_stack() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.run("conf t", "", "mgmt-sw-01(config)#");
    // The device rejected the interface line: it is still at (config).
    rig.run(
        "int gi1/0/24",
        "% Invalid input detected\n",
        "mgmt-sw-01(config)#",
    );
    rig.key("shut");
    rig.key("\r");
    assert!(
        rig.holds().is_empty(),
        "shut in global config is not a shutdown of an interface"
    );
}

#[test]
fn a_prompt_for_another_mode_makes_the_context_unknown() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.device("\nmgmt-sw-01(config-vlan)#");
    rig.key("shut");
    rig.key("\r");
    assert_eq!(rig.holds().len(), 0);
}

#[test]
fn an_interface_range_holds_when_any_member_is_in_the_path() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.run("conf t", "", "mgmt-sw-01(config)#");
    rig.run("int range gi1/0/20-24", "", "mgmt-sw-01(config-if-range)#");
    rig.key("shutdown");
    rig.key("\r");
    let notice = rig.holds().into_iter().next().expect("a hold").clone();
    assert_eq!(notice.objects.len(), 5);
}

#[test]
fn a_config_write_that_names_a_vlan_forgets_the_path() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.run(
        "switchport trunk allowed vlan add 20",
        "",
        "mgmt-sw-01(config-if)#",
    );
    rig.key("shut");
    rig.key("\r");
    assert!(
        rig.holds().is_empty(),
        "what was learnt about the path is no longer believed"
    );
}

#[test]
fn a_pasted_block_is_held_as_a_whole_and_sent_verbatim() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    let block =
        "conf t\rinterface Gi1/0/5\r description edge\rinterface Gi1/0/24\r shutdown\rend\r";
    let before = rig.sent.len();
    rig.key(block);
    assert_eq!(rig.sent.len(), before, "nothing of the block was sent");
    let notice = rig.holds().into_iter().next().expect("a hold").clone();
    assert_eq!(notice.block_lines, 6);
    assert_eq!(notice.command, "shutdown");
    let actions = rig.guard.on_decision(&notice.id, true);
    rig.apply(actions);
    assert_eq!(&rig.sent[before..], block.as_bytes());
}

#[test]
fn cancelling_a_pasted_block_sends_nothing() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    let block = "conf t\rinterface Gi1/0/24\rshutdown\r";
    rig.key(block);
    let notice = rig.holds().into_iter().next().expect("a hold").clone();
    let before = rig.sent.len();
    let actions = rig.guard.on_decision(&notice.id, false);
    rig.apply(actions);
    assert_eq!(rig.sent.len(), before);
}

#[test]
fn a_bracketed_paste_is_read_without_its_markers() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.key("\x1b[200~conf t\rinterface Gi1/0/24\rshutdown\r\x1b[201~");
    assert_eq!(rig.holds().len(), 1);
}

#[test]
fn a_harmless_block_passes_whole() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    let block = "show version\rshow clock\r";
    let before = rig.sent.len();
    rig.key(block);
    assert_eq!(&rig.sent[before..], block.as_bytes());
    assert_eq!(rig.holds().len(), 0);
}

#[test]
fn an_enter_at_a_password_prompt_passes_untouched() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.echo = false;
    rig.device("\nPassword: ");
    let before = rig.sent.len();
    rig.key("hunter2");
    rig.key("\r");
    assert_eq!(&rig.sent[before..], b"hunter2\r");
    assert!(rig.events.is_empty());
}

#[test]
fn a_bare_enter_passes() {
    let mut rig = Rig::new(GuardMode::Enforce);
    let before = rig.sent.len();
    rig.key("\r");
    assert_eq!(&rig.sent[before..], b"\r");
}

#[test]
fn text_and_enter_in_one_message_are_read_together() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.key("shut\r");
    assert_eq!(rig.holds().len(), 1);
    assert!(!rig.sent_text().ends_with("shut\r"));
}

#[test]
fn an_enter_waits_for_a_slow_echo_and_then_reads_it() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    // The user typed `shut`, but only `sh` has echoed so far.
    rig.guard.on_input(b"shut", Some(""), rig.at);
    rig.device("sh");
    rig.key("\r");
    assert!(rig.guard.is_awaiting_echo());
    assert!(
        rig.events
            .iter()
            .any(|action| matches!(action, Action::AwaitEcho))
    );
    // The rest of the echo arrives: the Enter is evaluated at once.
    rig.device("ut");
    assert!(!rig.guard.is_awaiting_echo());
    assert_eq!(rig.holds().len(), 1);
}

#[test]
fn a_device_that_does_not_echo_is_read_from_the_keystrokes_after_the_quiet_period() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.learn_the_path(STP_NO_ALT);
    rig.enter_uplink();
    rig.echo = false;
    rig.key("shut");
    rig.key("\r");
    assert!(rig.guard.is_awaiting_echo());
    let started = rig.at;
    rig.settle();
    assert!(rig.at.saturating_sub(started) >= Duration::from_millis(300));
    assert!(rig.at.saturating_sub(started) < ECHO_MAX_WAIT);
    assert_eq!(rig.holds().len(), 1);
}

#[test]
fn input_typed_while_the_enter_waits_follows_it() {
    let mut rig = Rig::new(GuardMode::Enforce);
    rig.echo = false;
    rig.key("show clock");
    rig.key("\r");
    assert!(rig.guard.is_awaiting_echo());
    rig.key("x");
    rig.settle();
    assert!(rig.sent_text().ends_with("show clock\rx"));
}

#[test]
fn dry_run_traces_a_secret_redacted() {
    let mut rig = Rig::new(GuardMode::DryRun);
    rig.run("conf t", "", "mgmt-sw-01(config)#");
    rig.key("username bob secret 0 Hunter2!");
    rig.key("\r");
    let trace = rig.traces().into_iter().next().expect("a trace");
    assert_eq!(trace.verb, "user.set_secret");
    assert!(!trace.line.contains("Hunter2"));
    assert!(trace.line.ends_with("«redacted»"));
}

#[test]
fn guard_modes_have_stored_spellings() {
    for mode in [GuardMode::DryRun, GuardMode::Enforce] {
        assert_eq!(GuardMode::from_id(mode.id()), Some(mode));
    }
    assert_eq!(GuardMode::from_id("loud"), None);
}

#[test]
fn the_line_tracker_reports_a_prompt_once_per_line() {
    let mut tracker = LineTracker::default();
    assert_eq!(
        tracker.feed("\r\nsw(config)#").as_deref(),
        Some("sw(config)#")
    );
    // What the user types after the prompt is not a new prompt.
    assert_eq!(tracker.feed("shut"), None);
    // A redraw with the half-typed command is.
    assert_eq!(
        tracker.feed("\r\nsw(config)#sh").as_deref(),
        Some("sw(config)#")
    );
    // Escapes are not text, and a bare CR redraws the line.
    assert_eq!(
        tracker.feed(&strip_escapes("\r\x1b[2Ksw#")).as_deref(),
        Some("sw#")
    );
}
