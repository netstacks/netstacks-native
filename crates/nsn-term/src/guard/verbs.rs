//! The verb table: a deterministic `(line, context)` to intent mapping.
//!
//! There is no inference. The IOS-XE table is ordered `(context kind, pattern)`
//! pairs, each with its object source and any redaction group declared beside
//! it. Anything that matches nothing, or arrives while the context is unknown,
//! is [`Verb::Unclassified`], a first-class verdict that lets Guard ship at
//! partial coverage and still be sound. Ported from the old app's
//! `agent/src/guard/verbs.rs`.

use std::sync::OnceLock;

use regex::{Captures, Regex};

use super::context::{ContextKind, ContextStack, collapse_ws};
use super::object::{ObjectRef, parse_vlan_list};

/// What a line does, in the vocabulary of the predicates.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Verb {
    /// `shutdown` on an interface.
    InterfaceAdminDown,
    /// `no shutdown` on an interface.
    InterfaceAdminUp,
    /// Remove a VLAN from a trunk.
    VlanRemoveFromTrunk,
    /// `no interface vlan N`.
    SviDelete,
    /// Delete an access list.
    AclDelete,
    /// `reload`.
    SystemReload,
    /// Set a local user's secret.
    UserSetSecret,
    /// Set an SNMP community.
    SnmpSetCommunity,
    /// Nothing in the table matches.
    Unclassified,
}

impl Verb {
    /// The verb's name in a trace.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::InterfaceAdminDown => "interface.admin_down",
            Self::InterfaceAdminUp => "interface.admin_up",
            Self::VlanRemoveFromTrunk => "vlan.remove_from_trunk",
            Self::SviDelete => "svi.delete",
            Self::AclDelete => "acl.delete",
            Self::SystemReload => "system.reload",
            Self::UserSetSecret => "user.set_secret",
            Self::SnmpSetCommunity => "snmp.set_community",
            Self::Unclassified => "unclassified",
        }
    }
}

/// The parsed form of one line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Intent {
    /// What the line does.
    pub verb: Verb,
    /// The objects it acts on. May be empty (unclassified, or the object could
    /// not be resolved) or hold several (a VLAN removed from a trunk names both).
    pub objects: Vec<ObjectRef>,
    /// The line with any secret replaced by [`REDACTED`].
    pub raw: String,
}

/// Where a rule's objects come from.
enum ObjectSource {
    None,
    /// The interface or interfaces of the top frame.
    Frame,
    /// The frame's interfaces plus each VLAN in the captured list.
    FrameAndVlanList(usize),
    /// An SVI whose VLAN id is the captured group.
    Svi(usize),
    /// An ACL whose name is the captured group.
    Acl(usize),
}

struct VerbRule {
    context: ContextKind,
    pattern: Regex,
    verb: Verb,
    objects: ObjectSource,
    /// The capture group to replace with [`REDACTED`] before the line is kept.
    redact_group: Option<usize>,
}

fn rule(
    context: ContextKind,
    pattern: &str,
    verb: Verb,
    objects: ObjectSource,
    redact_group: Option<usize>,
) -> VerbRule {
    VerbRule {
        context,
        pattern: Regex::new(pattern).expect("the verb table's patterns are valid"),
        verb,
        objects,
        redact_group,
    }
}

/// The IOS-XE table.
fn rules() -> &'static [VerbRule] {
    use ContextKind::{Config, Exec, Interface};
    use ObjectSource as Source;
    static RULES: OnceLock<Vec<VerbRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        vec![
            rule(
                Interface,
                r"(?i)^sh(?:u(?:t(?:d(?:o(?:w(?:n)?)?)?)?)?)?$",
                Verb::InterfaceAdminDown,
                Source::Frame,
                None,
            ),
            rule(
                Interface,
                r"(?i)^no\s+sh(?:u(?:t(?:d(?:o(?:w(?:n)?)?)?)?)?)?$",
                Verb::InterfaceAdminUp,
                Source::Frame,
                None,
            ),
            rule(
                Interface,
                r"(?i)^switchport\s+trunk\s+allowed\s+vlan\s+remove\s+(\S+)$",
                Verb::VlanRemoveFromTrunk,
                Source::FrameAndVlanList(1),
                None,
            ),
            rule(
                Interface,
                r"(?i)^no\s+switchport\s+trunk\s+allowed\s+vlan\s+add\s+(\S+)$",
                Verb::VlanRemoveFromTrunk,
                Source::FrameAndVlanList(1),
                None,
            ),
            rule(
                Config,
                r"(?i)^no\s+int(?:erface)?\s+vlan\s*(\d+)$",
                Verb::SviDelete,
                Source::Svi(1),
                None,
            ),
            rule(
                Config,
                r"(?i)^no\s+(?:ip\s+)?access-list\s+(?:(?:standard|extended)\s+)?(\S+)$",
                Verb::AclDelete,
                Source::Acl(1),
                None,
            ),
            rule(
                Config,
                r"(?i)^username\s+(\S+)(?:\s+privilege\s+\d+)?\s+(?:secret|password)(?:\s+\d)?\s+(\S+)$",
                Verb::UserSetSecret,
                Source::None,
                Some(2),
            ),
            rule(
                Config,
                r"(?i)^snmp-server\s+community\s+(\S+)",
                Verb::SnmpSetCommunity,
                Source::None,
                Some(1),
            ),
            rule(
                Exec,
                r"(?i)^reload(?:\s.*)?$",
                Verb::SystemReload,
                Source::None,
                None,
            ),
        ]
    })
}

/// What replaces a secret in a kept line.
pub const REDACTED: &str = "«redacted»";

/// Apply every redaction rule regardless of context, so a secret typed in an
/// unexpected place still never reaches a trace.
#[must_use]
pub fn redact(line: &str) -> String {
    for rule in rules() {
        let Some(group) = rule.redact_group else {
            continue;
        };
        if let Some(found) = rule
            .pattern
            .captures(line)
            .and_then(|captures| captures.get(group))
        {
            let mut redacted = line.to_owned();
            redacted.replace_range(found.range(), REDACTED);
            return redacted;
        }
    }
    line.to_owned()
}

/// Parse one line against the current context.
#[must_use]
pub fn parse(line: &str, stack: &ContextStack, device: &str) -> Intent {
    let normalized = collapse_ws(line);
    let raw = redact(&normalized);
    let unclassified = |raw: String| Intent {
        verb: Verb::Unclassified,
        objects: Vec::new(),
        raw,
    };

    let mut kind = stack.kind();
    if kind == ContextKind::Unknown || normalized.is_empty() {
        return unclassified(raw);
    }

    // `do <exec command>` from inside the config tree is evaluated as exec.
    let mut command = normalized.as_str();
    if kind != ContextKind::Exec
        && let Some(rest) = strip_prefix_ci(command, "do ")
    {
        command = rest.trim();
        kind = ContextKind::Exec;
    }

    for rule in rules().iter().filter(|rule| rule.context == kind) {
        if let Some(captures) = rule.pattern.captures(command) {
            return Intent {
                verb: rule.verb,
                objects: resolve_objects(&rule.objects, &captures, stack, device),
                raw,
            };
        }
    }
    unclassified(raw)
}

/// ASCII case-insensitive prefix strip. `str::get`, not slicing, so a line whose
/// first bytes are multi-byte characters can never split a char boundary.
fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        text.get(prefix.len()..)
    } else {
        None
    }
}

/// The interfaces the top frame is scoped to: one for `interface X`, every
/// member for `interface range ...`.
fn frame_objects(stack: &ContextStack, device: &str) -> Vec<ObjectRef> {
    let Some(top) = stack.top() else {
        return Vec::new();
    };
    if top.kind != ContextKind::Interface {
        return Vec::new();
    }
    match &top.arg {
        Some(arg) => ObjectRef::interface(device, arg).into_iter().collect(),
        None => top
            .members
            .iter()
            .filter_map(|member| ObjectRef::interface(device, member))
            .collect(),
    }
}

fn resolve_objects(
    source: &ObjectSource,
    captures: &Captures<'_>,
    stack: &ContextStack,
    device: &str,
) -> Vec<ObjectRef> {
    match source {
        ObjectSource::None => Vec::new(),
        ObjectSource::Frame => frame_objects(stack, device),
        ObjectSource::FrameAndVlanList(group) => {
            let mut objects = frame_objects(stack, device);
            objects.extend(parse_vlan_list(&captures[*group]).into_iter().map(|id| {
                ObjectRef::Vlan {
                    device: device.to_owned(),
                    id,
                }
            }));
            objects
        }
        ObjectSource::Svi(group) => captures[*group]
            .parse::<u16>()
            .ok()
            .map(|vlan| ObjectRef::Svi {
                device: device.to_owned(),
                vlan,
            })
            .into_iter()
            .collect(),
        ObjectSource::Acl(group) => vec![ObjectRef::Acl {
            device: device.to_owned(),
            name: captures[*group].to_owned(),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack_in_interface(name: &str) -> ContextStack {
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        stack.on_input_line(&format!("interface {name}"));
        stack
    }

    fn names(intent: &Intent) -> Vec<String> {
        intent.objects.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn shut_resolves_its_object_from_the_frame() {
        let stack = stack_in_interface("gi1/0/24");
        for line in ["shut", "shutdown", "sh", "  SHUT  "] {
            let intent = parse(line, &stack, "sw1");
            assert_eq!(intent.verb, Verb::InterfaceAdminDown, "{line}");
            assert_eq!(names(&intent), ["iface:sw1:GigabitEthernet1/0/24"]);
        }
        assert_eq!(parse("no shut", &stack, "sw1").verb, Verb::InterfaceAdminUp);
    }

    #[test]
    fn shutdown_outside_an_interface_is_unclassified() {
        let mut stack = ContextStack::new();
        // `show run | i shutdown` at exec must never parse as admin down.
        assert_eq!(
            parse("show run | i shutdown", &stack, "sw1").verb,
            Verb::Unclassified
        );
        stack.on_input_line("conf t");
        assert_eq!(parse("shutdown", &stack, "sw1").verb, Verb::Unclassified);
    }

    #[test]
    fn an_unknown_context_is_unclassified() {
        let mut stack = stack_in_interface("gi1/0/24");
        stack.on_prompt("sw1(config-if)#");
        stack.on_prompt("sw1(config-vlan)#");
        assert_eq!(stack.kind(), ContextKind::Unknown);
        assert_eq!(parse("shut", &stack, "sw1").verb, Verb::Unclassified);
    }

    #[test]
    fn trunk_vlan_removal_names_the_interface_and_the_vlans() {
        let stack = stack_in_interface("Gi1/0/24");
        let intent = parse(
            "switchport trunk allowed vlan remove 10,20-21",
            &stack,
            "sw1",
        );
        assert_eq!(intent.verb, Verb::VlanRemoveFromTrunk);
        assert_eq!(
            names(&intent),
            [
                "iface:sw1:GigabitEthernet1/0/24",
                "vlan:sw1:10",
                "vlan:sw1:20",
                "vlan:sw1:21"
            ]
        );
    }

    #[test]
    fn svi_and_acl_delete_from_config() {
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        let intent = parse("no interface Vlan10", &stack, "sw1");
        assert_eq!(intent.verb, Verb::SviDelete);
        assert_eq!(names(&intent), ["svi:sw1:Vlan10"]);
        let intent = parse("no ip access-list standard MGMT", &stack, "sw1");
        assert_eq!(intent.verb, Verb::AclDelete);
        assert_eq!(names(&intent), ["acl:sw1:MGMT"]);
        assert_eq!(
            names(&parse("no access-list 10", &stack, "sw1")),
            ["acl:sw1:10"]
        );
    }

    #[test]
    fn reload_at_exec_and_through_do() {
        let mut stack = ContextStack::new();
        assert_eq!(parse("reload in 5", &stack, "sw1").verb, Verb::SystemReload);
        stack.on_input_line("conf t");
        assert_eq!(parse("do reload", &stack, "sw1").verb, Verb::SystemReload);
        assert_eq!(parse("reload", &stack, "sw1").verb, Verb::Unclassified);
    }

    #[test]
    fn secrets_are_redacted_in_the_kept_line() {
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        let intent = parse(
            "username admin privilege 15 secret 0 Hunter2!",
            &stack,
            "sw1",
        );
        assert_eq!(intent.verb, Verb::UserSetSecret);
        assert_eq!(
            intent.raw,
            "username admin privilege 15 secret 0 «redacted»"
        );
        let intent = parse("snmp-server community s3cr3t RO", &stack, "sw1");
        assert_eq!(intent.raw, "snmp-server community «redacted» RO");
        // Redaction holds even when the context is unknown.
        let mut unknown = ContextStack::new();
        unknown.on_prompt("sw1(config-if)#");
        assert_eq!(unknown.kind(), ContextKind::Unknown);
        let intent = parse("username bob secret 5 $1$abc", &unknown, "sw1");
        assert_eq!(intent.verb, Verb::Unclassified);
        assert!(!intent.raw.contains("$1$abc"));
    }

    #[test]
    fn an_interface_range_yields_every_member() {
        let stack = stack_in_interface("range gi1/0/1-4, gi1/0/24");
        let intent = parse("shut", &stack, "sw1");
        assert_eq!(intent.verb, Verb::InterfaceAdminDown);
        assert_eq!(
            names(&intent),
            [
                "iface:sw1:GigabitEthernet1/0/1",
                "iface:sw1:GigabitEthernet1/0/2",
                "iface:sw1:GigabitEthernet1/0/3",
                "iface:sw1:GigabitEthernet1/0/4",
                "iface:sw1:GigabitEthernet1/0/24",
            ]
        );
        // A range that cannot be parsed still classifies, with no objects.
        let stack = stack_in_interface("range foo");
        assert_eq!(parse("shut", &stack, "sw1").objects.len(), 0);
    }

    #[test]
    fn a_line_starting_with_a_multi_byte_character_does_not_panic() {
        let stack = stack_in_interface("gi1/0/24");
        for line in ["ñó", "ñó shut", "ñ", "描述 uplink", "dó shut"] {
            assert_eq!(
                parse(line, &stack, "sw1").verb,
                Verb::Unclassified,
                "{line}"
            );
        }
        assert_eq!(strip_prefix_ci("ñó", "do "), None);
        assert_eq!(strip_prefix_ci("Do  reload", "do "), Some(" reload"));
        assert_eq!(strip_prefix_ci("d", "do "), None);
    }
}
