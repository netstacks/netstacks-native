//! The read-only command classifier (`docs/03` §4.4).
//!
//! A proposed command is read-only when its first token is one of
//! [`ALLOWED_FIRST_TOKENS`] and no deny pattern matches. It only labels a
//! proposal chip; nothing here runs, sends or approves a command, and a label
//! of read-only never makes a proposal reach a terminal on its own.
//!
//! Ported from the old application's `agent/src/tasks/tools/filter.rs`
//! (`CommandFilter`, commit `f3d2a9f9d305c2862a3dcc19878c2fb6ca359888`), with
//! `monitor` added to the first tokens (owner decision, `docs/12` M3-T3). The
//! fixture `tests/data/read_only_commands.json` is the old
//! `read_only_commands.json` from the same commit, shared by the old Rust and
//! TypeScript filters so they cannot drift.

use std::sync::LazyLock;

use regex::Regex;

/// The first words of a read-only command, compared whole and ignoring case.
pub const ALLOWED_FIRST_TOKENS: [&str; 8] = [
    "show",
    "display",
    "get",
    "list",
    "ping",
    "traceroute",
    "trace",
    "monitor",
];

/// What the classifier decided.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// A read-only command.
    ReadOnly,
    /// A deny pattern matched; the reason is a fixed phrase.
    Blocked(&'static str),
    /// The first token is not on the allow list.
    NotListed,
}

impl Verdict {
    /// Whether the command is read-only.
    #[must_use]
    pub const fn is_read_only(self) -> bool {
        matches!(self, Self::ReadOnly)
    }
}

/// The deny patterns, each with the reason shown for it. They run on the
/// trimmed, lower-cased command, and `(?m)^` anchors catch a leading newline.
const DENY: [(&str, &str); 26] = [
    (
        r"[;&|`]|\$\(|>\s*[^=]|<\s*\(|\\\n|&&|\|\|",
        "Shell metacharacters and command chaining are not allowed",
    ),
    (r"[\r\n]", "Multi-line commands are not allowed"),
    (
        r"(?m)^\s*(start\s+shell|bash|run\s+(?:start\s+)?shell|run\s+bash|enable\s+shell|shell|cli|cgi|kshell)\b",
        "Shell escapes drop into a vendor shell with full command access",
    ),
    (
        r"(?m)^\s*do\s+(reload|reset|delete|erase|clear|copy|format|write|debug|enable)\b",
        "`do` invokes privileged commands from config mode",
    ),
    (
        r"(?m)^\s*conf(?:ig(?:ure)?)?(?:\s+t(?:erminal)?)?\b",
        "Configuration mode commands are not allowed",
    ),
    (
        r"(?m)^\s*write(?:\s+(?:mem(?:ory)?|erase|file|terminal))?\b",
        "Write commands modify device configuration",
    ),
    (
        r"(?m)^\s*copy\s+(?:run(?:ning)?|start(?:up)?|tftp|ftp|http|scp|usb|flash|disk|nvram)\b",
        "Copy commands can overwrite configuration or move files",
    ),
    (r"(?m)^\s*reload\b", "Reload commands restart the device"),
    (
        r"(?m)^\s*request\s+(?:system\s+(?:reboot|halt|power-off|zeroize)|chassis\s+(?:cb|routing-engine)|firmware|software)\b",
        "`request` commands trigger administrative actions on Juniper devices",
    ),
    (
        r"(?m)^\s*system\s+(?:reset|reboot|halt|shutdown)\b",
        "System commands restart or halt the device",
    ),
    (
        r"(?m)^\s*factory-reset\b",
        "Factory-reset wipes the device configuration",
    ),
    (
        r"(?m)^\s*format\s+(?:flash|disk|bootflash|nvram|usb)",
        "Format erases device storage",
    ),
    (
        r"(?m)^\s*boot\s+system\b",
        "Boot system changes the boot image",
    ),
    (
        r"(?m)^\s*(?:archive|software)\s+(?:download|install|commit|activate)",
        "Archive/software install changes device firmware",
    ),
    (
        r"(?m)^\s*install\s+(?:commit|activate|add|remove)\b",
        "Install commands modify the active firmware",
    ),
    (r"(?m)^\s*no\s+\S+", "No commands delete configuration"),
    (
        r"(?m)^\s*(?:delete|erase|destroy|wipe)\b",
        "Delete/erase commands remove files or configurations",
    ),
    (
        r"(?m)^\s*clear\s+(?:line|logging|ip|ipv6|arp|mac|counters?|interface|configuration|crypto|isis|ospf|bgp|mpls|route|nd)\b",
        "Clear commands remove operational data",
    ),
    (
        r"(?m)^\s*clear\s+configuration\b",
        "Clear configuration is a Juniper factory-reset equivalent",
    ),
    (
        r"(?m)^\s*set\s+\S+",
        "Set commands modify Juniper configuration",
    ),
    (
        r"(?m)^\s*commit(?:\s+(?:confirmed|check|and-quit|synchronize))?\b",
        "Commit applies configuration changes",
    ),
    (
        r"(?m)^\s*(?:edit|top|exit|update|annotate)\b",
        "Configuration-mode navigation commands are not allowed",
    ),
    (
        r"(?m)^\s*rollback\b",
        "Rollback reverts configuration changes",
    ),
    (
        r"(?m)^\s*(?:load|replace)\s+(?:merge|override|set|patch|update|pattern|terminal)",
        "Load/replace commands inject configuration",
    ),
    (
        r"(?m)^\s*verify\s+(?:md5|sha)",
        "verify md5/sha can be combined with copy/install workflows",
    ),
    (
        r"(?m)^\s*hw-module\s+(?:reset|reload)",
        "hw-module reset reboots a line card",
    ),
];

static COMPILED: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    DENY.iter()
        .map(|(pattern, reason)| {
            (
                Regex::new(pattern)
                    .unwrap_or_else(|error| panic!("deny pattern {pattern} is invalid: {error}")),
                *reason,
            )
        })
        .collect()
});

/// Classify one proposed command.
#[must_use]
pub fn classify(command: &str) -> Verdict {
    let normalized = command.trim().to_lowercase();
    if let Some((_, reason)) = COMPILED
        .iter()
        .find(|(pattern, _)| pattern.is_match(&normalized))
    {
        return Verdict::Blocked(reason);
    }
    let first = normalized.split_whitespace().next().unwrap_or("");
    if ALLOWED_FIRST_TOKENS.contains(&first) {
        Verdict::ReadOnly
    } else {
        Verdict::NotListed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_applications_shared_fixture_classifies_the_same() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../tests/data/read_only_commands.json"))
                .expect("fixture");
        assert!(cases.len() > 30);
        for case in cases {
            let command = case["command"].as_str().expect("command");
            assert_eq!(
                classify(command).is_read_only(),
                case["read_only"].as_bool().expect("read_only"),
                "{command:?}"
            );
        }
    }

    #[test]
    fn the_old_unit_tests_hold() {
        for command in [
            "show version",
            "show running-config",
            "display interface brief",
            "ping 8.8.8.8",
            "traceroute 1.1.1.1",
            "SHOW VERSION",
            "monitor interface traffic",
            "list",
            "get system status",
        ] {
            assert_eq!(classify(command), Verdict::ReadOnly, "{command}");
        }
        for command in [
            "configure terminal",
            "conf t",
            "config t",
            "write memory",
            "write mem",
            "copy running-config startup-config",
            "no ip route",
            "reload",
            "delete flash:config.txt",
            "clear line vty 0",
            "clear counters",
            "set interfaces",
            "commit",
            "edit protocols",
            "rollback 1",
            "debug all",
            "test interfaces",
            "enable",
        ] {
            assert!(!classify(command).is_read_only(), "{command}");
        }
    }

    #[test]
    fn reasons_are_fixed_phrases_and_an_unlisted_word_is_not_blocked() {
        assert_eq!(
            classify("show version; reload"),
            Verdict::Blocked("Shell metacharacters and command chaining are not allowed")
        );
        assert_eq!(
            classify("show version\nreload"),
            Verdict::Blocked("Multi-line commands are not allowed")
        );
        assert_eq!(classify("frobnicate"), Verdict::NotListed);
        assert_eq!(classify(""), Verdict::NotListed);
        assert_eq!(classify("   \n show clock"), Verdict::ReadOnly);
    }

    #[test]
    fn a_leading_newline_does_not_hide_a_denied_command() {
        assert!(!classify("\nreload").is_read_only());
        assert!(!classify("show clock\n\nconf t").is_read_only());
    }
}
