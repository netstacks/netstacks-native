use rusqlite::Connection;

use super::optional;
use crate::error::Result;

/// Repository for the `app_state` table: what the application remembers
/// between runs that is not a setting, such as the command palette's history.
/// A value is opaque text, read by its owner.
pub struct AppStateRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> AppStateRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// The value kept under `key`, if any.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, key: &str) -> Result<Option<String>> {
        optional(self.connection.query_row(
            "SELECT value FROM app_state WHERE key = ?1",
            [key],
            |row| row.get(0),
        ))
    }

    /// Keep `value` under `key`, replacing what was there.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn put(&self, key: &str, value: &str, updated_at: i64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO app_state (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value, \
             updated_at = excluded.updated_at",
            (key, value, updated_at),
        )?;
        Ok(())
    }

    /// Forget `key`, returning whether it was kept.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, key: &str) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM app_state WHERE key = ?1", [key])?
            > 0)
    }
}

#[cfg(test)]
mod tests {
    use crate::repository::test_store;

    #[test]
    fn app_state_round_trips_replaces_and_forgets() {
        let store = test_store();
        let state = store.app_state();
        assert_eq!(state.get("palette.history").unwrap(), None);
        state.put("palette.history", "[\"a\"]", 1).unwrap();
        assert_eq!(
            state.get("palette.history").unwrap().as_deref(),
            Some("[\"a\"]")
        );
        state.put("palette.history", "[\"b\",\"a\"]", 2).unwrap();
        assert_eq!(
            state.get("palette.history").unwrap().as_deref(),
            Some("[\"b\",\"a\"]")
        );
        assert!(state.delete("palette.history").unwrap());
        assert!(!state.delete("palette.history").unwrap());
        assert_eq!(state.get("palette.history").unwrap(), None);
    }

    #[test]
    fn app_state_is_separate_from_the_settings_registry() {
        let store = test_store();
        store.app_state().put("palette.history", "[]", 1).unwrap();
        assert_eq!(store.settings().list().unwrap(), vec![]);
    }
}
