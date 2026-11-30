use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_required};
use crate::RequiredPatch;
use crate::error::Result;

/// The singleton encrypted vault metadata envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultMeta {
    /// Versioned CBOR envelope containing KDF parameters and wrapped data keys.
    pub envelope: Vec<u8>,
}

/// Values required to create the singleton vault metadata row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewVaultMeta {
    /// Versioned encrypted metadata bytes.
    pub envelope: Vec<u8>,
}

/// Mutable vault metadata. A `Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultMetaPatch {
    /// Replace or retain the encrypted metadata envelope.
    pub envelope: RequiredPatch<Vec<u8>>,
}

/// Repository for the one-row `vault_meta` table.
pub struct VaultMetaRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> VaultMetaRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Create vault metadata. A second create is rejected by the singleton key.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewVaultMeta) -> Result<()> {
        self.connection.execute(
            "INSERT INTO vault_meta (id, envelope) VALUES (1, ?1)",
            [&new.envelope],
        )?;
        Ok(())
    }

    /// Fetch vault metadata, or `None` when the vault has not been created.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self) -> Result<Option<VaultMeta>> {
        optional(self.connection.query_row(
            "SELECT envelope FROM vault_meta WHERE id = 1",
            [],
            |row| {
                Ok(VaultMeta {
                    envelope: row.get(0)?,
                })
            },
        ))
    }

    /// Replace vault metadata and return whether the singleton row exists.
    /// A `Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, patch: VaultMetaPatch) -> Result<bool> {
        let RequiredPatch::Set(envelope) = patch.envelope else {
            return Ok(optional(self.connection.query_row(
                "SELECT 1 FROM vault_meta WHERE id = 1",
                [],
                |_| Ok(()),
            ))?
            .is_some());
        };
        Ok(self.connection.execute(
            "UPDATE vault_meta SET envelope = ?1 WHERE id = 1",
            [envelope],
        )? > 0)
    }

    /// Delete vault metadata as part of a caller-coordinated vault wipe.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM vault_meta WHERE id = 1", [])?
            > 0)
    }
}

/// An encrypted vault value. The store never parses or decrypts `envelope`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultRecord {
    /// Caller-supplied stable identifier included in the encryption AAD.
    pub id: String,
    /// Closed vault kind supplied by the vault layer, such as `credential-profile`.
    pub kind: String,
    /// Optimistic revision included in the encryption AAD.
    pub revision: i64,
    /// Opaque version/nonce/ciphertext bytes.
    pub envelope: Vec<u8>,
}

/// Values required to create an encrypted vault record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewVaultRecord {
    /// Stable identifier.
    pub id: String,
    /// Record kind.
    pub kind: String,
    /// Initial revision.
    pub revision: i64,
    /// Opaque encrypted bytes.
    pub envelope: Vec<u8>,
}

/// Mutable encrypted record fields. `id` and `kind` are AAD-bound and immutable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultRecordPatch {
    /// Replace or retain the revision.
    pub revision: RequiredPatch<i64>,
    /// Replace or retain the encrypted bytes.
    pub envelope: RequiredPatch<Vec<u8>>,
}

/// Repository for opaque `vault_records` rows.
pub struct VaultRecordRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> VaultRecordRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert an encrypted record.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewVaultRecord) -> Result<()> {
        self.connection.execute(
            "INSERT INTO vault_records (id, kind, revision, envelope) \
             VALUES (?1, ?2, ?3, ?4)",
            params![new.id, new.kind, new.revision, new.envelope],
        )?;
        Ok(())
    }

    /// Fetch an encrypted record by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<VaultRecord>> {
        optional(self.connection.query_row(
            "SELECT id, kind, revision, envelope FROM vault_records WHERE id = ?1",
            [id],
            map_record,
        ))
    }

    /// List encrypted records by kind and identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<VaultRecord>> {
        let mut statement = self
            .connection
            .prepare("SELECT id, kind, revision, envelope FROM vault_records ORDER BY kind, id")?;
        let rows = statement.query_map([], map_record)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the record exists.
    /// An all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: VaultRecordPatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(
            &mut assignments,
            &mut values,
            "revision = ?",
            patch.revision,
        );
        push_required(
            &mut assignments,
            &mut values,
            "envelope = ?",
            patch.envelope,
        );
        super::update_by_id(
            self.connection,
            "vault_records",
            &assignments,
            &mut values,
            id,
            None,
        )
    }

    /// Delete an encrypted record, clearing every credential-profile reference
    /// (including SNMP communities) and every saved-session override reference.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "vault_records", id)
    }
}

fn map_record(row: &Row<'_>) -> rusqlite::Result<VaultRecord> {
    Ok(VaultRecord {
        id: row.get(0)?,
        kind: row.get(1)?,
        revision: row.get(2)?,
        envelope: row.get(3)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    #[test]
    fn vault_meta_is_a_singleton_and_round_trips_opaque_bytes() {
        let store = test_store();
        let repository = store.vault_meta();
        assert_eq!(repository.get().unwrap(), None);
        assert!(!repository.update(VaultMetaPatch::default()).unwrap());
        repository
            .create(&NewVaultMeta {
                envelope: vec![0, 1, 255],
            })
            .unwrap();
        assert_eq!(
            repository.get().unwrap(),
            Some(VaultMeta {
                envelope: vec![0, 1, 255]
            })
        );
        assert!(
            repository
                .create(&NewVaultMeta { envelope: vec![9] })
                .is_err()
        );
        assert!(repository.update(VaultMetaPatch::default()).unwrap());
        assert_eq!(repository.get().unwrap().unwrap().envelope, vec![0, 1, 255]);
        repository
            .update(VaultMetaPatch {
                envelope: RequiredPatch::Set(vec![7, 8]),
            })
            .unwrap();
        assert_eq!(repository.get().unwrap().unwrap().envelope, vec![7, 8]);
        assert!(repository.delete().unwrap());
    }

    #[test]
    fn vault_record_round_trip_and_required_patches() {
        let store = test_store();
        let repository = store.vault_records();
        let original = VaultRecord {
            id: "record-1".into(),
            kind: "api-key".into(),
            revision: 4,
            envelope: vec![1, 0, 24, 255],
        };
        repository
            .create(&NewVaultRecord {
                id: original.id.clone(),
                kind: original.kind.clone(),
                revision: original.revision,
                envelope: original.envelope.clone(),
            })
            .unwrap();
        assert_eq!(repository.get("record-1").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            repository
                .update("record-1", VaultRecordPatch::default())
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", VaultRecordPatch::default())
                .unwrap()
        );
        assert_eq!(repository.get("record-1").unwrap(), Some(original));

        repository
            .update(
                "record-1",
                VaultRecordPatch {
                    revision: RequiredPatch::Set(5),
                    envelope: RequiredPatch::Set(vec![9, 8, 7]),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("record-1").unwrap(),
            Some(VaultRecord {
                id: "record-1".into(),
                kind: "api-key".into(),
                revision: 5,
                envelope: vec![9, 8, 7],
            })
        );
        assert!(repository.delete("record-1").unwrap());
    }
}
