//! The `russh` client handler: host-key verification.

use std::sync::Arc;

use nsn_backend::{HOST_KEY_PROMPT_TIMEOUT, HostKeyAnswer, HostKeyDecision};
use nsn_core::{HostKeyEndpoint, HostKeyFingerprint, PresentedHostKey};
use russh::client;
use russh::keys::{HashAlg, PublicKeyOrCertificate};

use crate::hooks::HostKeyHook;

/// Why the handler stopped the connection.
#[derive(Debug)]
pub(crate) enum HandlerError {
    /// A transport or protocol error from `russh`.
    Russh(russh::Error),
    /// The user declined, or the presented key cannot be trusted.
    HostKeyRejected,
    /// No answer arrived within the bound.
    HostKeyUnanswered,
    /// The trust store failed.
    HostKeyUnavailable,
}

impl From<russh::Error> for HandlerError {
    fn from(error: russh::Error) -> Self {
        Self::Russh(error)
    }
}

/// Verifies the server key through the caller's hook.
pub(crate) struct Handler {
    endpoint: HostKeyEndpoint,
    hook: Arc<dyn HostKeyHook>,
}

impl Handler {
    pub(crate) fn new(endpoint: HostKeyEndpoint, hook: Arc<dyn HostKeyHook>) -> Self {
        Self { endpoint, hook }
    }
}

impl client::Handler for Handler {
    type Error = HandlerError;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Certificates are never advertised, so only a plain key can arrive.
        let PublicKeyOrCertificate::PublicKey { key, .. } = server_public_key else {
            return Err(HandlerError::HostKeyRejected);
        };
        let public_key = key
            .to_bytes()
            .map_err(|_| HandlerError::HostKeyUnavailable)?;
        let presented = PresentedHostKey {
            key_type: key.algorithm().to_string(),
            public_key,
            fingerprint: HostKeyFingerprint::new(key.fingerprint(HashAlg::Sha256).to_string()),
        };
        let decision = self
            .hook
            .decide(self.endpoint.clone(), presented)
            .await
            .map_err(|_| HandlerError::HostKeyUnavailable)?;
        match decision {
            HostKeyDecision::Known => Ok(true),
            HostKeyDecision::Prompt(mut answers) => {
                match tokio::time::timeout(HOST_KEY_PROMPT_TIMEOUT, answers.recv()).await {
                    Ok(Some(HostKeyAnswer::Trust)) => Ok(true),
                    Ok(Some(HostKeyAnswer::Cancel) | None) => Err(HandlerError::HostKeyRejected),
                    Err(_) => Err(HandlerError::HostKeyUnanswered),
                }
            }
        }
    }
}
