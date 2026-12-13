//! The local topology library through `Backend::topology()`: files in a folder
//! beside the database, and nothing about them in the database (`docs/12` M3-T10).

use std::sync::{Arc, Mutex};

use nsn_backend::{Backend, WakeHub};
use nsn_backend_local::LocalBackend;
use nsn_core::{BackendError, Capabilities, Secret};
use nsn_store::{NewSetting, Store};
use nsn_topology::{DeviceDraft, TopologyLocation};
use nsn_vault::{KdfParams, Keychain, KeychainError, SharedStore, Vault};

const MARKER: &str = "zz-topology-marker-7f3a91c2";

struct NoKeychain;

impl Keychain for NoKeychain {
    fn probe(&self) -> Result<(), KeychainError> {
        Err(KeychainError::Unavailable("tests have no keychain".into()))
    }

    fn get(&self, _id: &str) -> Result<Option<Secret<Vec<u8>>>, KeychainError> {
        self.probe().map(|()| None)
    }

    fn set(&self, _id: &str, _value: &Secret<Vec<u8>>) -> Result<(), KeychainError> {
        self.probe()
    }

    fn delete(&self, _id: &str) -> Result<(), KeychainError> {
        self.probe()
    }
}

struct Harness {
    data: tempfile::TempDir,
    store: SharedStore,
    backend: LocalBackend,
}

fn harness() -> Harness {
    let data = tempfile::tempdir().expect("temp dir");
    let store: SharedStore = Arc::new(Mutex::new(
        Store::open(data.path().join("store.db")).expect("store"),
    ));
    let vault = Vault::with_kdf_params(
        store.clone(),
        Arc::new(NoKeychain),
        KdfParams {
            m_kib: 32,
            t: 1,
            p: 1,
        },
    );
    let backend = LocalBackend::new(
        &store,
        vault,
        Arc::new(WakeHub::new()),
        data.path().join("edit"),
    );
    Harness {
        data,
        store,
        backend,
    }
}

fn draft(name: &str) -> DeviceDraft {
    DeviceDraft {
        name: name.to_owned(),
        ..DeviceDraft::default()
    }
}

#[tokio::test]
async fn local_serves_the_library_beside_the_database_and_sets_the_capability() {
    let h = harness();
    assert!(
        h.backend
            .capabilities()
            .contains(Capabilities::TOPOLOGY_EDIT)
    );
    let library = h
        .backend
        .topology()
        .expect("the local backend serves topology");
    assert_eq!(library.folder(), h.data.path().join("topologies"));
    assert_eq!(library.list().await.expect("list").topologies.len(), 0);
    assert!(h.data.path().join("topologies").is_dir());
}

#[tokio::test]
async fn create_edit_rename_move_and_delete_through_the_backend() {
    let h = harness();
    let library = h.backend.topology().expect("topology");
    library
        .create_folder(String::new(), "Sites".into())
        .await
        .expect("folder");
    let entry = library
        .create("Sites".into(), "dc1".into())
        .await
        .expect("create");
    assert_eq!(entry.path, "Sites/dc1.drawio");
    assert_eq!(
        library
            .create("Sites".into(), "DC1".into())
            .await
            .unwrap_err(),
        BackendError::AlreadyExists {
            resource: "A topology or folder with that name".into()
        }
    );
    assert_eq!(
        library
            .create(String::new(), "a/b".into())
            .await
            .unwrap_err(),
        BackendError::InvalidInput {
            field: "name".into()
        }
    );
    let at = TopologyLocation::Library(entry.path);
    let mut loaded = library.read(at.clone()).await.expect("read");
    loaded.topology.add_device(draft("core-1"), 10);
    library
        .write(at.clone(), loaded.topology, Some(loaded.version))
        .await
        .expect("write");
    let renamed = library
        .rename("Sites/dc1.drawio".into(), "dc2".into())
        .await
        .expect("rename");
    let moved = library.move_to(renamed, String::new()).await.expect("move");
    assert_eq!(moved, "dc2.drawio");
    let read = library
        .read(TopologyLocation::Library(moved.clone()))
        .await
        .expect("read");
    assert_eq!(read.topology.name, "dc2");
    assert_eq!(read.topology.devices.len(), 1);
    library.delete(moved).await.expect("delete");
    assert_eq!(library.list().await.expect("list").topologies.len(), 0);
}

#[tokio::test]
async fn a_write_over_a_file_changed_on_disk_is_refused_with_its_own_error() {
    let h = harness();
    let library = h.backend.topology().expect("topology");
    let entry = library
        .create(String::new(), "t".into())
        .await
        .expect("create");
    let at = TopologyLocation::Library(entry.path.clone());
    let loaded = library.read(at.clone()).await.expect("read");
    std::fs::write(
        h.data.path().join("topologies").join(&entry.path),
        "changed by draw.io",
    )
    .expect("outside write");
    let error = library
        .write(at, loaded.topology, Some(loaded.version))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        BackendError::ChangedOnDisk {
            resource: "The topology file".into()
        }
    );
    let text =
        std::fs::read_to_string(h.data.path().join("topologies").join(entry.path)).expect("read");
    assert_eq!(text, "changed by draw.io");
}

fn database_bytes(h: &Harness) -> Vec<u8> {
    let mut all = Vec::new();
    for name in ["store.db", "store.db-wal", "store.db-shm"] {
        if let Ok(bytes) = std::fs::read(h.data.path().join(name)) {
            all.extend(bytes);
        }
    }
    all
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

/// Owner, 2026-12-13: no topology data in the database.
#[tokio::test]
async fn no_topology_data_reaches_sqlite() {
    let h = harness();
    // Control: the scan does see a marker that is written to the database.
    h.store
        .lock()
        .expect("store")
        .settings()
        .create(&NewSetting {
            key: "control.marker".into(),
            value: MARKER.into(),
            updated_at: 1,
        })
        .expect("seed");
    assert!(
        contains(&database_bytes(&h), MARKER),
        "the scan must see database text"
    );

    // Create, discover into, rename and delete a topology with the marker as a
    // device name, a folder name and a topology name.
    let marker_name = format!("{MARKER}-device");
    let library = h.backend.topology().expect("topology");
    library
        .create_folder(String::new(), format!("{MARKER}-folder"))
        .await
        .expect("folder");
    let entry = library
        .create(String::new(), format!("{MARKER}-topology"))
        .await
        .expect("create");
    let at = TopologyLocation::Library(entry.path.clone());
    let mut loaded = library.read(at.clone()).await.expect("read");
    let a = loaded.topology.add_device(draft(&marker_name), 10);
    let b = loaded.topology.add_device(draft("other"), 10);
    loaded.topology.add_link(
        nsn_topology::Endpoint::new(&a, "Gi0/1"),
        nsn_topology::Endpoint::new(&b, "Gi0/2"),
        nsn_topology::Protocol::Lldp,
        10,
    );
    library
        .write(at, loaded.topology, Some(loaded.version))
        .await
        .expect("write");
    let renamed = library
        .rename(entry.path, format!("{MARKER}-renamed"))
        .await
        .expect("rename");
    // The marker is in the file, so the file is where the data is.
    let file = std::fs::read_to_string(h.data.path().join("topologies").join(&renamed))
        .expect("read file");
    assert!(file.contains(&marker_name));
    assert!(!contains(&database_bytes(&h), &marker_name));
    library.delete(renamed).await.expect("delete");

    let bytes = database_bytes(&h);
    // The control marker is still there; no topology marker form is.
    for form in ["-device", "-folder", "-topology", "-renamed"] {
        assert!(
            !contains(&bytes, &format!("{MARKER}{form}")),
            "{form} reached the database"
        );
    }

    // No table relates to topology.
    let connection = rusqlite::Connection::open(h.data.path().join("store.db")).expect("open");
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'view', 'index')")
        .expect("prepare");
    let names: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .expect("query")
        .map(|row| row.expect("row"))
        .collect();
    assert_ne!(names.len(), 0);
    for name in &names {
        let lower = name.to_lowercase();
        for word in ["topolog", "drawio", "diagram", "device", "link_"] {
            assert!(!lower.contains(word), "table {name} relates to topology");
        }
    }
}
