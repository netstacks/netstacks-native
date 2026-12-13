//! The optional rules of `docs/03` §4.3, and the custom patterns.
//!
//! Optional rules are off by default and switched on per user. Each replaces a
//! network identifier with a placeholder that is stable inside one request
//! (`[IP-1]`, `[HOST-2]`), so the model can still say "the first address". The
//! map from value to placeholder lives in a [`Placeholders`] that the request
//! owns and drops; it is never stored.
//!
//! Two limits keep the mandatory rules above these. A match that overlaps a
//! mandatory marker (`[REDACTED]` and the other three) is left alone, so text a
//! mandatory rule replaced is never touched again. And the allowlist is checked
//! here only: a mandatory rule never consults it.

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::ops::Range;
use std::sync::LazyLock;

use regex::{Captures, Regex, RegexBuilder};

/// What a placeholder stands for.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Kind {
    Ipv4,
    Ipv6,
    Mac,
    Host,
    User,
}

impl Kind {
    const fn label(self) -> &'static str {
        match self {
            Self::Ipv4 => "IP",
            Self::Ipv6 => "IPV6",
            Self::Mac => "MAC",
            Self::Host => "HOST",
            Self::User => "USER",
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// The value to placeholder map of one request.
#[derive(Default)]
pub(crate) struct Placeholders {
    seen: HashMap<(Kind, String), usize>,
    counters: [usize; 5],
}

impl Placeholders {
    /// The placeholder for `key` (already normalised), numbered from 1 per kind
    /// in order of first appearance.
    fn get(&mut self, kind: Kind, key: &str) -> String {
        let counter = &mut self.counters[kind.index()];
        let number = *self.seen.entry((kind, key.to_owned())).or_insert_with(|| {
            *counter += 1;
            *counter
        });
        format!("[{}-{number}]", kind.label())
    }
}

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern)
        .unwrap_or_else(|error| panic!("optional rule {pattern} does not compile: {error}"))
}

/// The four mandatory markers; text matching one is never touched again.
static MARKERS: LazyLock<Regex> = LazyLock::new(|| {
    compile(r"\[(?:REDACTED|PRIVATE-KEY-REDACTED|CERTIFICATE-REDACTED|AWS-KEY-REDACTED)\]")
});

static IPV4: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"\b((?:(?:25[0-5]|2[0-4]\d|[01]?\d\d?)\.){3}(?:25[0-5]|2[0-4]\d|[01]?\d\d?))(/\d{1,2})?\b",
    )
});
static IPV6: LazyLock<Regex> = LazyLock::new(|| compile(r"[0-9A-Fa-f:.]{3,}"));
static MAC: LazyLock<Regex> = LazyLock::new(|| {
    compile(r"(?i)\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b|\b(?:[0-9a-f]{4}\.){2}[0-9a-f]{4}\b")
});
static FQDN: LazyLock<Regex> =
    LazyLock::new(|| compile(r"\b([A-Za-z][A-Za-z0-9-]*(?:\.[A-Za-z][A-Za-z0-9-]*){2,})\b"));
/// A prompt: `router1#`, `core-rtr-01(config)#`, `admin@mx1>`, at the start of a
/// line and followed by a space, a letter or the end of the line, so route codes such as
/// `K>*` and a quoted `a>b` are left alone.
static PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?m)^(RP/\d+/[A-Za-z0-9]+/CPU\d+:)?(?:([A-Za-z0-9_.-]+)@)?([A-Za-z][A-Za-z0-9_.-]+)(\([A-Za-z0-9_./-]*\))?([#>])([ \t]|$|[A-Za-z])",
    )
});
/// Configuration lines that name the device.
static HOSTNAME_LINE: LazyLock<Regex> = LazyLock::new(|| {
    compile(r"(?im)^([ \t]*(?:hostname|(?:set\s+system\s+)?host-name)[ \t]+)([A-Za-z0-9_.-]+)")
});
/// Configuration lines that name a local user.
static USER_LINES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        compile(
            r"(?im)^([ \t]*(?:username|(?:set\s+system\s+)?login[ \t]+user)[ \t]+)([A-Za-z0-9_.@-]+)",
        ),
        compile(r"(?im)^([ \t]*user[ \t]+)([A-Za-z0-9_.@-]+)([ \t]*\{)"),
    ]
});

/// Words that follow `username` in prose, not in configuration.
const NOT_USER_NAMES: &[&str] = &[
    "is", "are", "was", "and", "or", "the", "to", "must", "can", "not", "field", "for", "will",
    "should", "has", "in", "of", "a", "an", "cannot", "required", "invalid",
];

/// File extensions that a dotted name ending in one is not a host name for.
const FILE_EXTENSIONS: &[&str] = &[
    "txt", "cfg", "conf", "bin", "log", "py", "rs", "json", "xml", "yaml", "yml", "csv", "pdf",
    "tgz", "gz", "zip", "tar", "md", "sh", "bak", "img", "pkg", "html", "js",
];

/// The compile limits of a custom pattern (`docs/01` §6.8).
pub(crate) const CUSTOM_SIZE_LIMIT: usize = 256 * 1024;
pub(crate) const CUSTOM_DFA_LIMIT: usize = 1024 * 1024;
pub(crate) const CUSTOM_NEST_LIMIT: u32 = 50;
pub(crate) const CUSTOM_MAX_LEN: usize = 1024;

/// A custom pattern that compiled.
pub(crate) struct Custom {
    pub regex: Regex,
    pub replacement: String,
}

/// Why a custom pattern was refused.
pub(crate) fn compile_custom(pattern: &str, replacement: &str) -> Result<Custom, String> {
    if pattern.is_empty() {
        return Err("the pattern is empty".to_owned());
    }
    if pattern.len() > CUSTOM_MAX_LEN {
        return Err(format!(
            "the pattern is longer than {CUSTOM_MAX_LEN} characters"
        ));
    }
    let regex = RegexBuilder::new(pattern)
        .size_limit(CUSTOM_SIZE_LIMIT)
        .dfa_size_limit(CUSTOM_DFA_LIMIT)
        .nest_limit(CUSTOM_NEST_LIMIT)
        .build()
        .map_err(|error| match error {
            regex::Error::CompiledTooBig(_) => "the pattern is too large".to_owned(),
            other => other
                .to_string()
                .lines()
                .last()
                .unwrap_or("invalid")
                .trim()
                .to_owned(),
        })?;
    if regex.is_match("") {
        return Err("the pattern matches the empty text".to_owned());
    }
    Ok(Custom {
        regex,
        replacement: replacement.to_owned(),
    })
}

/// Applies optional rules over text for one request.
pub(crate) struct Replacer<'a> {
    pub allow: &'a [String],
    pub placeholders: &'a mut Placeholders,
    pub redactions: &'a mut usize,
}

impl Replacer<'_> {
    fn allowed(&self, matched: &str) -> bool {
        let lower = matched.to_lowercase();
        self.allow
            .iter()
            .any(|entry| lower.contains(entry.as_str()))
    }

    /// Replace the matches of `re` for which `f` returns text, leaving matches
    /// that overlap a mandatory marker alone.
    fn replace(
        &mut self,
        text: &str,
        re: &Regex,
        f: &mut dyn FnMut(&mut Self, &Captures<'_>, &str) -> Option<String>,
    ) -> String {
        let protected: Vec<Range<usize>> = MARKERS.find_iter(text).map(|m| m.range()).collect();
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for caps in re.captures_iter(text) {
            let Some(whole) = caps.get(0) else { continue };
            if protected
                .iter()
                .any(|p| p.start < whole.end() && whole.start() < p.end)
                || self.allowed(whole.as_str())
            {
                continue;
            }
            if let Some(replacement) = f(self, &caps, text) {
                out.push_str(&text[last..whole.start()]);
                out.push_str(&replacement);
                last = whole.end();
                *self.redactions += 1;
            }
        }
        out.push_str(&text[last..]);
        out
    }

    pub fn ipv4(&mut self, text: &str) -> String {
        self.replace(text, &IPV4, &mut |this, caps, text| {
            let whole = caps.get(0)?;
            let address: Ipv4Addr = caps[1].parse().ok()?;
            let bits = u32::from(address);
            let inverse = !bits;
            // Netmasks and wildcard masks name no device.
            if inverse & inverse.wrapping_add(1) == 0 || bits & bits.wrapping_add(1) == 0 {
                return None;
            }
            if dotted_to_digit(text, whole.start(), whole.end()) {
                return None;
            }
            let placeholder = this.placeholders.get(Kind::Ipv4, &address.to_string());
            Some(format!(
                "{placeholder}{}",
                caps.get(2).map_or("", |m| m.as_str())
            ))
        })
    }

    pub fn ipv6(&mut self, text: &str) -> String {
        self.replace(text, &IPV6, &mut |this, caps, text| {
            let whole = caps.get(0)?;
            if touches_word(text, whole.start(), whole.end()) {
                return None;
            }
            let mut candidate = whole.as_str();
            loop {
                if let Ok(address) = candidate.parse::<Ipv6Addr>() {
                    let placeholder = this.placeholders.get(Kind::Ipv6, &address.to_string());
                    return Some(format!(
                        "{placeholder}{}",
                        &whole.as_str()[candidate.len()..]
                    ));
                }
                candidate = candidate.strip_suffix(['.', ':'])?;
            }
        })
    }

    pub fn mac(&mut self, text: &str) -> String {
        self.replace(text, &MAC, &mut |this, caps, text| {
            let whole = caps.get(0)?;
            let before = text[..whole.start()].chars().next_back();
            let after = text[whole.end()..].chars().next();
            if matches!(before, Some(':' | '-' | '.')) || matches!(after, Some(':' | '-')) {
                return None;
            }
            let key: String = whole
                .as_str()
                .chars()
                .filter(char::is_ascii_hexdigit)
                .map(|c| c.to_ascii_lowercase())
                .collect();
            Some(this.placeholders.get(Kind::Mac, &key))
        })
    }

    pub fn usernames(&mut self, text: &str) -> String {
        let mut text = text.to_owned();
        for re in USER_LINES.iter() {
            text = self.replace(&text, re, &mut |this, caps, _| {
                if NOT_USER_NAMES.contains(&caps[2].to_lowercase().as_str()) {
                    return None;
                }
                let placeholder = this.placeholders.get(Kind::User, &caps[2].to_lowercase());
                Some(format!(
                    "{}{placeholder}{}",
                    &caps[1],
                    caps.get(3).map_or("", |m| m.as_str())
                ))
            });
        }
        text
    }

    /// Host names: dotted names, prompts, `hostname` lines and `terms` (the
    /// open sessions' names and every name learned from a line or prompt of
    /// this request).
    pub fn hostnames(&mut self, text: &str, terms: &mut Vec<String>, usernames: bool) -> String {
        learn_names(text, terms);
        let text = self.replace(text, &FQDN, &mut |this, caps, _| {
            let name = &caps[1];
            let last = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if FILE_EXTENSIONS.contains(&last.as_str()) {
                return None;
            }
            Some(this.placeholders.get(Kind::Host, &name.to_lowercase()))
        });
        let text = self.replace(&text, &PROMPT, &mut |this, caps, _| {
            let host = this.placeholders.get(Kind::Host, &caps[3].to_lowercase());
            let user = match caps.get(2) {
                Some(user) if usernames => format!(
                    "{}@",
                    this.placeholders
                        .get(Kind::User, &user.as_str().to_lowercase())
                ),
                Some(user) => format!("{}@", user.as_str()),
                None => String::new(),
            };
            Some(format!(
                "{}{user}{host}{}{}{}",
                caps.get(1).map_or("", |m| m.as_str()),
                caps.get(4).map_or("", |m| m.as_str()),
                &caps[5],
                &caps[6]
            ))
        });
        let text = self.replace(&text, &HOSTNAME_LINE, &mut |this, caps, _| {
            let placeholder = this.placeholders.get(Kind::Host, &caps[2].to_lowercase());
            Some(format!("{}{placeholder}", &caps[1]))
        });
        self.terms(&text, terms)
    }

    /// Replace each known name where it stands alone.
    fn terms(&mut self, text: &str, terms: &[String]) -> String {
        if terms.is_empty() {
            return text.to_owned();
        }
        let mut sorted: Vec<&String> = terms.iter().collect();
        sorted.sort_by_key(|term| std::cmp::Reverse(term.len()));
        let pattern = format!(
            "(?i)(?:{})",
            sorted
                .iter()
                .map(|term| regex::escape(term))
                .collect::<Vec<_>>()
                .join("|")
        );
        let Ok(re) = RegexBuilder::new(&pattern)
            .size_limit(CUSTOM_SIZE_LIMIT * 4)
            .build()
        else {
            return text.to_owned();
        };
        self.replace(text, &re, &mut |this, caps, text| {
            let whole = caps.get(0)?;
            let name_char = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
            if text[..whole.start()]
                .chars()
                .next_back()
                .is_some_and(name_char)
                || text[whole.end()..].chars().next().is_some_and(name_char)
            {
                return None;
            }
            Some(
                this.placeholders
                    .get(Kind::Host, &whole.as_str().to_lowercase()),
            )
        })
    }

    /// Apply one custom pattern.
    pub fn custom(&mut self, text: &str, custom: &Custom) -> String {
        self.replace(text, &custom.regex, &mut |_, caps, _| {
            let mut out = String::new();
            caps.expand(&custom.replacement, &mut out);
            Some(out)
        })
    }
}

/// Add the names that `hostname` lines and prompts in `text` reveal to `terms`,
/// so a bare mention elsewhere in the request is replaced too.
fn learn_names(text: &str, terms: &mut Vec<String>) {
    let mut names: Vec<String> = HOSTNAME_LINE
        .captures_iter(text)
        .map(|caps| caps[2].to_owned())
        .collect();
    names.extend(PROMPT.captures_iter(text).map(|caps| caps[3].to_owned()));
    let known: HashSet<String> = terms.iter().map(|t| t.to_lowercase()).collect();
    for name in names {
        if name.len() >= MIN_TERM_LEN && !known.contains(&name.to_lowercase()) {
            terms.push(name);
        }
    }
}

/// The shortest name replaced where it stands alone.
pub(crate) const MIN_TERM_LEN: usize = 3;

/// An address that is a piece of a longer dotted number (`1.2.3.4.5`).
fn dotted_to_digit(text: &str, start: usize, end: usize) -> bool {
    let mut before = text[..start].chars().rev();
    let mut after = text[end..].chars();
    let joined_before =
        before.next() == Some('.') && before.next().is_some_and(|c| c.is_ascii_digit());
    let joined_after =
        after.next() == Some('.') && after.next().is_some_and(|c| c.is_ascii_digit());
    joined_before || joined_after
}

/// Whether a word character stands against either end of `start..end`.
fn touches_word(text: &str, start: usize, end: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text[..start].chars().next_back().is_some_and(word)
        || text[end..].chars().next().is_some_and(word)
}

#[cfg(test)]
#[allow(clippy::redundant_closure_for_method_calls)]
mod tests {
    use super::*;

    fn run(text: &str, f: impl FnOnce(&mut Replacer<'_>, &str) -> String) -> (String, usize) {
        let mut placeholders = Placeholders::default();
        let mut redactions = 0;
        let out = f(
            &mut Replacer {
                allow: &[],
                placeholders: &mut placeholders,
                redactions: &mut redactions,
            },
            text,
        );
        (out, redactions)
    }

    #[test]
    fn placeholders_are_stable_within_a_request_and_numbered_per_kind() {
        let (out, n) = run("10.0.0.1 10.0.0.2 10.0.0.1/24", |r, t| r.ipv4(t));
        assert_eq!(out, "[IP-1] [IP-2] [IP-1]/24");
        assert_eq!(n, 3);
    }

    #[test]
    fn masks_and_dotted_versions_are_not_addresses() {
        let text = "ip address 255.255.255.0 0.0.0.255 0.0.0.0 version 1.2.3.4.5";
        assert_eq!(run(text, |r, t| r.ipv4(t)).0, text);
    }

    #[test]
    fn ipv6_needs_a_real_address() {
        let (out, _) = run(
            "nbr fe80::1%Gi0/1, 2001:db8::/32 at 12:30:45 std::fmt",
            |r, t| r.ipv6(t),
        );
        assert_eq!(out, "nbr [IPV6-1]%Gi0/1, [IPV6-2]/32 at 12:30:45 std::fmt");
    }

    #[test]
    fn one_mac_in_three_notations_is_one_placeholder() {
        let (out, _) = run(
            "00:1a:2b:3c:4d:5e 001a.2b3c.4d5e 00-1A-2B-3C-4D-5E",
            |r, t| r.mac(t),
        );
        assert_eq!(out, "[MAC-1] [MAC-1] [MAC-1]");
    }

    #[test]
    fn a_custom_pattern_with_a_bad_regex_is_an_error_not_a_panic() {
        assert!(compile_custom("(unclosed", "x").is_err());
        assert!(compile_custom("", "x").is_err());
        assert!(compile_custom("a*", "x").is_err());
        assert!(compile_custom(&"a?".repeat(CUSTOM_MAX_LEN), "x").is_err());
        assert!(compile_custom(r"(\w{100}){100}", "x").is_err());
        assert!(compile_custom(r"ACME-\d+", "[TICKET]").is_ok());
    }
}
