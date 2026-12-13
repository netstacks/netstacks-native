use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// One sanitized clipboard-history entry with its provenance and pin state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Content after credential scrubbing.
    pub content: String,
    /// Provenance such as `selection`, `paste`, or `osc52`.
    pub source: String,
    /// Optional saved-session reference, cleared when that session is deleted.
    pub session_id: Option<String>,
    /// Creation timestamp used for retention.
    pub created_at: i64,
    /// Whether retention must preserve this entry.
    pub pinned: bool,
}

/// Values required to create a sanitized clip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewClip {
    /// Stable identifier.
    pub id: String,
    /// Sanitized content.
    pub content: String,
    /// Provenance string.
    pub source: String,
    /// Optional saved-session reference, cleared when that session is deleted.
    pub session_id: Option<String>,
    /// Creation timestamp.
    pub created_at: i64,
    /// Pin state.
    pub pinned: bool,
}

/// Mutable clip fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipPatch {
    /// Replace or retain sanitized content.
    pub content: RequiredPatch<String>,
    /// Replace or retain provenance.
    pub source: RequiredPatch<String>,
    /// Set, clear, or retain the saved-session reference.
    pub session_id: Patch<String>,
    /// Replace or retain the pin state.
    pub pinned: RequiredPatch<bool>,
}

/// Repository for sanitized `clips`.
pub struct ClipRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> ClipRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a clip. Callers must sanitize content before this operation.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewClip) -> Result<()> {
        self.connection.execute(
            "INSERT INTO clips (id, content, source, session_id, created_at, pinned) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                new.id,
                new.content,
                new.source,
                new.session_id,
                new.created_at,
                new.pinned
            ],
        )?;
        Ok(())
    }

    /// Fetch a clip by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<Clip>> {
        optional(self.connection.query_row(
            "SELECT id, content, source, session_id, created_at, pinned \
             FROM clips WHERE id = ?1",
            [id],
            map_clip,
        ))
    }

    /// List clips newest first.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<Clip>> {
        let mut statement = self.connection.prepare(
            "SELECT id, content, source, session_id, created_at, pinned \
             FROM clips ORDER BY created_at DESC, id",
        )?;
        let rows = statement.query_map([], map_clip)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the clip exists.
    /// An all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: ClipPatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "content = ?", patch.content);
        push_required(&mut assignments, &mut values, "source = ?", patch.source);
        push_patch(
            &mut assignments,
            &mut values,
            "session_id = ?",
            "session_id = NULL",
            patch.session_id,
        );
        push_required(&mut assignments, &mut values, "pinned = ?", patch.pinned);
        update_by_id(
            self.connection,
            "clips",
            &assignments,
            &mut values,
            id,
            None,
        )
    }

    /// Delete a clip.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "clips", id)
    }

    /// Whether a pinned clip already holds exactly `content`.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn has_pinned_content(&self, content: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM clips WHERE pinned = 1 AND content = ?1)",
            [content],
            |row| row.get(0),
        )?)
    }

    /// Delete the unpinned clips that hold exactly `content`, so a repeated copy
    /// replaces its earlier entry instead of crowding the history.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete_unpinned_content(&self, content: &str) -> Result<usize> {
        Ok(self.connection.execute(
            "DELETE FROM clips WHERE pinned = 0 AND content = ?1",
            [content],
        )?)
    }

    /// Delete every unpinned clip and return how many were deleted.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete_all_unpinned(&self) -> Result<usize> {
        Ok(self
            .connection
            .execute("DELETE FROM clips WHERE pinned = 0", [])?)
    }

    /// Apply retention and return how many clips were deleted.
    ///
    /// Unpinned clips created before `oldest_kept` are deleted, then every
    /// unpinned clip beyond the newest `keep_unpinned`. Pinned clips are never
    /// deleted and do not count toward `keep_unpinned`.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn prune(&self, keep_unpinned: usize, oldest_kept: i64) -> Result<usize> {
        let keep = i64::try_from(keep_unpinned).unwrap_or(i64::MAX);
        let aged = self.connection.execute(
            "DELETE FROM clips WHERE pinned = 0 AND created_at < ?1",
            [oldest_kept],
        )?;
        let surplus = self.connection.execute(
            "DELETE FROM clips WHERE pinned = 0 AND id NOT IN \
             (SELECT id FROM clips WHERE pinned = 0 ORDER BY created_at DESC, id LIMIT ?1)",
            [keep],
        )?;
        Ok(aged + surplus)
    }
}

fn map_clip(row: &Row<'_>) -> rusqlite::Result<Clip> {
    Ok(Clip {
        id: row.get(0)?,
        content: row.get(1)?,
        source: row.get(2)?,
        session_id: row.get(3)?,
        created_at: row.get(4)?,
        pinned: row.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::{create_test_session, test_store};

    #[test]
    fn delete_all_unpinned_keeps_the_pinned() {
        let store = test_store();
        let repository = store.clips();
        for (id, pinned) in [("a", false), ("b", true), ("c", false)] {
            repository
                .create(&NewClip {
                    id: id.into(),
                    content: format!("text {id}"),
                    source: "selection".into(),
                    session_id: None,
                    created_at: 1,
                    pinned,
                })
                .unwrap();
        }
        assert_eq!(repository.delete_all_unpinned().unwrap(), 2);
        assert_eq!(repository.delete_all_unpinned().unwrap(), 0);
        let left: Vec<_> = repository
            .list()
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(left, ["b"]);
    }
    #[test]
    fn clip_round_trip_and_set_clear_keep() {
        let store = test_store();
        create_test_session(&store, "live-session");
        create_test_session(&store, "other-session");
        let repository = store.clips();
        let original = Clip {
            id: "clip-1".into(),
            content: "show version".into(),
            source: "selection".into(),
            session_id: Some("live-session".into()),
            created_at: 10,
            pinned: false,
        };
        repository
            .create(&NewClip {
                id: original.id.clone(),
                content: original.content.clone(),
                source: original.source.clone(),
                session_id: original.session_id.clone(),
                created_at: original.created_at,
                pinned: original.pinned,
            })
            .unwrap();
        assert_eq!(repository.get("clip-1").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(repository.update("clip-1", ClipPatch::default()).unwrap());
        assert!(!repository.update("missing", ClipPatch::default()).unwrap());
        assert_eq!(repository.get("clip-1").unwrap(), Some(original.clone()));

        repository
            .update(
                "clip-1",
                ClipPatch {
                    content: RequiredPatch::Set("show clock".into()),
                    source: RequiredPatch::Set("osc52".into()),
                    session_id: Patch::Clear,
                    pinned: RequiredPatch::Set(true),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("clip-1").unwrap(),
            Some(Clip {
                content: "show clock".into(),
                source: "osc52".into(),
                session_id: None,
                pinned: true,
                ..original.clone()
            })
        );

        repository
            .update(
                "clip-1",
                ClipPatch {
                    content: RequiredPatch::Keep,
                    source: RequiredPatch::Keep,
                    session_id: Patch::Set("other-session".into()),
                    pinned: RequiredPatch::Keep,
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("clip-1").unwrap().unwrap().session_id,
            Some("other-session".into())
        );
        assert!(repository.delete("clip-1").unwrap());
    }

    fn clip(id: &str, content: &str, created_at: i64, pinned: bool) -> NewClip {
        NewClip {
            id: id.into(),
            content: content.into(),
            source: "selection".into(),
            session_id: None,
            created_at,
            pinned,
        }
    }

    fn ids(repository: &ClipRepository<'_>) -> Vec<String> {
        repository
            .list()
            .unwrap()
            .into_iter()
            .map(|clip| clip.id)
            .collect()
    }

    #[test]
    fn retention_drops_old_and_surplus_unpinned_clips_but_never_pinned_ones() {
        let store = test_store();
        let repository = store.clips();
        repository
            .create(&clip("pinned-old", "keep me", 1, true))
            .unwrap();
        for (id, at) in [("a", 10), ("b", 20), ("c", 30), ("d", 40)] {
            repository.create(&clip(id, id, at, false)).unwrap();
        }

        // Age: everything before 15 goes, pinned or not counted.
        assert_eq!(repository.prune(10, 15).unwrap(), 1);
        assert_eq!(ids(&repository), ["d", "c", "b", "pinned-old"]);

        // Count: keep the newest two unpinned clips.
        assert_eq!(repository.prune(2, 0).unwrap(), 1);
        assert_eq!(ids(&repository), ["d", "c", "pinned-old"]);

        // A zero count and a future cutoff still leave the pinned clip.
        assert_eq!(repository.prune(0, i64::MAX).unwrap(), 2);
        assert_eq!(ids(&repository), ["pinned-old"]);
        assert_eq!(repository.prune(0, i64::MAX).unwrap(), 0);
    }

    #[test]
    fn repeated_content_is_found_for_replacement() {
        let store = test_store();
        let repository = store.clips();
        repository
            .create(&clip("old", "show version", 1, false))
            .unwrap();
        repository
            .create(&clip("pin", "show clock", 2, true))
            .unwrap();
        assert!(repository.has_pinned_content("show clock").unwrap());
        assert!(!repository.has_pinned_content("show version").unwrap());
        assert_eq!(
            repository.delete_unpinned_content("show version").unwrap(),
            1
        );
        assert_eq!(repository.delete_unpinned_content("show clock").unwrap(), 0);
        assert_eq!(ids(&repository), ["pin"]);
    }
}
