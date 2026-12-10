//! Metadata-only credential selection, secret writes and runtime resolution.

use std::fmt;
use std::path::PathBuf;

use async_trait::async_trait;
use nsn_core::{
    BackendError, CredentialKind, CredentialProfile, CredentialRef, ProfileSettings, Secret,
};

/// What to do with the secret behind a credential profile when saving it.
///
/// This is the only way a secret travels UI-ward to runtime-ward: the password
/// the user typed, or the path of a key file the runtime reads itself, so key
/// bytes never pass through the UI thread.
pub enum SecretChange {
    /// Leave the stored secret as it is.
    Keep,
    /// Remove the stored secret. A password profile then asks at connect.
    Clear,
    /// Store this password in the vault.
    Password(Secret<String>),
    /// Import the private key in this file into the vault.
    KeyFile(PathBuf),
}

impl fmt::Debug for SecretChange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Keep => "SecretChange::Keep",
            Self::Clear => "SecretChange::Clear",
            Self::Password(_) => "SecretChange::Password",
            Self::KeyFile(_) => "SecretChange::KeyFile",
        })
    }
}

/// A credential profile to create or replace, with its secret change.
#[derive(Debug)]
pub struct CredentialDraft {
    /// Stable identifier. A profile with this id is replaced; otherwise one is created.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Authentication material kind.
    pub kind: CredentialKind,
    /// Login name, if the profile fixes one.
    pub username: Option<String>,
    /// The JSON array of commands sent after connecting, or none.
    pub auto_commands: Option<String>,
    /// Optional default jump host id. Mutually exclusive with `jump_session_id`.
    pub jump_host_id: Option<String>,
    /// Optional default jump session id. Mutually exclusive with `jump_host_id`.
    pub jump_session_id: Option<String>,
    /// OpenSSH user certificate public text, required when `kind` is `Certificate`.
    pub certificate_public_key: Option<String>,
    /// The connection and terminal fields the profile's sessions inherit.
    pub settings: ProfileSettings,
    /// What happens to the stored secret.
    pub secret: SecretChange,
}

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

    /// Create or replace a profile, writing its secret to the vault.
    ///
    /// The metadata row references the vault record and never holds the secret.
    /// Writing a secret needs an unlocked vault: a locked one is
    /// `BackendError::VaultLocked` and a missing one `NotFound { resource: "vault" }`,
    /// and in both cases nothing changed.
    async fn save_profile(&self, draft: CredentialDraft)
    -> Result<CredentialProfile, BackendError>;

    /// Delete a profile and its vault record, returning whether it existed.
    ///
    /// Saved sessions that used it fall back to the default authentication.
    async fn delete_profile(&self, id: &str) -> Result<bool, BackendError>;
}
