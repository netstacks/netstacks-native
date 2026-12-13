//! UI-safe catalogue records shared with the SQLite repositories.

use crate::{HostKeyFingerprint, Patch, RequiredPatch};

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

    /// Parse the stable persisted spelling.
    #[must_use]
    pub fn from_persisted(value: &str) -> Option<Self> {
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

    /// Parse the stable persisted spelling.
    #[must_use]
    pub fn from_persisted(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "even" => Some(Self::Even),
            "odd" => Some(Self::Odd),
            _ => None,
        }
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

    /// Parse the stable persisted spelling.
    #[must_use]
    pub fn from_persisted(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "software" => Some(Self::Software),
            "hardware" => Some(Self::Hardware),
            _ => None,
        }
    }
}

/// USB identifiers the platform reported for a serial port.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsbPortInfo {
    /// USB vendor identifier, when reported.
    pub vendor_id: Option<u16>,
    /// USB product identifier, when reported.
    pub product_id: Option<u16>,
    /// Manufacturer name, when reported.
    pub manufacturer: Option<String>,
    /// Product name, when reported.
    pub product: Option<String>,
    /// Device serial number, when reported.
    pub serial_number: Option<String>,
}

/// One available serial port, as the pickers show it (`docs/11` M2-T7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialPortInfo {
    /// The device path or name to open.
    pub port_name: String,
    /// USB identifiers, when the platform reports the port as a USB device.
    pub usb: Option<UsbPortInfo>,
}

impl SerialPortInfo {
    /// A one-line description: the product or manufacturer when known, else the
    /// port name alone.
    #[must_use]
    pub fn description(&self) -> String {
        if let Some(usb) = &self.usb {
            if let Some(product) = &usb.product {
                return format!("{} — {product}", self.port_name);
            }
            if let Some(manufacturer) = &usb.manufacturer {
                return format!("{} — {manufacturer}", self.port_name);
            }
        }
        self.port_name.clone()
    }
}

/// A saved session's OSC 52 clipboard-write policy.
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

    /// Parse the stable persisted spelling.
    #[must_use]
    pub fn from_persisted(value: &str) -> Option<Self> {
        match value {
            "disabled" => Some(Self::Disabled),
            "only-copy" => Some(Self::OnlyCopy),
            _ => None,
        }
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
    /// Optional saved session used as the first SSH jump hop.
    pub jump_session_id: Option<String>,
    /// Whether this session connects directly, bypassing its credential profile's default jump.
    pub jump_direct: bool,
    /// Optional device CLI flavour used by terminal features.
    pub cli_flavour: Option<String>,
    /// Optional remote folder the file browser opens in (`docs/11` M2-T10).
    pub sftp_start_path: Option<String>,
    /// Optional terminal colour theme.
    pub terminal_theme_id: Option<String>,
    /// Optional font-family override.
    pub font_family: Option<String>,
    /// Optional font-size override.
    pub font_size: Option<i64>,
    /// Scrollback line limit, or none to inherit the credential profile's, then the
    /// Terminal setting.
    pub scrollback_lines: Option<i64>,
    /// Whether typed printable input is also shown in the tab's terminal.
    pub local_echo: bool,
    /// Whether a disconnected session offers automatic reconnection.
    pub auto_reconnect: bool,
    /// Seconds between reconnection attempts, 1 to 60, or none to inherit the
    /// credential profile's, then the default of 5 (`docs/11` M2-T12).
    pub reconnect_delay: Option<i64>,
    /// Optional terminal-server host for an out-of-band console.
    pub console_host: Option<String>,
    /// Optional terminal-server port for an out-of-band console.
    pub console_port: Option<i64>,
    /// Optional delay before the console wake carriage return.
    pub console_wake_delay_ms: Option<i64>,
    /// Optional transport used to reach an out-of-band console terminal server.
    pub console_protocol: Option<SessionProtocol>,
    /// Optional terminal-server credential profile for a console.
    pub console_profile_id: Option<String>,
    /// Whether legacy SSH algorithms are enabled for an SSH console.
    pub console_legacy_algorithms: bool,
    /// Whether a Telnet session logs in at the device's prompts.
    pub telnet_auto_login: bool,
    /// Optional serial device path/name.
    pub serial_device: Option<String>,
    /// Optional serial baud rate.
    pub serial_baud_rate: Option<i64>,
    /// Optional serial data bits (5 to 8).
    pub serial_data_bits: Option<i64>,
    /// Optional serial parity setting.
    pub serial_parity: Option<SerialParity>,
    /// Optional serial stop bits (1 or 2).
    pub serial_stop_bits: Option<i64>,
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
    /// Whether the session is starred in the sidebar's Favorites section.
    pub favorite: bool,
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
    /// Optional encrypted override reference.
    pub credential_override_id: Option<String>,
    /// Optional first jump host.
    pub jump_host_id: Option<String>,
    /// Optional saved session used as the first jump hop.
    pub jump_session_id: Option<String>,
    /// Whether this session connects directly, bypassing its credential profile's default jump.
    pub jump_direct: bool,
    /// Optional CLI flavour.
    pub cli_flavour: Option<String>,
    /// Optional remote folder the file browser opens in.
    pub sftp_start_path: Option<String>,
    /// Optional terminal theme reference.
    pub terminal_theme_id: Option<String>,
    /// Optional font-family override.
    pub font_family: Option<String>,
    /// Optional font-size override.
    pub font_size: Option<i64>,
    /// Scrollback line limit, or none to inherit.
    pub scrollback_lines: Option<i64>,
    /// Local-echo preference.
    pub local_echo: bool,
    /// Automatic-reconnect preference.
    pub auto_reconnect: bool,
    /// Optional seconds between reconnection attempts, 1 to 60.
    pub reconnect_delay: Option<i64>,
    /// Optional console terminal-server host.
    pub console_host: Option<String>,
    /// Optional console terminal-server port.
    pub console_port: Option<i64>,
    /// Optional delay before the console wake carriage return.
    pub console_wake_delay_ms: Option<i64>,
    /// Optional transport used to reach an out-of-band console terminal server.
    pub console_protocol: Option<SessionProtocol>,
    /// Optional terminal-server credential profile for a console.
    pub console_profile_id: Option<String>,
    /// Whether legacy SSH algorithms are enabled for an SSH console.
    pub console_legacy_algorithms: bool,
    /// Whether a Telnet session logs in at the device's prompts.
    pub telnet_auto_login: bool,
    /// Optional serial device path/name.
    pub serial_device: Option<String>,
    /// Optional serial baud rate.
    pub serial_baud_rate: Option<i64>,
    /// Optional serial data bits (5 to 8).
    pub serial_data_bits: Option<i64>,
    /// Optional serial parity setting.
    pub serial_parity: Option<SerialParity>,
    /// Optional serial stop bits (1 or 2).
    pub serial_stop_bits: Option<i64>,
    /// Optional serial flow-control setting.
    pub serial_flow_control: Option<SerialFlowControl>,
    /// Legacy SSH algorithm preference.
    pub legacy_algorithms: bool,
    /// Optional SSH keepalive interval in seconds.
    pub keepalive_seconds: Option<i64>,
    /// Optional opaque automatic-command JSON array.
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
    /// Set, clear, or retain the saved session used as the first jump hop.
    pub jump_session_id: Patch<String>,
    /// Replace or retain the direct-connection override.
    pub jump_direct: RequiredPatch<bool>,
    /// Set, clear, or retain the CLI flavour.
    pub cli_flavour: Patch<String>,
    /// Set, clear, or retain the file browser's start folder.
    pub sftp_start_path: Patch<String>,
    /// Set, clear, or retain the terminal theme reference.
    pub terminal_theme_id: Patch<String>,
    /// Set, clear, or retain the font family.
    pub font_family: Patch<String>,
    /// Set, clear, or retain the font size.
    pub font_size: Patch<i64>,
    /// Set, clear (inherit), or retain the scrollback limit.
    pub scrollback_lines: Patch<i64>,
    /// Replace or retain local echo.
    pub local_echo: RequiredPatch<bool>,
    /// Replace or retain automatic reconnection.
    pub auto_reconnect: RequiredPatch<bool>,
    /// Set, clear (inherit), or retain the reconnect delay.
    pub reconnect_delay: Patch<i64>,
    /// Set, clear, or retain the console host.
    pub console_host: Patch<String>,
    /// Set, clear, or retain the console port.
    pub console_port: Patch<i64>,
    /// Set, clear, or retain the console wake carriage return.
    pub console_wake_delay_ms: Patch<i64>,
    /// Set, clear, or retain the console transport.
    pub console_protocol: Patch<SessionProtocol>,
    /// Set, clear, or retain the console terminal-server credential profile.
    pub console_profile_id: Patch<String>,
    /// Replace or retain legacy SSH algorithms for an SSH console.
    pub console_legacy_algorithms: RequiredPatch<bool>,
    /// Replace or retain Telnet login at the device's prompts.
    pub telnet_auto_login: RequiredPatch<bool>,
    /// Set, clear, or retain the serial device.
    pub serial_device: Patch<String>,
    /// Set, clear, or retain the serial baud rate.
    pub serial_baud_rate: Patch<i64>,
    /// Set, clear, or retain serial data bits.
    pub serial_data_bits: Patch<i64>,
    /// Set, clear, or retain serial parity.
    pub serial_parity: Patch<SerialParity>,
    /// Set, clear, or retain serial stop bits.
    pub serial_stop_bits: Patch<i64>,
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
    /// Replace or retain the favourite flag.
    pub favorite: RequiredPatch<bool>,
}

/// A saved-session folder in a user-defined tree and ordering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Parent folder, or `None` for a root folder.
    pub parent_id: Option<String>,
    /// Ordering among siblings.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewFolder {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional parent identifier.
    pub parent_id: Option<String>,
    /// Display position.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable folder fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderPatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Set, clear, or retain the parent.
    pub parent_id: Patch<String>,
    /// Replace or retain the sibling position.
    pub position: RequiredPatch<i64>,
}

/// One node of the saved-session tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeNode {
    /// A saved session, by identifier.
    Session(String),
    /// A folder, by identifier.
    Folder(String),
}

/// Where a node of the saved-session tree goes: its folder and its place among
/// the nodes of the same kind there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    /// The session or folder that moves.
    pub node: TreeNode,
    /// The folder it goes into, or none for the top level.
    pub parent_id: Option<String>,
    /// Its display position among its siblings of the same kind.
    pub position: i64,
}

/// The authentication material represented by a credential profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialKind {
    /// A password or passphrase held in the vault.
    Password,
    /// An imported private key held in the vault.
    Key,
    /// A key supplied by an SSH agent.
    Agent,
    /// A certificate credential held in the vault.
    Certificate,
}

impl CredentialKind {
    /// The stable string persisted in SQLite.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Key => "key",
            Self::Agent => "agent",
            Self::Certificate => "certificate",
        }
    }

    /// Parse the stable persisted spelling.
    #[must_use]
    pub fn from_persisted(value: &str) -> Option<Self> {
        match value {
            "password" => Some(Self::Password),
            "key" => Some(Self::Key),
            "agent" => Some(Self::Agent),
            "certificate" => Some(Self::Certificate),
            _ => None,
        }
    }
}

/// The connection and terminal fields a credential profile gives its sessions.
///
/// A session's own value wins, then the profile's, then the application
/// setting. `None` leaves the choice to the next level.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileSettings {
    /// Port a session that names none connects to.
    pub default_port: Option<i64>,
    /// SSH keepalive interval in seconds, `0` for none.
    pub keepalive_seconds: Option<i64>,
    /// Seconds allowed to open the connection, 1 to 300.
    pub connect_timeout_seconds: Option<i64>,
    /// Terminal colour theme of the profile's sessions.
    pub terminal_theme_id: Option<String>,
    /// Terminal font family of the profile's sessions.
    pub font_family: Option<String>,
    /// Terminal font size of the profile's sessions, 8 to 32.
    pub font_size: Option<i64>,
    /// Scrollback lines of the profile's sessions, 100 to 100000.
    pub scrollback_lines: Option<i64>,
    /// Whether the profile's sessions also show typed input.
    pub local_echo: bool,
    /// Whether the profile's sessions reconnect by themselves when the
    /// transport is lost (`docs/11` M2-T12). Like `local_echo`, a session that
    /// does not ask for it still gets it from its profile.
    pub auto_reconnect: bool,
    /// Seconds between reconnection attempts for the profile's sessions, 1 to 60.
    pub reconnect_delay: Option<i64>,
}

/// Non-secret metadata for a credential profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialProfile {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Authentication material kind.
    pub kind: CredentialKind,
    /// Optional login name shown by selectors.
    pub username: Option<String>,
    /// Optional opaque vault-record reference holding the secret material.
    pub vault_record_id: Option<String>,
    /// Optional SNMP version label.
    pub snmp_version: Option<String>,
    /// Optional encrypted vault-record reference holding the SNMP community.
    pub snmp_community_record_id: Option<String>,
    /// Optional opaque JSON array of automatic commands.
    pub auto_commands: Option<String>,
    /// Optional jump-host metadata reference.
    pub jump_host_id: Option<String>,
    /// Optional saved session used as the profile's default jump hop.
    pub jump_session_id: Option<String>,
    /// Optional OpenSSH user certificate public text for `Certificate` profiles.
    pub certificate_public_key: Option<String>,
    /// Connection and terminal fields the profile's sessions inherit.
    pub settings: ProfileSettings,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

impl SavedSession {
    /// The SSH port the session connects to: its own, else its credential
    /// profile's default, else 22. `profile` is the profile the session names.
    #[must_use]
    pub fn effective_port(&self, profile: Option<&CredentialProfile>) -> i64 {
        self.port
            .or_else(|| profile.and_then(|profile| profile.settings.default_port))
            .unwrap_or(22)
    }
}

/// How a trusted host key entered the local store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKeySource {
    /// Accepted interactively on first use.
    FirstUse,
    /// Explicitly pinned by the user.
    Pinned,
    /// Imported one-way from an existing trust store.
    Imported,
    /// Supplied by an Enterprise controller.
    Controller,
}

impl HostKeySource {
    /// The stable string persisted in SQLite.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FirstUse => "first-use",
            Self::Pinned => "pinned",
            Self::Imported => "imported",
            Self::Controller => "controller",
        }
    }

    /// Parse the stable persisted spelling.
    #[must_use]
    pub fn from_persisted(value: &str) -> Option<Self> {
        match value {
            "first-use" => Some(Self::FirstUse),
            "pinned" => Some(Self::Pinned),
            "imported" => Some(Self::Imported),
            "controller" => Some(Self::Controller),
            _ => None,
        }
    }
}

/// One trusted SSH host key. Multiple algorithms and fingerprints may coexist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKeyRecord {
    /// Lower-cased DNS name or IP literal, with names and IP literals kept distinct.
    pub endpoint_host: String,
    /// SSH TCP port.
    pub endpoint_port: i64,
    /// SSH public-key algorithm name.
    pub key_type: String,
    /// Encoded SSH public-key bytes.
    pub public_key: Vec<u8>,
    /// SHA-256 fingerprint used for display and stable identity.
    pub fingerprint_sha256: HostKeyFingerprint,
    /// First observation timestamp.
    pub first_seen: i64,
    /// Most recent observation timestamp.
    pub last_seen: i64,
    /// Trust provenance.
    pub source: HostKeySource,
}

/// Metadata for an asciicast recording whose bytes live in backend storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Optional saved-session reference, cleared when that session is deleted.
    pub session_id: Option<String>,
    /// Recording path supplied by the recording service.
    pub path: String,
    /// Start timestamp.
    pub started_at: i64,
    /// End timestamp, or `None` while recording.
    pub ended_at: Option<i64>,
    /// Current file size in bytes.
    pub size_bytes: i64,
    /// Recorded duration in milliseconds.
    pub duration_ms: i64,
    /// Terminal width in columns when the recording started.
    pub columns: u16,
    /// Terminal height in rows when the recording started.
    pub rows: u16,
}

/// The format a session log is written in (`docs/11` M2-T11).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SessionLogFormat {
    /// Plain text: escape sequences removed with the VT parser.
    #[default]
    Plain,
    /// Raw: the bytes as received, scrubbed per complete line.
    Raw,
    /// HTML: one document in the session theme's colours.
    Html,
}

impl SessionLogFormat {
    /// The value the settings store and the picker use.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Raw => "raw",
            Self::Html => "html",
        }
    }

    /// The file's extension for this format: `log`, `ansi.log` or `html`.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Plain => "log",
            Self::Raw => "ansi.log",
            Self::Html => "html",
        }
    }

    /// The format a stored setting value names; unknown values are [`Self::Plain`],
    /// the default format.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "raw" => Self::Raw,
            "html" => Self::Html,
            _ => Self::Plain,
        }
    }
}

/// A session log's file, while it is being written or once it is finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionLog {
    /// The file's name, unique within its directory.
    pub name: String,
    /// The file's full path.
    pub path: String,
    /// The format it is written in.
    pub format: SessionLogFormat,
    /// Whether every line carries its start timestamp.
    pub timestamps: bool,
    /// When writing began, in seconds since the Unix epoch.
    pub started_at: i64,
    /// The file's size in bytes; final once the log has stopped.
    pub size_bytes: i64,
}

/// One log file in the logs directory, for the settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFile {
    /// The file's name.
    pub name: String,
    /// The file's full path.
    pub path: String,
    /// The file's size in bytes.
    pub size_bytes: i64,
    /// Its last modification, in seconds since the Unix epoch.
    pub modified_at: i64,
}

/// What Start Session Log… asks the backend for (`docs/11` M2-T11).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRequest {
    /// The file name's stem; the backend appends the timestamp and extension
    /// and sanitises what cannot be a file name.
    pub name: String,
    /// The format to write.
    pub format: SessionLogFormat,
    /// Whether every line carries its start timestamp.
    pub timestamps: bool,
    /// The directory to write in, or `None` for the backend's default (the
    /// data directory, open question 12).
    pub directory: Option<String>,
}

/// One SSH hop in a jump chain. `parent_jump_host_id` links to the next outer hop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpHost {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// DNS name or IP literal.
    pub host: String,
    /// SSH TCP port.
    pub port: i64,
    /// Optional non-secret credential metadata reference.
    pub credential_profile_id: Option<String>,
    /// Optional next outer hop, allowing chains up to [`limits::MAX_JUMP_HOPS`].
    pub parent_jump_host_id: Option<String>,
    /// Display position.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a jump host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewJumpHost {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// DNS name or IP literal.
    pub host: String,
    /// SSH TCP port.
    pub port: i64,
    /// Optional credential metadata reference.
    pub credential_profile_id: Option<String>,
    /// Optional next outer hop identifier.
    pub parent_jump_host_id: Option<String>,
    /// Display position.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable jump-host fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpHostPatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Replace or retain the host.
    pub host: RequiredPatch<String>,
    /// Replace or retain the port.
    pub port: RequiredPatch<i64>,
    /// Set, clear, or retain the credential reference.
    pub credential_profile_id: Patch<String>,
    /// Set, clear, or retain the next outer hop.
    pub parent_jump_host_id: Patch<String>,
    /// Replace or retain the display position.
    pub position: RequiredPatch<i64>,
}

/// Direction of a port forward or standalone SSH tunnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelDirection {
    /// Listen locally and forward through the remote endpoint (`-L`).
    Local,
    /// Listen remotely and forward to the local client (`-R`).
    Remote,
    /// Dynamic SOCKS5 proxy (`-D`).
    Dynamic,
}

impl TunnelDirection {
    /// The stable string persisted in SQLite.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
            Self::Dynamic => "dynamic",
        }
    }

    /// Parse the stable persisted spelling.
    #[must_use]
    pub fn from_persisted(value: &str) -> Option<Self> {
        match value {
            "local" => Some(Self::Local),
            "remote" => Some(Self::Remote),
            "dynamic" => Some(Self::Dynamic),
            _ => None,
        }
    }
}

/// A per-session port forward (`session_id.is_some()`) or standalone SSH tunnel
/// (`session_id.is_none()`), per `docs/11` M2-T9.
#[allow(clippy::struct_excessive_bools)] // Independent persisted switches mirror the schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tunnel {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Owning saved session for per-session forwards, or `None` for standalone tunnels.
    pub session_id: Option<String>,
    /// SSH host for standalone tunnels (`None` for per-session forwards).
    pub host: Option<String>,
    /// SSH TCP port for standalone tunnels (default 22).
    pub port: Option<i64>,
    /// Credential profile for standalone tunnels.
    pub credential_profile_id: Option<String>,
    /// Optional jump host for standalone tunnels.
    pub jump_host_id: Option<String>,
    /// Optional saved session used as jump hop for standalone tunnels.
    pub jump_session_id: Option<String>,
    /// Direction: `local`, `remote`, or `dynamic`.
    pub direction: TunnelDirection,
    /// Bind address (must be loopback for local and dynamic forwards).
    pub listen_host: String,
    /// Local port (or remote bind port for `Remote`).
    pub listen_port: i64,
    /// Target host (`None` for `Dynamic`).
    pub target_host: Option<String>,
    /// Target port (`None` for `Dynamic`).
    pub target_port: Option<i64>,
    /// Whether this forward is enabled (per-session forwards).
    pub enabled: bool,
    /// Whether a standalone tunnel starts automatically at launch.
    pub auto_start: bool,
    /// Whether a standalone tunnel reconnects automatically after transport loss.
    pub auto_reconnect: bool,
    /// Maximum reconnect attempts (`0` means unlimited, default `5`).
    pub max_retries: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

impl Tunnel {
    /// Whether this record is a standalone tunnel rather than a per-session forward.
    #[must_use]
    pub const fn is_standalone(&self) -> bool {
        self.session_id.is_none()
    }

    /// Short specification string such as `L 8080 -> localhost:80`, `R 9000 -> localhost:3000`,
    /// or `D 1080 (SOCKS5)`.
    #[must_use]
    pub fn spec(&self) -> String {
        match self.direction {
            TunnelDirection::Local => format!(
                "L {}:{} -> {}:{}",
                self.listen_host,
                self.listen_port,
                self.target_host.as_deref().unwrap_or("localhost"),
                self.target_port.unwrap_or(0)
            ),
            TunnelDirection::Remote => format!(
                "R {} -> {}:{}",
                self.listen_port,
                self.target_host.as_deref().unwrap_or("localhost"),
                self.target_port.unwrap_or(0)
            ),
            TunnelDirection::Dynamic => {
                format!("D {}:{} (SOCKS5)", self.listen_host, self.listen_port)
            }
        }
    }
}

/// Values required to create a tunnel or per-session port forward.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTunnel {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Owning saved session, or `None` for a standalone tunnel.
    pub session_id: Option<String>,
    /// SSH host for standalone tunnels.
    pub host: Option<String>,
    /// SSH port for standalone tunnels.
    pub port: Option<i64>,
    /// Credential profile for standalone tunnels.
    pub credential_profile_id: Option<String>,
    /// Optional jump host for standalone tunnels.
    pub jump_host_id: Option<String>,
    /// Optional jump session for standalone tunnels.
    pub jump_session_id: Option<String>,
    /// Direction.
    pub direction: TunnelDirection,
    /// Bind address.
    pub listen_host: String,
    /// Listen / local port.
    pub listen_port: i64,
    /// Optional target host.
    pub target_host: Option<String>,
    /// Optional target port.
    pub target_port: Option<i64>,
    /// Enabled flag.
    pub enabled: bool,
    /// Auto-start flag for standalone tunnels.
    pub auto_start: bool,
    /// Auto-reconnect flag for standalone tunnels.
    pub auto_reconnect: bool,
    /// Maximum reconnect retries (`0` = unlimited).
    pub max_retries: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable tunnel fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TunnelPatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Set, clear, or retain the owning saved session.
    pub session_id: Patch<String>,
    /// Set, clear, or retain the standalone SSH host.
    pub host: Patch<String>,
    /// Set, clear, or retain the standalone SSH port.
    pub port: Patch<i64>,
    /// Set, clear, or retain the credential profile.
    pub credential_profile_id: Patch<String>,
    /// Set, clear, or retain the jump host.
    pub jump_host_id: Patch<String>,
    /// Set, clear, or retain the jump session.
    pub jump_session_id: Patch<String>,
    /// Replace or retain the direction.
    pub direction: RequiredPatch<TunnelDirection>,
    /// Replace or retain the bind address.
    pub listen_host: RequiredPatch<String>,
    /// Replace or retain the listen port.
    pub listen_port: RequiredPatch<i64>,
    /// Set, clear, or retain the target host.
    pub target_host: Patch<String>,
    /// Set, clear, or retain the target port.
    pub target_port: Patch<i64>,
    /// Replace or retain the enabled state.
    pub enabled: RequiredPatch<bool>,
    /// Replace or retain the auto-start flag.
    pub auto_start: RequiredPatch<bool>,
    /// Replace or retain the auto-reconnect flag.
    pub auto_reconnect: RequiredPatch<bool>,
    /// Replace or retain the maximum reconnect retries.
    pub max_retries: RequiredPatch<i64>,
}

/// Whether `address` is a loopback bind address (`127.0.0.0/8`, `::1`, or `localhost`).
///
/// Local and dynamic port forwards must bind only to loopback (`docs/11` M2-T9).
#[must_use]
pub fn is_loopback_bind(address: &str) -> bool {
    let trimmed = address.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.eq_ignore_ascii_case("localhost") {
        return true;
    }
    trimmed
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// The ranges the session and profile forms accept, which the backend and the
/// store's column checks enforce again.
pub mod limits {
    use std::ops::RangeInclusive;

    /// Maximum number of intermediate jump hops allowed in one chain (`docs/11` M2-T5).
    pub const MAX_JUMP_HOPS: usize = 8;
    /// Maximum reconnect retries for a standalone tunnel (`0` means unlimited).
    pub const TUNNEL_MAX_RETRIES: RangeInclusive<i64> = 0..=100;
    /// Scrollback lines of a session or profile.
    pub const SCROLLBACK: RangeInclusive<i64> = 100..=100_000;
    /// Terminal font size in points.
    pub const FONT_SIZE: RangeInclusive<i64> = 8..=32;
    /// SSH keepalive interval in seconds; `0` turns keepalive off.
    pub const KEEPALIVE_SECONDS: RangeInclusive<i64> = 0..=86_400;
    /// Seconds allowed to open a connection.
    pub const CONNECT_TIMEOUT_SECONDS: RangeInclusive<i64> = 1..=300;
    /// A TCP port.
    pub const PORT: RangeInclusive<i64> = 1..=65_535;
    /// Serial baud rate, 300 to 921 600 (`docs/11` M2-T7).
    pub const BAUD: RangeInclusive<i64> = 300..=921_600;
    /// Seconds between reconnection attempts (`docs/11` M2-T12).
    pub const RECONNECT_DELAY: RangeInclusive<i64> = 1..=60;
}

/// The name of the first field of a session or profile whose value is outside
/// its range, or none when all are inside.
#[must_use]
pub fn out_of_range_field(
    scrollback_lines: Option<i64>,
    font_size: Option<i64>,
    keepalive_seconds: Option<i64>,
    reconnect_delay: Option<i64>,
) -> Option<&'static str> {
    let outside = |value: Option<i64>, range: &std::ops::RangeInclusive<i64>| {
        value.is_some_and(|value| !range.contains(&value))
    };
    if outside(scrollback_lines, &limits::SCROLLBACK) {
        Some("scrollback")
    } else if outside(font_size, &limits::FONT_SIZE) {
        Some("font size")
    } else if outside(keepalive_seconds, &limits::KEEPALIVE_SECONDS) {
        Some("keepalive")
    } else if outside(reconnect_delay, &limits::RECONNECT_DELAY) {
        Some("reconnect delay")
    } else {
        None
    }
}

impl ProfileSettings {
    /// The name of the first field outside its range, or none.
    #[must_use]
    pub fn out_of_range_field(&self) -> Option<&'static str> {
        out_of_range_field(
            self.scrollback_lines,
            self.font_size,
            self.keepalive_seconds,
            self.reconnect_delay,
        )
        .or_else(|| {
            let timeout = self.connect_timeout_seconds;
            timeout
                .is_some_and(|value| !limits::CONNECT_TIMEOUT_SECONDS.contains(&value))
                .then_some("connection timeout")
        })
        .or_else(|| {
            self.default_port
                .is_some_and(|value| !limits::PORT.contains(&value))
                .then_some("default port")
        })
    }
}

/// The most output kept from one Broadcast Command target, in bytes
/// (`docs/11` M2-T12). The rest is dropped and the result says so.
pub const BULK_OUTPUT_LIMIT: usize = 1024 * 1024;

/// What Broadcast Command asks the backend to run (`docs/11` M2-T12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkRequest {
    /// The saved sessions to run it on, in the order they were chosen.
    pub sessions: Vec<String>,
    /// The command line. It is shown and exported, so it is not a secret.
    pub command: String,
    /// How long one target may take, connecting included.
    pub timeout: std::time::Duration,
}

/// How a Broadcast Command target ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BulkOutcome {
    /// The command ran and the device answered.
    Success,
    /// It could not run; the text says why, without any secret.
    Error(String),
    /// The target did not finish within the timeout.
    Timeout,
    /// The device refused the login.
    AuthFailed,
}

/// One target's finished run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkResult {
    /// The saved session.
    pub session_id: String,
    /// Its name.
    pub name: String,
    /// Its host.
    pub host: String,
    /// How it ended.
    pub outcome: BulkOutcome,
    /// What the command printed on stdout and stderr, up to
    /// [`BULK_OUTPUT_LIMIT`] bytes.
    pub output: String,
    /// Whether output past the limit was dropped.
    pub truncated: bool,
    /// How long the target took.
    pub elapsed: std::time::Duration,
}

/// One thing that happened while a Broadcast Command ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BulkEvent {
    /// A target that cannot take a command (Telnet, serial, console), left out.
    Excluded {
        /// The saved session.
        session_id: String,
        /// Its name.
        name: String,
        /// Why it was left out.
        reason: String,
    },
    /// A target Session Guard holds in Enforce mode; nothing was sent to it.
    Held {
        /// The saved session.
        session_id: String,
        /// Its name.
        name: String,
        /// Why Guard holds it.
        reason: String,
    },
    /// A target finished.
    Finished(BulkResult),
}

/// A global mapped key: a chord that types a command into the focused tab
/// (`docs/11` M2-T13). A secret command is never carried here: only whether
/// there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappedKey {
    /// Stable identifier.
    pub id: String,
    /// The key chord in the shortcut grammar, such as `ctrl-shift-1`.
    pub chord: String,
    /// What the key is for; may be empty.
    pub description: String,
    /// The command, or `None` when it is secret and held in the vault.
    pub command: Option<String>,
    /// A secret command whose vault record is gone (Wipe Vault): the key keeps
    /// its chord and description but has no command until one is typed again.
    pub cleared: bool,
}

impl MappedKey {
    /// Whether the command is secret.
    #[must_use]
    pub const fn is_secret(&self) -> bool {
        self.command.is_none()
    }
}

/// A paste preset: an ordered list of clean-up steps, picked for the paste
/// review and chosen automatically for some CLI flavours (`docs/11` M2-T13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastePreset {
    /// Stable identifier.
    pub id: String,
    /// The name the picker and the settings page show.
    pub name: String,
    /// The step ids, in the order they run.
    pub steps: Vec<String>,
    /// The CLI flavour ids this preset is picked for.
    pub auto_for: Vec<String>,
    /// Whether it ships with the app: such a preset cannot be deleted.
    pub built_in: bool,
}

impl PastePreset {
    /// The id of the Raw preset: no steps, and the one a paste starts on when
    /// no preset names the tab's flavour.
    pub const RAW_ID: &'static str = "raw";
}
