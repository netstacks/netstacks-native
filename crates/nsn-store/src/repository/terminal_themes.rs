use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_required, update_by_id};
use crate::RequiredPatch;
use crate::error::Result;

/// A terminal colour theme. `definition` is opaque JSON owned by `nsn-term`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalTheme {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Opaque JSON colour and attribute definition.
    pub definition: String,
    /// Whether this is one of the twelve built-in themes.
    pub is_builtin: bool,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a terminal theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTerminalTheme {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Opaque JSON definition.
    pub definition: String,
    /// Whether this theme is built in.
    pub is_builtin: bool,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable terminal-theme fields. An all-`Keep` patch executes no SQL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalThemePatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Replace or retain the opaque JSON definition.
    pub definition: RequiredPatch<String>,
    /// Replace or retain the built-in marker.
    pub is_builtin: RequiredPatch<bool>,
    /// Replace or retain the modification timestamp.
    pub updated_at: RequiredPatch<i64>,
}

/// Repository for `terminal_themes`.
pub struct TerminalThemeRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> TerminalThemeRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a terminal theme.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewTerminalTheme) -> Result<()> {
        self.connection.execute(
            "INSERT INTO terminal_themes \
             (id, name, definition, is_builtin, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                new.id,
                new.name,
                new.definition,
                new.is_builtin,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a theme by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<TerminalTheme>> {
        optional(self.connection.query_row(
            "SELECT id, name, definition, is_builtin, created_at, updated_at \
             FROM terminal_themes WHERE id = ?1",
            [id],
            map_theme,
        ))
    }

    /// List themes by display name.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<TerminalTheme>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, definition, is_builtin, created_at, updated_at \
             FROM terminal_themes ORDER BY name, id",
        )?;
        let rows = statement.query_map([], map_theme)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update. Returns `false` for an all-`Keep` patch or a missing theme.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: TerminalThemePatch) -> Result<bool> {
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
            "is_builtin = ?",
            patch.is_builtin,
        );
        push_required(
            &mut assignments,
            &mut values,
            "updated_at = ?",
            patch.updated_at,
        );
        update_by_id(
            self.connection,
            "terminal_themes",
            &assignments,
            &mut values,
            id,
        )
    }

    /// Delete a theme. Sessions referencing it fall back to `NULL`.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "terminal_themes", id)
    }
}

fn map_theme(row: &Row<'_>) -> rusqlite::Result<TerminalTheme> {
    Ok(TerminalTheme {
        id: row.get(0)?,
        name: row.get(1)?,
        definition: row.get(2)?,
        is_builtin: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    #[test]
    fn terminal_theme_round_trip_and_required_patches() {
        let store = test_store();
        let repository = store.terminal_themes();
        let original = TerminalTheme {
            id: "theme-1".into(),
            name: "Custom".into(),
            definition: "{\"background\":\"#000000\"}".into(),
            is_builtin: false,
            created_at: 10,
            updated_at: 11,
        };
        repository
            .create(&NewTerminalTheme {
                id: original.id.clone(),
                name: original.name.clone(),
                definition: original.definition.clone(),
                is_builtin: original.is_builtin,
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(repository.get("theme-1").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            !repository
                .update("theme-1", TerminalThemePatch::default())
                .unwrap()
        );
        assert_eq!(repository.get("theme-1").unwrap(), Some(original));

        repository
            .update(
                "theme-1",
                TerminalThemePatch {
                    name: RequiredPatch::Set("Built in".into()),
                    definition: RequiredPatch::Set("opaque-not-parsed".into()),
                    is_builtin: RequiredPatch::Set(true),
                    updated_at: RequiredPatch::Set(12),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("theme-1").unwrap(),
            Some(TerminalTheme {
                id: "theme-1".into(),
                name: "Built in".into(),
                definition: "opaque-not-parsed".into(),
                is_builtin: true,
                created_at: 10,
                updated_at: 12,
            })
        );
        assert!(repository.delete("theme-1").unwrap());
    }
}
