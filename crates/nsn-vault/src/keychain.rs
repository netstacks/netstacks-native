//! The OS keychain behind a small trait, so tests use an in-memory fake.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use keyring_core::{CredentialStore, Entry};
use nsn_core::Secret;

/// The keychain service name every vault item is filed under.
const SERVICE: &str = "netstacks-native";

/// How long a keychain call may take before it is reported unavailable.
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// Why a keychain call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeychainError {
    /// No keychain can be reached on this machine (for example Linux without a
    /// Secret Service). The reason is safe to show.
    Unavailable(String),
    /// The keychain is reachable but the call failed. The reason is safe to show.
    Failed(String),
}

/// A place that keeps small named secrets outside the vault file.
///
/// Calls block; the vault runs them on the blocking pool under a timeout.
pub trait Keychain: Send + Sync + 'static {
    /// Check that the keychain can be used at all.
    ///
    /// # Errors
    /// [`KeychainError::Unavailable`] when no keychain is reachable.
    fn probe(&self) -> Result<(), KeychainError>;

    /// Read the secret filed under `id`, or `None` when there is none.
    ///
    /// # Errors
    /// A [`KeychainError`] when the keychain cannot be read.
    fn get(&self, id: &str) -> Result<Option<Secret<Vec<u8>>>, KeychainError>;

    /// Store `value` under `id`, replacing any previous value.
    ///
    /// # Errors
    /// A [`KeychainError`] when the keychain cannot be written.
    fn set(&self, id: &str, value: &Secret<Vec<u8>>) -> Result<(), KeychainError>;

    /// Remove the secret under `id`. Removing a missing item succeeds.
    ///
    /// # Errors
    /// A [`KeychainError`] when the keychain cannot be written.
    fn delete(&self, id: &str) -> Result<(), KeychainError>;
}

/// The platform keychain: macOS Keychain, Windows Credential Manager, or the
/// Linux Secret Service, through `keyring-core`.
#[derive(Default)]
pub struct OsKeychain {
    store: Mutex<Option<Arc<CredentialStore>>>,
}

impl OsKeychain {
    /// A handle that connects to the platform keychain on first use.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The connected store. Only a successful connection is kept, so a Secret
    /// Service that starts later is found by the next call.
    fn store(&self) -> Result<Arc<CredentialStore>, KeychainError> {
        let mut slot = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(store) = slot.as_ref() {
            return Ok(Arc::clone(store));
        }
        let store = open_platform_store()?;
        *slot = Some(Arc::clone(&store));
        Ok(store)
    }

    fn entry(&self, id: &str) -> Result<Entry, KeychainError> {
        Entry::new_in_store(&self.store()?, SERVICE, id).map_err(|error| failed(&error))
    }
}

#[cfg(target_os = "linux")]
fn open_platform_store() -> Result<Arc<CredentialStore>, KeychainError> {
    match zbus_secret_service_keyring_store::Store::new() {
        Ok(store) => Ok(store),
        Err(error) => Err(KeychainError::Unavailable(format!(
            "no Secret Service is reachable ({error})"
        ))),
    }
}

#[cfg(target_os = "macos")]
fn open_platform_store() -> Result<Arc<CredentialStore>, KeychainError> {
    apple_native_keyring_store::keychain::Store::new()
        .map(|store| -> Arc<CredentialStore> { store })
        .map_err(|error| {
            KeychainError::Unavailable(format!("the Keychain cannot be opened ({error})"))
        })
}

#[cfg(target_os = "windows")]
fn open_platform_store() -> Result<Arc<CredentialStore>, KeychainError> {
    windows_native_keyring_store::Store::new()
        .map(|store| -> Arc<CredentialStore> { store })
        .map_err(|error| {
            KeychainError::Unavailable(format!("Credential Manager cannot be opened ({error})"))
        })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn open_platform_store() -> Result<Arc<CredentialStore>, KeychainError> {
    Err(KeychainError::Unavailable(
        "this platform has no supported keychain".into(),
    ))
}

fn failed(error: &keyring_core::Error) -> KeychainError {
    match error {
        keyring_core::Error::NoStorageAccess(_) => {
            KeychainError::Unavailable("the keychain is locked or access was denied".into())
        }
        keyring_core::Error::NoDefaultStore => {
            KeychainError::Unavailable("no keychain store is configured".into())
        }
        _ => KeychainError::Failed("the keychain rejected the request".into()),
    }
}

impl Keychain for OsKeychain {
    fn probe(&self) -> Result<(), KeychainError> {
        self.store().map(|_| ())
    }

    fn get(&self, id: &str) -> Result<Option<Secret<Vec<u8>>>, KeychainError> {
        match self.entry(id)?.get_secret() {
            Ok(bytes) => Ok(Some(Secret::new(bytes))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(error) => Err(failed(&error)),
        }
    }

    fn set(&self, id: &str, value: &Secret<Vec<u8>>) -> Result<(), KeychainError> {
        self.entry(id)?
            .set_secret(value.expose_secret())
            .map_err(|error| failed(&error))
    }

    fn delete(&self, id: &str) -> Result<(), KeychainError> {
        match self.entry(id)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(error) => Err(failed(&error)),
        }
    }
}
