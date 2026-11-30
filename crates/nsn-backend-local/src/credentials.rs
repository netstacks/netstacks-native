//! Credential profiles in the store and their secrets in the vault.

use async_trait::async_trait;
use nsn_backend::CredentialSource;
use nsn_core::{BackendError, CredentialKind, CredentialProfile, CredentialRef, Secret};
use nsn_vault::{RecordKind, Vault};
use zeroize::Zeroize;

use crate::db::{Db, vault_error};

/// Credential references from the `credential_profiles` table; secrets from the vault.
#[derive(Clone)]
pub(crate) struct LocalCredentials {
    db: Db,
    vault: Vault,
}

impl LocalCredentials {
    pub(crate) fn new(db: Db, vault: Vault) -> Self {
        Self { db, vault }
    }

    /// The profile `id`, or `None` when there is no such profile.
    pub(crate) async fn profile(
        &self,
        id: &str,
    ) -> Result<Option<CredentialProfile>, BackendError> {
        let id = id.to_owned();
        self.db
            .run("loading a credential profile", move |store| {
                store.credential_profiles().get(&id)
            })
            .await
    }

    /// The vault bytes a profile points at, opened inside the runtime.
    ///
    /// Password profiles reference a `credential-profile` record holding the
    /// password's UTF-8 bytes; key profiles reference an `ssh-key` record holding
    /// the key file's bytes. Agent and certificate profiles hold no vault secret.
    pub(crate) async fn secret_bytes(
        &self,
        profile: &CredentialProfile,
    ) -> Result<Secret<Vec<u8>>, BackendError> {
        let kind = match profile.kind {
            CredentialKind::Password => RecordKind::CredentialProfile,
            CredentialKind::Key => RecordKind::SshKey,
            CredentialKind::Agent | CredentialKind::Certificate => {
                return Err(BackendError::InvalidInput {
                    field: "credential kind".to_owned(),
                });
            }
        };
        let record = profile
            .vault_record_id
            .as_deref()
            .ok_or_else(|| BackendError::NotFound {
                resource: "credential secret".to_owned(),
            })?;
        self.vault
            .get(kind, record)
            .await
            .map_err(|error| vault_error(&error))?
            .ok_or_else(|| BackendError::NotFound {
                resource: "credential secret".to_owned(),
            })
    }

    /// The secret as text, for passwords.
    pub(crate) async fn secret_text(
        &self,
        profile: &CredentialProfile,
    ) -> Result<Secret<String>, BackendError> {
        let bytes = self.secret_bytes(profile).await?;
        match String::from_utf8(bytes.expose_secret().clone()) {
            Ok(text) => Ok(Secret::new(text)),
            Err(error) => {
                let mut rejected = error.into_bytes();
                rejected.zeroize();
                Err(BackendError::InvalidInput {
                    field: "credential secret".to_owned(),
                })
            }
        }
    }
}

#[async_trait]
impl CredentialSource for LocalCredentials {
    async fn list(&self) -> Result<Vec<CredentialProfile>, BackendError> {
        self.db
            .run("loading credential profiles", |store| {
                store.credential_profiles().list()
            })
            .await
    }

    async fn resolve(&self, reference: &CredentialRef) -> Result<Secret<String>, BackendError> {
        let profile =
            self.profile(reference.as_str())
                .await?
                .ok_or_else(|| BackendError::NotFound {
                    resource: "credential profile".to_owned(),
                })?;
        self.secret_text(&profile).await
    }
}
