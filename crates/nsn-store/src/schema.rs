//! Ordered, transactional SQLite schema migrations.

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{Result, StoreError};
use crate::store::OpenBusyRetry;

/// The newest schema version understood by this build.
pub const SCHEMA_VERSION: u32 = 3;

struct Migration {
    version: u32,
    sql: &'static str,
}

// Each entry is committed independently. New versions must only be appended.
const MIGRATIONS: &[Migration] = &[
    Migration {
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
    kind TEXT NOT NULL CHECK (kind IN ('password', 'key', 'agent', 'certificate')),
    username TEXT,
    vault_record_id TEXT REFERENCES vault_records(id) ON DELETE SET NULL,
    snmp_version TEXT,
    snmp_community_record_id TEXT REFERENCES vault_records(id) ON DELETE SET NULL,
    auto_commands TEXT,
    jump_host_id TEXT REFERENCES jump_hosts(id) ON DELETE SET NULL,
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
    protocol TEXT NOT NULL CHECK (protocol IN ('ssh', 'telnet', 'serial', 'local', 'console')),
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
    serial_parity TEXT CHECK (serial_parity IN ('none', 'even', 'odd')),
    serial_flow_control TEXT CHECK (serial_flow_control IN ('none', 'software', 'hardware')),
    legacy_algorithms INTEGER NOT NULL DEFAULT 0,
    keepalive_seconds INTEGER,
    auto_commands TEXT,
    osc52_policy TEXT NOT NULL DEFAULT 'disabled'
        CHECK (osc52_policy IN ('disabled', 'only-copy')),
    log_to_file INTEGER NOT NULL DEFAULT 0,
    record INTEGER NOT NULL DEFAULT 0,
    agent_forwarding INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE tunnels (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    session_id TEXT NOT NULL REFERENCES saved_sessions(id) ON DELETE CASCADE,
    direction TEXT NOT NULL CHECK (direction IN ('local', 'remote', 'dynamic')),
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
    session_id TEXT REFERENCES saved_sessions(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    pinned INTEGER NOT NULL
);

CREATE TABLE recordings (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    session_id TEXT REFERENCES saved_sessions(id) ON DELETE SET NULL,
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
    },
    Migration {
        version: 2,
        sql: r"
CREATE TABLE snippets (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    body TEXT NOT NULL,
    folder TEXT,
    host_filter TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
",
    },
    Migration {
        version: 3,
        sql: r"
ALTER TABLE saved_sessions ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;
",
    },
];

pub(crate) fn migrate(connection: &mut Connection, retry: &OpenBusyRetry) -> Result<()> {
    let current = retry.run(|| schema_version(connection))?;
    refuse_future_schema(current)?;

    for migration in MIGRATIONS
        .iter()
        .filter(|migration| migration.version > current)
    {
        // A deferred transaction lets another opener migrate between our initial
        // version read and its first write. Take the write lock first and re-read.
        // Retry the transaction as a unit so a busy DDL statement or COMMIT is
        // rolled back before the next attempt. Non-busy errors return immediately.
        retry.run(|| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current = schema_version(&transaction)?;
            refuse_future_schema(current)?;
            if migration.version <= current {
                return Ok(());
            }
            transaction.execute_batch(migration.sql)?;
            // The version is a compile-time integer, never caller-controlled SQL.
            transaction.execute_batch(&format!("PRAGMA user_version = {}", migration.version))?;
            transaction.commit()?;
            Ok(())
        })?;
    }
    Ok(())
}

fn refuse_future_schema(current: u32) -> Result<()> {
    if current > SCHEMA_VERSION {
        return Err(StoreError::FutureSchema {
            found: current,
            supported: SCHEMA_VERSION,
        });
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

    fn insert_session(
        connection: &Connection,
        id: &str,
        protocol: &str,
        parity: Option<&str>,
        flow_control: Option<&str>,
        osc52_policy: &str,
    ) -> rusqlite::Result<usize> {
        connection.execute(
            "INSERT INTO saved_sessions \
             (id, name, position, protocol, scrollback_lines, auto_reconnect, serial_parity, \
              serial_flow_control, osc52_policy, created_at, updated_at) \
             VALUES (?1, ?1, 0, ?2, 1000, 0, ?3, ?4, ?5, 1, 1)",
            rusqlite::params![id, protocol, parity, flow_control, osc52_policy],
        )
    }

    fn assert_constraint_violation(result: rusqlite::Result<usize>) {
        let error = result.expect_err("invalid closed-set value was accepted");
        assert!(matches!(
            error,
            rusqlite::Error::SqliteFailure(error, _)
                if error.code == rusqlite::ErrorCode::ConstraintViolation
        ));
    }

    #[test]
    fn credential_kind_constraint_accepts_every_valid_value_and_rejects_invalid_values() {
        let store = crate::Store::open_in_memory().unwrap();
        for kind in ["password", "key", "agent", "certificate"] {
            store
                .connection
                .execute(
                    "INSERT INTO credential_profiles (id, name, kind, created_at, updated_at) \
                     VALUES (?1, ?1, ?2, 1, 1)",
                    rusqlite::params![kind, kind],
                )
                .unwrap();
        }
        assert_constraint_violation(store.connection.execute(
            "INSERT INTO credential_profiles (id, name, kind, created_at, updated_at) \
             VALUES ('invalid', 'invalid', 'private-key', 1, 1)",
            [],
        ));
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn saved_session_closed_sets_and_new_defaults_are_enforced() {
        let store = crate::Store::open_in_memory().unwrap();
        for protocol in ["ssh", "telnet", "serial", "local", "console"] {
            insert_session(
                &store.connection,
                protocol,
                protocol,
                None,
                None,
                "disabled",
            )
            .unwrap();
        }
        let defaults = store
            .connection
            .query_row(
                "SELECT legacy_algorithms, keepalive_seconds, auto_commands, osc52_policy, \
                        log_to_file, record, agent_forwarding FROM saved_sessions WHERE id = 'ssh'",
                [],
                |row| {
                    Ok((
                        row.get::<_, bool>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, bool>(4)?,
                        row.get::<_, bool>(5)?,
                        row.get::<_, bool>(6)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            defaults,
            (false, None, None, "disabled".into(), false, false, false)
        );
        assert_constraint_violation(insert_session(
            &store.connection,
            "bad-protocol",
            "rlogin",
            None,
            None,
            "disabled",
        ));

        for (index, parity) in ["none", "even", "odd"].into_iter().enumerate() {
            insert_session(
                &store.connection,
                &format!("parity-{index}"),
                "serial",
                Some(parity),
                None,
                "disabled",
            )
            .unwrap();
        }
        assert_constraint_violation(insert_session(
            &store.connection,
            "bad-parity",
            "serial",
            Some("mark"),
            None,
            "disabled",
        ));

        for (index, flow_control) in ["none", "software", "hardware"].into_iter().enumerate() {
            insert_session(
                &store.connection,
                &format!("flow-{index}"),
                "serial",
                None,
                Some(flow_control),
                "disabled",
            )
            .unwrap();
        }
        assert_constraint_violation(insert_session(
            &store.connection,
            "bad-flow",
            "serial",
            None,
            Some("rtscts"),
            "disabled",
        ));

        insert_session(
            &store.connection,
            "osc-copy",
            "ssh",
            None,
            None,
            "only-copy",
        )
        .unwrap();
        assert_constraint_violation(insert_session(
            &store.connection,
            "bad-osc",
            "ssh",
            None,
            None,
            "always",
        ));
    }

    #[test]
    fn tunnel_direction_constraint_accepts_every_valid_value_and_rejects_invalid_values() {
        let store = crate::Store::open_in_memory().unwrap();
        insert_session(&store.connection, "session", "ssh", None, None, "disabled").unwrap();
        for direction in ["local", "remote", "dynamic"] {
            store
                .connection
                .execute(
                    "INSERT INTO tunnels \
                     (id, name, session_id, direction, listen_host, listen_port, enabled, \
                      created_at, updated_at) \
                     VALUES (?1, ?1, 'session', ?1, '127.0.0.1', 8080, 1, 1, 1)",
                    [direction],
                )
                .unwrap();
        }
        assert_constraint_violation(store.connection.execute(
            "INSERT INTO tunnels \
             (id, name, session_id, direction, listen_host, listen_port, enabled, \
              created_at, updated_at) \
             VALUES ('invalid', 'invalid', 'session', 'reverse', '127.0.0.1', 8080, 1, 1, 1)",
            [],
        ));
    }

    #[test]
    fn deleting_a_saved_session_nulls_clip_and_recording_references() {
        let store = crate::Store::open_in_memory().unwrap();
        insert_session(&store.connection, "session", "ssh", None, None, "disabled").unwrap();
        store
            .connection
            .execute_batch(
                "INSERT INTO clips (id, content, source, session_id, created_at, pinned) \
                 VALUES ('clip', 'show version', 'selection', 'session', 1, 0); \
                 INSERT INTO recordings \
                 (id, name, session_id, path, started_at, ended_at, size_bytes) \
                 VALUES ('recording', 'Session', 'session', 'session.cast', 1, NULL, 0); \
                 DELETE FROM saved_sessions WHERE id = 'session';",
            )
            .unwrap();

        for (table, id) in [("clips", "clip"), ("recordings", "recording")] {
            let session_id = store
                .connection
                .query_row(
                    &format!("SELECT session_id FROM {table} WHERE id = ?1"),
                    [id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .unwrap();
            assert_eq!(session_id, None);
        }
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
                for migration in MIGRATIONS
                    .iter()
                    .filter(|migration| migration.version <= prior_version)
                {
                    connection.execute_batch(migration.sql).unwrap();
                }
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
    fn sessions_saved_before_favorites_open_as_not_favorite() {
        let temp = TempDir::new();
        let path = temp.path().join("v2.db");
        {
            let connection = Connection::open(&path).unwrap();
            for migration in MIGRATIONS.iter().filter(|migration| migration.version <= 2) {
                connection.execute_batch(migration.sql).unwrap();
            }
            connection.execute_batch("PRAGMA user_version = 2").unwrap();
            insert_session(&connection, "old", "ssh", None, None, "disabled").unwrap();
        }
        let store = crate::Store::open(&path).unwrap();
        let old = store.saved_sessions().get("old").unwrap().unwrap();
        assert!(!old.favorite);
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
