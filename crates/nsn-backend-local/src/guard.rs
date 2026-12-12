//! Session Guard in the session task: the glue between the pure engine in
//! `nsn-term` and an SSH session's byte streams.
//!
//! The gate sits between the keyboard and the device. It reads the echo from the
//! session's own terminal model, hands the engine what the user sent and what
//! the device printed, and turns the engine's actions into bytes for the device,
//! a [`SessionEvent::Guarded`] hold and log lines. It never opens a second
//! login and never runs anything (`docs/03` §7).

use std::sync::Arc;
use std::time::Duration;

use nsn_backend::{GuardAnswer, GuardEvent, GuardPrompt, SessionEvent};
use nsn_log::info;
use nsn_term::command_line::echoed_command;
use nsn_term::guard::context::ContextStack;
use nsn_term::guard::verbs::{Verb, parse};
use nsn_term::guard::{Action, Guard, GuardMode, HOLD_TIMEOUT, HoldNotice, Trace};
use nsn_term::{FairMutex, TerminalModel};
use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;

/// How a hold ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// The user answered, or went away (which is a Cancel).
    Answered { id: String, proceed: bool },
    /// Nobody answered within [`HOLD_TIMEOUT`].
    Expired { id: String },
}

/// What the session task does after a call into the gate.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// Bytes to write to the device, in order.
    pub(crate) writes: Vec<Vec<u8>>,
    /// An Enter is withheld: tick [`Guarded::tick`] until it resolves.
    pub(crate) awaiting_echo: bool,
}

/// One session's guard and what it needs to reach the user.
pub(crate) struct Guarded {
    guard: Guard,
    started: Instant,
    model: Arc<FairMutex<TerminalModel>>,
    events: broadcast::Sender<SessionEvent>,
    decisions: mpsc::UnboundedSender<Decision>,
}

impl Guarded {
    /// A gate for the device `device`, and the channel its holds' outcomes arrive on.
    pub(crate) fn new(
        device: &str,
        mode: GuardMode,
        model: Arc<FairMutex<TerminalModel>>,
        events: broadcast::Sender<SessionEvent>,
    ) -> (Self, mpsc::UnboundedReceiver<Decision>) {
        let (decisions, outcomes) = mpsc::unbounded_channel();
        info!(mode = mode.id(), "Session Guard is on for this session");
        (
            Self {
                guard: Guard::new(device, mode),
                started: Instant::now(),
                model,
                events,
                decisions,
            },
            outcomes,
        )
    }

    /// Whether an Enter is withheld waiting for the echo.
    pub(crate) const fn is_awaiting_echo(&self) -> bool {
        self.guard.is_awaiting_echo()
    }

    fn echoed(&self) -> Option<String> {
        echoed_command(&self.model.lock())
    }

    fn at(&self) -> Duration {
        self.started.elapsed()
    }

    /// The user sent `bytes`.
    pub(crate) fn input(&mut self, bytes: &[u8]) -> Outcome {
        let echoed = self.echoed();
        let actions = self.guard.on_input(bytes, echoed.as_deref(), self.at());
        self.carry_out(actions)
    }

    /// The device printed `bytes`, which are already in the model.
    pub(crate) fn output(&mut self, bytes: &[u8]) -> Outcome {
        let echoed = self.echoed();
        let actions = self.guard.on_output(bytes, echoed.as_deref(), self.at());
        self.carry_out(actions)
    }

    /// Time passed while an Enter waited.
    pub(crate) fn tick(&mut self) -> Outcome {
        let echoed = self.echoed();
        let actions = self.guard.on_tick(echoed.as_deref(), self.at());
        self.carry_out(actions)
    }

    /// A hold ended.
    pub(crate) fn decide(&mut self, decision: Decision) -> Outcome {
        let actions = match decision {
            Decision::Answered { id, proceed } => self.guard.on_decision(&id, proceed),
            Decision::Expired { id } => self.guard.on_hold_expired(&id),
        };
        self.carry_out(actions)
    }

    fn carry_out(&self, actions: Vec<Action>) -> Outcome {
        let mut outcome = Outcome::default();
        for action in actions {
            match action {
                Action::Send(bytes) => outcome.writes.push(bytes),
                Action::Hold(notice) => self.hold(notice),
                Action::Trace(trace) => log_trace(&trace),
                Action::AwaitEcho => outcome.awaiting_echo = true,
                // The hold's own task has ended, which closes the user's dialog.
                Action::HoldExpired(_) => {}
            }
        }
        outcome
    }

    /// Show the user the hold and wait, for at most [`HOLD_TIMEOUT`], for the answer.
    fn hold(&self, notice: HoldNotice) {
        let (respond, mut answers) = mpsc::channel(1);
        let prompt = GuardPrompt {
            line: notice.command,
            rule: notice.reason,
            objects: notice.objects,
            block_lines: notice.block_lines,
            respond,
        };
        // Nobody listening means nobody to ask, which is a Cancel.
        let shown = self
            .events
            .send(SessionEvent::Guarded(GuardEvent::Held(prompt)))
            .is_ok();
        let decisions = self.decisions.clone();
        let id = notice.id;
        tokio::spawn(async move {
            let decision = if shown {
                match tokio::time::timeout(HOLD_TIMEOUT, answers.recv()).await {
                    Ok(answer) => Decision::Answered {
                        proceed: answer == Some(GuardAnswer::Proceed),
                        id,
                    },
                    Err(_) => Decision::Expired { id },
                }
            } else {
                Decision::Answered { id, proceed: false }
            };
            // The session may have ended; its receiver is gone then.
            let _ = decisions.send(decision);
        });
    }
}

/// The traced line as the log may keep it: the verb table has redacted what it knows to be a
/// secret, and the credential scrubber covers the rest.
fn scrubbed_line(trace: &Trace) -> String {
    nsn_ai::scrub_credentials(&trace.line).text
}

/// Log what the predicate saw. The line passes the credential scrubber on top of
/// the verb table's own redaction.
fn log_trace(trace: &Trace) {
    let line = scrubbed_line(trace);
    let facts = trace
        .facts
        .iter()
        .map(|fact| {
            format!(
                "{} = {} (from {}, {}s old)",
                fact.name, fact.value, fact.source, fact.age_secs
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    info!(
        verb = trace.verb,
        verdict = trace.verdict,
        choice = %trace.choice,
        reason = %trace.reason,
        line = %line,
        facts = %facts,
        "Session Guard evaluated a line"
    );
}

/// Why Session Guard holds a Broadcast Command line on a target in Enforce
/// mode, or `None` when it lets it through (`docs/11` M2-T12).
///
/// A broadcast has no session to learn facts from, so the predicate cannot
/// show that shutting an interface leaves the way in standing. Where a person
/// at a terminal would pass on unknown facts, a command sent to many devices
/// at once is held: the one verb the predicate guards, shutting an interface,
/// is held for every target whose flavour Guard knows. Each line is parsed in
/// the context the lines before it set up, as a typed block would be.
pub(crate) fn static_hold(command: &str, device: &str) -> Option<String> {
    let mut stack = ContextStack::new();
    for line in command.lines() {
        let intent = parse(line, &stack, device);
        if intent.verb == Verb::InterfaceAdminDown {
            return Some(
                "Session Guard holds a command that shuts an interface: nothing shows that \
                 the interface is not the way in"
                    .to_owned(),
            );
        }
        stack.on_input_line(line);
    }
    None
}

#[cfg(test)]
mod static_tests {
    use super::static_hold;

    #[test]
    fn shutting_an_interface_is_held_and_other_lines_pass() {
        assert!(static_hold("conf t\ninterface gi1/0/24\nshutdown", "sw1").is_some());
        assert!(static_hold("show version", "sw1").is_none());
        assert!(static_hold("conf t\ninterface gi1/0/24\ndescription uplink", "sw1").is_none());
        assert!(static_hold("", "sw1").is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOW_USERS: &str =
        include_str!("../../nsn-term/src/guard/fixtures/ios_xe/show_users.txt");
    const IP_ROUTE: &str =
        include_str!("../../nsn-term/src/guard/fixtures/ios_xe/ip_route_svi.txt");
    const TRUNKS: &str =
        include_str!("../../nsn-term/src/guard/fixtures/ios_xe/interfaces_trunk.txt");
    const STP: &str =
        include_str!("../../nsn-term/src/guard/fixtures/ios_xe/spanning_tree_vlan10_no_alt.txt");

    /// A gate over a model the test feeds as the device would, and what the user was shown.
    struct Rig {
        gate: Guarded,
        outcomes: mpsc::UnboundedReceiver<Decision>,
        shown: broadcast::Receiver<SessionEvent>,
        model: Arc<FairMutex<TerminalModel>>,
        sent: Vec<u8>,
        /// Whether the device echoes what it is sent.
        echo: bool,
    }

    impl Rig {
        fn new(mode: GuardMode) -> Self {
            let model = Arc::new(FairMutex::new(TerminalModel::new(100, 24, 0)));
            let (events, shown) = broadcast::channel(16);
            let (gate, outcomes) = Guarded::new("mgmt-sw-01", mode, Arc::clone(&model), events);
            let mut rig = Self {
                gate,
                outcomes,
                shown,
                model,
                sent: Vec::new(),
                echo: true,
            };
            rig.device("mgmt-sw-01#");
            rig
        }

        fn device(&mut self, text: &str) {
            let bytes = text.replace('\n', "\r\n").into_bytes();
            self.model.lock().feed(&bytes);
            let outcome = self.gate.output(&bytes);
            self.write(outcome);
        }

        fn write(&mut self, outcome: Outcome) {
            for bytes in outcome.writes {
                self.sent.extend_from_slice(&bytes);
                if self.echo && bytes != [0x15] {
                    self.device(&String::from_utf8_lossy(&bytes).replace('\r', "\n"));
                }
            }
        }

        fn key(&mut self, text: &str) {
            let outcome = self.gate.input(text.as_bytes());
            self.write(outcome);
        }

        fn run(&mut self, command: &str, output: &str, prompt: &str) {
            self.key(command);
            self.key("\r");
            self.device(&format!("{output}{prompt}"));
        }

        /// Get to the uplink's interface mode with the path learnt.
        fn at_the_uplink(&mut self) {
            self.run("show users", SHOW_USERS, "mgmt-sw-01#");
            self.run("show ip route 10.20.4.55", IP_ROUTE, "mgmt-sw-01#");
            self.run("show interfaces trunk", TRUNKS, "mgmt-sw-01#");
            self.run("show spanning-tree vlan 10", STP, "mgmt-sw-01#");
            self.run("conf t", "", "mgmt-sw-01(config)#");
            self.run("int gi1/0/24", "", "mgmt-sw-01(config-if)#");
        }

        fn held(&mut self) -> GuardPrompt {
            loop {
                match self.shown.try_recv() {
                    Ok(SessionEvent::Guarded(GuardEvent::Held(prompt))) => return prompt,
                    Ok(_) => {}
                    Err(error) => panic!("no hold was shown: {error}"),
                }
            }
        }
    }

    #[test]
    fn a_traced_line_never_carries_a_secret() {
        let secret = "Hunter2-CANARY";
        let trace = |line: &str| Trace {
            verb: "user.set_secret",
            verdict: "PASS",
            reason: String::new(),
            line: line.to_owned(),
            choice: "dry-run".to_owned(),
            facts: Vec::new(),
        };
        // What the verb table redacts never gets this far.
        let mut stack = nsn_term::guard::context::ContextStack::new();
        stack.on_input_line("conf t");
        for typed in [
            format!("username bob secret 0 {secret}"),
            format!("snmp-server community {secret} RO"),
        ] {
            let intent = nsn_term::guard::verbs::parse(&typed, &stack, "sw");
            assert!(
                !scrubbed_line(&trace(&intent.raw)).contains(secret),
                "{typed}"
            );
        }
        // And the scrubber is a second net for a line the table did not know.
        let leaked = format!("enable password {secret}");
        assert!(!scrubbed_line(&trace(&leaked)).contains(secret));
    }

    #[tokio::test(start_paused = true)]
    async fn dry_run_sends_the_enter_at_once_and_shows_nothing() {
        let mut rig = Rig::new(GuardMode::DryRun);
        rig.at_the_uplink();
        rig.key("shut");
        rig.key("\r");
        assert!(rig.sent.ends_with(b"shut\r"));
        assert!(rig.shown.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn enforce_shows_the_hold_and_an_answer_releases_it() {
        let mut rig = Rig::new(GuardMode::Enforce);
        rig.at_the_uplink();
        rig.key("shut");
        rig.key("\r");
        assert!(!rig.sent.ends_with(b"\r"));
        let prompt = rig.held();
        assert_eq!(prompt.line, "shut");
        assert_eq!(prompt.objects, ["iface:mgmt-sw-01:GigabitEthernet1/0/24"]);
        assert_eq!(prompt.block_lines, 1);
        assert!(prompt.rule.contains("sever"));

        prompt
            .respond
            .send(GuardAnswer::Proceed)
            .await
            .expect("the hold is waiting");
        let decision = rig.outcomes.recv().await.expect("a decision");
        let outcome = rig.gate.decide(decision);
        rig.write(outcome);
        assert!(rig.sent.ends_with(b"shut\r"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancel_clears_the_line() {
        let mut rig = Rig::new(GuardMode::Enforce);
        rig.at_the_uplink();
        rig.key("shut");
        rig.key("\r");
        let prompt = rig.held();
        prompt
            .respond
            .send(GuardAnswer::Cancel)
            .await
            .expect("the hold is waiting");
        let decision = rig.outcomes.recv().await.expect("a decision");
        let outcome = rig.gate.decide(decision);
        assert_eq!(outcome.writes, [vec![0x15]]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_hold_cancels_after_sixty_seconds() {
        let mut rig = Rig::new(GuardMode::Enforce);
        rig.at_the_uplink();
        rig.key("shut");
        rig.key("\r");
        let prompt = rig.held();
        tokio::time::advance(HOLD_TIMEOUT.saturating_sub(Duration::from_secs(1))).await;
        assert!(rig.outcomes.try_recv().is_err(), "not yet");
        assert!(!prompt.respond.is_closed());
        tokio::time::advance(Duration::from_secs(2)).await;
        let decision = rig.outcomes.recv().await.expect("a decision");
        assert!(matches!(decision, Decision::Expired { .. }));
        // The dialog's channel closed with the hold, which is how it learns.
        assert!(prompt.respond.is_closed());
        let outcome = rig.gate.decide(decision);
        assert_eq!(outcome.writes, [vec![0x15]]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_dialog_that_goes_away_is_a_cancel() {
        let mut rig = Rig::new(GuardMode::Enforce);
        rig.at_the_uplink();
        rig.key("shut");
        rig.key("\r");
        drop(rig.held());
        let decision = rig.outcomes.recv().await.expect("a decision");
        assert!(matches!(
            decision,
            Decision::Answered { proceed: false, .. }
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn nobody_to_ask_is_a_cancel() {
        let mut rig = Rig::new(GuardMode::Enforce);
        rig.at_the_uplink();
        // The tab is gone: its receiver was dropped.
        let Rig {
            mut gate,
            mut outcomes,
            shown,
            ..
        } = rig;
        drop(shown);
        let outcome = gate.input(b"shut\r");
        assert_eq!(outcome.writes.len(), 0);
        let decision = outcomes.recv().await.expect("a decision");
        assert!(matches!(
            decision,
            Decision::Answered { proceed: false, .. }
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn a_pasted_block_is_held_as_a_whole() {
        let mut rig = Rig::new(GuardMode::Enforce);
        rig.at_the_uplink();
        // Back to exec: the block brings its own configuration mode.
        rig.run("end", "", "mgmt-sw-01#");
        let before = rig.sent.len();
        rig.key("conf t\rinterface Gi1/0/24\rshutdown\rend\r");
        assert_eq!(rig.sent.len(), before);
        let prompt = rig.held();
        assert_eq!(prompt.block_lines, 4);
        assert_eq!(prompt.line, "shutdown");
    }

    #[tokio::test(start_paused = true)]
    async fn an_enter_that_waits_for_the_echo_is_ticked_to_a_decision() {
        let mut rig = Rig::new(GuardMode::Enforce);
        rig.at_the_uplink();
        // The device echoes nothing: the keystrokes are what will be sent.
        rig.echo = false;
        let outcome = rig.gate.input(b"shut");
        rig.write(outcome);
        let outcome = rig.gate.input(b"\r");
        assert!(outcome.awaiting_echo);
        assert!(rig.gate.is_awaiting_echo());
        let mut waited = Duration::ZERO;
        while rig.gate.is_awaiting_echo() {
            tokio::time::advance(nsn_term::command_line::ECHO_TICK).await;
            waited += nsn_term::command_line::ECHO_TICK;
            let outcome = rig.gate.tick();
            rig.write(outcome);
            assert!(waited <= Duration::from_secs(1), "never resolved");
        }
        assert_eq!(rig.held().line, "shut");
    }
}
