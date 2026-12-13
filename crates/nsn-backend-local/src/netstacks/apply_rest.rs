//! The rest of the import: forwards, tunnels, snippets, highlight rules,
//! mapped keys, API keys, shortcuts and host keys (`docs/11` M2-T17).

use nsn_backend::{HostKeyStore, ImportItem, SettingsStore, chord_from_old};
use nsn_core::{BackendError, NewTunnel, TunnelDirection, limits};
use nsn_store::{NewHighlightRule, NewMappedKey, NewSnippet, OldSession, OldTunnel};
use nsn_vault::RecordKind;

use super::apply::{Run, bytes_of};
use super::map;
use crate::db::now;

/// The skins that have shortcut settings, and whether their old spelling is the Mac one.
const SKINS: [(&str, bool); 3] = [("macos", true), ("windows", false), ("gnome", false)];

fn label(direction: TunnelDirection) -> &'static str {
    match direction {
        TunnelDirection::Local => "Local",
        TunnelDirection::Remote => "Remote",
        TunnelDirection::Dynamic => "Dynamic",
    }
}

impl Run<'_> {
    /// Create the port forwards of the sessions that were created.
    pub(super) async fn forwards(&mut self, made: &[OldSession]) -> Result<(), BackendError> {
        let mut rows = Vec::new();
        for session in made {
            for (index, forward) in map::forwards(session.port_forwards.as_deref())
                .into_iter()
                .enumerate()
            {
                let owner = format!("Session '{}'", session.name);
                let Some(direction) = forward.direction() else {
                    self.warn(format!(
                        "{owner}: a port forward of an unknown kind was skipped"
                    ));
                    continue;
                };
                let listen = forward
                    .local_port
                    .filter(|port| limits::PORT.contains(port));
                let target = forward
                    .remote_host
                    .clone()
                    .filter(|host| !host.is_empty())
                    .zip(
                        forward
                            .remote_port
                            .filter(|port| limits::PORT.contains(port)),
                    );
                let (Some(listen), true) = (
                    listen,
                    direction == TunnelDirection::Dynamic || target.is_some(),
                ) else {
                    self.warn(format!(
                        "{owner}: a port forward without a usable port or target was skipped"
                    ));
                    continue;
                };
                let (target_host, target_port) = match (direction, target) {
                    (TunnelDirection::Dynamic, _) | (_, None) => (None, None),
                    (_, Some((host, port))) => (Some(host), Some(port)),
                };
                rows.push(NewTunnel {
                    id: format!(
                        "{}:{}",
                        session.id,
                        forward.id.clone().unwrap_or_else(|| index.to_string())
                    ),
                    name: format!("{} {listen}", label(direction)),
                    session_id: Some(session.id.clone()),
                    host: None,
                    port: None,
                    credential_profile_id: None,
                    jump_host_id: None,
                    jump_session_id: None,
                    direction,
                    listen_host: forward
                        .bind_address
                        .clone()
                        .filter(|host| !host.is_empty())
                        .unwrap_or_else(|| "127.0.0.1".to_owned()),
                    listen_port: listen,
                    target_host,
                    target_port,
                    enabled: forward.enabled,
                    auto_start: false,
                    auto_reconnect: true,
                    max_retries: 5,
                    created_at: now(),
                    updated_at: now(),
                });
            }
        }
        let made = self.create_tunnels(rows).await?;
        self.created(ImportItem::Tunnels, made);
        Ok(())
    }

    async fn create_tunnels(&mut self, rows: Vec<NewTunnel>) -> Result<usize, BackendError> {
        let names: Vec<String> = rows.iter().map(|row| row.name.clone()).collect();
        let failed = self
            .me
            .db
            .run("creating the imported tunnels", move |store| {
                Ok(rows
                    .iter()
                    .map(|row| store.tunnels().create(row).is_err())
                    .collect::<Vec<_>>())
            })
            .await?;
        let mut made = 0;
        for (name, failed) in names.into_iter().zip(failed) {
            if failed {
                self.warn(format!("The tunnel '{name}' could not be created"));
            } else {
                made += 1;
            }
        }
        Ok(made)
    }

    fn standalone(&mut self, tunnel: &OldTunnel) -> Option<NewTunnel> {
        let owner = format!("Tunnel '{}'", tunnel.name);
        let direction = match tunnel.forward_type.as_str() {
            "remote" => TunnelDirection::Remote,
            "dynamic" => TunnelDirection::Dynamic,
            _ => TunnelDirection::Local,
        };
        let mut warnings = Vec::new();
        let listen = map::in_range(
            Some(tunnel.local_port),
            &limits::PORT,
            "local port",
            &owner,
            &mut warnings,
        );
        let port = map::in_range(
            Some(tunnel.port),
            &limits::PORT,
            "port",
            &owner,
            &mut warnings,
        );
        let target = tunnel
            .remote_host
            .clone()
            .filter(|host| !host.is_empty())
            .zip(
                tunnel
                    .remote_port
                    .filter(|port| limits::PORT.contains(port)),
            );
        self.report.warnings.extend(warnings);
        let usable = direction == TunnelDirection::Dynamic || target.is_some();
        let (Some(listen), Some(port), true) = (listen, port, usable) else {
            self.warn(format!(
                "{owner} has no usable port or target and was skipped"
            ));
            return None;
        };
        let (target_host, target_port) = match (direction, target) {
            (TunnelDirection::Dynamic, _) | (_, None) => (None, None),
            (_, Some((host, port))) => (Some(host), Some(port)),
        };
        let jump_host_id = tunnel
            .jump_host_id
            .clone()
            .filter(|id| self.jump_hosts.contains(id));
        let jump_session_id = tunnel
            .jump_session_id
            .clone()
            .filter(|id| self.sessions.contains(id))
            .filter(|_| jump_host_id.is_none());
        Some(NewTunnel {
            id: tunnel.id.clone(),
            name: tunnel.name.clone(),
            session_id: None,
            host: Some(tunnel.host.clone()),
            port: Some(port),
            credential_profile_id: tunnel
                .profile_id
                .clone()
                .filter(|id| self.profiles.contains(id)),
            jump_host_id,
            jump_session_id,
            direction,
            listen_host: tunnel
                .bind_address
                .clone()
                .filter(|host| !host.is_empty())
                .unwrap_or_else(|| "127.0.0.1".to_owned()),
            listen_port: listen,
            target_host,
            target_port,
            enabled: tunnel.enabled,
            auto_start: tunnel.auto_start,
            auto_reconnect: tunnel.auto_reconnect,
            max_retries: tunnel
                .max_retries
                .filter(|retries| limits::TUNNEL_MAX_RETRIES.contains(retries))
                .unwrap_or(5),
            created_at: now(),
            updated_at: now(),
        })
    }

    /// Create the standalone tunnels.
    pub(super) async fn tunnels(&mut self) -> Result<(), BackendError> {
        let mut rows = Vec::new();
        for tunnel in self.database.tunnels.clone() {
            if self.existing.tunnels.contains(&tunnel.id) {
                self.report.skipped += 1;
            } else if let Some(row) = self.standalone(&tunnel) {
                rows.push(row);
            }
        }
        let made = self.create_tunnels(rows).await?;
        self.created(ImportItem::Tunnels, made);
        Ok(())
    }

    /// Create the snippets; one that belonged to a session is filtered to its host.
    pub(super) async fn snippets(&mut self) -> Result<(), BackendError> {
        let mut rows = Vec::new();
        for snippet in self.database.snippets.clone() {
            if self.existing.snippets.contains(&snippet.id) {
                self.report.skipped += 1;
                continue;
            }
            let host_filter = match &snippet.session_id {
                None => None,
                Some(session) => {
                    let host = self
                        .database
                        .sessions
                        .iter()
                        .find(|known| &known.id == session)
                        .and_then(|known| map::host_filter(&known.host));
                    if host.is_none() {
                        self.warn(format!(
                            "Snippet '{}' belonged to a session that is not in the database and was skipped",
                            snippet.name
                        ));
                        continue;
                    }
                    host
                }
            };
            rows.push(NewSnippet {
                id: snippet.id,
                name: snippet.name,
                body: snippet.command,
                folder: None,
                host_filter,
                created_at: now(),
                updated_at: now(),
            });
        }
        let made = self
            .count_created("creating the imported snippets", rows, |store, row| {
                store.snippets().create(row)
            })
            .await?;
        self.created(ImportItem::Snippets, made);
        Ok(())
    }

    /// Create `rows` one by one with `create`; a row that fails is left out.
    async fn count_created<T: Send + 'static>(
        &mut self,
        operation: &'static str,
        rows: Vec<T>,
        create: impl Fn(&nsn_store::Store, &T) -> Result<(), nsn_store::StoreError> + Send + 'static,
    ) -> Result<usize, BackendError> {
        let total = rows.len();
        let failed = self
            .me
            .db
            .run(operation, move |store| {
                Ok(rows
                    .iter()
                    .filter(|row| create(store, row).is_err())
                    .count())
            })
            .await?;
        if failed > 0 {
            self.warn(format!(
                "{failed} of {total} rows could not be created ({operation})"
            ));
        }
        Ok(total - failed)
    }
}

impl Run<'_> {
    /// Create the highlight rules. A rule limited to a session that was not
    /// imported is left out rather than made global.
    pub(super) async fn highlights(&mut self) -> Result<(), BackendError> {
        let mut rows = Vec::new();
        for (position, rule) in self.database.highlights.clone().into_iter().enumerate() {
            if self.existing.highlights.contains(&rule.id) {
                self.report.skipped += 1;
                continue;
            }
            if rule
                .session_id
                .as_ref()
                .is_some_and(|id| !self.sessions.contains(id))
            {
                self.warn(format!(
                    "Highlight rule '{}' is limited to a session that was not imported and was skipped",
                    rule.name
                ));
                continue;
            }
            rows.push(NewHighlightRule {
                id: rule.id,
                name: rule.name,
                pattern: rule.pattern,
                foreground: rule.foreground,
                background: rule.background,
                bold: rule.bold,
                italic: rule.italic,
                underline: rule.underline,
                is_regex: rule.is_regex,
                case_sensitive: rule.case_sensitive,
                whole_word: rule.whole_word,
                category: rule.category,
                priority: rule.priority,
                session_id: rule.session_id,
                enabled: rule.enabled,
                position: i64::try_from(position).unwrap_or(0),
                created_at: now(),
                updated_at: now(),
            });
        }
        let made = self
            .count_created(
                "creating the imported highlight rules",
                rows,
                |store, row| store.highlight_rules().create(row),
            )
            .await?;
        self.created(ImportItem::HighlightRules, made);
        Ok(())
    }

    /// Create the mapped keys; a secret command goes to the vault.
    pub(super) async fn mapped_keys(&mut self) -> Result<(), BackendError> {
        let mut chords = self
            .me
            .db
            .run("reading the mapped keys", |store| {
                Ok(store
                    .mapped_keys()
                    .list()?
                    .into_iter()
                    .map(|key| key.chord)
                    .collect::<std::collections::HashSet<_>>())
            })
            .await?;
        let start = self
            .me
            .db
            .run("reading the mapped keys", |store| {
                store.mapped_keys().next_position()
            })
            .await?;
        let mut rows = Vec::new();
        for key in self.database.mapped_keys.clone() {
            if self.existing.mapped_keys.contains(&key.id) {
                self.report.skipped += 1;
                continue;
            }
            let Some(chord) = chord_from_old(&key.key_combo, false)
                .or_else(|| chord_from_old(&key.key_combo, true))
            else {
                self.warn(format!(
                    "Mapped key {} was skipped: this app has no name for that key",
                    key.key_combo
                ));
                continue;
            };
            if !chords.insert(chord.clone()) {
                self.warn(format!(
                    "Mapped key {} was skipped: that key already runs another command",
                    key.key_combo
                ));
                continue;
            }
            let (command, record) = if key.is_secret {
                let Some(command) = self.secrets.mapped_keys.get(&key.id).map(bytes_of) else {
                    continue;
                };
                let record = format!("mapped-key:{}", key.id);
                self.put(RecordKind::MappedKey, &record, &command).await?;
                (None, Some(record))
            } else if key.command.trim().is_empty() {
                self.warn(format!(
                    "Mapped key {} has no command and was skipped",
                    key.key_combo
                ));
                continue;
            } else {
                (Some(key.command.clone()), None)
            };
            rows.push(NewMappedKey {
                id: key.id,
                chord,
                command,
                description: key.description.unwrap_or_default(),
                is_secret: record.is_some(),
                vault_record_id: record,
                position: start + i64::try_from(rows.len()).unwrap_or(0),
                created_at: now(),
                updated_at: now(),
            });
        }
        let made = self
            .count_created("creating the imported mapped keys", rows, |store, row| {
                store.mapped_keys().create(row)
            })
            .await?;
        self.created(ImportItem::MappedKeys, made);
        Ok(())
    }

    /// Write the API keys into the vault, under their key types. M3 reads them.
    pub(super) async fn api_keys(&mut self) -> Result<(), BackendError> {
        let mut made = 0;
        let mut names: Vec<String> = self.secrets.api_keys.keys().cloned().collect();
        names.sort();
        for name in names {
            let held = self
                .me
                .vault
                .get(RecordKind::ApiKey, &name)
                .await
                .map_err(|error| crate::db::vault_error(&error))?
                .is_some();
            if held {
                self.report.skipped += 1;
                continue;
            }
            let Some(key) = self.secrets.api_keys.get(&name).map(bytes_of) else {
                continue;
            };
            self.put(RecordKind::ApiKey, &name, &key).await?;
            made += 1;
        }
        self.created(ImportItem::ApiKeys, made);
        Ok(())
    }

    /// Map the keyboard shortcuts the user changed, for each skin.
    pub(super) async fn shortcuts(&mut self) -> Result<(), BackendError> {
        let held: std::collections::HashSet<String> = self
            .me
            .settings
            .with_prefix("keyboard.")
            .await?
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        let mut made = 0;
        for (action, mac, windows) in super::LocalNetStacksImport::shortcuts(&self.database) {
            let mut wrote = false;
            for (skin, is_mac) in SKINS {
                let key = format!("keyboard.{skin}.{action}");
                if held.contains(&key) {
                    continue;
                }
                let Some(chord) = chord_from_old(if is_mac { &mac } else { &windows }, is_mac)
                else {
                    continue;
                };
                self.me.settings.set(&key, &chord).await?;
                wrote = true;
            }
            if wrote {
                made += 1;
            } else {
                self.report.skipped += 1;
            }
        }
        self.created(ImportItem::Shortcuts, made);
        Ok(())
    }

    /// Trust the keys the old app wrote to `~/.ssh/known_hosts`, through the
    /// `known_hosts` importer. The file is only read.
    pub(super) async fn host_keys(&mut self) -> Result<(), BackendError> {
        let parsed = self.me.old_host_keys().await;
        self.report.warnings.extend(parsed.warnings);
        if parsed.keys.is_empty() {
            return Ok(());
        }
        let outcome = self.me.host_keys.import_known_hosts(parsed.keys).await?;
        self.report.skipped += outcome.already_trusted;
        self.report.warnings.extend(outcome.conflicts);
        self.created(ImportItem::HostKeys, outcome.added);
        Ok(())
    }
}
