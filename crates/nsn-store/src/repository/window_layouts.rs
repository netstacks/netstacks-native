use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_required, update_by_id};
use crate::RequiredPatch;
use crate::error::Result;

/// A saved native-window or split-pane layout. `definition` is opaque JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowLayout {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Opaque JSON describing windows, panes, and disconnected tab restoration.
    pub definition: String,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a window layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWindowLayout {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Opaque JSON definition.
    pub definition: String,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable window-layout fields. An all-`Keep` patch executes no SQL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowLayoutPatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Replace or retain the opaque JSON definition.
    pub definition: RequiredPatch<String>,
    /// Replace or retain the modification timestamp.
    pub updated_at: RequiredPatch<i64>,
}

/// Repository for `window_layouts`.
pub struct WindowLayoutRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> WindowLayoutRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a window layout.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewWindowLayout) -> Result<()> {
        self.connection.execute(
            "INSERT INTO window_layouts (id, name, definition, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                new.id,
                new.name,
                new.definition,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a layout by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<WindowLayout>> {
        optional(self.connection.query_row(
            "SELECT id, name, definition, created_at, updated_at \
             FROM window_layouts WHERE id = ?1",
            [id],
            map_layout,
        ))
    }

    /// List layouts by display name.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<WindowLayout>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, definition, created_at, updated_at \
             FROM window_layouts ORDER BY name, id",
        )?;
        let rows = statement.query_map([], map_layout)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update. Returns `false` for an all-`Keep` patch or a missing layout.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: WindowLayoutPatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "name = ?", patch.name);
        push_required(
            &mut assignments,
            &mut values,
            "definition = ?",
            patch.definition,
        );
        push_required(
            &mut assignments,
            &mut values,
            "updated_at = ?",
            patch.updated_at,
        );
        update_by_id(
            self.connection,
            "window_layouts",
            &assignments,
            &mut values,
            id,
        )
    }

    /// Delete a layout.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "window_layouts", id)
    }
}

fn map_layout(row: &Row<'_>) -> rusqlite::Result<WindowLayout> {
    Ok(WindowLayout {
        id: row.get(0)?,
        name: row.get(1)?,
        definition: row.get(2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    #[test]
    fn window_layout_round_trip_and_required_patches() {
        let store = test_store();
        let repository = store.window_layouts();
        let original = WindowLayout {
            id: "layout-1".into(),
            name: "Two panes".into(),
            definition: "{\"split\":\"vertical\"}".into(),
            created_at: 10,
            updated_at: 11,
        };
        repository
            .create(&NewWindowLayout {
                id: original.id.clone(),
                name: original.name.clone(),
                definition: original.definition.clone(),
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(repository.get("layout-1").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            !repository
                .update("layout-1", WindowLayoutPatch::default())
                .unwrap()
        );
        assert_eq!(repository.get("layout-1").unwrap(), Some(original));

        repository
            .update(
                "layout-1",
                WindowLayoutPatch {
                    name: RequiredPatch::Set("Three panes".into()),
                    definition: RequiredPatch::Set("opaque".into()),
                    updated_at: RequiredPatch::Set(12),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("layout-1").unwrap(),
            Some(WindowLayout {
                id: "layout-1".into(),
                name: "Three panes".into(),
                definition: "opaque".into(),
                created_at: 10,
                updated_at: 12,
            })
        );
        assert!(repository.delete("layout-1").unwrap());
    }
}
