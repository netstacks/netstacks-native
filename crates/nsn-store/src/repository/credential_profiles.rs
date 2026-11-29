use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// Non-secret metadata for a credential profile.
///
/// Passwords, private keys, passphrases, and communities are never columns in
/// this table. `vault_record_id` is only a reference to an encrypted envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialProfile {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional login name shown by selectors.
    pub username: Option<String>,
    /// Optional opaque vault-record reference holding the secret material.
    pub vault_record_id: Option<String>,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create credential metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCredentialProfile {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional login name.
    pub username: Option<String>,
    /// Optional encrypted-record reference.
    pub vault_record_id: Option<String>,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable credential metadata. An all-`Keep` patch executes no SQL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CredentialProfilePatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Set, clear, or retain the login name.
    pub username: Patch<String>,
    /// Set, clear, or retain the encrypted-record reference.
    pub vault_record_id: Patch<String>,
    /// Replace or retain the modification timestamp.
    pub updated_at: RequiredPatch<i64>,
}

/// Repository for non-secret `credential_profiles` metadata.
pub struct CredentialProfileRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> CredentialProfileRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a credential profile.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewCredentialProfile) -> Result<()> {
        self.connection.execute(
            "INSERT INTO credential_profiles \
             (id, name, username, vault_record_id, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                new.id,
                new.name,
                new.username,
                new.vault_record_id,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a profile by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<CredentialProfile>> {
        optional(self.connection.query_row(
            "SELECT id, name, username, vault_record_id, created_at, updated_at \
             FROM credential_profiles WHERE id = ?1",
            [id],
            map_profile,
        ))
    }

    /// List profiles by display name.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<CredentialProfile>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, username, vault_record_id, created_at, updated_at \
             FROM credential_profiles ORDER BY name, id",
        )?;
        let rows = statement.query_map([], map_profile)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update. Returns `false` for an all-`Keep` patch or a missing profile.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: CredentialProfilePatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "name = ?", patch.name);
        push_patch(
            &mut assignments,
            &mut values,
            "username = ?",
            "username = NULL",
            patch.username,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "vault_record_id = ?",
            "vault_record_id = NULL",
            patch.vault_record_id,
        );
        push_required(
            &mut assignments,
            &mut values,
            "updated_at = ?",
            patch.updated_at,
        );
        update_by_id(
            self.connection,
            "credential_profiles",
            &assignments,
            &mut values,
            id,
        )
    }

    /// Delete a profile.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "credential_profiles", id)
    }
}

fn map_profile(row: &Row<'_>) -> rusqlite::Result<CredentialProfile> {
    Ok(CredentialProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        username: row.get(2)?,
        vault_record_id: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewVaultRecord;
    use crate::repository::test_store;

    #[test]
    fn credential_metadata_round_trip_and_set_clear_keep() {
        let store = test_store();
        store
            .vault_records()
            .create(&NewVaultRecord {
                id: "secret-1".into(),
                kind: "credential-profile".into(),
                revision: 1,
                envelope: vec![1, 2, 3],
            })
            .unwrap();
        let repository = store.credential_profiles();
        let original = CredentialProfile {
            id: "credential-1".into(),
            name: "Production".into(),
            username: Some("admin".into()),
            vault_record_id: Some("secret-1".into()),
            created_at: 10,
            updated_at: 11,
        };
        repository
            .create(&NewCredentialProfile {
                id: original.id.clone(),
                name: original.name.clone(),
                username: original.username.clone(),
                vault_record_id: original.vault_record_id.clone(),
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(
            repository.get("credential-1").unwrap(),
            Some(original.clone())
        );
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            !repository
                .update("credential-1", CredentialProfilePatch::default())
                .unwrap()
        );
        assert_eq!(
            repository.get("credential-1").unwrap(),
            Some(original.clone())
        );

        repository
            .update(
                "credential-1",
                CredentialProfilePatch {
                    name: RequiredPatch::Set("Lab".into()),
                    username: Patch::Clear,
                    vault_record_id: Patch::Clear,
                    updated_at: RequiredPatch::Set(12),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("credential-1").unwrap(),
            Some(CredentialProfile {
                name: "Lab".into(),
                username: None,
                vault_record_id: None,
                updated_at: 12,
                ..original.clone()
            })
        );

        repository
            .update(
                "credential-1",
                CredentialProfilePatch {
                    name: RequiredPatch::Keep,
                    username: Patch::Set("operator".into()),
                    vault_record_id: Patch::Set("secret-1".into()),
                    updated_at: RequiredPatch::Keep,
                },
            )
            .unwrap();
        let restored = repository.get("credential-1").unwrap().unwrap();
        assert_eq!(restored.username, Some("operator".into()));
        assert_eq!(restored.vault_record_id, Some("secret-1".into()));
        assert_eq!(restored.updated_at, 12);
        assert!(repository.delete("credential-1").unwrap());
    }
}
