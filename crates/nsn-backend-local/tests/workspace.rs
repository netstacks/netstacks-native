//! The workspace state and the vault wipe through the `Backend` traits
//! (`docs/11` M2-T14).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use nsn_backend::{Backend, WakeHub};
use nsn_backend_local::LocalBackend;
use nsn_core::{BackendError, CredentialKind, Secret};
use nsn_store::{NewCredentialProfile, NewWindowLayout, Store};
use nsn_vault::{KdfParams, Keychain, KeychainError, RecordKind, SharedStore, Vault};

const MASTER: &str = "correct horse battery staple 7";

/// An in-memory keychain that can be told to fail a delete.
#[derive(Default)]
struct FakeKeychain {
    items: Mutex<HashMap<String, Vec<u8>>>,
    refuse_delete: AtomicBool,
}

impl FakeKeychain {
    fn count(&self) -> usize {
        self.items.lock().unwrap().len()
    }
}

impl Keychain for FakeKeychain {
    fn probe(&self) -> Result<(), KeychainError> {
        Ok(())
    }

    fn get(&self, id: &str) -> Result<Option<Secret<Vec<u8>>>, KeychainError> {
        Ok(self.items.lock().unwrap().get(id).cloned().map(Secret::new))
    }

    fn set(&self, id: &str, value: &Secret<Vec<u8>>) -> Result<(), KeychainError> {
        self.items
            .lock()
            .unwrap()
            .insert(id.to_owned(), value.expose_secret().clone());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), KeychainError> {
        if self.refuse_delete.load(Ordering::SeqCst) {
            return Err(KeychainError::Failed("the fake refuses".into()));
        }
        self.items.lock().unwrap().remove(id);
        Ok(())
    }
}

struct Harness {
    backend: LocalBackend,
    store: SharedStore,
    keychain: Arc<FakeKeychain>,
    _edit: std::path::PathBuf,
}

fn harness() -> Harness {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let keychain = Arc::new(FakeKeychain::default());
    let vault = Vault::with_kdf_params(
        store.clone(),
        keychain.clone(),
        KdfParams {
            m_kib: 32,
            t: 1,
            p: 1,
        },
    );
    let edit = std::env::temp_dir().join("nsn-workspace-test");
    let backend =
        LocalBackend::with_local_shell(&store, vault, Arc::new(WakeHub::new()), edit.clone(), None);
    Harness {
        backend,
        store,
        keychain,
        _edit: edit,
    }
}

fn state(h: &Harness) -> &dyn nsn_backend::WorkspaceState {
    h.backend.workspace_state().expect("local keeps state")
}

#[tokio::test]
async fn application_state_round_trips_and_stays_out_of_the_settings() {
    let h = harness();
    assert_eq!(state(&h).state("palette.history").await.unwrap(), None);
    state(&h)
        .set_state("palette.history", "[\"action:NewTab\"]".to_owned())
        .await
        .unwrap();
    state(&h)
        .set_state("palette.history", "[\"session:s1\"]".to_owned())
        .await
        .unwrap();
    assert_eq!(
        state(&h).state("palette.history").await.unwrap().as_deref(),
        Some("[\"session:s1\"]")
    );
    assert_eq!(h.store.lock().unwrap().settings().list().unwrap(), vec![]);
    assert!(matches!(
        state(&h).set_state("", "x".to_owned()).await,
        Err(BackendError::InvalidInput { .. })
    ));
}

#[tokio::test]
async fn a_layout_is_saved_listed_opened_renamed_and_deleted() {
    let h = harness();
    // The row of the last run is not a saved layout.
    h.store
        .lock()
        .unwrap()
        .window_layouts()
        .create(&NewWindowLayout {
            id: "last-session".into(),
            name: "Last session".into(),
            definition: "{}".into(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
    assert_eq!(state(&h).layouts().await.unwrap(), vec![]);
    let saved = state(&h)
        .save_layout("  Core site  ".to_owned(), "{\"v\":1}".to_owned())
        .await
        .unwrap();
    assert_eq!(saved.name, "Core site");
    assert_eq!(state(&h).layouts().await.unwrap(), vec![saved.clone()]);
    assert_eq!(
        state(&h).layout(&saved.id).await.unwrap().as_deref(),
        Some("{\"v\":1}")
    );
    assert_eq!(state(&h).layout("last-session").await.unwrap(), None);

    assert!(matches!(
        state(&h)
            .save_layout("core SITE".to_owned(), "{}".to_owned())
            .await,
        Err(BackendError::InvalidInput { .. })
    ));
    assert!(matches!(
        state(&h)
            .save_layout("   ".to_owned(), "{}".to_owned())
            .await,
        Err(BackendError::InvalidInput { .. })
    ));
    let other = state(&h)
        .save_layout("Lab".to_owned(), "{}".to_owned())
        .await
        .unwrap();
    assert!(matches!(
        state(&h)
            .rename_layout(&other.id, "core site".to_owned())
            .await,
        Err(BackendError::InvalidInput { .. })
    ));
    assert!(
        state(&h)
            .rename_layout(&saved.id, "CORE site".to_owned())
            .await
            .unwrap()
    );
    assert!(
        !state(&h)
            .rename_layout("layout-missing", "X".to_owned())
            .await
            .unwrap()
    );
    let names: Vec<String> = state(&h)
        .layouts()
        .await
        .unwrap()
        .into_iter()
        .map(|layout| layout.name)
        .collect();
    assert_eq!(names, ["CORE site", "Lab"]);

    assert!(state(&h).delete_layout(&saved.id).await.unwrap());
    assert!(!state(&h).delete_layout(&saved.id).await.unwrap());
    assert!(!state(&h).delete_layout("last-session").await.unwrap());
    assert_eq!(state(&h).layouts().await.unwrap().len(), 1);
}

async fn vault_with_a_profile(h: &Harness) {
    let vault = h.backend.vault().expect("vault");
    vault.create(&Secret::new(MASTER.to_owned())).await.unwrap();
    vault.enable_device_key().await.unwrap();
    assert_eq!(h.keychain.count(), 1);
    // A second `Vault` over the store writes the profile's record.
    let writer = Vault::with_kdf_params(
        h.store.clone(),
        h.keychain.clone(),
        KdfParams {
            m_kib: 32,
            t: 1,
            p: 1,
        },
    );
    writer
        .unlock(&Secret::new(MASTER.to_owned()))
        .await
        .unwrap();
    writer
        .put(
            RecordKind::CredentialProfile,
            "rec-1",
            &Secret::new(b"hunter2".to_vec()),
        )
        .await
        .unwrap();
    h.store
        .lock()
        .unwrap()
        .credential_profiles()
        .create(&NewCredentialProfile {
            id: "prof".to_owned(),
            name: "Lab login".to_owned(),
            kind: CredentialKind::Password,
            username: Some("admin".to_owned()),
            vault_record_id: Some("rec-1".to_owned()),
            snmp_version: None,
            snmp_community_record_id: None,
            auto_commands: None,
            jump_host_id: None,
            jump_session_id: None,
            certificate_public_key: None,
            settings: nsn_core::ProfileSettings::default(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
}

#[tokio::test]
async fn wiping_the_vault_removes_its_data_and_keychain_item_and_keeps_profile_metadata() {
    let h = harness();
    vault_with_a_profile(&h).await;
    h.backend.vault().unwrap().wipe().await.unwrap();

    let status = h.backend.vault().unwrap().status().await.unwrap();
    assert!(!status.exists && !status.unlocked && !status.device_key_enabled);
    assert_eq!(h.keychain.count(), 0, "the keychain item is removed");
    {
        let store = h.store.lock().unwrap();
        assert!(store.vault_meta().get().unwrap().is_none());
        assert_eq!(store.vault_records().list().unwrap(), vec![]);
        let profile = store.credential_profiles().get("prof").unwrap().unwrap();
        assert_eq!(profile.name, "Lab login");
        assert_eq!(profile.username.as_deref(), Some("admin"));
        assert_eq!(profile.vault_record_id, None, "its secret is cleared");
    }
    // A new vault can be made.
    h.backend
        .vault()
        .unwrap()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_keychain_that_refuses_still_leaves_the_vault_wiped_and_says_so() {
    let h = harness();
    vault_with_a_profile(&h).await;
    h.keychain.refuse_delete.store(true, Ordering::SeqCst);
    let failure = h.backend.vault().unwrap().wipe().await.unwrap_err();
    assert_eq!(failure.code, "vault.keychain.cleanup");
    // The data went in one transaction before the keychain was touched.
    let store = h.store.lock().unwrap();
    assert!(store.vault_meta().get().unwrap().is_none());
    assert_eq!(store.vault_records().list().unwrap(), vec![]);
    assert_eq!(h.keychain.count(), 1, "only the keychain item is left");
}

#[tokio::test]
async fn wiping_where_there_is_no_vault_does_nothing() {
    let h = harness();
    h.backend.vault().unwrap().wipe().await.unwrap();
    assert!(!h.backend.vault().unwrap().status().await.unwrap().exists);
}
