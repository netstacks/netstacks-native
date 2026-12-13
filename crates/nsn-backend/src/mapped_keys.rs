//! Mapped keys: chords that type a command (`docs/11` M2-T13).

use async_trait::async_trait;
use nsn_core::{BackendError, MappedKey, Secret};

/// What a mapped key's command becomes when it is saved.
pub enum MappedCommand {
    /// A command kept in the clear.
    Plain(String),
    /// A command to store in the vault. The only way a secret command travels
    /// runtime-ward.
    Secret(Secret<String>),
    /// Keep the vault record a secret key already has; used when an edit
    /// leaves the secret command alone.
    KeepSecret,
}

impl std::fmt::Debug for MappedCommand {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Plain(_) => "MappedCommand::Plain",
            Self::Secret(_) => "MappedCommand::Secret",
            Self::KeepSecret => "MappedCommand::KeepSecret",
        })
    }
}

/// The fields of a mapped key the user edits.
#[derive(Debug)]
pub struct MappedKeyDraft {
    /// The key chord; must not be blank or held by another mapped key.
    pub chord: String,
    /// What the key is for; may be blank.
    pub description: String,
    /// The command.
    pub command: MappedCommand,
}

/// The mapped keys of one backend.
///
/// Every call runs on the runtime; the UI never waits on one. A secret command
/// is written to the vault here and read back only by the session task (to
/// type it) or by [`MappedKeyService::reveal`].
#[async_trait]
pub trait MappedKeyService: Send + Sync {
    /// Every mapped key, in list order. Secret commands are absent.
    async fn list(&self) -> Result<Vec<MappedKey>, BackendError>;

    /// Store a new mapped key and return it. A blank chord or command, or a
    /// chord another mapped key holds, is `InvalidInput`. A secret command
    /// needs an unlocked vault (`VaultLocked` otherwise).
    async fn create(&self, draft: MappedKeyDraft) -> Result<MappedKey, BackendError>;

    /// Replace a mapped key's fields; `false` when there is no such key.
    async fn update(&self, id: &str, draft: MappedKeyDraft) -> Result<bool, BackendError>;

    /// Delete a mapped key and its vault record; `false` when there is none.
    async fn delete(&self, id: &str) -> Result<bool, BackendError>;

    /// A secret command in the clear, for the Reveal action behind
    /// `Capabilities::CREDENTIAL_REVEAL`. A locked vault is `VaultLocked`.
    async fn reveal(&self, id: &str) -> Result<Secret<String>, BackendError>;
}
