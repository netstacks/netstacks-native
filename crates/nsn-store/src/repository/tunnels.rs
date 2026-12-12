use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, text_enum, update_by_id};
use crate::error::Result;
use crate::{NewTunnel, Tunnel, TunnelDirection, TunnelPatch};

const COLUMNS: &str = "id, name, session_id, host, port, credential_profile_id, jump_host_id, \
     jump_session_id, direction, listen_host, listen_port, target_host, target_port, enabled, \
     auto_start, auto_reconnect, max_retries, created_at, updated_at";

/// Repository for `tunnels` (both per-session forwards and standalone tunnels).
pub struct TunnelRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> TunnelRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a tunnel or per-session port forward.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewTunnel) -> Result<()> {
        let sql = format!(
            "INSERT INTO tunnels ({COLUMNS}) VALUES \
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)"
        );
        self.connection.execute(
            &sql,
            params![
                new.id,
                new.name,
                new.session_id,
                new.host,
                new.port,
                new.credential_profile_id,
                new.jump_host_id,
                new.jump_session_id,
                new.direction.as_str(),
                new.listen_host,
                new.listen_port,
                new.target_host,
                new.target_port,
                new.enabled,
                new.auto_start,
                new.auto_reconnect,
                new.max_retries,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a tunnel by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<Tunnel>> {
        let sql = format!("SELECT {COLUMNS} FROM tunnels WHERE id = ?1");
        optional(self.connection.query_row(&sql, [id], map_tunnel))
    }

    /// List all tunnels (standalone and per-session) by session and display name.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<Tunnel>> {
        let sql = format!("SELECT {COLUMNS} FROM tunnels ORDER BY session_id, name, id");
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map([], map_tunnel)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// List standalone tunnels (`session_id IS NULL`) by display name.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list_standalone(&self) -> Result<Vec<Tunnel>> {
        let sql =
            format!("SELECT {COLUMNS} FROM tunnels WHERE session_id IS NULL ORDER BY name, id");
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map([], map_tunnel)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// List per-session port forwards belonging to `session_id`.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list_for_session(&self, session_id: &str) -> Result<Vec<Tunnel>> {
        let sql = format!("SELECT {COLUMNS} FROM tunnels WHERE session_id = ?1 ORDER BY name, id");
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map([session_id], map_tunnel)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the tunnel exists.
    /// Any assignment also writes `updated_at`; an all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: TunnelPatch, updated_at: i64) -> Result<bool> {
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
        nullable!(session_id);
        nullable!(host);
        nullable!(port);
        nullable!(credential_profile_id);
        nullable!(jump_host_id);
        nullable!(jump_session_id);
        push_required(
            &mut assignments,
            &mut values,
            "direction = ?",
            patch.direction.map(|d| d.as_str().to_owned()),
        );
        required!(listen_host);
        required!(listen_port);
        nullable!(target_host);
        nullable!(target_port);
        required!(enabled);
        required!(auto_start);
        required!(auto_reconnect);
        required!(max_retries);
        update_by_id(
            self.connection,
            "tunnels",
            &assignments,
            &mut values,
            id,
            Some(updated_at),
        )
    }

    /// Delete a tunnel.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "tunnels", id)
    }
}

fn map_tunnel(row: &Row<'_>) -> rusqlite::Result<Tunnel> {
    Ok(Tunnel {
        id: row.get(0)?,
        name: row.get(1)?,
        session_id: row.get(2)?,
        host: row.get(3)?,
        port: row.get(4)?,
        credential_profile_id: row.get(5)?,
        jump_host_id: row.get(6)?,
        jump_session_id: row.get(7)?,
        direction: text_enum(row, 8, "tunnel direction", TunnelDirection::from_persisted)?,
        listen_host: row.get(9)?,
        listen_port: row.get(10)?,
        target_host: row.get(11)?,
        target_port: row.get(12)?,
        enabled: row.get(13)?,
        auto_start: row.get(14)?,
        auto_reconnect: row.get(15)?,
        max_retries: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;
    use crate::{NewSavedSession, Osc52Policy, Patch, RequiredPatch, SessionProtocol};

    fn create_session(store: &crate::Store, id: &str) {
        store
            .saved_sessions()
            .create(&NewSavedSession {
                id: id.into(),
                name: id.into(),
                folder_id: None,
                position: 0,
                protocol: SessionProtocol::Ssh,
                host: Some("host".into()),
                port: Some(22),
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
                scrollback_lines: Some(1000),
                local_echo: false,
                auto_reconnect: false,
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
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn tunnel_round_trip_and_set_clear_keep() {
        let store = test_store();
        create_session(&store, "session-1");
        create_session(&store, "session-2");
        let repository = store.tunnels();
        let original = Tunnel {
            id: "tunnel-1".into(),
            name: "Web".into(),
            session_id: Some("session-1".into()),
            host: None,
            port: None,
            credential_profile_id: None,
            jump_host_id: None,
            jump_session_id: None,
            direction: TunnelDirection::Local,
            listen_host: "127.0.0.1".into(),
            listen_port: 8080,
            target_host: Some("10.0.0.1".into()),
            target_port: Some(80),
            enabled: true,
            auto_start: false,
            auto_reconnect: true,
            max_retries: 5,
            created_at: 10,
            updated_at: 11,
        };
        repository
            .create(&NewTunnel {
                id: original.id.clone(),
                name: original.name.clone(),
                session_id: original.session_id.clone(),
                host: original.host.clone(),
                port: original.port,
                credential_profile_id: original.credential_profile_id.clone(),
                jump_host_id: original.jump_host_id.clone(),
                jump_session_id: original.jump_session_id.clone(),
                direction: original.direction,
                listen_host: original.listen_host.clone(),
                listen_port: original.listen_port,
                target_host: original.target_host.clone(),
                target_port: original.target_port,
                enabled: original.enabled,
                auto_start: original.auto_start,
                auto_reconnect: original.auto_reconnect,
                max_retries: original.max_retries,
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(repository.get("tunnel-1").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert_eq!(
            repository.list_for_session("session-1").unwrap(),
            vec![original.clone()]
        );
        assert_eq!(repository.list_standalone().unwrap(), Vec::<Tunnel>::new());
        assert!(
            repository
                .update("tunnel-1", TunnelPatch::default(), 99)
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", TunnelPatch::default(), 99)
                .unwrap()
        );
        assert_eq!(repository.get("tunnel-1").unwrap(), Some(original.clone()));

        repository
            .update(
                "tunnel-1",
                TunnelPatch {
                    name: RequiredPatch::Set("SOCKS".into()),
                    session_id: Patch::Clear,
                    host: Patch::Set("bastion.example.net".into()),
                    port: Patch::Set(2222),
                    direction: RequiredPatch::Set(TunnelDirection::Dynamic),
                    listen_host: RequiredPatch::Set("::1".into()),
                    listen_port: RequiredPatch::Set(1080),
                    target_host: Patch::Clear,
                    target_port: Patch::Clear,
                    enabled: RequiredPatch::Set(false),
                    auto_start: RequiredPatch::Set(true),
                    auto_reconnect: RequiredPatch::Set(false),
                    max_retries: RequiredPatch::Set(10),
                    ..TunnelPatch::default()
                },
                12,
            )
            .unwrap();
        let standalone = repository.get("tunnel-1").unwrap().unwrap();
        assert!(standalone.is_standalone());
        assert_eq!(standalone.host.as_deref(), Some("bastion.example.net"));
        assert_eq!(standalone.port, Some(2222));
        assert_eq!(standalone.direction, TunnelDirection::Dynamic);
        assert!(standalone.auto_start);
        assert!(!standalone.auto_reconnect);
        assert_eq!(standalone.max_retries, 10);
        assert_eq!(repository.list_standalone().unwrap(), vec![standalone]);
        assert!(repository.delete("tunnel-1").unwrap());
    }

    #[test]
    fn every_tunnel_direction_has_its_exact_persisted_spelling() {
        assert_eq!(TunnelDirection::Local.as_str(), "local");
        assert_eq!(TunnelDirection::Remote.as_str(), "remote");
        assert_eq!(TunnelDirection::Dynamic.as_str(), "dynamic");
    }
}
