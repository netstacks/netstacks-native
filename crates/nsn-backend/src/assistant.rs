//! Sanitized, propose-only assistant completions and saved prompts.

use async_trait::async_trait;
use nsn_core::{
    AssistantConversation, AssistantEvent, AssistantRequest, BackendError, QuickPrompt,
    RequestPreview, TokenUsage,
};
use tokio::sync::mpsc;

/// A provider stream together with the exact sanitized request sent to it.
pub struct AssistantStream {
    /// The conversation this exchange belongs to: the one the request named, or
    /// the new one the backend started for it.
    pub conversation_id: String,
    /// The request as the provider client received it (the same function that
    /// serves [`Assistant::preview`] built it).
    pub sanitized: RequestPreview,
    /// Streamed text and proposals, or a typed terminal error. Dropping the
    /// receiver cancels the request.
    pub events: mpsc::Receiver<Result<AssistantEvent, BackendError>>,
}

/// AI completions with mandatory sanitization and no device-execution path.
#[async_trait]
pub trait Assistant: Send + Sync {
    /// Sanitize a request, send it to the configured provider, and stream proposals.
    ///
    /// # Errors
    ///
    /// [`BackendError::VaultLocked`] when the provider's key is in a locked
    /// vault, [`BackendError::Unavailable`] when no provider is usable, or the
    /// provider's own typed failure.
    async fn complete(&self, request: AssistantRequest) -> Result<AssistantStream, BackendError>;

    /// Return exactly what [`Assistant::complete`] would send, without calling
    /// a provider. Both run the same function.
    ///
    /// # Errors
    ///
    /// As [`Assistant::complete`], before any call is made.
    async fn preview(&self, request: AssistantRequest) -> Result<RequestPreview, BackendError>;

    /// List saved conversations, newest first; autonomous memory is not part of this API.
    async fn conversations(&self) -> Result<Vec<AssistantConversation>, BackendError>;

    /// Create or replace one saved conversation. The text is sanitized before
    /// it is stored.
    async fn save_conversation(
        &self,
        conversation: AssistantConversation,
    ) -> Result<(), BackendError>;

    /// Delete a conversation and its messages; `false` when there was none.
    async fn delete_conversation(&self, id: &str) -> Result<bool, BackendError>;

    /// List user-configured quick prompts.
    async fn quick_prompts(&self) -> Result<Vec<QuickPrompt>, BackendError>;

    /// Create or replace one quick prompt.
    async fn save_quick_prompt(&self, prompt: QuickPrompt) -> Result<(), BackendError>;

    /// Delete a quick prompt; `false` when there was none.
    async fn delete_quick_prompt(&self, id: &str) -> Result<bool, BackendError>;

    /// Tokens used since the app started or the last reset.
    async fn token_usage(&self) -> TokenUsage;

    /// Reset the token counts to zero.
    async fn reset_token_usage(&self);
}
