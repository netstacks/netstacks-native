//! Session files, backup, seed and database import for the local backend
//! (`docs/11` M2-T15).
//!
//! The file formats are in `session_files.rs`. Here names turn into records,
//! through the catalogue and tunnel services so an imported session passes the
//! checks a typed one does. The database work is `nsn_store::transfer`.

use std::collections::HashMap;
use std::path::PathBuf;

use async_trait::async_trait;
use nsn_backend::{
    DataFiles, ExportScope, ImportReport, ImportRow, SessionCatalog, SessionCatalogSnapshot,
    SessionFileFormat, TunnelService,
};
use nsn_core::{
    BackendError, JumpHost, NewFolder, NewSavedSession, Osc52Policy, Patch, RequiredPatch,
    SavedSessionPatch, SerialFlowControl, SerialParity, SessionProtocol, Tunnel, TunnelDirection,
    limits, records::CredentialProfile,
};
use nsn_store::StoreError;
use nsn_term::TerminalTheme;
use nsn_vault::SharedStore;

use crate::catalog::LocalCatalog;
use crate::db::{Db, now};
use crate::import_rows;
use crate::session_files::{
    self, Catalogue, FileForward, FileSession, Scope, SessionsFile, folder_paths, protocol_of,
};
use crate::tunnels::LocalTunnels;

/// The largest sessions file read, in bytes.
const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Session files and the database's transfers over the shared store.
#[derive(Clone)]
pub(crate) struct LocalDataFiles {
    db: Db,
    catalog: LocalCatalog,
    tunnels: LocalTunnels,
    location: Option<PathBuf>,
}

impl LocalDataFiles {
    pub(crate) fn new(
        db: Db,
        store: &SharedStore,
        catalog: LocalCatalog,
        tunnels: LocalTunnels,
    ) -> Self {
        let location = store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .path()
            .map(std::path::Path::to_path_buf);
        Self {
            db,
            catalog,
            tunnels,
            location,
        }
    }
}

impl LocalDataFiles {
    /// An import run into `into_folder` (the root when none) over what exists now.
    async fn importer(&self, into_folder: Option<String>) -> Result<Importer<'_>, BackendError> {
        let snapshot = self.catalog.list().await?;
        if let Some(folder) = &into_folder
            && !snapshot.folders.iter().any(|known| &known.id == folder)
        {
            return Err(BackendError::NotFound {
                resource: "the folder to import into".to_owned(),
            });
        }
        let profiles = self
            .db
            .run("reading the credential profiles", |store| {
                store.credential_profiles().list()
            })
            .await?;
        Ok(Importer::new(self, snapshot, profiles, into_folder))
    }
}

fn invalid(field: impl Into<String>) -> BackendError {
    BackendError::InvalidInput {
        field: field.into(),
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` for a Unix time.
fn timestamp(seconds: i64) -> String {
    let at = time::OffsetDateTime::from_unix_timestamp(seconds)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

/// How a database file was refused, in the user's words.
fn refusal(error: StoreError) -> Result<BackendError, StoreError> {
    match error {
        StoreError::FutureSchema { found, supported } => Ok(invalid(format!(
            "database file (it is schema version {found}, and this version reads up to {supported})"
        ))),
        StoreError::Invalid { what } => Ok(invalid(format!("database file ({what})"))),
        other => Err(other),
    }
}

#[async_trait]
impl DataFiles for LocalDataFiles {
    async fn export_sessions(
        &self,
        scope: ExportScope,
        format: SessionFileFormat,
    ) -> Result<String, BackendError> {
        let catalogue = self
            .db
            .run("reading the sessions to export", |store| {
                Ok(Catalogue {
                    sessions: store.saved_sessions().list()?,
                    folders: store.folders().list()?,
                    profiles: store.credential_profiles().list()?,
                    jump_hosts: store.jump_hosts().list()?,
                    tunnels: store.tunnels().list()?,
                })
            })
            .await?;
        let scope = match &scope {
            ExportScope::All => Scope::All,
            ExportScope::Session(id) => Scope::Session(id),
            ExportScope::Folder(id) => Scope::Folder(id),
        };
        let file =
            catalogue
                .export(scope, timestamp(now()))
                .ok_or_else(|| BackendError::NotFound {
                    resource: "the sessions to export".to_owned(),
                })?;
        Ok(match format {
            SessionFileFormat::Json => session_files::to_json(&file),
            SessionFileFormat::Csv => session_files::to_csv(&file),
        })
    }

    fn csv_template(&self) -> String {
        session_files::example_csv()
    }

    async fn import_sessions(
        &self,
        text: String,
        into_folder: Option<String>,
    ) -> Result<ImportReport, BackendError> {
        if text.len() > MAX_FILE_BYTES {
            return Err(invalid("sessions file (it is over 16 MB)"));
        }
        let (file, warnings) = session_files::parse(&text)
            .map_err(|error| invalid(format!("sessions file ({})", error.0)))?;
        let mut importer = self.importer(into_folder).await?;
        importer.report.warnings = warnings;
        importer.run(file).await
    }

    async fn import_rows(
        &self,
        rows: Vec<ImportRow>,
        into_folder: Option<String>,
        profile: Option<String>,
    ) -> Result<ImportReport, BackendError> {
        let mut importer = self.importer(into_folder).await?;
        let profile_name = match profile {
            Some(id) => Some(
                importer
                    .profiles
                    .iter()
                    .find(|known| known.id == id)
                    .map(|known| known.name.clone())
                    .ok_or_else(|| BackendError::NotFound {
                        resource: "the credential profile".to_owned(),
                    })?,
            ),
            None => None,
        };
        importer.report.warnings = rows
            .iter()
            .flat_map(|row| {
                row.warnings
                    .iter()
                    .map(move |warning| format!("Session '{}': {warning}", row.name))
            })
            .collect();
        importer
            .run(import_rows::file_for(&rows, profile_name.as_deref()))
            .await
    }

    fn database_location(&self) -> Option<PathBuf> {
        self.location.clone()
    }

    async fn export_backup(&self, dest: PathBuf) -> Result<(), BackendError> {
        self.db
            .run("exporting the backup", move |store| store.backup_to(&dest))
            .await
    }

    async fn export_seed(&self, dest: PathBuf) -> Result<(), BackendError> {
        self.db
            .run("exporting the seed", move |store| store.seed_to(&dest))
            .await
    }

    async fn stage_database(&self, source: PathBuf) -> Result<(), BackendError> {
        self.db
            .run("staging the database", move |store| {
                let Some(live) = store.path() else {
                    return Ok(Err(BackendError::Unavailable {
                        service: "the database file".to_owned(),
                    }));
                };
                match nsn_store::stage_import(live, &source) {
                    Ok(()) => Ok(Ok(())),
                    Err(error) => refusal(error).map(Err),
                }
            })
            .await?
    }

    async fn stage_factory_reset(&self) -> Result<(), BackendError> {
        self.db
            .run("staging the factory reset", |store| {
                let Some(live) = store.path() else {
                    return Ok(Err(BackendError::Unavailable {
                        service: "the database file".to_owned(),
                    }));
                };
                nsn_store::stage_empty(live).map(|()| Ok(()))
            })
            .await?
    }
}

/// A session waiting for the sessions it names to exist.
struct Pending {
    id: String,
    label: String,
    jump_session: Option<String>,
    favorite: bool,
}

/// One import run: where things go, and what it did.
struct Importer<'a> {
    service: &'a LocalDataFiles,
    base: Option<String>,
    profiles: Vec<CredentialProfile>,
    jump_hosts: Vec<JumpHost>,
    /// Folder ids by parent and name.
    folders: HashMap<(Option<String>, String), String>,
    next_folder_position: HashMap<Option<String>, i64>,
    next_session_position: HashMap<Option<String>, i64>,
    /// Saved sessions by name, the ones of the catalogue and the ones created.
    session_ids: Vec<(String, String)>,
    pending: Vec<Pending>,
    /// The path of each folder of an old file, by its name.
    old_paths: HashMap<String, Vec<String>>,
    report: ImportReport,
}

impl<'a> Importer<'a> {
    fn new(
        service: &'a LocalDataFiles,
        snapshot: SessionCatalogSnapshot,
        profiles: Vec<CredentialProfile>,
        base: Option<String>,
    ) -> Self {
        let mut folders = HashMap::new();
        let mut next_folder_position: HashMap<Option<String>, i64> = HashMap::new();
        for folder in &snapshot.folders {
            folders.insert(
                (folder.parent_id.clone(), folder.name.clone()),
                folder.id.clone(),
            );
            let next = next_folder_position
                .entry(folder.parent_id.clone())
                .or_default();
            *next = (*next).max(folder.position.saturating_add(1));
        }
        let mut next_session_position: HashMap<Option<String>, i64> = HashMap::new();
        for session in &snapshot.sessions {
            let next = next_session_position
                .entry(session.folder_id.clone())
                .or_default();
            *next = (*next).max(session.position.saturating_add(1));
        }
        Self {
            service,
            base,
            profiles,
            jump_hosts: snapshot.jump_hosts,
            folders,
            next_folder_position,
            next_session_position,
            session_ids: snapshot
                .sessions
                .into_iter()
                .map(|session| (session.name, session.id))
                .collect(),
            pending: Vec::new(),
            old_paths: HashMap::new(),
            report: ImportReport::default(),
        }
    }

    async fn run(mut self, file: SessionsFile) -> Result<ImportReport, BackendError> {
        let paths = folder_paths(&file);
        // The old file names a session's folder by its bare name; the folder
        // list says where that folder sits.
        for (folder, path) in file.folders.iter().zip(&paths) {
            if folder.path.is_none() {
                self.old_paths
                    .entry(folder.name.clone())
                    .or_insert_with(|| path.clone());
            }
        }
        for path in &paths {
            self.ensure_folder(path).await?;
        }
        let left_out: usize = file
            .sessions
            .iter()
            .map(|session| session.mapped_keys.len() + session.snippets.len())
            .sum();
        for session in file.sessions {
            self.import_session(session).await?;
        }
        self.settle_pending().await?;
        if left_out > 0 {
            self.report.warnings.push(format!(
                "{left_out} mapped keys and snippets in the file were not imported: they are not part of a session here"
            ));
        }
        Ok(self.report)
    }

    /// The folder at `names` under the import's folder, creating what is missing.
    async fn ensure_folder(&mut self, names: &[String]) -> Result<Option<String>, BackendError> {
        let mut parent = self.base.clone();
        for name in names {
            let key = (parent.clone(), name.clone());
            if let Some(existing) = self.folders.get(&key) {
                parent = Some(existing.clone());
                continue;
            }
            let position = self.next_folder_position.entry(parent.clone()).or_default();
            let stamp = now();
            let created = self
                .service
                .catalog
                .create_folder(NewFolder {
                    id: new_id()?,
                    name: name.clone(),
                    parent_id: parent.clone(),
                    position: *position,
                    created_at: stamp,
                    updated_at: stamp,
                })
                .await?;
            *position += 1;
            self.report.folders_created += 1;
            self.folders.insert(key, created.id.clone());
            parent = Some(created.id);
        }
        Ok(parent)
    }

    async fn import_session(&mut self, session: FileSession) -> Result<(), BackendError> {
        let label = format!("Session '{}'", session.name);
        let folder = match session.folder_path.as_deref() {
            Some(path) => {
                let mut names = session_files::split_path(path);
                if let [only] = names.as_slice()
                    && let Some(placed) = self.old_paths.get(only)
                {
                    names.clone_from(placed);
                }
                self.ensure_folder(&names).await?
            }
            None => self.base.clone(),
        };
        let mut warnings = Vec::new();
        let id = new_id()?;
        let position = *self
            .next_session_position
            .entry(folder.clone())
            .or_default();
        let new = match self.build(
            &session,
            id.clone(),
            folder.clone(),
            position,
            &mut warnings,
        ) {
            Ok(new) => new,
            Err(reason) => {
                self.report
                    .warnings
                    .push(format!("{label}: skipped, {reason}"));
                self.report.warnings.append(&mut warnings);
                return Ok(());
            }
        };
        self.report.warnings.extend(
            warnings
                .into_iter()
                .map(|warning| format!("{label}: {warning}")),
        );
        match self.service.catalog.create_session(new).await {
            Ok(_) => {}
            Err(BackendError::InvalidInput { field }) => {
                self.report
                    .warnings
                    .push(format!("{label}: skipped, the {field} is not valid"));
                return Ok(());
            }
            Err(error) => return Err(error),
        }
        self.report.sessions_created += 1;
        *self.next_session_position.entry(folder).or_default() += 1;
        self.session_ids.push((session.name.clone(), id.clone()));
        self.import_forwards(&label, &id, &session.forwards).await;
        if session.jump_session.is_some() || session.favorite {
            self.pending.push(Pending {
                id,
                label,
                jump_session: session.jump_session,
                favorite: session.favorite,
            });
        }
        Ok(())
    }

    /// Save the forwards of a created session; those that are not valid are
    /// reported and left out.
    async fn import_forwards(&mut self, label: &str, session_id: &str, forwards: &[FileForward]) {
        let mut tunnels = Vec::new();
        for forward in forwards {
            match forward_tunnel(forward) {
                Ok(tunnel) => tunnels.push(tunnel),
                Err(reason) => self
                    .report
                    .warnings
                    .push(format!("{label}: a port forward was left out, {reason}")),
            }
        }
        if tunnels.is_empty() {
            return;
        }
        if self
            .service
            .tunnels
            .replace_session_forwards(session_id, tunnels)
            .await
            .is_err()
        {
            self.report.warnings.push(format!(
                "{label}: its port forwards were left out, one of them is not valid"
            ));
        }
    }

    /// Give the sessions that name a jump session or a star what they asked
    /// for, now that every session of the file exists.
    async fn settle_pending(&mut self) -> Result<(), BackendError> {
        for pending in std::mem::take(&mut self.pending) {
            let mut patch = SavedSessionPatch::default();
            if pending.favorite {
                patch.favorite = RequiredPatch::Set(true);
            }
            if let Some(name) = &pending.jump_session {
                match self
                    .session_ids
                    .iter()
                    .rev()
                    .find(|(known, id)| known == name && *id != pending.id)
                {
                    Some((_, jump)) => patch.jump_session_id = Patch::Set(jump.clone()),
                    None => self.report.warnings.push(format!(
                        "{}: the jump session '{name}' was not found, so none is set",
                        pending.label
                    )),
                }
            }
            match self
                .service
                .catalog
                .update_session(&pending.id, patch, now())
                .await
            {
                Ok(_) => {}
                Err(BackendError::InvalidInput { .. } | BackendError::InUse { .. }) => {
                    self.report.warnings.push(format!(
                        "{}: its jump session '{}' cannot be used, so none is set",
                        pending.label,
                        pending.jump_session.as_deref().unwrap_or_default()
                    ));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// The record for `session`, or why it cannot be one. Values that are
    /// changed are said in `warnings`.
    fn build(
        &self,
        session: &FileSession,
        id: String,
        folder_id: Option<String>,
        position: i64,
        warnings: &mut Vec<String>,
    ) -> Result<NewSavedSession, String> {
        let name = session.name.trim();
        if name.is_empty() {
            return Err("it has no name".to_owned());
        }
        let Endpoint {
            protocol,
            host,
            port,
        } = Endpoint::of(session, warnings)?;
        let credential_profile_id = self.profile_named(
            session.profile.as_deref(),
            "profile",
            "none is set",
            warnings,
        );
        let jump_host_id = session
            .jump_host
            .as_deref()
            .and_then(|wanted| {
                let found = self.jump_hosts.iter().find(|host| host.name == wanted);
                if found.is_none() {
                    warnings.push(format!(
                        "the jump host '{wanted}' was not found, so none is set"
                    ));
                }
                found.map(|host| host.id.clone())
            })
            .filter(|_| protocol == SessionProtocol::Ssh);
        let terminal_theme_id = session.terminal_theme.as_deref().and_then(|wanted| {
            let known = TerminalTheme::builtin(wanted).is_some();
            if !known {
                warnings.push(format!("the theme '{wanted}' is not known, so none is set"));
            }
            known.then(|| wanted.to_owned())
        });
        let console = self.console(session, warnings);
        let serial = (protocol == SessionProtocol::Serial).then(|| SerialSettings::of(session));
        let ranges = Ranges::of(session, warnings);
        let stamp = now();
        Ok(NewSavedSession {
            id,
            name: name.to_owned(),
            folder_id,
            position,
            protocol,
            host,
            port,
            credential_profile_id,
            credential_override_id: None,
            jump_host_id,
            jump_session_id: None,
            jump_direct: session.jump_direct && protocol == SessionProtocol::Ssh,
            cli_flavour: non_blank(session.cli_flavour.as_deref()),
            sftp_start_path: non_blank(session.sftp_start_path.as_deref()),
            terminal_theme_id,
            font_family: non_blank(session.font_family.as_deref()),
            font_size: ranges.font_size,
            scrollback_lines: ranges.scrollback_lines,
            local_echo: session.local_echo,
            auto_reconnect: session.auto_reconnect,
            reconnect_delay: ranges.reconnect_delay,
            console_host: console.host,
            console_port: console.port,
            console_wake_delay_ms: session
                .console_wake_delay_ms
                .filter(|delay| *delay >= 0 && console.is_set),
            console_protocol: console.protocol,
            console_profile_id: console.profile_id,
            console_legacy_algorithms: console.legacy,
            telnet_auto_login: session.telnet_auto_login && protocol == SessionProtocol::Telnet,
            serial_device: serial.as_ref().and_then(|serial| serial.device.clone()),
            serial_baud_rate: serial.as_ref().and(ranges.serial_baud_rate),
            serial_data_bits: serial.as_ref().map(|serial| serial.data_bits),
            serial_parity: serial.as_ref().map(|serial| serial.parity),
            serial_stop_bits: serial.as_ref().map(|serial| serial.stop_bits),
            serial_flow_control: serial.as_ref().map(|serial| serial.flow_control),
            legacy_algorithms: session.legacy_algorithms,
            keepalive_seconds: ranges.keepalive_seconds,
            auto_commands: auto_commands(session.auto_commands.as_ref(), warnings),
            osc52_policy: session
                .osc52_policy
                .as_deref()
                .and_then(|text| Osc52Policy::from_persisted(&text.to_lowercase()))
                .unwrap_or(Osc52Policy::Disabled),
            log_to_file: session.log_to_file,
            record: session.record,
            agent_forwarding: session.agent_forwarding && protocol == SessionProtocol::Ssh,
            created_at: stamp,
            updated_at: stamp,
        })
    }
    /// The id of the profile called `wanted`, or none, saying so in `warnings`.
    fn profile_named(
        &self,
        wanted: Option<&str>,
        what: &str,
        outcome: &str,
        warnings: &mut Vec<String>,
    ) -> Option<String> {
        let wanted = wanted.map(str::trim).filter(|wanted| !wanted.is_empty())?;
        let found = self.profiles.iter().find(|profile| profile.name == wanted);
        if found.is_none() {
            warnings.push(format!("the {what} '{wanted}' was not found, so {outcome}"));
        }
        found.map(|profile| profile.id.clone())
    }

    /// The out-of-band console of a session. Its host and port go together: one
    /// without the other is left out.
    fn console(&self, session: &FileSession, warnings: &mut Vec<String>) -> Console {
        let host = non_blank(session.console_host.as_deref());
        let port = session
            .console_port
            .filter(|port| limits::PORT.contains(port));
        let (Some(host), Some(port)) = (host, port) else {
            if session.console_host.is_some() || session.console_port.is_some() {
                warnings.push(
                    "the console needs both a host and a port of 1 to 65535, so it was left out"
                        .to_owned(),
                );
            }
            return Console::default();
        };
        let protocol = match session.console_protocol.as_deref().map(str::to_lowercase) {
            None => SessionProtocol::Ssh,
            Some(text) if text.is_empty() || text == "ssh" => SessionProtocol::Ssh,
            Some(text) if text == "telnet" => SessionProtocol::Telnet,
            Some(other) => {
                warnings.push(format!(
                    "the console protocol \"{other}\" is not ssh or telnet, so ssh was used"
                ));
                SessionProtocol::Ssh
            }
        };
        let profile_id = self.profile_named(
            session.console_profile.as_deref(),
            "console profile",
            "the console has no login",
            warnings,
        );
        Console {
            is_set: true,
            host: Some(host),
            port: Some(port),
            protocol: Some(protocol),
            profile_id,
            legacy: session.console_legacy_algorithms && protocol == SessionProtocol::Ssh,
        }
    }
}

/// The console values of a session.
#[derive(Default)]
struct Console {
    is_set: bool,
    host: Option<String>,
    port: Option<i64>,
    protocol: Option<SessionProtocol>,
    profile_id: Option<String>,
    legacy: bool,
}

fn non_blank(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// `value` when it is in `range`; otherwise none, with a note.
fn ranged_into(
    value: Option<i64>,
    range: &std::ops::RangeInclusive<i64>,
    what: &str,
    notes: &mut Vec<String>,
) -> Option<i64> {
    value.filter(|value| {
        let inside = range.contains(value);
        if !inside {
            notes.push(format!(
                "the {what} {value} is out of range, so it inherits"
            ));
        }
        inside
    })
}

/// The automatic commands as the opaque JSON array a session keeps.
fn auto_commands(value: Option<&serde_json::Value>, warnings: &mut Vec<String>) -> Option<String> {
    match value {
        Some(array @ serde_json::Value::Array(items)) if !items.is_empty() => {
            serde_json::to_string(array).ok()
        }
        None | Some(serde_json::Value::Null | serde_json::Value::Array(_)) => None,
        Some(_) => {
            warnings
                .push("its automatic commands are not a list, so they were left out".to_owned());
            None
        }
    }
}

/// The per-session forward `forward` describes.
fn forward_tunnel(forward: &FileForward) -> Result<Tunnel, String> {
    let direction = session_files::direction_of(forward.direction.as_deref()).ok_or_else(|| {
        format!(
            "the direction \"{}\" is not local, remote or dynamic",
            forward.direction.as_deref().unwrap_or_default()
        )
    })?;
    let stamp = now();
    Ok(Tunnel {
        id: new_id().map_err(|_| "no identifier could be made".to_owned())?,
        name: forward.name.clone().unwrap_or_default(),
        session_id: None,
        host: None,
        port: None,
        credential_profile_id: None,
        jump_host_id: None,
        jump_session_id: None,
        direction,
        listen_host: forward.listen_host.clone().unwrap_or_default(),
        listen_port: forward.listen_port,
        target_host: (direction != TunnelDirection::Dynamic)
            .then(|| forward.target_host.clone())
            .flatten(),
        target_port: (direction != TunnelDirection::Dynamic)
            .then_some(forward.target_port)
            .flatten(),
        enabled: forward.enabled,
        auto_start: false,
        auto_reconnect: false,
        max_retries: 0,
        created_at: stamp,
        updated_at: stamp,
    })
}

/// A fresh 128-bit identifier from the OS random source, as lower-case hex.
fn new_id() -> Result<String, BackendError> {
    use std::fmt::Write as _;
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| BackendError::Unavailable {
        service: "the random source".to_owned(),
    })?;
    Ok(bytes
        .iter()
        .fold(String::with_capacity(32), |mut id, byte| {
            // Writing to a String cannot fail.
            let _ = write!(id, "{byte:02x}");
            id
        }))
}

/// The numeric settings of a session that have a range; a value outside it is
/// left to inherit, and said.
struct Ranges {
    scrollback_lines: Option<i64>,
    font_size: Option<i64>,
    keepalive_seconds: Option<i64>,
    reconnect_delay: Option<i64>,
    serial_baud_rate: Option<i64>,
}

impl Ranges {
    fn of(session: &FileSession, warnings: &mut Vec<String>) -> Self {
        Self {
            scrollback_lines: ranged_into(
                session.scrollback_lines,
                &limits::SCROLLBACK,
                "scrollback",
                warnings,
            ),
            font_size: ranged_into(session.font_size, &limits::FONT_SIZE, "font size", warnings),
            keepalive_seconds: ranged_into(
                session.keepalive_seconds,
                &limits::KEEPALIVE_SECONDS,
                "keepalive",
                warnings,
            ),
            reconnect_delay: ranged_into(
                session.reconnect_delay,
                &limits::RECONNECT_DELAY,
                "reconnect delay",
                warnings,
            ),
            serial_baud_rate: ranged_into(
                session.serial_baud_rate,
                &limits::BAUD,
                "baud rate",
                warnings,
            ),
        }
    }
}

/// The line settings of a serial session; each has a usual value.
struct SerialSettings {
    device: Option<String>,
    data_bits: i64,
    parity: SerialParity,
    stop_bits: i64,
    flow_control: SerialFlowControl,
}

impl SerialSettings {
    fn of(session: &FileSession) -> Self {
        Self {
            device: non_blank(session.serial_device.as_deref()),
            data_bits: session
                .serial_data_bits
                .filter(|bits| (5..=8).contains(bits))
                .unwrap_or(8),
            parity: session
                .serial_parity
                .as_deref()
                .and_then(|text| SerialParity::from_persisted(&text.to_lowercase()))
                .unwrap_or(SerialParity::None),
            stop_bits: session
                .serial_stop_bits
                .filter(|bits| matches!(bits, 1 | 2))
                .unwrap_or(1),
            flow_control: session
                .serial_flow_control
                .as_deref()
                .and_then(|text| SerialFlowControl::from_persisted(&text.to_lowercase()))
                .unwrap_or(SerialFlowControl::None),
        }
    }
}

/// Where a session connects: its protocol, host and port.
struct Endpoint {
    protocol: SessionProtocol,
    host: Option<String>,
    port: Option<i64>,
}

impl Endpoint {
    /// The endpoint of `session`, or why it has none. A port outside 1 to 65535
    /// is replaced by the protocol's usual one, and said.
    fn of(session: &FileSession, warnings: &mut Vec<String>) -> Result<Self, String> {
        let protocol = protocol_of(session.protocol.as_deref()).ok_or_else(|| {
            format!(
                "the protocol \"{}\" is not one of ssh, telnet, serial, local or console",
                session.protocol.as_deref().unwrap_or_default()
            )
        })?;
        let networked = matches!(
            protocol,
            SessionProtocol::Ssh | SessionProtocol::Telnet | SessionProtocol::Console
        );
        let host = session
            .host
            .as_deref()
            .map(str::trim)
            .filter(|host| networked && !host.is_empty());
        if networked && host.is_none() {
            return Err("it has no host".to_owned());
        }
        let default_port = match protocol {
            SessionProtocol::Telnet => Some(23),
            SessionProtocol::Ssh | SessionProtocol::Console => Some(22),
            _ => None,
        };
        let port = match session.port {
            _ if !networked => None,
            Some(port) if limits::PORT.contains(&port) => Some(port),
            Some(port) => {
                warnings.push(format!(
                    "the port {port} is not 1 to 65535, so the default was used"
                ));
                default_port
            }
            None => default_port,
        };
        Ok(Self {
            protocol,
            host: host.map(str::to_owned),
            port,
        })
    }
}
