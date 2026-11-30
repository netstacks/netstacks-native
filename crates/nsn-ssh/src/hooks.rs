//! Caller-supplied callbacks: the host-key decision and interactive secrets.

use async_trait::async_trait;
use nsn_backend::{HostKeyDecision, SecretPromptKind};
use nsn_core::{BackendError, HostKeyEndpoint, PresentedHostKey, Secret};

/// Decides whether a presented host key is trusted.
///
/// This is the `HostKeyStore::decide` shape without the event channel: the
/// backend adapter closes over its session's `SessionEvent` sender, publishes
/// the prompt there and returns [`HostKeyDecision::Prompt`] with the answer
/// receiver. The handshake awaits that receiver for at most
/// `HOST_KEY_PROMPT_TIMEOUT`; this crate enforces the bound.
#[async_trait]
pub trait HostKeyHook: Send + Sync {
    /// Classify the key. `Known` continues silently; `Prompt` waits for one answer.
    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
    ) -> Result<HostKeyDecision, BackendError>;
}

/// Supplies each interactive secret on demand.
///
/// Implementations may resolve a saved credential immediately or ask the user.
/// The returned value is zeroized on drop and is never logged or stored by this
/// crate beyond the single request it answers.
#[async_trait]
pub trait SecretSource: Send + Sync {
    /// Return the secret for a prompt, or `None` when the user cancelled.
    ///
    /// `message` is device-supplied or generated prompt text and never contains
    /// a response value.
    /// `echo` is the server's keyboard-interactive echo flag; it is false for
    /// passwords and passphrases.
    async fn secret(
        &self,
        kind: SecretPromptKind,
        message: &str,
        echo: bool,
    ) -> Option<Secret<String>>;
}
