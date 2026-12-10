use rusqlite::types::Value;
use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, text_enum, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// The direction of a port forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelDirection {
    /// Listen locally and forward through the remote endpoint.
    Local,
    /// Listen remotely and forward to the local client.
    Remote,
    /// A dynamic SOCKS forward.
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

    fn parse(value: &str) -> Option<Self> {
        match value {
            "local" => Some(Self::Local),
            "remote" => Some(Self::Remote),
            "dynamic" => Some(Self::Dynamic),
            _ => None,
        }
    }
}

impl From<TunnelDirection> for Value {
    fn from(direction: TunnelDirection) -> Self {
        Self::Text(direction.as_str().to_owned())
    }
}

/// A local, remote, or dynamic port-forward definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tunnel {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Owning saved session.
    pub session_id: String,
    /// Direction: `local`, `remote`, or `dynamic`.
    pub direction: TunnelDirection,
    /// Listening interface or remote bind address.
    pub listen_host: String,
    /// Listening or remote bind port.
    pub listen_port: i64,
    /// Target host, absent for dynamic forwards.
    pub target_host: Option<String>,
    /// Target port, absent for dynamic forwards.
    pub target_port: Option<i64>,
    /// Whether the session should establish this forward.
    pub enabled: bool,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a tunnel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTunnel {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Owning saved-session identifier.
    pub session_id: String,
    /// Direction string.
    pub direction: TunnelDirection,
    /// Listening interface or remote bind address.
    pub listen_host: String,
    /// Listening or remote bind port.
    pub listen_port: i64,
    /// Optional target host.
    pub target_host: Option<String>,
    /// Optional target port.
    pub target_port: Option<i64>,
    /// Enabled state.
    pub enabled: bool,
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
    /// Replace or retain the owning saved session.
    pub session_id: RequiredPatch<String>,
    /// Replace or retain the direction.
    pub direction: RequiredPatch<TunnelDirection>,
    /// Replace or retain the listen host.
    pub listen_host: RequiredPatch<String>,
    /// Replace or retain the listen port.
    pub listen_port: RequiredPatch<i64>,
    /// Set, clear, or retain the target host.
    pub target_host: Patch<String>,
    /// Set, clear, or retain the target port.
    pub target_port: Patch<i64>,
    /// Replace or retain the enabled state.
    pub enabled: RequiredPatch<bool>,
}

/// Repository for `tunnels`.
pub struct TunnelRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> TunnelRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a tunnel.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewTunnel) -> Result<()> {
        self.connection.execute(
            "INSERT INTO tunnels \
             (id, name, session_id, direction, listen_host, listen_port, target_host, \
              target_port, enabled, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                new.id,
                new.name,
                new.session_id,
                new.direction.as_str(),
                new.listen_host,
                new.listen_port,
                new.target_host,
                new.target_port,
                new.enabled,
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
        optional(self.connection.query_row(
            "SELECT id, name, session_id, direction, listen_host, listen_port, target_host, \
                    target_port, enabled, created_at, updated_at FROM tunnels WHERE id = ?1",
            [id],
            map_tunnel,
        ))
    }

    /// List tunnels by session and display name.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<Tunnel>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, session_id, direction, listen_host, listen_port, target_host, \
                    target_port, enabled, created_at, updated_at \
             FROM tunnels ORDER BY session_id, name, id",
        )?;
        let rows = statement.query_map([], map_tunnel)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the tunnel exists.
    /// Any assignment also writes `updated_at`; an all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: TunnelPatch, updated_at: i64) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "name = ?", patch.name);
        push_required(
            &mut assignments,
            &mut values,
            "session_id = ?",
            patch.session_id,
        );
        push_required(
            &mut assignments,
            &mut values,
            "direction = ?",
            patch.direction,
        );
        push_required(
            &mut assignments,
            &mut values,
            "listen_host = ?",
            patch.listen_host,
        );
        push_required(
            &mut assignments,
            &mut values,
            "listen_port = ?",
            patch.listen_port,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "target_host = ?",
            "target_host = NULL",
            patch.target_host,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "target_port = ?",
            "target_port = NULL",
            patch.target_port,
        );
        push_required(&mut assignments, &mut values, "enabled = ?", patch.enabled);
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
        direction: text_enum(row, 3, "tunnel direction", TunnelDirection::parse)?,
        listen_host: row.get(4)?,
        listen_port: row.get(5)?,
        target_host: row.get(6)?,
        target_port: row.get(7)?,
        enabled: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;
    use crate::{NewSavedSession, Osc52Policy, SessionProtocol};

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
                terminal_theme_id: None,
                font_family: None,
                font_size: None,
                scrollback_lines: Some(1000),
                local_echo: false,
                auto_reconnect: false,
                console_host: None,
                console_port: None,
                console_wake_delay_ms: None,
                serial_device: None,
                serial_baud_rate: None,
                serial_parity: None,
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
    fn tunnel_round_trip_and_set_clear_keep() {
        let store = test_store();
        create_session(&store, "session-1");
        create_session(&store, "session-2");
        let repository = store.tunnels();
        let original = Tunnel {
            id: "tunnel-1".into(),
            name: "Web".into(),
            session_id: "session-1".into(),
            direction: TunnelDirection::Local,
            listen_host: "127.0.0.1".into(),
            listen_port: 8080,
            target_host: Some("10.0.0.1".into()),
            target_port: Some(80),
            enabled: true,
            created_at: 10,
            updated_at: 11,
        };
        repository
            .create(&NewTunnel {
                id: original.id.clone(),
                name: original.name.clone(),
                session_id: original.session_id.clone(),
                direction: original.direction,
                listen_host: original.listen_host.clone(),
                listen_port: original.listen_port,
                target_host: original.target_host.clone(),
                target_port: original.target_port,
                enabled: original.enabled,
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(repository.get("tunnel-1").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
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
                    session_id: RequiredPatch::Set("session-2".into()),
                    direction: RequiredPatch::Set(TunnelDirection::Dynamic),
                    listen_host: RequiredPatch::Set("::1".into()),
                    listen_port: RequiredPatch::Set(1080),
                    target_host: Patch::Clear,
                    target_port: Patch::Clear,
                    enabled: RequiredPatch::Set(false),
                },
                12,
            )
            .unwrap();
        assert_eq!(
            repository.get("tunnel-1").unwrap(),
            Some(Tunnel {
                name: "SOCKS".into(),
                session_id: "session-2".into(),
                direction: TunnelDirection::Dynamic,
                listen_host: "::1".into(),
                listen_port: 1080,
                target_host: None,
                target_port: None,
                enabled: false,
                updated_at: 12,
                ..original.clone()
            })
        );

        repository
            .update(
                "tunnel-1",
                TunnelPatch {
                    name: RequiredPatch::Keep,
                    session_id: RequiredPatch::Keep,
                    direction: RequiredPatch::Keep,
                    listen_host: RequiredPatch::Keep,
                    listen_port: RequiredPatch::Keep,
                    target_host: Patch::Set("target".into()),
                    target_port: Patch::Set(443),
                    enabled: RequiredPatch::Keep,
                },
                13,
            )
            .unwrap();
        let changed = repository.get("tunnel-1").unwrap().unwrap();
        assert_eq!(changed.target_host, Some("target".into()));
        assert_eq!(changed.target_port, Some(443));
        assert_eq!(changed.updated_at, 13);
        assert!(repository.delete("tunnel-1").unwrap());
    }

    #[test]
    fn every_tunnel_direction_has_its_exact_persisted_spelling() {
        assert_eq!(TunnelDirection::Local.as_str(), "local");
        assert_eq!(TunnelDirection::Remote.as_str(), "remote");
        assert_eq!(TunnelDirection::Dynamic.as_str(), "dynamic");
    }
}
