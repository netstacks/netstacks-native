//! Sanitized, propose-only assistant completions and saved prompts.

use async_trait::async_trait;
use nsn_core::{
    AssistantConversation, AssistantEvent, AssistantRequest, BackendError, QuickPrompt,
    SanitizedRequest,
};
use tokio::sync::mpsc;

/// A provider stream together with the exact sanitized payload sent to it.
pub struct AssistantStream {
    /// Preview metadata for the request that produced this stream.
    pub sanitized: SanitizedRequest,
    /// Streamed text and proposals, or a typed terminal error.
    pub events: mpsc::Receiver<Result<AssistantEvent, BackendError>>,
}

/// AI completions with mandatory sanitization and no device-execution path.
#[async_trait]
pub trait Assistant: Send + Sync {
    /// Sanitize a request, send it to the configured provider, and stream proposals.
    async fn complete(&self, request: AssistantRequest) -> Result<AssistantStream, BackendError>;

    /// Return the exact sanitized payload without calling a provider.
    async fn preview(&self, request: AssistantRequest) -> Result<SanitizedRequest, BackendError>;

    /// List saved conversations; autonomous memory is not part of this API.
    async fn conversations(&self) -> Result<Vec<AssistantConversation>, BackendError>;

    /// Create or replace one saved conversation.
    async fn save_conversation(
        &self,
        conversation: AssistantConversation,
    ) -> Result<(), BackendError>;

    /// List user-configured quick prompts.
    async fn quick_prompts(&self) -> Result<Vec<QuickPrompt>, BackendError>;

    /// Create or replace one quick prompt.
    async fn save_quick_prompt(&self, prompt: QuickPrompt) -> Result<(), BackendError>;
}
