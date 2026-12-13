//! Decrypting the old database's secrets (`docs/11` M2-T17).
//!
//! This runs on the blocking pool. Every decrypted value goes straight into a
//! [`Secret`]; none is formatted, logged or kept in an error. An error here says
//! which row could not be read, never why, because the reason of a JSON error
//! can quote the text.

use std::collections::HashMap;

use nsn_core::Secret;
use nsn_store::OldDatabase;
use nsn_vault::OldVault;
use serde::Deserialize;
use zeroize::Zeroize;

/// What the old app stored as a login: `{password, key_passphrase, snmp_communities}`.
/// It has no `Debug`, so it cannot be printed by accident.
#[derive(Deserialize)]
struct StoredLogin {
    password: Option<String>,
    key_passphrase: Option<String>,
    snmp_communities: Option<Vec<String>>,
}

/// A decrypted login of a credential profile or a session.
#[derive(Default)]
pub(super) struct Login {
    /// The password.
    pub(super) password: Option<Secret<String>>,
    /// The passphrase of a private key.
    pub(super) passphrase: Option<Secret<String>>,
    /// The SNMP communities as a JSON array of strings.
    pub(super) snmp_communities: Option<Secret<String>>,
}

/// Every secret of the old database, decrypted.
#[derive(Default)]
pub(super) struct Secrets {
    /// By credential profile id.
    pub(super) profiles: HashMap<String, Login>,
    /// By session id: a login of the session's own.
    pub(super) sessions: HashMap<String, Login>,
    /// API keys, by key type.
    pub(super) api_keys: HashMap<String, Secret<String>>,
    /// Secret mapped-key commands, by mapped key id.
    pub(super) mapped_keys: HashMap<String, Secret<String>>,
}

fn non_empty(text: Option<String>) -> Option<Secret<String>> {
    text.filter(|text| !text.is_empty()).map(Secret::new)
}

fn login(old: &mut OldVault, blob: &[u8]) -> Option<Login> {
    let plain = old.decrypt(blob).ok()?;
    let stored: StoredLogin = serde_json::from_slice(plain.expose_secret()).ok()?;
    let snmp = stored.snmp_communities.map(|mut list| {
        list.retain(|community| !community.is_empty());
        let json = serde_json::to_string(&list).ok();
        for community in &mut list {
            community.zeroize();
        }
        json
    });
    Some(Login {
        password: non_empty(stored.password),
        passphrase: non_empty(stored.key_passphrase),
        snmp_communities: snmp.flatten().filter(|json| json != "[]").map(Secret::new),
    })
}

/// Decrypt every secret of `database` with `old`. A row that does not decrypt
/// is left out and named in the second value, by its table and owner.
pub(super) fn decrypt(old: &mut OldVault, database: &OldDatabase) -> (Secrets, Vec<String>) {
    let mut secrets = Secrets::default();
    let mut warnings = Vec::new();
    let profile_names: HashMap<&str, &str> = database
        .profiles
        .iter()
        .map(|profile| (profile.id.as_str(), profile.name.as_str()))
        .collect();
    let session_names: HashMap<&str, &str> = database
        .sessions
        .iter()
        .map(|session| (session.id.as_str(), session.name.as_str()))
        .collect();
    for (blobs, name, names, into) in [
        (
            &database.profile_credentials,
            "credential profile",
            &profile_names,
            &mut secrets.profiles,
        ),
        (
            &database.credentials,
            "session",
            &session_names,
            &mut secrets.sessions,
        ),
    ] {
        for row in blobs {
            match login(old, &row.blob) {
                Some(found) => {
                    into.insert(row.owner.clone(), found);
                }
                None => warnings.push(format!(
                    "The saved login of {name} '{}' could not be decrypted and was left out",
                    names
                        .get(row.owner.as_str())
                        .copied()
                        .unwrap_or(row.owner.as_str())
                )),
            }
        }
    }
    for row in &database.api_keys {
        match old.decrypt_text(&row.blob) {
            Ok(key) => {
                secrets.api_keys.insert(row.owner.clone(), key);
            }
            Err(_) => warnings.push(format!(
                "The API key {} could not be decrypted and was left out",
                row.owner
            )),
        }
    }
    for key in &database.mapped_keys {
        let Some(blob) = key.command_encrypted.as_ref().filter(|_| key.is_secret) else {
            continue;
        };
        match old.decrypt_text(blob) {
            Ok(command) => {
                secrets.mapped_keys.insert(key.id.clone(), command);
            }
            Err(_) => warnings.push(format!(
                "The secret command of mapped key {} could not be decrypted and was left out",
                key.key_combo
            )),
        }
    }
    (secrets, warnings)
}
