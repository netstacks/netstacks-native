//! The live guard: the per-session state machine between the keyboard and the
//! device.
//!
//! Still no I/O. It consumes the bytes the user sends and the bytes the device
//! prints, and returns [`Action`]s for the session task to carry out, so the
//! whole Enter-withholding protocol is testable against recorded output.
//!
//! The protocol:
//!
//! - Every keystroke goes to the device as typed. The device is the line editor
//!   (tab completion, history and Ctrl-U all happen there) and Guard never tries
//!   to reconstruct it.
//! - Only the carriage return is withheld. At Enter the command is read from the
//!   device's echo on the cursor row after the prompt, by
//!   [`command_line::read_line`](crate::command_line::read_line), the function
//!   the command warning uses too. If the echo has not caught up (latency, a
//!   paste) the Enter waits for it to go quiet: 75 ms, or 300 ms when nothing
//!   echoed, and at most one second. Then the keystrokes stand in.
//! - Dry run sends the Enter at once and traces what Enforce would have held.
//!   Enforce holds a line the predicate trips on and waits for an answer:
//!   **Send anyway** sends the withheld bytes, **Cancel** clears the device's line
//!   with Ctrl-U. A hold nobody answers in [`HOLD_TIMEOUT`] is a Cancel.
//! - A paste (more than one line in one message) is evaluated line by line
//!   against a copy of the context stack and held as a whole if any line trips.
//! - A line with no prompt on the cursor row (a password prompt, a pager) is not
//!   a command, so its Enter passes straight through.

use std::borrow::Cow;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;

use super::context::{ContextKind, ContextStack, mentions_interface_or_vlan, prompt_prefix_end};
use super::facts::{FactStore, MAX_CAPTURE};
use super::verbs::{Intent, Verb, parse};
use super::{ConsultedFact, Evaluation, Verdict, evaluate};
use crate::command_line::{ECHO_TICK, EchoWait, Keystrokes, Reading, read_line};

/// A hold with no decision is a Cancel after this long.
pub const HOLD_TIMEOUT: Duration = Duration::from_secs(60);

/// Ctrl-U: the device clears its input line.
const CLEAR_LINE: u8 = 0x15;

/// Whether Guard only watches or also holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardMode {
    /// Evaluate and trace, never hold.
    DryRun,
    /// Hold a line the predicate trips on and ask.
    Enforce,
}

impl GuardMode {
    /// The stored spelling of the `guard.mode` setting.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::DryRun => "dry-run",
            Self::Enforce => "enforce",
        }
    }

    /// The mode a stored value names, or `None` for anything else.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        [Self::DryRun, Self::Enforce]
            .into_iter()
            .find(|mode| mode.id() == id)
    }
}

/// What the user is shown while a line is held.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HoldNotice {
    /// Names this hold, so a stale answer is ignored.
    pub id: String,
    /// The tripping line, with secrets redacted.
    pub command: String,
    /// Why it was held.
    pub reason: String,
    /// The objects the line acts on.
    pub objects: Vec<String>,
    /// One for a typed line; more when a pasted block was held.
    pub block_lines: usize,
}

/// One record of what the predicate saw, for the log.
#[derive(Clone, Debug)]
pub struct Trace {
    /// The verb's name.
    pub verb: &'static str,
    /// `PASS` or `HOLD`.
    pub verdict: &'static str,
    /// Why.
    pub reason: String,
    /// The line, with secrets redacted by the verb table. The log scrubs it again.
    pub line: String,
    /// What happened to the line: `dry-run`, `proceed`, `cancel`.
    pub choice: String,
    /// The facts the predicate read.
    pub facts: Vec<ConsultedFact>,
}

impl Trace {
    fn new(intent: &Intent, evaluation: &Evaluation, choice: &str) -> Self {
        Self {
            verb: intent.verb.name(),
            verdict: evaluation.verdict.name(),
            reason: evaluation.reason.clone(),
            line: intent.raw.clone(),
            choice: choice.to_owned(),
            facts: evaluation.facts_consulted.clone(),
        }
    }
}

/// Something the session task must do. Order matters.
#[derive(Clone, Debug)]
pub enum Action {
    /// Write these bytes to the device.
    Send(Vec<u8>),
    /// Tell the user a line is held, and arm a [`HOLD_TIMEOUT`] timer that calls
    /// [`Guard::on_hold_expired`].
    Hold(HoldNotice),
    /// Log a trace.
    Trace(Trace),
    /// An Enter is withheld until the device's echo settles. Call
    /// [`Guard::on_tick`] every [`ECHO_TICK`] until it stops asking. Output may
    /// settle it sooner.
    AwaitEcho,
    /// The hold with this id timed out and was cancelled; the user's dialog should close.
    HoldExpired(String),
}

struct Held {
    id: String,
    /// What to write if the user chooses Send anyway.
    send: Vec<u8>,
    /// The lines to replay through the context stack if they proceed.
    replay: Vec<String>,
    /// Whether the device holds a half-typed line that Cancel must clear.
    clear_on_cancel: bool,
    trace: Trace,
}

/// An Enter waiting for the echo to settle.
struct PendingEnter {
    /// The message as the keyboard sent it: a carriage return, or text ending in one.
    data: Vec<u8>,
    wait: EchoWait,
    /// Input that arrived meanwhile; replayed once the Enter is resolved.
    queued: Vec<u8>,
}

/// The output of a fact-teaching command, collected until the next prompt.
struct Capture {
    command: String,
    text: String,
}

/// Reconstructs the device's current output line from its bytes: escapes
/// stripped, `\r\n` and bare `\r` handled, backspaces applied. It reports each
/// prompt the first time it is recognised at the start of a line, which is when
/// the context stack is cross-checked.
#[derive(Default)]
struct LineTracker {
    line: String,
    prompt_found: bool,
    cr_pending: bool,
}

/// Remove escape sequences (CSI, OSC, two-byte ESC) but keep the control
/// characters the tracker needs: carriage return, line feed and backspace.
fn strip_escapes(chunk: &str) -> Cow<'_, str> {
    static ESCAPES: OnceLock<Regex> = OnceLock::new();
    ESCAPES
        .get_or_init(|| {
            Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]")
                .expect("the escape pattern is valid")
        })
        .replace_all(chunk, "")
}

impl LineTracker {
    /// Feed an output chunk. Returns the prompt the first time one is
    /// recognised on the current line, whatever follows it (`?` help and
    /// `logging synchronous` redraw the prompt with the half-typed command).
    fn feed(&mut self, clean: &str) -> Option<String> {
        for c in clean.chars() {
            if self.cr_pending {
                self.cr_pending = false;
                if c != '\n' {
                    // A bare CR: the device is redrawing from column 0.
                    self.line.clear();
                    self.prompt_found = false;
                }
            }
            match c {
                '\n' => {
                    self.line.clear();
                    self.prompt_found = false;
                }
                '\r' => self.cr_pending = true,
                '\u{8}' => {
                    self.line.pop();
                }
                c if c.is_control() => {}
                c => self.line.push(c),
            }
        }
        if self.cr_pending || self.prompt_found {
            return None;
        }
        let end = prompt_prefix_end(&self.line)?;
        self.prompt_found = true;
        Some(self.line[..end].to_owned())
    }
}

/// Plain text of an output chunk for fact capture: escapes and controls gone,
/// line ends as `\n`.
fn plain(chunk: &str) -> String {
    strip_escapes(chunk)
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect()
}

/// Advance `stack` past `line`, and say whether the line wrote something that
/// may change the session path: a config-mode line that names an interface or a
/// VLAN, other than entering one or running a `do` exec command.
fn advance(stack: &mut ContextStack, line: &str) -> bool {
    let kind = stack.kind();
    let before = stack.path();
    stack.on_input_line(line);
    !matches!(kind, ContextKind::Exec | ContextKind::Unknown)
        && stack.path() == before
        && !line.trim_start().to_ascii_lowercase().starts_with("do ")
        && mentions_interface_or_vlan(line)
}

/// The per-session guard.
pub struct Guard {
    mode: GuardMode,
    device: String,
    stack: ContextStack,
    store: FactStore,
    tracker: LineTracker,
    keys: Keystrokes,
    held: Option<Held>,
    pending: Option<PendingEnter>,
    capture: Option<Capture>,
    next_id: u64,
}

impl Guard {
    /// A guard for the device called `device`.
    #[must_use]
    pub fn new(device: &str, mode: GuardMode) -> Self {
        Self {
            mode,
            device: device.to_owned(),
            stack: ContextStack::new(),
            store: FactStore::default(),
            tracker: LineTracker::default(),
            keys: Keystrokes::default(),
            held: None,
            pending: None,
            capture: None,
            next_id: 0,
        }
    }

    /// The mode this guard was built with.
    #[must_use]
    pub const fn mode(&self) -> GuardMode {
        self.mode
    }

    /// Whether a line is held awaiting an answer.
    #[must_use]
    pub const fn is_holding(&self) -> bool {
        self.held.is_some()
    }

    /// Whether an Enter is withheld waiting for the echo.
    #[must_use]
    pub const fn is_awaiting_echo(&self) -> bool {
        self.pending.is_some()
    }

    /// Feed bytes the device printed. `echoed` is the text after the prompt on
    /// the cursor row once those bytes are in the model; `at` is the time since
    /// the session began.
    pub fn on_output(&mut self, chunk: &[u8], echoed: Option<&str>, at: Duration) -> Vec<Action> {
        let text = String::from_utf8_lossy(chunk);
        let clean = strip_escapes(&text);
        let prompt = self.tracker.feed(&clean);
        if let Some(capture) = &mut self.capture
            && capture.text.len() < MAX_CAPTURE
        {
            capture.text.push_str(&plain(&text));
        }
        if let Some(prompt) = prompt {
            self.stack.on_prompt(&prompt);
            self.keys.clear();
            if let Some(capture) = self.capture.take() {
                self.store.learn(&capture.command, &capture.text, at);
            }
        }
        match &mut self.pending {
            Some(pending) => pending.wait.output(),
            None => return Vec::new(),
        }
        self.poll_pending(echoed, at).unwrap_or_default()
    }

    /// Time passed while an Enter was withheld: call this every [`ECHO_TICK`]
    /// while [`Action::AwaitEcho`] is outstanding.
    pub fn on_tick(&mut self, echoed: Option<&str>, at: Duration) -> Vec<Action> {
        match &mut self.pending {
            Some(pending) => pending.wait.tick(ECHO_TICK),
            None => return Vec::new(),
        }
        self.poll_pending(echoed, at)
            .unwrap_or_else(|| vec![Action::AwaitEcho])
    }

    /// Feed bytes the user sent. Returns what to do with them, in order.
    pub fn on_input(&mut self, data: &[u8], echoed: Option<&str>, at: Duration) -> Vec<Action> {
        if self.held.is_some() {
            // The dialog is modal and nothing typed now has a line to land on.
            return Vec::new();
        }
        if let Some(pending) = &mut self.pending {
            pending.queued.extend_from_slice(data);
            return Vec::new();
        }
        let text = String::from_utf8_lossy(data);
        let norm = text.replace("\r\n", "\r").replace('\n', "\r");
        if !norm.contains('\r') {
            self.keys.note(data);
            return vec![Action::Send(data.to_vec())];
        }
        let mut parts: Vec<&str> = norm.split('\r').collect();
        let trailing = parts.pop().unwrap_or_default();
        if parts.len() > 1 || !trailing.is_empty() {
            return self.on_paste(data, &parts, trailing, echoed, at);
        }

        // One Enter, with any text that came in the same message.
        self.pending = Some(PendingEnter {
            data: data.to_vec(),
            wait: EchoWait::new(),
            queued: Vec::new(),
        });
        self.poll_pending(echoed, at)
            .unwrap_or_else(|| vec![Action::AwaitEcho])
    }

    /// Evaluate a message of several lines, held as a whole if any trips.
    fn on_paste(
        &mut self,
        data: &[u8],
        complete: &[&str],
        trailing: &str,
        echoed: Option<&str>,
        at: Duration,
    ) -> Vec<Action> {
        let mut lines = Vec::new();
        for (index, part) in complete.iter().chain(&[trailing]).enumerate() {
            let part = part.replace("\u{1b}[200~", "").replace("\u{1b}[201~", "");
            // The first line continues whatever the device already echoed.
            let line = if index == 0 {
                format!("{}{part}", echoed.unwrap_or_default().trim())
            } else {
                part
            };
            let line = line.trim().to_owned();
            if !line.is_empty() {
                lines.push(line);
            }
        }
        // The paste may end inside the brackets; the markers are not lines.
        self.commit(data, lines, false, at)
    }

    /// Look at the withheld Enter again. `None` while the echo has not settled.
    fn poll_pending(&mut self, echoed: Option<&str>, at: Duration) -> Option<Vec<Action>> {
        let pending = self.pending.as_ref()?;
        let reading = read_line(echoed, &self.keys, &pending.wait);
        if reading == Reading::Wait {
            return None;
        }
        let pending = self.pending.take()?;
        let mut actions = match reading {
            Reading::Wait => return None,
            // No prompt: a password prompt, a pager. Nothing to evaluate.
            Reading::NoPrompt => self.pass(&pending.data),
            Reading::Line(echoed_line) => {
                let text = String::from_utf8_lossy(&pending.data).into_owned();
                let typed = text.trim_end_matches(['\r', '\n']);
                let line = format!("{echoed_line}{typed}").trim().to_owned();
                if line.is_empty() {
                    // A bare Enter, or bytes typed with no echo (a credential).
                    self.pass(&pending.data)
                } else {
                    self.commit(&pending.data, vec![line], true, at)
                }
            }
        };
        // What was typed during the wait goes after the Enter, unless the line was held.
        if !pending.queued.is_empty() && self.held.is_none() {
            actions.extend(self.on_input(&pending.queued, echoed, at));
        }
        Some(actions)
    }

    fn pass(&mut self, data: &[u8]) -> Vec<Action> {
        self.keys.clear();
        vec![Action::Send(data.to_vec())]
    }

    /// Evaluate the lines one Enter commits. `typed` is true for a line typed at
    /// the prompt: the device holds its text, so Cancel must clear it.
    fn commit(
        &mut self,
        data: &[u8],
        lines: Vec<String>,
        typed: bool,
        at: Duration,
    ) -> Vec<Action> {
        let facts = self.store.facts(&self.device, at);
        let mut sim = self.stack.clone();
        let mut traces = Vec::new();
        let mut trip: Option<(Intent, Evaluation)> = None;
        let mut writes_path = false;
        for line in &lines {
            let intent = parse(line, &sim, &self.device);
            let evaluation = evaluate(&intent, &facts);
            let trips = evaluation.verdict == Verdict::Hold;
            if self.mode == GuardMode::DryRun && (trips || intent.verb != Verb::Unclassified) {
                let choice = if trips {
                    "dry-run (would hold)"
                } else {
                    "dry-run"
                };
                traces.push(Action::Trace(Trace::new(&intent, &evaluation, choice)));
            }
            if trips && trip.is_none() {
                trip = Some((intent, evaluation));
            }
            writes_path |= advance(&mut sim, line);
        }

        if let (GuardMode::Enforce, Some((intent, evaluation))) = (self.mode, trip) {
            self.next_id += 1;
            let id = format!("h{}", self.next_id);
            let notice = HoldNotice {
                id: id.clone(),
                command: intent.raw.clone(),
                reason: evaluation.reason.clone(),
                objects: intent.objects.iter().map(ToString::to_string).collect(),
                block_lines: lines.len(),
            };
            self.held = Some(Held {
                id,
                send: data.to_vec(),
                replay: lines,
                clear_on_cancel: typed,
                trace: Trace::new(&intent, &evaluation, "held"),
            });
            return vec![Action::Hold(notice)];
        }
        self.sent(&lines, sim, writes_path);
        let mut actions = vec![Action::Send(data.to_vec())];
        actions.extend(traces);
        actions
    }

    /// The lines went to the device: advance the stack and watch for the
    /// output of a command that teaches a fact.
    fn sent(&mut self, lines: &[String], stack: ContextStack, writes_path: bool) {
        self.stack = stack;
        self.keys.clear();
        if writes_path {
            self.store.forget_path();
        }
        if let Some(last) = lines.last() {
            if FactStore::teaches(last) {
                self.capture = Some(Capture {
                    command: last.clone(),
                    text: String::new(),
                });
            } else {
                self.capture = None;
            }
        }
    }

    /// Resolve a hold. A stale or unknown id is ignored.
    pub fn on_decision(&mut self, id: &str, proceed: bool) -> Vec<Action> {
        let Some(held) = self.held.take_if(|held| held.id == id) else {
            return Vec::new();
        };
        let mut trace = held.trace;
        if proceed {
            "proceed".clone_into(&mut trace.choice);
            let mut sim = self.stack.clone();
            let mut writes_path = false;
            for line in &held.replay {
                writes_path |= advance(&mut sim, line);
            }
            self.sent(&held.replay, sim, writes_path);
            vec![Action::Send(held.send), Action::Trace(trace)]
        } else {
            "cancel".clone_into(&mut trace.choice);
            self.cancelled(held.clear_on_cancel, trace, None)
        }
    }

    /// The [`HOLD_TIMEOUT`] fired for `id`. If that hold is still open it is
    /// cancelled and traced as such; one already decided is left alone.
    pub fn on_hold_expired(&mut self, id: &str) -> Vec<Action> {
        let Some(held) = self.held.take_if(|held| held.id == id) else {
            return Vec::new();
        };
        let mut trace = held.trace;
        trace.choice = format!("cancel (no decision within {}s)", HOLD_TIMEOUT.as_secs());
        self.cancelled(held.clear_on_cancel, trace, Some(held.id))
    }

    fn cancelled(&mut self, clear: bool, trace: Trace, expired: Option<String>) -> Vec<Action> {
        self.keys.clear();
        let mut actions = Vec::new();
        if clear {
            actions.push(Action::Send(vec![CLEAR_LINE]));
        }
        if let Some(id) = expired {
            actions.push(Action::HoldExpired(id));
        }
        actions.push(Action::Trace(trace));
        actions
    }
}

#[cfg(test)]
mod tests;
