use rusqlite::{Connection, Row};

use super::{optional, push_required};
use crate::RequiredPatch;
use crate::error::Result;

/// One application setting. `value` is an opaque string, often JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    /// The stable setting key.
    pub key: String,
    /// The setting value, interpreted by its consumer.
    pub value: String,
    /// The last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSetting {
    /// The stable setting key.
    pub key: String,
    /// The setting value.
    pub value: String,
    /// The creation/update timestamp.
    pub updated_at: i64,
}

/// Mutable setting fields. An all-`Keep` patch executes no SQL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingPatch {
    /// Replace or retain the value.
    pub value: RequiredPatch<String>,
    /// Replace or retain the timestamp.
    pub updated_at: RequiredPatch<i64>,
}

/// Repository for the `settings` table.
pub struct SettingRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> SettingRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a setting.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewSetting) -> Result<()> {
        self.connection.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
            (&new.key, &new.value, new.updated_at),
        )?;
        Ok(())
    }

    /// Fetch a setting by key.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, key: &str) -> Result<Option<Setting>> {
        optional(self.connection.query_row(
            "SELECT key, value, updated_at FROM settings WHERE key = ?1",
            [key],
            map_setting,
        ))
    }

    /// List settings in key order.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<Setting>> {
        let mut statement = self
            .connection
            .prepare("SELECT key, value, updated_at FROM settings ORDER BY key")?;
        let rows = statement.query_map([], map_setting)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update. Returns `false` for an all-`Keep` patch or a missing key.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, key: &str, patch: SettingPatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "value = ?", patch.value);
        push_required(
            &mut assignments,
            &mut values,
            "updated_at = ?",
            patch.updated_at,
        );
        // The settings primary key is named `key`, so use its fixed statement.
        if assignments.is_empty() {
            return Ok(false);
        }
        let sql = format!(
            "UPDATE settings SET {} WHERE key = ?",
            assignments.join(", ")
        );
        values.push(rusqlite::types::Value::Text(key.to_owned()));
        Ok(self
            .connection
            .execute(&sql, rusqlite::params_from_iter(values.iter()))?
            > 0)
    }

    /// Delete a setting, returning whether it existed.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, key: &str) -> Result<bool> {
        delete_by_key(self.connection, key)
    }
}

fn delete_by_key(connection: &Connection, key: &str) -> Result<bool> {
    Ok(connection.execute("DELETE FROM settings WHERE key = ?1", [key])? > 0)
}

fn map_setting(row: &Row<'_>) -> rusqlite::Result<Setting> {
    Ok(Setting {
        key: row.get(0)?,
        value: row.get(1)?,
        updated_at: row.get(2)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    #[test]
    fn setting_round_trip_and_required_patches() {
        let store = test_store();
        let repository = store.settings();
        let original = Setting {
            key: "appearance.theme".into(),
            value: "{\"name\":\"dark\"}".into(),
            updated_at: 10,
        };
        repository
            .create(&NewSetting {
                key: original.key.clone(),
                value: original.value.clone(),
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(
            repository.get(&original.key).unwrap(),
            Some(original.clone())
        );
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);

        assert!(
            !repository
                .update(&original.key, SettingPatch::default())
                .unwrap()
        );
        assert_eq!(repository.get(&original.key).unwrap(), Some(original));

        repository
            .update(
                "appearance.theme",
                SettingPatch {
                    value: RequiredPatch::Set("plain-text".into()),
                    updated_at: RequiredPatch::Set(11),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("appearance.theme").unwrap(),
            Some(Setting {
                key: "appearance.theme".into(),
                value: "plain-text".into(),
                updated_at: 11,
            })
        );
        assert!(repository.delete("appearance.theme").unwrap());
        assert_eq!(repository.get("appearance.theme").unwrap(), None);
    }
}
