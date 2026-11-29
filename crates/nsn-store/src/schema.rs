//! Ordered, transactional SQLite schema migrations.

use rusqlite::Connection;

use crate::error::{Result, StoreError};

/// The newest schema version understood by this build.
pub const SCHEMA_VERSION: u32 = 1;

struct Migration {
    version: u32,
    sql: &'static str,
}

// Each entry is committed independently. New versions must only be appended.
const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: r"
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE folders (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    parent_id TEXT REFERENCES folders(id) ON DELETE SET NULL,
    position INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE credential_profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    username TEXT,
    vault_record_id TEXT REFERENCES vault_records(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE vault_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    envelope BLOB NOT NULL
);

CREATE TABLE vault_records (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    revision INTEGER NOT NULL,
    envelope BLOB NOT NULL
);

CREATE TABLE terminal_themes (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    definition TEXT NOT NULL,
    is_builtin INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE jump_hosts (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL,
    credential_profile_id TEXT REFERENCES credential_profiles(id) ON DELETE SET NULL,
    parent_jump_host_id TEXT REFERENCES jump_hosts(id) ON DELETE SET NULL,
    position INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE saved_sessions (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    folder_id TEXT REFERENCES folders(id) ON DELETE SET NULL,
    position INTEGER NOT NULL,
    protocol TEXT NOT NULL,
    host TEXT,
    port INTEGER,
    credential_profile_id TEXT REFERENCES credential_profiles(id) ON DELETE SET NULL,
    credential_override_id TEXT REFERENCES vault_records(id) ON DELETE SET NULL,
    jump_host_id TEXT REFERENCES jump_hosts(id) ON DELETE SET NULL,
    cli_flavour TEXT,
    terminal_theme_id TEXT REFERENCES terminal_themes(id) ON DELETE SET NULL,
    font_family TEXT,
    font_size INTEGER,
    scrollback_lines INTEGER NOT NULL,
    auto_reconnect INTEGER NOT NULL,
    console_host TEXT,
    console_port INTEGER,
    console_wake_delay_ms INTEGER,
    serial_device TEXT,
    serial_baud_rate INTEGER,
    serial_parity TEXT,
    serial_flow_control TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE tunnels (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    session_id TEXT NOT NULL REFERENCES saved_sessions(id) ON DELETE CASCADE,
    direction TEXT NOT NULL,
    listen_host TEXT NOT NULL,
    listen_port INTEGER NOT NULL,
    target_host TEXT,
    target_port INTEGER,
    enabled INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE host_keys (
    endpoint_host TEXT NOT NULL,
    endpoint_port INTEGER NOT NULL,
    key_type TEXT NOT NULL,
    public_key BLOB NOT NULL,
    fingerprint_sha256 TEXT NOT NULL,
    first_seen INTEGER NOT NULL,
    last_seen INTEGER NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('first-use', 'pinned', 'imported', 'controller')),
    PRIMARY KEY (endpoint_host, endpoint_port, key_type, fingerprint_sha256)
);

CREATE TABLE clips (
    id TEXT PRIMARY KEY,
    content TEXT NOT NULL,
    source TEXT NOT NULL,
    session_id TEXT,
    created_at INTEGER NOT NULL,
    pinned INTEGER NOT NULL
);

CREATE TABLE recordings (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    session_id TEXT,
    path TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    size_bytes INTEGER NOT NULL
);

CREATE TABLE highlight_rules (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    pattern TEXT NOT NULL,
    foreground TEXT,
    background TEXT,
    bold INTEGER NOT NULL,
    italic INTEGER NOT NULL,
    underline INTEGER NOT NULL,
    enabled INTEGER NOT NULL,
    position INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE controller_profiles (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    url TEXT NOT NULL,
    organization_slug TEXT NOT NULL,
    username TEXT NOT NULL,
    pinned_certificate_fingerprint TEXT,
    last_signed_in INTEGER
);

CREATE TABLE window_layouts (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    definition TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX saved_sessions_folder_position
    ON saved_sessions(folder_id, position);
CREATE INDEX saved_sessions_credential_profile
    ON saved_sessions(credential_profile_id);
CREATE INDEX tunnels_session ON tunnels(session_id);
CREATE INDEX host_keys_endpoint ON host_keys(endpoint_host, endpoint_port);
CREATE INDEX vault_records_kind ON vault_records(kind);
CREATE INDEX clips_created_at ON clips(created_at);
CREATE INDEX recordings_started_at ON recordings(started_at);
CREATE INDEX highlight_rules_position ON highlight_rules(position);
",
}];

pub(crate) fn migrate(connection: &mut Connection) -> Result<()> {
    let current = schema_version(connection)?;
    if current > SCHEMA_VERSION {
        return Err(StoreError::FutureSchema {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }

    for migration in MIGRATIONS
        .iter()
        .filter(|migration| migration.version > current)
    {
        let transaction = connection.transaction()?;
        transaction.execute_batch(migration.sql)?;
        // The version is a compile-time integer, never caller-controlled SQL.
        transaction.execute_batch(&format!("PRAGMA user_version = {}", migration.version))?;
        transaction.commit()?;
    }
    Ok(())
}

pub(crate) fn schema_version(connection: &Connection) -> Result<u32> {
    Ok(connection.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn schema_dump(connection: &Connection) -> String {
        let mut statement = connection
            .prepare(
                "SELECT type, name, tbl_name, sql FROM sqlite_master \
                 WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
            )
            .unwrap();
        let rows = statement
            .query_map([], |row| {
                Ok(format!(
                    "{}|{}|{}|{}\n",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?
                ))
            })
            .unwrap();
        rows.collect::<std::result::Result<String, _>>().unwrap()
    }

    #[test]
    fn empty_and_every_prior_version_converge_on_the_same_schema() {
        let temp = TempDir::new();
        let empty_path = temp.path().join("empty.db");
        let empty = crate::Store::open(&empty_path).unwrap();
        let expected = schema_dump(&empty.connection);
        assert_eq!(schema_version(&empty.connection).unwrap(), SCHEMA_VERSION);

        for prior_version in 0..SCHEMA_VERSION {
            let path = temp.path().join(format!("prior-{prior_version}.db"));
            {
                let connection = Connection::open(&path).unwrap();
                connection
                    .execute_batch(&format!("PRAGMA user_version = {prior_version}"))
                    .unwrap();
            }
            let upgraded = crate::Store::open(&path).unwrap();
            assert_eq!(schema_dump(&upgraded.connection), expected);
            assert_eq!(
                schema_version(&upgraded.connection).unwrap(),
                SCHEMA_VERSION
            );
        }
    }

    #[test]
    fn migrations_are_strictly_ordered_and_start_at_one() {
        assert_eq!(MIGRATIONS.first().unwrap().version, 1);
        assert_eq!(MIGRATIONS.last().unwrap().version, SCHEMA_VERSION);
        assert!(
            MIGRATIONS
                .windows(2)
                .all(|pair| pair[0].version < pair[1].version)
        );
    }

    #[test]
    fn a_future_schema_is_refused_without_being_rewritten() {
        let temp = TempDir::new();
        let path = temp.path().join("future.db");
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch("PRAGMA user_version = 99")
                .unwrap();
        }

        assert!(matches!(
            crate::Store::open(&path),
            Err(StoreError::FutureSchema {
                found: 99,
                supported: SCHEMA_VERSION
            })
        ));
        let connection = Connection::open(path).unwrap();
        assert_eq!(schema_version(&connection).unwrap(), 99);
    }

    #[test]
    fn a_failed_migration_rolls_back_its_entire_transaction() {
        let temp = TempDir::new();
        let path = temp.path().join("rollback.db");
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch("CREATE TABLE clips (conflict TEXT); PRAGMA user_version = 0")
                .unwrap();
        }

        assert!(crate::Store::open(&path).is_err());
        let connection = Connection::open(path).unwrap();
        assert_eq!(schema_version(&connection).unwrap(), 0);
        let tables: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'settings'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            tables, 0,
            "tables created before the failure must be rolled back"
        );
        let conflicting_table: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'clips'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(conflicting_table, 1, "the pre-existing table is untouched");
    }
}
