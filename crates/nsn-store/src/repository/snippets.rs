use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// A saved text snippet. Snippets are stored unencrypted and hold no secrets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The text inserted at the prompt.
    pub body: String,
    /// Optional folder the list groups it under.
    pub folder: Option<String>,
    /// Optional host the snippet is limited to.
    pub host_filter: Option<String>,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a snippet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSnippet {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The text inserted at the prompt.
    pub body: String,
    /// Optional folder.
    pub folder: Option<String>,
    /// Optional host filter.
    pub host_filter: Option<String>,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable snippet fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnippetPatch {
    /// Replace or retain the name.
    pub name: RequiredPatch<String>,
    /// Replace or retain the body.
    pub body: RequiredPatch<String>,
    /// Set, clear, or retain the folder.
    pub folder: Patch<String>,
    /// Set, clear, or retain the host filter.
    pub host_filter: Patch<String>,
}

/// Repository for `snippets`.
pub struct SnippetRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> SnippetRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a snippet.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewSnippet) -> Result<()> {
        self.connection.execute(
            "INSERT INTO snippets (id, name, body, folder, host_filter, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                new.id,
                new.name,
                new.body,
                new.folder,
                new.host_filter,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a snippet by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<Snippet>> {
        optional(self.connection.query_row(
            "SELECT id, name, body, folder, host_filter, created_at, updated_at \
             FROM snippets WHERE id = ?1",
            [id],
            map_snippet,
        ))
    }

    /// List snippets by name, case-insensitively.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<Snippet>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, body, folder, host_filter, created_at, updated_at \
             FROM snippets ORDER BY name COLLATE NOCASE, id",
        )?;
        let rows = statement.query_map([], map_snippet)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the snippet exists.
    /// Any assignment also writes `updated_at`; an all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: SnippetPatch, updated_at: i64) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "name = ?", patch.name);
        push_required(&mut assignments, &mut values, "body = ?", patch.body);
        push_patch(
            &mut assignments,
            &mut values,
            "folder = ?",
            "folder = NULL",
            patch.folder,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "host_filter = ?",
            "host_filter = NULL",
            patch.host_filter,
        );
        update_by_id(
            self.connection,
            "snippets",
            &assignments,
            &mut values,
            id,
            Some(updated_at),
        )
    }

    /// Delete a snippet.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "snippets", id)
    }
}

fn map_snippet(row: &Row<'_>) -> rusqlite::Result<Snippet> {
    Ok(Snippet {
        id: row.get(0)?,
        name: row.get(1)?,
        body: row.get(2)?,
        folder: row.get(3)?,
        host_filter: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    fn new(id: &str, name: &str) -> NewSnippet {
        NewSnippet {
            id: id.into(),
            name: name.into(),
            body: "show version".into(),
            folder: Some("Cisco".into()),
            host_filter: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn snippet_round_trip_and_set_clear_keep() {
        let store = test_store();
        let repository = store.snippets();
        repository.create(&new("a", "Version")).unwrap();
        let original = repository.get("a").unwrap().unwrap();
        assert_eq!(original.folder.as_deref(), Some("Cisco"));
        assert_eq!(original.host_filter, None);

        assert!(repository.update("a", SnippetPatch::default(), 9).unwrap());
        assert!(
            !repository
                .update("missing", SnippetPatch::default(), 9)
                .unwrap()
        );
        assert_eq!(repository.get("a").unwrap().unwrap(), original);

        repository
            .update(
                "a",
                SnippetPatch {
                    name: RequiredPatch::Set("Clock".into()),
                    body: RequiredPatch::Set("show clock\nshow ntp".into()),
                    folder: Patch::Clear,
                    host_filter: Patch::Set("core-*".into()),
                },
                9,
            )
            .unwrap();
        assert_eq!(
            repository.get("a").unwrap().unwrap(),
            Snippet {
                name: "Clock".into(),
                body: "show clock\nshow ntp".into(),
                folder: None,
                host_filter: Some("core-*".into()),
                updated_at: 9,
                ..original
            }
        );
    }

    #[test]
    fn list_is_by_name_ignoring_case_and_delete_reports_existence() {
        let store = test_store();
        let repository = store.snippets();
        repository.create(&new("1", "banana")).unwrap();
        repository.create(&new("2", "Apple")).unwrap();
        repository.create(&new("3", "cherry")).unwrap();
        let names: Vec<_> = repository
            .list()
            .unwrap()
            .into_iter()
            .map(|snippet| snippet.name)
            .collect();
        assert_eq!(names, ["Apple", "banana", "cherry"]);
        assert!(repository.delete("2").unwrap());
        assert!(!repository.delete("2").unwrap());
        assert_eq!(repository.get("2").unwrap(), None);
        assert_eq!(repository.list().unwrap().len(), 2);
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let store = test_store();
        let repository = store.snippets();
        repository.create(&new("a", "One")).unwrap();
        assert!(repository.create(&new("a", "Two")).is_err());
    }
}
