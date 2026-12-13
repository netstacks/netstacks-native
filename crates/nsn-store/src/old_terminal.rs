//! Reading the old `NetStacks Terminal` database (`docs/11` M2-T17).
//!
//! The old app's `netstacks.db` (and its `-wal` and `-shm`) is copied into a
//! private folder beside the application's own data and the copy is opened
//! read-only: the original is never opened for writing, so it cannot change. The
//! rows come back typed. Secret columns stay the encrypted blobs they are; the
//! vault crate decrypts them. A column or table an older database lacks reads as
//! absent, because the old app grew its schema by migrations.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, Row};

use crate::error::{Result, StoreError, io};
use crate::paths::{DataDirEnv, Platform};

/// The folder the old app keeps `netstacks.db` and `config.json` in:
/// `<data_local>/netstacks`, which is `$XDG_DATA_HOME` or `~/.local/share`,
/// `~/Library/Application Support` or `%LOCALAPPDATA%`.
#[must_use]
pub fn terminal_data_dir(platform: Platform, environment: &DataDirEnv) -> Option<PathBuf> {
    fn present(value: Option<&PathBuf>) -> Option<&PathBuf> {
        value.filter(|path| !path.as_os_str().is_empty())
    }
    match platform {
        Platform::Linux => present(environment.xdg_data_home.as_ref())
            .filter(|base| base.is_absolute())
            .cloned()
            .or_else(|| present(environment.home.as_ref()).map(|home| home.join(".local/share")))
            .map(|base| base.join("netstacks")),
        Platform::MacOs => present(environment.home.as_ref())
            .map(|home| home.join("Library/Application Support/netstacks")),
        Platform::Windows => {
            present(environment.local_app_data.as_ref()).map(|base| base.join("netstacks"))
        }
    }
}

/// Where the old app's database is, by the old app's own order: the
/// `NETSTACKS_DB_PATH` override (`env_override`), then `db_path` in
/// `config.json` of the old data folder, then `netstacks.db` there. Only a path
/// that is a file is returned.
#[must_use]
pub fn find_terminal_database(
    platform: Platform,
    environment: &DataDirEnv,
    env_override: Option<&Path>,
) -> Option<PathBuf> {
    let is_file = |path: &Path| path.is_file().then(|| path.to_path_buf());
    if let Some(path) = env_override.filter(|path| !path.as_os_str().is_empty()) {
        return is_file(path);
    }
    let directory = terminal_data_dir(platform, environment)?;
    let configured = std::fs::read_to_string(directory.join("config.json"))
        .ok()
        .and_then(|text| {
            let value: serde_json::Value = serde_json::from_str(&text).ok()?;
            value.get("db_path")?.as_str().map(str::to_owned)
        });
    if let Some(path) = configured {
        return is_file(Path::new(&path));
    }
    is_file(&directory.join("netstacks.db"))
}

/// A folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldFolder {
    /// Identifier (a UUID).
    pub id: String,
    /// Name.
    pub name: String,
    /// Containing folder.
    pub parent_id: Option<String>,
    /// Position among siblings.
    pub sort_order: i64,
    /// What the folder holds: `session`, or another area the app dropped.
    pub scope: String,
}

/// A credential profile.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldProfile {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
    /// Login name.
    pub username: String,
    /// `password` or `key`.
    pub auth_type: String,
    /// Private key file path.
    pub key_path: Option<String>,
    /// Default port.
    pub port: i64,
    /// Keepalive seconds.
    pub keepalive_interval: Option<i64>,
    /// Connection timeout seconds.
    pub connection_timeout: Option<i64>,
    /// Terminal theme name.
    pub terminal_theme: Option<String>,
    /// Font size.
    pub default_font_size: Option<i64>,
    /// Font family.
    pub default_font_family: Option<String>,
    /// Scrollback lines.
    pub scrollback_lines: Option<i64>,
    /// Local echo.
    pub local_echo: bool,
    /// Automatic reconnect.
    pub auto_reconnect: bool,
    /// Seconds between reconnects.
    pub reconnect_delay: Option<i64>,
    /// CLI flavour id.
    pub cli_flavor: Option<String>,
    /// JSON array of commands.
    pub auto_commands: Option<String>,
    /// Jump host.
    pub jump_host_id: Option<String>,
    /// Jump session.
    pub jump_session_id: Option<String>,
}

/// A global jump host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldJumpHost {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
    /// Host.
    pub host: String,
    /// Port.
    pub port: i64,
    /// Credential profile.
    pub profile_id: Option<String>,
}

/// A saved session.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldSession {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
    /// Containing folder.
    pub folder_id: Option<String>,
    /// Host.
    pub host: String,
    /// Port.
    pub port: i64,
    /// `ssh` or `telnet`.
    pub protocol: String,
    /// Position.
    pub sort_order: i64,
    /// Credential profile.
    pub profile_id: Option<String>,
    /// Automatic reconnect.
    pub auto_reconnect: bool,
    /// Seconds between reconnects.
    pub reconnect_delay: Option<i64>,
    /// Scrollback lines.
    pub scrollback_lines: Option<i64>,
    /// Local echo.
    pub local_echo: bool,
    /// Font size.
    pub font_size_override: Option<i64>,
    /// Font family.
    pub font_family: Option<String>,
    /// CLI flavour id.
    pub cli_flavor: Option<String>,
    /// Terminal theme name.
    pub terminal_theme: Option<String>,
    /// Jump host.
    pub jump_host_id: Option<String>,
    /// Jump session.
    pub jump_session_id: Option<String>,
    /// JSON array of port forwards.
    pub port_forwards: Option<String>,
    /// JSON array of commands.
    pub auto_commands: Option<String>,
    /// Remote folder the file browser opens in.
    pub sftp_start_path: Option<String>,
    /// Legacy SSH algorithms.
    pub legacy_ssh: bool,
    /// Console terminal-server host.
    pub console_host: Option<String>,
    /// Console terminal-server port.
    pub console_port: Option<i64>,
    /// Console protocol.
    pub console_protocol: Option<String>,
    /// Console credential profile.
    pub console_profile_id: Option<String>,
    /// Legacy SSH algorithms for the console.
    pub console_legacy_ssh: bool,
}

/// An encrypted value and what it belongs to. The bytes are ciphertext.
#[derive(Clone, PartialEq, Eq)]
pub struct OldBlob {
    /// The owner: a session id, a profile id or an API key type.
    pub owner: String,
    /// `salt[32] || nonce[12] || ciphertext || tag`.
    pub blob: Vec<u8>,
}

impl std::fmt::Debug for OldBlob {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OldBlob")
            .field("owner", &self.owner)
            .field("bytes", &self.blob.len())
            .finish()
    }
}

/// A mapped key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldMappedKey {
    /// Identifier.
    pub id: String,
    /// The chord, such as `Ctrl+Shift+1`.
    pub key_combo: String,
    /// The command, empty when it is secret.
    pub command: String,
    /// What it is for.
    pub description: Option<String>,
    /// Whether the command is held encrypted.
    pub is_secret: bool,
    /// The encrypted command.
    pub command_encrypted: Option<Vec<u8>>,
}

/// A snippet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldSnippet {
    /// Identifier.
    pub id: String,
    /// The session it belongs to, or none for a global snippet.
    pub session_id: Option<String>,
    /// Name.
    pub name: String,
    /// The text.
    pub command: String,
}

/// A highlight rule.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldHighlight {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
    /// Pattern.
    pub pattern: String,
    /// Regular expression.
    pub is_regex: bool,
    /// Case-sensitive.
    pub case_sensitive: bool,
    /// Whole word.
    pub whole_word: bool,
    /// Foreground `#RRGGBB`.
    pub foreground: Option<String>,
    /// Background `#RRGGBB`.
    pub background: Option<String>,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Underline.
    pub underline: bool,
    /// Group.
    pub category: String,
    /// Priority, lower wins.
    pub priority: i64,
    /// Enabled.
    pub enabled: bool,
    /// The session it is limited to.
    pub session_id: Option<String>,
}

/// A standalone tunnel.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldTunnel {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
    /// SSH host.
    pub host: String,
    /// SSH port.
    pub port: i64,
    /// Credential profile.
    pub profile_id: Option<String>,
    /// Jump host.
    pub jump_host_id: Option<String>,
    /// Jump session.
    pub jump_session_id: Option<String>,
    /// `local`, `remote` or `dynamic`.
    pub forward_type: String,
    /// Local port.
    pub local_port: i64,
    /// Bind address.
    pub bind_address: Option<String>,
    /// Remote host.
    pub remote_host: Option<String>,
    /// Remote port.
    pub remote_port: Option<i64>,
    /// Start at launch.
    pub auto_start: bool,
    /// Reconnect after a loss.
    pub auto_reconnect: bool,
    /// Retries.
    pub max_retries: Option<i64>,
    /// Enabled.
    pub enabled: bool,
}

/// Everything of the old database the importer reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OldDatabase {
    /// `vault_config.verification_data`, when a master password was ever set.
    pub verification: Option<Vec<u8>>,
    /// Every folder, whatever its scope.
    pub folders: Vec<OldFolder>,
    /// Credential profiles.
    pub profiles: Vec<OldProfile>,
    /// Global jump hosts.
    pub jump_hosts: Vec<OldJumpHost>,
    /// Saved sessions.
    pub sessions: Vec<OldSession>,
    /// Per-session encrypted logins.
    pub credentials: Vec<OldBlob>,
    /// Per-profile encrypted logins.
    pub profile_credentials: Vec<OldBlob>,
    /// Encrypted API keys, owned by their key type.
    pub api_keys: Vec<OldBlob>,
    /// Mapped keys.
    pub mapped_keys: Vec<OldMappedKey>,
    /// Snippets.
    pub snippets: Vec<OldSnippet>,
    /// Highlight rules.
    pub highlights: Vec<OldHighlight>,
    /// Standalone tunnels.
    pub tunnels: Vec<OldTunnel>,
    /// The `settings` rows: key and value.
    pub settings: Vec<(String, String)>,
    /// How many recordings the old app lists. Their files are not read.
    pub recordings: usize,
    /// Whether the SSH certificate state (`cert_auth_state`) holds a row.
    pub cert_auth: bool,
}

/// A private copy of the old database in a folder of its own, removed on drop.
struct Copy {
    directory: PathBuf,
}

impl Copy {
    /// Copy `source` and its `-wal` and `-shm` into a new folder under `scratch`.
    fn make(source: &Path, scratch: &Path) -> Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let directory = scratch.join(format!(
            "netstacks-import-{}-{nonce:x}-{sequence}",
            std::process::id()
        ));
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&directory)
            .map_err(|error| io(&directory, error))?;
        // From here the folder is removed when `copy` drops, even on an error.
        let copy = Self { directory };
        let name = source.file_name().ok_or(StoreError::Invalid {
            what: "a database path without a file name",
        })?;
        for suffix in ["", "-wal", "-shm"] {
            let mut from_name = name.to_owned();
            from_name.push(suffix);
            let from = source.with_file_name(&from_name);
            let to = copy.directory.join(&from_name);
            match std::fs::copy(&from, &to) {
                Ok(_) => {}
                Err(error) if suffix.is_empty() => return Err(io(&from, error)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io(&from, error)),
            }
        }
        Ok(copy)
    }

    fn database(&self, name: &std::ffi::OsStr) -> PathBuf {
        self.directory.join(name)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// Copy the old database at `source` into a folder under `scratch`, read it
/// from the copy (read-only) and remove the copy.
///
/// # Errors
/// An error when the file cannot be copied or is not a readable database.
pub fn read_terminal_database(source: &Path, scratch: &Path) -> Result<OldDatabase> {
    let copy = Copy::make(source, scratch)?;
    let name = source.file_name().ok_or(StoreError::Invalid {
        what: "a database path without a file name",
    })?;
    let connection = Connection::open_with_flags(
        copy.database(name),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    read_all(&connection)
}

/// One table of the old database, whatever columns it has.
struct Table<'a> {
    connection: &'a Connection,
    name: &'static str,
    present: Vec<String>,
}

impl<'a> Table<'a> {
    fn open(connection: &'a Connection, name: &'static str) -> Result<Self> {
        let mut statement = connection.prepare(&format!("PRAGMA table_info({name})"))?;
        let present = statement
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Self {
            connection,
            name,
            present,
        })
    }

    /// The rows, `wanted` columns in order; a column the table lacks reads NULL.
    fn select<T>(
        &self,
        wanted: &[&str],
        order: &[&str],
        mut map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        if self.present.is_empty() {
            return Ok(Vec::new());
        }
        let columns = wanted
            .iter()
            .map(|column| {
                if self.present.iter().any(|have| have == column) {
                    format!("\"{column}\"")
                } else {
                    "NULL".to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let order = order
            .iter()
            .filter(|column| self.present.iter().any(|have| have == *column))
            .map(|column| format!("\"{column}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let order = if order.is_empty() {
            String::new()
        } else {
            format!("ORDER BY {order}")
        };
        let sql = format!("SELECT {columns} FROM \"{}\" {order}", self.name);
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement
            .query_map([], |row| map(row))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn count(&self) -> Result<usize> {
        if self.present.is_empty() {
            return Ok(0);
        }
        let total: i64 = self.connection.query_row(
            &format!("SELECT COUNT(*) FROM \"{}\"", self.name),
            [],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(total).unwrap_or(0))
    }
}

fn text(row: &Row<'_>, at: usize) -> rusqlite::Result<String> {
    Ok(row.get::<_, Option<String>>(at)?.unwrap_or_default())
}

fn flag(row: &Row<'_>, at: usize, default: bool) -> rusqlite::Result<bool> {
    Ok(row
        .get::<_, Option<i64>>(at)?
        .map_or(default, |value| value != 0))
}

fn number(row: &Row<'_>, at: usize, default: i64) -> rusqlite::Result<i64> {
    Ok(row.get::<_, Option<i64>>(at)?.unwrap_or(default))
}

fn blobs(
    connection: &Connection,
    table: &'static str,
    owner: &str,
    blob: &str,
) -> Result<Vec<OldBlob>> {
    Table::open(connection, table)?
        .select(&[owner, blob], &[], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<Vec<u8>>>(1)?,
            ))
        })
        .map(|rows| {
            rows.into_iter()
                .filter_map(|(owner, blob)| {
                    Some(OldBlob {
                        owner: owner?,
                        blob: blob?,
                    })
                })
                .collect()
        })
}

#[allow(clippy::too_many_lines)]
fn read_all(connection: &Connection) -> Result<OldDatabase> {
    let verification = Table::open(connection, "vault_config")?
        .select(&["verification_data"], &[], |row| {
            row.get::<_, Option<Vec<u8>>>(0)
        })?
        .into_iter()
        .flatten()
        .next();
    let folders = Table::open(connection, "folders")?.select(
        &["id", "name", "parent_id", "sort_order", "scope"],
        &["sort_order", "name"],
        |row| {
            Ok(OldFolder {
                id: text(row, 0)?,
                name: text(row, 1)?,
                parent_id: row.get(2)?,
                sort_order: number(row, 3, 0)?,
                scope: row
                    .get::<_, Option<String>>(4)?
                    .unwrap_or_else(|| "session".to_owned()),
            })
        },
    )?;
    let profiles = Table::open(connection, "credential_profiles")?.select(
        &[
            "id",
            "name",
            "username",
            "auth_type",
            "key_path",
            "port",
            "keepalive_interval",
            "connection_timeout",
            "terminal_theme",
            "default_font_size",
            "default_font_family",
            "scrollback_lines",
            "local_echo",
            "auto_reconnect",
            "reconnect_delay",
            "cli_flavor",
            "auto_commands",
            "jump_host_id",
            "jump_session_id",
        ],
        &["name"],
        |row| {
            Ok(OldProfile {
                id: text(row, 0)?,
                name: text(row, 1)?,
                username: text(row, 2)?,
                auth_type: text(row, 3)?,
                key_path: row.get(4)?,
                port: number(row, 5, 22)?,
                keepalive_interval: row.get(6)?,
                connection_timeout: row.get(7)?,
                terminal_theme: row.get(8)?,
                default_font_size: row.get(9)?,
                default_font_family: row.get(10)?,
                scrollback_lines: row.get(11)?,
                local_echo: flag(row, 12, false)?,
                auto_reconnect: flag(row, 13, true)?,
                reconnect_delay: row.get(14)?,
                cli_flavor: row.get(15)?,
                auto_commands: row.get(16)?,
                jump_host_id: row.get(17)?,
                jump_session_id: row.get(18)?,
            })
        },
    )?;
    let jump_hosts = Table::open(connection, "jump_hosts")?.select(
        &["id", "name", "host", "port", "profile_id"],
        &["name"],
        |row| {
            Ok(OldJumpHost {
                id: text(row, 0)?,
                name: text(row, 1)?,
                host: text(row, 2)?,
                port: number(row, 3, 22)?,
                profile_id: row.get(4)?,
            })
        },
    )?;
    let sessions = read_sessions(connection)?;
    let credentials = blobs(connection, "credentials", "session_id", "encrypted_data")?;
    let profile_credentials = blobs(
        connection,
        "profile_credentials",
        "profile_id",
        "encrypted_data",
    )?;
    let api_keys = blobs(connection, "api_keys", "key_type", "encrypted_data")?;
    let mapped_keys = Table::open(connection, "mapped_keys")?.select(
        &[
            "id",
            "key_combo",
            "command",
            "description",
            "is_secret",
            "command_encrypted",
        ],
        &["created_at", "key_combo"],
        |row| {
            Ok(OldMappedKey {
                id: text(row, 0)?,
                key_combo: text(row, 1)?,
                command: text(row, 2)?,
                description: row.get(3)?,
                is_secret: flag(row, 4, false)?,
                command_encrypted: row.get(5)?,
            })
        },
    )?;
    let snippets = Table::open(connection, "snippets")?.select(
        &["id", "session_id", "name", "command"],
        &["sort_order", "name"],
        |row| {
            Ok(OldSnippet {
                id: text(row, 0)?,
                session_id: row.get(1)?,
                name: text(row, 2)?,
                command: text(row, 3)?,
            })
        },
    )?;
    let highlights = read_highlights(connection)?;
    let tunnels = read_tunnels(connection)?;
    let settings =
        Table::open(connection, "settings")?.select(&["key", "value"], &["key"], |row| {
            Ok((text(row, 0)?, text(row, 1)?))
        })?;
    let recordings = Table::open(connection, "recordings")?.count()?;
    let cert_auth = Table::open(connection, "cert_auth_state")?.count()? > 0;
    Ok(OldDatabase {
        verification,
        folders,
        profiles,
        jump_hosts,
        sessions,
        credentials,
        profile_credentials,
        api_keys,
        mapped_keys,
        snippets,
        highlights,
        tunnels,
        settings,
        recordings,
        cert_auth,
    })
}

fn read_sessions(connection: &Connection) -> Result<Vec<OldSession>> {
    Table::open(connection, "sessions")?.select(
        &[
            "id",
            "name",
            "folder_id",
            "host",
            "port",
            "protocol",
            "sort_order",
            "profile_id",
            "auto_reconnect",
            "reconnect_delay",
            "scrollback_lines",
            "local_echo",
            "font_size_override",
            "font_family",
            "cli_flavor",
            "terminal_theme",
            "jump_host_id",
            "jump_session_id",
            "port_forwards",
            "auto_commands",
            "sftp_start_path",
            "legacy_ssh",
            "console_host",
            "console_port",
            "console_protocol",
            "console_profile_id",
            "console_legacy_ssh",
        ],
        &["sort_order", "name"],
        |row| {
            Ok(OldSession {
                id: text(row, 0)?,
                name: text(row, 1)?,
                folder_id: row.get(2)?,
                host: text(row, 3)?,
                port: number(row, 4, 22)?,
                protocol: row
                    .get::<_, Option<String>>(5)?
                    .unwrap_or_else(|| "ssh".to_owned()),
                sort_order: number(row, 6, 0)?,
                profile_id: row.get(7)?,
                auto_reconnect: flag(row, 8, true)?,
                reconnect_delay: row.get(9)?,
                scrollback_lines: row.get(10)?,
                local_echo: flag(row, 11, false)?,
                font_size_override: row.get(12)?,
                font_family: row.get(13)?,
                cli_flavor: row.get(14)?,
                terminal_theme: row.get(15)?,
                jump_host_id: row.get(16)?,
                jump_session_id: row.get(17)?,
                port_forwards: row.get(18)?,
                auto_commands: row.get(19)?,
                sftp_start_path: row.get(20)?,
                legacy_ssh: flag(row, 21, false)?,
                console_host: row.get(22)?,
                console_port: row.get(23)?,
                console_protocol: row.get(24)?,
                console_profile_id: row.get(25)?,
                console_legacy_ssh: flag(row, 26, false)?,
            })
        },
    )
}

fn read_highlights(connection: &Connection) -> Result<Vec<OldHighlight>> {
    Table::open(connection, "highlight_rules")?.select(
        &[
            "id",
            "name",
            "pattern",
            "is_regex",
            "case_sensitive",
            "whole_word",
            "foreground",
            "background",
            "bold",
            "italic",
            "underline",
            "category",
            "priority",
            "enabled",
            "session_id",
        ],
        &["priority", "name"],
        |row| {
            Ok(OldHighlight {
                id: text(row, 0)?,
                name: text(row, 1)?,
                pattern: text(row, 2)?,
                is_regex: flag(row, 3, false)?,
                case_sensitive: flag(row, 4, false)?,
                whole_word: flag(row, 5, false)?,
                foreground: row.get(6)?,
                background: row.get(7)?,
                bold: flag(row, 8, false)?,
                italic: flag(row, 9, false)?,
                underline: flag(row, 10, false)?,
                category: row
                    .get::<_, Option<String>>(11)?
                    .unwrap_or_else(|| "Custom".to_owned()),
                priority: number(row, 12, 0)?,
                enabled: flag(row, 13, true)?,
                session_id: row.get(14)?,
            })
        },
    )
}

fn read_tunnels(connection: &Connection) -> Result<Vec<OldTunnel>> {
    Table::open(connection, "tunnels")?.select(
        &[
            "id",
            "name",
            "host",
            "port",
            "profile_id",
            "jump_host_id",
            "jump_session_id",
            "forward_type",
            "local_port",
            "bind_address",
            "remote_host",
            "remote_port",
            "auto_start",
            "auto_reconnect",
            "max_retries",
            "enabled",
        ],
        &["name"],
        |row| {
            Ok(OldTunnel {
                id: text(row, 0)?,
                name: text(row, 1)?,
                host: text(row, 2)?,
                port: number(row, 3, 22)?,
                profile_id: row.get(4)?,
                jump_host_id: row.get(5)?,
                jump_session_id: row.get(6)?,
                forward_type: row
                    .get::<_, Option<String>>(7)?
                    .unwrap_or_else(|| "local".to_owned()),
                local_port: number(row, 8, 0)?,
                bind_address: row.get(9)?,
                remote_host: row.get(10)?,
                remote_port: row.get(11)?,
                auto_start: flag(row, 12, false)?,
                auto_reconnect: flag(row, 13, true)?,
                max_retries: row.get(14)?,
                enabled: flag(row, 15, true)?,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn environment(home: &Path) -> DataDirEnv {
        DataDirEnv {
            xdg_data_home: None,
            home: Some(home.to_path_buf()),
            local_app_data: Some(home.join("Local")),
        }
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    #[test]
    fn the_old_folder_follows_the_platform() {
        let env = environment(Path::new("/home/casey"));
        assert_eq!(
            terminal_data_dir(Platform::Linux, &env),
            Some(PathBuf::from("/home/casey/.local/share/netstacks"))
        );
        assert_eq!(
            terminal_data_dir(Platform::MacOs, &env),
            Some(PathBuf::from(
                "/home/casey/Library/Application Support/netstacks"
            ))
        );
        assert_eq!(
            terminal_data_dir(Platform::Windows, &env),
            Some(PathBuf::from("/home/casey/Local/netstacks"))
        );
        let xdg = DataDirEnv {
            xdg_data_home: Some(PathBuf::from("/data")),
            ..env
        };
        assert_eq!(
            terminal_data_dir(Platform::Linux, &xdg),
            Some(PathBuf::from("/data/netstacks"))
        );
        assert_eq!(
            terminal_data_dir(Platform::Linux, &DataDirEnv::default()),
            None
        );
    }

    #[test]
    fn the_database_is_found_by_override_then_config_then_default() {
        let home = TempDir::new();
        let env = environment(home.path());
        let default = home.path().join(".local/share/netstacks/netstacks.db");
        assert_eq!(find_terminal_database(Platform::Linux, &env, None), None);
        touch(&default);
        assert_eq!(
            find_terminal_database(Platform::Linux, &env, None),
            Some(default.clone())
        );
        let moved = home.path().join("elsewhere/old.db");
        touch(&moved);
        let config = default.with_file_name("config.json");
        std::fs::write(
            &config,
            format!("{{\"db_path\": {:?}}}", moved.to_str().unwrap()),
        )
        .unwrap();
        assert_eq!(
            find_terminal_database(Platform::Linux, &env, None),
            Some(moved.clone())
        );
        let overridden = home.path().join("override.db");
        touch(&overridden);
        assert_eq!(
            find_terminal_database(Platform::Linux, &env, Some(&overridden)),
            Some(overridden)
        );
        // A named file that is not there is not replaced by a later choice.
        assert_eq!(
            find_terminal_database(Platform::Linux, &env, Some(&home.path().join("none.db"))),
            None
        );
        std::fs::write(&config, "{ not json").unwrap();
        assert_eq!(
            find_terminal_database(Platform::Linux, &env, None),
            Some(default)
        );
    }

    #[test]
    fn a_database_missing_tables_and_columns_reads_what_it_has_and_cleans_up() {
        let directory = TempDir::new();
        let source = directory.path().join("netstacks.db");
        {
            let connection = Connection::open(&source).unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE folders (id TEXT, name TEXT, parent_id TEXT);
                     INSERT INTO folders VALUES ('a', 'Lab', NULL);
                     CREATE TABLE snippets (id TEXT, name TEXT, command TEXT);
                     INSERT INTO snippets VALUES ('s', 'n', 'c');",
                )
                .unwrap();
        }
        let before = std::fs::read(&source).unwrap();
        let scratch = directory.path().join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        let database = read_terminal_database(&source, &scratch).unwrap();
        assert_eq!(database.folders.len(), 1);
        assert_eq!(database.folders[0].scope, "session");
        assert_eq!(database.snippets[0].session_id, None);
        assert_eq!(database.sessions, Vec::new());
        assert_eq!(database.verification, None);
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
    }

    #[test]
    fn a_missing_or_foreign_file_is_an_error_and_leaves_no_copy() {
        let directory = TempDir::new();
        let scratch = directory.path().join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        assert!(read_terminal_database(&directory.path().join("none.db"), &scratch).is_err());
        let text = directory.path().join("text.db");
        std::fs::write(&text, b"this is not a database at all, just text").unwrap();
        assert!(read_terminal_database(&text, &scratch).is_err());
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
    }
}
