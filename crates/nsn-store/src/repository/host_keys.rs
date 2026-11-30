use rusqlite::types::Type;
use rusqlite::{Connection, Row, params, params_from_iter};

use super::{optional, push_required};
use crate::RequiredPatch;
use crate::error::Result;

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

    fn parse(value: &str) -> Option<Self> {
        match value {
            "first-use" => Some(Self::FirstUse),
            "pinned" => Some(Self::Pinned),
            "imported" => Some(Self::Imported),
            "controller" => Some(Self::Controller),
            _ => None,
        }
    }
}

/// One SSH host key. Multiple algorithms and fingerprints may coexist per endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKey {
    /// Lower-cased DNS name or IP literal, with names and IP literals kept distinct.
    pub endpoint_host: String,
    /// SSH TCP port.
    pub endpoint_port: i64,
    /// SSH public-key algorithm name.
    pub key_type: String,
    /// Encoded SSH public-key bytes.
    pub public_key: Vec<u8>,
    /// SHA-256 fingerprint used for display and stable identity.
    pub fingerprint_sha256: String,
    /// First observation timestamp.
    pub first_seen: i64,
    /// Most recent observation timestamp.
    pub last_seen: i64,
    /// Trust provenance.
    pub source: HostKeySource,
}

/// Values required to trust a host key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewHostKey {
    /// Endpoint name or IP literal; it is lower-cased before storage.
    pub endpoint_host: String,
    /// SSH TCP port.
    pub endpoint_port: i64,
    /// SSH public-key algorithm name.
    pub key_type: String,
    /// Encoded SSH public-key bytes.
    pub public_key: Vec<u8>,
    /// SHA-256 fingerprint.
    pub fingerprint_sha256: String,
    /// First observation timestamp.
    pub first_seen: i64,
    /// Most recent observation timestamp.
    pub last_seen: i64,
    /// Trust provenance.
    pub source: HostKeySource,
}

/// Mutable host-key observation fields. Key identity and first-seen time are immutable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostKeyPatch {
    /// Replace or retain the last observation timestamp.
    pub last_seen: RequiredPatch<i64>,
    /// Replace or retain the trust provenance.
    pub source: RequiredPatch<HostKeySource>,
}

/// Repository for trusted `host_keys`.
pub struct HostKeyRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> HostKeyRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a host key, normalizing its endpoint host to lower case.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewHostKey) -> Result<()> {
        self.connection.execute(
            "INSERT INTO host_keys \
             (endpoint_host, endpoint_port, key_type, public_key, fingerprint_sha256, \
              first_seen, last_seen, source) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                new.endpoint_host.to_lowercase(),
                new.endpoint_port,
                new.key_type,
                new.public_key,
                new.fingerprint_sha256,
                new.first_seen,
                new.last_seen,
                new.source.as_str()
            ],
        )?;
        Ok(())
    }

    /// Fetch one key by its endpoint, algorithm, and fingerprint.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(
        &self,
        endpoint_host: &str,
        endpoint_port: i64,
        key_type: &str,
        fingerprint_sha256: &str,
    ) -> Result<Option<HostKey>> {
        optional(self.connection.query_row(
            "SELECT endpoint_host, endpoint_port, key_type, public_key, fingerprint_sha256, \
                    first_seen, last_seen, source \
             FROM host_keys \
             WHERE endpoint_host = ?1 AND endpoint_port = ?2 AND key_type = ?3 \
               AND fingerprint_sha256 = ?4",
            params![
                endpoint_host.to_lowercase(),
                endpoint_port,
                key_type,
                fingerprint_sha256
            ],
            map_host_key,
        ))
    }

    /// List every key type and fingerprint for an endpoint using lower-case lookup.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list_for_endpoint(
        &self,
        endpoint_host: &str,
        endpoint_port: i64,
    ) -> Result<Vec<HostKey>> {
        let mut statement = self.connection.prepare(
            "SELECT endpoint_host, endpoint_port, key_type, public_key, fingerprint_sha256, \
                    first_seen, last_seen, source \
             FROM host_keys WHERE endpoint_host = ?1 AND endpoint_port = ?2 \
             ORDER BY key_type, fingerprint_sha256",
        )?;
        let rows = statement.query_map(
            params![endpoint_host.to_lowercase(), endpoint_port],
            map_host_key,
        )?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// List all trusted keys in endpoint order.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<HostKey>> {
        let mut statement = self.connection.prepare(
            "SELECT endpoint_host, endpoint_port, key_type, public_key, fingerprint_sha256, \
                    first_seen, last_seen, source FROM host_keys \
             ORDER BY endpoint_host, endpoint_port, key_type, fingerprint_sha256",
        )?;
        let rows = statement.query_map([], map_host_key)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the composite key exists.
    /// An all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(
        &self,
        endpoint_host: &str,
        endpoint_port: i64,
        key_type: &str,
        fingerprint_sha256: &str,
        patch: HostKeyPatch,
    ) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(
            &mut assignments,
            &mut values,
            "last_seen = ?",
            patch.last_seen,
        );
        if let RequiredPatch::Set(source) = patch.source {
            assignments.push("source = ?");
            values.push(rusqlite::types::Value::Text(source.as_str().to_owned()));
        }
        if assignments.is_empty() {
            return Ok(optional(self.connection.query_row(
                "SELECT 1 FROM host_keys \
                 WHERE endpoint_host = ?1 AND endpoint_port = ?2 AND key_type = ?3 \
                   AND fingerprint_sha256 = ?4",
                params![
                    endpoint_host.to_lowercase(),
                    endpoint_port,
                    key_type,
                    fingerprint_sha256
                ],
                |_| Ok(()),
            ))?
            .is_some());
        }
        let sql = format!(
            "UPDATE host_keys SET {} WHERE endpoint_host = ? AND endpoint_port = ? \
             AND key_type = ? AND fingerprint_sha256 = ?",
            assignments.join(", ")
        );
        values.extend([
            rusqlite::types::Value::Text(endpoint_host.to_lowercase()),
            rusqlite::types::Value::Integer(endpoint_port),
            rusqlite::types::Value::Text(key_type.to_owned()),
            rusqlite::types::Value::Text(fingerprint_sha256.to_owned()),
        ]);
        Ok(self
            .connection
            .execute(&sql, params_from_iter(values.iter()))?
            > 0)
    }

    /// Delete one trusted key, returning whether it existed.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(
        &self,
        endpoint_host: &str,
        endpoint_port: i64,
        key_type: &str,
        fingerprint_sha256: &str,
    ) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM host_keys WHERE endpoint_host = ?1 AND endpoint_port = ?2 \
             AND key_type = ?3 AND fingerprint_sha256 = ?4",
            params![
                endpoint_host.to_lowercase(),
                endpoint_port,
                key_type,
                fingerprint_sha256
            ],
        )? > 0)
    }
}

fn map_host_key(row: &Row<'_>) -> rusqlite::Result<HostKey> {
    let source_text: String = row.get(7)?;
    let source = HostKeySource::parse(&source_text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            7,
            Type::Text,
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown host-key source {source_text}"),
            )
            .into(),
        )
    })?;
    Ok(HostKey {
        endpoint_host: row.get(0)?,
        endpoint_port: row.get(1)?,
        key_type: row.get(2)?,
        public_key: row.get(3)?,
        fingerprint_sha256: row.get(4)?,
        first_seen: row.get(5)?,
        last_seen: row.get(6)?,
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    fn new_key(key_type: &str, fingerprint: &str, source: HostKeySource) -> NewHostKey {
        NewHostKey {
            endpoint_host: "Core.Example.COM".into(),
            endpoint_port: 22,
            key_type: key_type.into(),
            public_key: vec![0, 1, 255],
            fingerprint_sha256: fingerprint.into(),
            first_seen: 10,
            last_seen: 11,
            source,
        }
    }

    #[test]
    fn host_keys_round_trip_normalize_lookup_and_allow_multiple_types() {
        let store = test_store();
        let repository = store.host_keys();
        repository
            .create(&new_key(
                "ssh-ed25519",
                "SHA256:one",
                HostKeySource::FirstUse,
            ))
            .unwrap();
        repository
            .create(&new_key(
                "rsa-sha2-256",
                "SHA256:two",
                HostKeySource::Controller,
            ))
            .unwrap();

        let keys = repository
            .list_for_endpoint("CORE.EXAMPLE.COM", 22)
            .unwrap();
        assert_eq!(keys.len(), 2);
        assert!(
            keys.iter()
                .all(|key| key.endpoint_host == "core.example.com")
        );
        assert!(keys.iter().any(|key| key.key_type == "ssh-ed25519"));
        assert!(keys.iter().any(|key| key.key_type == "rsa-sha2-256"));
        assert_eq!(repository.list().unwrap(), keys);

        let original = repository
            .get("CORE.EXAMPLE.COM", 22, "ssh-ed25519", "SHA256:one")
            .unwrap()
            .unwrap();
        assert_eq!(original.public_key, vec![0, 1, 255]);
        assert_eq!(original.first_seen, 10);
        assert_eq!(original.last_seen, 11);
        assert_eq!(original.source, HostKeySource::FirstUse);

        assert!(
            repository
                .update(
                    "CORE.EXAMPLE.COM",
                    22,
                    "ssh-ed25519",
                    "SHA256:one",
                    HostKeyPatch::default(),
                )
                .unwrap()
        );
        assert!(
            !repository
                .update(
                    "core.example.com",
                    22,
                    "ssh-ed25519",
                    "SHA256:missing",
                    HostKeyPatch::default(),
                )
                .unwrap()
        );
        assert_eq!(
            repository
                .get("core.example.com", 22, "ssh-ed25519", "SHA256:one")
                .unwrap(),
            Some(original)
        );

        repository
            .update(
                "CORE.EXAMPLE.COM",
                22,
                "ssh-ed25519",
                "SHA256:one",
                HostKeyPatch {
                    last_seen: RequiredPatch::Set(12),
                    source: RequiredPatch::Set(HostKeySource::Pinned),
                },
            )
            .unwrap();
        let changed = repository
            .get("core.example.com", 22, "ssh-ed25519", "SHA256:one")
            .unwrap()
            .unwrap();
        assert_eq!(changed.last_seen, 12);
        assert_eq!(changed.source, HostKeySource::Pinned);
        assert!(
            repository
                .delete("CORE.EXAMPLE.COM", 22, "ssh-ed25519", "SHA256:one")
                .unwrap()
        );
        assert_eq!(
            repository
                .list_for_endpoint("core.example.com", 22)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn every_host_key_source_has_its_exact_persisted_spelling() {
        assert_eq!(HostKeySource::FirstUse.as_str(), "first-use");
        assert_eq!(HostKeySource::Pinned.as_str(), "pinned");
        assert_eq!(HostKeySource::Imported.as_str(), "imported");
        assert_eq!(HostKeySource::Controller.as_str(), "controller");
    }
}
