//! The full sanitizer against the corpus of `docs/03` §8: rule 16, every
//! optional rule, whole device configurations, and the near-miss list.
//!
//! Merge gate: zero misses (a secret or identifier survives) and zero false
//! redactions (a near-miss changes). Do not edit a near-miss to make it pass.

use nsn_ai::{KnownSecrets, OptionalRules, Sanitizer, SanitizerConfig};

fn sanitizer(optional: OptionalRules, known: KnownSecrets) -> Sanitizer {
    let config = SanitizerConfig {
        optional,
        ..SanitizerConfig::default()
    };
    Sanitizer::new(&config, known).expect("no custom patterns")
}

const fn all() -> OptionalRules {
    OptionalRules {
        ipv4: true,
        ipv6: true,
        mac: true,
        hostnames: true,
        usernames: true,
    }
}

fn run(optional: OptionalRules, text: &str) -> String {
    sanitizer(optional, KnownSecrets::new())
        .begin(&[])
        .text(text)
        .into_inner()
}

/// Rule 16: a secret the vault resolved, echoed back by a device.
#[test]
fn rule_16_known_secrets_in_every_form_a_device_echo_takes() {
    let secret = "Zk9#wq-Lm2/xv\"7";
    let known = KnownSecrets::new();
    assert!(known.register("session-1", secret));
    let sanitizer = sanitizer(OptionalRules::default(), known);
    let json = serde_json::to_string(secret).unwrap();
    let json = &json[1..json.len() - 1];
    let forms = [
        // A misconfigured device echoing the password it was typed.
        format!("Password: {secret}\r\nLast login: never\r\n"),
        // The echo broken by an 80-column wrap.
        "Password: Zk9#wq-L\r\nm2/xv\"7\r\nswitch#".to_owned(),
        "Password: Zk9#wq-Lm2/x\nv\"7 ".to_owned(),
        // A copied terminal transcript inside a JSON message, plain and wrapped.
        format!("{{\"role\":\"user\",\"content\":\"typed {json} at the prompt\"}}"),
        "{\"content\":\"typed Zk9#wq-Lm2\\r\\n/xv\\\"7 at the prompt\"}".to_owned(),
        // JSON written with every non-essential escape.
        "{\"content\":\"Zk9#wq-Lm2\\/xv\\\"7\"}".to_owned(),
    ];
    for form in forms {
        let out = sanitizer.begin(&[]).text(&form).into_inner();
        assert!(out.contains("[REDACTED]"), "missed in {form:?}: {out:?}");
        for piece in ["Zk9#wq", "m2/xv", "m2\\/xv", "xv\\\"7", "xv\"7"] {
            assert!(
                !out.contains(piece),
                "{piece:?} survived in {form:?}: {out:?}"
            );
        }
    }
}

#[test]
fn rule_16_stops_when_the_session_closes_or_the_vault_locks() {
    let known = KnownSecrets::new();
    assert!(known.register("session-1", "echo-me-please"));
    assert!(known.register("session-2", "and-me-too-1"));
    let sanitizer = sanitizer(OptionalRules::default(), known.clone());
    let text = "echo-me-please and-me-too-1";
    assert_eq!(
        sanitizer.begin(&[]).text(text).get(),
        "[REDACTED] [REDACTED]"
    );
    known.release("session-1");
    assert_eq!(
        sanitizer.begin(&[]).text(text).get(),
        "echo-me-please [REDACTED]"
    );
    known.clear();
    assert_eq!(sanitizer.begin(&[]).text(text).get(), text);
}

#[test]
fn a_multi_line_pem_key_is_gone_in_full() {
    let pem = "show crypto key\n-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA1\nxQ7zk3Fh9Lk2mQ\n-----END RSA PRIVATE KEY-----\nrouter#";
    let out = run(all(), pem);
    assert!(out.contains("[PRIVATE-KEY-REDACTED]"), "{out}");
    for piece in ["MIIEowI", "xQ7zk3", "BEGIN RSA", "END RSA"] {
        assert!(!out.contains(piece), "{piece} survived: {out}");
    }
    assert!(out.starts_with("show crypto key\n"));
}

/// One optional-rule form: the rule, a device family, the text, and the exact
/// output with only that rule on.
struct Optional {
    rule: &'static str,
    family: &'static str,
    text: &'static str,
    output: &'static str,
}

const fn opt(
    rule: &'static str,
    family: &'static str,
    text: &'static str,
    output: &'static str,
) -> Optional {
    Optional {
        rule,
        family,
        text,
        output,
    }
}

const OPTIONAL: &[Optional] = &[
    opt(
        "ipv4",
        "IOS",
        " ip address 10.1.1.1 255.255.255.0",
        " ip address [IP-1] 255.255.255.0",
    ),
    opt(
        "ipv4",
        "IOS",
        "ip route 172.16.0.0/12 192.0.2.1",
        "ip route [IP-1]/12 [IP-2]",
    ),
    opt(
        "ipv4",
        "IOS XR",
        " ipv4 address 10.9.9.1/30",
        " ipv4 address [IP-1]/30",
    ),
    opt(
        "ipv4",
        "NX-OS",
        "neighbor 10.0.0.2 remote-as 65001",
        "neighbor [IP-1] remote-as 65001",
    ),
    opt(
        "ipv4",
        "EOS",
        "   ip address 10.2.3.4/24",
        "   ip address [IP-1]/24",
    ),
    opt(
        "ipv4",
        "Junos",
        "address 198.51.100.7/31;",
        "address [IP-1]/31;",
    ),
    opt(
        "ipv4",
        "PAN-OS",
        "<ip-netmask>203.0.113.0/24</ip-netmask>",
        "<ip-netmask>[IP-1]/24</ip-netmask>",
    ),
    opt(
        "ipv6",
        "IOS",
        " ipv6 address 2001:db8:0:1::1/64",
        " ipv6 address [IPV6-1]/64",
    ),
    opt(
        "ipv6",
        "IOS XR",
        " nbr fe80::a8bb:ccff:fe00:100%Gi0/0/0/1",
        " nbr [IPV6-1]%Gi0/0/0/1",
    ),
    opt(
        "ipv6",
        "NX-OS",
        "2001:db8::1 and 2001:db8::1",
        "[IPV6-1] and [IPV6-1]",
    ),
    opt(
        "ipv6",
        "EOS",
        "ipv6 route ::/0 2001:db8:ffff::1",
        "ipv6 route ::/0 [IPV6-1]",
    ),
    opt(
        "ipv6",
        "Junos",
        "inet6 { address 2001:db8:100::2/127; }",
        "inet6 { address [IPV6-1]/127; }",
    ),
    opt(
        "mac",
        "IOS",
        "Hardware is Gigabit Ethernet, address is 001a.2b3c.4d5e (bia 001a.2b3c.4d5e)",
        "Hardware is Gigabit Ethernet, address is [MAC-1] (bia [MAC-1])",
    ),
    opt(
        "mac",
        "NX-OS",
        "00:1a:2b:3c:4d:5e  Eth1/1",
        "[MAC-1]  Eth1/1",
    ),
    opt(
        "mac",
        "EOS",
        "mac-address 00-1A-2B-3C-4D-5F",
        "mac-address [MAC-1]",
    ),
    opt(
        "mac",
        "Junos",
        "Current address: 00:1a:2b:3c:4d:5e, Hardware address: 00:1a:2b:3c:4d:5e",
        "Current address: [MAC-1], Hardware address: [MAC-1]",
    ),
    opt(
        "hostnames",
        "IOS",
        "hostname core-rtr-01\nip domain-name lab.example.com",
        "hostname [HOST-2]\nip domain-name [HOST-1]",
    ),
    opt(
        "hostnames",
        "IOS",
        "core-rtr-01(config)#interface Gi0/1",
        "[HOST-1](config)#interface Gi0/1",
    ),
    opt(
        "hostnames",
        "IOS XR",
        "RP/0/RP0/CPU0:xr-edge-2#show ver",
        "RP/0/RP0/CPU0:[HOST-1]#show ver",
    ),
    opt(
        "hostnames",
        "NX-OS",
        "nx-leaf-3# show vlan",
        "[HOST-1]# show vlan",
    ),
    opt("hostnames", "EOS", "eos-spine1>enable", "[HOST-1]>enable"),
    opt(
        "hostnames",
        "Junos",
        "set system host-name mx-pe-4\nadmin@mx-pe-4> show route",
        "set system host-name [HOST-1]\nadmin@[HOST-1]> show route",
    ),
    opt(
        "hostnames",
        "PAN-OS",
        "<hostname>fw1.dc1.example.net</hostname>",
        "<hostname>[HOST-1]</hostname>",
    ),
    opt(
        "hostnames",
        "any",
        "ping gw1.corp.example.com now",
        "ping [HOST-1] now",
    ),
    opt(
        "usernames",
        "IOS",
        "username netops privilege 15 secret 9 abc",
        "username [USER-1] privilege 15 secret 9 [REDACTED]",
    ),
    opt(
        "usernames",
        "NX-OS",
        "username admin role network-admin",
        "username [USER-1] role network-admin",
    ),
    opt(
        "usernames",
        "EOS",
        "username alice role network-admin secret sha512 xyz",
        "username [USER-1] role network-admin secret sha512 [REDACTED]",
    ),
    opt(
        "usernames",
        "Junos",
        "set system login user bob class super-user",
        "set system login user [USER-1] class super-user",
    ),
    opt(
        "usernames",
        "Junos",
        "    user carol {",
        "    user [USER-1] {",
    ),
];

#[test]
fn every_optional_rule_has_forms_and_replaces_exactly_its_own() {
    for rule in ["ipv4", "ipv6", "mac", "hostnames", "usernames"] {
        let count = OPTIONAL.iter().filter(|form| form.rule == rule).count();
        assert!(count >= 2, "{rule} has {count} forms");
    }
    for family in ["IOS", "IOS XR", "NX-OS", "EOS", "Junos", "PAN-OS"] {
        assert!(
            OPTIONAL.iter().any(|form| form.family == family),
            "{family}"
        );
    }
    for form in OPTIONAL {
        let mut only = OptionalRules::default();
        match form.rule {
            "ipv4" => only.ipv4 = true,
            "ipv6" => only.ipv6 = true,
            "mac" => only.mac = true,
            "hostnames" => only.hostnames = true,
            _ => only.usernames = true,
        }
        let out = run(only, form.text);
        assert_eq!(
            out, form.output,
            "{} ({}) on {:?}",
            form.rule, form.family, form.text
        );
    }
}

/// A whole configuration per family, every rule on: no secret and no identifier
/// survives, and the lines that carry neither are untouched.
#[test]
fn whole_configurations_lose_every_secret_and_identifier() {
    struct Config {
        family: &'static str,
        text: &'static str,
        gone: &'static [&'static str],
        kept: &'static [&'static str],
    }
    let configs = [
        Config {
            family: "IOS",
            text: "hostname core-rtr-01\nenable secret 9 $9$cNdu7Oo2YQ7X4h$H1fq0e\nusername netops privilege 15 secret 9 $9$AbCdEf$GhIjKl\nsnmp-server community Tr0ub4dor RO\ninterface GigabitEthernet0/1\n ip address 10.0.0.1 255.255.255.0\n mac-address 001a.2b3c.4d5e\nline vty 0 4\n password cisco123\n login\n",
            gone: &[
                "core-rtr-01",
                "cNdu7Oo2YQ7X4h",
                "netops",
                "AbCdEf",
                "Tr0ub4dor",
                "10.0.0.1",
                "001a.2b3c",
                "cisco123",
            ],
            kept: &["interface GigabitEthernet0/1", "255.255.255.0", " login"],
        },
        Config {
            family: "IOS XR",
            text: "hostname xr-edge-2\nusername ops\n group root-lr\n secret 10 $6$abcdEFGH$ijkl\n!\ninterface TenGigE0/0/0/1\n ipv4 address 192.0.2.5 255.255.255.252\n ipv6 address 2001:db8:5::1/64\nkey chain K1\n key 1\n  key-string password 060506324F41\n",
            gone: &["xr-edge-2", "192.0.2.5", "2001:db8:5::1", "060506324F41"],
            kept: &["interface TenGigE0/0/0/1", "key chain K1"],
        },
        Config {
            family: "NX-OS",
            text: "nx-leaf-3# show run\nusername admin password 5 $5$abcdefgh$xyz role network-admin\nfeature bgp\nrouter bgp 65001\n  neighbor 10.20.30.40\n    password 3 a1b2c3d4e5f6\n    remote-as 65002\n",
            gone: &[
                "nx-leaf-3",
                "$5$abcdefgh$xyz",
                "10.20.30.40",
                "a1b2c3d4e5f6",
            ],
            kept: &["feature bgp", "router bgp 65001", "remote-as 65002"],
        },
        Config {
            family: "EOS",
            text: "hostname eos-spine1\nusername alice role network-admin secret sha512 $6$salt$hashvalue\nsnmp-server community Pr1vate rw\ninterface Ethernet1\n   ip address 10.5.5.1/31\n   mac-address 001c.7300.0099\n",
            gone: &[
                "eos-spine1",
                "alice",
                "$6$salt$hashvalue",
                "Pr1vate",
                "10.5.5.1",
                "001c.7300.0099",
            ],
            kept: &["interface Ethernet1", "role network-admin"],
        },
        Config {
            family: "Junos",
            text: "system {\n    host-name mx-pe-4;\n    login {\n        user bob {\n            class super-user;\n            authentication {\n                encrypted-password \"$6$abc$def\";\n            }\n        }\n    }\n}\ninterfaces {\n    ge-0/0/0 {\n        unit 0 {\n            family inet {\n                address 198.51.100.7/31;\n            }\n        }\n    }\n}\n",
            gone: &["mx-pe-4", "bob", "$6$abc$def", "198.51.100.7"],
            kept: &["class super-user;", "ge-0/0/0 {", "family inet {"],
        },
        Config {
            family: "PAN-OS",
            text: "<entry name=\"admin\"><phash>x</phash><password>$1$abc$defgh</password></entry>\n<hostname>fw1.dc1.example.net</hostname>\n<key>LUFRPT1SR2xGUjdjUXZ</key>\n<ip-netmask>203.0.113.9</ip-netmask>\n",
            gone: &[
                "$1$abc$defgh",
                "fw1.dc1.example.net",
                "LUFRPT1SR2xGUjdjUXZ",
                "203.0.113.9",
            ],
            kept: &["<entry name=\"admin\">", "<phash>x</phash>"],
        },
    ];
    for config in configs {
        let out = run(all(), config.text);
        for gone in config.gone {
            assert!(
                !out.contains(gone),
                "{}: {gone:?} survived:\n{out}",
                config.family
            );
        }
        for kept in config.kept {
            assert!(
                out.contains(kept),
                "{}: {kept:?} was altered:\n{out}",
                config.family
            );
        }
    }
}

/// Text that names a credential or an identifier but holds none. With every
/// optional rule on, each line must come back unchanged.
const NEAR_MISSES: &[&str] = &[
    // The word, not the value.
    "The password policy requires at least 12 characters.",
    "Password:",
    "Password:\nLast login: Mon Nov 30 08:00:00 from console",
    "% Bad passwords",
    "service password-encryption",
    "no service password-recovery",
    "username: ",
    "Enter your username and press Return.",
    "username is required for this operation",
    "Secret:\nnext line",
    "snmp-server contact netops-team",
    "snmp-server location Building 4",
    "enable",
    "key chain MYKEYS",
    "key-chain rotation is every 90 days",
    "api key rotation is every 90 days",
    "radius-server timeout 5",
    "tacacs-server directed-request",
    "ip ospf authentication message-digest",
    "authentication mode md5",
    "privilege exec level 15 show running-config",
    "secret santa is on Friday",
    // An interface or object whose name looks like a keyword.
    "interface key1",
    " description uplink to key1 and password-vault",
    "ip route 0.0.0.0 0.0.0.0 Null0 name secrets",
    "interface Vlan10",
    // Numbers that are not addresses.
    "Cisco IOS Software, Version 15.2(4)M3, RELEASE SOFTWARE (fc1)",
    "Cisco IOS XE Software, Version 17.09.04a",
    "flash:c3750e-universalk9-mz.152-4.E.bin",
    "show tech-support output saved to show.tech.txt",
    "uptime is 3 weeks, 2 days, 5 hours",
    "Last clearing of counters: 12:30:45",
    "Sending 5, 100-byte ICMP Echos, timeout is 2 seconds:",
    "version 1.2.3.4.5 of the schema",
    "ip address 255.255.255.0 0.0.0.255 0.0.0.0",
    "ip route 0.0.0.0 0.0.0.0 Null0",
    "300.1.1.1 is not an address",
    "K>* 0.0.0.0/0 [1/0] is directly connected",
    "std::fmt::Display and std::vec::Vec",
    "00:1a:2b is an OUI, not an address",
    "aa-bb-cc-dd-ee-ff-00 has seven groups",
    "id 12:30 and 12:30:45:67",
    "GigabitEthernet0/1 is up, line protocol is up",
    "Gateway of last resort is not set",
];

#[test]
fn near_misses_are_not_redacted() {
    for text in NEAR_MISSES {
        assert_eq!(&run(all(), text), text, "false redaction of {text:?}");
        assert_eq!(&run(OptionalRules::default(), text), text, "{text:?}");
    }
}
