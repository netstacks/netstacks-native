//! The mandatory credential rules of the sanitizer (`docs/03` §4.3, rules 1 to 15).
//!
//! [`scrub_credentials`] is also the credentials-only scrubber that clipboard
//! history and session logs use before storage (`docs/03` §3). The rules cover
//! IOS, IOS XR, NX-OS, Junos, EOS and PAN-OS configuration text plus generic
//! secrets (PEM blocks, API keys, AWS keys, `password=` forms). Rule 16 (known
//! secrets), the optional rules, custom patterns and the allowlist are in the
//! rest of the crate (`Sanitizer`).
//!
//! The patterns descend from the `NetStacks` Terminal agent's mandatory table
//! (`agent/src/ai/sanitizer.rs`, source commit
//! `f3d2a9f9d305c2862a3dcc19878c2fb6ca359888`), extended as `docs/03` §4.3
//! specifies. The controller repository has no sanitizer to reuse.
//!
//! The rules run in table order, each over the output of the one before, and
//! every replacement keeps the prefix that names the credential so the text stays
//! readable: `enable secret 9 [REDACTED]`.

use std::sync::LazyLock;

use regex::{Captures, Regex};

/// The version of the rule table, shown wherever the scrubber's status is shown.
pub const RULESET_VERSION: u32 = 2;

/// One rule: a case-insensitive pattern and its replacement template.
struct Rule {
    /// The rule's number in `docs/03` §4.3, with a letter for sub-forms.
    id: &'static str,
    pattern: &'static str,
    replacement: &'static str,
}

/// The mandatory credential rules, in `docs/03` §4.3 order.
const RULES: &[Rule] = &[
    // 1. IOS, IOS XR, NX-OS: enable secret and enable password, type digit optional.
    Rule {
        id: "1",
        pattern: r"(enable\s+(?:secret|password)\s+(?:(?:\d{1,2}|sha512)\s+)?)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 2. Line and legacy passwords typed 0 or 7.
    Rule {
        id: "2",
        pattern: r"(password\s+[07]\s+)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 2b. A line password with no type: `password cisco` under `line vty`. Only a
    // line that is the word and one value, so prose and the `Password:` prompt stay.
    Rule {
        id: "2b",
        pattern: r"(?m)^([ \t]*password[ \t]+)(?:[0-7][ \t]+)?[^\s\[]\S*[ \t]*$",
        replacement: "${1}[REDACTED]",
    },
    // 3. Local users.
    Rule {
        id: "3",
        pattern: r"(username\s+\S+\s+(?:(?:privilege|role)\s+\S+\s+)*(?:secret|password)\s+(?:(?:\d{1,2}|sha512)\s+)?)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 4. SNMP communities.
    Rule {
        id: "4",
        pattern: r"(snmp-server\s+community\s+)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 5. SNMPv3 authentication and privacy keys; the AES key length is not the key.
    Rule {
        id: "5",
        pattern: r"((?:auth|priv)\s+(?:md5|sha-?\d*|3?des|aes(?:-?\d+)?)(?:\s+(?:128|192|256))?\s+)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 6. TACACS+ and RADIUS keys.
    Rule {
        id: "6",
        pattern: r"((?:tacacs|radius)(?:-server)?\s+.*?key\s+(?:\d{1,2}\s+)?)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 7. IOS key chains.
    Rule {
        id: "7",
        pattern: r"(key-string\s+(?:(?:password|clear|encrypted)\s+)?(?:\d{1,2}\s+)?)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 8. Routing protocol keys: OSPF, IS-IS, BGP neighbors.
    Rule {
        id: "8",
        pattern: r"((?:ip\s+ospf|isis|neighbor\s+\S+)\s+(?:authentication-key|message-digest-key\s+\d+\s+md5|password)\s+(?:\d{1,2}\s+)?)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 8b. NTP authentication keys and IKE pre-shared keys on IOS.
    Rule {
        id: "8b",
        pattern: r"(ntp\s+authentication-key\s+\d+\s+(?:md5|sha-?\d*|cmac-aes-128)\s+)\S+",
        replacement: "${1}[REDACTED]",
    },
    Rule {
        id: "8c",
        pattern: r"(crypto\s+isakmp\s+key\s+(?:\d\s+)?)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 9. Junos, quoted or bare.
    Rule {
        id: "9a",
        pattern: r#"(secret\s+"?)(\$9\$[^"\s;]+)"#,
        replacement: "${1}[REDACTED]",
    },
    Rule {
        id: "9b",
        pattern: r#"(encrypted-password\s+"?)([^"\s;]+)"#,
        replacement: "${1}[REDACTED]",
    },
    Rule {
        id: "9c",
        pattern: r#"(authentication-key\s+")([^"]+)"#,
        replacement: "${1}[REDACTED]",
    },
    Rule {
        id: "9d",
        pattern: r#"(pre-shared-key\s+(?:ascii-text|hexadecimal)\s+")([^"]+)"#,
        replacement: "${1}[REDACTED]",
    },
    // 10. EOS secrets with a hash type.
    Rule {
        id: "10",
        pattern: r"(secret\s+(?:sha512|0|5|7)\s+)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 11. PAN-OS XML.
    Rule {
        id: "11a",
        pattern: r"(<password>)[^<]*(</password>)",
        replacement: "${1}[REDACTED]${2}",
    },
    Rule {
        id: "11b",
        pattern: r"(<key>)[^<]*(</key>)",
        replacement: "${1}[REDACTED]${2}",
    },
    // 12. PEM private keys and certificates; a block cut off before its END line
    // is redacted to the end of the text, because a partial key is still a key.
    Rule {
        id: "12a",
        pattern: r"-----BEGIN\s+[\w\s]*PRIVATE\s+KEY-----[\s\S]*?-----END\s+[\w\s]*PRIVATE\s+KEY-----",
        replacement: "[PRIVATE-KEY-REDACTED]",
    },
    Rule {
        id: "12b",
        pattern: r"-----BEGIN\s+[\w\s]*PRIVATE\s+KEY-----[\s\S]*",
        replacement: "[PRIVATE-KEY-REDACTED]",
    },
    Rule {
        id: "12c",
        pattern: r"-----BEGIN\s+CERTIFICATE-----[\s\S]*?-----END\s+CERTIFICATE-----",
        replacement: "[CERTIFICATE-REDACTED]",
    },
    // 13. API keys and bearer tokens with a long value.
    Rule {
        id: "13",
        pattern: r#"((?:api[_-]?key|api[_-]?token|bearer|access[_-]?token|auth[_-]?token)[ \t]*[=:][ \t]*)['"]?[A-Za-z0-9_\-/.]{20,}['"]?"#,
        replacement: "${1}[REDACTED]",
    },
    // 14. AWS access key ids and secret keys.
    Rule {
        id: "14a",
        pattern: r"\bAKIA[0-9A-Z]{16}\b",
        replacement: "[AWS-KEY-REDACTED]",
    },
    Rule {
        id: "14b",
        pattern: r"(aws_secret_access_key[ \t]*[=:][ \t]*)\S+",
        replacement: "${1}[REDACTED]",
    },
    // 15. Generic assignments.
    Rule {
        id: "15a",
        pattern: r"\b((?:password|passwd|pass|pwd)[ \t]*[=:][ \t]*)\S+",
        replacement: "${1}[REDACTED]",
    },
    Rule {
        id: "15b",
        pattern: r"\b((?:secret|shared[_-]?key|pre[_-]?shared[_-]?key)[ \t]*[=:][ \t]*)\S+",
        replacement: "${1}[REDACTED]",
    },
];

/// A compiled rule.
struct Compiled {
    regex: Regex,
    replacement: &'static str,
}

/// Every rule compiled once. A rule that does not compile fails
/// [`tests::every_rule_compiles`], not a user at run time.
static COMPILED: LazyLock<Vec<Compiled>> = LazyLock::new(|| {
    RULES
        .iter()
        .map(|rule| Compiled {
            regex: compile(rule),
            replacement: rule.replacement,
        })
        .collect()
});

fn compile(rule: &Rule) -> Regex {
    Regex::new(&format!("(?i){}", rule.pattern))
        .unwrap_or_else(|error| panic!("scrub rule {} does not compile: {error}", rule.id))
}

/// The text after scrubbing, and how many values were replaced.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scrubbed {
    /// The text with every credential value replaced.
    pub text: String,
    /// How many credential values were replaced.
    pub redactions: usize,
}

/// Replace every credential value in `input` with a marker.
///
/// A value already replaced by an earlier rule is not counted again.
#[must_use]
pub fn scrub_credentials(input: &str) -> Scrubbed {
    let mut text = input.to_owned();
    let mut redactions = 0;
    for rule in COMPILED.iter() {
        let replaced = rule.regex.replace_all(&text, |captures: &Captures<'_>| {
            let mut out = String::new();
            captures.expand(rule.replacement, &mut out);
            if out != captures[0] {
                redactions += 1;
            }
            out
        });
        if let std::borrow::Cow::Owned(changed) = replaced {
            text = changed;
        }
    }
    Scrubbed { text, redactions }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_compiles() {
        for rule in RULES {
            compile(rule);
        }
        assert_eq!(COMPILED.len(), RULES.len());
    }

    #[test]
    fn rule_ids_are_unique() {
        let mut ids: Vec<_> = RULES.iter().map(|rule| rule.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), RULES.len());
    }

    #[test]
    fn a_value_replaced_by_two_rules_counts_once() {
        let scrubbed = scrub_credentials("enable secret 5 $1$abcd$efgh");
        assert_eq!(scrubbed.text, "enable secret 5 [REDACTED]");
        assert_eq!(scrubbed.redactions, 1);
    }

    #[test]
    fn text_without_credentials_is_returned_unchanged() {
        let plain = "show ip route 10.0.0.0/8\nGateway of last resort is not set\n";
        assert_eq!(
            scrub_credentials(plain),
            Scrubbed {
                text: plain.to_owned(),
                redactions: 0
            }
        );
    }

    #[test]
    fn scrubbing_is_idempotent() {
        let once = scrub_credentials("snmp-server community hunter2 RO\npassword: abc");
        assert_eq!(scrub_credentials(&once.text).text, once.text);
        assert_eq!(scrub_credentials(&once.text).redactions, 0);
    }
}
