use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// A controller sign-in profile containing no password, token, cookie, or key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerProfile {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Name displayed in the sidebar and sign-in modal.
    pub display_name: String,
    /// HTTPS controller base URL.
    pub url: String,
    /// Active organization slug used for expected-organization checks.
    pub organization_slug: String,
    /// Sign-in account name.
    pub username: String,
    /// Optional explicit SHA-256 certificate pin.
    pub pinned_certificate_fingerprint: Option<String>,
    /// Last successful sign-in timestamp, or `None` if never signed in.
    pub last_signed_in: Option<i64>,
}

/// Values required to create a controller profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewControllerProfile {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub display_name: String,
    /// HTTPS controller base URL.
    pub url: String,
    /// Active organization slug.
    pub organization_slug: String,
    /// Sign-in account name.
    pub username: String,
    /// Optional SHA-256 certificate pin.
    pub pinned_certificate_fingerprint: Option<String>,
    /// Optional last successful sign-in timestamp.
    pub last_signed_in: Option<i64>,
}

/// Mutable controller-profile fields. An all-`Keep` patch performs no write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ControllerProfilePatch {
    /// Replace or retain the display name.
    pub display_name: RequiredPatch<String>,
    /// Replace or retain the HTTPS URL.
    pub url: RequiredPatch<String>,
    /// Replace or retain the organization slug.
    pub organization_slug: RequiredPatch<String>,
    /// Replace or retain the sign-in account name.
    pub username: RequiredPatch<String>,
    /// Set, clear, or retain the certificate pin.
    pub pinned_certificate_fingerprint: Patch<String>,
    /// Set, clear, or retain the last sign-in timestamp.
    pub last_signed_in: Patch<i64>,
}

/// Repository for non-secret `controller_profiles` rows.
pub struct ControllerProfileRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> ControllerProfileRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a controller profile.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewControllerProfile) -> Result<()> {
        self.connection.execute(
            "INSERT INTO controller_profiles \
             (id, display_name, url, organization_slug, username, \
              pinned_certificate_fingerprint, last_signed_in) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                new.id,
                new.display_name,
                new.url,
                new.organization_slug,
                new.username,
                new.pinned_certificate_fingerprint,
                new.last_signed_in
            ],
        )?;
        Ok(())
    }

    /// Fetch a profile by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<ControllerProfile>> {
        optional(self.connection.query_row(
            "SELECT id, display_name, url, organization_slug, username, \
                    pinned_certificate_fingerprint, last_signed_in \
             FROM controller_profiles WHERE id = ?1",
            [id],
            map_profile,
        ))
    }

    /// List profiles by display name.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<ControllerProfile>> {
        let mut statement = self.connection.prepare(
            "SELECT id, display_name, url, organization_slug, username, \
                    pinned_certificate_fingerprint, last_signed_in \
             FROM controller_profiles ORDER BY display_name, id",
        )?;
        let rows = statement.query_map([], map_profile)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the profile exists.
    /// An all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: ControllerProfilePatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(
            &mut assignments,
            &mut values,
            "display_name = ?",
            patch.display_name,
        );
        push_required(&mut assignments, &mut values, "url = ?", patch.url);
        push_required(
            &mut assignments,
            &mut values,
            "organization_slug = ?",
            patch.organization_slug,
        );
        push_required(
            &mut assignments,
            &mut values,
            "username = ?",
            patch.username,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "pinned_certificate_fingerprint = ?",
            "pinned_certificate_fingerprint = NULL",
            patch.pinned_certificate_fingerprint,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "last_signed_in = ?",
            "last_signed_in = NULL",
            patch.last_signed_in,
        );
        update_by_id(
            self.connection,
            "controller_profiles",
            &assignments,
            &mut values,
            id,
            None,
        )
    }

    /// Delete a controller profile. No authentication material is persisted here.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "controller_profiles", id)
    }
}

fn map_profile(row: &Row<'_>) -> rusqlite::Result<ControllerProfile> {
    Ok(ControllerProfile {
        id: row.get(0)?,
        display_name: row.get(1)?,
        url: row.get(2)?,
        organization_slug: row.get(3)?,
        username: row.get(4)?,
        pinned_certificate_fingerprint: row.get(5)?,
        last_signed_in: row.get(6)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    #[test]
    fn controller_profile_round_trip_and_set_clear_keep() {
        let store = test_store();
        let repository = store.controller_profiles();
        let original = ControllerProfile {
            id: "controller-1".into(),
            display_name: "Production".into(),
            url: "https://controller.example.com".into(),
            organization_slug: "networking".into(),
            username: "alice".into(),
            pinned_certificate_fingerprint: Some("ab:cd".into()),
            last_signed_in: Some(100),
        };
        repository
            .create(&NewControllerProfile {
                id: original.id.clone(),
                display_name: original.display_name.clone(),
                url: original.url.clone(),
                organization_slug: original.organization_slug.clone(),
                username: original.username.clone(),
                pinned_certificate_fingerprint: original.pinned_certificate_fingerprint.clone(),
                last_signed_in: original.last_signed_in,
            })
            .unwrap();
        assert_eq!(
            repository.get("controller-1").unwrap(),
            Some(original.clone())
        );
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            repository
                .update("controller-1", ControllerProfilePatch::default())
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", ControllerProfilePatch::default())
                .unwrap()
        );
        assert_eq!(
            repository.get("controller-1").unwrap(),
            Some(original.clone())
        );

        repository
            .update(
                "controller-1",
                ControllerProfilePatch {
                    display_name: RequiredPatch::Set("Lab".into()),
                    url: RequiredPatch::Set("https://lab.example.com".into()),
                    organization_slug: RequiredPatch::Set("lab".into()),
                    username: RequiredPatch::Set("bob".into()),
                    pinned_certificate_fingerprint: Patch::Clear,
                    last_signed_in: Patch::Clear,
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("controller-1").unwrap(),
            Some(ControllerProfile {
                display_name: "Lab".into(),
                url: "https://lab.example.com".into(),
                organization_slug: "lab".into(),
                username: "bob".into(),
                pinned_certificate_fingerprint: None,
                last_signed_in: None,
                ..original.clone()
            })
        );

        repository
            .update(
                "controller-1",
                ControllerProfilePatch {
                    display_name: RequiredPatch::Keep,
                    url: RequiredPatch::Keep,
                    organization_slug: RequiredPatch::Keep,
                    username: RequiredPatch::Keep,
                    pinned_certificate_fingerprint: Patch::Set("12:34".into()),
                    last_signed_in: Patch::Set(200),
                },
            )
            .unwrap();
        let changed = repository.get("controller-1").unwrap().unwrap();
        assert_eq!(changed.pinned_certificate_fingerprint, Some("12:34".into()));
        assert_eq!(changed.last_signed_in, Some(200));
        assert_eq!(changed.display_name, "Lab");
        assert!(repository.delete("controller-1").unwrap());
    }
}
