//! AI provider clients, sanitization, classification, and conversation adapters.
//!
//! Today this crate holds the sanitizer (`docs/03` §4): the credentials-only
//! scrubber [`scrub_credentials`] (rules 1 to 15, also used by clipboard history
//! before storage), the known-secret match ([`KnownSecrets`], rule 16), the
//! optional network-identifier rules, custom patterns and the allowlist, and
//! [`Sanitized`], the type a provider client accepts instead of a raw string.
//! The providers and the read-only classifier arrive with the assistant.

#![forbid(unsafe_code)]

mod known;
mod optional;
mod sanitizer;
mod scrub;

pub use known::{KnownSecrets, MIN_SECRET_LEN};
pub use sanitizer::{
    CustomPattern, CustomPatternError, OptionalRules, RequestSanitizer, RequestStatus, Sanitized,
    Sanitizer, SanitizerConfig, check_custom_pattern,
};
pub use scrub::{RULESET_VERSION, Scrubbed, scrub_credentials};
