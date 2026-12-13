//! The vault as an optional backend service: lifecycle and "Remember on this device".

use std::fmt;

use async_trait::async_trait;
use nsn_core::{Acted, NextAction, Secret, UserFacing};

/// What the vault looks like right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VaultState {
    /// A vault has been created.
    pub exists: bool,
    /// The vault key is in memory.
    pub unlocked: bool,
    /// "Remember on this device" is turned on.
    pub device_key_enabled: bool,
}

/// Whether "Remember on this device" can be offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceKeyAvailability {
    /// The OS keychain answered.
    Available,
    /// The option must be hidden or shown with this reason.
    Unavailable {
        /// Why, in words safe to show.
        reason: String,
    },
}

/// Why a master password was refused at creation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeakPassword {
    /// Fewer than 12 characters.
    TooShort,
    /// On the common-password list.
    Common,
}

/// The failures a vault modal reacts to differently; anything else is `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultFailureKind {
    /// The vault is locked.
    Locked,
    /// No vault exists; offer Create.
    NotCreated,
    /// A vault already exists.
    AlreadyExists,
    /// The master password was wrong.
    PasswordWrong,
    /// The new master password is not acceptable.
    PasswordWeak(WeakPassword),
    /// Unlock is refused until the cooldown ends.
    Cooldown {
        /// Whole seconds until another attempt is allowed.
        retry_after_secs: u64,
    },
    /// The OS keychain cannot be used.
    KeychainUnavailable,
    /// "Remember on this device" is not turned on.
    DeviceKeyDisabled,
    /// The keychain item for the device key is gone.
    DeviceKeyMissing,
    /// Any other failure; the user-facing text says what happened.
    Other,
}

/// A vault failure: a typed kind for branching and the safe text to show.
///
/// It never carries secret material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultFailure {
    /// What the UI branches on.
    pub kind: VaultFailureKind,
    /// Short heading.
    pub title: &'static str,
    /// What happened and what to do.
    pub detail: String,
    /// Stable dotted code.
    pub code: &'static str,
    /// Whether anything changed before the failure.
    pub acted: Acted,
    /// The next safe action.
    pub next: Option<NextAction>,
}

impl fmt::Display for VaultFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for VaultFailure {}

impl UserFacing for VaultFailure {
    fn title(&self) -> &'static str {
        self.title
    }

    fn detail(&self) -> String {
        self.detail.clone()
    }

    fn acted(&self) -> Acted {
        self.acted
    }

    fn next(&self) -> Option<NextAction> {
        self.next.clone()
    }

    fn code(&self) -> &'static str {
        self.code
    }
}

/// Vault lifecycle for backends that keep secrets locally.
///
/// Argon2 and SQLite work runs off the caller. Every state change that matters
/// to the UI is also announced as `BackendEvent::VaultLocked` or `VaultUnlocked`.
#[async_trait]
pub trait VaultService: Send + Sync {
    /// Whether a vault exists, is unlocked, and remembers the device.
    async fn status(&self) -> Result<VaultState, VaultFailure>;

    /// Create the vault with `password` and leave it unlocked.
    async fn create(&self, password: &Secret<String>) -> Result<(), VaultFailure>;

    /// Unlock with the master password.
    async fn unlock(&self, password: &Secret<String>) -> Result<(), VaultFailure>;

    /// Unlock with the device key from the OS keychain.
    async fn unlock_with_device_key(&self) -> Result<(), VaultFailure>;

    /// Replace the master password. The vault must be unlocked and `current`
    /// must be the master password; only the key's password wrap changes
    /// (`docs/03` §2.2). A wrong `current` counts toward the cooldown.
    async fn change_password(
        &self,
        current: &Secret<String>,
        new: &Secret<String>,
    ) -> Result<(), VaultFailure>;

    /// Lock the vault, zeroizing its key and every cached secret.
    async fn lock(&self);

    /// Whether "Remember on this device" can be offered on this machine.
    async fn device_key_availability(&self) -> DeviceKeyAvailability;

    /// Turn on "Remember on this device". The vault must be unlocked.
    async fn enable_device_key(&self) -> Result<(), VaultFailure>;

    /// Turn off "Remember on this device".
    async fn disable_device_key(&self) -> Result<(), VaultFailure>;

    /// Wipe the vault (`docs/03` §2.4): delete its metadata, every record and
    /// the keychain item in one step, and lock. A profile keeps its metadata
    /// and loses its secret. The caller asks for the typed confirmation.
    /// `vault.keychain.cleanup` means the vault data is gone but the keychain
    /// item could not be removed.
    async fn wipe(&self) -> Result<(), VaultFailure>;
}
