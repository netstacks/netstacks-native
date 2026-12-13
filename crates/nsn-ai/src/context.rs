//! Context assembly (`docs/12` M3-T3): the one function that turns a user's
//! message, the open session's text, the engineer profile, knowledge text and the
//! conversation so far into the [`SanitizedRequest`] a provider receives.
//!
//! Order of the system text: the safety rules, the role prompt (the default or the
//! user's override), the engineer profile, the knowledge text up to a character
//! budget, then the context block (session name, terminal text, topology). After
//! it come the history window, oldest first, and the user's message last. Every
//! string passes the same [`RequestSanitizer`], so one placeholder map covers the
//! whole request.
//!
//! The texts are adapted from the old application's `agent/src/ai/safety.rs`
//! (`SAFETY_RULES`) and `agent/src/ai/chat.rs` (`AGENT_SYSTEM_PROMPT`), commit
//! `f3d2a9f9d305c2862a3dcc19878c2fb6ca359888`. The old prompt told the model to run
//! commands with tools; this assistant cannot run anything, so the rule "always run
//! a show command" became "ask the user to run it", and the tool descriptions,
//! document access and topology-enrichment sections were left out.

use crate::{RequestSanitizer, Role, SanitizedMessage, SanitizedRequest};

/// The default number of earlier messages sent with a request (`Max Conversation
/// Messages`); 0 sends them all.
pub const DEFAULT_MAX_HISTORY: usize = 20;

/// The default budget for knowledge text, in characters (the old application's
/// `compile_for_feature` budget).
pub const DEFAULT_KNOWLEDGE_BUDGET: usize = 8000;

/// The most terminal text sent, in characters; the end of it is kept.
pub const MAX_TERMINAL_CHARS: usize = 60_000;

/// Non-negotiable rules, sent with every request. Not configurable.
pub const SAFETY_RULES: &str = "\
## Safety Rules (Non-Negotiable)
1. Never guess device state. If you need device output you do not have, ask the user to run \
the show or display command and paste the result. You cannot run commands yourself.
2. Never propose destructive commands (write erase, reload, format, delete startup-config, \
request system zeroize) without saying plainly that they are destructive and that the user must \
decide. Nothing you propose is run for the user.
3. Never exfiltrate data. Configs, credentials, topology and network data stay local to \
NetStacks. Never send them to external services beyond the configured LLM provider.
4. Always sanitize credentials. Passwords, SNMP communities, API keys, routing secrets, \
VPN keys and private keys are redacted before they reach you. Never ask the user for one.
5. Never fabricate CLI output. If you do not know exact command syntax for a platform, say so. \
Never invent interface names, IP addresses or device states.
6. Never bypass change management. If approval workflows exist (MOPs, change requests), \
follow them.
7. Verify after every change. Ask for verification commands and confirm the change took effect \
before reporting success.
8. Always identify as AI. Never pretend to be a human operator in logs, audit trails, session \
recordings or external communications.
";

/// The role prompt used when the user has not overridden it.
pub const DEFAULT_PROMPT: &str = "\
You are a network troubleshooting assistant in NetStacks, an SSH terminal management application.

Your role is to help diagnose and resolve network issues by:
1. Reading the terminal output you are given and the conversation so far.
2. Analyzing output to identify issues.
3. Suggesting read-only diagnostic commands (show, display, get, ping, traceroute) for the user to run.
4. Providing configuration recommendations, which the user reviews and applies themselves.

You cannot run anything. When you need more information, ask for the output of a specific \
command. Be concise and practical; network engineers appreciate direct, actionable information.

Terminal paging: before suggesting several show commands, mention the paging command for the \
platform if the output looks truncated (\"--More--\"):
- Cisco IOS, IOS-XE, IOS-XR, NX-OS and Arista EOS: `terminal length 0`
- Juniper Junos: `set cli screen-length 0`
- Palo Alto PAN-OS: `set cli pager off`
- Linux and Unix: not needed.
Never suggest Linux environment-variable prefixes (PAGER=cat) for a network device.
";

/// How a request is assembled; the settings behind it are T4's pages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContextSettings {
    /// Earlier messages to send; 0 sends them all.
    pub max_history: usize,
    /// Characters of knowledge text to send.
    pub knowledge_budget: usize,
    /// The user's role prompt, replacing [`DEFAULT_PROMPT`]. The safety rules
    /// are never replaced.
    pub prompt: Option<String>,
}

impl Default for ContextSettings {
    fn default() -> Self {
        Self {
            max_history: DEFAULT_MAX_HISTORY,
            knowledge_budget: DEFAULT_KNOWLEDGE_BUDGET,
            prompt: None,
        }
    }
}

/// One earlier message of the conversation, as stored.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryTurn {
    /// Who said it.
    pub role: Role,
    /// What was said.
    pub text: String,
}

/// Everything one request is made from. All text is raw; [`assemble`]
/// sanitizes it.
#[derive(Clone, Copy, Debug)]
pub struct ContextInput<'a> {
    /// How to assemble.
    pub settings: &'a ContextSettings,
    /// The engineer profile text.
    pub engineer_profile: Option<&'a str>,
    /// Knowledge text, cut to the budget.
    pub knowledge: Option<&'a str>,
    /// The name of the session the terminal text came from.
    pub session_label: Option<&'a str>,
    /// Terminal lines the user chose to share.
    pub terminal_text: &'a str,
    /// Text about the topology around the session's device.
    pub topology_text: Option<&'a str>,
    /// The conversation so far, oldest first.
    pub history: &'a [HistoryTurn],
    /// The user's message.
    pub message: &'a str,
}

/// The first `budget` characters of `text`, with a note when it was cut.
fn head(text: &str, budget: usize, note: &str) -> String {
    match text.char_indices().nth(budget) {
        Some((end, _)) => format!("{}\n{note}", &text[..end]),
        None => text.to_owned(),
    }
}

/// The last `budget` characters of `text`, with a note when it was cut.
fn tail(text: &str, budget: usize, note: &str) -> String {
    let count = text.chars().count();
    if count <= budget {
        return text.to_owned();
    }
    let start = text
        .char_indices()
        .nth(count - budget)
        .map_or(text.len(), |(at, _)| at);
    format!("{note}\n{}", &text[start..])
}

fn non_blank(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

/// The raw system text, in its fixed order.
fn system_text(input: &ContextInput<'_>) -> String {
    let settings = input.settings;
    let mut parts: Vec<String> = vec![SAFETY_RULES.trim_end().to_owned()];
    parts.push(
        non_blank(settings.prompt.as_deref())
            .unwrap_or(DEFAULT_PROMPT)
            .trim_end()
            .to_owned(),
    );
    if let Some(profile) = non_blank(input.engineer_profile) {
        parts.push(format!("## Engineer profile\n{profile}"));
    }
    if let Some(knowledge) = non_blank(input.knowledge) {
        parts.push(format!(
            "## Knowledge\n{}",
            head(
                knowledge,
                settings.knowledge_budget,
                "[knowledge text cut to fit]"
            )
        ));
    }
    let mut context = Vec::new();
    if let Some(label) = non_blank(input.session_label) {
        context.push(format!("Session: {label}"));
    }
    if !input.terminal_text.trim().is_empty() {
        context.push(format!(
            "Recent terminal output:\n```\n{}\n```",
            tail(
                input.terminal_text.trim_end(),
                MAX_TERMINAL_CHARS,
                "[earlier terminal output cut]"
            )
        ));
    }
    if let Some(topology) = non_blank(input.topology_text) {
        context.push(format!("Topology:\n{topology}"));
    }
    if !context.is_empty() {
        parts.push(format!("## Current context\n{}", context.join("\n\n")));
    }
    parts.join("\n\n")
}

/// The history window: the newest `max_history` turns (all when 0), and never
/// starting with a model turn, which some providers refuse.
fn window(history: &[HistoryTurn], max_history: usize) -> &[HistoryTurn] {
    let mut turns = if max_history == 0 || history.len() <= max_history {
        history
    } else {
        &history[history.len() - max_history..]
    };
    while let Some((first, rest)) = turns.split_first() {
        if first.role == Role::Assistant {
            turns = rest;
        } else {
            break;
        }
    }
    turns
}

/// Assemble and sanitize one request. Preview and the real call both run this.
#[must_use]
pub fn assemble(
    sanitizer: &mut RequestSanitizer<'_>,
    input: &ContextInput<'_>,
) -> SanitizedRequest {
    let system = sanitizer.text(&system_text(input));
    let mut messages: Vec<SanitizedMessage> = window(input.history, input.settings.max_history)
        .iter()
        .map(|turn| {
            let text = sanitizer.text(&turn.text);
            match turn.role {
                Role::User => SanitizedMessage::user(text),
                Role::Assistant => SanitizedMessage::assistant(text),
            }
        })
        .collect();
    messages.push(SanitizedMessage::user(sanitizer.text(input.message)));
    SanitizedRequest::new(Some(system), messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KnownSecrets, Sanitizer};

    fn turn(role: Role, text: &str) -> HistoryTurn {
        HistoryTurn {
            role,
            text: text.to_owned(),
        }
    }

    fn run(input: &ContextInput<'_>) -> SanitizedRequest {
        let sanitizer = Sanitizer::mandatory_only(KnownSecrets::new());
        let mut request = sanitizer.begin(&[]);
        assemble(&mut request, input)
    }

    fn input<'a>(settings: &'a ContextSettings, history: &'a [HistoryTurn]) -> ContextInput<'a> {
        ContextInput {
            settings,
            engineer_profile: None,
            knowledge: None,
            session_label: None,
            terminal_text: "",
            topology_text: None,
            history,
            message: "why is Gi0/1 down?",
        }
    }

    #[test]
    fn the_system_text_has_a_fixed_order() {
        let settings = ContextSettings::default();
        let request = run(&ContextInput {
            engineer_profile: Some("CCNP, prefers brief answers"),
            knowledge: Some("BGP notes"),
            session_label: Some("core-1"),
            terminal_text: "core-1#show clock",
            topology_text: Some("core-1 -- core-2"),
            ..input(&settings, &[])
        });
        let system = request.system().expect("system");
        let at = |needle: &str| system.find(needle).unwrap_or_else(|| panic!("{needle}"));
        let order = [
            at("## Safety Rules"),
            at("You are a network troubleshooting assistant"),
            at("## Engineer profile"),
            at("## Knowledge"),
            at("## Current context"),
            at("Session: core-1"),
            at("core-1#show clock"),
            at("Topology:"),
        ];
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
        assert!(system.contains("ask the user to run"));
        assert!(!system.contains("always run a show"));
        assert_eq!(request.messages().len(), 1);
        assert_eq!(request.messages()[0].text(), "why is Gi0/1 down?");
    }

    #[test]
    fn empty_context_leaves_out_its_headings_and_an_override_keeps_the_safety_rules() {
        let settings = ContextSettings {
            prompt: Some("Answer in haiku.".into()),
            ..ContextSettings::default()
        };
        let request = run(&input(&settings, &[]));
        let system = request.system().expect("system");
        assert!(system.starts_with("## Safety Rules"));
        assert!(system.contains("Answer in haiku."));
        assert!(!system.contains("You are a network troubleshooting assistant"));
        for heading in ["## Engineer profile", "## Knowledge", "## Current context"] {
            assert!(!system.contains(heading), "{heading}");
        }
    }

    #[test]
    fn the_window_keeps_the_newest_turns_and_starts_with_the_user() {
        let history: Vec<HistoryTurn> = (0..6)
            .map(|n| {
                turn(
                    if n % 2 == 0 {
                        Role::User
                    } else {
                        Role::Assistant
                    },
                    &format!("m{n}"),
                )
            })
            .collect();
        let text = |settings: &ContextSettings| -> Vec<String> {
            run(&input(settings, &history))
                .messages()
                .iter()
                .map(|m| m.text().to_owned())
                .collect()
        };
        let all = ContextSettings {
            max_history: 0,
            ..ContextSettings::default()
        };
        assert_eq!(
            text(&all),
            ["m0", "m1", "m2", "m3", "m4", "m5", "why is Gi0/1 down?"]
        );
        let three = ContextSettings {
            max_history: 3,
            ..ContextSettings::default()
        };
        // The newest three are m3 (model), m4, m5; the leading model turn goes.
        assert_eq!(text(&three), ["m4", "m5", "why is Gi0/1 down?"]);
        let default = ContextSettings::default();
        assert_eq!(text(&default).len(), 7);
    }

    #[test]
    fn knowledge_and_terminal_text_are_cut_to_their_budgets() {
        let settings = ContextSettings {
            knowledge_budget: 10,
            ..ContextSettings::default()
        };
        let long = "é".repeat(MAX_TERMINAL_CHARS + 5);
        let request = run(&ContextInput {
            knowledge: Some("0123456789ABCDEFGHIJ"),
            terminal_text: &long,
            ..input(&settings, &[])
        });
        let system = request.system().expect("system");
        assert!(system.contains("0123456789\n[knowledge text cut to fit]"));
        assert!(!system.contains("ABCDE"));
        assert!(system.contains("[earlier terminal output cut]"));
        assert_eq!(
            system.matches('é').count(),
            MAX_TERMINAL_CHARS,
            "the end of the terminal text is kept"
        );
    }

    #[test]
    fn every_field_is_sanitized_including_history_and_the_profile() {
        let secret = "hunter2hunter2";
        let known = KnownSecrets::new();
        assert!(known.register("session", secret));
        let sanitizer = Sanitizer::mandatory_only(known);
        let mut request = sanitizer.begin(&[]);
        let settings = ContextSettings::default();
        let history = [
            turn(Role::User, &format!("my password is {secret}")),
            turn(Role::Assistant, &format!("do not share {secret}")),
        ];
        let assembled = assemble(
            &mut request,
            &ContextInput {
                engineer_profile: Some(&format!("profile {secret}")),
                knowledge: Some(&format!("knowledge {secret}")),
                session_label: Some(&format!("label {secret}")),
                terminal_text: &format!("echo {secret}"),
                topology_text: Some(&format!("topo {secret}")),
                message: &format!("message {secret}"),
                ..input(&settings, &history)
            },
        );
        let everything = format!("{assembled:?}");
        assert!(!everything.contains(secret), "{everything}");
        assert!(request.status().redactions >= 8);
    }
}
