//! Vault tests: lifecycle, records, keychain and failure paths.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsn_core::{Secret, UserFacing};
use nsn_store::{RequiredPatch, Store, VaultMetaPatch, VaultRecordPatch};

use crate::crypto::{KdfParams, Key};
use crate::envelope::Meta;
use crate::error::{VaultError, WeakPassword};
use crate::keychain::{Keychain, KeychainError};
use crate::vault::{open_record, seal_record};
use crate::{DeviceKeyAvailability, RecordKind, SharedStore, Vault};

const SMALL: KdfParams = KdfParams {
    m_kib: 32,
    t: 1,
    p: 1,
};
const PASSWORD: &str = "correct horse battery staple 7";
const CANARY: &str = "nsn-canary-pw-5c1e9a7f2b44";

#[derive(Default)]
struct FakeKeychain {
    items: Mutex<HashMap<String, Vec<u8>>>,
    unavailable: AtomicBool,
}

impl FakeKeychain {
    fn item_count(&self) -> usize {
        self.items.lock().unwrap().len()
    }

    fn only_name(&self) -> String {
        self.items.lock().unwrap().keys().next().unwrap().clone()
    }

    fn check(&self) -> Result<(), KeychainError> {
        if self.unavailable.load(Ordering::SeqCst) {
            Err(KeychainError::Unavailable("fake keychain is down".into()))
        } else {
            Ok(())
        }
    }
}

impl Keychain for FakeKeychain {
    fn probe(&self) -> Result<(), KeychainError> {
        self.check()
    }

    fn get(&self, id: &str) -> Result<Option<Secret<Vec<u8>>>, KeychainError> {
        self.check()?;
        Ok(self.items.lock().unwrap().get(id).cloned().map(Secret::new))
    }

    fn set(&self, id: &str, value: &Secret<Vec<u8>>) -> Result<(), KeychainError> {
        self.check()?;
        self.items
            .lock()
            .unwrap()
            .insert(id.to_owned(), value.expose_secret().clone());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), KeychainError> {
        self.check()?;
        self.items.lock().unwrap().remove(id);
        Ok(())
    }
}

fn password(text: &str) -> Secret<String> {
    Secret::new(text.to_owned())
}

fn bytes(text: &str) -> Secret<Vec<u8>> {
    Secret::new(text.as_bytes().to_vec())
}

struct Fixture {
    vault: Vault,
    store: SharedStore,
    keychain: Arc<FakeKeychain>,
}

fn fixture() -> Fixture {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let keychain = Arc::new(FakeKeychain::default());
    let vault = Vault::with_kdf_params(Arc::clone(&store), keychain.clone(), SMALL);
    Fixture {
        vault,
        store,
        keychain,
    }
}

fn meta_of(store: &SharedStore) -> Meta {
    let guard = store.lock().unwrap();
    Meta::decode(&guard.vault_meta().get().unwrap().unwrap().envelope).unwrap()
}

#[tokio::test]
async fn create_lock_unlock_and_status() {
    let f = fixture();
    assert!(!f.vault.status().await.unwrap().exists);
    f.vault.create(&password(PASSWORD)).await.unwrap();
    let status = f.vault.status().await.unwrap();
    assert!(status.exists && status.unlocked && !status.device_key_enabled);
    assert!(matches!(
        f.vault.create(&password(PASSWORD)).await,
        Err(VaultError::AlreadyExists)
    ));
    f.vault.lock();
    assert!(!f.vault.status().await.unwrap().unlocked);
    f.vault.unlock(&password(PASSWORD)).await.unwrap();
    assert!(f.vault.is_unlocked());
}

#[tokio::test]
async fn unlock_without_a_vault_says_so() {
    let f = fixture();
    assert!(matches!(
        f.vault.unlock(&password(PASSWORD)).await,
        Err(VaultError::NotCreated)
    ));
}

#[tokio::test]
async fn wrong_password_fails_before_any_record_is_opened() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault
        .put(RecordKind::ApiKey, "k", &bytes("secret"))
        .await
        .unwrap();
    f.vault.lock();
    let error = f
        .vault
        .unlock(&password("not the right password"))
        .await
        .unwrap_err();
    assert!(matches!(error, VaultError::PasswordWrong));
    assert_eq!(error.code(), "vault.password.wrong");
    assert!(!f.vault.is_unlocked());
    assert!(matches!(
        f.vault.get(RecordKind::ApiKey, "k").await,
        Err(VaultError::Locked)
    ));
}

#[tokio::test]
async fn a_damaged_check_value_is_refused_even_with_the_right_password() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault.lock();
    let mut meta = meta_of(&f.store);
    meta.check.ct[0] ^= 1;
    f.store
        .lock()
        .unwrap()
        .vault_meta()
        .update(VaultMetaPatch {
            envelope: RequiredPatch::Set(meta.encode().unwrap()),
        })
        .unwrap();
    assert!(matches!(
        f.vault.unlock(&password(PASSWORD)).await,
        Err(VaultError::Corrupt)
    ));
}

#[tokio::test]
async fn a_newer_envelope_version_is_refused() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault.lock();
    let mut meta = meta_of(&f.store);
    meta.v = 2;
    f.store
        .lock()
        .unwrap()
        .vault_meta()
        .update(VaultMetaPatch {
            envelope: RequiredPatch::Set(meta.encode().unwrap()),
        })
        .unwrap();
    let error = f.vault.unlock(&password(PASSWORD)).await.unwrap_err();
    assert!(matches!(error, VaultError::UnsupportedVersion { found: 2 }));
    assert_eq!(error.code(), "vault.version");
}

#[tokio::test]
async fn creation_rejects_short_and_common_passwords() {
    let f = fixture();
    let short = f.vault.create(&password("short one")).await.unwrap_err();
    assert!(matches!(
        short,
        VaultError::PasswordWeak(WeakPassword::TooShort)
    ));
    assert_eq!(short.code(), "vault.password.weak");
    let common = f.vault.create(&password("123qweasdzxc")).await.unwrap_err();
    assert!(matches!(
        common,
        VaultError::PasswordWeak(WeakPassword::Common)
    ));
    assert!(matches!(
        f.vault.create(&password("1QAZ2WSX3EDC")).await,
        Err(VaultError::PasswordWeak(WeakPassword::Common))
    ));
    assert!(!f.vault.status().await.unwrap().exists);
}

#[tokio::test]
async fn records_round_trip_and_revisions_bump() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    assert_eq!(
        f.vault
            .put(RecordKind::CredentialProfile, "a", &bytes("one"))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        f.vault
            .put(RecordKind::CredentialProfile, "a", &bytes("two"))
            .await
            .unwrap(),
        2
    );
    f.vault
        .put(RecordKind::CredentialProfile, "b", &bytes("x"))
        .await
        .unwrap();
    f.vault
        .put(RecordKind::SshKey, "k", &bytes("key"))
        .await
        .unwrap();
    let got = f
        .vault
        .get(RecordKind::CredentialProfile, "a")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.expose_secret(), b"two");
    assert!(
        f.vault
            .get(RecordKind::CredentialProfile, "zz")
            .await
            .unwrap()
            .is_none()
    );
    let listed = f.vault.list(RecordKind::CredentialProfile).await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|r| (r.id.as_str(), r.revision))
            .collect::<Vec<_>>(),
        [("a", 2), ("b", 1)]
    );
    assert!(matches!(
        f.vault.put(RecordKind::ApiKey, "a", &bytes("x")).await,
        Err(VaultError::KindMismatch)
    ));
    assert!(matches!(
        f.vault.get(RecordKind::ApiKey, "a").await,
        Err(VaultError::KindMismatch)
    ));
    assert!(matches!(
        f.vault.delete(RecordKind::ApiKey, "a").await,
        Err(VaultError::KindMismatch)
    ));
    assert!(
        f.vault
            .delete(RecordKind::CredentialProfile, "a")
            .await
            .unwrap()
    );
    assert!(
        !f.vault
            .delete(RecordKind::CredentialProfile, "a")
            .await
            .unwrap()
    );
    f.vault.lock();
    assert!(matches!(
        f.vault.put(RecordKind::ApiKey, "n", &bytes("x")).await,
        Err(VaultError::Locked)
    ));
    assert_eq!(f.vault.list(RecordKind::SshKey).await.unwrap().len(), 1);
}

#[test]
fn aad_binds_kind_id_and_revision() {
    let vdk = Key::random().unwrap();
    let stored = seal_record(&vdk, "api-key", "id-1", 3, b"value").unwrap();
    assert_eq!(
        open_record(&vdk, "api-key", "id-1", 3, &stored).unwrap(),
        b"value"
    );
    for (kind, id, revision) in [
        ("api-key", "id-1", 4),
        ("api-key", "id-2", 3),
        ("ssh-key", "id-1", 3),
    ] {
        assert!(matches!(
            open_record(&vdk, kind, id, revision, &stored),
            Err(VaultError::Corrupt)
        ));
    }
    let mut flipped = stored.clone();
    *flipped.last_mut().unwrap() ^= 1;
    assert!(open_record(&vdk, "api-key", "id-1", 3, &flipped).is_err());
    assert!(open_record(&Key::random().unwrap(), "api-key", "id-1", 3, &stored).is_err());
}

#[test]
fn record_envelope_layout_is_version_alg_nonce_ciphertext() {
    let vdk = Key::random().unwrap();
    let stored = seal_record(&vdk, "api-key", "i", 1, b"abc").unwrap();
    assert_eq!((stored[0], stored[1]), (1, 1));
    assert_eq!(stored.len(), 2 + 24 + 3 + 16);
    let mut future = stored.clone();
    future[0] = 2;
    assert!(matches!(
        open_record(&vdk, "api-key", "i", 1, &future),
        Err(VaultError::UnsupportedVersion { found: 2 })
    ));
    assert!(matches!(
        open_record(&vdk, "api-key", "i", 1, &stored[..20]),
        Err(VaultError::Corrupt)
    ));
}

#[tokio::test]
async fn a_blob_moved_to_another_row_fails_to_open() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault
        .put(RecordKind::ApiKey, "a", &bytes("alpha"))
        .await
        .unwrap();
    f.vault
        .put(RecordKind::ApiKey, "b", &bytes("beta"))
        .await
        .unwrap();
    {
        let store = f.store.lock().unwrap();
        let a = store.vault_records().get("a").unwrap().unwrap();
        store
            .vault_records()
            .update(
                "b",
                VaultRecordPatch {
                    revision: RequiredPatch::Keep,
                    envelope: RequiredPatch::Set(a.envelope),
                },
            )
            .unwrap();
    }
    assert!(matches!(
        f.vault.get(RecordKind::ApiKey, "b").await,
        Err(VaultError::Corrupt)
    ));
    assert_eq!(
        f.vault
            .get(RecordKind::ApiKey, "a")
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        b"alpha"
    );
    // A revision rewritten under the same ciphertext also fails.
    f.store
        .lock()
        .unwrap()
        .vault_records()
        .update(
            "a",
            VaultRecordPatch {
                revision: RequiredPatch::Set(9),
                envelope: RequiredPatch::Keep,
            },
        )
        .unwrap();
    assert!(matches!(
        f.vault.get(RecordKind::ApiKey, "a").await,
        Err(VaultError::Corrupt)
    ));
}

/// 10^6 sealed values in release builds; the debug build checks a thousand so
/// `cargo test` stays quick, like the terminal throughput test.
#[test]
fn nonces_are_unique_over_a_million_writes_release() {
    let count: usize = if cfg!(debug_assertions) {
        1_000
    } else {
        1_000_000
    };
    let vdk = Key::random().unwrap();
    let mut seen = std::collections::HashSet::with_capacity(count);
    let started = std::time::Instant::now();
    for index in 0..count {
        let id = format!("record-{}", index % 64);
        let stored = seal_record(&vdk, "api-key", &id, 1, b"v").unwrap();
        let mut nonce = [0_u8; 24];
        nonce.copy_from_slice(&stored[2..26]);
        assert!(seen.insert(nonce), "nonce repeated at write {index}");
    }
    println!(
        "{count} writes sealed with unique nonces in {:.3?}",
        started.elapsed()
    );
    assert_eq!(seen.len(), count);
}

#[tokio::test]
async fn lock_zeroizes_the_key_held_by_the_slot() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    assert_ne!(f.vault.key_slot_bytes(), [0; 32]);
    f.vault.lock();
    assert_eq!(f.vault.key_slot_bytes(), [0; 32]);
    assert!(matches!(
        f.vault.get(RecordKind::ApiKey, "x").await,
        Err(VaultError::Locked)
    ));
    f.vault.unlock(&password(PASSWORD)).await.unwrap();
    assert_ne!(f.vault.key_slot_bytes(), [0; 32]);
}

#[tokio::test]
async fn device_key_needs_both_the_keychain_item_and_the_vault_file() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault
        .put(RecordKind::ApiKey, "k", &bytes("v"))
        .await
        .unwrap();
    assert_eq!(
        f.vault.device_key_availability().await,
        DeviceKeyAvailability::Available
    );
    f.vault.enable_device_key().await.unwrap();
    assert!(f.vault.status().await.unwrap().device_key_enabled);
    assert_eq!(f.keychain.item_count(), 1);

    f.vault.lock();
    f.vault.unlock_with_device_key().await.unwrap();
    assert_eq!(
        f.vault
            .get(RecordKind::ApiKey, "k")
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        b"v"
    );

    // File present, keychain item gone.
    let name = f.keychain.only_name();
    let item = f.keychain.items.lock().unwrap().remove(&name).unwrap();
    f.vault.lock();
    assert!(matches!(
        f.vault.unlock_with_device_key().await,
        Err(VaultError::DeviceKeyMissing)
    ));
    // A different key under the same name does not open the wrap either.
    f.keychain
        .items
        .lock()
        .unwrap()
        .insert(name.clone(), vec![7; 32]);
    assert!(matches!(
        f.vault.unlock_with_device_key().await,
        Err(VaultError::DeviceKeyMissing)
    ));
    f.keychain.items.lock().unwrap().insert(name, item.clone());
    f.vault.unlock_with_device_key().await.unwrap();

    // Keychain item present, wrap absent from the file.
    f.vault.disable_device_key().await.unwrap();
    assert_eq!(f.keychain.item_count(), 0);
    f.keychain
        .items
        .lock()
        .unwrap()
        .insert("vault-device-key/x".into(), item);
    f.vault.lock();
    let error = f.vault.unlock_with_device_key().await.unwrap_err();
    assert!(matches!(error, VaultError::DeviceKeyDisabled));
    assert!(!f.vault.is_unlocked());
}

#[tokio::test]
async fn an_unavailable_keychain_changes_nothing() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.keychain.unavailable.store(true, Ordering::SeqCst);
    assert!(matches!(
        f.vault.device_key_availability().await,
        DeviceKeyAvailability::Unavailable { .. }
    ));
    let before = meta_of(&f.store).encode().unwrap();
    let error = f.vault.enable_device_key().await.unwrap_err();
    assert_eq!(error.code(), "vault.keychain.unavailable");
    assert_eq!(meta_of(&f.store).encode().unwrap(), before);
    assert!(!f.vault.status().await.unwrap().device_key_enabled);
}

#[tokio::test]
async fn enabling_the_device_key_again_replaces_the_item() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault.enable_device_key().await.unwrap();
    let first = f.keychain.only_name();
    f.vault.enable_device_key().await.unwrap();
    assert_eq!(f.keychain.item_count(), 1);
    assert_ne!(f.keychain.only_name(), first);
    f.vault.lock();
    f.vault.unlock_with_device_key().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn cooldown_follows_the_schedule_and_skips_argon2_while_running() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault.lock();
    let wrong = password("a different password entirely");
    for _ in 0..5 {
        assert!(matches!(
            f.vault.unlock(&wrong).await,
            Err(VaultError::PasswordWrong)
        ));
    }
    // Even the right password is refused during the cooldown.
    let error = f.vault.unlock(&password(PASSWORD)).await.unwrap_err();
    assert!(matches!(
        error,
        VaultError::Cooldown {
            retry_after_secs: 60
        }
    ));
    assert_eq!(error.code(), "vault.cooldown");
    tokio::time::advance(Duration::from_secs(59)).await;
    assert!(matches!(
        f.vault.unlock(&password(PASSWORD)).await,
        Err(VaultError::Cooldown {
            retry_after_secs: 1
        })
    ));
    tokio::time::advance(Duration::from_secs(1)).await;
    // The sixth wrong password doubles it.
    assert!(matches!(
        f.vault.unlock(&wrong).await,
        Err(VaultError::PasswordWrong)
    ));
    assert!(matches!(
        f.vault.unlock(&wrong).await,
        Err(VaultError::Cooldown {
            retry_after_secs: 120
        })
    ));
    tokio::time::advance(Duration::from_secs(120)).await;
    f.vault.unlock(&password(PASSWORD)).await.unwrap();
    // Success resets the count.
    f.vault.lock();
    assert!(matches!(
        f.vault.unlock(&wrong).await,
        Err(VaultError::PasswordWrong)
    ));
    f.vault.unlock(&password(PASSWORD)).await.unwrap();
}

#[tokio::test]
async fn change_password_rewraps_only_and_leaves_records_alone() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault
        .put(RecordKind::ApiKey, "k", &bytes("v"))
        .await
        .unwrap();
    let before = f
        .store
        .lock()
        .unwrap()
        .vault_records()
        .get("k")
        .unwrap()
        .unwrap();
    let new = password("another long passphrase 42");
    assert!(matches!(
        f.vault
            .change_password(&password("wrong wrong wrong"), &new)
            .await,
        Err(VaultError::PasswordWrong)
    ));
    assert!(matches!(
        f.vault
            .change_password(&password(PASSWORD), &password("short"))
            .await,
        Err(VaultError::PasswordWeak(_))
    ));
    f.vault
        .change_password(&password(PASSWORD), &new)
        .await
        .unwrap();
    assert_eq!(
        f.store
            .lock()
            .unwrap()
            .vault_records()
            .get("k")
            .unwrap()
            .unwrap(),
        before
    );
    f.vault.lock();
    assert!(matches!(
        f.vault.unlock(&password(PASSWORD)).await,
        Err(VaultError::PasswordWrong)
    ));
    f.vault.unlock(&new).await.unwrap();
    assert_eq!(
        f.vault
            .get(RecordKind::ApiKey, "k")
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        b"v"
    );
    f.vault.lock();
    assert!(matches!(
        f.vault.change_password(&new, &new).await,
        Err(VaultError::Locked)
    ));
}

#[tokio::test]
async fn unlock_rewraps_when_the_stored_parameters_differ() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault.lock();
    let raised = KdfParams {
        m_kib: 64,
        t: 2,
        p: 1,
    };
    let upgraded = Vault::with_kdf_params(Arc::clone(&f.store), f.keychain.clone(), raised);
    let salt_before = meta_of(&f.store).kdf.salt;
    upgraded.unlock(&password(PASSWORD)).await.unwrap();
    let meta = meta_of(&f.store);
    assert_eq!(meta.kdf.params(), raised);
    assert_ne!(meta.kdf.salt, salt_before);
    upgraded.lock();
    upgraded.unlock(&password(PASSWORD)).await.unwrap();
}

#[tokio::test]
async fn reencrypt_rotates_the_key_and_rewrites_every_record() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault.enable_device_key().await.unwrap();
    f.vault
        .put(RecordKind::ApiKey, "a", &bytes("alpha"))
        .await
        .unwrap();
    f.vault
        .put(RecordKind::SshKey, "b", &bytes("beta"))
        .await
        .unwrap();
    let old_key = f.vault.key_slot_bytes();
    let old_rows = f.store.lock().unwrap().vault_records().list().unwrap();
    assert!(matches!(
        f.vault.reencrypt(&password("not it at all, no")).await,
        Err(VaultError::PasswordWrong)
    ));
    f.vault.reencrypt(&password(PASSWORD)).await.unwrap();
    assert_ne!(f.vault.key_slot_bytes(), old_key);
    let new_rows = f.store.lock().unwrap().vault_records().list().unwrap();
    for (old, new) in old_rows.iter().zip(&new_rows) {
        assert_eq!((&old.id, old.revision), (&new.id, new.revision));
        assert_ne!(old.envelope, new.envelope);
    }
    f.vault.lock();
    f.vault.unlock(&password(PASSWORD)).await.unwrap();
    f.vault.lock();
    f.vault.unlock_with_device_key().await.unwrap();
    assert_eq!(
        f.vault
            .get(RecordKind::SshKey, "b")
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        b"beta"
    );
}

#[tokio::test]
async fn reencrypt_is_atomic() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault
        .put(RecordKind::ApiKey, "a", &bytes("alpha"))
        .await
        .unwrap();
    f.vault
        .put(RecordKind::ApiKey, "b", &bytes("beta"))
        .await
        .unwrap();
    f.vault
        .put(RecordKind::ApiKey, "c", &bytes("gamma"))
        .await
        .unwrap();
    // Damage the last record so the rewrite fails after "a" and "b" were rewritten.
    {
        let store = f.store.lock().unwrap();
        let mut envelope = store.vault_records().get("c").unwrap().unwrap().envelope;
        *envelope.last_mut().unwrap() ^= 1;
        store
            .vault_records()
            .update(
                "c",
                VaultRecordPatch {
                    revision: RequiredPatch::Keep,
                    envelope: RequiredPatch::Set(envelope),
                },
            )
            .unwrap();
    }
    let rows_before = f.store.lock().unwrap().vault_records().list().unwrap();
    let meta_before = f
        .store
        .lock()
        .unwrap()
        .vault_meta()
        .get()
        .unwrap()
        .unwrap()
        .envelope;
    let key_before = f.vault.key_slot_bytes();
    assert!(matches!(
        f.vault.reencrypt(&password(PASSWORD)).await,
        Err(VaultError::Corrupt)
    ));
    assert_eq!(
        f.store.lock().unwrap().vault_records().list().unwrap(),
        rows_before
    );
    assert_eq!(
        f.store
            .lock()
            .unwrap()
            .vault_meta()
            .get()
            .unwrap()
            .unwrap()
            .envelope,
        meta_before
    );
    assert_eq!(f.vault.key_slot_bytes(), key_before);
    assert_eq!(
        f.vault
            .get(RecordKind::ApiKey, "a")
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        b"alpha"
    );
}

#[tokio::test]
async fn wipe_removes_everything_including_the_keychain_item() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault.enable_device_key().await.unwrap();
    f.vault
        .put(RecordKind::ApiKey, "a", &bytes("alpha"))
        .await
        .unwrap();
    f.vault.wipe().await.unwrap();
    assert!(!f.vault.is_unlocked());
    assert_eq!(f.keychain.item_count(), 0);
    assert!(!f.vault.status().await.unwrap().exists);
    assert_eq!(
        f.store
            .lock()
            .unwrap()
            .vault_records()
            .list()
            .unwrap()
            .len(),
        0
    );
    f.vault.create(&password(PASSWORD)).await.unwrap();
}

#[tokio::test]
async fn deleting_a_record_clears_profile_references() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault
        .put(RecordKind::CredentialProfile, "cred-1", &bytes("v"))
        .await
        .unwrap();
    {
        let store = f.store.lock().unwrap();
        store
            .credential_profiles()
            .create(&nsn_store::NewCredentialProfile {
                id: "p".into(),
                name: "p".into(),
                kind: nsn_store::CredentialKind::Password,
                username: None,
                vault_record_id: Some("cred-1".into()),
                snmp_version: None,
                snmp_community_record_id: None,
                auto_commands: None,
                jump_host_id: None,
                jump_session_id: None,
                certificate_public_key: None,
                settings: nsn_store::ProfileSettings::default(),
                created_at: 0,
                updated_at: 0,
            })
            .unwrap();
    }
    assert!(
        f.vault
            .delete(RecordKind::CredentialProfile, "cred-1")
            .await
            .unwrap()
    );
    let profile = f
        .store
        .lock()
        .unwrap()
        .credential_profiles()
        .get("p")
        .unwrap()
        .unwrap();
    assert_eq!(profile.vault_record_id, None);
}

#[tokio::test]
async fn the_database_never_holds_plaintext() {
    let f = fixture();
    f.vault.create(&password(CANARY)).await.unwrap();
    f.vault
        .put(RecordKind::ApiKey, "a", &bytes(CANARY))
        .await
        .unwrap();
    let store = f.store.lock().unwrap();
    let mut stored = store.vault_meta().get().unwrap().unwrap().envelope;
    stored.extend(store.vault_records().get("a").unwrap().unwrap().envelope);
    assert!(!stored.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()));
}

#[tokio::test]
async fn errors_carry_stable_codes_and_no_secret_material() {
    let f = fixture();
    f.vault.create(&password(PASSWORD)).await.unwrap();
    f.vault.lock();
    let mut errors = vec![
        f.vault.unlock(&password(CANARY)).await.unwrap_err(),
        f.vault.create(&password(CANARY)).await.unwrap_err(),
        f.vault.get(RecordKind::ApiKey, CANARY).await.unwrap_err(),
    ];
    errors.push(
        f.vault
            .change_password(&password(CANARY), &password(CANARY))
            .await
            .unwrap_err(),
    );
    let codes: Vec<_> = errors.iter().map(UserFacing::code).collect();
    assert_eq!(
        codes,
        [
            "vault.password.wrong",
            "vault.exists",
            "vault.locked",
            "vault.locked"
        ]
    );
    for error in &errors {
        for text in [
            format!("{error}"),
            format!("{error:?}"),
            error.detail(),
            error.title().to_owned(),
        ] {
            assert!(!text.contains(CANARY));
        }
    }
}

#[test]
fn every_error_has_a_distinct_code() {
    let all = [
        VaultError::Locked,
        VaultError::NotCreated,
        VaultError::AlreadyExists,
        VaultError::PasswordWrong,
        VaultError::PasswordWeak(WeakPassword::Common),
        VaultError::Cooldown {
            retry_after_secs: 1,
        },
        VaultError::KeychainUnavailable { reason: "r".into() },
        VaultError::DeviceKeyDisabled,
        VaultError::DeviceKeyMissing,
        VaultError::KeychainCleanup { reason: "r".into() },
        VaultError::KindMismatch,
        VaultError::Corrupt,
        VaultError::UnsupportedVersion { found: 9 },
        VaultError::Store(nsn_store::StoreError::MissingEnvironment { variable: "X" }),
        VaultError::Internal,
    ];
    let codes: std::collections::HashSet<_> = all.iter().map(UserFacing::code).collect();
    assert_eq!(codes.len(), all.len());
    for error in &all {
        assert!(!error.title().is_empty() && !error.detail().is_empty());
        let _ = error.acted();
        let _ = error.next();
    }
}

/// On a headless Linux host there is no Secret Service. The real keychain must
/// report that, quickly, without panicking or hanging.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn real_keychain_without_a_secret_service_reports_unavailable() {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let vault = Vault::with_kdf_params(store, Arc::new(crate::keychain::OsKeychain::new()), SMALL);
    vault.create(&password(PASSWORD)).await.unwrap();
    let started = std::time::Instant::now();
    let availability = vault.device_key_availability().await;
    let enabled = vault.enable_device_key().await;
    assert!(started.elapsed() < Duration::from_secs(25));
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        let DeviceKeyAvailability::Unavailable { reason } = availability else {
            panic!("a Secret Service answered on a host without a session bus");
        };
        assert_ne!(reason, "");
        assert_eq!(enabled.unwrap_err().code(), "vault.keychain.unavailable");
        assert!(!vault.status().await.unwrap().device_key_enabled);
    }
    // Everything else keeps working.
    vault
        .put(RecordKind::ApiKey, "a", &bytes("v"))
        .await
        .unwrap();
    vault.lock();
    vault.unlock(&password(PASSWORD)).await.unwrap();
}
