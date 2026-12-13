//! The sessions file: JSON "2.0" and CSV, and the old app's "1.0" JSON
//! (`docs/11` M2-T15).
//!
//! The file names things the way a person would: a credential profile, a jump
//! host, a jump session and a theme by name, a folder as a path `A/B`. It never
//! holds a secret: a profile is a name, and the vault is not read.
//!
//! This module only converts between the catalogue and text. Looking names up
//! and creating records is `data_files.rs`.

use nsn_core::{
    Folder, JumpHost, SavedSession, SessionProtocol, Tunnel, TunnelDirection,
    records::CredentialProfile,
};
use serde::{Deserialize, Serialize};

/// What `format` holds in every sessions file.
pub(crate) const FORMAT: &str = "netstacks-sessions";
/// The version this build writes.
pub(crate) const VERSION: &str = "2.0";
/// The CSV header: the old app's ten columns, then the protocol.
pub(crate) const CSV_HEADER: &str = "name,host,port,folder,profile,console_host,console_port,console_protocol,console_profile,console_legacy_ssh,protocol";

const fn yes() -> bool {
    true
}

/// A whole sessions file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct SessionsFile {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub folders: Vec<FileFolder>,
    #[serde(default)]
    pub sessions: Vec<FileSession>,
}

/// A folder: its name and its parent's name (the old file's shape), and its
/// full path, which tells apart two folders of one name.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct FileFolder {
    pub name: String,
    #[serde(default)]
    pub parent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A port forward of a session. The aliases read the old file's names.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct FileForward {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, alias = "forward_type")]
    pub direction: Option<String>,
    #[serde(default, alias = "bind_address")]
    pub listen_host: Option<String>,
    #[serde(alias = "local_port")]
    pub listen_port: i64,
    #[serde(default, alias = "remote_host")]
    pub target_host: Option<String>,
    #[serde(default, alias = "remote_port")]
    pub target_port: Option<i64>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

/// A saved session. The aliases read the old file's names.
#[allow(clippy::struct_excessive_bools)] // Each switch is a saved-session field.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct FileSession {
    pub name: String,
    #[serde(default, alias = "folder_name")]
    pub folder_path: Option<String>,
    /// `ssh`, `telnet`, `serial`, `local` or `console`; absent in the old file.
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<i64>,
    #[serde(default, alias = "profile_name")]
    pub profile: Option<String>,
    #[serde(default, alias = "jump_host_name")]
    pub jump_host: Option<String>,
    #[serde(default)]
    pub jump_session: Option<String>,
    #[serde(default)]
    pub jump_direct: bool,
    #[serde(default)]
    pub sftp_start_path: Option<String>,
    #[serde(default)]
    pub terminal_theme: Option<String>,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default, alias = "font_size_override")]
    pub font_size: Option<i64>,
    #[serde(default)]
    pub scrollback_lines: Option<i64>,
    #[serde(default)]
    pub local_echo: bool,
    #[serde(default = "yes")]
    pub auto_reconnect: bool,
    #[serde(default)]
    pub reconnect_delay: Option<i64>,
    #[serde(default)]
    pub console_host: Option<String>,
    #[serde(default)]
    pub console_port: Option<i64>,
    #[serde(default)]
    pub console_wake_delay_ms: Option<i64>,
    #[serde(default)]
    pub console_protocol: Option<String>,
    #[serde(default, alias = "console_profile_name")]
    pub console_profile: Option<String>,
    #[serde(default, alias = "console_legacy_ssh")]
    pub console_legacy_algorithms: bool,
    #[serde(default)]
    pub telnet_auto_login: bool,
    #[serde(default)]
    pub serial_device: Option<String>,
    #[serde(default)]
    pub serial_baud_rate: Option<i64>,
    #[serde(default)]
    pub serial_data_bits: Option<i64>,
    #[serde(default)]
    pub serial_parity: Option<String>,
    #[serde(default)]
    pub serial_stop_bits: Option<i64>,
    #[serde(default)]
    pub serial_flow_control: Option<String>,
    #[serde(default)]
    pub legacy_algorithms: bool,
    #[serde(default)]
    pub keepalive_seconds: Option<i64>,
    #[serde(default)]
    pub auto_commands: Option<serde_json::Value>,
    #[serde(default)]
    pub osc52_policy: Option<String>,
    #[serde(default)]
    pub log_to_file: bool,
    #[serde(default)]
    pub record: bool,
    #[serde(default)]
    pub agent_forwarding: bool,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default, alias = "port_forwards")]
    pub forwards: Vec<FileForward>,
    /// The old file's per-session mapped keys; read only to say they were left out.
    #[serde(default, skip_serializing)]
    pub mapped_keys: Vec<serde_json::Value>,
    /// The old file's per-session snippets; read only to say they were left out.
    #[serde(default, skip_serializing)]
    pub snippets: Vec<serde_json::Value>,
}

impl FileSession {
    /// A session with the values a new one starts from.
    pub(crate) fn new(name: String) -> Self {
        Self {
            name,
            auto_reconnect: true,
            ..Self::default()
        }
    }
}

/// Why a file is not read: said in the user's terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileError(pub String);

// ---- folder paths -------------------------------------------------------

/// A folder path from its names, each `\` and `/` escaped with a `\`.
pub(crate) fn join_path<S: AsRef<str>>(names: &[S]) -> String {
    names
        .iter()
        .map(|name| name.as_ref().replace('\\', "\\\\").replace('/', "\\/"))
        .collect::<Vec<_>>()
        .join("/")
}

/// The names in a folder path; blank names are dropped.
pub(crate) fn split_path(path: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut current = String::new();
    let mut characters = path.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => match characters.next() {
                Some(next @ ('\\' | '/')) => current.push(next),
                Some(other) => {
                    current.push('\\');
                    current.push(other);
                }
                None => current.push('\\'),
            },
            '/' => names.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    names.push(current);
    names
        .into_iter()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .collect()
}

// ---- export -------------------------------------------------------------

/// Everything an export reads from the store.
pub(crate) struct Catalogue {
    pub sessions: Vec<SavedSession>,
    pub folders: Vec<Folder>,
    pub profiles: Vec<CredentialProfile>,
    pub jump_hosts: Vec<JumpHost>,
    pub tunnels: Vec<Tunnel>,
}

/// What to export.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Scope<'a> {
    All,
    Session(&'a str),
    Folder(&'a str),
}

impl Catalogue {
    /// The folder names from the root down to `id`, or none when it is not here.
    fn names_to(&self, id: &str) -> Vec<&Folder> {
        let mut chain = Vec::new();
        let mut next = Some(id);
        while let Some(current) = next {
            let Some(folder) = self.folders.iter().find(|folder| folder.id == current) else {
                break;
            };
            if chain.len() > self.folders.len() {
                break;
            }
            chain.push(folder);
            next = folder.parent_id.as_deref();
        }
        chain.reverse();
        chain
    }

    /// The path of folder `id`, leaving off the folders above `strip_to`'s parent.
    fn path_of(&self, id: &str, strip_to: Option<&str>) -> String {
        let mut chain = self.names_to(id);
        if let Some(top) = strip_to {
            let depth = self.names_to(top).len().saturating_sub(1);
            chain.drain(..depth.min(chain.len()));
        }
        let names: Vec<&str> = chain.iter().map(|folder| folder.name.as_str()).collect();
        join_path(&names)
    }

    /// Whether `id` is `top` or lies inside it.
    fn within(&self, id: &str, top: &str) -> bool {
        self.names_to(id).iter().any(|folder| folder.id == top)
    }

    /// The file for `scope`, or none when what it names is not in the catalogue.
    pub(crate) fn export(&self, scope: Scope<'_>, exported_at: String) -> Option<SessionsFile> {
        let (mut folders, mut sessions): (Vec<&Folder>, Vec<&SavedSession>) = match scope {
            Scope::All => (
                self.folders.iter().collect(),
                self.sessions.iter().collect(),
            ),
            Scope::Session(id) => {
                let session = self.sessions.iter().find(|session| session.id == id)?;
                let folders = session
                    .folder_id
                    .as_deref()
                    .map_or_else(Vec::new, |folder| self.names_to(folder));
                (folders, vec![session])
            }
            Scope::Folder(id) => {
                self.folders.iter().find(|folder| folder.id == id)?;
                (
                    self.folders
                        .iter()
                        .filter(|folder| self.within(&folder.id, id))
                        .collect(),
                    self.sessions
                        .iter()
                        .filter(|session| {
                            session
                                .folder_id
                                .as_deref()
                                .is_some_and(|folder| self.within(folder, id))
                        })
                        .collect(),
                )
            }
        };
        // The sidebar's order, not the store's: folders by where they sit,
        // sessions by folder and position.
        let sidebar_key = |folder: Option<&str>| -> Vec<i64> {
            folder.map_or_else(Vec::new, |id| {
                self.names_to(id)
                    .iter()
                    .map(|folder| folder.position)
                    .collect()
            })
        };
        folders.sort_by_cached_key(|folder| (sidebar_key(Some(&folder.id)), folder.name.clone()));
        sessions.sort_by_cached_key(|session| {
            (
                sidebar_key(session.folder_id.as_deref()),
                session.position,
                session.name.clone(),
            )
        });
        let strip_to = match scope {
            Scope::Folder(id) => Some(id),
            _ => None,
        };
        Some(SessionsFile {
            version: VERSION.to_owned(),
            format: FORMAT.to_owned(),
            exported_at,
            folders: folders
                .iter()
                .map(|folder| {
                    let parent = folder.parent_id.as_deref().filter(|parent| {
                        strip_to != Some(folder.id.as_str())
                            && folders.iter().any(|known| known.id == *parent)
                    });
                    FileFolder {
                        name: folder.name.clone(),
                        parent_name: parent
                            .and_then(|parent| self.folders.iter().find(|f| f.id == parent))
                            .map(|parent| parent.name.clone()),
                        path: Some(self.path_of(&folder.id, strip_to)),
                    }
                })
                .collect(),
            sessions: sessions
                .into_iter()
                .map(|session| self.file_session(session, strip_to))
                .collect(),
        })
    }

    fn file_session(&self, session: &SavedSession, strip_to: Option<&str>) -> FileSession {
        let profile_name = |id: &Option<String>| {
            id.as_deref().and_then(|id| {
                self.profiles
                    .iter()
                    .find(|profile| profile.id == id)
                    .map(|profile| profile.name.clone())
            })
        };
        FileSession {
            name: session.name.clone(),
            folder_path: session
                .folder_id
                .as_deref()
                .map(|folder| self.path_of(folder, strip_to)),
            protocol: Some(session.protocol.as_str().to_owned()),
            host: session.host.clone(),
            port: session.port,
            profile: profile_name(&session.credential_profile_id),
            jump_host: session.jump_host_id.as_deref().and_then(|id| {
                self.jump_hosts
                    .iter()
                    .find(|host| host.id == id)
                    .map(|host| host.name.clone())
            }),
            jump_session: session.jump_session_id.as_deref().and_then(|id| {
                self.sessions
                    .iter()
                    .find(|other| other.id == id)
                    .map(|other| other.name.clone())
            }),
            jump_direct: session.jump_direct,
            sftp_start_path: session.sftp_start_path.clone(),
            terminal_theme: session.terminal_theme_id.clone(),
            font_family: session.font_family.clone(),
            font_size: session.font_size,
            scrollback_lines: session.scrollback_lines,
            local_echo: session.local_echo,
            auto_reconnect: session.auto_reconnect,
            reconnect_delay: session.reconnect_delay,
            console_host: session.console_host.clone(),
            console_port: session.console_port,
            console_wake_delay_ms: session.console_wake_delay_ms,
            console_protocol: session
                .console_protocol
                .map(|protocol| protocol.as_str().to_owned()),
            console_profile: profile_name(&session.console_profile_id),
            console_legacy_algorithms: session.console_legacy_algorithms,
            telnet_auto_login: session.telnet_auto_login,
            serial_device: session.serial_device.clone(),
            serial_baud_rate: session.serial_baud_rate,
            serial_data_bits: session.serial_data_bits,
            serial_parity: session.serial_parity.map(|value| value.as_str().to_owned()),
            serial_stop_bits: session.serial_stop_bits,
            serial_flow_control: session
                .serial_flow_control
                .map(|value| value.as_str().to_owned()),
            legacy_algorithms: session.legacy_algorithms,
            keepalive_seconds: session.keepalive_seconds,
            auto_commands: session
                .auto_commands
                .as_deref()
                .and_then(|text| serde_json::from_str(text).ok()),
            osc52_policy: Some(session.osc52_policy.as_str().to_owned()),
            log_to_file: session.log_to_file,
            record: session.record,
            agent_forwarding: session.agent_forwarding,
            favorite: session.favorite,
            forwards: self
                .tunnels
                .iter()
                .filter(|tunnel| tunnel.session_id.as_deref() == Some(session.id.as_str()))
                .map(|tunnel| FileForward {
                    name: Some(tunnel.name.clone()),
                    direction: Some(tunnel.direction.as_str().to_owned()),
                    listen_host: Some(tunnel.listen_host.clone()),
                    listen_port: tunnel.listen_port,
                    target_host: tunnel.target_host.clone(),
                    target_port: tunnel.target_port,
                    enabled: tunnel.enabled,
                })
                .collect(),
            mapped_keys: Vec::new(),
            snippets: Vec::new(),
        }
    }
}

/// The JSON text of `file`.
pub(crate) fn to_json(file: &SessionsFile) -> String {
    // Plain data with string keys always serializes.
    serde_json::to_string_pretty(file).unwrap_or_default()
}

/// A CSV field, quoted when it holds a comma, a quote or a line break.
fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

/// The CSV text of `file`: the header, then a row per session.
pub(crate) fn to_csv(file: &SessionsFile) -> String {
    let number = |value: Option<i64>| value.map_or_else(String::new, |value| value.to_string());
    let mut text = String::from(CSV_HEADER);
    for session in &file.sessions {
        let cells = [
            csv_field(&session.name),
            csv_field(session.host.as_deref().unwrap_or_default()),
            number(session.port),
            csv_field(session.folder_path.as_deref().unwrap_or_default()),
            csv_field(session.profile.as_deref().unwrap_or_default()),
            csv_field(session.console_host.as_deref().unwrap_or_default()),
            number(session.console_port),
            csv_field(session.console_protocol.as_deref().unwrap_or_default()),
            csv_field(session.console_profile.as_deref().unwrap_or_default()),
            if session.console_legacy_algorithms {
                "true".to_owned()
            } else {
                String::new()
            },
            csv_field(session.protocol.as_deref().unwrap_or("ssh")),
        ];
        text.push('\n');
        text.push_str(&cells.join(","));
    }
    text.push('\n');
    text
}

/// The example CSV the Download Example CSV Template command writes.
pub(crate) fn example_csv() -> String {
    [
        CSV_HEADER,
        "router-1,192.168.1.1,22,Lab,default,oob-lab.example.net,3001,ssh,opengear-admin,,ssh",
        "switch-1,192.168.1.2,22,Lab/Access,default,oob-lab.example.net,3002,ssh,opengear-admin,true,ssh",
        "firewall-1,10.0.0.1,23,,,10.0.0.250,2003,telnet,,,telnet",
        "server-1,10.0.0.20,22,,default,,,,,,ssh",
    ]
    .join("\n")
        + "\n"
}

// ---- import -------------------------------------------------------------

/// Read `text` as a sessions file: JSON when it starts with `{`, else CSV.
/// The warnings are about rows or fields that were read in a changed way.
pub(crate) fn parse(text: &str) -> Result<(SessionsFile, Vec<String>), FileError> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('{') {
        parse_json(text).map(|file| (file, Vec::new()))
    } else {
        parse_csv(text)
    }
}

fn parse_json(text: &str) -> Result<SessionsFile, FileError> {
    let file: SessionsFile = serde_json::from_str(text)
        .map_err(|_| FileError("it is not a readable sessions file".to_owned()))?;
    if file.format != FORMAT {
        return Err(FileError("it is not a NetStacks sessions file".to_owned()));
    }
    let major = file
        .version
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok())
        .ok_or_else(|| FileError("its version is missing".to_owned()))?;
    if major > 2 {
        return Err(FileError(format!(
            "it is version {}, which this version of NetStacks does not read",
            file.version
        )));
    }
    Ok(file)
}

/// The cells of every record in CSV `text`, with the line each starts on.
/// Quotes may hold commas, doubled quotes and line breaks.
fn csv_records(text: &str) -> Vec<(usize, Vec<String>)> {
    let mut records = Vec::new();
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let (mut line, mut started_on) = (1_usize, 1_usize);
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '"' if quoted => {
                if characters.peek() == Some(&'"') {
                    characters.next();
                    cell.push('"');
                } else {
                    quoted = false;
                }
            }
            '"' if cell.is_empty() => quoted = true,
            ',' if !quoted => cells.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                cells.push(std::mem::take(&mut cell));
                records.push((started_on, std::mem::take(&mut cells)));
                started_on = line + 1;
                line += 1;
            }
            other => {
                if other == '\n' {
                    line += 1;
                }
                cell.push(other);
            }
        }
    }
    if !cell.is_empty() || !cells.is_empty() {
        cells.push(cell);
        records.push((started_on, cells));
    }
    records
        .into_iter()
        .filter(|(_, cells)| cells.iter().any(|cell| !cell.trim().is_empty()))
        .collect()
}

fn parse_csv(text: &str) -> Result<(SessionsFile, Vec<String>), FileError> {
    let mut records = csv_records(text).into_iter();
    let Some((_, header)) = records.next() else {
        return Err(FileError("it is empty".to_owned()));
    };
    let header: Vec<String> = header
        .iter()
        .map(|name| name.trim().to_lowercase())
        .collect();
    let column = |name: &str| header.iter().position(|found| found == name);
    let (Some(name_column), Some(host_column)) = (column("name"), column("host")) else {
        return Err(FileError(
            "the CSV needs a header row with \"name\" and \"host\" columns".to_owned(),
        ));
    };
    let mut warnings = Vec::new();
    let mut sessions = Vec::new();
    for (line, cells) in records {
        let cell = |index: Option<usize>| {
            index
                .and_then(|index| cells.get(index))
                .map_or("", |value| value.trim())
        };
        let (name, host) = (cell(Some(name_column)), cell(Some(host_column)));
        let protocol = cell(column("protocol")).to_lowercase();
        let hostless = matches!(protocol.as_str(), "local" | "serial");
        if name.is_empty() || (host.is_empty() && !hostless) {
            warnings.push(format!("Row {line}: skipped, it has no name or no host"));
            continue;
        }
        let mut session = FileSession::new(name.to_owned());
        session.host = (!host.is_empty()).then(|| host.to_owned());
        session.protocol = (!protocol.is_empty()).then_some(protocol);
        let port = cell(column("port"));
        if !port.is_empty() {
            match port.parse::<i64>() {
                Ok(port) => session.port = Some(port),
                Err(_) => warnings.push(format!("Row {line}: the port \"{port}\" is not a number")),
            }
        }
        let some = |value: &str| (!value.is_empty()).then(|| value.to_owned());
        session.folder_path = some(cell(column("folder")));
        session.profile = some(cell(column("profile")));
        session.console_host = some(cell(column("console_host")));
        let console_port = cell(column("console_port"));
        if !console_port.is_empty() {
            match console_port.parse::<i64>() {
                Ok(port) => session.console_port = Some(port),
                Err(_) => warnings.push(format!(
                    "Row {line}: the console port \"{console_port}\" is not a number"
                )),
            }
        }
        session.console_protocol = some(&cell(column("console_protocol")).to_lowercase());
        session.console_profile = some(cell(column("console_profile")));
        session.console_legacy_algorithms = matches!(
            cell(column("console_legacy_ssh")).to_lowercase().as_str(),
            "true" | "1" | "yes"
        );
        sessions.push(session);
    }
    let file = SessionsFile {
        version: VERSION.to_owned(),
        format: FORMAT.to_owned(),
        exported_at: String::new(),
        folders: Vec::new(),
        sessions,
    };
    Ok((file, warnings))
}

/// Where each folder of `file` goes, as a path of names, for every folder the
/// file lists: by its `path` when it has one, else by following `parent_name`.
pub(crate) fn folder_paths(file: &SessionsFile) -> Vec<Vec<String>> {
    file.folders
        .iter()
        .map(|folder| {
            if let Some(path) = &folder.path {
                return split_path(path);
            }
            let mut names = vec![folder.name.clone()];
            let mut parent = folder.parent_name.clone();
            while let Some(name) = parent.take() {
                if names.len() > file.folders.len() {
                    break;
                }
                parent = file
                    .folders
                    .iter()
                    .find(|other| other.name == name)
                    .and_then(|other| other.parent_name.clone());
                names.push(name);
            }
            names.reverse();
            names
        })
        .collect()
}

/// The protocol a file's text names, `ssh` when absent.
pub(crate) fn protocol_of(text: Option<&str>) -> Option<SessionProtocol> {
    text.map_or(Some(SessionProtocol::Ssh), |text| {
        SessionProtocol::from_persisted(&text.to_lowercase())
    })
}

/// The direction a file's text names, local when absent.
pub(crate) fn direction_of(text: Option<&str>) -> Option<TunnelDirection> {
    text.map_or(Some(TunnelDirection::Local), |text| {
        TunnelDirection::from_persisted(&text.to_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_round_trip_names_with_slashes_and_backslashes() {
        let names = ["Lab", "a/b", "c\\d", "end\\"];
        let path = join_path(&names);
        assert_eq!(path, "Lab/a\\/b/c\\\\d/end\\\\");
        assert_eq!(split_path(&path), names);
        assert_eq!(split_path("A/B"), ["A", "B"]);
        assert_eq!(split_path(" / A // B /"), ["A", "B"]);
        assert_eq!(split_path(""), Vec::<String>::new());
    }

    #[test]
    fn csv_records_keep_quoted_commas_quotes_and_line_breaks() {
        let records = csv_records("a,b\r\n\"x, y\",\"say \"\"hi\"\"\"\n\"two\nlines\",z\n\n");
        assert_eq!(
            records,
            vec![
                (1, vec!["a".to_owned(), "b".to_owned()]),
                (2, vec!["x, y".to_owned(), "say \"hi\"".to_owned()]),
                (3, vec!["two\nlines".to_owned(), "z".to_owned()]),
            ]
        );
    }

    #[test]
    fn the_csv_reads_any_column_order_and_reports_rows_it_skips() {
        let (file, warnings) = parse(
            "Host,NAME,folder,port,protocol\n10.0.0.1,r1,A/B,2222,telnet\n,nameless,,,\nh,,,,\nh2,r2,,x,\n",
        )
        .unwrap();
        assert_eq!(file.sessions.len(), 2);
        assert_eq!(file.sessions[0].name, "r1");
        assert_eq!(file.sessions[0].port, Some(2222));
        assert_eq!(file.sessions[0].folder_path.as_deref(), Some("A/B"));
        assert_eq!(file.sessions[0].protocol.as_deref(), Some("telnet"));
        assert_eq!(
            warnings,
            [
                "Row 3: skipped, it has no name or no host",
                "Row 4: skipped, it has no name or no host",
                "Row 5: the port \"x\" is not a number",
            ]
        );
        assert!(parse("name,port\nr,22\n").is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn a_column_from_the_old_app_that_this_one_dropped_is_ignored() {
        let (file, warnings) = parse("name,host,cli_flavour\nr1,10.0.0.1,cisco-ios\n").unwrap();
        assert_eq!(file.sessions.len(), 1);
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(file.sessions[0].name, "r1");
        assert!(!to_csv(&file).contains("cli_flavour"));
        assert!(!example_csv().contains("flavour"));
    }

    #[test]
    fn a_file_of_another_format_or_a_newer_version_is_refused() {
        assert!(parse("{\"format\":\"other\",\"version\":\"2.0\"}").is_err());
        let newer = parse("{\"format\":\"netstacks-sessions\",\"version\":\"3.1\"}").unwrap_err();
        assert!(newer.0.contains("3.1"));
        assert!(parse("{ not json").is_err());
        assert!(parse("{\"format\":\"netstacks-sessions\",\"version\":\"1.0\"}").is_ok());
    }

    #[test]
    fn the_template_parses_with_no_warnings() {
        let (file, warnings) = parse(&example_csv()).unwrap();
        assert_eq!(file.sessions.len(), 4);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(file.sessions[1].folder_path.as_deref(), Some("Lab/Access"));
        assert!(file.sessions[1].console_legacy_algorithms);
    }
}
