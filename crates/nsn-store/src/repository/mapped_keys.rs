use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// A global mapped key: a chord that types a command. A secret command is not
/// stored here; `vault_record_id` names the vault record that holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappedKey {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// The key chord in the shortcut grammar, such as `ctrl-shift-1`.
    pub chord: String,
    /// The command; null when the command is secret.
    pub command: Option<String>,
    /// What the key is for.
    pub description: String,
    /// Whether the command is held in the vault.
    pub is_secret: bool,
    /// The vault record of a secret command.
    pub vault_record_id: Option<String>,
    /// List order.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a mapped key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewMappedKey {
    /// Stable identifier.
    pub id: String,
    /// The key chord.
    pub chord: String,
    /// The command; `None` when secret.
    pub command: Option<String>,
    /// What the key is for.
    pub description: String,
    /// Whether the command is held in the vault.
    pub is_secret: bool,
    /// The vault record of a secret command.
    pub vault_record_id: Option<String>,
    /// List order.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable mapped-key fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MappedKeyPatch {
    /// Replace or retain the chord.
    pub chord: RequiredPatch<String>,
    /// Set, clear, or retain the command.
    pub command: Patch<String>,
    /// Replace or retain the description.
    pub description: RequiredPatch<String>,
    /// Replace or retain the secret flag.
    pub is_secret: RequiredPatch<bool>,
    /// Set, clear, or retain the vault record.
    pub vault_record_id: Patch<String>,
}

/// Repository for `mapped_keys`.
pub struct MappedKeyRepository<'connection> {
    connection: &'connection Connection,
}

const COLUMNS: &str = "id, chord, command, description, is_secret, vault_record_id, position, \
                       created_at, updated_at";

impl<'connection> MappedKeyRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a mapped key.
    /// # Errors
    /// Returns an error if SQLite rejects the operation, including a chord
    /// another mapped key already holds.
    pub fn create(&self, new: &NewMappedKey) -> Result<()> {
        self.connection.execute(
            &format!(
                "INSERT INTO mapped_keys ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
            ),
            params![
                new.id,
                new.chord,
                new.command,
                new.description,
                new.is_secret,
                new.vault_record_id,
                new.position,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a mapped key by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<MappedKey>> {
        optional(self.connection.query_row(
            &format!("SELECT {COLUMNS} FROM mapped_keys WHERE id = ?1"),
            [id],
            map_key,
        ))
    }

    /// List mapped keys in list order.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<MappedKey>> {
        let mut statement = self.connection.prepare(&format!(
            "SELECT {COLUMNS} FROM mapped_keys ORDER BY position, created_at, id"
        ))?;
        let rows = statement.query_map([], map_key)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// The position after the last mapped key.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn next_position(&self) -> Result<i64> {
        Ok(self.connection.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM mapped_keys",
            [],
            |row| row.get(0),
        )?)
    }

    /// Apply a typed update and return whether the mapped key exists.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: MappedKeyPatch, updated_at: i64) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "chord = ?", patch.chord);
        push_patch(
            &mut assignments,
            &mut values,
            "command = ?",
            "command = NULL",
            patch.command,
        );
        push_required(
            &mut assignments,
            &mut values,
            "description = ?",
            patch.description,
        );
        push_required(
            &mut assignments,
            &mut values,
            "is_secret = ?",
            patch.is_secret,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "vault_record_id = ?",
            "vault_record_id = NULL",
            patch.vault_record_id,
        );
        update_by_id(
            self.connection,
            "mapped_keys",
            &assignments,
            &mut values,
            id,
            Some(updated_at),
        )
    }

    /// Delete a mapped key.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "mapped_keys", id)
    }
}

fn map_key(row: &Row<'_>) -> rusqlite::Result<MappedKey> {
    Ok(MappedKey {
        id: row.get(0)?,
        chord: row.get(1)?,
        command: row.get(2)?,
        description: row.get(3)?,
        is_secret: row.get(4)?,
        vault_record_id: row.get(5)?,
        position: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    fn new(id: &str, chord: &str, position: i64) -> NewMappedKey {
        NewMappedKey {
            id: id.into(),
            chord: chord.into(),
            command: Some("show version".into()),
            description: "Version".into(),
            is_secret: false,
            vault_record_id: None,
            position,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn mapped_key_round_trip_and_set_clear_keep() {
        let store = test_store();
        let repository = store.mapped_keys();
        repository.create(&new("a", "ctrl-shift-1", 0)).unwrap();
        let original = repository.get("a").unwrap().unwrap();
        assert_eq!(original.command.as_deref(), Some("show version"));
        assert!(!original.is_secret);

        assert!(
            repository
                .update("a", MappedKeyPatch::default(), 9)
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", MappedKeyPatch::default(), 9)
                .unwrap()
        );
        assert_eq!(repository.get("a").unwrap().unwrap(), original);

        repository
            .update(
                "a",
                MappedKeyPatch {
                    chord: RequiredPatch::Set("ctrl-shift-2".into()),
                    command: Patch::Clear,
                    description: RequiredPatch::Set("Secret one".into()),
                    is_secret: RequiredPatch::Set(true),
                    vault_record_id: Patch::Clear,
                },
                9,
            )
            .unwrap();
        assert_eq!(
            repository.get("a").unwrap().unwrap(),
            MappedKey {
                chord: "ctrl-shift-2".into(),
                command: None,
                description: "Secret one".into(),
                is_secret: true,
                updated_at: 9,
                ..original
            }
        );
    }

    #[test]
    fn list_is_in_position_order_and_delete_reports_existence() {
        let store = test_store();
        let repository = store.mapped_keys();
        assert_eq!(repository.next_position().unwrap(), 0);
        repository.create(&new("1", "ctrl-1", 2)).unwrap();
        repository.create(&new("2", "ctrl-2", 0)).unwrap();
        repository.create(&new("3", "ctrl-3", 1)).unwrap();
        let ids: Vec<_> = repository
            .list()
            .unwrap()
            .into_iter()
            .map(|key| key.id)
            .collect();
        assert_eq!(ids, ["2", "3", "1"]);
        assert_eq!(repository.next_position().unwrap(), 3);
        assert!(repository.delete("2").unwrap());
        assert!(!repository.delete("2").unwrap());
        assert_eq!(repository.get("2").unwrap(), None);
    }

    #[test]
    fn a_chord_belongs_to_one_mapped_key() {
        let store = test_store();
        let repository = store.mapped_keys();
        repository.create(&new("a", "ctrl-1", 0)).unwrap();
        assert!(repository.create(&new("b", "ctrl-1", 1)).is_err());
        assert!(repository.create(&new("a", "ctrl-2", 1)).is_err());
    }
}
