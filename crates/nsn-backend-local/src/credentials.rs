//! Credential profiles in the store and their secrets in the vault.

use async_trait::async_trait;
use nsn_ai::KnownSecrets;
use nsn_backend::{CredentialDraft, CredentialSource, SecretChange};
use nsn_core::{
    BackendError, CredentialKind, CredentialProfile, CredentialRef, Patch, RequiredPatch, Secret,
};
use nsn_log::warn;
use nsn_store::{CredentialProfilePatch, NewCredentialProfile};
use nsn_vault::{RecordKind, Vault};
use zeroize::Zeroize;

use crate::catalog::{ensure_theme, known_theme};
use crate::db::{Db, now, vault_error};
use crate::jump::validate_profile_jump_save;

/// The largest private-key file that is imported.
const MAX_KEY_FILE: usize = 256 * 1024;

/// Credential references from the `credential_profiles` table; secrets from the vault.
#[derive(Clone)]
pub(crate) struct LocalCredentials {
    db: Db,
    vault: Vault,
    known: KnownSecrets,
}

impl LocalCredentials {
    pub(crate) fn new(db: Db, vault: Vault, known: KnownSecrets) -> Self {
        Self { db, vault, known }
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
    /// password's UTF-8 bytes; key and certificate profiles reference an
    /// `ssh-key` record holding the private key file's bytes. Agent profiles
    /// hold no vault secret.
    pub(crate) async fn secret_bytes(
        &self,
        profile: &CredentialProfile,
    ) -> Result<Secret<Vec<u8>>, BackendError> {
        let kind = match profile.kind {
            CredentialKind::Password => RecordKind::CredentialProfile,
            CredentialKind::Key | CredentialKind::Certificate => RecordKind::SshKey,
            CredentialKind::Agent => {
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
        let secret = self
            .vault
            .get(kind, record)
            .await
            .map_err(|error| vault_error(&error))?
            .ok_or_else(|| BackendError::NotFound {
                resource: "credential secret".to_owned(),
            })?;
        if kind == RecordKind::CredentialProfile
            && let Ok(text) = std::str::from_utf8(secret.expose_secret())
        {
            // The sanitizer redacts this password wherever a device echoes it
            // (rule 16), until the vault locks (`docs/03` §4.3).
            let owner = format!("credential:{}", profile.id);
            self.known.release(&owner);
            // A password too short to register is not worth matching.
            let _ = self.known.register(&owner, text);
        }
        Ok(secret)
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

/// What a profile's secret change amounts to once checked against its kind.
enum Plan {
    /// The vault record stays as it is.
    Keep,
    /// The profile holds no vault record.
    Clear,
    /// Write these bytes to a record of this kind.
    Write(RecordKind, Secret<Vec<u8>>),
}

/// The vault record kind a profile of `kind` keeps its secret in.
const fn record_kind(kind: CredentialKind) -> Option<RecordKind> {
    match kind {
        CredentialKind::Password => Some(RecordKind::CredentialProfile),
        CredentialKind::Key | CredentialKind::Certificate => Some(RecordKind::SshKey),
        CredentialKind::Agent => None,
    }
}

fn invalid(field: &str) -> BackendError {
    BackendError::InvalidInput {
        field: field.to_owned(),
    }
}

/// The record id for the secret of profile `id` and `kind`: one per kind, so a
/// kind change writes the new record before the old one goes.
fn record_id(id: &str, kind: CredentialKind) -> String {
    format!("{id}:{}", kind.as_str())
}

impl LocalCredentials {
    /// Check `draft` against its kind and read what it will store.
    async fn plan(
        draft: SecretChange,
        kind: CredentialKind,
        existing: Option<&CredentialProfile>,
    ) -> Result<Plan, BackendError> {
        let Some(record) = record_kind(kind) else {
            return match (kind, draft) {
                (CredentialKind::Agent, SecretChange::Keep | SecretChange::Clear) => {
                    Ok(Plan::Clear)
                }
                (CredentialKind::Agent, _) => Err(invalid("secret")),
                _ => Err(invalid("kind")),
            };
        };
        // A secret that was stored for another kind cannot be kept, except between
        // Key and Certificate which both hold an `ssh-key` record.
        let keeps = existing.is_some_and(|profile| {
            profile.vault_record_id.is_some()
                && (profile.kind == kind
                    || (record_kind(profile.kind) == Some(RecordKind::SshKey)
                        && record == RecordKind::SshKey))
        });
        match (kind, draft) {
            (_, SecretChange::Keep) if keeps => Ok(Plan::Keep),
            (CredentialKind::Password, SecretChange::Keep | SecretChange::Clear) => Ok(Plan::Clear),
            (
                CredentialKind::Key | CredentialKind::Certificate,
                SecretChange::Keep | SecretChange::Clear,
            ) => Err(invalid("key file")),
            (CredentialKind::Password, SecretChange::Password(password)) => {
                if password.expose_secret().is_empty() {
                    return Err(invalid("password"));
                }
                Ok(Plan::Write(
                    record,
                    Secret::new(password.expose_secret().clone().into_bytes()),
                ))
            }
            (CredentialKind::Key | CredentialKind::Certificate, SecretChange::KeyFile(path)) => {
                Ok(Plan::Write(record, read_key_file(path).await?))
            }
            _ => Err(invalid("secret")),
        }
    }

    /// Writing needs an unlocked vault; say which way it is not.
    async fn require_unlocked(&self) -> Result<(), BackendError> {
        if self.vault.is_unlocked() {
            return Ok(());
        }
        match self.vault.status().await {
            Ok(status) if status.exists => Err(BackendError::VaultLocked),
            Ok(_) => Err(BackendError::NotFound {
                resource: "vault".to_owned(),
            }),
            Err(error) => Err(vault_error(&error)),
        }
    }

    async fn drop_record(&self, kind: Option<RecordKind>, record: &str) {
        let Some(kind) = kind else {
            return;
        };
        if let Err(error) = self.vault.delete(kind, record).await {
            // The profile no longer points at it; an orphan is harmless and rare.
            warn!(
                code = nsn_core::UserFacing::code(&error),
                "an unused vault record could not be removed"
            );
        }
    }
}

/// The bytes of a private-key file, checked to look like one.
async fn read_key_file(path: std::path::PathBuf) -> Result<Secret<Vec<u8>>, BackendError> {
    let read = tokio::task::spawn_blocking(move || std::fs::read(path))
        .await
        .map_err(|_| invalid("key file"))?;
    let mut bytes = read.map_err(|_| invalid("key file"))?;
    let text_ok = bytes.len() <= MAX_KEY_FILE
        && std::str::from_utf8(&bytes).is_ok_and(|text| text.contains("PRIVATE KEY"));
    if text_ok {
        Ok(Secret::new(bytes))
    } else {
        bytes.zeroize();
        Err(invalid("key file"))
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

    #[allow(clippy::too_many_lines)]
    async fn save_profile(
        &self,
        draft: CredentialDraft,
    ) -> Result<CredentialProfile, BackendError> {
        let name = draft.name.trim().to_owned();
        if name.is_empty() {
            return Err(invalid("name"));
        }
        let username = draft
            .username
            .map(|user| user.trim().to_owned())
            .filter(|user| !user.is_empty());
        if let Some(field) = draft.settings.out_of_range_field() {
            return Err(invalid(field));
        }
        let theme = known_theme(draft.settings.terminal_theme_id.as_deref())?;
        let settings = draft.settings;
        let auto_commands = draft
            .auto_commands
            .filter(|commands| !commands.trim().is_empty());
        let jump_host_id = draft.jump_host_id.filter(|id| !id.trim().is_empty());
        let jump_session_id = draft.jump_session_id.filter(|id| !id.trim().is_empty());
        let certificate_public_key = if draft.kind == CredentialKind::Certificate {
            let text = draft
                .certificate_public_key
                .map(|cert| cert.trim().to_owned())
                .filter(|cert| !cert.is_empty())
                .ok_or_else(|| invalid("certificate"))?;
            if !nsn_ssh::validate_user_certificate(&text) {
                return Err(invalid("certificate"));
            }
            Some(text)
        } else {
            None
        };
        let check_id = draft.id.clone();
        let check_jump_host = jump_host_id.clone();
        let check_jump_session = jump_session_id.clone();
        self.db
            .run("validating a credential profile", move |store| {
                Ok(validate_profile_jump_save(
                    store,
                    &check_id,
                    check_jump_host.as_deref(),
                    check_jump_session.as_deref(),
                ))
            })
            .await??;
        let existing = self.profile(&draft.id).await?;
        let plan = Self::plan(draft.secret, draft.kind, existing.as_ref()).await?;
        if matches!(plan, Plan::Write(..)) {
            self.require_unlocked().await?;
        }
        let id = draft.id;
        let kind = draft.kind;
        let new_record = match &plan {
            Plan::Write(..) => Some(record_id(&id, kind)),
            Plan::Keep => existing.as_ref().and_then(|p| p.vault_record_id.clone()),
            Plan::Clear => None,
        };
        if let Plan::Write(record, bytes) = &plan {
            let record_name = new_record.as_deref().unwrap_or_default();
            self.vault
                .put(*record, record_name, bytes)
                .await
                .map_err(|error| vault_error(&error))?;
        }
        let stored = new_record.clone();
        let row_id = id.clone();
        let was_existing = existing.is_some();
        self.db
            .run("saving a credential profile", move |store| {
                ensure_theme(store, theme.as_ref())?;
                let profiles = store.credential_profiles();
                if was_existing {
                    profiles.update(
                        &row_id,
                        CredentialProfilePatch {
                            name: RequiredPatch::Set(name),
                            kind: RequiredPatch::Set(kind),
                            username: username.map_or(Patch::Clear, Patch::Set),
                            vault_record_id: stored.map_or(Patch::Clear, Patch::Set),
                            auto_commands: auto_commands.map_or(Patch::Clear, Patch::Set),
                            jump_host_id: jump_host_id.map_or(Patch::Clear, Patch::Set),
                            jump_session_id: jump_session_id.map_or(Patch::Clear, Patch::Set),
                            certificate_public_key: certificate_public_key
                                .map_or(Patch::Clear, Patch::Set),
                            settings: RequiredPatch::Set(settings),
                            ..CredentialProfilePatch::default()
                        },
                        now(),
                    )?;
                } else {
                    profiles.create(&NewCredentialProfile {
                        id: row_id.clone(),
                        name,
                        kind,
                        username,
                        vault_record_id: stored,
                        snmp_version: None,
                        snmp_community_record_id: None,
                        auto_commands,
                        jump_host_id,
                        jump_session_id,
                        certificate_public_key,
                        settings,
                        created_at: now(),
                        updated_at: now(),
                    })?;
                }
                Ok(())
            })
            .await?;
        // The row points at the new record; the old one, if any, is unused now.
        if let Some(old) = existing.and_then(|profile| {
            profile
                .vault_record_id
                .map(|record| (record_kind(profile.kind), record))
        }) && new_record.as_deref() != Some(old.1.as_str())
        {
            self.drop_record(old.0, &old.1).await;
        }
        self.profile(&id)
            .await?
            .ok_or_else(|| BackendError::NotFound {
                resource: "credential profile".to_owned(),
            })
    }

    async fn delete_profile(&self, id: &str) -> Result<bool, BackendError> {
        let Some(profile) = self.profile(id).await? else {
            return Ok(false);
        };
        let row_id = id.to_owned();
        let deleted = self
            .db
            .run("deleting a credential profile", move |store| {
                store.credential_profiles().delete(&row_id)
            })
            .await?;
        if let Some(record) = profile.vault_record_id {
            self.drop_record(record_kind(profile.kind), &record).await;
        }
        Ok(deleted)
    }
}
