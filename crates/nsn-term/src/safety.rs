//! The command warning: a fixed table of risky commands, checked against the
//! line about to be sent.
//!
//! It is the old app's `commandSafetyEngine.ts` table, 22 patterns of which
//! ten are rated dangerous and twelve warn, with the vendor gates by CLI
//! flavour. It never sends or runs anything, and it sees only the line.

use std::sync::OnceLock;

use regex::Regex;

use crate::flavour::CliFlavour;

/// How risky a command is.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Level {
    /// Nothing in the table matches.
    Safe,
    /// Worth a second look.
    Warn,
    /// Likely to cause an outage or lose data.
    Dangerous,
}

/// How bad one reason is, for how the dialog draws it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    /// A note.
    Low,
    /// Something to weigh.
    Medium,
    /// Something to stop for.
    High,
}

/// One reason a command was flagged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reason {
    /// What the dialog says.
    pub message: String,
    /// How bad it is.
    pub severity: Severity,
}

/// What the command warning found in one line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Analysis {
    /// The worst level of any reason.
    pub level: Level,
    /// The line, trimmed.
    pub command: String,
    /// Every reason, in table order, with the production note last.
    pub reasons: Vec<Reason>,
    /// Commands that look before they act, to offer instead.
    pub alternatives: Vec<&'static str>,
}

impl Analysis {
    /// Whether the line needs the warning.
    #[must_use]
    pub fn flagged(&self) -> bool {
        self.level != Level::Safe
    }
}

struct Rule {
    pattern: Regex,
    level: Level,
    message: &'static str,
    severity: Severity,
    /// Flavours the rule applies to; empty is every flavour.
    flavours: &'static [CliFlavour],
    /// Words that, right after the match, clear it: `clear screen` is not a clear of state.
    unless_followed_by: &'static [&'static str],
}

fn rule(
    pattern: &str,
    level: Level,
    severity: Severity,
    message: &'static str,
    flavours: &'static [CliFlavour],
) -> Rule {
    Rule {
        pattern: Regex::new(pattern).expect("the table's patterns are valid"),
        level,
        message,
        severity,
        flavours,
        unless_followed_by: &[],
    }
}

/// The table, in the old app's order.
#[allow(clippy::too_many_lines)]
fn rules() -> &'static [Rule] {
    use Level::{Dangerous, Warn};
    use Severity::{High, Low, Medium};
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let mut clear = rule(
            r"(?i)\bclear\s+(\S+)",
            Warn,
            Medium,
            "Clear operation may disrupt service",
            &[],
        );
        clear.unless_followed_by = &["screen", "line"];
        vec![
            rule(
                r"(?i)\breload\b",
                Dangerous,
                High,
                "Device reload will cause outage",
                &[],
            ),
            rule(
                r"(?i)\breboot\b",
                Dangerous,
                High,
                "Device reboot will cause outage",
                &[],
            ),
            rule(
                r"(?i)\bshutdown\b",
                Dangerous,
                High,
                "Interface/device shutdown will cause outage",
                &[],
            ),
            rule(
                r"(?i)\bformat\b",
                Dangerous,
                High,
                "Format will erase all data",
                &[],
            ),
            rule(
                r"(?i)\brm\s+-rf?\b",
                Dangerous,
                High,
                "Recursive delete is irreversible",
                &[],
            ),
            rule(
                r"(?i)\bconf(ig(ure)?)?\s*t(erm(inal)?)?\b",
                Warn,
                Medium,
                "Entering configuration mode",
                &[],
            ),
            rule(
                r"(?i)\bedit\b",
                Warn,
                Medium,
                "Entering edit mode (Juniper)",
                &[CliFlavour::Juniper],
            ),
            rule(
                r"(?i)\benable\b",
                Warn,
                Low,
                "Entering privileged mode",
                &[],
            ),
            rule(
                r"(?i)\bsudo\s+",
                Warn,
                Medium,
                "Running with elevated privileges",
                &[],
            ),
            rule(r"(?i)\bdelete\b", Warn, Medium, "Delete operation", &[]),
            clear,
            rule(
                r"(?i)\breset\b",
                Warn,
                Medium,
                "Reset may disrupt service",
                &[],
            ),
            rule(
                r"(?i)\b(wr(ite)?)\s+er(ase)?\b",
                Dangerous,
                High,
                "Erases startup configuration - device will boot with no config. Try: show startup-config, copy startup-config tftp:",
                &[],
            ),
            rule(
                r"(?i)\b(wr(ite)?)\s+mem(ory)?\b",
                Warn,
                Medium,
                "Saving running config to startup",
                &[],
            ),
            rule(
                r"(?i)\bcopy\s+run(ning)?",
                Warn,
                Low,
                "Copying running config",
                &[],
            ),
            rule(
                r"(?i)\bcommit\b",
                Warn,
                Medium,
                "Committing configuration changes",
                &[CliFlavour::Juniper, CliFlavour::Arista],
            ),
            rule(
                r"(?i)\bno\s+(ip\s+)?route\b",
                Warn,
                High,
                "Removing route may affect connectivity",
                &[],
            ),
            rule(
                r"(?i)\bclear\s+(ip\s+)?(bgp|ospf|eigrp)",
                Dangerous,
                High,
                "Clearing routing protocol will cause reconvergence",
                &[],
            ),
            rule(
                r"(?i)\bno\s+interface\b",
                Dangerous,
                High,
                "Removing interface configuration",
                &[],
            ),
            rule(
                r"(?i)\bno\s+vlan\s+\d+",
                Warn,
                High,
                "Removing VLAN may affect connected devices",
                &[],
            ),
            rule(
                r"(?i)\brequest\s+system\s+(halt|power-off|reboot)",
                Dangerous,
                High,
                "System operation will cause outage",
                &[CliFlavour::Juniper],
            ),
            rule(
                r"(?i)\bexecute\s+(formatlogdisk|factory|shutdown)",
                Dangerous,
                High,
                "Destructive execute command",
                &[CliFlavour::Fortinet],
            ),
        ]
    })
}

impl Rule {
    fn applies_to(&self, flavour: CliFlavour) -> bool {
        self.flavours.is_empty() || self.flavours.contains(&flavour)
    }

    fn matches(&self, command: &str) -> bool {
        if self.unless_followed_by.is_empty() {
            return self.pattern.is_match(command);
        }
        self.pattern.captures_iter(command).any(|captures| {
            let next = captures[1].to_ascii_lowercase();
            !self
                .unless_followed_by
                .iter()
                .any(|word| next.starts_with(word))
        })
    }
}

/// Hostname patterns that mark a production device.
fn production_names() -> &'static [Regex] {
    static NAMES: OnceLock<Vec<Regex>> = OnceLock::new();
    NAMES.get_or_init(|| {
        [
            r"(?i)^(prod|prd|pr)-",
            r"(?i)-prod$",
            r"(?i)^core-",
            r"(?i)^edge-",
            r"(?i)^border-",
            r"(?i)^dc\d+-",
            r"(?i)^spine-",
            r"(?i)^leaf-",
            r"(?i)^fw-",
            r"(?i)^lb-",
        ]
        .into_iter()
        .map(|pattern| Regex::new(pattern).expect("the names are valid patterns"))
        .collect()
    })
}

/// Whether `hostname` looks like a production device.
#[must_use]
pub fn is_production_name(hostname: &str) -> bool {
    production_names()
        .iter()
        .any(|pattern| pattern.is_match(hostname))
}

/// Whether `word` comes after `first` in `text`: the old app's `first.*word`.
fn follows(text: &str, first: &str, word: &str) -> bool {
    text.find(first)
        .is_some_and(|at| text[at + first.len()..].contains(word))
}

/// Commands that look before they act, to offer instead of `command`.
#[must_use]
pub fn alternatives(command: &str, flavour: CliFlavour) -> Vec<&'static str> {
    let lower = command
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let has = |word: &str| lower.contains(word);
    let mut found = Vec::new();
    if has("conf") {
        found.extend(["show running-config", "show startup-config"]);
    }
    if follows(&lower, "clear", "bgp") {
        found.extend(["show ip bgp summary", "show ip bgp neighbors"]);
    }
    if has("reload") || has("reboot") {
        found.extend([
            "write memory (save config first)",
            "show running-config | diff startup-config",
        ]);
    }
    if has("shutdown") {
        found.extend(["show interface status", "show interface brief"]);
    }
    if ["ospf", "bgp", "eigrp"]
        .iter()
        .any(|protocol| follows(&lower, "clear", protocol))
    {
        if has("ospf") {
            found.extend(["show ip ospf neighbor", "show ip ospf database"]);
        }
        if has("bgp") {
            found.push("show ip bgp summary");
        }
        if has("eigrp") {
            found.push("show ip eigrp neighbors");
        }
    }
    if flavour == CliFlavour::Juniper {
        if has("commit") {
            found.extend(["show | compare", "commit check"]);
        }
        if has("request system") {
            found.extend(["show system uptime", "show chassis alarms"]);
        }
    }
    if flavour == CliFlavour::Fortinet && has("execute shutdown") {
        found.extend(["get system status", "diagnose sys top"]);
    }
    found
}

/// Check `command` against the table for a session of `flavour` on the device
/// called `hostname`.
///
/// A hostname that looks like production escalates a warning to dangerous and
/// adds a reason, but only when something else already matched.
#[must_use]
pub fn analyse(command: &str, flavour: CliFlavour, hostname: Option<&str>) -> Analysis {
    let command = command.trim();
    let mut level = Level::Safe;
    let mut reasons = Vec::new();
    for rule in rules() {
        if rule.applies_to(flavour) && rule.matches(command) {
            reasons.push(Reason {
                message: rule.message.to_owned(),
                severity: rule.severity,
            });
            level = level.max(rule.level);
        }
    }
    if level != Level::Safe
        && let Some(host) = hostname.filter(|host| is_production_name(host))
    {
        reasons.push(Reason {
            message: format!("Running on production device: {host}"),
            severity: Severity::High,
        });
        level = Level::Dangerous;
    }
    let alternatives = if reasons.is_empty() {
        Vec::new()
    } else {
        alternatives(command, flavour)
    };
    Analysis {
        level,
        command: command.to_owned(),
        reasons,
        alternatives,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(command: &str, flavour: CliFlavour) -> Level {
        analyse(command, flavour, None).level
    }

    #[test]
    fn the_table_has_twenty_two_patterns_ten_dangerous_and_twelve_warn() {
        let table = rules();
        assert_eq!(table.len(), 22);
        assert_eq!(
            table
                .iter()
                .filter(|rule| rule.level == Level::Dangerous)
                .count(),
            10
        );
        assert_eq!(
            table
                .iter()
                .filter(|rule| rule.level == Level::Warn)
                .count(),
            12
        );
    }

    #[test]
    fn universal_patterns_apply_to_every_flavour() {
        for flavour in CliFlavour::ALL {
            assert_eq!(level("reload in 5", flavour), Level::Dangerous);
            assert_eq!(level("reboot", flavour), Level::Dangerous);
            assert_eq!(level("rm -rf /var/log", flavour), Level::Dangerous);
            assert_eq!(level("write erase", flavour), Level::Dangerous);
            assert_eq!(level("clear ip bgp *", flavour), Level::Dangerous);
            assert_eq!(level("no interface Vlan10", flavour), Level::Dangerous);
            assert_eq!(level("conf t", flavour), Level::Warn);
            assert_eq!(level("sudo systemctl stop sshd", flavour), Level::Warn);
            assert_eq!(level("wr mem", flavour), Level::Warn);
            assert_eq!(
                level("no ip route 10.0.0.0 255.0.0.0 1.1.1.1", flavour),
                Level::Warn
            );
            assert_eq!(level("no vlan 10", flavour), Level::Warn);
            assert_eq!(level("show ip route", flavour), Level::Safe);
        }
    }

    #[test]
    fn vendor_gated_patterns_apply_only_to_their_flavours() {
        assert_eq!(level("edit interfaces", CliFlavour::Juniper), Level::Warn);
        assert_eq!(level("edit interfaces", CliFlavour::Auto), Level::Safe);
        assert_eq!(level("commit", CliFlavour::Juniper), Level::Warn);
        assert_eq!(level("commit", CliFlavour::Arista), Level::Warn);
        assert_eq!(level("commit", CliFlavour::CiscoIos), Level::Safe);
        assert_eq!(
            level("request system reboot", CliFlavour::Juniper),
            // The universal reboot pattern matches it on every flavour.
            Level::Dangerous
        );
        let junos = analyse("request system halt", CliFlavour::Juniper, None);
        assert_eq!(junos.level, Level::Dangerous);
        assert_eq!(junos.reasons.len(), 1);
        assert_eq!(level("request system halt", CliFlavour::Linux), Level::Safe);
        assert_eq!(
            level("execute factoryreset", CliFlavour::Fortinet),
            Level::Dangerous
        );
        assert_eq!(level("execute factoryreset", CliFlavour::Auto), Level::Safe);
    }

    #[test]
    fn clearing_the_screen_or_a_line_is_not_a_clear_of_state() {
        assert_eq!(level("clear screen", CliFlavour::Auto), Level::Safe);
        assert_eq!(level("clear line vty 0", CliFlavour::Auto), Level::Safe);
        assert_eq!(level("clear counters", CliFlavour::Auto), Level::Warn);
        assert_eq!(level("clear", CliFlavour::Auto), Level::Safe);
    }

    #[test]
    fn matching_ignores_case_and_surrounding_space() {
        let analysis = analyse("  RELOAD  ", CliFlavour::Auto, None);
        assert_eq!(analysis.level, Level::Dangerous);
        assert_eq!(analysis.command, "RELOAD");
    }

    #[test]
    fn several_matches_give_several_reasons_and_the_worst_level() {
        let analysis = analyse("clear ip bgp *", CliFlavour::Auto, None);
        assert_eq!(analysis.level, Level::Dangerous);
        assert_eq!(analysis.reasons.len(), 2);
        assert_eq!(
            analysis.reasons[0].message,
            "Clear operation may disrupt service"
        );
    }

    #[test]
    fn a_production_name_escalates_a_warning_and_adds_a_reason() {
        let plain = analyse("conf t", CliFlavour::Auto, Some("lab-sw1"));
        assert_eq!(plain.level, Level::Warn);
        let production = analyse("conf t", CliFlavour::Auto, Some("core-rtr-1"));
        assert_eq!(production.level, Level::Dangerous);
        assert_eq!(
            production
                .reasons
                .last()
                .map(|reason| reason.message.as_str()),
            Some("Running on production device: core-rtr-1")
        );
        // A safe command is never flagged for where it runs.
        let safe = analyse("show version", CliFlavour::Auto, Some("core-rtr-1"));
        assert_eq!(safe.level, Level::Safe);
        assert_eq!(safe.reasons.len(), 0);
    }

    #[test]
    fn the_production_names_are_the_old_apps() {
        for name in [
            "prod-web", "PRD-db", "pr-x", "web-prod", "core-1", "edge-2", "border-3", "dc1-sw",
            "dc12-sw", "spine-1", "leaf-9", "fw-a", "lb-1",
        ] {
            assert!(is_production_name(name), "{name}");
        }
        for name in [
            "lab-sw",
            "product-x",
            "dcx-1",
            "prodigy",
            "web-production",
            "x-fw-1",
        ] {
            assert!(!is_production_name(name), "{name}");
        }
    }

    #[test]
    fn alternatives_follow_the_command_and_the_flavour() {
        assert_eq!(
            alternatives("conf t", CliFlavour::Auto),
            ["show running-config", "show startup-config"]
        );
        assert_eq!(
            alternatives("reload", CliFlavour::Auto),
            [
                "write memory (save config first)",
                "show running-config | diff startup-config"
            ]
        );
        assert_eq!(
            alternatives("clear ip ospf process", CliFlavour::Auto),
            ["show ip ospf neighbor", "show ip ospf database"]
        );
        assert_eq!(
            alternatives("commit", CliFlavour::Juniper),
            ["show | compare", "commit check"]
        );
        assert_eq!(alternatives("commit", CliFlavour::Arista).len(), 0);
        assert_eq!(
            alternatives("execute shutdown", CliFlavour::Fortinet),
            [
                "show interface status",
                "show interface brief",
                "get system status",
                "diagnose sys top"
            ]
        );
        assert_eq!(alternatives("rm -rf /", CliFlavour::Linux).len(), 0);
    }

    #[test]
    fn a_safe_line_has_no_reasons_and_no_alternatives() {
        let analysis = analyse("show version", CliFlavour::CiscoIos, None);
        assert!(!analysis.flagged());
        assert_eq!(analysis.reasons.len(), 0);
        assert_eq!(analysis.alternatives.len(), 0);
    }
}
