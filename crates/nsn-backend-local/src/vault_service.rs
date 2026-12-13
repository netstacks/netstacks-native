//! `VaultService` over `nsn-vault`, announcing lock changes as backend events.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use nsn_backend::{
    BackendEvent, DeviceKeyAvailability, VaultFailure, VaultFailureKind, VaultService, VaultState,
    WeakPassword,
};
use nsn_core::{Secret, UserFacing};
use nsn_vault::{Vault, VaultError};
use tokio::sync::broadcast;

use crate::assistant::LocalAssistant;
use crate::backend::capabilities_for;

/// The vault with its event channel.
pub(crate) struct LocalVault {
    vault: Vault,
    events: broadcast::Sender<BackendEvent>,
    serial_available: Arc<AtomicBool>,
    assistant: LocalAssistant,
}

impl LocalVault {
    pub(crate) fn new(
        vault: Vault,
        events: broadcast::Sender<BackendEvent>,
        serial_available: Arc<AtomicBool>,
        assistant: LocalAssistant,
    ) -> Self {
        Self {
            vault,
            events,
            serial_available,
            assistant,
        }
    }

    pub(crate) fn is_unlocked(&self) -> bool {
        self.vault.is_unlocked()
    }

    /// Publish a vault event, then the capabilities it changed (the assistant's
    /// among them: its keys are in the vault).
    async fn announce(&self, event: BackendEvent) {
        let assistant_usable = self.assistant.refresh().await;
        // Nobody subscribed yet is fine; a later subscriber reads the state it needs.
        let _ = self.events.send(event);
        let _ = self
            .events
            .send(BackendEvent::CapabilitiesChanged(capabilities_for(
                self.vault.is_unlocked(),
                self.serial_available.load(Ordering::Relaxed),
                assistant_usable,
            )));
    }

    async fn unlocked(&self, result: Result<(), VaultError>) -> Result<(), VaultFailure> {
        result.map_err(|error| failure(&error))?;
        self.announce(BackendEvent::VaultUnlocked).await;
        Ok(())
    }
}

fn failure(error: &VaultError) -> VaultFailure {
    let kind = match error {
        VaultError::Locked => VaultFailureKind::Locked,
        VaultError::NotCreated => VaultFailureKind::NotCreated,
        VaultError::AlreadyExists => VaultFailureKind::AlreadyExists,
        VaultError::PasswordWrong => VaultFailureKind::PasswordWrong,
        VaultError::PasswordWeak(nsn_vault::WeakPassword::TooShort) => {
            VaultFailureKind::PasswordWeak(WeakPassword::TooShort)
        }
        VaultError::PasswordWeak(nsn_vault::WeakPassword::Common) => {
            VaultFailureKind::PasswordWeak(WeakPassword::Common)
        }
        VaultError::Cooldown { retry_after_secs } => VaultFailureKind::Cooldown {
            retry_after_secs: *retry_after_secs,
        },
        VaultError::KeychainUnavailable { .. } => VaultFailureKind::KeychainUnavailable,
        VaultError::DeviceKeyDisabled => VaultFailureKind::DeviceKeyDisabled,
        VaultError::DeviceKeyMissing => VaultFailureKind::DeviceKeyMissing,
        _ => VaultFailureKind::Other,
    };
    VaultFailure {
        kind,
        title: error.title(),
        detail: error.detail(),
        code: error.code(),
        acted: error.acted(),
        next: error.next(),
    }
}

#[async_trait]
impl VaultService for LocalVault {
    async fn status(&self) -> Result<VaultState, VaultFailure> {
        let status = self.vault.status().await.map_err(|e| failure(&e))?;
        Ok(VaultState {
            exists: status.exists,
            unlocked: status.unlocked,
            device_key_enabled: status.device_key_enabled,
        })
    }

    async fn create(&self, password: &Secret<String>) -> Result<(), VaultFailure> {
        self.unlocked(self.vault.create(password).await).await
    }

    async fn unlock(&self, password: &Secret<String>) -> Result<(), VaultFailure> {
        self.unlocked(self.vault.unlock(password).await).await
    }

    async fn unlock_with_device_key(&self) -> Result<(), VaultFailure> {
        self.unlocked(self.vault.unlock_with_device_key().await)
            .await
    }

    async fn change_password(
        &self,
        current: &Secret<String>,
        new: &Secret<String>,
    ) -> Result<(), VaultFailure> {
        self.vault
            .change_password(current, new)
            .await
            .map_err(|error| failure(&error))
    }

    async fn lock(&self) {
        let was_unlocked = self.vault.is_unlocked();
        self.vault.lock();
        self.assistant.forget_secrets();
        if was_unlocked {
            self.announce(BackendEvent::VaultLocked).await;
        }
    }

    async fn device_key_availability(&self) -> DeviceKeyAvailability {
        match self.vault.device_key_availability().await {
            nsn_vault::DeviceKeyAvailability::Available => DeviceKeyAvailability::Available,
            nsn_vault::DeviceKeyAvailability::Unavailable { reason } => {
                DeviceKeyAvailability::Unavailable { reason }
            }
        }
    }

    async fn enable_device_key(&self) -> Result<(), VaultFailure> {
        self.vault
            .enable_device_key()
            .await
            .map_err(|error| failure(&error))
    }

    async fn disable_device_key(&self) -> Result<(), VaultFailure> {
        self.vault
            .disable_device_key()
            .await
            .map_err(|error| failure(&error))
    }

    async fn wipe(&self) -> Result<(), VaultFailure> {
        let was_unlocked = self.vault.is_unlocked();
        let outcome = self.vault.wipe().await;
        self.assistant.forget_secrets();
        // The vault is locked once its data is gone, even when only the
        // keychain item could not be removed.
        if was_unlocked && !self.vault.is_unlocked() {
            self.announce(BackendEvent::VaultLocked).await;
        }
        outcome.map_err(|error| failure(&error))
    }
}
