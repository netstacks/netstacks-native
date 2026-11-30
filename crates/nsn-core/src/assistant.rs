//! Assistant requests, sanitized previews, proposals, and saved conversations.

use std::fmt;

/// Terminal and engineering context supplied to the assistant.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AssistantContext {
    /// Visible terminal lines selected by the user's context-line setting.
    pub terminal_text: String,
    /// Optional device CLI flavour.
    pub cli_flavour: Option<String>,
    /// Optional engineer-profile system context.
    pub engineer_profile: Option<String>,
    /// Optional knowledge-pack system context.
    pub knowledge_pack: Option<String>,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanitizerStatus {
    /// Version of the mandatory rule table.
    pub rules_version: String,
    /// Number of redactions made in this request.
    pub redactions: usize,
}

/// Exact provider-bound payload exposed by the preview action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanitizedRequest {
    /// Fully sanitized provider payload; no unresolved secret values.
    pub payload: String,
    /// Sanitizer metadata shown in the assistant popover.
    pub status: SanitizerStatus,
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
            .field("cli_flavour", &self.cli_flavour)
            .field(
                "engineer_profile",
                &self.engineer_profile.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "knowledge_pack",
                &self.knowledge_pack.as_ref().map(|_| "[REDACTED]"),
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
                cli_flavour: Some("ios-xe".into()),
                engineer_profile: Some(CANARY.into()),
                knowledge_pack: Some(CANARY.into()),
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
