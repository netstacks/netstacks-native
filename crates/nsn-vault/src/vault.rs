//! The vault: lifecycle, key hierarchy and typed records over `nsn-store`.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nsn_core::Secret;
use nsn_store::{
    NewVaultMeta, NewVaultRecord, RequiredPatch, Store, VaultMetaPatch, VaultRecordPatch,
};
use zeroize::Zeroize;

use crate::crypto::{
    self, CHECK_AAD, CHECK_PLAINTEXT, KdfParams, Key, WRAP_AAD, record_aad, record_key,
};
use crate::envelope::{self, KEYCHAIN_ID_LEN, Kdf, Meta, SALT_LEN, Sealed, Wrap};
use crate::error::{Result, VaultError};
use crate::keychain::{CALL_TIMEOUT, Keychain, KeychainError};
use crate::password;
use crate::throttle::Throttle;

/// The store, shared with the rest of the application.
///
/// SQLite statements run on the blocking pool, so the connection sits behind a
/// mutex that is only ever held inside `spawn_blocking`.
pub type SharedStore = Arc<Mutex<Store>>;

const BY_PASSWORD: &str = "password";
const BY_DEVICE: &str = "device";

/// The closed set of vault record kinds (`docs/03` §2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    /// A credential profile's secret material.
    CredentialProfile,
    /// A per-session credential override.
    SessionOverride,
    /// An imported private key in OpenSSH format.
    SshKey,
    /// An assistant or service API key.
    ApiKey,
    /// A mapped-key command.
    MappedKey,
    /// A remembered controller password (reserved; never written by default).
    ControllerProfileSecret,
}

impl RecordKind {
    /// The stable name stored in `vault_records.kind` and bound into the AAD.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CredentialProfile => "credential-profile",
            Self::SessionOverride => "session-override",
            Self::SshKey => "ssh-key",
            Self::ApiKey => "api-key",
            Self::MappedKey => "mapped-key",
            Self::ControllerProfileSecret => "controller-profile-secret",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [
            Self::CredentialProfile,
            Self::SessionOverride,
            Self::SshKey,
            Self::ApiKey,
            Self::MappedKey,
            Self::ControllerProfileSecret,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == name)
    }
}

/// Non-secret facts about a stored record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordInfo {
    /// The record identifier.
    pub id: String,
    /// The record kind.
    pub kind: RecordKind,
    /// The current revision, starting at 1 and bumped by every put.
    pub revision: u64,
}

/// What the vault looks like right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VaultStatus {
    /// A vault has been created.
    pub exists: bool,
    /// The VDK is in memory.
    pub unlocked: bool,
    /// "Remember on this device" is turned on for this vault.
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

/// Owns the VDK. Locking overwrites the key bytes in place.
struct KeySlot {
    key: Key,
    present: bool,
}

impl KeySlot {
    fn locked() -> Self {
        Self {
            key: Key::from_bytes([0; crypto::KEY_LEN]),
            present: false,
        }
    }

    fn set(&mut self, key: &Key) {
        self.key = key.duplicate();
        self.present = true;
    }

    fn get(&self) -> Option<Key> {
        self.present.then(|| self.key.duplicate())
    }

    fn lock(&mut self) {
        self.key = Key::from_bytes([0; crypto::KEY_LEN]);
        self.present = false;
    }
}

struct Inner {
    store: SharedStore,
    keychain: Arc<dyn Keychain>,
    kdf: KdfParams,
    key: Mutex<KeySlot>,
    throttle: Mutex<Throttle>,
    /// Serializes every operation that reads or writes vault state.
    operation: tokio::sync::Mutex<()>,
}

/// The encrypted vault. Cloning shares the same state.
#[derive(Clone)]
pub struct Vault {
    inner: Arc<Inner>,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| VaultError::Internal)?
}

fn keychain_error(error: KeychainError) -> VaultError {
    match error {
        KeychainError::Unavailable(reason) | KeychainError::Failed(reason) => {
            VaultError::KeychainUnavailable { reason }
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn item_name(keychain_id: &str) -> String {
    format!("vault-device-key/{keychain_id}")
}

fn read_meta(store: &Store) -> Result<Meta> {
    let row = store.vault_meta().get()?.ok_or(VaultError::NotCreated)?;
    Meta::decode(&row.envelope)
}

/// Seal the VDK under `kek` as a wrap.
fn wrap_vdk(vdk: &Key, kek: &Key, by: &str, keychain_id: Option<String>) -> Result<Wrap> {
    let (nonce, ct) = crypto::seal(kek, WRAP_AAD, vdk.as_bytes())?;
    Ok(Wrap {
        by: by.into(),
        keychain_id,
        nonce: nonce.to_vec(),
        ct,
    })
}

fn unwrap_vdk(wrap: &Wrap, kek: &Key) -> Option<Key> {
    crypto::open(kek, WRAP_AAD, &wrap.nonce, &wrap.ct).and_then(|bytes| Key::from_vec(bytes).ok())
}

fn seal_check(vdk: &Key) -> Result<Sealed> {
    let (nonce, ct) = crypto::seal(vdk, CHECK_AAD, CHECK_PLAINTEXT)?;
    Ok(Sealed {
        nonce: nonce.to_vec(),
        ct,
    })
}

/// The constant under the VDK: proves the VDK is the right one before any record
/// is touched.
fn verify_check(meta: &Meta, vdk: &Key) -> Result<()> {
    match crypto::open(vdk, CHECK_AAD, &meta.check.nonce, &meta.check.ct) {
        Some(plain) if plain == CHECK_PLAINTEXT => Ok(()),
        _ => Err(VaultError::Corrupt),
    }
}

/// `KEK_pw` for the stored KDF parameters, then the VDK it wraps.
fn unwrap_with_password(meta: &Meta, password: &[u8]) -> Result<Key> {
    let wrap = meta.wrap(BY_PASSWORD).ok_or(VaultError::Corrupt)?;
    let kek = crypto::derive_kek(password, &meta.kdf.salt, meta.kdf.params())?;
    let vdk = unwrap_vdk(wrap, &kek).ok_or(VaultError::PasswordWrong)?;
    verify_check(meta, &vdk)?;
    Ok(vdk)
}

/// A fresh KDF description and the KEK it yields.
fn new_password_wrap(password: &[u8], params: KdfParams, vdk: &Key) -> Result<(Kdf, Wrap)> {
    let salt = crypto::random::<SALT_LEN>()?;
    let kdf = Kdf::new(params, salt);
    let kek = crypto::derive_kek(password, &salt, params)?;
    Ok((kdf, wrap_vdk(vdk, &kek, BY_PASSWORD, None)?))
}

fn replace_wrap(wraps: &mut Vec<Wrap>, wrap: Wrap) {
    wraps.retain(|existing| existing.by != wrap.by);
    wraps.push(wrap);
}

fn store_meta(store: &mut Store, meta: &Meta) -> Result<()> {
    let envelope = meta.encode()?;
    let updated = store.vault_meta().update(VaultMetaPatch {
        envelope: RequiredPatch::Set(envelope),
    })?;
    if updated {
        Ok(())
    } else {
        Err(VaultError::NotCreated)
    }
}

fn copy_secret(secret: &Secret<String>) -> Secret<String> {
    Secret::new(secret.expose_secret().clone())
}

/// Encrypt one record value to its stored envelope.
pub(crate) fn seal_record(
    vdk: &Key,
    kind: &str,
    id: &str,
    revision: i64,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let key = record_key(vdk, kind, id)?;
    let (nonce, ciphertext) = crypto::seal(&key, &record_aad(kind, id, revision), plaintext)?;
    Ok(envelope::encode_record(&nonce, &ciphertext))
}

/// Decrypt one stored record, binding it to its row.
pub(crate) fn open_record(
    vdk: &Key,
    kind: &str,
    id: &str,
    revision: i64,
    stored: &[u8],
) -> Result<Vec<u8>> {
    let (nonce, ciphertext) = envelope::decode_record(stored)?;
    let key = record_key(vdk, kind, id)?;
    crypto::open(&key, &record_aad(kind, id, revision), nonce, ciphertext)
        .ok_or(VaultError::Corrupt)
}

impl Vault {
    /// A vault over `store` using the product Argon2 parameters.
    #[must_use]
    pub fn new(store: SharedStore, keychain: Arc<dyn Keychain>) -> Self {
        Self::with_kdf_params(store, keychain, KdfParams::DEFAULT)
    }

    /// A vault that creates and upgrades password wraps with `kdf`.
    ///
    /// Production code uses [`Vault::new`]; tests pass small parameters here.
    #[must_use]
    pub fn with_kdf_params(
        store: SharedStore,
        keychain: Arc<dyn Keychain>,
        kdf: KdfParams,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                keychain,
                kdf,
                key: Mutex::new(KeySlot::locked()),
                throttle: Mutex::new(Throttle::default()),
                operation: tokio::sync::Mutex::new(()),
            }),
        }
    }

    fn vdk(&self) -> Result<Key> {
        guard(&self.inner.key).get().ok_or(VaultError::Locked)
    }

    fn unlocked_with(&self, key: &Key) {
        guard(&self.inner.key).set(key);
    }

    fn check_cooldown(&self) -> Result<()> {
        match guard(&self.inner.throttle).remaining_secs() {
            Some(retry_after_secs) => Err(VaultError::Cooldown { retry_after_secs }),
            None => Ok(()),
        }
    }

    fn note_attempt<T>(&self, outcome: &Result<T>) {
        let mut throttle = guard(&self.inner.throttle);
        match outcome {
            Ok(_) => throttle.success(),
            Err(VaultError::PasswordWrong) => throttle.failure(),
            Err(_) => {}
        }
    }

    async fn on_store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = Arc::clone(&self.inner.store);
        blocking(move || work(&mut guard(&store))).await
    }

    /// Run a keychain call on the blocking pool; it never blocks the caller and
    /// never waits longer than ten seconds.
    async fn on_keychain<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn Keychain) -> std::result::Result<T, KeychainError> + Send + 'static,
    ) -> std::result::Result<T, KeychainError> {
        let keychain = Arc::clone(&self.inner.keychain);
        let task = tokio::task::spawn_blocking(move || work(&*keychain));
        match tokio::time::timeout(CALL_TIMEOUT, task).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(KeychainError::Unavailable(
                "the keychain library failed".into(),
            )),
            Err(_) => Err(KeychainError::Unavailable(
                "the keychain did not answer in time".into(),
            )),
        }
    }

    /// What the vault looks like now.
    ///
    /// # Errors
    /// A store or format error.
    pub async fn status(&self) -> Result<VaultStatus> {
        let _turn = self.inner.operation.lock().await;
        let unlocked = guard(&self.inner.key).present;
        self.on_store(move |store| {
            Ok(match read_meta(store) {
                Ok(meta) => VaultStatus {
                    exists: true,
                    unlocked,
                    device_key_enabled: meta.wrap(BY_DEVICE).is_some(),
                },
                Err(VaultError::NotCreated) => VaultStatus {
                    exists: false,
                    unlocked: false,
                    device_key_enabled: false,
                },
                Err(error) => return Err(error),
            })
        })
        .await
    }

    /// Whether the VDK is in memory.
    #[must_use]
    pub fn is_unlocked(&self) -> bool {
        guard(&self.inner.key).present
    }

    /// Create the vault with `password` and leave it unlocked.
    ///
    /// # Errors
    /// `vault.password.weak` for a short or common password, `vault.exists`
    /// when a vault is already there.
    pub async fn create(&self, password: &Secret<String>) -> Result<()> {
        password::check(password.expose_secret()).map_err(VaultError::PasswordWeak)?;
        let _turn = self.inner.operation.lock().await;
        let password = copy_secret(password);
        let params = self.inner.kdf;
        let vdk = self
            .on_store(move |store| {
                if store.vault_meta().get()?.is_some() {
                    return Err(VaultError::AlreadyExists);
                }
                let vdk = Key::random()?;
                let (kdf, wrap) =
                    new_password_wrap(password.expose_secret().as_bytes(), params, &vdk)?;
                let meta = Meta {
                    v: u64::from(envelope::VERSION),
                    kdf,
                    wraps: vec![wrap],
                    check: seal_check(&vdk)?,
                };
                store.vault_meta().create(&NewVaultMeta {
                    envelope: meta.encode()?,
                })?;
                Ok(vdk)
            })
            .await?;
        self.unlocked_with(&vdk);
        Ok(())
    }

    /// Unlock with the master password.
    ///
    /// Argon2 runs on the blocking pool. Five consecutive wrong passwords start a
    /// 60 s cooldown that doubles up to 15 minutes; during it no attempt is made.
    /// When the stored Argon2 parameters differ from this vault's, a successful
    /// unlock re-wraps the VDK with the new ones.
    ///
    /// # Errors
    /// `vault.password.wrong`, `vault.cooldown`, `vault.absent`, or a format error.
    pub async fn unlock(&self, password: &Secret<String>) -> Result<()> {
        let _turn = self.inner.operation.lock().await;
        self.check_cooldown()?;
        let password = copy_secret(password);
        let params = self.inner.kdf;
        let outcome = self
            .on_store(move |store| {
                let mut meta = read_meta(store)?;
                let vdk = unwrap_with_password(&meta, password.expose_secret().as_bytes())?;
                if meta.kdf.params() != params {
                    let (kdf, wrap) =
                        new_password_wrap(password.expose_secret().as_bytes(), params, &vdk)?;
                    meta.kdf = kdf;
                    replace_wrap(&mut meta.wraps, wrap);
                    store_meta(store, &meta)?;
                }
                Ok(vdk)
            })
            .await;
        self.note_attempt(&outcome);
        self.unlocked_with(&outcome?);
        Ok(())
    }

    /// Unlock with the device key from the OS keychain.
    ///
    /// Needs both the keychain item and the wrap stored in the vault file.
    ///
    /// # Errors
    /// `vault.devicekey.disabled`, `vault.devicekey.missing`,
    /// `vault.keychain.unavailable`, or a format error.
    pub async fn unlock_with_device_key(&self) -> Result<()> {
        let _turn = self.inner.operation.lock().await;
        let meta = self.on_store(|store| read_meta(store)).await?;
        let wrap = meta.wrap(BY_DEVICE).ok_or(VaultError::DeviceKeyDisabled)?;
        let keychain_id = wrap.keychain_id.clone().ok_or(VaultError::Corrupt)?;
        let item = self
            .on_keychain(move |keychain| keychain.get(&item_name(&keychain_id)))
            .await
            .map_err(keychain_error)?
            .ok_or(VaultError::DeviceKeyMissing)?;
        let kek = Key::from_vec(item.expose_secret().clone())
            .map_err(|_| VaultError::DeviceKeyMissing)?;
        let vdk = unwrap_vdk(wrap, &kek).ok_or(VaultError::DeviceKeyMissing)?;
        verify_check(&meta, &vdk)?;
        self.unlocked_with(&vdk);
        Ok(())
    }

    /// Lock: overwrite the VDK with zeros. Nothing else is cached.
    pub fn lock(&self) {
        guard(&self.inner.key).lock();
    }

    /// Change the master password. Only the VDK wrap is rewritten.
    ///
    /// # Errors
    /// `vault.locked`, `vault.password.wrong` (counts toward the cooldown),
    /// `vault.cooldown`, `vault.password.weak`.
    pub async fn change_password(
        &self,
        current: &Secret<String>,
        new: &Secret<String>,
    ) -> Result<()> {
        password::check(new.expose_secret()).map_err(VaultError::PasswordWeak)?;
        let _turn = self.inner.operation.lock().await;
        self.vdk()?;
        self.check_cooldown()?;
        let (current, new) = (copy_secret(current), copy_secret(new));
        let params = self.inner.kdf;
        let outcome = self
            .on_store(move |store| {
                let mut meta = read_meta(store)?;
                let vdk = unwrap_with_password(&meta, current.expose_secret().as_bytes())?;
                let (kdf, wrap) = new_password_wrap(new.expose_secret().as_bytes(), params, &vdk)?;
                meta.kdf = kdf;
                replace_wrap(&mut meta.wraps, wrap);
                store_meta(store, &meta)
            })
            .await;
        self.note_attempt(&outcome);
        outcome
    }

    /// Rotate the VDK and rewrite every record in one transaction.
    ///
    /// Any failure leaves every row, the wraps and the in-memory key unchanged.
    ///
    /// # Errors
    /// `vault.locked`, `vault.password.wrong`, `vault.cooldown`,
    /// `vault.corrupt` when a record cannot be decrypted, or a keychain error
    /// when the device key is on and the keychain cannot be read.
    pub async fn reencrypt(&self, password: &Secret<String>) -> Result<()> {
        let _turn = self.inner.operation.lock().await;
        self.vdk()?;
        self.check_cooldown()?;
        let meta = self.on_store(|store| read_meta(store)).await?;
        let device_kek = match meta.wrap(BY_DEVICE) {
            Some(wrap) => {
                let keychain_id = wrap.keychain_id.clone().ok_or(VaultError::Corrupt)?;
                let item = self
                    .on_keychain(move |keychain| keychain.get(&item_name(&keychain_id)))
                    .await
                    .map_err(keychain_error)?
                    .ok_or(VaultError::DeviceKeyMissing)?;
                Some(Key::from_vec(item.expose_secret().clone())?)
            }
            None => None,
        };
        let password = copy_secret(password);
        let outcome = self
            .on_store(move |store| {
                let mut meta = read_meta(store)?;
                let old = unwrap_with_password(&meta, password.expose_secret().as_bytes())?;
                let new = Key::random()?;
                let kek = crypto::derive_kek(
                    password.expose_secret().as_bytes(),
                    &meta.kdf.salt,
                    meta.kdf.params(),
                )?;
                replace_wrap(&mut meta.wraps, wrap_vdk(&new, &kek, BY_PASSWORD, None)?);
                if let (Some(device_kek), Some(existing)) = (&device_kek, meta.wrap(BY_DEVICE)) {
                    let keychain_id = existing.keychain_id.clone();
                    replace_wrap(
                        &mut meta.wraps,
                        wrap_vdk(&new, device_kek, BY_DEVICE, keychain_id)?,
                    );
                }
                meta.check = seal_check(&new)?;
                store.vault_transaction(|meta_repository, records| {
                    for record in records.list()? {
                        let mut plain = open_record(
                            &old,
                            &record.kind,
                            &record.id,
                            record.revision,
                            &record.envelope,
                        )?;
                        let sealed =
                            seal_record(&new, &record.kind, &record.id, record.revision, &plain);
                        plain.zeroize();
                        records.update(
                            &record.id,
                            VaultRecordPatch {
                                revision: RequiredPatch::Keep,
                                envelope: RequiredPatch::Set(sealed?),
                            },
                        )?;
                    }
                    meta_repository.update(VaultMetaPatch {
                        envelope: RequiredPatch::Set(meta.encode()?),
                    })?;
                    Ok::<(), VaultError>(())
                })?;
                Ok(new)
            })
            .await;
        self.note_attempt(&outcome);
        self.unlocked_with(&outcome?);
        Ok(())
    }

    /// Delete `vault_meta`, every record and the keychain item, and lock.
    ///
    /// Typed confirmation is the caller's job.
    ///
    /// # Errors
    /// A store error leaves everything in place. `vault.keychain.cleanup` means
    /// the vault data is gone but the keychain item could not be removed.
    pub async fn wipe(&self) -> Result<()> {
        let _turn = self.inner.operation.lock().await;
        let keychain_id = self
            .on_store(|store| {
                store.vault_transaction(|meta_repository, records| {
                    let keychain_id = match meta_repository.get()? {
                        Some(row) => Meta::decode(&row.envelope).ok().and_then(|meta| {
                            meta.wrap(BY_DEVICE)
                                .and_then(|wrap| wrap.keychain_id.clone())
                        }),
                        None => None,
                    };
                    for record in records.list()? {
                        records.delete(&record.id)?;
                    }
                    meta_repository.delete()?;
                    Ok::<_, VaultError>(keychain_id)
                })
            })
            .await?;
        self.lock();
        *guard(&self.inner.throttle) = Throttle::default();
        let Some(keychain_id) = keychain_id else {
            return Ok(());
        };
        match self
            .on_keychain(move |keychain| keychain.delete(&item_name(&keychain_id)))
            .await
        {
            Ok(()) | Err(KeychainError::Unavailable(_)) => Ok(()),
            Err(KeychainError::Failed(reason)) => Err(VaultError::KeychainCleanup { reason }),
        }
    }

    /// Whether "Remember on this device" can be offered on this machine.
    pub async fn device_key_availability(&self) -> DeviceKeyAvailability {
        match self.on_keychain(Keychain::probe).await {
            Ok(()) => DeviceKeyAvailability::Available,
            Err(KeychainError::Unavailable(reason) | KeychainError::Failed(reason)) => {
                DeviceKeyAvailability::Unavailable { reason }
            }
        }
    }

    /// Turn on "Remember on this device": a random 32-byte device key goes into
    /// the OS keychain and wraps the VDK a second time. Turning it on again
    /// replaces the key.
    ///
    /// # Errors
    /// `vault.locked`; `vault.keychain.unavailable` with nothing changed when
    /// there is no keychain.
    pub async fn enable_device_key(&self) -> Result<()> {
        let _turn = self.inner.operation.lock().await;
        let vdk = self.vdk()?;
        self.on_keychain(Keychain::probe)
            .await
            .map_err(keychain_error)?;
        let device_key = Key::random()?;
        let keychain_id = hex(&crypto::random::<KEYCHAIN_ID_LEN>()?);
        let item = Secret::new(device_key.as_bytes().to_vec());
        let name = item_name(&keychain_id);
        self.on_keychain(move |keychain| keychain.set(&name, &item))
            .await
            .map_err(keychain_error)?;
        let id_for_wrap = keychain_id.clone();
        let written = self
            .on_store(move |store| {
                let mut meta = read_meta(store)?;
                let previous = meta
                    .wrap(BY_DEVICE)
                    .and_then(|wrap| wrap.keychain_id.clone());
                replace_wrap(
                    &mut meta.wraps,
                    wrap_vdk(&vdk, &device_key, BY_DEVICE, Some(id_for_wrap))?,
                );
                store_meta(store, &meta)?;
                Ok(previous)
            })
            .await;
        match written {
            Ok(previous) => {
                if let Some(previous) = previous {
                    // The old item is unreachable now; failing to remove it is not an error.
                    let _ = self
                        .on_keychain(move |keychain| keychain.delete(&item_name(&previous)))
                        .await;
                }
                Ok(())
            }
            Err(error) => {
                let _ = self
                    .on_keychain(move |keychain| keychain.delete(&item_name(&keychain_id)))
                    .await;
                Err(error)
            }
        }
    }

    /// Turn off "Remember on this device": remove the wrap and the keychain item.
    ///
    /// # Errors
    /// `vault.keychain.cleanup` when the wrap is gone but the keychain item
    /// could not be removed.
    pub async fn disable_device_key(&self) -> Result<()> {
        let _turn = self.inner.operation.lock().await;
        let removed = self
            .on_store(|store| {
                let mut meta = read_meta(store)?;
                let id = meta
                    .wrap(BY_DEVICE)
                    .and_then(|wrap| wrap.keychain_id.clone());
                if id.is_some() {
                    meta.wraps.retain(|wrap| wrap.by != BY_DEVICE);
                    store_meta(store, &meta)?;
                }
                Ok(id)
            })
            .await?;
        let Some(keychain_id) = removed else {
            return Ok(());
        };
        match self
            .on_keychain(move |keychain| keychain.delete(&item_name(&keychain_id)))
            .await
        {
            Ok(()) | Err(KeychainError::Unavailable(_)) => Ok(()),
            Err(KeychainError::Failed(reason)) => Err(VaultError::KeychainCleanup { reason }),
        }
    }

    /// Encrypt and store `value`; returns the new revision (1 for a new record).
    ///
    /// # Errors
    /// `vault.locked`, or `vault.record.kind` when `id` exists under another kind.
    pub async fn put(&self, kind: RecordKind, id: &str, value: &Secret<Vec<u8>>) -> Result<u64> {
        let _turn = self.inner.operation.lock().await;
        let vdk = self.vdk()?;
        let id = id.to_owned();
        let value = Secret::new(value.expose_secret().clone());
        self.on_store(move |store| {
            store.vault_transaction(|_, records| {
                let (revision, existing) = match records.get(&id)? {
                    None => (1_i64, false),
                    Some(row) if row.kind == kind.as_str() => (
                        row.revision.checked_add(1).ok_or(VaultError::Internal)?,
                        true,
                    ),
                    Some(_) => return Err(VaultError::KindMismatch),
                };
                let envelope =
                    seal_record(&vdk, kind.as_str(), &id, revision, value.expose_secret())?;
                if existing {
                    records.update(
                        &id,
                        VaultRecordPatch {
                            revision: RequiredPatch::Set(revision),
                            envelope: RequiredPatch::Set(envelope),
                        },
                    )?;
                } else {
                    records.create(&NewVaultRecord {
                        id: id.clone(),
                        kind: kind.as_str().into(),
                        revision,
                        envelope,
                    })?;
                }
                u64::try_from(revision).map_err(|_| VaultError::Internal)
            })
        })
        .await
    }

    /// Decrypt the record `id`, or `None` when there is none.
    ///
    /// # Errors
    /// `vault.locked`; `vault.corrupt` when the stored bytes fail authentication,
    /// including a blob moved from another row; `vault.record.kind` when `id`
    /// exists under another kind.
    pub async fn get(&self, kind: RecordKind, id: &str) -> Result<Option<Secret<Vec<u8>>>> {
        let _turn = self.inner.operation.lock().await;
        let vdk = self.vdk()?;
        let id = id.to_owned();
        self.on_store(move |store| {
            let Some(row) = store.vault_records().get(&id)? else {
                return Ok(None);
            };
            if row.kind != kind.as_str() {
                return Err(VaultError::KindMismatch);
            }
            open_record(&vdk, &row.kind, &row.id, row.revision, &row.envelope)
                .map(|plain| Some(Secret::new(plain)))
        })
        .await
    }

    /// List the records of `kind`, ordered by id. Non-secret; works while locked.
    ///
    /// # Errors
    /// A store error.
    pub async fn list(&self, kind: RecordKind) -> Result<Vec<RecordInfo>> {
        let _turn = self.inner.operation.lock().await;
        self.on_store(move |store| {
            Ok(store
                .vault_records()
                .list()?
                .into_iter()
                .filter(|row| RecordKind::parse(&row.kind) == Some(kind))
                .filter_map(|row| {
                    Some(RecordInfo {
                        id: row.id,
                        kind,
                        revision: u64::try_from(row.revision).ok()?,
                    })
                })
                .collect())
        })
        .await
    }

    /// Delete the record `id` of `kind`; returns whether it existed. Credential
    /// profiles and session overrides that referenced it lose the reference.
    ///
    /// # Errors
    /// `vault.record.kind` when `id` exists under another kind.
    pub async fn delete(&self, kind: RecordKind, id: &str) -> Result<bool> {
        let _turn = self.inner.operation.lock().await;
        let id = id.to_owned();
        self.on_store(move |store| {
            store.vault_transaction(|_, records| match records.get(&id)? {
                None => Ok(false),
                Some(row) if row.kind == kind.as_str() => Ok(records.delete(&id)?),
                Some(_) => Err(VaultError::KindMismatch),
            })
        })
        .await
    }
}

#[cfg(test)]
impl Vault {
    /// The raw bytes held by the key slot, for the zeroization test.
    pub(crate) fn key_slot_bytes(&self) -> [u8; crypto::KEY_LEN] {
        guard(&self.inner.key).key.raw()
    }
}
