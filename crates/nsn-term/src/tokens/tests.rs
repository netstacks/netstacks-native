use super::*;
use crate::{CliFlavour, TerminalModel};

fn snapshot(text: &str) -> TerminalSnapshot {
    let mut model = TerminalModel::new(80, 4, 10);
    model.feed(text.as_bytes());
    model.snapshot()
}

/// Every token on the first row, as `(kind, value)`.
fn found(text: &str) -> Vec<(TokenKind, String)> {
    found_with(text, Matchers::all())
}

fn found_with(text: &str, matchers: Matchers) -> Vec<(TokenKind, String)> {
    let snapshot = snapshot(text);
    let mut tokens: Vec<Token> = Vec::new();
    for column in 0..80 {
        if let Some(token) = snapshot.token_at(0, column, matchers)
            && !tokens.contains(&token)
        {
            tokens.push(token);
        }
    }
    tokens
        .into_iter()
        .map(|token| (token.kind, token.value))
        .collect()
}

fn one(text: &str, kind: TokenKind, value: &str) {
    assert_eq!(found(text), [(kind, value.to_owned())], "{text}");
}

fn none(text: &str) {
    assert_eq!(found(text), [], "{text}");
}

#[test]
fn ipv4_addresses_are_found_in_prose_and_beside_a_port() {
    one("neighbor 10.1.1.1 up", TokenKind::Ipv4, "10.1.1.1");
    one("peer=192.168.0.254:179", TokenKind::Ipv4, "192.168.0.254");
    one("(10.0.0.1)", TokenKind::Ipv4, "10.0.0.1");
    one("via 10.0.0.1.", TokenKind::Ipv4, "10.0.0.1");
}

#[test]
fn near_misses_of_ipv4_are_not_addresses() {
    none("version 1.2.3");
    none("v1.2.3.4");
    none("1.2.3.4.5");
    none("256.1.1.1");
    none("10.01.1.1");
    none("10.0.0.1/33");
    none("1.2.3");
}

#[test]
fn ipv6_in_full_and_shorthand_is_canonical() {
    one("2001:db8::1", TokenKind::Ipv6, "2001:db8::1");
    one("fe80::A:B", TokenKind::Ipv6, "fe80::a:b");
    one("1:2:3:4:5:6:7:8", TokenKind::Ipv6, "1:2:3:4:5:6:7:8");
    one("::1", TokenKind::Ipv6, "::1");
    one("[2001:db8::1]:22", TokenKind::Ipv6, "2001:db8::1");
    one("::ffff:10.0.0.1", TokenKind::Ipv6, "::ffff:10.0.0.1");
}

#[test]
fn near_misses_of_ipv6_are_not_addresses() {
    none("12:34:56");
    none("uptime 1:23:45");
    none("::");
    none("std::vector");
    none("1:2:3:4:5:6:7:8:9");
}

#[test]
fn macs_in_every_form_are_lower_case_colon_pairs() {
    one("00:11:22:AA:BB:CC", TokenKind::Mac, "00:11:22:aa:bb:cc");
    one("00-11-22-aa-bb-cc", TokenKind::Mac, "00:11:22:aa:bb:cc");
    one("0011.22AA.BBCC", TokenKind::Mac, "00:11:22:aa:bb:cc");
    one("host 0011.22aa.bbcc,", TokenKind::Mac, "00:11:22:aa:bb:cc");
}

#[test]
fn near_misses_of_macs_are_not_macs() {
    none("00:11:22:33:44:55:66");
    none("00:11:22:33:44");
    none("00:11-22:33:44:55");
    none("0011.22aa");
    none("00:11:22:aa:bb:cg");
}

#[test]
fn a_mac_that_is_the_first_six_groups_of_ipv6_is_not_split() {
    assert_eq!(
        found("aa:bb:cc:dd:ee:ff:00:11"),
        [(TokenKind::Ipv6, "aa:bb:cc:dd:ee:ff:0:11".to_owned())]
    );
}

#[test]
fn cidr_blocks_keep_their_length_and_reject_a_length_that_does_not_fit() {
    one("route 10.0.0.0/24 via", TokenKind::Cidr, "10.0.0.0/24");
    one("2001:DB8::/32", TokenKind::Cidr, "2001:db8::/32");
    none("10.0.0.0/33");
    none("2001:db8::/129");
    one("10.0.0.0/", TokenKind::Ipv4, "10.0.0.0");
    // A path, not a prefix.
    one("10.0.0.1/foo", TokenKind::Ipv4, "10.0.0.1");
}

#[test]
fn as_numbers_need_upper_case_as_and_a_32_bit_number() {
    one("origin AS65000,", TokenKind::Asn, "AS65000");
    one("AS4200000000", TokenKind::Asn, "AS4200000000");
    none("AS4300000000");
    none("as65000");
    none("AS");
    none("BIAS65000");
    none("AS_PATH");
}

#[test]
fn vlans_need_a_separator_and_an_id_in_range() {
    one("VLAN 10 is", TokenKind::Vlan, "10");
    one("vlan-4094", TokenKind::Vlan, "4094");
    one("Vlan_20", TokenKind::Vlan, "20");
    none("VLAN 0");
    none("VLAN 4095");
    none("VLAN");
    none("vlan");
}

#[test]
fn cisco_interfaces_in_long_and_short_forms() {
    one("Gi0/1 is up", TokenKind::Interface, "Gi0/1");
    one(
        "GigabitEthernet0/0/1.100",
        TokenKind::Interface,
        "GigabitEthernet0/0/1.100",
    );
    one("Port-channel12", TokenKind::Interface, "Port-channel12");
    one("Vlan10", TokenKind::Interface, "Vlan10");
    one("Ethernet1/1", TokenKind::Interface, "Ethernet1/1");
    one("Tunnel0,", TokenKind::Interface, "Tunnel0");
    none("Gi");
    none("Gigabit");
    none("Fa/1");
}

#[test]
fn junos_interfaces_need_the_three_slots() {
    one("ge-0/0/0 up", TokenKind::Interface, "ge-0/0/0");
    one("xe-1/2/3.100", TokenKind::Interface, "xe-1/2/3.100");
    none("ge-0/0");
    none("ge-0");
    none("age-0/0/0");
}

#[test]
fn hostnames_need_two_labels_and_a_top_level_domain() {
    one(
        "ssh Core-RTR-01.Lab.Example.NET now",
        TokenKind::Hostname,
        "core-rtr-01.lab.example.net",
    );
    one("see example.com.", TokenKind::Hostname, "example.com");
    one(
        "host a.example.org:22",
        TokenKind::Hostname,
        "a.example.org",
    );
    none("localhost");
    none("e.g. this");
    none("-bad.example.com");
}

#[test]
fn file_names_and_versions_are_not_hostnames() {
    none("config.txt");
    none("main.rs");
    none("backup.tar.gz");
    none("image 15.2.4.bin");
    none("/etc/hosts.allow");
    none("release 12.5");
    none("my_file.name");
}

#[test]
fn a_token_wins_only_for_its_own_matcher_and_the_first_in_priority() {
    // A hostname that looks like reverse DNS is a hostname, not an address.
    one(
        "1.0.0.10.in-addr.arpa",
        TokenKind::Hostname,
        "1.0.0.10.in-addr.arpa",
    );
    // The prefix is claimed by the CIDR matcher, not its address.
    one("10.0.0.0/8", TokenKind::Cidr, "10.0.0.0/8");
}

#[test]
fn a_switched_off_matcher_finds_nothing() {
    let no_ipv4 = Matchers::all().with(Matcher::Ipv4, false);
    assert_eq!(found_with("10.1.1.1", no_ipv4).len(), 0);
    assert!(!no_ipv4.contains(Matcher::Ipv4) && no_ipv4.contains(Matcher::Mac));
    assert_eq!(found_with("10.1.1.1", Matchers::none()).len(), 0);
    // An address with a prefix length is no bare address either.
    let no_cidr = Matchers::all().with(Matcher::Cidr, false);
    assert_eq!(found_with("10.0.0.0/8", no_cidr).len(), 0);
    assert!(
        Matchers::none()
            .with(Matcher::Asn, true)
            .contains(Matcher::Asn)
    );
}

#[test]
fn several_tokens_on_a_row_are_each_found() {
    let kinds: Vec<TokenKind> = found("Gi0/1 00:11:22:33:44:55 10.1.1.1 AS65000")
        .into_iter()
        .map(|(kind, _)| kind)
        .collect();
    assert_eq!(
        kinds,
        [
            TokenKind::Interface,
            TokenKind::Mac,
            TokenKind::Ipv4,
            TokenKind::Asn
        ]
    );
}

#[test]
fn the_cells_of_a_token_are_where_it_is() {
    let snapshot = snapshot("ab 10.1.1.1 cd");
    let token = snapshot.token_at(0, 5, Matchers::all()).expect("token");
    assert_eq!(
        (
            token.extent.line,
            token.extent.start,
            token.extent.end_line,
            token.extent.end
        ),
        (0, 3, 0, 10)
    );
    assert_eq!(token.matcher, Matcher::Ipv4);
    assert!(snapshot.token_at(0, 2, Matchers::all()).is_none());
    assert!(snapshot.token_at(0, 11, Matchers::all()).is_none());
    assert!(snapshot.token_at(9, 0, Matchers::all()).is_none());
}

#[test]
fn a_token_the_terminal_wrapped_is_one_token_across_the_rows() {
    let mut model = TerminalModel::new(20, 4, 10);
    model.feed(b"neighbor 2001:db8:aaaa::1 up");
    let snapshot = model.snapshot();
    assert!(snapshot.lines[0].wrapped);
    for (line, column) in [(0, 10), (0, 19), (1, 0), (1, 4)] {
        let token = snapshot
            .token_at(line, column, Matchers::all())
            .unwrap_or_else(|| panic!("{line}:{column}"));
        assert_eq!(token.value, "2001:db8:aaaa::1");
        assert_eq!(token.extent.rows(20), [(0, 9, 19), (1, 0, 4)]);
    }
}

#[test]
fn every_matcher_has_a_distinct_id_and_a_bit_of_its_own() {
    let mut ids: Vec<&str> = Matcher::ALL.iter().map(|matcher| matcher.id()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), Matcher::ALL.len());
    let mut set = Matchers::none();
    for matcher in Matcher::ALL {
        assert!(!set.contains(matcher));
        set = set.with(matcher, true);
    }
    assert_eq!(set, Matchers::all());
}

#[test]
fn the_interface_forms_follow_the_devices_flavour() {
    let all = Matchers::all();
    let kinds = |flavour| {
        let matchers = all.for_flavour(flavour);
        (
            matchers.contains(Matcher::CiscoInterface),
            matchers.contains(Matcher::JunosInterface),
        )
    };
    // Not said: neither is ruled out.
    assert_eq!(kinds(CliFlavour::Auto), (true, true));
    for cisco in [
        CliFlavour::CiscoIos,
        CliFlavour::CiscoIosXr,
        CliFlavour::CiscoNxos,
        CliFlavour::Arista,
    ] {
        assert_eq!(kinds(cisco), (true, false), "{cisco:?}");
    }
    assert_eq!(kinds(CliFlavour::Juniper), (false, true));
    for other in [
        CliFlavour::Linux,
        CliFlavour::PaloAlto,
        CliFlavour::Fortinet,
    ] {
        assert_eq!(kinds(other), (false, false), "{other:?}");
    }
    // The other matchers do not care, and a matcher already off stays off.
    let linux = all.for_flavour(CliFlavour::Linux);
    assert!(linux.contains(Matcher::Ipv4) && linux.contains(Matcher::Hostname));
    let without = Matchers::all().with(Matcher::Mac, false);
    assert!(
        !without
            .for_flavour(CliFlavour::Juniper)
            .contains(Matcher::Mac)
    );
}
