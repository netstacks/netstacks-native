//! Session files, backup, seed, staged import and factory reset through the
//! `Backend` traits (`docs/11` M2-T15).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use nsn_backend::{Backend, ExportScope, SessionFileFormat, WakeHub};
use nsn_backend_local::LocalBackend;
use nsn_core::{BackendError, CredentialKind, NewJumpHost, Secret, SessionProtocol};
use nsn_store::{DataDir, NewCredentialProfile, Store};
use nsn_vault::{KdfParams, Keychain, KeychainError, RecordKind, SharedStore, Vault};

const OLD_FIXTURE: &str = include_str!("data/sessions-1.0.json");
const MASTER: &str = "correct horse battery staple 7";

#[derive(Default)]
struct FakeKeychain {
    items: Mutex<HashMap<String, Vec<u8>>>,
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
        self.items.lock().unwrap().remove(id);
        Ok(())
    }
}

struct Harness {
    backend: LocalBackend,
    store: SharedStore,
    keychain: Arc<FakeKeychain>,
}

fn harness_over(store: Store) -> Harness {
    let store: SharedStore = Arc::new(Mutex::new(store));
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
    let edit = std::env::temp_dir().join("nsn-data-files-test");
    let backend =
        LocalBackend::with_local_shell(&store, vault, Arc::new(WakeHub::new()), edit, None);
    Harness {
        backend,
        store,
        keychain,
    }
}

fn harness() -> Harness {
    harness_over(Store::open_in_memory().unwrap())
}

fn files(h: &Harness) -> &dyn nsn_backend::DataFiles {
    h.backend.data_files().expect("the local backend has files")
}

/// A credential profile and a jump host the files can name.
async fn with_names(h: &Harness) {
    h.store
        .lock()
        .unwrap()
        .credential_profiles()
        .create(&NewCredentialProfile {
            id: "prof".to_owned(),
            name: "lab-admin".to_owned(),
            kind: CredentialKind::Password,
            username: Some("netops-user".to_owned()),
            vault_record_id: None,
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
    h.backend
        .sessions()
        .create_jump_host(NewJumpHost {
            id: "jh".to_owned(),
            name: "bastion".to_owned(),
            host: "bastion.example.net".to_owned(),
            port: 22,
            credential_profile_id: Some("prof".to_owned()),
            parent_jump_host_id: None,
            position: 0,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .unwrap();
}

async fn import(h: &Harness, text: &str, into: Option<&str>) -> nsn_backend::ImportReport {
    files(h)
        .import_sessions(text.to_owned(), into.map(str::to_owned))
        .await
        .unwrap()
}

async fn export(h: &Harness, scope: ExportScope, format: SessionFileFormat) -> String {
    files(h).export_sessions(scope, format).await.unwrap()
}

/// The JSON of an export without its time stamp, as a value to compare.
fn without_time(text: &str) -> serde_json::Value {
    let mut value: serde_json::Value = serde_json::from_str(text).unwrap();
    value["exported_at"] = serde_json::Value::Null;
    value
}

/// A 2.0 file with every kind of session and every field the format keeps.
const RICH: &str = r#"{
  "version": "2.0",
  "format": "netstacks-sessions",
  "exported_at": "2026-12-12T10:00:00Z",
  "folders": [
    {"name": "Lab", "parent_name": null, "path": "Lab"},
    {"name": "Core", "parent_name": "Lab", "path": "Lab/Core"},
    {"name": "a/b", "parent_name": null, "path": "a\\/b"}
  ],
  "sessions": [
    {
      "name": "core-1", "folder_path": "Lab/Core", "protocol": "ssh",
      "host": "10.0.0.1", "port": 2222, "profile": "lab-admin", "jump_host": "bastion",
      "jump_session": null, "jump_direct": false, "cli_flavour": "ios",
      "sftp_start_path": "/var/tmp", "terminal_theme": null, "font_family": "Iosevka",
      "font_size": 13, "scrollback_lines": 5000, "local_echo": true, "auto_reconnect": false,
      "reconnect_delay": 9, "console_host": "oob.example.net", "console_port": 3001,
      "console_wake_delay_ms": 500, "console_protocol": "telnet", "console_profile": "lab-admin",
      "console_legacy_algorithms": false, "telnet_auto_login": false,
      "serial_device": null, "serial_baud_rate": null, "serial_data_bits": null,
      "serial_parity": null, "serial_stop_bits": null, "serial_flow_control": null,
      "legacy_algorithms": true, "keepalive_seconds": 30,
      "auto_commands": [{"command": "terminal length 0", "delay_ms": 100}],
      "osc52_policy": "only-copy", "log_to_file": true, "record": true,
      "agent_forwarding": true, "favorite": true,
      "forwards": [
        {"name": "web", "direction": "local", "listen_host": "127.0.0.1", "listen_port": 8443,
         "target_host": "10.0.0.1", "target_port": 443, "enabled": true},
        {"name": "socks", "direction": "dynamic", "listen_host": "127.0.0.1", "listen_port": 1080,
         "target_host": null, "target_port": null, "enabled": false}
      ]
    },
    {"name": "edge-1", "folder_path": "a\\/b", "protocol": "telnet", "host": "10.0.0.2",
     "port": 23, "telnet_auto_login": true, "auto_reconnect": true},
    {"name": "console-1", "folder_path": null, "protocol": "serial",
     "serial_device": "/dev/ttyUSB0", "serial_baud_rate": 115200, "serial_data_bits": 7,
     "serial_parity": "even", "serial_stop_bits": 2, "serial_flow_control": "hardware",
     "auto_reconnect": true},
    {"name": "leaf-1", "folder_path": "Lab", "protocol": "ssh", "host": "10.0.0.9", "jump_session": "core-1",
     "auto_reconnect": true},
    {"name": "shell", "protocol": "local", "auto_reconnect": true}
  ]
}"#;

#[tokio::test]
async fn a_json_file_round_trips_every_session_field_and_holds_no_credential() {
    let source = harness();
    with_names(&source).await;
    let report = import(&source, RICH, None).await;
    assert_eq!(
        (report.sessions_created, report.folders_created),
        (5, 3),
        "{:?}",
        report.warnings
    );
    assert_eq!(report.warnings, Vec::<String>::new());

    let exported = export(&source, ExportScope::All, SessionFileFormat::Json).await;
    for secret_like in ["netops-user", "password\":", "passphrase", "vault"] {
        assert!(
            !exported.contains(secret_like),
            "{secret_like} is in the file"
        );
    }
    let file = without_time(&exported);
    assert_eq!(file["version"], "2.0");
    assert_eq!(file["format"], "netstacks-sessions");
    let core = &file["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["name"] == "core-1")
        .unwrap()
        .clone();
    assert_eq!(core["profile"], "lab-admin");
    assert_eq!(core["jump_host"], "bastion");
    assert_eq!(core["jump_session"], serde_json::Value::Null);
    assert_eq!(core["folder_path"], "Lab/Core");
    assert_eq!(core["forwards"].as_array().unwrap().len(), 2);
    assert_eq!(core["auto_commands"][0]["command"], "terminal length 0");
    assert_eq!(core["favorite"], true);

    // The same names exist elsewhere: importing the export and exporting again
    // gives the same file.
    let second = harness();
    with_names(&second).await;
    let report = import(&second, &exported, None).await;
    assert_eq!(report.warnings, Vec::<String>::new());
    let again = export(&second, ExportScope::All, SessionFileFormat::Json).await;
    assert_eq!(without_time(&again), file);

    // And the catalogue holds what the file said.
    let snapshot = second.backend.sessions().list().await.unwrap();
    let serial = snapshot
        .sessions
        .iter()
        .find(|session| session.name == "console-1")
        .unwrap();
    assert_eq!(serial.protocol, SessionProtocol::Serial);
    assert_eq!(serial.serial_baud_rate, Some(115_200));
    assert_eq!(serial.serial_data_bits, Some(7));
    assert!(
        snapshot
            .folders
            .iter()
            .any(|folder| folder.name == "a/b" && folder.parent_id.is_none())
    );
    let core = snapshot
        .sessions
        .iter()
        .find(|session| session.name == "core-1")
        .unwrap();
    let leaf = snapshot
        .sessions
        .iter()
        .find(|session| session.name == "leaf-1")
        .unwrap();
    assert_eq!(leaf.jump_session_id.as_deref(), Some(core.id.as_str()));
    assert_eq!(core.jump_session_id, None);
    assert_eq!(core.jump_host_id.as_deref(), Some("jh"));
    assert_eq!(core.credential_profile_id.as_deref(), Some("prof"));
}

#[tokio::test]
async fn a_csv_with_quotes_commas_line_breaks_and_slashes_round_trips() {
    let source = harness();
    with_names(&source).await;
    let text = "name,host,port,folder,profile\n\
        \"core, \"\"one\"\"\",10.0.0.1,22,\"Lab/Core\",lab-admin\n\
        \"two\nlines\",10.0.0.2,23,\"sl\\/ash/Inner\",\n\
        plain,10.0.0.3,,,\n";
    let report = import(&source, text, None).await;
    assert_eq!(report.sessions_created, 3, "{:?}", report.warnings);
    assert_eq!(report.folders_created, 4);

    let csv = export(&source, ExportScope::All, SessionFileFormat::Csv).await;
    assert!(csv.starts_with(
        "name,host,port,folder,profile,console_host,console_port,console_protocol,console_profile,console_legacy_ssh,protocol\n"
    ));
    assert!(csv.contains("\"core, \"\"one\"\"\",10.0.0.1,22,Lab/Core,lab-admin"));

    let second = harness();
    with_names(&second).await;
    let report = import(&second, &csv, None).await;
    assert_eq!(report.sessions_created, 3, "{:?}", report.warnings);
    let names: Vec<String> = second
        .backend
        .sessions()
        .list()
        .await
        .unwrap()
        .sessions
        .into_iter()
        .map(|session| session.name)
        .collect();
    assert!(names.contains(&"core, \"one\"".to_owned()));
    assert!(names.contains(&"two\nlines".to_owned()));
    assert_eq!(
        csv,
        export(&second, ExportScope::All, SessionFileFormat::Csv).await
    );
}

#[tokio::test]
async fn the_old_one_point_zero_file_imports_as_ssh_with_its_warnings() {
    let h = harness();
    with_names(&h).await;
    let report = import(&h, OLD_FIXTURE, None).await;
    assert_eq!(report.sessions_created, 3);
    assert_eq!(report.folders_created, 2);
    let snapshot = h.backend.sessions().list().await.unwrap();
    for session in &snapshot.sessions {
        assert_eq!(session.protocol, SessionProtocol::Ssh, "{}", session.name);
    }
    let by_name = |name: &str| {
        snapshot
            .sessions
            .iter()
            .find(|session| session.name == name)
            .unwrap()
    };
    let lab = snapshot
        .folders
        .iter()
        .find(|folder| folder.name == "Lab")
        .unwrap();
    let core = snapshot
        .folders
        .iter()
        .find(|folder| folder.name == "Core")
        .unwrap();
    assert_eq!(core.parent_id.as_deref(), Some(lab.id.as_str()));
    let rtr = by_name("core-rtr-1");
    assert_eq!(rtr.folder_id.as_deref(), Some(lab.id.as_str()));
    assert_eq!(rtr.credential_profile_id.as_deref(), Some("prof"));
    assert_eq!(rtr.jump_host_id.as_deref(), Some("jh"));
    assert_eq!(rtr.font_size, Some(14));
    assert_eq!(rtr.console_host.as_deref(), Some("oob.example.net"));
    assert_eq!(rtr.console_protocol, Some(SessionProtocol::Telnet));
    assert_eq!(
        by_name("core-sw-3").folder_id.as_deref(),
        Some(core.id.as_str()),
        "a bare folder name finds the folder the list puts it in"
    );
    let forwards = h
        .backend
        .tunnels()
        .unwrap()
        .list_for_session(&rtr.id)
        .await
        .unwrap();
    assert_eq!(forwards.len(), 2);
    assert!(forwards.iter().any(|forward| forward.listen_port == 8443
        && forward.target_port == Some(443)
        && forward.enabled));
    assert!(
        forwards
            .iter()
            .any(|forward| forward.listen_port == 1080 && !forward.enabled)
    );
    assert!(by_name("edge-sw-2").credential_profile_id.is_none());
    assert_eq!(by_name("edge-sw-2").port, Some(2222));

    let said = report.warnings.join("\n");
    assert!(
        said.contains("Session 'edge-sw-2': the profile 'no-such-profile' was not found"),
        "{said}"
    );
    assert!(said.contains("the console profile 'missing-console-login' was not found"));
    assert!(
        said.contains("1 mapped keys and snippets") || said.contains("2 mapped keys and snippets")
    );
}

#[tokio::test]
async fn folder_and_session_exports_cover_their_scope_and_import_into_a_folder() {
    let h = harness();
    with_names(&h).await;
    import(&h, RICH, None).await;
    let snapshot = h.backend.sessions().list().await.unwrap();
    let lab = snapshot
        .folders
        .iter()
        .find(|folder| folder.name == "Lab")
        .unwrap();
    let core = snapshot
        .sessions
        .iter()
        .find(|session| session.name == "core-1")
        .unwrap();

    let folder_file = without_time(
        &export(
            &h,
            ExportScope::Folder(lab.id.clone()),
            SessionFileFormat::Json,
        )
        .await,
    );
    let names: Vec<&str> = folder_file["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|folder| folder["path"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Lab", "Lab/Core"]);
    assert_eq!(folder_file["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(
        folder_file["folders"][0]["parent_name"],
        serde_json::Value::Null
    );

    let one = without_time(
        &export(
            &h,
            ExportScope::Session(core.id.clone()),
            SessionFileFormat::Json,
        )
        .await,
    );
    assert_eq!(one["sessions"].as_array().unwrap().len(), 1);
    assert!(matches!(
        files(&h)
            .export_sessions(ExportScope::Session("nope".into()), SessionFileFormat::Csv)
            .await,
        Err(BackendError::NotFound { .. })
    ));

    // Import the folder's file into a new folder: it nests under it.
    let target = h
        .backend
        .sessions()
        .create_folder(nsn_core::NewFolder {
            id: "target".into(),
            name: "Imported".into(),
            parent_id: None,
            position: 9,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .unwrap();
    let mut sendable = folder_file.clone();
    sendable["exported_at"] = "2026-12-12T10:00:00Z".into();
    let text = serde_json::to_string(&sendable).unwrap();
    let report = import(&h, &text, Some(&target.id)).await;
    assert_eq!(report.sessions_created, 2, "{:?}", report.warnings);
    assert_eq!(report.folders_created, 2);
    let after = h.backend.sessions().list().await.unwrap();
    let inner = after
        .folders
        .iter()
        .find(|folder| folder.name == "Lab" && folder.parent_id.as_deref() == Some("target"))
        .expect("Lab under Imported");
    assert!(
        after.folders.iter().any(|folder| folder.name == "Core"
            && folder.parent_id.as_deref() == Some(inner.id.as_str()))
    );

    assert!(matches!(
        files(&h)
            .import_sessions(text, Some("no-such-folder".into()))
            .await,
        Err(BackendError::NotFound { .. })
    ));
}

#[tokio::test]
async fn unreadable_files_are_refused_and_bad_rows_are_reported_not_fatal() {
    let h = harness();
    for bad in [
        "",
        "{ not json",
        "{\"format\":\"something-else\",\"version\":\"2.0\"}",
        "{\"format\":\"netstacks-sessions\",\"version\":\"9.0\"}",
        "name,port\nr,22\n",
    ] {
        assert!(
            matches!(
                files(&h).import_sessions(bad.to_owned(), None).await,
                Err(BackendError::InvalidInput { .. })
            ),
            "{bad:?}"
        );
    }
    let report = import(
        &h,
        "name,host,port,protocol\nok,h1,22,\nbad-port,h2,99999,\n,h3,22,\nno-host,,22,\nodd,h4,22,gopher\nlocal-one,,,local\n",
        None,
    )
    .await;
    assert_eq!(report.sessions_created, 3, "{:?}", report.warnings);
    let said = report.warnings.join("\n");
    assert!(said.contains("the port 99999 is not 1 to 65535"), "{said}");
    assert!(said.contains("Row 4: skipped, it has no name or no host"));
    assert!(said.contains("Row 5: skipped, it has no name or no host"));
    assert!(said.contains("the protocol \"gopher\" is not one of"));
    let template = files(&h).csv_template();
    let report = import(&h, &template, None).await;
    assert_eq!(report.sessions_created, 4);
    assert_eq!(report.folders_created, 2);
    assert!(
        report
            .warnings
            .iter()
            .all(|warning| warning.contains("not found"))
    );
}

// ---- backup, seed, import and reset -------------------------------------

struct Disk {
    dir: std::path::PathBuf,
    data: DataDir,
}

impl Disk {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "nsn-data-files-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data = DataDir::new(dir.join("data"));
        Self { dir, data }
    }

    fn open(&self) -> Harness {
        harness_over(self.data.open_store().unwrap())
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A vault with one record holding `marker`, a profile that points at it, a clip
/// and a session.
async fn fill(h: &Harness, marker: &str) {
    with_names(h).await;
    let vault = h.backend.vault().unwrap();
    vault.create(&Secret::new(MASTER.to_owned())).await.unwrap();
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
            &Secret::new(marker.as_bytes().to_vec()),
        )
        .await
        .unwrap();
    let store = h.store.lock().unwrap();
    store
        .credential_profiles()
        .update(
            "prof",
            nsn_store::CredentialProfilePatch {
                vault_record_id: nsn_store::Patch::Set("rec-1".to_owned()),
                ..Default::default()
            },
            2,
        )
        .unwrap();
    store
        .clips()
        .create(&nsn_store::NewClip {
            id: "clip-1".into(),
            content: "show run".into(),
            source: "tab".into(),
            session_id: None,
            created_at: 1,
            pinned: false,
        })
        .unwrap();
    store
        .settings()
        .put(&nsn_store::NewSetting {
            key: "sessions.recents".into(),
            value: "[\"recent-host\"]".into(),
            updated_at: 1,
        })
        .unwrap();
    store
        .settings()
        .put(&nsn_store::NewSetting {
            key: "terminal.font_size".into(),
            value: "15".into(),
            updated_at: 1,
        })
        .unwrap();
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[tokio::test]
async fn a_backup_keeps_the_vault_and_a_seed_holds_none_of_it() {
    let disk = Disk::new("seed");
    let h = disk.open();
    fill(&h, "SEEDMARKER-ab12cd34ef56").await;
    let backup = disk.dir.join("backup.db");
    let seed = disk.dir.join("seed.db");
    assert_eq!(
        files(&h).database_location(),
        Some(disk.data.database_path())
    );
    files(&h).export_backup(backup.clone()).await.unwrap();
    files(&h).export_seed(seed.clone()).await.unwrap();
    #[cfg(unix)]
    {
        assert_eq!(mode(&backup), 0o600);
        assert_eq!(mode(&seed), 0o600);
    }

    let seed_bytes = std::fs::read(&seed).unwrap();
    assert!(!contains(&seed_bytes, b"SEEDMARKER"));
    assert!(!contains(&seed_bytes, b"show run"));
    assert!(!contains(&seed_bytes, b"recent-host"));
    let seed_store = Store::open(&seed).unwrap();
    assert_eq!(seed_store.vault_records().list().unwrap(), vec![]);
    assert!(seed_store.vault_meta().get().unwrap().is_none());
    assert_eq!(seed_store.clips().list().unwrap(), vec![]);
    assert!(
        seed_store
            .settings()
            .get("sessions.recents")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        seed_store
            .settings()
            .get("terminal.font_size")
            .unwrap()
            .unwrap()
            .value,
        "15",
        "settings stay"
    );
    let profile = seed_store
        .credential_profiles()
        .get("prof")
        .unwrap()
        .unwrap();
    assert_eq!(profile.name, "lab-admin", "the profile stays");
    assert_eq!(profile.vault_record_id, None, "its secret is gone");

    // The backup keeps the vault, still encrypted: the marker is not in it.
    let backup_bytes = std::fs::read(&backup).unwrap();
    assert!(!contains(&backup_bytes, b"SEEDMARKER"));
    let backup_store = Store::open(&backup).unwrap();
    assert_eq!(backup_store.vault_records().list().unwrap().len(), 1);
    assert!(backup_store.vault_meta().get().unwrap().is_some());
    assert_eq!(backup_store.clips().list().unwrap().len(), 1);
}

#[tokio::test]
async fn an_imported_database_waits_for_the_next_start_and_is_swapped_with_a_backup() {
    let disk = Disk::new("import");
    let other = Disk::new("import-source");
    {
        let source = other.open();
        with_names(&source).await;
        import(&source, RICH, None).await;
        files(&source)
            .export_backup(other.dir.join("export.db"))
            .await
            .unwrap();
    }

    let h = disk.open();
    fill(&h, "KEEPME-9988776655").await;
    files(&h)
        .stage_database(other.dir.join("export.db"))
        .await
        .unwrap();
    assert!(nsn_store::has_staged(&disk.data.database_path()));
    // Nothing changed yet.
    assert_eq!(h.backend.sessions().list().await.unwrap().sessions, vec![]);
    drop(h);

    // The next start: write-ahead files may be there, the swap copes.
    let h = disk.open();
    let snapshot = h.backend.sessions().list().await.unwrap();
    assert_eq!(snapshot.sessions.len(), 5);
    assert!(!nsn_store::has_staged(&disk.data.database_path()));
    let backups: Vec<_> = std::fs::read_dir(disk.data.root())
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("store.db.bak-"))
        .collect();
    assert_eq!(backups.len(), 1, "{backups:?}");
    let old = Store::open(disk.data.root().join(&backups[0])).unwrap();
    assert_eq!(old.vault_records().list().unwrap().len(), 1);
}

#[tokio::test]
async fn a_database_from_a_newer_version_or_not_a_database_is_refused_and_nothing_is_staged() {
    let disk = Disk::new("refuse");
    let h = disk.open();
    let newer = disk.dir.join("newer.db");
    newer_database(&newer);
    let text = disk.dir.join("notes.txt");
    std::fs::write(&text, b"these are not the bytes of a database, sorry").unwrap();
    for source in [newer, text, disk.dir.join("absent.db")] {
        let refused = files(&h).stage_database(source.clone()).await;
        assert!(
            matches!(refused, Err(BackendError::InvalidInput { .. })),
            "{source:?}: {refused:?}"
        );
    }
    assert!(!nsn_store::has_staged(&disk.data.database_path()));
}

/// A database whose schema is newer than this build's: a real backup with a
/// higher `user_version`, which is the 4-byte big-endian integer at offset 60.
fn newer_database(path: &Path) {
    let dir = path.parent().unwrap().join("scratch-newer");
    std::fs::create_dir_all(&dir).unwrap();
    Store::open(dir.join("s.db"))
        .unwrap()
        .backup_to(path)
        .unwrap();
    let mut bytes = std::fs::read(path).unwrap();
    let raised = nsn_store::SCHEMA_VERSION + 1;
    bytes[60..64].copy_from_slice(&raised.to_be_bytes());
    std::fs::write(path, bytes).unwrap();
}

#[tokio::test]
async fn a_factory_reset_backs_up_then_starts_empty() {
    let disk = Disk::new("reset");
    let h = disk.open();
    fill(&h, "RESETMARKER-0011223344").await;
    import(&h, RICH, None).await;
    files(&h).stage_factory_reset().await.unwrap();
    assert!(nsn_store::has_staged(&disk.data.database_path()));
    drop(h);

    let h = disk.open();
    let snapshot = h.backend.sessions().list().await.unwrap();
    assert!(snapshot.sessions.is_empty() && snapshot.folders.is_empty());
    assert!(!h.backend.vault().unwrap().status().await.unwrap().exists);
    let backups: Vec<_> = std::fs::read_dir(disk.data.root())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("store.db.bak-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    let old = Store::open(backups[0].path()).unwrap();
    assert_eq!(old.saved_sessions().list().unwrap().len(), 5);
    assert_eq!(old.vault_records().list().unwrap().len(), 1);
}

#[tokio::test]
async fn an_in_memory_store_has_no_file_to_stage() {
    let h = harness();
    assert_eq!(files(&h).database_location(), None);
    assert!(matches!(
        files(&h).stage_factory_reset().await,
        Err(BackendError::Unavailable { .. })
    ));
}
