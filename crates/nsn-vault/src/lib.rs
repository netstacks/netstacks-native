//! Vault format, key hierarchy, keychain integration, and legacy import.
//!
//! The vault implements `docs/03` §2.1 to §2.4: a master password (Argon2id)
//! or an optional device key in the OS keychain unwraps a random vault data key
//! (VDK), and per-record keys derived from the VDK encrypt each value with
//! XChaCha20-Poly1305. Every public operation is async and runs Argon2 and
//! SQLite on the blocking pool.

#![forbid(unsafe_code)]

mod crypto;
mod envelope;
mod error;
mod keychain;
mod old_format;
mod password;
mod throttle;
mod vault;

pub use crypto::KdfParams;
pub use error::{Result, VaultError, WeakPassword};
pub use keychain::{Keychain, KeychainError, OsKeychain};
pub use old_format::{OldVault, OldVaultError};
pub use vault::{DeviceKeyAvailability, RecordInfo, RecordKind, SharedStore, Vault, VaultStatus};

#[cfg(test)]
mod tests;
