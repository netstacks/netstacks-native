//! Vault errors. No variant carries secret material.

use nsn_core::{Acted, NextAction, Page, UserFacing};
use nsn_store::StoreError;
use thiserror::Error;

/// Why a master password was refused at creation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeakPassword {
    /// Fewer than 12 characters.
    TooShort,
    /// On the embedded common-password list.
    Common,
}

/// An error from a vault operation.
#[derive(Debug, Error)]
pub enum VaultError {
    /// The vault is locked.
    #[error("the vault is locked")]
    Locked,
    /// No vault has been created.
    #[error("no vault exists")]
    NotCreated,
    /// A vault already exists.
    #[error("a vault already exists")]
    AlreadyExists,
    /// The master password was wrong.
    #[error("the master password is wrong")]
    PasswordWrong,
    /// The new master password does not meet the policy.
    #[error("the master password is too weak: {0:?}")]
    PasswordWeak(WeakPassword),
    /// Too many wrong passwords; unlock is refused until the cooldown ends.
    #[error("unlock is cooling down for {retry_after_secs} more seconds")]
    Cooldown {
        /// Whole seconds (rounded up) until another attempt is allowed.
        retry_after_secs: u64,
    },
    /// The OS keychain cannot be used.
    #[error("the OS keychain is unavailable: {reason}")]
    KeychainUnavailable {
        /// Why, in words safe to show.
        reason: String,
    },
    /// "Remember on this device" is not turned on for this vault.
    #[error("remember on this device is not turned on")]
    DeviceKeyDisabled,
    /// The vault expects a device key but the keychain item is gone.
    #[error("the device key is missing from the OS keychain")]
    DeviceKeyMissing,
    /// The vault was wiped but the keychain item could not be removed.
    #[error("the vault was wiped but its keychain item could not be removed: {reason}")]
    KeychainCleanup {
        /// Why, in words safe to show.
        reason: String,
    },
    /// The id exists under a different record kind.
    #[error("a record with this id exists under a different kind")]
    KindMismatch,
    /// Stored vault data failed authentication or could not be decoded.
    #[error("stored vault data is damaged")]
    Corrupt,
    /// The vault was written by a newer version.
    #[error("the vault format version {found} is not supported")]
    UnsupportedVersion {
        /// The version found on disk.
        found: u64,
    },
    /// The store failed.
    #[error("the store failed: {0}")]
    Store(#[from] StoreError),
    /// An internal failure (task join or OS randomness).
    #[error("an internal vault failure occurred")]
    Internal,
}

impl UserFacing for VaultError {
    fn title(&self) -> &'static str {
        match self {
            Self::Locked => "Vault locked",
            Self::NotCreated => "No vault",
            Self::AlreadyExists => "Vault exists",
            Self::PasswordWrong => "Wrong password",
            Self::PasswordWeak(_) => "Password too weak",
            Self::Cooldown { .. } => "Too many attempts",
            Self::KeychainUnavailable { .. } | Self::DeviceKeyDisabled => "Keychain unavailable",
            Self::DeviceKeyMissing => "Device key missing",
            Self::KeychainCleanup { .. } => "Keychain item remains",
            Self::KindMismatch => "Record kind mismatch",
            Self::Corrupt | Self::UnsupportedVersion { .. } => "Vault cannot be read",
            Self::Store(_) | Self::Internal => "Vault failed",
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::Locked => "Unlock the vault with the master password first.".into(),
            Self::NotCreated => "Create the vault by choosing a master password.".into(),
            Self::AlreadyExists => "A vault already exists; nothing was changed.".into(),
            Self::PasswordWrong => {
                "The master password did not open the vault. Nothing was changed.".into()
            }
            Self::PasswordWeak(WeakPassword::TooShort) => {
                "Use at least 12 characters. Nothing was changed.".into()
            }
            Self::PasswordWeak(WeakPassword::Common) => {
                "That password appears on a list of commonly used passwords. Choose another. Nothing was changed.".into()
            }
            Self::Cooldown { retry_after_secs } => format!(
                "Too many wrong passwords. Try again in {retry_after_secs} seconds."
            ),
            Self::KeychainUnavailable { reason } => format!(
                "Remember on this device needs the OS keychain, which is not available: {reason}. Nothing was changed."
            ),
            Self::DeviceKeyDisabled => {
                "Remember on this device is not turned on, so the vault needs the master password."
                    .into()
            }
            Self::DeviceKeyMissing => {
                "The key stored in the OS keychain for this vault is gone. Unlock with the master password."
                    .into()
            }
            Self::KeychainCleanup { reason } => format!(
                "The vault data was deleted, but the device key could not be removed from the OS keychain: {reason}."
            ),
            Self::KindMismatch => {
                "That identifier belongs to a record of another kind. Nothing was changed.".into()
            }
            Self::Corrupt => {
                "Vault data failed its integrity check. Nothing was changed.".into()
            }
            Self::UnsupportedVersion { found } => format!(
                "This vault uses format version {found}, which this version of the app cannot read."
            ),
            Self::Store(_) => "The local database failed. Nothing was changed.".into(),
            Self::Internal => "An internal error stopped the operation. Nothing was changed.".into(),
        }
    }

    fn acted(&self) -> Acted {
        match self {
            Self::KeychainCleanup { .. } => Acted::Partial,
            _ => Acted::Nothing,
        }
    }

    fn next(&self) -> Option<NextAction> {
        match self {
            Self::Cooldown { .. } | Self::PasswordWrong | Self::Locked => Some(NextAction::Retry),
            Self::KeychainUnavailable { .. }
            | Self::DeviceKeyMissing
            | Self::DeviceKeyDisabled
            | Self::KeychainCleanup { .. } => Some(NextAction::OpenSettings(Page::Security)),
            _ => None,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::Locked => "vault.locked",
            Self::NotCreated => "vault.absent",
            Self::AlreadyExists => "vault.exists",
            Self::PasswordWrong => "vault.password.wrong",
            Self::PasswordWeak(_) => "vault.password.weak",
            Self::Cooldown { .. } => "vault.cooldown",
            Self::KeychainUnavailable { .. } => "vault.keychain.unavailable",
            Self::DeviceKeyDisabled => "vault.devicekey.disabled",
            Self::DeviceKeyMissing => "vault.devicekey.missing",
            Self::KeychainCleanup { .. } => "vault.keychain.cleanup",
            Self::KindMismatch => "vault.record.kind",
            Self::Corrupt => "vault.corrupt",
            Self::UnsupportedVersion { .. } => "vault.version",
            Self::Store(_) => "vault.store",
            Self::Internal => "vault.internal",
        }
    }
}

/// The result type used by this crate.
pub type Result<T> = std::result::Result<T, VaultError>;
