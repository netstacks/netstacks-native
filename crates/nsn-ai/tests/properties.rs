//! Properties of the sanitizer over generated inputs (`docs/12` M3-T1).
//!
//! No property-test crate is a dependency of the workspace, so the generator is a
//! small deterministic xorshift and each property is a loop over many inputs.
//! A failure prints the seed and the input.

use nsn_ai::{CustomPattern, KnownSecrets, OptionalRules, Sanitizer, SanitizerConfig};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap()).unwrap()
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const FRAGMENTS: &[&str] = &[
    "enable secret 9 $9$cNdu7Oo2YQ7X4h$H1fq0e",
    "username netops privilege 15 secret 9 $9$AbCdEf$GhIjKl",
    "snmp-server community Tr0ub4dor RO",
    "line vty 0 4\n password cisco123\n login",
    "tacacs-server host 10.1.1.1 key 7 060506324F41",
    "ip ospf message-digest-key 1 md5 7 0822455D0A16",
    "set system login user bob class super-user",
    "encrypted-password \"$6$abc$def\";",
    "<password>$1$abc$defgh</password>",
    "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA1\n-----END RSA PRIVATE KEY-----",
    "api_key = abcdefghijklmnopqrstuvwxyz0123",
    "password=Hunter2!",
    "hostname core-rtr-01",
    "core-rtr-01(config)#interface Gi0/1",
    "admin@mx-pe-4> show route",
    " ip address 10.0.0.1 255.255.255.0",
    "neighbor 192.0.2.77 remote-as 65001",
    "nbr fe80::1%Gi0/1 and 2001:db8::/32",
    "address is 001a.2b3c.4d5e",
    "00:1a:2b:3c:4d:5e  Eth1/1",
    "ping gw1.corp.example.com",
    "GigabitEthernet0/1 is up, line protocol is up",
    "Password:",
    "12:30:45 uptime 3 weeks",
    "K>* 0.0.0.0/0 [1/0]",
    "[REDACTED] [HOST-1] [IP-3]",
    "",
    "   ",
];

fn random_secret(rng: &mut Rng) -> String {
    const ALPHABET: &[u8] =
        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789#-_/\"\\!";
    let len = 6 + rng.below(12);
    // The prefix keeps a generated secret from being a substring of the rule
    // table's own words and markers.
    let body: String = (0..len)
        .map(|_| char::from(ALPHABET[rng.below(ALPHABET.len())]))
        .collect();
    format!("qZx{body}")
}

fn random_text(rng: &mut Rng, secrets: &[String]) -> String {
    let mut text = String::new();
    let pieces = 1 + rng.below(8);
    for _ in 0..pieces {
        match rng.below(5) {
            0 => {
                let secret = &secrets[rng.below(secrets.len())];
                let at = rng.below(secret.len() + 1);
                match rng.below(4) {
                    // Plain, wrapped at a character boundary, JSON, and with a CR.
                    0 => text.push_str(secret),
                    1 => {
                        let at = secret
                            .char_indices()
                            .nth(at % secret.len().max(1))
                            .map_or(0, |(i, _)| i);
                        let wrapped = format!("{}\r\n{}", &secret[..at], &secret[at..]);
                        text.push_str(&wrapped);
                    }
                    2 => {
                        let json = serde_json::to_string(secret).unwrap();
                        text.push_str(&json[1..json.len() - 1]);
                    }
                    _ => {
                        let echoed = format!("{secret}\r");
                        text.push_str(&echoed);
                    }
                }
            }
            _ => text.push_str(rng.pick(FRAGMENTS)),
        }
        text.push(if rng.below(3) == 0 { ' ' } else { '\n' });
    }
    text
}

fn everything() -> SanitizerConfig {
    SanitizerConfig {
        optional: OptionalRules {
            ipv4: true,
            ipv6: true,
            mac: true,
            hostnames: true,
            usernames: true,
        },
        ..SanitizerConfig::default()
    }
}

fn setup(rng: &mut Rng) -> (KnownSecrets, Vec<String>) {
    let known = KnownSecrets::new();
    let secrets: Vec<String> = (0..=rng.below(2)).map(|_| random_secret(rng)).collect();
    for secret in &secrets {
        assert!(known.register("session", secret));
    }
    (known, secrets)
}

/// Whether `text` holds `secret` in any spelling that the match is meant to
/// catch: plain, JSON, or a line wrap at any character boundary.
fn holds_secret(text: &str, secret: &str) -> bool {
    let json = serde_json::to_string(secret).unwrap();
    let json = &json[1..json.len() - 1];
    if text.contains(secret) || text.contains(json) {
        return true;
    }
    secret.char_indices().skip(1).any(|(at, _)| {
        ["\r\n", "\n", "\r"]
            .iter()
            .any(|gap| text.contains(&format!("{}{gap}{}", &secret[..at], &secret[at..])))
    })
}

#[test]
fn sanitizing_twice_changes_nothing_more() {
    for seed in 1..400u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (known, secrets) = setup(&mut rng);
        let sanitizer = Sanitizer::new(&everything(), known).unwrap();
        let input = random_text(&mut rng, &secrets);
        let once = sanitizer.begin(&[]).text(&input).into_inner();
        let mut again = sanitizer.begin(&[]);
        let twice = again.text(&once).into_inner();
        assert_eq!(twice, once, "seed {seed}, input {input:?}");
        assert_eq!(again.status().redactions, 0, "seed {seed}, input {input:?}");
    }
}

#[test]
fn no_output_contains_a_registered_secret() {
    for seed in 1..400u64 {
        let mut rng = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
        let (known, secrets) = setup(&mut rng);
        for config in [SanitizerConfig::default(), everything()] {
            let sanitizer = Sanitizer::new(&config, known.clone()).unwrap();
            let input = random_text(&mut rng, &secrets);
            let out = sanitizer.begin(&[]).text(&input).into_inner();
            for secret in &secrets {
                assert!(
                    !holds_secret(&out, secret),
                    "seed {seed}: {secret:?} survived in {out:?} (input {input:?})"
                );
            }
        }
    }
}

#[test]
fn optional_rules_and_custom_patterns_never_touch_a_mandatory_marker() {
    let hostile = SanitizerConfig {
        custom: vec![CustomPattern {
            name: "pieces of a marker".to_owned(),
            regex: r"\w+|[\[\]-]".to_owned(),
            replacement: "x".to_owned(),
        }],
        ..everything()
    };
    let markers = [
        "[REDACTED]",
        "[PRIVATE-KEY-REDACTED]",
        "[CERTIFICATE-REDACTED]",
        "[AWS-KEY-REDACTED]",
    ];
    let count = |text: &str| {
        markers
            .iter()
            .map(|m| text.matches(m).count())
            .sum::<usize>()
    };
    for seed in 1..400u64 {
        let mut rng = Rng(seed.wrapping_mul(0xA24B_AED4_963E_E407) | 1);
        let (known, secrets) = setup(&mut rng);
        let input = random_text(&mut rng, &secrets);
        let mandatory = Sanitizer::mandatory_only(known.clone())
            .begin(&[])
            .text(&input)
            .into_inner();
        for config in [everything(), hostile.clone()] {
            let out = Sanitizer::new(&config, known.clone())
                .unwrap()
                .begin(&[])
                .text(&input)
                .into_inner();
            assert_eq!(
                count(&out),
                count(&mandatory),
                "seed {seed}: markers changed\nmandatory {mandatory:?}\nfull {out:?}"
            );
        }
    }
}
