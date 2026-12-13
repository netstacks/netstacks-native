//! Assistant requests, sanitized previews, proposals, and saved conversations.

use std::fmt;

/// Terminal and engineering context supplied to the assistant.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AssistantContext {
    /// Visible terminal lines selected by the user's context-line setting.
    pub terminal_text: String,
    /// Optional engineer-profile system context.
    pub engineer_profile: Option<String>,
    /// Optional knowledge-pack system context.
    pub knowledge_pack: Option<String>,
    /// The name of the session the terminal text came from, when there is one.
    pub session_label: Option<String>,
    /// Text describing the topology around the session's device (`docs/12` M3-T12).
    pub topology_text: Option<String>,
}

/// One assistant completion request.
#[derive(Clone, PartialEq, Eq)]
pub struct AssistantRequest {
    /// Existing conversation to continue, or `None` for a new conversation.
    pub conversation_id: Option<String>,
    /// User's message; the backend sanitizes it before any provider call.
    pub message: String,
    /// Context to sanitize and include in the provider request.
    pub context: AssistantContext,
}

/// Sanitizer rules and redaction count for one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SanitizerStatus {
    /// Version of the rule table that ran (`nsn_ai::RULESET_VERSION`).
    pub rules_version: u32,
    /// Number of redactions made in this request.
    pub redactions: usize,
}

/// One turn of a previewed request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewTurn {
    /// Who said it.
    pub role: AssistantRole,
    /// The sanitized text.
    pub text: String,
}

/// What the preview action shows: a copy of the request exactly as the provider
/// client received it (`docs/12` M3-T3).
///
/// This is display data. Nothing that talks to a provider accepts it: the
/// request a provider client takes is `nsn_ai::SanitizedRequest`, which can only
/// be built from sanitized text, so a hand-made `RequestPreview` cannot reach a
/// provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestPreview {
    /// The name of the provider the request goes to.
    pub provider: String,
    /// The model it asks for.
    pub model: String,
    /// The sanitized system text.
    pub system: Option<String>,
    /// The sanitized turns, oldest first, the new message last.
    pub turns: Vec<PreviewTurn>,
    /// Sanitizer metadata shown in the assistant popover.
    pub status: SanitizerStatus,
}

/// Tokens sent and received since the app started or the counts were last
/// reset (`docs/12` M3-T3). Kept in memory only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenUsage {
    /// Requests sent to a provider.
    pub requests: u64,
    /// Tokens sent.
    pub input: u64,
    /// Tokens received.
    pub output: u64,
    /// At least one count is an estimate (four characters a token), because a
    /// provider sent none. An estimated total is never to be shown as exact.
    pub estimated: bool,
}

/// A command proposed for insertion into the terminal input line.
///
/// The backend has no execution method for this type. Only explicit user input
/// in the terminal can send the command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandProposal {
    /// Proposed command text.
    pub command: String,
    /// Whether the deterministic classifier considers the command read-only.
    pub read_only: bool,
    /// Short model-supplied explanation shown beside the proposal.
    pub rationale: String,
}

/// One streamed assistant output item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssistantEvent {
    /// A streamed text fragment.
    Text(String),
    /// A complete command proposal chip.
    Proposal(CommandProposal),
    /// The provider stream completed normally.
    Finished,
}

/// Role of one stored assistant message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssistantRole {
    /// A user message after sanitization.
    User,
    /// An assistant response.
    Assistant,
}

/// One stored conversation message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistantMessage {
    /// Message author.
    pub role: AssistantRole,
    /// Sanitized message text.
    pub content: String,
    /// Command proposals associated with an assistant response.
    pub proposals: Vec<CommandProposal>,
}

/// A saved assistant conversation; autonomous memory is deliberately absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistantConversation {
    /// Stable backend-local conversation identifier.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Messages in chronological order.
    pub messages: Vec<AssistantMessage>,
}

/// A user-configured prompt that can be inserted into the assistant composer.
#[derive(Clone, PartialEq, Eq)]
pub struct QuickPrompt {
    /// Stable backend-local quick-prompt identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Prompt text, sanitized again whenever it is sent.
    pub text: String,
}

impl fmt::Debug for AssistantContext {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AssistantContext")
            .field("terminal_text", &"[REDACTED]")
            .field(
                "engineer_profile",
                &self.engineer_profile.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "knowledge_pack",
                &self.knowledge_pack.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "session_label",
                &self.session_label.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "topology_text",
                &self.topology_text.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl fmt::Debug for AssistantRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AssistantRequest")
            .field("conversation_id", &self.conversation_id)
            .field("message", &"[REDACTED]")
            .field("context", &self.context)
            .finish()
    }
}

impl fmt::Debug for QuickPrompt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("QuickPrompt")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("text", &"[REDACTED]")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANARY: &str = "nsn-raw-assistant-secret-61a0f2";

    #[test]
    fn raw_assistant_inputs_are_redacted_from_debug() {
        let request = AssistantRequest {
            conversation_id: Some("conversation".into()),
            message: CANARY.into(),
            context: AssistantContext {
                terminal_text: CANARY.into(),
                engineer_profile: Some(CANARY.into()),
                knowledge_pack: Some(CANARY.into()),
                session_label: Some(CANARY.into()),
                topology_text: Some(CANARY.into()),
            },
        };
        let prompt = QuickPrompt {
            id: "prompt".into(),
            name: "Password helper".into(),
            text: CANARY.into(),
        };
        for rendered in [
            format!("{:?}", request.context),
            format!("{request:?}"),
            format!("{prompt:?}"),
        ] {
            assert!(rendered.contains("[REDACTED]"));
            assert!(!rendered.contains(CANARY));
        }
    }
}
