//! Metadata-only credential selection and runtime resolution.

use async_trait::async_trait;
use nsn_core::{BackendError, CredentialProfile, CredentialRef, Secret};

/// Credential profiles available to a backend.
///
/// Only [`CredentialSource::resolve`] returns secret material. It is called by a
/// session task inside the runtime, never by UI code.
#[async_trait]
pub trait CredentialSource: Send + Sync {
    /// List non-secret credential metadata for selectors.
    async fn list(&self) -> Result<Vec<CredentialProfile>, BackendError>;

    /// Resolve one profile to its zeroizing secret inside the runtime.
    async fn resolve(&self, reference: &CredentialRef) -> Result<Secret<String>, BackendError>;
}
