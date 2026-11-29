use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// A saved-session folder in a user-defined tree and ordering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Parent folder, or `None` for a root folder.
    pub parent_id: Option<String>,
    /// Ordering among siblings.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewFolder {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional parent identifier.
    pub parent_id: Option<String>,
    /// Ordering among siblings.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable folder fields. An all-`Keep` patch executes no SQL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderPatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Set, clear, or retain the parent.
    pub parent_id: Patch<String>,
    /// Replace or retain the sibling position.
    pub position: RequiredPatch<i64>,
    /// Replace or retain the modification timestamp.
    pub updated_at: RequiredPatch<i64>,
}

/// Repository for the `folders` table.
pub struct FolderRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> FolderRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a folder.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewFolder) -> Result<()> {
        self.connection.execute(
            "INSERT INTO folders \
             (id, name, parent_id, position, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                new.id,
                new.name,
                new.parent_id,
                new.position,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a folder by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<Folder>> {
        optional(self.connection.query_row(
            "SELECT id, name, parent_id, position, created_at, updated_at \
             FROM folders WHERE id = ?1",
            [id],
            map_folder,
        ))
    }

    /// List folders by parent and display position.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<Folder>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, parent_id, position, created_at, updated_at \
             FROM folders ORDER BY parent_id, position, id",
        )?;
        let rows = statement.query_map([], map_folder)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update. Returns `false` for an all-`Keep` patch or a missing folder.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: FolderPatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "name = ?", patch.name);
        push_patch(
            &mut assignments,
            &mut values,
            "parent_id = ?",
            "parent_id = NULL",
            patch.parent_id,
        );
        push_required(
            &mut assignments,
            &mut values,
            "position = ?",
            patch.position,
        );
        push_required(
            &mut assignments,
            &mut values,
            "updated_at = ?",
            patch.updated_at,
        );
        update_by_id(self.connection, "folders", &assignments, &mut values, id)
    }

    /// Delete a folder. Children and sessions retain no dangling parent reference.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "folders", id)
    }
}

fn map_folder(row: &Row<'_>) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: row.get(0)?,
        name: row.get(1)?,
        parent_id: row.get(2)?,
        position: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    fn new_folder(id: &str, parent_id: Option<String>) -> NewFolder {
        NewFolder {
            id: id.into(),
            name: "Network".into(),
            parent_id,
            position: 2,
            created_at: 10,
            updated_at: 11,
        }
    }

    #[test]
    fn folder_round_trip_and_set_clear_keep() {
        let store = test_store();
        let repository = store.folders();
        repository.create(&new_folder("root", None)).unwrap();
        let new = new_folder("child", Some("root".into()));
        let original = Folder {
            id: new.id.clone(),
            name: new.name.clone(),
            parent_id: new.parent_id.clone(),
            position: new.position,
            created_at: new.created_at,
            updated_at: new.updated_at,
        };
        repository.create(&new).unwrap();
        assert_eq!(repository.get("child").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap().len(), 2);

        assert!(!repository.update("child", FolderPatch::default()).unwrap());
        assert_eq!(repository.get("child").unwrap(), Some(original.clone()));

        repository
            .update(
                "child",
                FolderPatch {
                    name: RequiredPatch::Set("Routers".into()),
                    parent_id: Patch::Clear,
                    position: RequiredPatch::Set(3),
                    updated_at: RequiredPatch::Set(12),
                },
            )
            .unwrap();
        let cleared = Folder {
            name: "Routers".into(),
            parent_id: None,
            position: 3,
            created_at: 10,
            updated_at: 12,
            ..original.clone()
        };
        assert_eq!(repository.get("child").unwrap(), Some(cleared));

        repository
            .update(
                "child",
                FolderPatch {
                    parent_id: Patch::Set("root".into()),
                    name: RequiredPatch::Keep,
                    position: RequiredPatch::Keep,
                    updated_at: RequiredPatch::Set(13),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("child").unwrap().unwrap().parent_id,
            Some("root".into())
        );
        assert!(repository.delete("child").unwrap());
    }
}
