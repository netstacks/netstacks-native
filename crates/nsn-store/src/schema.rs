//! Ordered, transactional SQLite schema migrations.

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{Result, StoreError};
use crate::store::OpenBusyRetry;

/// The newest schema version understood by this build.
pub const SCHEMA_VERSION: u32 = 18;

struct Migration {
    version: u32,
    /// Whether the migration replaces a table other tables point at, which needs
    /// foreign keys off while it runs (`https://sqlite.org/lang_altertable.html`).
    rebuilds_tables: bool,
    sql: &'static str,
}

// Each entry is committed independently. New versions must only be appended.
const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        rebuilds_tables: false,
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
        rebuilds_tables: false,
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
        rebuilds_tables: false,
        sql: r"
ALTER TABLE saved_sessions ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;
",
    },
    Migration {
        version: 4,
        // Session and profile model (M2-T1). The rebuild makes a session's
        // scrollback nullable so it can inherit; the foreign keys that point
        // at `saved_sessions` are switched off while it is replaced, then checked.
        rebuilds_tables: true,
        sql: r"
ALTER TABLE credential_profiles ADD COLUMN default_port INTEGER
    CHECK (default_port IS NULL OR default_port BETWEEN 1 AND 65535);
ALTER TABLE credential_profiles ADD COLUMN keepalive_seconds INTEGER
    CHECK (keepalive_seconds IS NULL OR keepalive_seconds BETWEEN 0 AND 86400);
ALTER TABLE credential_profiles ADD COLUMN connect_timeout_seconds INTEGER
    CHECK (connect_timeout_seconds IS NULL OR connect_timeout_seconds BETWEEN 1 AND 300);
ALTER TABLE credential_profiles ADD COLUMN terminal_theme_id TEXT
    REFERENCES terminal_themes(id) ON DELETE SET NULL;
ALTER TABLE credential_profiles ADD COLUMN font_family TEXT;
ALTER TABLE credential_profiles ADD COLUMN font_size INTEGER
    CHECK (font_size IS NULL OR font_size BETWEEN 8 AND 32);
ALTER TABLE credential_profiles ADD COLUMN scrollback_lines INTEGER
    CHECK (scrollback_lines IS NULL OR scrollback_lines BETWEEN 100 AND 100000);
ALTER TABLE credential_profiles ADD COLUMN local_echo INTEGER NOT NULL DEFAULT 0;

CREATE TABLE saved_sessions_rebuilt (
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
    scrollback_lines INTEGER,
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
    updated_at INTEGER NOT NULL,
    favorite INTEGER NOT NULL DEFAULT 0,
    local_echo INTEGER NOT NULL DEFAULT 0
);

-- Every session saved before this version had the old fixed 10000 stored. That
-- was the default, not a choice, so it now inherits.
INSERT INTO saved_sessions_rebuilt
    (id, name, folder_id, position, protocol, host, port, credential_profile_id,
     credential_override_id, jump_host_id, cli_flavour, terminal_theme_id, font_family,
     font_size, scrollback_lines, auto_reconnect, console_host, console_port,
     console_wake_delay_ms, serial_device, serial_baud_rate, serial_parity,
     serial_flow_control, legacy_algorithms, keepalive_seconds, auto_commands,
     osc52_policy, log_to_file, record, agent_forwarding, created_at, updated_at,
     favorite)
SELECT id, name, folder_id, position, protocol, host, port, credential_profile_id,
     credential_override_id, jump_host_id, cli_flavour, terminal_theme_id, font_family,
     font_size, NULLIF(scrollback_lines, 10000), auto_reconnect, console_host, console_port,
     console_wake_delay_ms, serial_device, serial_baud_rate, serial_parity,
     serial_flow_control, legacy_algorithms, keepalive_seconds, auto_commands,
     osc52_policy, log_to_file, record, agent_forwarding, created_at, updated_at,
     favorite
FROM saved_sessions;

DROP TABLE saved_sessions;
ALTER TABLE saved_sessions_rebuilt RENAME TO saved_sessions;

CREATE INDEX saved_sessions_folder_position
    ON saved_sessions(folder_id, position);
CREATE INDEX saved_sessions_credential_profile
    ON saved_sessions(credential_profile_id);
",
    },
    Migration {
        version: 5,
        rebuilds_tables: false,
        sql: r"
ALTER TABLE highlight_rules ADD COLUMN is_regex INTEGER NOT NULL DEFAULT 0;
ALTER TABLE highlight_rules ADD COLUMN case_sensitive INTEGER NOT NULL DEFAULT 0;
ALTER TABLE highlight_rules ADD COLUMN whole_word INTEGER NOT NULL DEFAULT 0;
ALTER TABLE highlight_rules ADD COLUMN category TEXT NOT NULL DEFAULT 'Custom';
ALTER TABLE highlight_rules ADD COLUMN priority INTEGER NOT NULL DEFAULT 100;
ALTER TABLE highlight_rules ADD COLUMN session_id TEXT REFERENCES saved_sessions(id) ON DELETE CASCADE;
CREATE INDEX highlight_rules_session ON highlight_rules(session_id);
",
    },
    Migration {
        version: 6,
        rebuilds_tables: false,
        sql: r"
ALTER TABLE saved_sessions ADD COLUMN jump_session_id TEXT REFERENCES saved_sessions(id) ON DELETE SET NULL;
ALTER TABLE saved_sessions ADD COLUMN jump_direct INTEGER NOT NULL DEFAULT 0;
ALTER TABLE credential_profiles ADD COLUMN jump_session_id TEXT REFERENCES saved_sessions(id) ON DELETE SET NULL;
ALTER TABLE credential_profiles ADD COLUMN certificate_public_key TEXT;
",
    },
    Migration {
        version: 7,
        // Standalone tunnels (M2-T9): rebuild `tunnels` so `session_id` becomes nullable
        // and standalone SSH/reconnect columns are stored in the same table.
        rebuilds_tables: true,
        sql: r"
CREATE TABLE tunnels_rebuilt (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    session_id TEXT REFERENCES saved_sessions(id) ON DELETE CASCADE,
    host TEXT,
    port INTEGER CHECK (port IS NULL OR port BETWEEN 1 AND 65535),
    credential_profile_id TEXT REFERENCES credential_profiles(id) ON DELETE SET NULL,
    jump_host_id TEXT REFERENCES jump_hosts(id) ON DELETE SET NULL,
    jump_session_id TEXT REFERENCES saved_sessions(id) ON DELETE SET NULL,
    direction TEXT NOT NULL CHECK (direction IN ('local', 'remote', 'dynamic')),
    listen_host TEXT NOT NULL,
    listen_port INTEGER NOT NULL,
    target_host TEXT,
    target_port INTEGER,
    enabled INTEGER NOT NULL,
    auto_start INTEGER NOT NULL DEFAULT 0,
    auto_reconnect INTEGER NOT NULL DEFAULT 1,
    max_retries INTEGER NOT NULL DEFAULT 5 CHECK (max_retries BETWEEN 0 AND 100),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

INSERT INTO tunnels_rebuilt
    (id, name, session_id, direction, listen_host, listen_port, target_host, target_port,
     enabled, created_at, updated_at)
SELECT id, name, session_id, direction, listen_host, listen_port, target_host, target_port,
     enabled, created_at, updated_at
FROM tunnels;

DROP TABLE tunnels;
ALTER TABLE tunnels_rebuilt RENAME TO tunnels;
CREATE INDEX tunnels_session ON tunnels(session_id);
",
    },
    Migration {
        version: 8,
        // The file browser's start folder per saved session (M2-T10).
        rebuilds_tables: false,
        sql: r"
ALTER TABLE saved_sessions ADD COLUMN sftp_start_path TEXT;
",
    },
    Migration {
        // Console through a terminal server and Telnet prompt login (M2-T6).
        version: 9,
        rebuilds_tables: false,
        sql: r"
ALTER TABLE saved_sessions ADD COLUMN console_protocol TEXT
    CHECK (console_protocol IS NULL OR console_protocol IN ('ssh', 'telnet'));
ALTER TABLE saved_sessions ADD COLUMN console_profile_id TEXT
    REFERENCES credential_profiles(id) ON DELETE SET NULL;
ALTER TABLE saved_sessions ADD COLUMN console_legacy_algorithms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE saved_sessions ADD COLUMN telnet_auto_login INTEGER NOT NULL DEFAULT 0;
CREATE INDEX saved_sessions_console_profile ON saved_sessions(console_profile_id);
",
    },
    Migration {
        // Recordings (M2-T8): the length and the terminal size of each.
        version: 10,
        rebuilds_tables: false,
        sql: r"
ALTER TABLE recordings ADD COLUMN duration_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE recordings ADD COLUMN columns INTEGER NOT NULL DEFAULT 80;
ALTER TABLE recordings ADD COLUMN rows INTEGER NOT NULL DEFAULT 24;
",
    },
    Migration {
        // Serial console line settings (M2-T7): the data bits and stop bits
        // each saved session carries beside its baud, parity and flow control.
        version: 11,
        rebuilds_tables: false,
        sql: r"
ALTER TABLE saved_sessions ADD COLUMN serial_data_bits INTEGER;
ALTER TABLE saved_sessions ADD COLUMN serial_stop_bits INTEGER;
",
    },
    Migration {
        // Auto-reconnect (M2-T12). A session's own reconnect delay, and the
        // pair a credential profile lends the sessions that set neither. The
        // switch itself is already on `saved_sessions`, from version 1. A null
        // leaves the choice to the next level, as the other profile fields do.
        version: 12,
        rebuilds_tables: false,
        sql: r"
ALTER TABLE saved_sessions ADD COLUMN reconnect_delay INTEGER
    CHECK (reconnect_delay IS NULL OR reconnect_delay BETWEEN 1 AND 60);
ALTER TABLE credential_profiles ADD COLUMN auto_reconnect INTEGER NOT NULL DEFAULT 0;
ALTER TABLE credential_profiles ADD COLUMN reconnect_delay INTEGER
    CHECK (reconnect_delay IS NULL OR reconnect_delay BETWEEN 1 AND 60);
",
    },
    Migration {
        // Mapped keys (M2-T13): a global chord that types a command. The
        // command is null when it is secret; it then lives in the vault record.
        version: 13,
        rebuilds_tables: false,
        sql: r"
CREATE TABLE mapped_keys (
    id TEXT PRIMARY KEY,
    chord TEXT NOT NULL UNIQUE,
    command TEXT,
    description TEXT NOT NULL DEFAULT '',
    is_secret INTEGER NOT NULL DEFAULT 0,
    vault_record_id TEXT REFERENCES vault_records(id) ON DELETE SET NULL,
    position INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
",
    },
    Migration {
        // Paste presets (M2-T13): ordered clean-up steps, comma-separated, and
        // the CLI flavours a preset was picked for (dropped in version 16). The
        // five built-ins are seeded here and mirrored by `paste_presets::BUILT_INS`.
        version: 14,
        rebuilds_tables: false,
        sql: r"
CREATE TABLE paste_presets (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    steps TEXT NOT NULL DEFAULT '',
    auto_for TEXT NOT NULL DEFAULT '',
    built_in INTEGER NOT NULL DEFAULT 0,
    position INTEGER NOT NULL
);
INSERT INTO paste_presets (id, name, steps, auto_for, built_in, position) VALUES
    ('ios-clean', 'IOS clean paste',
     'normalize-lf,strip-trailing-ws,collapse-blank-lines,strip-comments',
     'cisco-ios,cisco-ios-xr,cisco-nxos,arista', 1, 0),
    ('junos-set', 'Junos set-mode',
     'normalize-lf,strip-trailing-ws,display-set-to-set', 'juniper', 1, 1),
    ('panos', 'PAN-OS', 'normalize-lf,strip-trailing-ws', 'paloalto,fortinet', 1, 2),
    ('linux-shell', 'Linux shell', 'normalize-lf', 'linux', 1, 3),
    ('raw', 'Raw', '', '', 1, 4);
",
    },
    Migration {
        // Application state (M2-T14): what the app remembers between runs that
        // is not a setting, so the settings registry does not list it. The
        // command palette's history is the first key.
        version: 15,
        rebuilds_tables: false,
        sql: r"
CREATE TABLE app_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
",
    },
    Migration {
        // CLI flavour removed (owner decision 2026-12-13): the per-session
        // declaration and the paste presets' automatic choice by it are gone.
        version: 16,
        rebuilds_tables: false,
        sql: r"
ALTER TABLE saved_sessions DROP COLUMN cli_flavour;
ALTER TABLE paste_presets DROP COLUMN auto_for;
",
    },
    Migration {
        // The assistant (M3-T3): providers, conversations with their sanitized
        // messages, quick prompts, the engineer profile and the system prompt
        // overrides. No key, header value or unsanitized text is stored: keys
        // and header values are vault records named `ai.<provider id>` and
        // `ai.<provider id>:headers`.
        version: 17,
        rebuilds_tables: false,
        sql: r"
CREATE TABLE ai_providers (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN
        ('anthropic', 'openai', 'openrouter', 'litellm', 'custom', 'ollama')),
    name TEXT NOT NULL,
    base_url TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    default_model TEXT,
    models TEXT NOT NULL DEFAULT '[]',
    max_tokens INTEGER CHECK (max_tokens IS NULL OR max_tokens > 0),
    header_names TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE ai_conversations (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE ai_messages (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id TEXT NOT NULL REFERENCES ai_conversations (id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content TEXT NOT NULL,
    proposals TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL
);
CREATE INDEX ai_messages_by_conversation ON ai_messages (conversation_id, seq);
CREATE TABLE quick_prompts (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE ai_profile (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    text TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE ai_prompts (
    key TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
",
    },
    Migration {
        // Provider certificate policy (M3-T4): whether the server's
        // certificate is verified (on unless the user turned it off for a
        // self-hosted provider) and an extra certificate authority as PEM
        // text. The certificate is public, not a secret.
        version: 18,
        rebuilds_tables: false,
        sql: r"
ALTER TABLE ai_providers ADD COLUMN verify_tls INTEGER NOT NULL DEFAULT 1
    CHECK (verify_tls IN (0, 1));
ALTER TABLE ai_providers ADD COLUMN ca_pem TEXT NOT NULL DEFAULT '';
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
        if migration.rebuilds_tables {
            // The pragma is a no-op inside a transaction, so it is set before one.
            retry.run(|| Ok(connection.execute_batch("PRAGMA foreign_keys = OFF")?))?;
        }
        let outcome = retry.run(|| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current = schema_version(&transaction)?;
            refuse_future_schema(current)?;
            if migration.version <= current {
                return Ok(());
            }
            transaction.execute_batch(migration.sql)?;
            if migration.rebuilds_tables {
                refuse_dangling_references(&transaction)?;
            }
            // The version is a compile-time integer, never caller-controlled SQL.
            transaction.execute_batch(&format!("PRAGMA user_version = {}", migration.version))?;
            transaction.commit()?;
            Ok(())
        });
        if migration.rebuilds_tables {
            retry.run(|| Ok(connection.execute_batch("PRAGMA foreign_keys = ON")?))?;
        }
        outcome?;
    }
    Ok(())
}

/// A table rebuild must leave every reference pointing at a row.
fn refuse_dangling_references(connection: &Connection) -> Result<()> {
    let dangling = connection.prepare("PRAGMA foreign_key_check")?.exists([])?;
    if dangling {
        return Err(StoreError::Invalid {
            what: "a migration left a reference to a missing row",
        });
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

/// The tables a database at schema `version` has, by name, as a fresh one does.
pub(crate) fn tables_at(version: u32) -> Result<Vec<String>> {
    let connection = Connection::open_in_memory()?;
    for migration in MIGRATIONS
        .iter()
        .filter(|migration| migration.version <= version)
    {
        connection.execute_batch(migration.sql)?;
    }
    table_names(&connection)
}

/// Every table in `connection`, by name, leaving out SQLite's own.
pub(crate) fn table_names(connection: &Connection) -> Result<Vec<String>> {
    let mut statement = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
         ORDER BY name",
    )?;
    let names = statement.query_map([], |row| row.get(0))?;
    Ok(names.collect::<std::result::Result<Vec<_>, _>>()?)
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
    fn rows_saved_before_reconnect_delay_inherit_it() {
        let temp = TempDir::new();
        let path = temp.path().join("v11.db");
        {
            let connection = Connection::open(&path).unwrap();
            for migration in MIGRATIONS
                .iter()
                .filter(|migration| migration.version <= 11)
            {
                connection.execute_batch(migration.sql).unwrap();
            }
            connection
                .execute_batch("PRAGMA user_version = 11")
                .unwrap();
            insert_session(&connection, "old", "ssh", None, None, "disabled").unwrap();
            connection
                .execute(
                    "INSERT INTO credential_profiles (id, name, kind, created_at, updated_at) \
                     VALUES ('p', 'Staging', 'agent', 1, 1)",
                    [],
                )
                .unwrap();
        }
        let store = crate::Store::open(&path).unwrap();
        // No delay of its own: the session inherits, so the column reads null
        // rather than a number that would pin it to one value.
        let session = store.saved_sessions().get("old").unwrap().unwrap();
        assert_eq!(session.reconnect_delay, None);
        // A profile written before the switch existed does not turn it on.
        let profile = store.credential_profiles().get("p").unwrap().unwrap();
        assert!(!profile.settings.auto_reconnect);
        assert_eq!(profile.settings.reconnect_delay, None);
    }

    #[test]
    fn the_store_refuses_a_reconnect_delay_outside_its_range() {
        let temp = TempDir::new();
        let store = crate::Store::open(temp.path().join("range.db")).unwrap();
        insert_session(&store.connection, "s", "ssh", None, None, "disabled").unwrap();
        for delay in [0, 61] {
            let refused = store.connection.execute(
                "UPDATE saved_sessions SET reconnect_delay = ?1 WHERE id = 's'",
                [delay],
            );
            assert!(refused.is_err(), "{delay} s should be refused");
        }
        store
            .connection
            .execute(
                "UPDATE saved_sessions SET reconnect_delay = 60 WHERE id = 's'",
                [],
            )
            .unwrap();
    }

    /// A database as version 3 left it, with a session, a tunnel and a clip that
    /// point at it, opened by this version.
    fn open_version_3(path: &std::path::Path) -> crate::Store {
        {
            let connection = Connection::open(path).unwrap();
            connection
                .execute_batch("PRAGMA foreign_keys = ON")
                .unwrap();
            for migration in MIGRATIONS.iter().filter(|migration| migration.version <= 3) {
                connection.execute_batch(migration.sql).unwrap();
            }
            connection.execute_batch("PRAGMA user_version = 3").unwrap();
            insert_session(&connection, "default", "ssh", None, None, "disabled").unwrap();
            connection
                .execute("UPDATE saved_sessions SET scrollback_lines = 10000", [])
                .unwrap();
            insert_session(&connection, "chosen", "ssh", None, None, "only-copy").unwrap();
            connection
                .execute(
                    "UPDATE saved_sessions SET scrollback_lines = 2000, favorite = 1 \
                     WHERE id = 'chosen'",
                    [],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO tunnels (id, name, session_id, direction, listen_host, \
                     listen_port, enabled, created_at, updated_at) \
                     VALUES ('t', 't', 'chosen', 'local', '127.0.0.1', 8080, 1, 1, 1)",
                    [],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO clips (id, content, source, session_id, created_at, pinned) \
                     VALUES ('c', 'x', 'copy', 'chosen', 1, 0)",
                    [],
                )
                .unwrap();
        }
        crate::Store::open(path).unwrap()
    }

    #[test]
    fn the_session_rebuild_keeps_every_row_and_what_points_at_it() {
        let temp = TempDir::new();
        let store = open_version_3(&temp.path().join("v3.db"));
        let sessions = store.saved_sessions().list().unwrap();
        assert_eq!(sessions.len(), 2);
        let chosen = store.saved_sessions().get("chosen").unwrap().unwrap();
        assert_eq!(chosen.scrollback_lines, Some(2000));
        assert!(chosen.favorite);
        assert_eq!(chosen.osc52_policy, crate::Osc52Policy::OnlyCopy);
        assert!(!chosen.local_echo);
        // The old default was never a choice: it now inherits.
        let default = store.saved_sessions().get("default").unwrap().unwrap();
        assert_eq!(default.scrollback_lines, None);

        // Dropping the old table must not have cascaded into the tunnel or
        // nulled the clip's reference.
        assert_eq!(store.tunnels().list().unwrap().len(), 1);
        let clip_session: Option<String> = store
            .connection
            .query_row("SELECT session_id FROM clips WHERE id = 'c'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(clip_session.as_deref(), Some("chosen"));
        let foreign_keys: i64 = store
            .connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            foreign_keys, 1,
            "foreign keys are on again after the rebuild"
        );
        let dangling = store
            .connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap();
        assert!(!dangling);
        // The references still hold: deleting the session still cascades.
        assert!(store.saved_sessions().delete("chosen").unwrap());
        assert_eq!(store.tunnels().list().unwrap().len(), 0);
    }

    #[test]
    fn profile_columns_enforce_their_ranges_and_default_to_inheriting() {
        let store = crate::Store::open_in_memory().unwrap();
        store
            .connection
            .execute(
                "INSERT INTO credential_profiles (id, name, kind, created_at, updated_at) \
                 VALUES ('p', 'p', 'agent', 1, 1)",
                [],
            )
            .unwrap();
        let profile = store.credential_profiles().get("p").unwrap().unwrap();
        assert_eq!(profile.settings, crate::ProfileSettings::default());
        for (column, bad, good) in [
            ("default_port", 0, 22),
            ("default_port", 65_536, 65_535),
            ("keepalive_seconds", -1, 0),
            ("keepalive_seconds", 86_401, 86_400),
            ("connect_timeout_seconds", 0, 1),
            ("connect_timeout_seconds", 301, 300),
            ("font_size", 7, 8),
            ("font_size", 33, 32),
            ("scrollback_lines", 99, 100),
            ("scrollback_lines", 100_001, 100_000),
        ] {
            let update = |value: i64| {
                store.connection.execute(
                    &format!("UPDATE credential_profiles SET {column} = ?1 WHERE id = 'p'"),
                    [value],
                )
            };
            assert_constraint_violation(update(bad));
            update(good).unwrap();
        }
    }

    #[test]
    fn version_16_drops_the_flavour_columns_and_keeps_every_row() {
        let temp = TempDir::new();
        let path = temp.path().join("v15.db");
        {
            let connection = Connection::open(&path).unwrap();
            for migration in MIGRATIONS
                .iter()
                .filter(|migration| migration.version <= 15)
            {
                connection.execute_batch(migration.sql).unwrap();
            }
            connection
                .execute_batch("PRAGMA user_version = 15")
                .unwrap();
            insert_session(&connection, "old", "ssh", None, None, "disabled").unwrap();
            connection
                .execute(
                    "UPDATE saved_sessions SET cli_flavour = 'cisco-ios' WHERE id = 'old'",
                    [],
                )
                .unwrap();
        }
        let store = crate::Store::open(&path).unwrap();
        assert_eq!(schema_version(&store.connection).unwrap(), SCHEMA_VERSION);
        assert!(store.saved_sessions().get("old").unwrap().is_some());
        assert_eq!(store.paste_presets().list().unwrap().len(), 5);
        for (table, column) in [
            ("saved_sessions", "cli_flavour"),
            ("paste_presets", "auto_for"),
        ] {
            let present: i64 = store
                .connection
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
                    [table, column],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(present, 0, "{table}.{column} should be gone");
        }
    }

    #[test]
    fn version_17_and_18_add_the_assistant_tables_and_keep_every_row() {
        let temp = TempDir::new();
        let path = temp.path().join("v16.db");
        {
            let connection = Connection::open(&path).unwrap();
            for migration in MIGRATIONS
                .iter()
                .filter(|migration| migration.version <= 16)
            {
                connection.execute_batch(migration.sql).unwrap();
            }
            connection
                .execute_batch("PRAGMA user_version = 16")
                .unwrap();
            insert_session(&connection, "old", "ssh", None, None, "disabled").unwrap();
        }
        let store = crate::Store::open(&path).unwrap();
        assert_eq!(schema_version(&store.connection).unwrap(), 18);
        assert!(store.saved_sessions().get("old").unwrap().is_some());
        let tables = table_names(&store.connection).unwrap();
        for table in [
            "ai_providers",
            "ai_conversations",
            "ai_messages",
            "quick_prompts",
            "ai_profile",
            "ai_prompts",
        ] {
            assert!(tables.iter().any(|name| name == table), "{table}");
        }
        assert_eq!(store.ai().providers().unwrap().len(), 0);
        // No column can hold a key: the provider row names none.
        let columns: Vec<String> = store
            .connection
            .prepare("SELECT name FROM pragma_table_info('ai_providers')")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert!(
            !columns
                .iter()
                .any(|name| name.contains("key") || name.contains("secret"))
        );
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
