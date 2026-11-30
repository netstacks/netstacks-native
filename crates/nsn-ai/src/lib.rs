//! AI provider clients, sanitization, classification, and conversation adapters.
//!
//! Today this crate holds one slice of the sanitizer: [`scrub_credentials`], the
//! credentials-only scrubber that clipboard history uses before storage
//! (`docs/03` §3). The providers, the full sanitizer and the read-only
//! classifier arrive with the assistant.

#![forbid(unsafe_code)]

mod scrub;

pub use scrub::{RULESET_VERSION, Scrubbed, scrub_credentials};
