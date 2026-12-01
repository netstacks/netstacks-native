//! Facts about the session's own path, read from output the user already ran.
//!
//! Guard never logs in a second time to ask the device anything (the old
//! app's probe login is not ported). When the user runs `show users`,
//! `show ip route <their address>`, `show interfaces trunk`,
//! `show spanning-tree vlan N` or `show run | section line vty`, the output
//! passes through here and is remembered for [`FACT_LIFETIME`]. Anything not
//! learnt that way is unknown, and unknown facts pass for a person.
//!
//! The extractors are ported from the old app's `agent/src/guard/path.rs` and
//! its fixtures (`agent/src/guard/fixtures/ios_xe/*`, copied unchanged next to
//! this file).

use std::collections::HashSet;
use std::hash::BuildHasher;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;

use super::object::{ObjectRef, normalize_interface, parse_vlan_list};
use super::{FactValue, Known, SessionFacts};

/// How long a learnt fact is believed.
pub const FACT_LIFETIME: Duration = Duration::from_secs(600);

/// The most output kept for one command, so a runaway listing is bounded.
pub const MAX_CAPTURE: usize = 256 * 1024;

struct Patterns {
    via: Regex,
    denied: Regex,
    not_in_table: Regex,
    trunk_active_header: Regex,
    access_class: Regex,
    stp_header: Regex,
    stp_altn: Regex,
    show_users: Regex,
    show_route: Regex,
    show_trunk: Regex,
    show_stp: Regex,
    show_vty: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let regex = |pattern: &str| Regex::new(pattern).expect("the fact patterns are valid");
        Patterns {
            // `show ip route`: `via Vlan10`; `show ip cef`: `nexthop 10.0.0.1 Vlan10`
            // or `attached to Vlan10`. A quoted source (`via "static"`) never
            // matches because the name must start with a letter.
            via: regex(r"(?:via|attached to|nexthop \S+) ([A-Za-z][A-Za-z-]*\d[\d/.:]*)"),
            denied: regex(r"(?i)Command authorization failed|Invalid input"),
            not_in_table: regex(r"(?i)% (?:network|subnet) not in table"),
            trunk_active_header: regex(r"(?im)^Port\s+Vlans allowed and active"),
            access_class: regex(r"(?m)^\s*access-class (\S+) in"),
            stp_header: regex(r"(?m)^Interface\s+Role\s+Sts"),
            stp_altn: regex(r"(?m)^\S+\s+Altn\s"),
            show_users: regex(r"(?i)^(?:sh|show)\s+users?$"),
            show_route: regex(
                r"(?i)^(?:sh|show)\s+ip\s+(?:route|cef)\s+(\d{1,3}(?:\.\d{1,3}){3})$",
            ),
            show_trunk: regex(r"(?i)^(?:sh|show)\s+int(?:erfaces?)?\s+trunk$"),
            show_stp: regex(r"(?i)^(?:sh|show)\s+spanning-tree\s+vlan\s+(\d{1,4})$"),
            show_vty: regex(
                r"(?i)^(?:sh|show)\s+run(?:ning-config)?\s*\|\s*(?:section|sec)\s+line\s+vty$",
            ),
        }
    })
}

/// Whether the device refused to run the command at all: an error marker
/// (`% ...`), a TACACS denial or a parser rejection. Output like this must
/// never be read as "nothing configured".
#[must_use]
pub fn command_denied(output: &str) -> bool {
    output.trim_start().starts_with('%') || patterns().denied.is_match(output)
}

/// The outgoing interface for an address, from `show ip cef <ip>` or
/// `show ip route <ip>`. Unknown when the lookup was refused, the prefix is not
/// in the table, the route recurses through a next hop with no interface, or
/// ECMP spreads it over more than one interface.
#[must_use]
pub fn extract_route_interface(output: &str) -> Known<String> {
    let patterns = patterns();
    if command_denied(output) || patterns.not_in_table.is_match(output) {
        return Known::Unknown;
    }
    let names: HashSet<String> = patterns
        .via
        .captures_iter(output)
        .filter_map(|captures| normalize_interface(&captures[1]))
        .collect();
    if names.len() == 1 {
        names
            .into_iter()
            .next()
            .map_or(Known::Unknown, Known::Known)
    } else {
        Known::Unknown
    }
}

/// The trunk ports on which `vlan` is allowed and active, from
/// `show interfaces trunk`. Unknown if the command was refused or the section is
/// missing; known and empty if no trunk carries the VLAN.
#[must_use]
pub fn extract_trunks_carrying_vlan(output: &str, vlan: u16) -> Known<Vec<String>> {
    if command_denied(output) {
        return Known::Unknown;
    }
    let Some(header) = patterns().trunk_active_header.find(output) else {
        return Known::Unknown;
    };
    // (port, vlan list). Long lists wrap onto indented continuation rows, which
    // belong to the port above them.
    let mut rows: Vec<(&str, String)> = Vec::new();
    for line in output[header.end()..].lines().skip(1) {
        let line = line.trim_end();
        if line.trim().is_empty() {
            break;
        }
        if line.starts_with(char::is_whitespace) {
            if let Some((_, list)) = rows.last_mut() {
                if !list.ends_with(',') {
                    list.push(',');
                }
                list.push_str(line.trim());
            }
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(port), Some(list)) = (parts.next(), parts.next()) else {
            continue;
        };
        rows.push((port, list.to_owned()));
    }
    Known::Known(
        rows.iter()
            .filter(|(_, list)| parse_vlan_list(list).contains(&vlan))
            .filter_map(|(port, _)| normalize_interface(port))
            .collect(),
    )
}

/// The ACLs applied inbound on vty lines. Absence is a real answer (no ACL); a
/// refused command is not.
#[must_use]
pub fn extract_vty_acls(output: &str) -> Known<Vec<String>> {
    if command_denied(output) {
        return Known::Unknown;
    }
    let mut seen = HashSet::new();
    Known::Known(
        patterns()
            .access_class
            .captures_iter(output)
            .map(|captures| captures[1].to_owned())
            .filter(|name| seen.insert(name.clone()))
            .collect(),
    )
}

/// Whether the VLAN has a port in spanning-tree role `Altn`, from
/// `show spanning-tree vlan N`. Unknown when there is no port table.
#[must_use]
pub fn extract_stp_has_alternate(output: &str) -> Known<bool> {
    let patterns = patterns();
    if command_denied(output) || !patterns.stp_header.is_match(output) {
        return Known::Unknown;
    }
    Known::Known(patterns.stp_altn.is_match(output))
}

/// The source address of this login, from `show users`: the row IOS marks with
/// `*`, last column. Unknown if there is no such row or it is not an address.
#[must_use]
pub fn extract_source_ip(output: &str) -> Known<String> {
    if command_denied(output) {
        return Known::Unknown;
    }
    for line in output.lines() {
        if let Some(rest) = line.trim_start().strip_prefix('*')
            && let Some(last) = rest.split_whitespace().last()
            && last.parse::<std::net::IpAddr>().is_ok()
        {
            return Known::Known(last.to_owned());
        }
    }
    Known::Unknown
}

/// The VLAN the session ingresses on, if it came in over an SVI.
#[must_use]
pub fn ingress_vlan<S: BuildHasher>(path: &HashSet<ObjectRef, S>) -> Option<u16> {
    path.iter().find_map(|object| match object {
        ObjectRef::Svi { vlan, .. } => Some(*vlan),
        _ => None,
    })
}

/// Whether the interface the session came in on is a routed port or an SVI,
/// and what carries it. A partial set would silently pass commands that sever
/// the session, so any unknown link in the chain makes the whole set unknown.
/// The vty ACLs join the set when they are known; no predicate uses them yet,
/// so not knowing them does not make the rest unknown.
fn build_path_set(
    device: &str,
    ingress: &str,
    trunks: &Known<String>,
    vty: &Known<Vec<String>>,
) -> Known<HashSet<ObjectRef>> {
    let Some(ingress) = ObjectRef::interface(device, ingress) else {
        return Known::Unknown;
    };
    let mut set = HashSet::new();
    if let ObjectRef::Svi { vlan, .. } = &ingress {
        let vlan = *vlan;
        set.insert(ingress.clone());
        set.insert(ObjectRef::Vlan {
            device: device.to_owned(),
            id: vlan,
        });
        let Known::Known(output) = trunks else {
            return Known::Unknown;
        };
        match extract_trunks_carrying_vlan(output, vlan) {
            Known::Known(ports) => {
                for port in ports {
                    if let Some(object) = ObjectRef::interface(device, &port) {
                        set.insert(object);
                    }
                }
            }
            Known::Unknown => return Known::Unknown,
        }
    } else {
        set.insert(ingress);
    }
    if let Known::Known(names) = vty {
        for name in names {
            set.insert(ObjectRef::Acl {
                device: device.to_owned(),
                name: name.clone(),
            });
        }
    }
    Known::Known(set)
}

/// One learnt fact: what the device printed and when.
#[derive(Clone, Debug)]
struct Learnt<T> {
    value: T,
    source: String,
    at: Duration,
}

impl<T> Learnt<T> {
    fn fresh(&self, now: Duration) -> bool {
        now.saturating_sub(self.at) <= FACT_LIFETIME
    }
}

/// A fact the session has not shown.
fn not_learnt<T>() -> FactValue<T> {
    FactValue {
        value: Known::Unknown,
        source: "not learnt from this session's output".to_owned(),
        age_secs: 0,
    }
}

fn learn_as<T>(value: T, command: &str, at: Duration) -> Learnt<T> {
    Learnt {
        value,
        source: command.to_owned(),
        at,
    }
}

/// What the session has shown of its own path, and when.
#[derive(Clone, Debug, Default)]
pub struct FactStore {
    source_ip: Option<Learnt<Known<String>>>,
    /// The last route lookup for each address.
    routes: Vec<(String, Learnt<Known<String>>)>,
    trunks: Option<Learnt<String>>,
    vty: Option<Learnt<Known<Vec<String>>>>,
    stp: Vec<(u16, Learnt<Known<bool>>)>,
}

/// How many route and spanning-tree lookups are remembered.
const MAX_LOOKUPS: usize = 8;

fn remember<K: PartialEq, V>(list: &mut Vec<(K, V)>, key: K, value: V) {
    list.retain(|(existing, _)| *existing != key);
    list.push((key, value));
    if list.len() > MAX_LOOKUPS {
        list.remove(0);
    }
}

impl FactStore {
    /// Forget what was learnt about the path: a configuration write may have changed it.
    /// The session's own address cannot change that way and is kept.
    pub fn forget_path(&mut self) {
        self.routes.clear();
        self.trunks = None;
        self.vty = None;
        self.stp.clear();
    }

    /// Whether `command` is one whose output teaches a fact.
    #[must_use]
    pub fn teaches(command: &str) -> bool {
        let command = normalize(command);
        let patterns = patterns();
        patterns.show_users.is_match(&command)
            || patterns.show_route.is_match(&command)
            || patterns.show_trunk.is_match(&command)
            || patterns.show_stp.is_match(&command)
            || patterns.show_vty.is_match(&command)
    }

    /// Learn from the output of a command the user ran, `at` this long into the session.
    pub fn learn(&mut self, command: &str, output: &str, at: Duration) {
        let command = normalize(command);
        let patterns = patterns();
        if patterns.show_users.is_match(&command) {
            self.source_ip = Some(learn_as(extract_source_ip(output), &command, at));
        } else if let Some(captures) = patterns.show_route.captures(&command) {
            remember(
                &mut self.routes,
                captures[1].to_owned(),
                learn_as(extract_route_interface(output), &command, at),
            );
        } else if patterns.show_trunk.is_match(&command) {
            self.trunks = Some(learn_as(output.to_owned(), &command, at));
        } else if let Some(captures) = patterns.show_stp.captures(&command) {
            if let Ok(vlan) = captures[1].parse::<u16>() {
                remember(
                    &mut self.stp,
                    vlan,
                    learn_as(extract_stp_has_alternate(output), &command, at),
                );
            }
        } else if patterns.show_vty.is_match(&command) {
            self.vty = Some(learn_as(extract_vty_acls(output), &command, at));
        }
    }

    /// The facts the predicate can consult at `now`, for the device `device`.
    #[must_use]
    pub fn facts(&self, device: &str, now: Duration) -> SessionFacts {
        let age = |at: Duration| now.saturating_sub(at).as_secs();
        let path_objects = self
            .path(device, now)
            .map_or_else(not_learnt, |(value, source, at)| FactValue {
                value,
                source,
                age_secs: age(at),
            });
        let stp = match &path_objects.value {
            Known::Known(path) => ingress_vlan(path).and_then(|vlan| {
                self.stp
                    .iter()
                    .find(|(known, _)| *known == vlan)
                    .map(|(_, learnt)| learnt)
                    .filter(|learnt| learnt.fresh(now))
            }),
            Known::Unknown => None,
        };
        let stp_has_alternate = stp.map_or_else(not_learnt, |learnt| FactValue {
            value: learnt.value.clone(),
            source: learnt.source.clone(),
            age_secs: age(learnt.at),
        });
        SessionFacts {
            path_objects,
            stp_has_alternate,
        }
    }

    /// The path set, its source commands and the time of the oldest of them.
    fn path(
        &self,
        device: &str,
        now: Duration,
    ) -> Option<(Known<HashSet<ObjectRef>>, String, Duration)> {
        let source_ip = self.source_ip.as_ref().filter(|fact| fact.fresh(now))?;
        let Known::Known(address) = &source_ip.value else {
            return Some((Known::Unknown, source_ip.source.clone(), source_ip.at));
        };
        let (_, route) = self
            .routes
            .iter()
            .find(|(asked, learnt)| asked == address && learnt.fresh(now))?;
        let Known::Known(ingress) = &route.value else {
            return Some((Known::Unknown, route.source.clone(), route.at));
        };
        let trunks = self
            .trunks
            .as_ref()
            .filter(|fact| fact.fresh(now))
            .map_or(Known::Unknown, |fact| Known::Known(fact.value.clone()));
        let vty = self
            .vty
            .as_ref()
            .filter(|fact| fact.fresh(now))
            .map_or(Known::Unknown, |fact| fact.value.clone());
        let mut sources = vec![source_ip.source.clone(), route.source.clone()];
        let mut oldest = source_ip.at.min(route.at);
        if let Some(fact) = self.trunks.as_ref().filter(|fact| fact.fresh(now)) {
            sources.push(fact.source.clone());
            oldest = oldest.min(fact.at);
        }
        if let Some(fact) = self.vty.as_ref().filter(|fact| fact.fresh(now)) {
            sources.push(fact.source.clone());
            oldest = oldest.min(fact.at);
        }
        Some((
            build_path_set(device, ingress, &trunks, &vty),
            sources.join(" + "),
            oldest,
        ))
    }
}

/// A command as the fact patterns read it: white space collapsed.
fn normalize(command: &str) -> String {
    super::context::collapse_ws(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP_ROUTE_SVI: &str = include_str!("fixtures/ios_xe/ip_route_svi.txt");
    const IP_ROUTE_NEXTHOP: &str = include_str!("fixtures/ios_xe/ip_route_nexthop.txt");
    const IP_ROUTE_ROUTED: &str = include_str!("fixtures/ios_xe/ip_route_routed_port.txt");
    const IP_ROUTE_RESOLVED: &str = include_str!("fixtures/ios_xe/ip_route_nexthop_resolved.txt");
    const IP_ROUTE_ECMP: &str = include_str!("fixtures/ios_xe/ip_route_ecmp.txt");
    const IP_CEF_NEXTHOP: &str = include_str!("fixtures/ios_xe/ip_cef_nexthop.txt");
    const IP_CEF_ECMP: &str = include_str!("fixtures/ios_xe/ip_cef_ecmp.txt");
    const IP_CEF_ATTACHED: &str = include_str!("fixtures/ios_xe/ip_cef_attached.txt");
    const TRUNKS: &str = include_str!("fixtures/ios_xe/interfaces_trunk.txt");
    const TRUNKS_WRAPPED: &str = include_str!("fixtures/ios_xe/interfaces_trunk_wrapped.txt");
    const LINE_VTY: &str = include_str!("fixtures/ios_xe/run_line_vty.txt");
    const SHOW_USERS: &str = include_str!("fixtures/ios_xe/show_users.txt");
    const STP_NO_ALT: &str = include_str!("fixtures/ios_xe/spanning_tree_vlan10_no_alt.txt");
    const STP_ALT: &str = include_str!("fixtures/ios_xe/spanning_tree_vlan10_alt.txt");
    const DENIED: &str = "Command authorization failed.\n";
    const INVALID: &str = "% Invalid input detected at '^' marker.\n";

    fn known(value: &str) -> Known<String> {
        Known::Known(value.to_owned())
    }

    fn ports(names: &[&str]) -> Known<Vec<String>> {
        Known::Known(names.iter().map(|name| (*name).to_owned()).collect())
    }

    #[test]
    fn the_source_address_is_the_starred_row_of_show_users() {
        assert_eq!(extract_source_ip(SHOW_USERS), known("10.20.4.55"));
        assert_eq!(
            extract_source_ip("   1 vty 0     admin      idle   00:03:12 10.20.4.55\n"),
            Known::Unknown
        );
        assert_eq!(
            extract_source_ip("*  0 con 0     admin      idle   00:00:00 "),
            Known::Unknown
        );
    }

    #[test]
    fn the_route_names_one_interface_or_nothing() {
        assert_eq!(extract_route_interface(IP_ROUTE_SVI), known("Vlan10"));
        assert_eq!(
            extract_route_interface(IP_ROUTE_ROUTED),
            known("GigabitEthernet1/0/1")
        );
        assert_eq!(extract_route_interface(IP_ROUTE_NEXTHOP), Known::Unknown);
        assert_eq!(extract_route_interface(IP_ROUTE_RESOLVED), known("Vlan100"));
        assert_eq!(extract_route_interface(IP_ROUTE_ECMP), Known::Unknown);
        assert_eq!(
            extract_route_interface("% Network not in table"),
            Known::Unknown
        );
    }

    #[test]
    fn the_route_comes_from_cef_too() {
        assert_eq!(extract_route_interface(IP_CEF_NEXTHOP), known("Vlan100"));
        assert_eq!(extract_route_interface(IP_CEF_ATTACHED), known("Vlan10"));
        assert_eq!(extract_route_interface(IP_CEF_ECMP), Known::Unknown);
        assert_eq!(
            extract_route_interface("0.0.0.0/0\n  no route\n"),
            Known::Unknown
        );
    }

    #[test]
    fn trunks_carrying_a_vlan() {
        assert_eq!(
            extract_trunks_carrying_vlan(TRUNKS, 10),
            ports(&["GigabitEthernet1/0/24"])
        );
        assert_eq!(
            extract_trunks_carrying_vlan(TRUNKS, 30),
            ports(&["GigabitEthernet1/0/23"])
        );
        assert_eq!(extract_trunks_carrying_vlan(TRUNKS, 999), ports(&[]));
        assert_eq!(extract_trunks_carrying_vlan("", 10), Known::Unknown);
    }

    #[test]
    fn a_continuation_row_extends_the_port_above_it() {
        assert_eq!(
            extract_trunks_carrying_vlan(TRUNKS_WRAPPED, 10),
            ports(&["GigabitEthernet1/0/24"])
        );
        assert_eq!(
            extract_trunks_carrying_vlan(TRUNKS_WRAPPED, 330),
            ports(&["GigabitEthernet1/0/23"])
        );
        assert_eq!(
            extract_trunks_carrying_vlan(TRUNKS_WRAPPED, 300),
            ports(&["GigabitEthernet1/0/23", "GigabitEthernet1/0/24"])
        );
        assert_eq!(
            extract_trunks_carrying_vlan(TRUNKS_WRAPPED, 40),
            ports(&["GigabitEthernet1/0/23"])
        );
    }

    #[test]
    fn vty_acls() {
        assert_eq!(extract_vty_acls(LINE_VTY), ports(&["10", "MGMT-ACL"]));
        assert_eq!(
            extract_vty_acls("line vty 0 4\n transport input ssh"),
            ports(&[])
        );
    }

    #[test]
    fn a_refused_command_is_unknown_not_absent() {
        for output in [
            DENIED,
            INVALID,
            "% Type \"show ?\" for a list of subcommands\n",
        ] {
            assert!(command_denied(output), "{output}");
            assert_eq!(extract_vty_acls(output), Known::Unknown, "{output}");
            assert_eq!(
                extract_trunks_carrying_vlan(output, 10),
                Known::Unknown,
                "{output}"
            );
            assert_eq!(extract_route_interface(output), Known::Unknown, "{output}");
            assert_eq!(
                extract_stp_has_alternate(output),
                Known::Unknown,
                "{output}"
            );
            assert_eq!(extract_source_ip(output), Known::Unknown, "{output}");
        }
        assert!(!command_denied(LINE_VTY));
        assert!(!command_denied(""));
    }

    #[test]
    fn spanning_tree_alternates() {
        assert_eq!(extract_stp_has_alternate(STP_NO_ALT), Known::Known(false));
        assert_eq!(extract_stp_has_alternate(STP_ALT), Known::Known(true));
        assert_eq!(
            extract_stp_has_alternate("No spanning tree instance exists."),
            Known::Unknown
        );
    }

    fn names(set: &HashSet<ObjectRef>) -> Vec<String> {
        let mut names: Vec<String> = set.iter().map(ToString::to_string).collect();
        names.sort();
        names
    }

    #[test]
    fn the_path_set_for_an_svi_ingress() {
        let Known::Known(set) = build_path_set(
            "mgmt-sw-01",
            "Vlan10",
            &Known::Known(TRUNKS.to_owned()),
            &ports(&["10", "MGMT-ACL"]),
        ) else {
            panic!("the path set is known");
        };
        assert_eq!(
            names(&set),
            [
                "acl:mgmt-sw-01:10",
                "acl:mgmt-sw-01:MGMT-ACL",
                "iface:mgmt-sw-01:GigabitEthernet1/0/24",
                "svi:mgmt-sw-01:Vlan10",
                "vlan:mgmt-sw-01:10",
            ]
        );
        assert_eq!(ingress_vlan(&set), Some(10));
    }

    #[test]
    fn unknown_vty_acls_leave_the_rest_of_the_path_known() {
        let Known::Known(set) = build_path_set(
            "sw",
            "Vlan10",
            &Known::Known(TRUNKS.to_owned()),
            &Known::Unknown,
        ) else {
            panic!("the path set is known");
        };
        assert_eq!(
            names(&set),
            [
                "iface:sw:GigabitEthernet1/0/24",
                "svi:sw:Vlan10",
                "vlan:sw:10"
            ]
        );
    }

    #[test]
    fn an_svi_without_trunks_is_an_unknown_path() {
        assert_eq!(
            build_path_set("sw", "Vlan10", &Known::Unknown, &ports(&[])),
            Known::Unknown
        );
        assert_eq!(
            build_path_set("sw", "Vlan10", &Known::Known(String::new()), &ports(&[])),
            Known::Unknown
        );
    }

    #[test]
    fn a_routed_port_ingress_has_no_vlan_objects() {
        let Known::Known(set) = build_path_set(
            "sw",
            "GigabitEthernet1/0/1",
            &Known::Unknown,
            &Known::Unknown,
        ) else {
            panic!("the path set is known");
        };
        assert_eq!(names(&set), ["iface:sw:GigabitEthernet1/0/1"]);
        assert_eq!(ingress_vlan(&set), None);
    }

    fn learnt_session() -> FactStore {
        let mut store = FactStore::default();
        let at = Duration::from_secs(100);
        store.learn("show users", SHOW_USERS, at);
        store.learn("sh ip  route 10.20.4.55", IP_ROUTE_SVI, at);
        store.learn("show interfaces trunk", TRUNKS, at);
        store.learn("show run | section line vty", LINE_VTY, at);
        store.learn("show spanning-tree vlan 10", STP_NO_ALT, at);
        store
    }

    #[test]
    fn facts_come_from_the_commands_the_user_ran() {
        let store = learnt_session();
        let facts = store.facts("sw", Duration::from_secs(150));
        let Known::Known(path) = &facts.path_objects.value else {
            panic!("the path is known");
        };
        assert!(path.contains(&ObjectRef::Interface {
            device: "sw".into(),
            name: "GigabitEthernet1/0/24".into()
        }));
        assert_eq!(
            facts.path_objects.source,
            "show users + sh ip route 10.20.4.55 + show interfaces trunk + show run | section line vty"
        );
        assert_eq!(facts.path_objects.age_secs, 50);
        assert_eq!(facts.stp_has_alternate.value, Known::Known(false));
        assert_eq!(facts.stp_has_alternate.source, "show spanning-tree vlan 10");
    }

    #[test]
    fn facts_expire_after_six_hundred_seconds() {
        let store = learnt_session();
        let facts = store.facts("sw", Duration::from_secs(100 + 600));
        assert!(matches!(facts.path_objects.value, Known::Known(_)));
        let facts = store.facts("sw", Duration::from_secs(100 + 601));
        assert_eq!(facts.path_objects.value, Known::Unknown);
        assert_eq!(facts.stp_has_alternate.value, Known::Unknown);
    }

    #[test]
    fn a_route_for_another_address_is_not_this_sessions_route() {
        let mut store = FactStore::default();
        let at = Duration::ZERO;
        store.learn("show users", SHOW_USERS, at);
        store.learn("show ip route 192.0.2.9", IP_ROUTE_SVI, at);
        store.learn("show interfaces trunk", TRUNKS, at);
        let facts = store.facts("sw", at);
        assert_eq!(facts.path_objects.value, Known::Unknown);
    }

    #[test]
    fn nothing_is_known_until_the_user_has_run_the_commands() {
        let store = FactStore::default();
        let facts = store.facts("sw", Duration::from_secs(5));
        assert_eq!(facts.path_objects.value, Known::Unknown);
        assert_eq!(facts.stp_has_alternate.value, Known::Unknown);
    }

    #[test]
    fn only_the_listed_commands_teach() {
        for command in [
            "show users",
            "SH USER",
            "show ip route 10.1.1.1",
            "show ip cef 10.1.1.1",
            "show interfaces trunk",
            "show int trunk",
            "show spanning-tree vlan 10",
            "show run | section line vty",
            "show running-config | sec line vty",
        ] {
            assert!(FactStore::teaches(command), "{command}");
        }
        for command in [
            "show ip route",
            "show ip route 10.1.1.1 255.255.255.0",
            "show version",
            "show run",
        ] {
            assert!(!FactStore::teaches(command), "{command}");
        }
    }
}
