//! AI provider clients, sanitization, classification, and conversation adapters.
//!
//! Today this crate holds the sanitizer (`docs/03` §4): the credentials-only
//! scrubber [`scrub_credentials`] (rules 1 to 15, also used by clipboard history
//! before storage), the known-secret match ([`KnownSecrets`], rule 16), the
//! optional network-identifier rules, custom patterns and the allowlist, and
//! [`Sanitized`], the type a provider client accepts instead of a raw string.
//! [`provider`] holds the provider clients (M3-T2): [`Provider`], [`HttpProvider`]
//! and the streaming types. The read-only classifier arrives with the assistant.

#![forbid(unsafe_code)]

mod known;
mod optional;
mod provider;
mod sanitizer;
mod scrub;

pub use known::{KnownSecrets, MIN_SECRET_LEN};
pub use provider::{
    CancelHandle, ConfigError, Encryption, EventStream, HostedKind, HttpProvider, ModelInfo,
    Options, PROPOSE_COMMAND_TOOL, Provider, ProviderConfig, ProviderError, ProviderEvent,
    ProviderKind, RawProposal, Role, SanitizedMessage, SanitizedRequest, SelfHostedKind,
    TimeoutPhase, Timeouts, Usage,
};
pub use sanitizer::{
    CustomPattern, CustomPatternError, OptionalRules, RequestSanitizer, RequestStatus, Sanitized,
    Sanitizer, SanitizerConfig, check_custom_pattern,
};
pub use scrub::{RULESET_VERSION, Scrubbed, scrub_credentials};
