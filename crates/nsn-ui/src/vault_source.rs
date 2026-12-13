//! Where the vault lives, as the UI sees it.
//!
//! The UI never waits on the vault: Argon2 and SQLite run on the runtime. Each
//! call starts the work and returns a [`VaultReply`] that the caller awaits on the
//! GPUI foreground. The only secret that reaches this layer is the password the
//! user typed, wrapped in a [`Secret`] on its way to the runtime. Production uses
//! [`BackendVaultSource`]; tests use a fake that answers at once.

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{
    AppCore, Backend, BackendEvent, DeviceKeyAvailability, VaultFailure, VaultState,
};
use nsn_core::{BackendIdentity, Secret};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, oneshot};

use crate::inbox::EventSender;

/// A pending answer from the vault.
pub type VaultReply<T> = oneshot::Receiver<Result<T, VaultFailure>>;

/// What the menus and the modals need to know about the vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultInfo {
    /// Whether the vault exists, is unlocked and remembers the device.
    pub state: VaultState,
    /// Whether "Remember on this device" can be offered, or why not.
    pub device_key: DeviceKeyAvailability,
}

/// The vault operations the shell and its modals use.
pub trait VaultSource {
    /// The vault's state and whether the device key can be offered.
    fn info(&self) -> VaultReply<VaultInfo>;

    /// Create the vault and leave it unlocked. With `remember` the device key is
    /// turned on too.
    ///
    /// `Ok(Some(failure))` means the vault is open but "Remember on this device"
    /// could not be turned on; the failure says why.
    fn create(&self, password: Secret<String>, remember: bool) -> VaultReply<Option<VaultFailure>>;

    /// Unlock with the master password, with the same `remember` rule as
    /// [`VaultSource::create`].
    fn unlock(&self, password: Secret<String>, remember: bool) -> VaultReply<Option<VaultFailure>>;

    /// Replace the master password; `current` must be the master password.
    fn change_password(&self, current: Secret<String>, new: Secret<String>) -> VaultReply<()>;

    /// Turn "Remember on this device" on or off. Turning it on needs the
    /// vault unlocked.
    fn set_remember(&self, remember: bool) -> VaultReply<()>;

    /// Lock the vault.
    fn lock(&self) -> VaultReply<()>;

    /// Wipe the vault: its data and its keychain item go, and profiles lose
    /// their secrets. The caller has the typed confirmation.
    fn wipe(&self) -> VaultReply<()>;

    /// Send `()` to `changes` whenever the vault is locked or unlocked, by this
    /// window or by anything else (an idle lock, another window).
    fn watch(&self, changes: EventSender<()>);
}

/// The vault of one backend, run on the application runtime.
pub struct BackendVaultSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendVaultSource {
    /// The local backend's vault, or `None` when `core` has no local backend or
    /// it keeps no vault. The vault's menus are hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.vault()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, VaultFailure>> + Send + 'static,
    ) -> VaultReply<T> {
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            // The modal may have closed; nobody is waiting then.
            let _ = reply.send(work.await);
        });
        receiver
    }
}

/// Turn on the device key after a successful create or unlock, when asked.
async fn remember_device(backend: &Arc<dyn Backend>, remember: bool) -> Option<VaultFailure> {
    if !remember {
        return None;
    }
    match backend.vault() {
        Some(vault) => vault.enable_device_key().await.err(),
        None => None,
    }
}

impl VaultSource for BackendVaultSource {
    fn info(&self) -> VaultReply<VaultInfo> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let Some(vault) = backend.vault() else {
                return Err(unavailable());
            };
            let state = vault.status().await?;
            let device_key = vault.device_key_availability().await;
            Ok(VaultInfo { state, device_key })
        })
    }

    fn create(&self, password: Secret<String>, remember: bool) -> VaultReply<Option<VaultFailure>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let Some(vault) = backend.vault() else {
                return Err(unavailable());
            };
            vault.create(&password).await?;
            drop(password);
            Ok(remember_device(&backend, remember).await)
        })
    }

    fn unlock(&self, password: Secret<String>, remember: bool) -> VaultReply<Option<VaultFailure>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let Some(vault) = backend.vault() else {
                return Err(unavailable());
            };
            vault.unlock(&password).await?;
            drop(password);
            Ok(remember_device(&backend, remember).await)
        })
    }

    fn change_password(&self, current: Secret<String>, new: Secret<String>) -> VaultReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let Some(vault) = backend.vault() else {
                return Err(unavailable());
            };
            vault.change_password(&current, &new).await
        })
    }

    fn set_remember(&self, remember: bool) -> VaultReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let Some(vault) = backend.vault() else {
                return Err(unavailable());
            };
            if remember {
                vault.enable_device_key().await
            } else {
                vault.disable_device_key().await
            }
        })
    }

    fn lock(&self) -> VaultReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            if let Some(vault) = backend.vault() {
                vault.lock().await;
            }
            Ok(())
        })
    }

    fn wipe(&self) -> VaultReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let Some(vault) = backend.vault() else {
                return Err(unavailable());
            };
            vault.wipe().await
        })
    }

    fn watch(&self, changes: EventSender<()>) {
        let mut events = self.backend.events();
        self.runtime.spawn(async move {
            loop {
                match events.recv().await {
                    Ok(BackendEvent::VaultLocked | BackendEvent::VaultUnlocked)
                    | Err(broadcast::error::RecvError::Lagged(_)) => {
                        if !changes.send(()) {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }
}

fn unavailable() -> VaultFailure {
    VaultFailure {
        kind: nsn_backend::VaultFailureKind::Other,
        title: "Vault unavailable",
        detail: "This backend keeps no vault.".to_owned(),
        code: "vault.unavailable",
        acted: nsn_core::Acted::Nothing,
        next: None,
    }
}
