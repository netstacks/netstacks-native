//! Rule 16 of `docs/03` §4.3: the known-secret match.
//!
//! The runtime registers every secret it resolves for an open session (a
//! password, a key passphrase, a community, an API key) under the owner that
//! needed it, and releases the owner when the session closes or the vault
//! locks. [`KnownSecrets::redact`] then replaces those exact byte strings in any
//! text, whatever a rule table does or does not know, so a password echoed by a
//! misconfigured device never leaves the process.
//!
//! A device echo can change a secret in three common ways, and each is matched:
//! a line wrap in the middle (`\r\n`, `\n` or `\r`, or the same written as
//! escapes inside a JSON string), a trailing CR (the secret is found with the CR
//! left outside it), and JSON escaping (quotes, backslashes, control characters,
//! `\/`, and `\uXXXX` for non-ASCII). Matching is case-sensitive and byte for
//! byte on the UTF-8 text.
//!
//! Every stored byte, including the pre-computed variants, is [`Zeroizing`].
//! Nothing prints a secret: [`KnownSecrets`]'s `Debug` shows a count.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use zeroize::Zeroizing;

/// What a known secret is replaced with.
pub(crate) const MARKER: &str = "[REDACTED]";

/// A secret shorter than this many bytes is not registered: it would redact
/// ordinary words and tell the model nothing about the secret.
pub const MIN_SECRET_LEN: usize = 4;

type Token = Zeroizing<Vec<u8>>;

/// One spelling of a secret: the tokens a wrap may fall between.
struct Variant {
    tokens: Vec<Token>,
    len: usize,
}

struct Entry {
    variants: Vec<Variant>,
}

/// The set of secrets the open sessions hold, shared by every clone.
#[derive(Clone, Default)]
pub struct KnownSecrets {
    owners: Arc<Mutex<HashMap<String, Vec<Entry>>>>,
}

impl fmt::Debug for KnownSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnownSecrets")
            .field("owners", &self.lock().len())
            .finish_non_exhaustive()
    }
}

impl KnownSecrets {
    /// An empty set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Vec<Entry>>> {
        self.owners.lock().unwrap_or_else(PoisonError::into_inner)
    }
    #[must_use]
    /// Register `secret` for `owner` (a session id, for example). Returns
    /// `false`, and stores nothing, when the secret is shorter than
    /// [`MIN_SECRET_LEN`] bytes.
    pub fn register(&self, owner: &str, secret: &str) -> bool {
        if secret.len() < MIN_SECRET_LEN {
            return false;
        }
        let entry = Entry {
            variants: variants(secret),
        };
        self.lock().entry(owner.to_owned()).or_default().push(entry);
        true
    }

    /// Forget every secret registered for `owner` (the session closed).
    pub fn release(&self, owner: &str) {
        self.lock().remove(owner);
    }

    /// Forget every secret (the vault locked).
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// How many secrets are registered, across owners.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().values().map(Vec::len).sum()
    }

    /// Whether no secret is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Replace every occurrence of every registered secret in `text` and say how
    /// many were replaced. Longer secrets win over shorter ones that they
    /// contain.
    #[must_use]
    pub fn redact(&self, text: &str) -> (String, usize) {
        let guard = self.lock();
        let mut variants: Vec<&Variant> = guard
            .values()
            .flatten()
            .flat_map(|entry| entry.variants.iter())
            .collect();
        if variants.is_empty() {
            return (text.to_owned(), 0);
        }
        variants.sort_by_key(|variant| Reverse(variant.len));
        let mut first = [false; 256];
        for variant in &variants {
            if let Some(byte) = variant.tokens.first().and_then(|t| t.first()) {
                first[usize::from(*byte)] = true;
            }
        }
        let bytes = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let (mut last, mut at, mut count) = (0, 0, 0);
        while at < bytes.len() {
            if first[usize::from(bytes[at])]
                && let Some(end) = variants
                    .iter()
                    .find_map(|variant| match_at(bytes, at, variant))
            {
                out.push_str(&text[last..at]);
                out.push_str(MARKER);
                count += 1;
                at = end;
                last = end;
            } else {
                at += 1;
            }
        }
        out.push_str(&text[last..]);
        (out, count)
    }
}

/// How far a line break at `at` reaches, if there is one: a real break, or the
/// same written as escapes inside a JSON string.
fn gap(bytes: &[u8], at: usize) -> Option<usize> {
    const BREAKS: [&[u8]; 6] = [b"\r\n", b"\n", b"\r", b"\\r\\n", b"\\n", b"\\r"];
    let mut end = at;
    let mut found = false;
    while let Some(next) = BREAKS
        .iter()
        .find(|b| bytes[end..].starts_with(b))
        .map(|b| end + b.len())
    {
        end = next;
        found = true;
    }
    found.then_some(end)
}

/// Whether `variant` matches at `start`, and where it ends.
fn match_at(bytes: &[u8], start: usize, variant: &Variant) -> Option<usize> {
    let mut at = start;
    for (index, token) in variant.tokens.iter().enumerate() {
        if index > 0 && !bytes[at..].starts_with(token) {
            at = gap(bytes, at)?;
        }
        if !bytes[at..].starts_with(token) {
            return None;
        }
        at += token.len();
    }
    Some(at)
}

/// How a character is written in a JSON string.
#[derive(Clone, Copy)]
struct Json {
    ascii_only: bool,
    escape_slash: bool,
}

fn json_token(c: char, how: Json) -> Vec<u8> {
    let text = match c {
        '"' => "\\\"".to_owned(),
        '\\' => "\\\\".to_owned(),
        '\n' => "\\n".to_owned(),
        '\r' => "\\r".to_owned(),
        '\t' => "\\t".to_owned(),
        '\u{8}' => "\\b".to_owned(),
        '\u{c}' => "\\f".to_owned(),
        '/' if how.escape_slash => "\\/".to_owned(),
        c if u32::from(c) < 0x20 || (how.ascii_only && !c.is_ascii()) => {
            let mut units = [0u16; 2];
            c.encode_utf16(&mut units)
                .iter()
                .map(|unit| format!("\\u{unit:04x}"))
                .collect::<Vec<_>>()
                .concat()
        }
        c => c.to_string(),
    };
    text.into_bytes()
}

/// The spellings of `secret` worth matching, longest first is not needed here:
/// [`KnownSecrets::redact`] sorts across all of them.
fn variants(secret: &str) -> Vec<Variant> {
    let mut all: Vec<Vec<Vec<u8>>> =
        vec![secret.chars().map(|c| c.to_string().into_bytes()).collect()];
    for ascii_only in [false, true] {
        for escape_slash in [false, true] {
            let how = Json {
                ascii_only,
                escape_slash,
            };
            let tokens: Vec<Vec<u8>> = secret.chars().map(|c| json_token(c, how)).collect();
            if !all.contains(&tokens) {
                all.push(tokens);
            }
        }
    }
    all.into_iter()
        .map(|tokens| Variant {
            len: tokens.iter().map(Vec::len).sum(),
            tokens: tokens.into_iter().map(Zeroizing::new).collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(secrets: &[&str]) -> KnownSecrets {
        let known = KnownSecrets::new();
        for secret in secrets {
            assert!(known.register("session-1", secret));
        }
        known
    }

    #[test]
    fn an_echoed_password_is_replaced() {
        let (text, count) = known(&["Tr0ub4dor&3"]).redact("login: admin\nPassword: Tr0ub4dor&3\n");
        assert_eq!(text, "login: admin\nPassword: [REDACTED]\n");
        assert_eq!(count, 1);
    }

    #[test]
    fn a_trailing_cr_stays_outside_the_secret() {
        let (text, _) = known(&["hunter22"]).redact("hunter22\r\n");
        assert_eq!(text, "[REDACTED]\r\n");
    }

    #[test]
    fn a_secret_split_by_a_line_wrap_is_replaced() {
        let known = known(&["correct-horse-battery"]);
        for wrapped in [
            "correct-ho\r\nrse-battery",
            "correct-ho\nrse-battery",
            "correct-horse-b\rattery",
            "c\r\norrect-horse-battery",
            "correct-horse-batter\r\ny",
            "correct-ho\\r\\nrse-battery",
            "correct-ho\\nrse-battery",
        ] {
            let (text, count) = known.redact(&format!("x {wrapped} y"));
            assert_eq!(text, "x [REDACTED] y", "{wrapped:?}");
            assert_eq!(count, 1);
        }
    }

    #[test]
    fn a_secret_inside_a_json_string_is_replaced() {
        let secret = "pa\"ss\\wor/d\tü";
        let known = known(&[secret]);
        let minimal = serde_json::to_string(secret).unwrap();
        for form in [
            minimal[1..minimal.len() - 1].to_owned(),
            minimal[1..minimal.len() - 1].replace('/', "\\/"),
            "pa\\\"ss\\\\wor/d\\t\\u00fc".to_owned(),
            "pa\\\"ss\\\\wor\\/d\\t\\u00fc".to_owned(),
            secret.to_owned(),
        ] {
            let (text, count) = known.redact(&format!("{{\"m\":\"{form}\"}}"));
            assert_eq!(text, "{\"m\":\"[REDACTED]\"}", "{form}");
            assert_eq!(count, 1);
        }
    }

    #[test]
    fn a_json_secret_split_by_an_escaped_wrap_is_replaced() {
        let (text, _) = known(&["abc\"defgh"]).redact("a\\r\\nbc\\\"de\\nfgh");
        assert_eq!(text, "[REDACTED]");
    }

    #[test]
    fn the_longer_secret_wins() {
        let (text, count) = known(&["pass", "password1"]).redact("password1 pass");
        assert_eq!(text, "[REDACTED] [REDACTED]");
        assert_eq!(count, 2);
    }

    #[test]
    fn a_secret_that_is_too_short_is_not_registered() {
        let known = KnownSecrets::new();
        assert!(!known.register("s", "abc"));
        assert!(known.is_empty());
    }

    #[test]
    fn release_and_clear_forget_secrets() {
        let known = KnownSecrets::new();
        assert!(known.register("a", "secret-one"));
        assert!(known.register("b", "secret-two"));
        assert!(known.register("b", "secret-three"));
        assert_eq!(known.len(), 3);
        known.release("b");
        assert_eq!(
            known.redact("secret-two secret-one").0,
            "secret-two [REDACTED]"
        );
        known.clear();
        assert!(known.is_empty());
        assert_eq!(known.redact("secret-one").0, "secret-one");
    }

    #[test]
    fn a_clone_shares_the_set() {
        let known = KnownSecrets::new();
        let other = known.clone();
        assert!(known.register("a", "secret-one"));
        assert_eq!(other.redact("secret-one").1, 1);
    }

    #[test]
    fn debug_never_shows_a_secret() {
        let known = known(&["very-secret-value"]);
        let shown = format!("{known:?}");
        assert!(!shown.contains("very-secret"));
    }
}
