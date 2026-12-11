use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, Recording, RequiredPatch};

/// Values required to create recording metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewRecording {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional saved-session reference, cleared when that session is deleted.
    pub session_id: Option<String>,
    /// Recording path.
    pub path: String,
    /// Start timestamp.
    pub started_at: i64,
    /// Optional end timestamp.
    pub ended_at: Option<i64>,
    /// Initial file size in bytes.
    pub size_bytes: i64,
    /// Recorded duration in milliseconds.
    pub duration_ms: i64,
    /// Terminal width in columns.
    pub columns: u16,
    /// Terminal height in rows.
    pub rows: u16,
}

/// Mutable recording metadata. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordingPatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Set, clear, or retain the saved-session reference.
    pub session_id: Patch<String>,
    /// Replace or retain the path.
    pub path: RequiredPatch<String>,
    /// Replace or retain the start timestamp.
    pub started_at: RequiredPatch<i64>,
    /// Set, clear, or retain the end timestamp.
    pub ended_at: Patch<i64>,
    /// Replace or retain the file size.
    pub size_bytes: RequiredPatch<i64>,
    /// Replace or retain the recorded duration.
    pub duration_ms: RequiredPatch<i64>,
    /// Replace or retain the terminal width.
    pub columns: RequiredPatch<u16>,
    /// Replace or retain the terminal height.
    pub rows: RequiredPatch<u16>,
}

/// Repository for `recordings` metadata.
pub struct RecordingRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> RecordingRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert recording metadata.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewRecording) -> Result<()> {
        self.connection.execute(
            "INSERT INTO recordings \
             (id, name, session_id, path, started_at, ended_at, size_bytes, \
              duration_ms, columns, rows) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                new.id,
                new.name,
                new.session_id,
                new.path,
                new.started_at,
                new.ended_at,
                new.size_bytes,
                new.duration_ms,
                new.columns,
                new.rows
            ],
        )?;
        Ok(())
    }

    /// Fetch recording metadata by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<Recording>> {
        optional(self.connection.query_row(
            "SELECT id, name, session_id, path, started_at, ended_at, size_bytes, \
                    duration_ms, columns, rows \
             FROM recordings WHERE id = ?1",
            [id],
            map_recording,
        ))
    }

    /// List recordings newest first.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<Recording>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, session_id, path, started_at, ended_at, size_bytes, \
                    duration_ms, columns, rows \
             FROM recordings ORDER BY started_at DESC, id",
        )?;
        let rows = statement.query_map([], map_recording)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the recording exists.
    /// An all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: RecordingPatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "name = ?", patch.name);
        push_patch(
            &mut assignments,
            &mut values,
            "session_id = ?",
            "session_id = NULL",
            patch.session_id,
        );
        push_required(&mut assignments, &mut values, "path = ?", patch.path);
        push_required(
            &mut assignments,
            &mut values,
            "started_at = ?",
            patch.started_at,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "ended_at = ?",
            "ended_at = NULL",
            patch.ended_at,
        );
        push_required(
            &mut assignments,
            &mut values,
            "size_bytes = ?",
            patch.size_bytes,
        );
        push_required(
            &mut assignments,
            &mut values,
            "duration_ms = ?",
            patch.duration_ms,
        );
        push_required(&mut assignments, &mut values, "columns = ?", patch.columns);
        push_required(&mut assignments, &mut values, "rows = ?", patch.rows);
        update_by_id(
            self.connection,
            "recordings",
            &assignments,
            &mut values,
            id,
            None,
        )
    }

    /// Delete recording metadata. The caller owns deletion of the recording file.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "recordings", id)
    }
}

fn map_recording(row: &Row<'_>) -> rusqlite::Result<Recording> {
    Ok(Recording {
        id: row.get(0)?,
        name: row.get(1)?,
        session_id: row.get(2)?,
        path: row.get(3)?,
        started_at: row.get(4)?,
        ended_at: row.get(5)?,
        size_bytes: row.get(6)?,
        duration_ms: row.get(7)?,
        columns: row.get(8)?,
        rows: row.get(9)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::{create_test_session, test_store};

    #[test]
    fn recording_round_trip_and_set_clear_keep() {
        let store = test_store();
        create_test_session(&store, "live-session");
        create_test_session(&store, "other-session");
        let repository = store.recordings();
        let original = Recording {
            id: "recording-1".into(),
            name: "Core session".into(),
            session_id: Some("live-session".into()),
            path: "recordings/core.cast".into(),
            started_at: 10,
            ended_at: Some(20),
            size_bytes: 1234,
            duration_ms: 10_000,
            columns: 120,
            rows: 40,
        };
        repository
            .create(&NewRecording {
                id: original.id.clone(),
                name: original.name.clone(),
                session_id: original.session_id.clone(),
                path: original.path.clone(),
                started_at: original.started_at,
                ended_at: original.ended_at,
                size_bytes: original.size_bytes,
                duration_ms: original.duration_ms,
                columns: original.columns,
                rows: original.rows,
            })
            .unwrap();
        assert_eq!(
            repository.get("recording-1").unwrap(),
            Some(original.clone())
        );
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            repository
                .update("recording-1", RecordingPatch::default())
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", RecordingPatch::default())
                .unwrap()
        );
        assert_eq!(
            repository.get("recording-1").unwrap(),
            Some(original.clone())
        );

        repository
            .update(
                "recording-1",
                RecordingPatch {
                    name: RequiredPatch::Set("Changed".into()),
                    session_id: Patch::Clear,
                    path: RequiredPatch::Set("recordings/changed.cast".into()),
                    started_at: RequiredPatch::Set(11),
                    ended_at: Patch::Clear,
                    size_bytes: RequiredPatch::Set(2000),
                    duration_ms: RequiredPatch::Set(9000),
                    columns: RequiredPatch::Set(100),
                    rows: RequiredPatch::Set(30),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("recording-1").unwrap(),
            Some(Recording {
                name: "Changed".into(),
                session_id: None,
                path: "recordings/changed.cast".into(),
                started_at: 11,
                ended_at: None,
                size_bytes: 2000,
                duration_ms: 9000,
                columns: 100,
                rows: 30,
                ..original.clone()
            })
        );

        repository
            .update(
                "recording-1",
                RecordingPatch {
                    name: RequiredPatch::Keep,
                    session_id: Patch::Set("other-session".into()),
                    path: RequiredPatch::Keep,
                    started_at: RequiredPatch::Keep,
                    ended_at: Patch::Set(30),
                    size_bytes: RequiredPatch::Keep,
                    duration_ms: RequiredPatch::Keep,
                    columns: RequiredPatch::Keep,
                    rows: RequiredPatch::Keep,
                },
            )
            .unwrap();
        let changed = repository.get("recording-1").unwrap().unwrap();
        assert_eq!(changed.session_id, Some("other-session".into()));
        assert_eq!(changed.ended_at, Some(30));
        assert!(repository.delete("recording-1").unwrap());
    }
}
