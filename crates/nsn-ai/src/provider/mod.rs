//! Provider clients and streaming (`docs/12` M3-T2).
//!
//! One [`Provider`] trait, three wire formats (Anthropic, OpenAI-compatible,
//! Ollama) behind [`HttpProvider`], and a [`SanitizedRequest`] that can only be
//! built from [`Sanitized`] text, so an unsanitized string cannot reach a
//! provider. Nothing here retries a request that was sent, and the trait has no
//! way to send a tool result back.

mod config;
mod error;
mod framing;
mod http;
mod models;
mod stream;
mod wire;

use async_trait::async_trait;

use crate::Sanitized;

pub use config::{
    ConfigError, Encryption, HostedKind, ProviderConfig, ProviderKind, SelfHostedKind, Timeouts,
};
pub use error::{ProviderError, TimeoutPhase};
pub use http::HttpProvider;
pub use models::ModelInfo;
pub use stream::{CancelHandle, EventStream};

/// The one tool a provider may be offered (owner decision, 2026-12-13).
pub const PROPOSE_COMMAND_TOOL: &str = "propose_command";

/// Who said a message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    /// The user.
    User,
    /// The model.
    Assistant,
}

/// One turn of the conversation, sanitized.
///
/// Built only from [`Sanitized`] text; raw text does not compile:
///
/// ```compile_fail
/// let turn = nsn_ai::SanitizedMessage::user(String::from("enable secret 5 abc"));
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SanitizedMessage {
    role: Role,
    text: Sanitized<String>,
}

impl SanitizedMessage {
    /// A user turn.
    #[must_use]
    pub const fn user(text: Sanitized<String>) -> Self {
        Self {
            role: Role::User,
            text,
        }
    }

    /// A model turn from the conversation history.
    #[must_use]
    pub const fn assistant(text: Sanitized<String>) -> Self {
        Self {
            role: Role::Assistant,
            text,
        }
    }

    /// Who said it.
    #[must_use]
    pub const fn role(&self) -> Role {
        self.role
    }

    /// The sanitized text.
    #[must_use]
    pub fn text(&self) -> &str {
        self.text.get()
    }
}

/// Everything sent to a provider: an optional system text and the turns, all
/// sanitized.
///
/// ```compile_fail
/// let request = nsn_ai::SanitizedRequest::new(Some(String::from("raw")), vec![]);
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SanitizedRequest {
    system: Option<Sanitized<String>>,
    messages: Vec<SanitizedMessage>,
}

impl SanitizedRequest {
    /// Build a request from sanitized parts.
    #[must_use]
    pub const fn new(system: Option<Sanitized<String>>, messages: Vec<SanitizedMessage>) -> Self {
        Self { system, messages }
    }

    /// The system text.
    #[must_use]
    pub fn system(&self) -> Option<&str> {
        self.system.as_ref().map(|s| s.get().as_str())
    }

    /// The turns, oldest first.
    #[must_use]
    pub fn messages(&self) -> &[SanitizedMessage] {
        &self.messages
    }

    pub(crate) fn char_count(&self) -> usize {
        self.system().map_or(0, |s| s.chars().count())
            + self
                .messages
                .iter()
                .map(|m| m.text().chars().count())
                .sum::<usize>()
    }
}

/// How one call is made.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The model id.
    pub model: String,
    /// The reply budget, where the user set one.
    pub max_tokens: Option<u32>,
    /// The sampling temperature, where the user set one.
    pub temperature: Option<f32>,
    /// Offer the provider the one `propose_command` tool (T7 turns this on per
    /// provider). No other tool can be declared.
    pub propose_command: bool,
}

/// A command the model proposed through the tool. It is advice: `NetStacks`
/// never runs it and never answers the call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RawProposal {
    /// The command line.
    pub command: String,
    /// Why, as the model wrote it. Empty when it gave none.
    pub rationale: String,
}

/// Token counts for one reply.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Usage {
    /// Tokens sent.
    pub input: u64,
    /// Tokens received.
    pub output: u64,
    /// The provider sent no counts; these are four characters a token and are
    /// never to be shown as exact.
    pub estimated: bool,
}

/// One step of a streamed reply.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProviderEvent {
    /// Reply text.
    Text(String),
    /// Reasoning text the provider returned.
    Reasoning(String),
    /// A call to the `propose_command` tool.
    Proposal(RawProposal),
    /// Token counts, always sent before `Done`.
    Usage(Usage),
    /// The reply is complete.
    Done,
}

/// A model provider.
#[async_trait]
pub trait Provider: Send + Sync {
    /// Send the request once and stream the reply. Never retried.
    ///
    /// # Errors
    ///
    /// [`ProviderError`] when the request could not be sent or was refused;
    /// errors during the reply arrive through the stream.
    async fn stream(
        &self,
        request: SanitizedRequest,
        options: Options,
    ) -> Result<EventStream, ProviderError>;

    /// The models the provider offers, cached for ten minutes.
    ///
    /// # Errors
    ///
    /// [`ProviderError`] when the list could not be fetched.
    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError>;
}
