use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// One SSH hop in a jump chain. `parent_jump_host_id` links to the next outer hop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpHost {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// DNS name or IP literal.
    pub host: String,
    /// SSH TCP port.
    pub port: i64,
    /// Optional non-secret credential metadata reference.
    pub credential_profile_id: Option<String>,
    /// Optional next hop, allowing chains of any depth.
    pub parent_jump_host_id: Option<String>,
    /// Display position.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a jump host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewJumpHost {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// DNS name or IP literal.
    pub host: String,
    /// SSH TCP port.
    pub port: i64,
    /// Optional credential metadata reference.
    pub credential_profile_id: Option<String>,
    /// Optional next-hop identifier.
    pub parent_jump_host_id: Option<String>,
    /// Display position.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable jump-host fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpHostPatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Replace or retain the host.
    pub host: RequiredPatch<String>,
    /// Replace or retain the port.
    pub port: RequiredPatch<i64>,
    /// Set, clear, or retain the credential reference.
    pub credential_profile_id: Patch<String>,
    /// Set, clear, or retain the next hop.
    pub parent_jump_host_id: Patch<String>,
    /// Replace or retain the display position.
    pub position: RequiredPatch<i64>,
}

/// Repository for `jump_hosts`.
pub struct JumpHostRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> JumpHostRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a jump host.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewJumpHost) -> Result<()> {
        self.connection.execute(
            "INSERT INTO jump_hosts \
             (id, name, host, port, credential_profile_id, parent_jump_host_id, \
              position, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                new.id,
                new.name,
                new.host,
                new.port,
                new.credential_profile_id,
                new.parent_jump_host_id,
                new.position,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a jump host by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<JumpHost>> {
        optional(self.connection.query_row(
            "SELECT id, name, host, port, credential_profile_id, parent_jump_host_id, \
                    position, created_at, updated_at FROM jump_hosts WHERE id = ?1",
            [id],
            map_jump_host,
        ))
    }

    /// List jump hosts by display position.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<JumpHost>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, host, port, credential_profile_id, parent_jump_host_id, \
                    position, created_at, updated_at FROM jump_hosts ORDER BY position, id",
        )?;
        let rows = statement.query_map([], map_jump_host)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the jump host exists.
    /// Any assignment also writes `updated_at`; an all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: JumpHostPatch, updated_at: i64) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "name = ?", patch.name);
        push_required(&mut assignments, &mut values, "host = ?", patch.host);
        push_required(&mut assignments, &mut values, "port = ?", patch.port);
        push_patch(
            &mut assignments,
            &mut values,
            "credential_profile_id = ?",
            "credential_profile_id = NULL",
            patch.credential_profile_id,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "parent_jump_host_id = ?",
            "parent_jump_host_id = NULL",
            patch.parent_jump_host_id,
        );
        push_required(
            &mut assignments,
            &mut values,
            "position = ?",
            patch.position,
        );
        update_by_id(
            self.connection,
            "jump_hosts",
            &assignments,
            &mut values,
            id,
            Some(updated_at),
        )
    }

    /// Delete a jump host. References from sessions and other hops become `NULL`.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "jump_hosts", id)
    }
}

fn map_jump_host(row: &Row<'_>) -> rusqlite::Result<JumpHost> {
    Ok(JumpHost {
        id: row.get(0)?,
        name: row.get(1)?,
        host: row.get(2)?,
        port: row.get(3)?,
        credential_profile_id: row.get(4)?,
        parent_jump_host_id: row.get(5)?,
        position: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProfileSettings;
    use crate::repository::test_store;
    use crate::{NewCredentialProfile, NewVaultRecord};

    #[test]
    #[allow(clippy::too_many_lines)]
    fn jump_host_round_trip_and_set_clear_keep() {
        let store = test_store();
        store
            .vault_records()
            .create(&NewVaultRecord {
                id: "secret".into(),
                kind: "credential-profile".into(),
                revision: 1,
                envelope: vec![1],
            })
            .unwrap();
        store
            .credential_profiles()
            .create(&NewCredentialProfile {
                id: "credential".into(),
                name: "Credential".into(),
                kind: crate::CredentialKind::Password,
                username: None,
                vault_record_id: Some("secret".into()),
                snmp_version: None,
                snmp_community_record_id: None,
                auto_commands: None,
                jump_host_id: None,
                settings: ProfileSettings::default(),
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        let repository = store.jump_hosts();
        repository
            .create(&NewJumpHost {
                id: "outer".into(),
                name: "Outer".into(),
                host: "outer.example.com".into(),
                port: 22,
                credential_profile_id: None,
                parent_jump_host_id: None,
                position: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        let original = JumpHost {
            id: "inner".into(),
            name: "Inner".into(),
            host: "inner.example.com".into(),
            port: 2222,
            credential_profile_id: Some("credential".into()),
            parent_jump_host_id: Some("outer".into()),
            position: 1,
            created_at: 10,
            updated_at: 11,
        };
        repository
            .create(&NewJumpHost {
                id: original.id.clone(),
                name: original.name.clone(),
                host: original.host.clone(),
                port: original.port,
                credential_profile_id: original.credential_profile_id.clone(),
                parent_jump_host_id: original.parent_jump_host_id.clone(),
                position: original.position,
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(repository.get("inner").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap().len(), 2);
        assert!(
            repository
                .update("inner", JumpHostPatch::default(), 99)
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", JumpHostPatch::default(), 99)
                .unwrap()
        );
        assert_eq!(repository.get("inner").unwrap(), Some(original.clone()));

        repository
            .update(
                "inner",
                JumpHostPatch {
                    name: RequiredPatch::Set("Changed".into()),
                    host: RequiredPatch::Set("10.0.0.2".into()),
                    port: RequiredPatch::Set(2200),
                    credential_profile_id: Patch::Clear,
                    parent_jump_host_id: Patch::Clear,
                    position: RequiredPatch::Set(2),
                },
                12,
            )
            .unwrap();
        assert_eq!(
            repository.get("inner").unwrap(),
            Some(JumpHost {
                name: "Changed".into(),
                host: "10.0.0.2".into(),
                port: 2200,
                credential_profile_id: None,
                parent_jump_host_id: None,
                position: 2,
                updated_at: 12,
                ..original.clone()
            })
        );

        repository
            .update(
                "inner",
                JumpHostPatch {
                    name: RequiredPatch::Keep,
                    host: RequiredPatch::Keep,
                    port: RequiredPatch::Keep,
                    credential_profile_id: Patch::Set("credential".into()),
                    parent_jump_host_id: Patch::Set("outer".into()),
                    position: RequiredPatch::Keep,
                },
                13,
            )
            .unwrap();
        let restored = repository.get("inner").unwrap().unwrap();
        assert_eq!(restored.credential_profile_id, Some("credential".into()));
        assert_eq!(restored.parent_jump_host_id, Some("outer".into()));
        assert_eq!(restored.updated_at, 13);
        assert!(repository.delete("inner").unwrap());
    }
}
