use rusqlite::types::Value;
use rusqlite::{Connection, Row, params};

use super::{
    delete_by_id, optional, optional_text_enum, push_patch, push_required, text_enum, update_by_id,
};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// A saved session's connection protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionProtocol {
    /// Secure Shell.
    Ssh,
    /// Telnet.
    Telnet,
    /// A physical serial port.
    Serial,
    /// A local shell.
    Local,
    /// An out-of-band console connection.
    Console,
}

impl SessionProtocol {
    /// The stable string persisted in SQLite.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Telnet => "telnet",
            Self::Serial => "serial",
            Self::Local => "local",
            Self::Console => "console",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "ssh" => Some(Self::Ssh),
            "telnet" => Some(Self::Telnet),
            "serial" => Some(Self::Serial),
            "local" => Some(Self::Local),
            "console" => Some(Self::Console),
            _ => None,
        }
    }
}

impl From<SessionProtocol> for Value {
    fn from(protocol: SessionProtocol) -> Self {
        Self::Text(protocol.as_str().to_owned())
    }
}

/// Serial-port parity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialParity {
    /// No parity bit.
    None,
    /// Even parity.
    Even,
    /// Odd parity.
    Odd,
}

impl SerialParity {
    /// The stable string persisted in SQLite.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Even => "even",
            Self::Odd => "odd",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "even" => Some(Self::Even),
            "odd" => Some(Self::Odd),
            _ => None,
        }
    }
}

impl From<SerialParity> for Value {
    fn from(parity: SerialParity) -> Self {
        Self::Text(parity.as_str().to_owned())
    }
}

/// Serial-port flow control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialFlowControl {
    /// No flow control.
    None,
    /// XON/XOFF software flow control.
    Software,
    /// RTS/CTS hardware flow control.
    Hardware,
}

impl SerialFlowControl {
    /// The stable string persisted in SQLite.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Software => "software",
            Self::Hardware => "hardware",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "software" => Some(Self::Software),
            "hardware" => Some(Self::Hardware),
            _ => None,
        }
    }
}

impl From<SerialFlowControl> for Value {
    fn from(flow_control: SerialFlowControl) -> Self {
        Self::Text(flow_control.as_str().to_owned())
    }
}

/// A session's OSC 52 clipboard-write policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Osc52Policy {
    /// Ignore device clipboard writes.
    Disabled,
    /// Allow device clipboard writes only for copy operations.
    OnlyCopy,
}

impl Osc52Policy {
    /// The stable string persisted in SQLite.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::OnlyCopy => "only-copy",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "disabled" => Some(Self::Disabled),
            "only-copy" => Some(Self::OnlyCopy),
            _ => None,
        }
    }
}

impl From<Osc52Policy> for Value {
    fn from(policy: Osc52Policy) -> Self {
        Self::Text(policy.as_str().to_owned())
    }
}

/// A saved terminal target and its terminal/connection preferences.
///
/// Secret overrides are represented only by vault-record identifiers. Optional
/// target fields allow one table to represent SSH, Telnet, serial, console, and
/// local-shell sessions without inventing placeholder hosts or ports.
#[allow(clippy::struct_excessive_bools)] // Independent persisted switches mirror the schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedSession {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional containing folder.
    pub folder_id: Option<String>,
    /// Display position within the folder.
    pub position: i64,
    /// Target protocol.
    pub protocol: SessionProtocol,
    /// Target host for network protocols.
    pub host: Option<String>,
    /// Target TCP port for network protocols.
    pub port: Option<i64>,
    /// Optional non-secret credential metadata reference.
    pub credential_profile_id: Option<String>,
    /// Optional encrypted per-session override reference.
    pub credential_override_id: Option<String>,
    /// Optional first SSH jump host.
    pub jump_host_id: Option<String>,
    /// Optional device CLI flavour used by terminal features.
    pub cli_flavour: Option<String>,
    /// Optional terminal colour theme.
    pub terminal_theme_id: Option<String>,
    /// Optional font-family override.
    pub font_family: Option<String>,
    /// Optional font-size override.
    pub font_size: Option<i64>,
    /// Scrollback line limit.
    pub scrollback_lines: i64,
    /// Whether a disconnected session offers automatic reconnection.
    pub auto_reconnect: bool,
    /// Optional terminal-server host for an out-of-band console.
    pub console_host: Option<String>,
    /// Optional terminal-server port for an out-of-band console.
    pub console_port: Option<i64>,
    /// Optional delay before the console wake carriage return.
    pub console_wake_delay_ms: Option<i64>,
    /// Optional serial device path/name.
    pub serial_device: Option<String>,
    /// Optional serial baud rate.
    pub serial_baud_rate: Option<i64>,
    /// Optional serial parity setting.
    pub serial_parity: Option<SerialParity>,
    /// Optional serial flow-control setting.
    pub serial_flow_control: Option<SerialFlowControl>,
    /// Whether legacy SSH algorithms are explicitly enabled.
    pub legacy_algorithms: bool,
    /// Optional SSH keepalive interval in seconds.
    pub keepalive_seconds: Option<i64>,
    /// Optional opaque JSON array of automatic commands.
    pub auto_commands: Option<String>,
    /// OSC 52 clipboard-write policy.
    pub osc52_policy: Osc52Policy,
    /// Whether terminal output is logged to a file.
    pub log_to_file: bool,
    /// Whether the session is recorded.
    pub record: bool,
    /// Whether SSH agent forwarding is explicitly enabled.
    pub agent_forwarding: bool,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a saved session.
#[allow(clippy::struct_excessive_bools)] // Independent creation values mirror the persisted switches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSavedSession {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional containing folder.
    pub folder_id: Option<String>,
    /// Display position.
    pub position: i64,
    /// Target protocol.
    pub protocol: SessionProtocol,
    /// Optional target host.
    pub host: Option<String>,
    /// Optional target port.
    pub port: Option<i64>,
    /// Optional credential metadata reference.
    pub credential_profile_id: Option<String>,
    /// Optional encrypted per-session override reference.
    pub credential_override_id: Option<String>,
    /// Optional first jump host.
    pub jump_host_id: Option<String>,
    /// Optional CLI flavour.
    pub cli_flavour: Option<String>,
    /// Optional terminal theme reference.
    pub terminal_theme_id: Option<String>,
    /// Optional font-family override.
    pub font_family: Option<String>,
    /// Optional font-size override.
    pub font_size: Option<i64>,
    /// Scrollback line limit.
    pub scrollback_lines: i64,
    /// Automatic-reconnect preference.
    pub auto_reconnect: bool,
    /// Optional console terminal-server host.
    pub console_host: Option<String>,
    /// Optional console terminal-server port.
    pub console_port: Option<i64>,
    /// Optional console wake delay.
    pub console_wake_delay_ms: Option<i64>,
    /// Optional serial device.
    pub serial_device: Option<String>,
    /// Optional serial baud rate.
    pub serial_baud_rate: Option<i64>,
    /// Optional serial parity.
    pub serial_parity: Option<SerialParity>,
    /// Optional serial flow control.
    pub serial_flow_control: Option<SerialFlowControl>,
    /// Legacy SSH algorithm preference.
    pub legacy_algorithms: bool,
    /// Optional SSH keepalive interval in seconds.
    pub keepalive_seconds: Option<i64>,
    /// Optional opaque JSON array of automatic commands.
    pub auto_commands: Option<String>,
    /// OSC 52 clipboard-write policy.
    pub osc52_policy: Osc52Policy,
    /// Session file-logging preference.
    pub log_to_file: bool,
    /// Session recording preference.
    pub record: bool,
    /// SSH agent-forwarding preference.
    pub agent_forwarding: bool,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable saved-session fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedSessionPatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Set, clear, or retain the folder.
    pub folder_id: Patch<String>,
    /// Replace or retain the display position.
    pub position: RequiredPatch<i64>,
    /// Replace or retain the protocol.
    pub protocol: RequiredPatch<SessionProtocol>,
    /// Set, clear, or retain the target host.
    pub host: Patch<String>,
    /// Set, clear, or retain the target port.
    pub port: Patch<i64>,
    /// Set, clear, or retain the credential metadata reference.
    pub credential_profile_id: Patch<String>,
    /// Set, clear, or retain the encrypted override reference.
    pub credential_override_id: Patch<String>,
    /// Set, clear, or retain the first jump host.
    pub jump_host_id: Patch<String>,
    /// Set, clear, or retain the CLI flavour.
    pub cli_flavour: Patch<String>,
    /// Set, clear, or retain the terminal theme.
    pub terminal_theme_id: Patch<String>,
    /// Set, clear, or retain the font family.
    pub font_family: Patch<String>,
    /// Set, clear, or retain the font size.
    pub font_size: Patch<i64>,
    /// Replace or retain the scrollback limit.
    pub scrollback_lines: RequiredPatch<i64>,
    /// Replace or retain automatic reconnection.
    pub auto_reconnect: RequiredPatch<bool>,
    /// Set, clear, or retain the console host.
    pub console_host: Patch<String>,
    /// Set, clear, or retain the console port.
    pub console_port: Patch<i64>,
    /// Set, clear, or retain the console wake delay.
    pub console_wake_delay_ms: Patch<i64>,
    /// Set, clear, or retain the serial device.
    pub serial_device: Patch<String>,
    /// Set, clear, or retain the serial baud rate.
    pub serial_baud_rate: Patch<i64>,
    /// Set, clear, or retain the serial parity.
    pub serial_parity: Patch<SerialParity>,
    /// Set, clear, or retain serial flow control.
    pub serial_flow_control: Patch<SerialFlowControl>,
    /// Replace or retain the legacy SSH algorithm preference.
    pub legacy_algorithms: RequiredPatch<bool>,
    /// Set, clear, or retain the SSH keepalive interval.
    pub keepalive_seconds: Patch<i64>,
    /// Set, clear, or retain the opaque automatic-command JSON array.
    pub auto_commands: Patch<String>,
    /// Replace or retain the OSC 52 policy.
    pub osc52_policy: RequiredPatch<Osc52Policy>,
    /// Replace or retain session file logging.
    pub log_to_file: RequiredPatch<bool>,
    /// Replace or retain session recording.
    pub record: RequiredPatch<bool>,
    /// Replace or retain SSH agent forwarding.
    pub agent_forwarding: RequiredPatch<bool>,
}

/// Repository for `saved_sessions`.
pub struct SavedSessionRepository<'connection> {
    connection: &'connection Connection,
}

const COLUMNS: &str = "id, name, folder_id, position, protocol, host, port, \
     credential_profile_id, credential_override_id, jump_host_id, cli_flavour, \
     terminal_theme_id, font_family, font_size, scrollback_lines, auto_reconnect, \
     console_host, console_port, console_wake_delay_ms, serial_device, \
     serial_baud_rate, serial_parity, serial_flow_control, legacy_algorithms, \
     keepalive_seconds, auto_commands, osc52_policy, log_to_file, record, agent_forwarding, \
     created_at, updated_at";

impl<'connection> SavedSessionRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a saved session.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewSavedSession) -> Result<()> {
        let sql = format!(
            "INSERT INTO saved_sessions ({COLUMNS}) VALUES \
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, \
              ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32)"
        );
        self.connection.execute(
            &sql,
            params![
                new.id,
                new.name,
                new.folder_id,
                new.position,
                new.protocol.as_str(),
                new.host,
                new.port,
                new.credential_profile_id,
                new.credential_override_id,
                new.jump_host_id,
                new.cli_flavour,
                new.terminal_theme_id,
                new.font_family,
                new.font_size,
                new.scrollback_lines,
                new.auto_reconnect,
                new.console_host,
                new.console_port,
                new.console_wake_delay_ms,
                new.serial_device,
                new.serial_baud_rate,
                new.serial_parity.map(SerialParity::as_str),
                new.serial_flow_control.map(SerialFlowControl::as_str),
                new.legacy_algorithms,
                new.keepalive_seconds,
                new.auto_commands,
                new.osc52_policy.as_str(),
                new.log_to_file,
                new.record,
                new.agent_forwarding,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a saved session by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<SavedSession>> {
        let sql = format!("SELECT {COLUMNS} FROM saved_sessions WHERE id = ?1");
        optional(self.connection.query_row(&sql, [id], map_session))
    }

    /// List saved sessions by folder and display position.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<SavedSession>> {
        let sql = format!("SELECT {COLUMNS} FROM saved_sessions ORDER BY folder_id, position, id");
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map([], map_session)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the session exists.
    /// Any assignment also writes `updated_at`; an all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: SavedSessionPatch, updated_at: i64) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();

        macro_rules! required {
            ($field:ident) => {
                push_required(
                    &mut assignments,
                    &mut values,
                    concat!(stringify!($field), " = ?"),
                    patch.$field,
                )
            };
        }
        macro_rules! nullable {
            ($field:ident) => {
                push_patch(
                    &mut assignments,
                    &mut values,
                    concat!(stringify!($field), " = ?"),
                    concat!(stringify!($field), " = NULL"),
                    patch.$field,
                )
            };
        }

        required!(name);
        nullable!(folder_id);
        required!(position);
        required!(protocol);
        nullable!(host);
        nullable!(port);
        nullable!(credential_profile_id);
        nullable!(credential_override_id);
        nullable!(jump_host_id);
        nullable!(cli_flavour);
        nullable!(terminal_theme_id);
        nullable!(font_family);
        nullable!(font_size);
        required!(scrollback_lines);
        required!(auto_reconnect);
        nullable!(console_host);
        nullable!(console_port);
        nullable!(console_wake_delay_ms);
        nullable!(serial_device);
        nullable!(serial_baud_rate);
        nullable!(serial_parity);
        nullable!(serial_flow_control);
        required!(legacy_algorithms);
        nullable!(keepalive_seconds);
        nullable!(auto_commands);
        required!(osc52_policy);
        required!(log_to_file);
        required!(record);
        required!(agent_forwarding);
        update_by_id(
            self.connection,
            "saved_sessions",
            &assignments,
            &mut values,
            id,
            Some(updated_at),
        )
    }

    /// Delete a saved session and its owned tunnels.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "saved_sessions", id)
    }
}

fn map_session(row: &Row<'_>) -> rusqlite::Result<SavedSession> {
    Ok(SavedSession {
        id: row.get(0)?,
        name: row.get(1)?,
        folder_id: row.get(2)?,
        position: row.get(3)?,
        protocol: text_enum(row, 4, "session protocol", SessionProtocol::parse)?,
        host: row.get(5)?,
        port: row.get(6)?,
        credential_profile_id: row.get(7)?,
        credential_override_id: row.get(8)?,
        jump_host_id: row.get(9)?,
        cli_flavour: row.get(10)?,
        terminal_theme_id: row.get(11)?,
        font_family: row.get(12)?,
        font_size: row.get(13)?,
        scrollback_lines: row.get(14)?,
        auto_reconnect: row.get(15)?,
        console_host: row.get(16)?,
        console_port: row.get(17)?,
        console_wake_delay_ms: row.get(18)?,
        serial_device: row.get(19)?,
        serial_baud_rate: row.get(20)?,
        serial_parity: optional_text_enum(row, 21, "serial parity", SerialParity::parse)?,
        serial_flow_control: optional_text_enum(
            row,
            22,
            "serial flow control",
            SerialFlowControl::parse,
        )?,
        legacy_algorithms: row.get(23)?,
        keepalive_seconds: row.get(24)?,
        auto_commands: row.get(25)?,
        osc52_policy: text_enum(row, 26, "OSC 52 policy", Osc52Policy::parse)?,
        log_to_file: row.get(27)?,
        record: row.get(28)?,
        agent_forwarding: row.get(29)?,
        created_at: row.get(30)?,
        updated_at: row.get(31)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;
    use crate::{
        CredentialKind, NewCredentialProfile, NewFolder, NewJumpHost, NewTerminalTheme,
        NewVaultRecord,
    };

    fn create_references(store: &crate::Store) {
        store
            .folders()
            .create(&NewFolder {
                id: "folder".into(),
                name: "Folder".into(),
                parent_id: None,
                position: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store
            .vault_records()
            .create(&NewVaultRecord {
                id: "override".into(),
                kind: "session-override".into(),
                revision: 1,
                envelope: vec![1],
            })
            .unwrap();
        store
            .credential_profiles()
            .create(&NewCredentialProfile {
                id: "credential".into(),
                name: "Credential".into(),
                kind: CredentialKind::Password,
                username: Some("admin".into()),
                vault_record_id: None,
                snmp_version: None,
                snmp_community_record_id: None,
                auto_commands: None,
                jump_host_id: None,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store
            .terminal_themes()
            .create(&NewTerminalTheme {
                id: "theme".into(),
                name: "Theme".into(),
                definition: "opaque".into(),
                is_builtin: false,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store
            .jump_hosts()
            .create(&NewJumpHost {
                id: "jump".into(),
                name: "Jump".into(),
                host: "jump.example.com".into(),
                port: 22,
                credential_profile_id: None,
                parent_jump_host_id: None,
                position: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
    }

    fn original() -> SavedSession {
        SavedSession {
            id: "session".into(),
            name: "Core router".into(),
            folder_id: Some("folder".into()),
            position: 2,
            protocol: SessionProtocol::Ssh,
            host: Some("Core.Example.com".into()),
            port: Some(22),
            credential_profile_id: Some("credential".into()),
            credential_override_id: Some("override".into()),
            jump_host_id: Some("jump".into()),
            cli_flavour: Some("ios-xe".into()),
            terminal_theme_id: Some("theme".into()),
            font_family: Some("Monospace".into()),
            font_size: Some(14),
            scrollback_lines: 10_000,
            auto_reconnect: true,
            console_host: Some("console.example.com".into()),
            console_port: Some(2022),
            console_wake_delay_ms: Some(500),
            serial_device: Some("/dev/ttyUSB0".into()),
            serial_baud_rate: Some(9_600),
            serial_parity: Some(SerialParity::None),
            serial_flow_control: Some(SerialFlowControl::None),
            legacy_algorithms: true,
            keepalive_seconds: Some(30),
            auto_commands: Some(r#"["enable","terminal length 0"]"#.into()),
            osc52_policy: Osc52Policy::OnlyCopy,
            log_to_file: true,
            record: true,
            agent_forwarding: true,
            created_at: 10,
            updated_at: 11,
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn saved_session_round_trip_covers_every_column_and_patch_mode() {
        let store = test_store();
        create_references(&store);
        let repository = store.saved_sessions();
        let original = original();
        repository
            .create(&NewSavedSession {
                id: original.id.clone(),
                name: original.name.clone(),
                folder_id: original.folder_id.clone(),
                position: original.position,
                protocol: original.protocol,
                host: original.host.clone(),
                port: original.port,
                credential_profile_id: original.credential_profile_id.clone(),
                credential_override_id: original.credential_override_id.clone(),
                jump_host_id: original.jump_host_id.clone(),
                cli_flavour: original.cli_flavour.clone(),
                terminal_theme_id: original.terminal_theme_id.clone(),
                font_family: original.font_family.clone(),
                font_size: original.font_size,
                scrollback_lines: original.scrollback_lines,
                auto_reconnect: original.auto_reconnect,
                console_host: original.console_host.clone(),
                console_port: original.console_port,
                console_wake_delay_ms: original.console_wake_delay_ms,
                serial_device: original.serial_device.clone(),
                serial_baud_rate: original.serial_baud_rate,
                serial_parity: original.serial_parity,
                serial_flow_control: original.serial_flow_control,
                legacy_algorithms: original.legacy_algorithms,
                keepalive_seconds: original.keepalive_seconds,
                auto_commands: original.auto_commands.clone(),
                osc52_policy: original.osc52_policy,
                log_to_file: original.log_to_file,
                record: original.record,
                agent_forwarding: original.agent_forwarding,
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(repository.get("session").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);

        assert!(
            repository
                .update("session", SavedSessionPatch::default(), 99)
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", SavedSessionPatch::default(), 99)
                .unwrap()
        );
        assert_eq!(repository.get("session").unwrap(), Some(original.clone()));

        repository
            .update(
                "session",
                SavedSessionPatch {
                    name: RequiredPatch::Set("Serial router".into()),
                    folder_id: Patch::Clear,
                    position: RequiredPatch::Set(3),
                    protocol: RequiredPatch::Set(SessionProtocol::Serial),
                    host: Patch::Clear,
                    port: Patch::Clear,
                    credential_profile_id: Patch::Clear,
                    credential_override_id: Patch::Clear,
                    jump_host_id: Patch::Clear,
                    cli_flavour: Patch::Clear,
                    terminal_theme_id: Patch::Clear,
                    font_family: Patch::Clear,
                    font_size: Patch::Clear,
                    scrollback_lines: RequiredPatch::Set(20_000),
                    auto_reconnect: RequiredPatch::Set(false),
                    console_host: Patch::Clear,
                    console_port: Patch::Clear,
                    console_wake_delay_ms: Patch::Clear,
                    serial_device: Patch::Set("/dev/ttyUSB1".into()),
                    serial_baud_rate: Patch::Set(115_200),
                    serial_parity: Patch::Set(SerialParity::Even),
                    serial_flow_control: Patch::Set(SerialFlowControl::Hardware),
                    legacy_algorithms: RequiredPatch::Set(false),
                    keepalive_seconds: Patch::Clear,
                    auto_commands: Patch::Clear,
                    osc52_policy: RequiredPatch::Set(Osc52Policy::Disabled),
                    log_to_file: RequiredPatch::Set(false),
                    record: RequiredPatch::Set(false),
                    agent_forwarding: RequiredPatch::Set(false),
                },
                12,
            )
            .unwrap();
        assert_eq!(
            repository.get("session").unwrap(),
            Some(SavedSession {
                name: "Serial router".into(),
                folder_id: None,
                position: 3,
                protocol: SessionProtocol::Serial,
                host: None,
                port: None,
                credential_profile_id: None,
                credential_override_id: None,
                jump_host_id: None,
                cli_flavour: None,
                terminal_theme_id: None,
                font_family: None,
                font_size: None,
                scrollback_lines: 20_000,
                auto_reconnect: false,
                console_host: None,
                console_port: None,
                console_wake_delay_ms: None,
                serial_device: Some("/dev/ttyUSB1".into()),
                serial_baud_rate: Some(115_200),
                serial_parity: Some(SerialParity::Even),
                serial_flow_control: Some(SerialFlowControl::Hardware),
                legacy_algorithms: false,
                keepalive_seconds: None,
                auto_commands: None,
                osc52_policy: Osc52Policy::Disabled,
                log_to_file: false,
                record: false,
                agent_forwarding: false,
                updated_at: 12,
                ..original.clone()
            })
        );

        repository
            .update(
                "session",
                SavedSessionPatch {
                    name: RequiredPatch::Keep,
                    folder_id: Patch::Set("folder".into()),
                    position: RequiredPatch::Keep,
                    protocol: RequiredPatch::Keep,
                    host: Patch::Set("host".into()),
                    port: Patch::Set(22),
                    credential_profile_id: Patch::Set("credential".into()),
                    credential_override_id: Patch::Set("override".into()),
                    jump_host_id: Patch::Set("jump".into()),
                    cli_flavour: Patch::Set("juniper".into()),
                    terminal_theme_id: Patch::Set("theme".into()),
                    font_family: Patch::Set("Mono".into()),
                    font_size: Patch::Set(16),
                    scrollback_lines: RequiredPatch::Keep,
                    auto_reconnect: RequiredPatch::Keep,
                    console_host: Patch::Set("console".into()),
                    console_port: Patch::Set(2000),
                    console_wake_delay_ms: Patch::Set(100),
                    serial_device: Patch::Clear,
                    serial_baud_rate: Patch::Clear,
                    serial_parity: Patch::Clear,
                    serial_flow_control: Patch::Clear,
                    legacy_algorithms: RequiredPatch::Set(true),
                    keepalive_seconds: Patch::Set(60),
                    auto_commands: Patch::Set(r#"["show version"]"#.into()),
                    osc52_policy: RequiredPatch::Set(Osc52Policy::OnlyCopy),
                    log_to_file: RequiredPatch::Set(true),
                    record: RequiredPatch::Set(true),
                    agent_forwarding: RequiredPatch::Set(true),
                },
                13,
            )
            .unwrap();
        assert_eq!(
            repository.get("session").unwrap(),
            Some(SavedSession {
                name: "Serial router".into(),
                folder_id: Some("folder".into()),
                position: 3,
                protocol: SessionProtocol::Serial,
                host: Some("host".into()),
                port: Some(22),
                credential_profile_id: Some("credential".into()),
                credential_override_id: Some("override".into()),
                jump_host_id: Some("jump".into()),
                cli_flavour: Some("juniper".into()),
                terminal_theme_id: Some("theme".into()),
                font_family: Some("Mono".into()),
                font_size: Some(16),
                scrollback_lines: 20_000,
                auto_reconnect: false,
                console_host: Some("console".into()),
                console_port: Some(2000),
                console_wake_delay_ms: Some(100),
                serial_device: None,
                serial_baud_rate: None,
                serial_parity: None,
                serial_flow_control: None,
                legacy_algorithms: true,
                keepalive_seconds: Some(60),
                auto_commands: Some(r#"["show version"]"#.into()),
                osc52_policy: Osc52Policy::OnlyCopy,
                log_to_file: true,
                record: true,
                agent_forwarding: true,
                updated_at: 13,
                ..original
            })
        );
        assert!(repository.delete("session").unwrap());
    }

    #[test]
    fn every_closed_set_has_its_exact_persisted_spellings() {
        for (protocol, spelling) in [
            (SessionProtocol::Ssh, "ssh"),
            (SessionProtocol::Telnet, "telnet"),
            (SessionProtocol::Serial, "serial"),
            (SessionProtocol::Local, "local"),
            (SessionProtocol::Console, "console"),
        ] {
            assert_eq!(protocol.as_str(), spelling);
        }
        for (parity, spelling) in [
            (SerialParity::None, "none"),
            (SerialParity::Even, "even"),
            (SerialParity::Odd, "odd"),
        ] {
            assert_eq!(parity.as_str(), spelling);
        }
        for (flow_control, spelling) in [
            (SerialFlowControl::None, "none"),
            (SerialFlowControl::Software, "software"),
            (SerialFlowControl::Hardware, "hardware"),
        ] {
            assert_eq!(flow_control.as_str(), spelling);
        }
        assert_eq!(Osc52Policy::Disabled.as_str(), "disabled");
        assert_eq!(Osc52Policy::OnlyCopy.as_str(), "only-copy");
    }
}
