use rusqlite::types::Value;
use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, text_enum, update_by_id};
use crate::error::Result;
use crate::{CredentialKind, CredentialProfile, Patch, ProfileSettings, RequiredPatch};

/// Values required to create credential metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCredentialProfile {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Authentication material kind.
    pub kind: CredentialKind,
    /// Optional login name.
    pub username: Option<String>,
    /// Optional encrypted-record reference.
    pub vault_record_id: Option<String>,
    /// Optional SNMP version label.
    pub snmp_version: Option<String>,
    /// Optional encrypted SNMP-community record reference.
    pub snmp_community_record_id: Option<String>,
    /// Optional opaque JSON array of automatic commands.
    pub auto_commands: Option<String>,
    /// Optional jump-host metadata reference.
    pub jump_host_id: Option<String>,
    /// Optional saved session used as the default jump hop.
    pub jump_session_id: Option<String>,
    /// Optional OpenSSH user certificate public text.
    pub certificate_public_key: Option<String>,
    /// Connection and terminal fields the profile's sessions inherit.
    pub settings: ProfileSettings,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable credential metadata. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CredentialProfilePatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Replace or retain the authentication material kind.
    pub kind: RequiredPatch<CredentialKind>,
    /// Set, clear, or retain the login name.
    pub username: Patch<String>,
    /// Set, clear, or retain the encrypted-record reference.
    pub vault_record_id: Patch<String>,
    /// Set, clear, or retain the SNMP version label.
    pub snmp_version: Patch<String>,
    /// Set, clear, or retain the encrypted SNMP-community reference.
    pub snmp_community_record_id: Patch<String>,
    /// Set, clear, or retain the opaque automatic-command JSON array.
    pub auto_commands: Patch<String>,
    /// Set, clear, or retain the jump-host reference.
    pub jump_host_id: Patch<String>,
    /// Set, clear, or retain the jump-session reference.
    pub jump_session_id: Patch<String>,
    /// Set, clear, or retain the OpenSSH user certificate public text.
    pub certificate_public_key: Patch<String>,
    /// Replace or retain the connection and terminal fields, all together.
    pub settings: RequiredPatch<ProfileSettings>,
}

/// Repository for non-secret `credential_profiles` metadata.
pub struct CredentialProfileRepository<'connection> {
    connection: &'connection Connection,
}

const COLUMNS: &str = "id, name, kind, username, vault_record_id, snmp_version, \
     snmp_community_record_id, auto_commands, jump_host_id, created_at, updated_at, \
     default_port, keepalive_seconds, connect_timeout_seconds, terminal_theme_id, \
     font_family, font_size, scrollback_lines, local_echo, jump_session_id, \
     certificate_public_key, auto_reconnect, reconnect_delay";

impl<'connection> CredentialProfileRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a credential profile.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewCredentialProfile) -> Result<()> {
        self.connection.execute(
            "INSERT INTO credential_profiles \
             (id, name, kind, username, vault_record_id, snmp_version, \
              snmp_community_record_id, auto_commands, jump_host_id, created_at, updated_at, \
              default_port, keepalive_seconds, connect_timeout_seconds, terminal_theme_id, \
              font_family, font_size, scrollback_lines, local_echo, jump_session_id, \
              certificate_public_key, auto_reconnect, reconnect_delay) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
            params![
                new.id,
                new.name,
                new.kind.as_str(),
                new.username,
                new.vault_record_id,
                new.snmp_version,
                new.snmp_community_record_id,
                new.auto_commands,
                new.jump_host_id,
                new.created_at,
                new.updated_at,
                new.settings.default_port,
                new.settings.keepalive_seconds,
                new.settings.connect_timeout_seconds,
                new.settings.terminal_theme_id,
                new.settings.font_family,
                new.settings.font_size,
                new.settings.scrollback_lines,
                new.settings.local_echo,
                new.jump_session_id,
                new.certificate_public_key,
                new.settings.auto_reconnect,
                new.settings.reconnect_delay
            ],
        )?;
        Ok(())
    }

    /// Fetch a profile by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<CredentialProfile>> {
        let sql = format!("SELECT {COLUMNS} FROM credential_profiles WHERE id = ?1");
        optional(self.connection.query_row(&sql, [id], map_profile))
    }

    /// List profiles by display name.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<CredentialProfile>> {
        let sql = format!("SELECT {COLUMNS} FROM credential_profiles ORDER BY name, id");
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map([], map_profile)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the profile exists.
    /// Any assignment also writes `updated_at`; an all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: CredentialProfilePatch, updated_at: i64) -> Result<bool> {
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
        push_required(
            &mut assignments,
            &mut values,
            "kind = ?",
            patch.kind.map(|kind| kind.as_str().to_owned()),
        );
        nullable!(username);
        nullable!(vault_record_id);
        nullable!(snmp_version);
        nullable!(snmp_community_record_id);
        nullable!(auto_commands);
        nullable!(jump_host_id);
        nullable!(jump_session_id);
        nullable!(certificate_public_key);
        if let RequiredPatch::Set(settings) = patch.settings {
            for (fragment, value) in [
                ("default_port = ?", Value::from(settings.default_port)),
                (
                    "keepalive_seconds = ?",
                    Value::from(settings.keepalive_seconds),
                ),
                (
                    "connect_timeout_seconds = ?",
                    Value::from(settings.connect_timeout_seconds),
                ),
                (
                    "terminal_theme_id = ?",
                    Value::from(settings.terminal_theme_id),
                ),
                ("font_family = ?", Value::from(settings.font_family)),
                ("font_size = ?", Value::from(settings.font_size)),
                (
                    "scrollback_lines = ?",
                    Value::from(settings.scrollback_lines),
                ),
                ("local_echo = ?", Value::from(settings.local_echo)),
                ("auto_reconnect = ?", Value::from(settings.auto_reconnect)),
                ("reconnect_delay = ?", Value::from(settings.reconnect_delay)),
            ] {
                assignments.push(fragment);
                values.push(value);
            }
        }
        update_by_id(
            self.connection,
            "credential_profiles",
            &assignments,
            &mut values,
            id,
            Some(updated_at),
        )
    }

    /// Delete a profile.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "credential_profiles", id)
    }
}

fn map_profile(row: &Row<'_>) -> rusqlite::Result<CredentialProfile> {
    Ok(CredentialProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: text_enum(row, 2, "credential kind", CredentialKind::from_persisted)?,
        username: row.get(3)?,
        vault_record_id: row.get(4)?,
        snmp_version: row.get(5)?,
        snmp_community_record_id: row.get(6)?,
        auto_commands: row.get(7)?,
        jump_host_id: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        settings: ProfileSettings {
            default_port: row.get(11)?,
            keepalive_seconds: row.get(12)?,
            connect_timeout_seconds: row.get(13)?,
            terminal_theme_id: row.get(14)?,
            font_family: row.get(15)?,
            font_size: row.get(16)?,
            scrollback_lines: row.get(17)?,
            local_echo: row.get(18)?,
            auto_reconnect: row.get(21)?,
            reconnect_delay: row.get(22)?,
        },
        jump_session_id: row.get(19)?,
        certificate_public_key: row.get(20)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;
    use crate::{NewJumpHost, NewVaultRecord};

    #[test]
    #[allow(clippy::too_many_lines)]
    fn credential_metadata_round_trip_covers_every_column_and_patch_mode() {
        let store = test_store();
        for id in ["secret-1", "snmp-secret"] {
            store
                .vault_records()
                .create(&NewVaultRecord {
                    id: id.into(),
                    kind: "credential-profile".into(),
                    revision: 1,
                    envelope: vec![1, 2, 3],
                })
                .unwrap();
        }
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
        let repository = store.credential_profiles();
        let original = CredentialProfile {
            id: "credential-1".into(),
            name: "Production".into(),
            kind: CredentialKind::Key,
            username: Some("admin".into()),
            vault_record_id: Some("secret-1".into()),
            snmp_version: Some("v3".into()),
            snmp_community_record_id: Some("snmp-secret".into()),
            auto_commands: Some(r#"["enable","terminal length 0"]"#.into()),
            jump_host_id: Some("jump".into()),
            jump_session_id: None,
            certificate_public_key: Some("ssh-ed25519-cert-v01@openssh.com AAA...".into()),
            settings: ProfileSettings {
                default_port: Some(2222),
                keepalive_seconds: Some(0),
                connect_timeout_seconds: Some(45),
                terminal_theme_id: None,
                font_family: Some("Menlo".into()),
                font_size: Some(13),
                scrollback_lines: Some(5_000),
                local_echo: true,
                auto_reconnect: true,
                reconnect_delay: Some(15),
            },
            created_at: 10,
            updated_at: 11,
        };
        repository
            .create(&NewCredentialProfile {
                id: original.id.clone(),
                name: original.name.clone(),
                kind: original.kind,
                username: original.username.clone(),
                vault_record_id: original.vault_record_id.clone(),
                snmp_version: original.snmp_version.clone(),
                snmp_community_record_id: original.snmp_community_record_id.clone(),
                auto_commands: original.auto_commands.clone(),
                jump_host_id: original.jump_host_id.clone(),
                jump_session_id: original.jump_session_id.clone(),
                certificate_public_key: original.certificate_public_key.clone(),
                settings: original.settings.clone(),
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(
            repository.get("credential-1").unwrap(),
            Some(original.clone())
        );
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            repository
                .update("credential-1", CredentialProfilePatch::default(), 99)
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", CredentialProfilePatch::default(), 99)
                .unwrap()
        );
        assert_eq!(
            repository.get("credential-1").unwrap(),
            Some(original.clone())
        );

        repository
            .update(
                "credential-1",
                CredentialProfilePatch {
                    name: RequiredPatch::Set("Lab".into()),
                    kind: RequiredPatch::Set(CredentialKind::Agent),
                    username: Patch::Clear,
                    vault_record_id: Patch::Clear,
                    snmp_version: Patch::Clear,
                    snmp_community_record_id: Patch::Clear,
                    auto_commands: Patch::Clear,
                    jump_host_id: Patch::Clear,
                    jump_session_id: Patch::Clear,
                    certificate_public_key: Patch::Clear,
                    settings: RequiredPatch::Set(ProfileSettings::default()),
                },
                12,
            )
            .unwrap();
        assert_eq!(
            repository.get("credential-1").unwrap(),
            Some(CredentialProfile {
                name: "Lab".into(),
                kind: CredentialKind::Agent,
                username: None,
                vault_record_id: None,
                snmp_version: None,
                snmp_community_record_id: None,
                auto_commands: None,
                jump_host_id: None,
                jump_session_id: None,
                certificate_public_key: None,
                settings: ProfileSettings::default(),
                updated_at: 12,
                ..original.clone()
            })
        );

        repository
            .update(
                "credential-1",
                CredentialProfilePatch {
                    name: RequiredPatch::Keep,
                    kind: RequiredPatch::Set(CredentialKind::Certificate),
                    username: Patch::Set("operator".into()),
                    vault_record_id: Patch::Set("secret-1".into()),
                    snmp_version: Patch::Set("v2c".into()),
                    snmp_community_record_id: Patch::Set("snmp-secret".into()),
                    auto_commands: Patch::Set(r#"["show version"]"#.into()),
                    jump_host_id: Patch::Set("jump".into()),
                    jump_session_id: Patch::Keep,
                    certificate_public_key: Patch::Set(
                        "ssh-ed25519-cert-v01@openssh.com AAA...".into(),
                    ),
                    settings: RequiredPatch::Set(original.settings.clone()),
                },
                13,
            )
            .unwrap();
        assert_eq!(
            repository.get("credential-1").unwrap(),
            Some(CredentialProfile {
                name: "Lab".into(),
                kind: CredentialKind::Certificate,
                username: Some("operator".into()),
                vault_record_id: Some("secret-1".into()),
                snmp_version: Some("v2c".into()),
                snmp_community_record_id: Some("snmp-secret".into()),
                auto_commands: Some(r#"["show version"]"#.into()),
                jump_host_id: Some("jump".into()),
                jump_session_id: None,
                certificate_public_key: Some("ssh-ed25519-cert-v01@openssh.com AAA...".into()),
                updated_at: 13,
                ..original
            })
        );
        assert!(repository.delete("credential-1").unwrap());
    }

    #[test]
    fn every_credential_kind_has_its_exact_persisted_spelling() {
        assert_eq!(CredentialKind::Password.as_str(), "password");
        assert_eq!(CredentialKind::Key.as_str(), "key");
        assert_eq!(CredentialKind::Agent.as_str(), "agent");
        assert_eq!(CredentialKind::Certificate.as_str(), "certificate");
    }
}
