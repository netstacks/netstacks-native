//! Writing the old database's rows into this application (`docs/11` M2-T17).
//!
//! Old identifiers are UUIDs and are kept, so a second run finds its own rows
//! and skips them. Secrets go from `Secret` to the vault and nowhere else.
//! Sessions are created first without their jumps, and jumps are set afterwards
//! through the same checks a typed jump gets, so a chain through a session that
//! comes later in the file still works and a cycle is refused and reported.

use std::collections::HashSet;
use std::path::PathBuf;

use nsn_backend::{ImportItem, NetStacksReport, SessionCatalog};
use nsn_core::{
    BackendError, CredentialKind, NewFolder, NewJumpHost, NewSavedSession, Osc52Policy, Patch,
    ProfileSettings, SavedSessionPatch, Secret, SessionProtocol, limits,
};
use nsn_store::{
    CredentialProfilePatch, NewCredentialProfile, OldDatabase, OldProfile, OldSession, Store,
    StoreError,
};
use nsn_term::TerminalTheme;
use nsn_vault::{OldVault, RecordKind};

use super::map;
use super::secrets::{self, Login, Secrets};
use super::{Existing, LocalNetStacksImport, not_imported};
use crate::catalog::ensure_theme;
use crate::db::{now, vault_error};
use crate::jump::validate_profile_jump_save;

/// The largest private-key file that is imported.
const MAX_KEY_FILE: usize = 256 * 1024;

/// One import in progress.
pub(super) struct Run<'a> {
    pub(super) me: &'a LocalNetStacksImport,
    pub(super) database: OldDatabase,
    pub(super) secrets: Secrets,
    pub(super) report: NetStacksReport,
    pub(super) folders: HashSet<String>,
    pub(super) profiles: HashSet<String>,
    pub(super) jump_hosts: HashSet<String>,
    pub(super) sessions: HashSet<String>,
    pub(super) existing: Existing,
}

impl LocalNetStacksImport {
    /// Import `database`, decrypting its secrets with `old`.
    pub(super) async fn apply(
        &self,
        database: OldDatabase,
        mut old: OldVault,
    ) -> Result<NetStacksReport, BackendError> {
        let (database, secrets, warnings) = tokio::task::spawn_blocking(move || {
            let (secrets, warnings) = secrets::decrypt(&mut old, &database);
            (database, secrets, warnings)
        })
        .await
        .map_err(|_| BackendError::OperationFailed {
            operation: "decrypting the old secrets".to_owned(),
            correlation_id: crate::db::correlation_id(),
            acted: nsn_core::Acted::Nothing,
        })?;
        let existing = self.existing().await?;
        let (kept, left_out) = Self::split_shortcuts(&database);
        let shortcuts = kept.len();
        let mut warnings = warnings;
        warnings.extend(left_out);
        let mut run = Run {
            me: self,
            report: NetStacksReport {
                not_imported: not_imported(&database, shortcuts),
                warnings,
                ..NetStacksReport::default()
            },
            folders: existing.folders.clone(),
            profiles: existing.profiles.clone(),
            jump_hosts: existing.jump_hosts.clone(),
            sessions: existing.sessions.clone(),
            database,
            secrets,
            existing,
        };
        run.folders().await?;
        run.profiles().await?;
        run.jump_hosts().await?;
        run.sessions().await?;
        run.tunnels().await?;
        run.snippets().await?;
        run.highlights().await?;
        run.mapped_keys().await?;
        run.api_keys().await?;
        run.shortcuts().await?;
        run.host_keys().await?;
        run.report.created.retain(|(_, count)| *count > 0);
        Ok(run.report)
    }
}

impl Run<'_> {
    pub(super) fn created(&mut self, item: ImportItem, count: usize) {
        match self
            .report
            .created
            .iter_mut()
            .find(|(known, _)| *known == item)
        {
            Some((_, total)) => *total += count,
            None => self.report.created.push((item, count)),
        }
    }

    pub(super) fn warn(&mut self, line: String) {
        self.report.warnings.push(line);
    }

    /// Create the folders of the `session` scope, parents first.
    async fn folders(&mut self) -> Result<(), BackendError> {
        let mut pending: Vec<_> = self
            .database
            .folders
            .iter()
            .filter(|folder| folder.scope == "session")
            .cloned()
            .collect();
        let in_scope: HashSet<String> = pending.iter().map(|folder| folder.id.clone()).collect();
        let mut rows = Vec::new();
        let mut placed: HashSet<String> = self.existing.folders.clone();
        while !pending.is_empty() {
            let before = pending.len();
            let (ready, later): (Vec<_>, Vec<_>) = pending.into_iter().partition(|folder| {
                folder
                    .parent_id
                    .as_ref()
                    .is_none_or(|parent| placed.contains(parent) || !in_scope.contains(parent))
            });
            pending = later;
            for folder in ready {
                placed.insert(folder.id.clone());
                if self.existing.folders.contains(&folder.id) {
                    self.report.skipped += 1;
                    continue;
                }
                let parent = folder
                    .parent_id
                    .clone()
                    .filter(|parent| placed.contains(parent));
                rows.push(NewFolder {
                    id: folder.id,
                    name: folder.name,
                    parent_id: parent,
                    position: folder.sort_order,
                    created_at: now(),
                    updated_at: now(),
                });
            }
            if pending.len() == before {
                // A cycle of parents: their folders go to the top level.
                for folder in pending.drain(..) {
                    self.warn(format!(
                        "Folder '{}' is in a loop of folders and was put at the top level",
                        folder.name
                    ));
                    rows.push(NewFolder {
                        id: folder.id,
                        name: folder.name,
                        parent_id: None,
                        position: folder.sort_order,
                        created_at: now(),
                        updated_at: now(),
                    });
                }
            }
        }
        let names: Vec<(String, String)> = rows
            .iter()
            .map(|row| (row.id.clone(), row.name.clone()))
            .collect();
        let failed = self
            .me
            .db
            .run("creating the imported folders", move |store| {
                Ok(rows
                    .iter()
                    .map(|row| store.folders().create(row).is_err())
                    .collect::<Vec<_>>())
            })
            .await?;
        let mut made = 0;
        for ((id, name), failed) in names.into_iter().zip(failed) {
            if failed {
                self.warn(format!("Folder '{name}' could not be created"));
            } else {
                self.folders.insert(id);
                made += 1;
            }
        }
        self.created(ImportItem::Folders, made);
        Ok(())
    }

    /// The text of the private key file `path`, when it is one.
    async fn key_file(&self, path: &str) -> Option<Secret<Vec<u8>>> {
        let home = self.me.places.environment.home.clone();
        let path = path.to_owned();
        let read = tokio::task::spawn_blocking(move || {
            let expanded = match (path.strip_prefix("~/"), home) {
                (Some(rest), Some(home)) => home.join(rest),
                _ => PathBuf::from(&path),
            };
            std::fs::read(expanded)
        })
        .await
        .ok()?;
        let bytes = read.ok()?;
        let looks_right = bytes.len() <= MAX_KEY_FILE
            && std::str::from_utf8(&bytes).is_ok_and(|text| text.contains("PRIVATE KEY"));
        if looks_right {
            Some(Secret::new(bytes))
        } else {
            let mut rejected = bytes;
            zeroize::Zeroize::zeroize(&mut rejected);
            None
        }
    }

    pub(super) async fn put(
        &self,
        kind: RecordKind,
        id: &str,
        value: &Secret<Vec<u8>>,
    ) -> Result<(), BackendError> {
        self.me
            .vault
            .put(kind, id, value)
            .await
            .map(|_| ())
            .map_err(|error| vault_error(&error))
    }

    /// The vault records of one profile: what its row points at.
    async fn profile_records(
        &mut self,
        profile: &OldProfile,
        kind: CredentialKind,
    ) -> Result<(Option<String>, Option<String>), BackendError> {
        let id = &profile.id;
        let mut main = None;
        if kind == CredentialKind::Key {
            let path = profile.key_path.as_deref().filter(|path| !path.is_empty());
            let key = match path {
                Some(path) => self.key_file(path).await,
                None => None,
            };
            if key.is_none()
                && let Some(path) = path
            {
                self.warn(format!(
                    "Credential profile '{}': the key file {path} was not found or is not a private key. The profile has no key; choose the key again",
                    profile.name
                ));
            }
            if let Some(key) = key {
                let record = format!("{id}:key");
                self.put(RecordKind::SshKey, &record, &key).await?;
                main = Some(record);
            }
        }
        let mut snmp = None;
        if let Some(login) = self.secrets.profiles.get(id) {
            let (password, passphrase, communities) = (
                login.password.as_ref().map(bytes_of),
                login.passphrase.as_ref().map(bytes_of),
                login.snmp_communities.as_ref().map(bytes_of),
            );
            if let (CredentialKind::Password, Some(password)) = (kind, &password) {
                let record = format!("{id}:password");
                self.put(RecordKind::CredentialProfile, &record, password)
                    .await?;
                main = Some(record);
            }
            if let Some(passphrase) = &passphrase {
                let record = format!("{id}:key-passphrase");
                self.put(RecordKind::CredentialProfile, &record, passphrase)
                    .await?;
            }
            if let Some(communities) = &communities {
                let record = format!("{id}:snmp-communities");
                self.put(RecordKind::CredentialProfile, &record, communities)
                    .await?;
                snmp = Some(record);
            }
        }
        Ok((main, snmp))
    }

    /// The profile's connection fields, each checked against its range.
    fn profile_settings(&mut self, profile: &OldProfile) -> ProfileSettings {
        let owner = format!("Credential profile '{}'", profile.name);
        let mut warnings = Vec::new();
        let theme = map::theme(profile.terminal_theme.as_deref()).unwrap_or_else(|name| {
            warnings.push(format!("{owner}: the terminal theme '{name}' is not one of this app's themes, so it was left unset"));
            None
        });
        let settings = ProfileSettings {
            default_port: map::in_range(
                Some(profile.port),
                &limits::PORT,
                "port",
                &owner,
                &mut warnings,
            ),
            keepalive_seconds: map::in_range(
                profile.keepalive_interval,
                &limits::KEEPALIVE_SECONDS,
                "keepalive",
                &owner,
                &mut warnings,
            ),
            connect_timeout_seconds: map::in_range(
                profile.connection_timeout,
                &limits::CONNECT_TIMEOUT_SECONDS,
                "connection timeout",
                &owner,
                &mut warnings,
            ),
            terminal_theme_id: theme,
            font_family: profile
                .default_font_family
                .clone()
                .filter(|family| !family.is_empty()),
            font_size: map::in_range(
                profile.default_font_size,
                &limits::FONT_SIZE,
                "font size",
                &owner,
                &mut warnings,
            ),
            scrollback_lines: map::in_range(
                profile.scrollback_lines,
                &limits::SCROLLBACK,
                "scrollback",
                &owner,
                &mut warnings,
            ),
            local_echo: profile.local_echo,
            auto_reconnect: profile.auto_reconnect,
            reconnect_delay: map::in_range(
                profile.reconnect_delay,
                &limits::RECONNECT_DELAY,
                "reconnect delay",
                &owner,
                &mut warnings,
            ),
        };
        self.report.warnings.extend(warnings);
        settings
    }

    /// Create the credential profiles, with their secrets, without their jumps.
    async fn profiles(&mut self) -> Result<(), BackendError> {
        let mut made = 0;
        for profile in self.database.profiles.clone() {
            if self.existing.profiles.contains(&profile.id) {
                self.report.skipped += 1;
                continue;
            }
            let kind = if profile.auth_type == "key" {
                CredentialKind::Key
            } else {
                CredentialKind::Password
            };
            let (record, snmp) = self.profile_records(&profile, kind).await?;
            let settings = self.profile_settings(&profile);
            let row = NewCredentialProfile {
                id: profile.id.clone(),
                name: profile.name.clone(),
                kind,
                username: Some(profile.username.trim().to_owned()).filter(|user| !user.is_empty()),
                vault_record_id: record,
                snmp_version: None,
                snmp_community_record_id: snmp,
                auto_commands: map::commands(profile.auto_commands.as_deref()),
                jump_host_id: None,
                jump_session_id: None,
                certificate_public_key: None,
                settings,
                created_at: now(),
                updated_at: now(),
            };
            let theme = row
                .settings
                .terminal_theme_id
                .as_deref()
                .and_then(TerminalTheme::builtin);
            let saved = self
                .me
                .db
                .run("creating an imported credential profile", move |store| {
                    ensure_theme(store, theme.as_ref())?;
                    store.credential_profiles().create(&row)
                })
                .await;
            if saved.is_ok() {
                self.profiles.insert(profile.id);
                made += 1;
            } else {
                self.warn(format!(
                    "Credential profile '{}' could not be created",
                    profile.name
                ));
            }
        }
        self.created(ImportItem::CredentialProfiles, made);
        Ok(())
    }

    async fn jump_hosts(&mut self) -> Result<(), BackendError> {
        let mut rows = Vec::new();
        for (position, host) in self.database.jump_hosts.clone().into_iter().enumerate() {
            if self.existing.jump_hosts.contains(&host.id) {
                self.report.skipped += 1;
                continue;
            }
            let profile = host.profile_id.filter(|id| self.profiles.contains(id));
            let port = map::in_range(
                Some(host.port),
                &limits::PORT,
                "port",
                &format!("Jump host '{}'", host.name),
                &mut self.report.warnings,
            )
            .unwrap_or(22);
            rows.push(NewJumpHost {
                id: host.id,
                name: host.name,
                host: host.host,
                port,
                credential_profile_id: profile,
                parent_jump_host_id: None,
                position: i64::try_from(position).unwrap_or(0),
                created_at: now(),
                updated_at: now(),
            });
        }
        let names: Vec<(String, String)> = rows
            .iter()
            .map(|row| (row.id.clone(), row.name.clone()))
            .collect();
        let failed = self
            .me
            .db
            .run("creating the imported jump hosts", move |store| {
                Ok(rows
                    .iter()
                    .map(|row| store.jump_hosts().create(row).is_err())
                    .collect::<Vec<_>>())
            })
            .await?;
        let mut made = 0;
        for ((id, name), failed) in names.into_iter().zip(failed) {
            if failed {
                self.warn(format!("Jump host '{name}' could not be created"));
            } else {
                self.jump_hosts.insert(id);
                made += 1;
            }
        }
        self.created(ImportItem::JumpHosts, made);
        Ok(())
    }

    /// The session's own login, as the vault records its override points at.
    async fn override_record(
        &mut self,
        session: &OldSession,
    ) -> Result<Option<String>, BackendError> {
        let Some(Login {
            password,
            passphrase,
            ..
        }) = self.secrets.sessions.get(&session.id)
        else {
            return Ok(None);
        };
        let (password, passphrase) = (
            password.as_ref().map(bytes_of),
            passphrase.as_ref().map(bytes_of),
        );
        let mut first = None;
        if let Some(password) = &password {
            let record = format!("{}:override", session.id);
            self.put(RecordKind::SessionOverride, &record, password)
                .await?;
            first = Some(record);
        }
        if let Some(passphrase) = &passphrase {
            let record = format!("{}:override-passphrase", session.id);
            self.put(RecordKind::SessionOverride, &record, passphrase)
                .await?;
            first = first.or(Some(record));
        }
        Ok(first)
    }

    fn session_row(&mut self, session: &OldSession) -> NewSavedSession {
        let owner = format!("Session '{}'", session.name);
        let mut warnings = Vec::new();
        let theme = map::theme(session.terminal_theme.as_deref()).unwrap_or_else(|name| {
            warnings.push(format!("{owner}: the terminal theme '{name}' is not one of this app's themes, so it was left unset"));
            None
        });
        let profile = session
            .profile_id
            .clone()
            .filter(|id| self.profiles.contains(id));
        if profile.is_none() {
            warnings.push(format!(
                "{owner} has no credential profile, so it asks for its login when it connects"
            ));
        }
        let console_profile = session
            .console_profile_id
            .clone()
            .filter(|id| self.profiles.contains(id));
        let console_host = session
            .console_host
            .clone()
            .filter(|host| !host.trim().is_empty());
        let row = NewSavedSession {
            id: session.id.clone(),
            name: session.name.clone(),
            folder_id: session
                .folder_id
                .clone()
                .filter(|id| self.folders.contains(id)),
            position: session.sort_order,
            protocol: map::protocol(&session.protocol),
            host: Some(session.host.clone()),
            port: map::in_range(
                Some(session.port),
                &limits::PORT,
                "port",
                &owner,
                &mut warnings,
            ),
            credential_profile_id: profile,
            credential_override_id: None,
            jump_host_id: None,
            jump_session_id: None,
            jump_direct: false,
            cli_flavour: map::flavour(session.cli_flavor.as_deref()),
            sftp_start_path: session
                .sftp_start_path
                .clone()
                .filter(|path| !path.is_empty()),
            terminal_theme_id: theme,
            font_family: session
                .font_family
                .clone()
                .filter(|family| !family.is_empty()),
            font_size: map::in_range(
                session.font_size_override,
                &limits::FONT_SIZE,
                "font size",
                &owner,
                &mut warnings,
            ),
            scrollback_lines: map::in_range(
                session.scrollback_lines,
                &limits::SCROLLBACK,
                "scrollback",
                &owner,
                &mut warnings,
            ),
            local_echo: session.local_echo,
            auto_reconnect: session.auto_reconnect,
            reconnect_delay: map::in_range(
                session.reconnect_delay,
                &limits::RECONNECT_DELAY,
                "reconnect delay",
                &owner,
                &mut warnings,
            ),
            console_port: console_host
                .as_ref()
                .and(session.console_port)
                .filter(|port| limits::PORT.contains(port)),
            console_protocol: console_host
                .as_ref()
                .map(|_| map::protocol(session.console_protocol.as_deref().unwrap_or("ssh"))),
            console_profile_id: console_host.as_ref().and(console_profile),
            console_legacy_algorithms: session.console_legacy_ssh,
            console_host,
            legacy_algorithms: session.legacy_ssh,
            auto_commands: map::commands(session.auto_commands.as_deref()),
            ..blank_session(&session.id, &session.name)
        };
        self.report.warnings.extend(warnings);
        row
    }

    /// Create the sessions, then their port forwards and jumps.
    async fn sessions(&mut self) -> Result<(), BackendError> {
        let mut made = Vec::new();
        for session in self.database.sessions.clone() {
            if self.existing.sessions.contains(&session.id) {
                self.report.skipped += 1;
                continue;
            }
            let mut row = self.session_row(&session);
            row.credential_override_id = self.override_record(&session).await?;
            match self.me.catalog.create_session(row).await {
                Ok(_) => {
                    self.sessions.insert(session.id.clone());
                    made.push(session);
                }
                Err(BackendError::VaultLocked) => return Err(BackendError::VaultLocked),
                Err(_) => self.warn(format!(
                    "Session '{}' could not be created and was skipped",
                    session.name
                )),
            }
        }
        self.created(ImportItem::Sessions, made.len());
        self.forwards(&made).await?;
        self.session_jumps(&made).await?;
        self.profile_jumps().await
    }

    /// Set the jump of each created session, through the checks a typed jump gets.
    async fn session_jumps(&mut self, made: &[OldSession]) -> Result<(), BackendError> {
        for session in made {
            let patch = if let Some(host) = session
                .jump_host_id
                .clone()
                .filter(|id| self.jump_hosts.contains(id))
            {
                SavedSessionPatch {
                    jump_host_id: Patch::Set(host),
                    ..SavedSessionPatch::default()
                }
            } else if let Some(through) = session
                .jump_session_id
                .clone()
                .filter(|id| self.sessions.contains(id))
            {
                SavedSessionPatch {
                    jump_session_id: Patch::Set(through),
                    ..SavedSessionPatch::default()
                }
            } else {
                if session.jump_host_id.is_some() || session.jump_session_id.is_some() {
                    self.warn(format!(
                        "Session '{}' goes through a jump that was not imported, so it connects directly",
                        session.name
                    ));
                }
                continue;
            };
            if self
                .me
                .catalog
                .update_session(&session.id, patch, now())
                .await
                .is_err()
            {
                self.warn(format!(
                    "Session '{}': its jump was refused (a loop or too many hops), so it connects directly",
                    session.name
                ));
            }
        }
        Ok(())
    }

    /// Set the default jump of each created credential profile.
    async fn profile_jumps(&mut self) -> Result<(), BackendError> {
        let created: Vec<OldProfile> = self
            .database
            .profiles
            .iter()
            .filter(|profile| !self.existing.profiles.contains(&profile.id))
            .filter(|profile| self.profiles.contains(&profile.id))
            .cloned()
            .collect();
        for profile in created {
            let host = profile
                .jump_host_id
                .clone()
                .filter(|id| self.jump_hosts.contains(id));
            let session = profile
                .jump_session_id
                .clone()
                .filter(|id| self.sessions.contains(id))
                .filter(|_| host.is_none());
            if host.is_none() && session.is_none() {
                continue;
            }
            let id = profile.id.clone();
            let outcome = self
                .me
                .db
                .run("setting an imported profile's jump", move |store| {
                    Ok(set_profile_jump(store, &id, host, session))
                })
                .await?;
            if outcome.is_err() {
                self.warn(format!(
                    "Credential profile '{}': its default jump was refused (a loop or too many hops), so it has none",
                    profile.name
                ));
            }
        }
        Ok(())
    }
}

fn set_profile_jump(
    store: &Store,
    id: &str,
    host: Option<String>,
    session: Option<String>,
) -> Result<(), BackendError> {
    validate_profile_jump_save(store, id, host.as_deref(), session.as_deref())?;
    let patch = CredentialProfilePatch {
        jump_host_id: host.map_or(Patch::Keep, Patch::Set),
        jump_session_id: session.map_or(Patch::Keep, Patch::Set),
        ..CredentialProfilePatch::default()
    };
    store
        .credential_profiles()
        .update(id, patch, now())
        .map(|_| ())
        .map_err(|_: StoreError| BackendError::InvalidInput {
            field: "jump host".to_owned(),
        })
}

/// A session with nothing set that the old app had no value for.
fn blank_session(id: &str, name: &str) -> NewSavedSession {
    NewSavedSession {
        id: id.to_owned(),
        name: name.to_owned(),
        folder_id: None,
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: None,
        port: None,
        credential_profile_id: None,
        credential_override_id: None,
        jump_host_id: None,
        jump_session_id: None,
        jump_direct: false,
        cli_flavour: None,
        sftp_start_path: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: None,
        local_echo: false,
        auto_reconnect: true,
        reconnect_delay: None,
        console_host: None,
        console_port: None,
        console_wake_delay_ms: None,
        console_protocol: None,
        console_profile_id: None,
        console_legacy_algorithms: false,
        telnet_auto_login: false,
        serial_device: None,
        serial_baud_rate: None,
        serial_data_bits: None,
        serial_parity: None,
        serial_stop_bits: None,
        serial_flow_control: None,
        legacy_algorithms: false,
        keepalive_seconds: None,
        auto_commands: None,
        osc52_policy: Osc52Policy::Disabled,
        log_to_file: false,
        record: false,
        agent_forwarding: false,
        created_at: now(),
        updated_at: now(),
    }
}

/// A secret's text as the bytes the vault stores.
pub(super) fn bytes_of(secret: &Secret<String>) -> Secret<Vec<u8>> {
    Secret::new(secret.expose_secret().clone().into_bytes())
}
