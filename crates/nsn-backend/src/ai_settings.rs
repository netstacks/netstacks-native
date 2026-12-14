//! The assistant's provider settings and data-security helpers (`docs/12` M3-T4).
//!
//! This is the one place the settings pages reach providers, keys and the
//! sanitizer. A key or a header value travels only as a [`Secret`] on its way
//! to the runtime, which writes it to the vault; nothing here ever returns one.
//! Whether a key exists is a [`KeyState`].

use std::fmt;

use async_trait::async_trait;
use nsn_core::{BackendError, Secret, TokenUsage};
use serde::{Deserialize, Serialize};

/// The settings key of the provider used first.
pub const DEFAULT_PROVIDER: &str = "ai.default_provider";
/// The settings key of the IPv4 rule.
pub const SANITIZE_IPV4: &str = "ai.sanitize.ipv4";
/// The settings key of the IPv6 rule.
pub const SANITIZE_IPV6: &str = "ai.sanitize.ipv6";
/// The settings key of the MAC address rule.
pub const SANITIZE_MAC: &str = "ai.sanitize.mac";
/// The settings key of the host name rule.
pub const SANITIZE_HOSTNAMES: &str = "ai.sanitize.hostnames";
/// The settings key of the user name rule.
pub const SANITIZE_USERNAMES: &str = "ai.sanitize.usernames";
/// The settings key of the custom patterns (JSON, see [`CustomPatternDraft`]).
pub const SANITIZE_CUSTOM: &str = "ai.sanitize.custom_patterns";
/// The settings key of the allowlist, one entry per line.
pub const SANITIZE_ALLOWLIST: &str = "ai.sanitize.allowlist";

/// The kinds of provider, in the order the settings page lists them.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum AiProviderKind {
    /// Anthropic's own API.
    Anthropic,
    /// `OpenAI`'s own API.
    OpenAi,
    /// An Ollama server.
    Ollama,
    /// `OpenRouter`.
    OpenRouter,
    /// A `LiteLLM` proxy the user runs.
    LiteLlm,
    /// Any other OpenAI-compatible server.
    Custom,
}

impl AiProviderKind {
    /// Every kind, in the page's order.
    pub const ALL: [Self; 6] = [
        Self::Anthropic,
        Self::OpenAi,
        Self::Ollama,
        Self::OpenRouter,
        Self::LiteLlm,
        Self::Custom,
    ];

    /// The stable id: the provider row's id, the vault record `ai.<id>` and the
    /// kind column.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::Ollama => "ollama",
            Self::OpenRouter => "openrouter",
            Self::LiteLlm => "litellm",
            Self::Custom => "custom",
        }
    }

    /// The kind an id names.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// The name shown on the page.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::Ollama => "Ollama",
            Self::OpenRouter => "OpenRouter",
            Self::LiteLlm => "LiteLLM",
            Self::Custom => "Custom (OpenAI-compatible)",
        }
    }

    /// Whether the provider cannot work without an API key.
    #[must_use]
    pub const fn needs_key(self) -> bool {
        matches!(self, Self::Anthropic | Self::OpenAi | Self::OpenRouter)
    }

    /// Whether the user runs or points at the server: it has an address of its
    /// own, and only these kinds may turn certificate verification off.
    #[must_use]
    pub const fn is_self_hosted(self) -> bool {
        matches!(self, Self::Ollama | Self::LiteLlm | Self::Custom)
    }

    /// Whether the kind takes custom headers.
    #[must_use]
    pub const fn takes_headers(self) -> bool {
        matches!(self, Self::Custom)
    }

    /// The address a hosted kind uses; empty for a self-hosted kind.
    #[must_use]
    pub const fn hosted_address(self) -> &'static str {
        match self {
            Self::Anthropic => "https://api.anthropic.com",
            Self::OpenAi => "https://api.openai.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Ollama | Self::LiteLlm | Self::Custom => "",
        }
    }

    /// A hint for the address field of a self-hosted kind.
    #[must_use]
    pub const fn address_hint(self) -> &'static str {
        match self {
            Self::Ollama => "http://localhost:11434",
            Self::LiteLlm => "https://litellm.example:4000",
            Self::Custom => "https://llm.example/v1",
            Self::Anthropic | Self::OpenAi | Self::OpenRouter => "",
        }
    }
}

/// Whether a provider's API key is in the vault.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyState {
    /// A key is saved.
    Saved,
    /// No key is saved.
    Missing,
    /// The vault is locked, so whether there is a key is not known.
    Locked,
}

/// How the connection to a provider is protected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protection {
    /// `https://`, or no address yet.
    Tls,
    /// `http://` to this computer. Nothing leaves it.
    Loopback,
    /// `http://` to another computer on a private network: not encrypted.
    PlainPrivate,
}

/// One provider as the settings page shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
// Each flag is a separate fact the page shows.
#[allow(clippy::struct_excessive_bools)]
pub struct AiProviderInfo {
    /// Which provider.
    pub kind: AiProviderKind,
    /// Whether it may be used.
    pub enabled: bool,
    /// The address the user set; empty for a hosted kind's own.
    pub base_url: String,
    /// The model a request names none uses.
    pub default_model: Option<String>,
    /// The models the user listed, in order.
    pub models: Vec<String>,
    /// The reply budget, where the user set one.
    pub max_tokens: Option<u32>,
    /// The names of the custom headers; their values are in the vault.
    pub header_names: Vec<String>,
    /// Whether the server's certificate is verified.
    pub verify_tls: bool,
    /// An extra certificate authority as PEM text, or empty.
    pub ca_pem: String,
    /// Whether the key is saved.
    pub key: KeyState,
    /// Whether this is the provider used first.
    pub is_default: bool,
    /// Whether anything has been saved for this provider.
    pub saved: bool,
    /// How the saved address is protected.
    pub protection: Protection,
}

impl AiProviderInfo {
    /// Whether the provider's certificate is not being checked: the persistent
    /// "Certificate not verified" indicator (`docs/03` §4.5).
    #[must_use]
    pub const fn unverified(&self) -> bool {
        !self.verify_tls && self.kind.is_self_hosted()
    }

    /// Whether the provider is set up: it has what it needs to be asked.
    #[must_use]
    pub fn configured(&self) -> bool {
        self.saved
            && (!self.kind.needs_key() || self.key != KeyState::Missing)
            && (!self.kind.is_self_hosted() || !self.base_url.trim().is_empty())
    }
}

/// What to do with a provider's API key when saving.
pub enum KeyChange {
    /// Leave the saved key alone.
    Keep,
    /// Store this key in the vault.
    Set(Secret<String>),
}

/// What to do with one custom header when saving.
pub enum HeaderChange {
    /// Store this value under the name.
    Set(String, Secret<String>),
    /// Forget the header.
    Remove(String),
}

/// Everything the Providers page edits for one provider.
pub struct AiProviderDraft {
    /// Which provider.
    pub kind: AiProviderKind,
    /// Whether it may be used.
    pub enabled: bool,
    /// The address, or empty for a hosted kind's own.
    pub base_url: String,
    /// The default model.
    pub default_model: Option<String>,
    /// The listed models, in order.
    pub models: Vec<String>,
    /// The reply budget.
    pub max_tokens: Option<u32>,
    /// Whether to verify the server's certificate. Refused as `false` for a
    /// hosted kind.
    pub verify_tls: bool,
    /// An extra certificate authority as PEM text, or empty.
    pub ca_pem: String,
    /// What to do with the key.
    pub key: KeyChange,
    /// What to do with the custom headers.
    pub headers: Vec<HeaderChange>,
}

impl fmt::Debug for AiProviderDraft {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AiProviderDraft")
            .field("kind", &self.kind)
            .field("enabled", &self.enabled)
            .field("sets_key", &matches!(self.key, KeyChange::Set(_)))
            .field("headers", &self.headers.len())
            .finish_non_exhaustive()
    }
}

/// One provider's token counts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProviderUsage {
    /// Which provider.
    pub kind: AiProviderKind,
    /// What it has used since the app started or the last reset.
    pub usage: TokenUsage,
}

/// A custom pattern as the settings store it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomPatternDraft {
    /// The name shown on the page.
    pub name: String,
    /// The regular expression, in the `regex` crate's syntax.
    pub regex: String,
    /// The replacement text.
    pub replacement: String,
}

/// Read the stored custom patterns; anything unreadable is no patterns.
#[must_use]
pub fn parse_custom_patterns(stored: &str) -> Vec<CustomPatternDraft> {
    serde_json::from_str(stored).unwrap_or_default()
}

/// Write custom patterns as the settings store them.
#[must_use]
pub fn encode_custom_patterns(patterns: &[CustomPatternDraft]) -> String {
    if patterns.is_empty() {
        String::new()
    } else {
        serde_json::to_string(patterns).unwrap_or_default()
    }
}

/// The optional rules and custom patterns to try on a sample.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
// One flag per optional rule: the five switches of the page.
#[allow(clippy::struct_excessive_bools)]
pub struct SanitizerTrial {
    /// IPv4 addresses.
    pub ipv4: bool,
    /// IPv6 addresses.
    pub ipv6: bool,
    /// MAC addresses.
    pub mac: bool,
    /// Host names.
    pub hostnames: bool,
    /// User names.
    pub usernames: bool,
    /// The custom patterns.
    pub custom: Vec<CustomPatternDraft>,
    /// The allowlist entries.
    pub allowlist: Vec<String>,
    /// The text to sanitize.
    pub sample: String,
}

/// A custom pattern the engine refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PatternProblem {
    /// The pattern's position in the list tried.
    pub index: usize,
    /// Why it was refused.
    pub reason: String,
}

/// What the sanitizer made of a sample.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SanitizerOutcome {
    /// The sample as a provider would receive it. Empty when a pattern was
    /// refused: the sanitizer fails closed.
    pub output: String,
    /// How many values were replaced.
    pub redactions: usize,
    /// The patterns that were refused.
    pub problems: Vec<PatternProblem>,
}

/// One of the mandatory rules, for the read-only list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MandatoryRule {
    /// What it protects.
    pub name: &'static str,
    /// What it matches, in a sentence.
    pub detail: &'static str,
}

/// The mandatory rules and the version of the table that holds them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MandatoryRules {
    /// The rule set's version (`nsn_ai::RULESET_VERSION`).
    pub version: u32,
    /// The rules, in the order they run.
    pub rules: Vec<MandatoryRule>,
}

/// Provider settings, token usage and the sanitizer's test, for backends that
/// serve the assistant.
///
/// Every call but the two pure ones runs on the runtime. Saving a provider
/// recomputes whether the assistant is usable and announces the capability
/// change, exactly as unlocking the vault does.
#[async_trait]
pub trait AiSettings: Send + Sync {
    /// All six providers, with what is saved for each, in the page's order.
    async fn providers(&self) -> Result<Vec<AiProviderInfo>, BackendError>;

    /// Save one provider. A new key or header value needs the unlocked vault
    /// (`VaultLocked` otherwise). A key that cannot be sent as a header, an
    /// address that breaks the transport rules, a CA file with no certificate,
    /// or `verify_tls: false` on a hosted kind is `InvalidInput`.
    async fn save_provider(&self, draft: AiProviderDraft) -> Result<(), BackendError>;

    /// Delete a provider's saved key.
    async fn remove_key(&self, kind: AiProviderKind) -> Result<(), BackendError>;

    /// Ask the provider for its models with the draft's address, certificate
    /// policy and key (the saved key when the draft keeps it). Nothing is saved.
    /// The provider's own failure comes back typed, as `BackendError::Provider`.
    async fn test_connection(&self, draft: AiProviderDraft) -> Result<Vec<String>, BackendError>;

    /// Make `kind` the provider requests go to first.
    async fn set_default(&self, kind: AiProviderKind) -> Result<(), BackendError>;

    /// Token counts per provider since the app started or the last reset.
    async fn usage(&self) -> Vec<ProviderUsage>;

    /// Reset every provider's token counts.
    async fn reset_usage(&self);

    /// Run `trial.sample` through the sanitizer with the optional rules and
    /// custom patterns of `trial`, as a request would be. Pure.
    fn try_sanitizer(&self, trial: &SanitizerTrial) -> SanitizerOutcome;

    /// The mandatory rules, for the read-only list. Pure.
    fn mandatory_rules(&self) -> MandatoryRules;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_their_ids_and_only_self_hosted_kinds_may_skip_verification() {
        for kind in AiProviderKind::ALL {
            assert_eq!(AiProviderKind::from_id(kind.id()), Some(kind));
        }
        assert!(AiProviderKind::from_id("gemini").is_none());
        let hosted: Vec<_> = AiProviderKind::ALL
            .into_iter()
            .filter(|kind| !kind.is_self_hosted())
            .collect();
        assert_eq!(
            hosted,
            [
                AiProviderKind::Anthropic,
                AiProviderKind::OpenAi,
                AiProviderKind::OpenRouter
            ]
        );
        assert!(hosted.iter().all(|kind| kind.needs_key()));
    }

    #[test]
    fn custom_patterns_round_trip_and_unreadable_text_is_none() {
        let patterns = vec![CustomPatternDraft {
            name: "Ticket".to_owned(),
            regex: r"INC\d+".to_owned(),
            replacement: "[TICKET]".to_owned(),
        }];
        assert_eq!(
            parse_custom_patterns(&encode_custom_patterns(&patterns)),
            patterns
        );
        assert_eq!(parse_custom_patterns("not json"), Vec::new());
        assert_eq!(encode_custom_patterns(&[]), "");
    }

    #[test]
    fn a_draft_never_prints_its_key() {
        let draft = AiProviderDraft {
            kind: AiProviderKind::Custom,
            enabled: true,
            base_url: String::new(),
            default_model: None,
            models: Vec::new(),
            max_tokens: None,
            verify_tls: true,
            ca_pem: String::new(),
            key: KeyChange::Set(Secret::new("sk-canary-9f2a".to_owned())),
            headers: vec![HeaderChange::Set(
                "x-token".to_owned(),
                Secret::new("hv-canary-71c0".to_owned()),
            )],
        };
        let shown = format!("{draft:?}");
        assert!(!shown.contains("canary"));
    }

    #[test]
    fn only_an_unchecked_self_hosted_provider_is_unverified() {
        let mut info = AiProviderInfo {
            kind: AiProviderKind::Custom,
            enabled: true,
            base_url: "https://llm.example".to_owned(),
            default_model: None,
            models: Vec::new(),
            max_tokens: None,
            header_names: Vec::new(),
            verify_tls: false,
            ca_pem: String::new(),
            key: KeyState::Missing,
            is_default: false,
            saved: true,
            protection: Protection::Tls,
        };
        assert!(info.unverified());
        assert!(info.configured());
        info.verify_tls = true;
        assert!(!info.unverified());
        info.kind = AiProviderKind::Anthropic;
        info.verify_tls = false;
        assert!(!info.unverified(), "a hosted kind always verifies");
        assert!(!info.configured(), "a hosted kind needs its key");
    }
}
