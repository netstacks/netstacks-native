//! Session Guard: a deterministic predicate over the line about to be sent.
//!
//! The engine is pure and I/O-free. The session task feeds it the bytes the user
//! sends and the bytes the device prints, and executes the [`live::Action`]s it
//! returns. It inspects only the line about to be sent and never runs anything
//! (`docs/03` §7). Ported from the old app's `agent/src/guard/` and its spec,
//! `gaurd work.md`; the probe login is not ported, so every fact comes from the
//! session's own output ([`facts`]).
//!
//! One predicate is registered:
//!
//! ```text
//! verb == interface.admin_down
//!   && object in session.path_objects
//!   && stp.has_alternate(ingress vlan) == false
//! ```
//!
//! Unknown facts pass for a person.

pub mod context;
pub mod facts;
pub mod live;
pub mod object;
pub mod verbs;

use std::collections::HashSet;

pub use live::{Action, Guard, GuardMode, HOLD_TIMEOUT, HoldNotice, Trace};
pub use object::ObjectRef;
pub use verbs::{Intent, Verb};

/// A fact that may be unknown. Unknown is a real value and it propagates; it is
/// never collapsed to a default.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Known<T> {
    /// The session showed it.
    Known(T),
    /// It has not been shown, or has expired, or the device refused to show it.
    Unknown,
}

/// A fact with the provenance a trace needs.
#[derive(Clone, Debug)]
pub struct FactValue<T> {
    /// What the fact is.
    pub value: Known<T>,
    /// The commands it came from.
    pub source: String,
    /// Seconds since the output was printed, at evaluation time.
    pub age_secs: u64,
}

/// Everything the predicate can consult.
#[derive(Clone, Debug)]
pub struct SessionFacts {
    /// Every object whose failure would sever the session.
    pub path_objects: FactValue<HashSet<ObjectRef>>,
    /// Whether the ingress VLAN has a spanning-tree alternate port.
    pub stp_has_alternate: FactValue<bool>,
}

/// What Guard decided about one line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// Send the line.
    Pass,
    /// Hold the line and ask.
    Hold,
}

impl Verdict {
    /// The verdict's name in a trace.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Hold => "HOLD",
        }
    }
}

/// One fact as the predicate saw it, for the trace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConsultedFact {
    /// The fact's name.
    pub name: String,
    /// Its value, rendered.
    pub value: String,
    /// The commands it came from.
    pub source: String,
    /// Seconds since the output was printed.
    pub age_secs: u64,
}

/// The predicate's answer and the facts behind it.
#[derive(Clone, Debug)]
pub struct Evaluation {
    /// Pass or hold.
    pub verdict: Verdict,
    /// Why, in a sentence.
    pub reason: String,
    /// The facts the predicate read.
    pub facts_consulted: Vec<ConsultedFact>,
}

fn render_path(path: &Known<HashSet<ObjectRef>>) -> String {
    match path {
        Known::Unknown => "unknown".to_owned(),
        Known::Known(set) => {
            let mut names: Vec<String> = set.iter().map(ToString::to_string).collect();
            names.sort();
            format!("[{}]", names.join(", "))
        }
    }
}

fn render_bool(value: &Known<bool>) -> String {
    match value {
        Known::Known(value) => value.to_string(),
        Known::Unknown => "unknown".to_owned(),
    }
}

/// The predicate. Microseconds, no I/O.
#[must_use]
pub fn evaluate(intent: &Intent, facts: &SessionFacts) -> Evaluation {
    if intent.verb != Verb::InterfaceAdminDown {
        return Evaluation {
            verdict: Verdict::Pass,
            reason: format!("no predicate registered for {}", intent.verb.name()),
            facts_consulted: Vec::new(),
        };
    }

    let mut consulted = vec![ConsultedFact {
        name: "session.path_objects".to_owned(),
        value: render_path(&facts.path_objects.value),
        source: facts.path_objects.source.clone(),
        age_secs: facts.path_objects.age_secs,
    }];
    let unknown = |consulted: Vec<ConsultedFact>, what: &str| Evaluation {
        verdict: Verdict::Pass,
        reason: format!("{what} is unknown; a person's line passes silently"),
        facts_consulted: consulted,
    };

    let Known::Known(path) = &facts.path_objects.value else {
        return unknown(consulted, "session.path_objects");
    };
    let Some(hit) = intent.objects.iter().find(|object| path.contains(object)) else {
        return Evaluation {
            verdict: Verdict::Pass,
            reason: "the object is not in the session path".to_owned(),
            facts_consulted: consulted,
        };
    };

    let vlan = facts::ingress_vlan(path).map_or_else(|| "-".to_owned(), |vlan| vlan.to_string());
    consulted.push(ConsultedFact {
        name: format!("stp.has_alternate({vlan})"),
        value: render_bool(&facts.stp_has_alternate.value),
        source: facts.stp_has_alternate.source.clone(),
        age_secs: facts.stp_has_alternate.age_secs,
    });

    match facts.stp_has_alternate.value {
        Known::Unknown => unknown(consulted, "stp.has_alternate"),
        Known::Known(true) => Evaluation {
            verdict: Verdict::Pass,
            reason: format!(
                "{hit} carries this session but VLAN {vlan} has a spanning-tree alternate; traffic will reconverge"
            ),
            facts_consulted: consulted,
        },
        Known::Known(false) => Evaluation {
            verdict: Verdict::Hold,
            reason: format!(
                "{hit} carries this session and VLAN {vlan} has no spanning-tree alternate; this command will sever the session"
            ),
            facts_consulted: consulted,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::context::ContextStack;
    use super::facts::FactStore;
    use super::verbs::parse;
    use super::*;

    const SHOW_USERS: &str = include_str!("fixtures/ios_xe/show_users.txt");
    const IP_ROUTE_SVI: &str = include_str!("fixtures/ios_xe/ip_route_svi.txt");
    const TRUNKS: &str = include_str!("fixtures/ios_xe/interfaces_trunk.txt");
    const LINE_VTY: &str = include_str!("fixtures/ios_xe/run_line_vty.txt");
    const STP_NO_ALT: &str = include_str!("fixtures/ios_xe/spanning_tree_vlan10_no_alt.txt");
    const STP_ALT: &str = include_str!("fixtures/ios_xe/spanning_tree_vlan10_alt.txt");

    const DEVICE: &str = "mgmt-sw-01";

    fn facts(stp_output: &str) -> SessionFacts {
        let mut store = FactStore::default();
        let at = Duration::from_secs(10);
        store.learn("show users", SHOW_USERS, at);
        store.learn("show ip route 10.20.4.55", IP_ROUTE_SVI, at);
        store.learn("show interfaces trunk", TRUNKS, at);
        store.learn("show run | section line vty", LINE_VTY, at);
        store.learn("show spanning-tree vlan 10", stp_output, at);
        store.facts(DEVICE, Duration::from_secs(61))
    }

    fn intent_after(lines: &[&str]) -> Intent {
        let mut stack = ContextStack::new();
        let (last, earlier) = lines.split_last().expect("a line");
        for line in earlier {
            stack.on_input_line(line);
        }
        parse(last, &stack, DEVICE)
    }

    #[test]
    fn shutting_the_uplink_trunk_holds() {
        let intent = intent_after(&["conf t", "int gi1/0/24", "shut"]);
        let evaluation = evaluate(&intent, &facts(STP_NO_ALT));
        assert_eq!(evaluation.verdict, Verdict::Hold, "{}", evaluation.reason);
        assert!(evaluation.reason.contains("sever"));
        assert_eq!(evaluation.facts_consulted.len(), 2);
        assert_eq!(evaluation.facts_consulted[1].name, "stp.has_alternate(10)");
        assert_eq!(evaluation.facts_consulted[1].value, "false");
        assert_eq!(evaluation.facts_consulted[0].age_secs, 51);
    }

    #[test]
    fn shutting_an_unrelated_port_passes() {
        let intent = intent_after(&["conf t", "int gi1/0/5", "shut"]);
        let evaluation = evaluate(&intent, &facts(STP_NO_ALT));
        assert_eq!(evaluation.verdict, Verdict::Pass);
        assert_eq!(evaluation.facts_consulted.len(), 1);
    }

    #[test]
    fn an_alternate_means_reconverge_not_sever() {
        let intent = intent_after(&["conf t", "int gi1/0/24", "shut"]);
        let evaluation = evaluate(&intent, &facts(STP_ALT));
        assert_eq!(evaluation.verdict, Verdict::Pass);
        assert!(evaluation.reason.contains("reconverge"));
    }

    #[test]
    fn no_shut_is_not_symmetric() {
        let intent = intent_after(&["conf t", "int gi1/0/24", "no shut"]);
        assert_eq!(evaluate(&intent, &facts(STP_NO_ALT)).verdict, Verdict::Pass);
    }

    #[test]
    fn unknown_facts_pass() {
        let intent = intent_after(&["conf t", "int gi1/0/24", "shut"]);
        let mut unknown_stp = facts(STP_NO_ALT);
        unknown_stp.stp_has_alternate.value = Known::Unknown;
        assert_eq!(evaluate(&intent, &unknown_stp).verdict, Verdict::Pass);
        let mut unknown_path = facts(STP_NO_ALT);
        unknown_path.path_objects.value = Known::Unknown;
        assert_eq!(evaluate(&intent, &unknown_path).verdict, Verdict::Pass);
    }

    #[test]
    fn a_prompt_that_disagrees_makes_shut_unclassified_and_it_passes() {
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        stack.on_input_line("int gi1/0/24");
        stack.on_prompt("mgmt-sw-01(config-vlan)#");
        let intent = parse("shut", &stack, DEVICE);
        assert_eq!(intent.verb, Verb::Unclassified);
        assert_eq!(evaluate(&intent, &facts(STP_NO_ALT)).verdict, Verdict::Pass);
    }

    #[test]
    fn a_pasted_block_holds_if_any_line_trips() {
        let block =
            "conf t\ninterface Gi1/0/5\n description edge\ninterface Gi1/0/24\n shutdown\nend\n";
        let mut stack = ContextStack::new();
        let facts = facts(STP_NO_ALT);
        let mut verdicts = Vec::new();
        for line in block.lines() {
            let intent = parse(line, &stack, DEVICE);
            verdicts.push(evaluate(&intent, &facts).verdict);
            stack.on_input_line(line);
        }
        assert_eq!(
            verdicts
                .iter()
                .filter(|verdict| **verdict == Verdict::Hold)
                .count(),
            1
        );
    }
}
