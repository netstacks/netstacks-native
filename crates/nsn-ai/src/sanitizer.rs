//! The sanitizer of `docs/03` §4: everything a provider is sent passes here.
//!
//! A [`Sanitizer`] holds the user's settings (optional rules, custom patterns,
//! allowlist) and the shared [`KnownSecrets`]. One request starts one
//! [`RequestSanitizer`], which owns the placeholder map for that request and
//! hands back [`Sanitized`] values, the only type a provider client accepts.
//!
//! Order, per text: rule 16 (known secrets), rules 1 to 15 (the credential
//! table), the optional rules, the custom patterns, and rule 16 once more as a
//! final sweep so nothing the earlier steps produced can carry a registered
//! secret. The allowlist applies only to the optional rules and custom patterns.

use std::fmt;

use serde_json::Value;

use crate::known::KnownSecrets;
use crate::optional::{Custom, MIN_TERM_LEN, Placeholders, Replacer, compile_custom};
use crate::scrub::{RULESET_VERSION, scrub_credentials};

/// A value that has passed the sanitizer.
///
/// Only this crate can build one: the field and the constructor are private, so
/// a provider client that takes `Sanitized<_>` cannot be handed raw text.
///
/// ```compile_fail
/// let raw = nsn_ai::Sanitized::new(String::from("enable secret 5 abc"));
/// ```
///
/// ```compile_fail
/// let raw = nsn_ai::Sanitized(String::from("enable secret 5 abc"));
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sanitized<T>(T);

impl<T> Sanitized<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self(value)
    }

    /// The sanitized value.
    #[must_use]
    pub const fn get(&self) -> &T {
        &self.0
    }

    /// Take the sanitized value out.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.0
    }
}

/// Which optional rules are on. All are off by default.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct OptionalRules {
    /// IPv4 addresses, with or without a prefix length.
    pub ipv4: bool,
    /// IPv6 addresses.
    pub ipv6: bool,
    /// MAC addresses: colon, dash and Cisco dotted.
    pub mac: bool,
    /// Host names: FQDNs, prompt host names, `hostname` lines and the open
    /// sessions' names.
    pub hostnames: bool,
    /// User names in `username` and Junos `login user` configuration.
    pub usernames: bool,
}

/// A user's own pattern: a name, a regex and a replacement (`$1` expands).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomPattern {
    /// The name shown on the settings page.
    pub name: String,
    /// The pattern, in the `regex` crate's syntax (linear time).
    pub regex: String,
    /// The replacement text.
    pub replacement: String,
}

/// The user's sanitizer settings.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SanitizerConfig {
    /// The optional rules that are on.
    pub optional: OptionalRules,
    /// Custom patterns, applied after the optional rules.
    pub custom: Vec<CustomPattern>,
    /// Strings that an optional rule or custom pattern must not replace: a match
    /// that contains one (case-insensitive) is kept. Never consulted by a
    /// mandatory rule.
    pub allowlist: Vec<String>,
}

/// A custom pattern that was refused, for the settings page to show.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomPatternError {
    /// The pattern's position in the settings.
    pub index: usize,
    /// The pattern's name.
    pub name: String,
    /// Why it was refused.
    pub reason: String,
}

impl fmt::Display for CustomPatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "custom pattern {:?}: {}", self.name, self.reason)
    }
}

impl std::error::Error for CustomPatternError {}

/// Check one custom pattern as the settings page edits it.
///
/// # Errors
/// Names why the pattern would be refused: empty, too long, a syntax error,
/// larger than the compile limit, or able to match the empty text.
pub fn check_custom_pattern(pattern: &CustomPattern) -> Result<(), String> {
    compile_custom(&pattern.regex, &pattern.replacement).map(|_| ())
}

/// What the assistant popover shows for one request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestStatus {
    /// [`RULESET_VERSION`] of the table that ran.
    pub rules_version: u32,
    /// Values replaced in this request, across every field.
    pub redactions: usize,
}

/// The sanitizer: settings plus the known secrets.
pub struct Sanitizer {
    optional: OptionalRules,
    custom: Vec<Custom>,
    allowlist: Vec<String>,
    known: KnownSecrets,
}

impl fmt::Debug for Sanitizer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sanitizer")
            .field("optional", &self.optional)
            .field("custom", &self.custom.len())
            .finish_non_exhaustive()
    }
}

impl Sanitizer {
    /// Build a sanitizer. It fails closed: when any custom pattern is refused,
    /// no sanitizer is built and every refusal is returned.
    ///
    /// # Errors
    /// One [`CustomPatternError`] per refused pattern.
    pub fn new(
        config: &SanitizerConfig,
        known: KnownSecrets,
    ) -> Result<Self, Vec<CustomPatternError>> {
        let mut custom = Vec::new();
        let mut errors = Vec::new();
        for (index, pattern) in config.custom.iter().enumerate() {
            match compile_custom(&pattern.regex, &pattern.replacement) {
                Ok(compiled) => custom.push(compiled),
                Err(reason) => errors.push(CustomPatternError {
                    index,
                    name: pattern.name.clone(),
                    reason,
                }),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(Self {
            optional: config.optional,
            custom,
            allowlist: config
                .allowlist
                .iter()
                .filter(|entry| !entry.is_empty())
                .map(|entry| entry.to_lowercase())
                .collect(),
            known,
        })
    }

    /// A sanitizer with only the mandatory rules.
    #[must_use]
    pub fn mandatory_only(known: KnownSecrets) -> Self {
        Self {
            optional: OptionalRules::default(),
            custom: Vec::new(),
            allowlist: Vec::new(),
            known,
        }
    }

    /// Start one request. `identity_terms` are the names of the open sessions
    /// (replaced when the host name rule is on); the placeholder map starts
    /// empty and is dropped with the returned value.
    #[must_use]
    pub fn begin(&self, identity_terms: &[String]) -> RequestSanitizer<'_> {
        let mut terms: Vec<String> = Vec::new();
        for term in identity_terms {
            let term = term.trim();
            if term.chars().count() >= MIN_TERM_LEN
                && !terms.iter().any(|t| t.eq_ignore_ascii_case(term))
            {
                terms.push(term.to_owned());
            }
        }
        RequestSanitizer {
            sanitizer: self,
            placeholders: Placeholders::default(),
            terms,
            redactions: 0,
        }
    }
}

/// One request's sanitizing run.
pub struct RequestSanitizer<'a> {
    sanitizer: &'a Sanitizer,
    placeholders: Placeholders,
    terms: Vec<String>,
    redactions: usize,
}

impl fmt::Debug for RequestSanitizer<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestSanitizer")
            .field("redactions", &self.redactions)
            .finish_non_exhaustive()
    }
}

impl RequestSanitizer<'_> {
    /// Sanitize one text: a message, terminal lines, profile or knowledge text,
    /// a history turn, a quick prompt.
    pub fn text(&mut self, text: &str) -> Sanitized<String> {
        let sanitizer = self.sanitizer;
        let (mut text, count) = sanitizer.known.redact(text);
        self.redactions += count;
        let scrubbed = scrub_credentials(&text);
        self.redactions += scrubbed.redactions;
        text = scrubbed.text;

        let optional = sanitizer.optional;
        let mut replacer = Replacer {
            allow: &sanitizer.allowlist,
            placeholders: &mut self.placeholders,
            redactions: &mut self.redactions,
        };
        if optional.hostnames {
            text = replacer.hostnames(&text, &mut self.terms, optional.usernames);
        }
        if optional.usernames {
            text = replacer.usernames(&text);
        }
        if optional.mac {
            text = replacer.mac(&text);
        }
        if optional.ipv6 {
            text = replacer.ipv6(&text);
        }
        if optional.ipv4 {
            text = replacer.ipv4(&text);
        }
        for custom in &sanitizer.custom {
            text = replacer.custom(&text, custom);
        }
        let (text, count) = sanitizer.known.redact(&text);
        self.redactions += count;
        Sanitized::new(text)
    }

    /// Sanitize a structured field: every string value and every object key.
    pub fn json(&mut self, value: &Value) -> Sanitized<Value> {
        Sanitized::new(self.walk(value))
    }

    fn walk(&mut self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.text(text).into_inner()),
            Value::Array(items) => Value::Array(items.iter().map(|v| self.walk(v)).collect()),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, v)| (self.text(key).into_inner(), self.walk(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// The status of the request so far.
    #[must_use]
    pub const fn status(&self) -> RequestStatus {
        RequestStatus {
            rules_version: RULESET_VERSION,
            redactions: self.redactions,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_on() -> SanitizerConfig {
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

    #[test]
    fn nothing_optional_is_on_by_default() {
        let sanitizer = Sanitizer::mandatory_only(KnownSecrets::new());
        let mut request = sanitizer.begin(&[]);
        let text = "core-rtr-01#show ip int br\nGi0/1 10.0.0.1 up 00:1a:2b:3c:4d:5e";
        assert_eq!(request.text(text).get(), text);
        assert_eq!(request.status().redactions, 0);
        assert_eq!(request.status().rules_version, RULESET_VERSION);
    }

    #[test]
    fn placeholders_are_stable_in_a_request_and_absent_from_the_next() {
        let sanitizer = Sanitizer::new(&all_on(), KnownSecrets::new()).unwrap();
        let mut one = sanitizer.begin(&[]);
        assert_eq!(one.text("peer 10.1.1.9").get(), "peer [IP-1]");
        assert_eq!(
            one.text("then 10.2.2.2 and 10.1.1.9").get(),
            "then [IP-2] and [IP-1]"
        );
        let mut two = sanitizer.begin(&[]);
        assert_eq!(two.text("only 10.2.2.2").get(), "only [IP-1]");
    }

    #[test]
    fn session_names_and_learned_prompt_names_are_replaced_everywhere() {
        let sanitizer = Sanitizer::new(&all_on(), KnownSecrets::new()).unwrap();
        let mut request = sanitizer.begin(&["Lab Core".to_owned(), "edge-sw-7".to_owned()]);
        let out = request
            .text("lab core: edge-sw-7 is up\ncore-rtr-01#show version\nrebooted core-rtr-01");
        assert_eq!(
            out.get(),
            "[HOST-2]: [HOST-3] is up\n[HOST-1]#show version\nrebooted [HOST-1]"
        );
    }

    #[test]
    fn the_allowlist_keeps_optional_matches() {
        let config = SanitizerConfig {
            allowlist: vec!["8.8.8.8".to_owned(), String::new()],
            ..all_on()
        };
        let sanitizer = Sanitizer::new(&config, KnownSecrets::new()).unwrap();
        let out = sanitizer.begin(&[]).text("dns 8.8.8.8 and 10.0.0.1");
        assert_eq!(out.get(), "dns 8.8.8.8 and [IP-1]");
    }

    #[test]
    fn the_allowlist_never_defeats_a_mandatory_rule() {
        let known = KnownSecrets::new();
        assert!(known.register("s", "Hunter2-pass"));
        let config = SanitizerConfig {
            allowlist: vec![
                "secret".to_owned(),
                "hunter2".to_owned(),
                "snmp-server".to_owned(),
                "redacted".to_owned(),
            ],
            ..all_on()
        };
        let sanitizer = Sanitizer::new(&config, known).unwrap();
        let out = sanitizer
            .begin(&[])
            .text("enable secret 5 abc123\nsnmp-server community Tr0ub4dor RO\necho Hunter2-pass");
        assert_eq!(
            out.get(),
            "enable secret 5 [REDACTED]\nsnmp-server community [REDACTED] RO\necho [REDACTED]"
        );
    }

    #[test]
    fn a_custom_pattern_replaces_and_expands() {
        let config = SanitizerConfig {
            custom: vec![CustomPattern {
                name: "tickets".to_owned(),
                regex: r"CHG-(\d+)".to_owned(),
                replacement: "[CHANGE-$1]".to_owned(),
            }],
            ..SanitizerConfig::default()
        };
        let sanitizer = Sanitizer::new(&config, KnownSecrets::new()).unwrap();
        let mut request = sanitizer.begin(&[]);
        assert_eq!(request.text("see CHG-4412").get(), "see [CHANGE-4412]");
        assert_eq!(request.status().redactions, 1);
    }

    #[test]
    fn a_bad_custom_pattern_fails_closed_with_every_error() {
        let bad = |name: &str, regex: &str| CustomPattern {
            name: name.to_owned(),
            regex: regex.to_owned(),
            replacement: "x".to_owned(),
        };
        let config = SanitizerConfig {
            custom: vec![bad("a", "(open"), bad("b", "fine"), bad("c", "z*")],
            ..SanitizerConfig::default()
        };
        let errors = Sanitizer::new(&config, KnownSecrets::new()).unwrap_err();
        assert_eq!(errors.iter().map(|e| e.index).collect::<Vec<_>>(), [0, 2]);
        assert!(check_custom_pattern(&bad("b", "fine")).is_ok());
        assert!(check_custom_pattern(&bad("a", "(open")).is_err());
    }

    #[test]
    fn a_custom_pattern_cannot_alter_a_mandatory_marker() {
        let config = SanitizerConfig {
            custom: vec![CustomPattern {
                name: "everything".to_owned(),
                regex: r"\S+".to_owned(),
                replacement: "X".to_owned(),
            }],
            ..SanitizerConfig::default()
        };
        let sanitizer = Sanitizer::new(&config, KnownSecrets::new()).unwrap();
        let out = sanitizer.begin(&[]).text("enable secret 5 abc123");
        assert!(out.get().contains("[REDACTED]"), "{}", out.get());
        assert!(!out.get().contains("abc123"));
    }

    #[test]
    fn json_fields_are_sanitized_including_keys() {
        let sanitizer = Sanitizer::new(&all_on(), KnownSecrets::new()).unwrap();
        let mut request = sanitizer.begin(&[]);
        let value = serde_json::json!({
            "10.0.0.1": ["password=abc", {"note": "gw 10.0.0.1"}],
            "n": 3
        });
        let out = request.json(&value).into_inner();
        assert_eq!(
            out,
            serde_json::json!({"[IP-1]": ["password=[REDACTED]", {"note": "gw [IP-1]"}], "n": 3})
        );
    }
}
