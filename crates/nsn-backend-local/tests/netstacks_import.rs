//! Import from `NetStacks Terminal` (`docs/11` M2-T17): the fixture old database
//! (`tests/fixtures/old-netstacks.db`, see its README) is imported through the
//! `Backend` traits into a real store and vault.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nsn_backend::{Backend, ImportItem, NetStacksReport, OLD_PASSWORD_FIELD, WakeHub};
use nsn_backend_local::{ImportPlaces, LocalBackend};
use nsn_core::{BackendError, CredentialKind, Secret, SessionProtocol, TunnelDirection};
use nsn_store::{DataDir, DataDirEnv, Platform, Store};
use nsn_vault::{KdfParams, Keychain, KeychainError, RecordKind, SharedStore, Vault};
use sha2::{Digest, Sha256};

const FIXTURE: &[u8] = include_bytes!("fixtures/old-netstacks.db");
const OLD_PASSWORD: &str = "old-master-password-2026";
const NEW_PASSWORD: &str = "a brand new master password 42";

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

/// A folder under the system temporary folder, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "nsn-netstacks-import-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The fixture's identifiers: `<letter>0000000-0000-4000-8000-<12 digits>`.
fn id(letter: char, number: u32) -> String {
    format!("{letter}0000000-0000-4000-8000-{number:012}")
}

struct Rig {
    /// The fake home: the old database is under its `.local/share/netstacks`.
    home: Temp,
    data: DataDir,
    _data_dir: Temp,
    store: SharedStore,
    vault: Vault,
    backend: LocalBackend,
    old_db: PathBuf,
    key_file: PathBuf,
}

impl Rig {
    fn new() -> Self {
        let home = Temp::new();
        let data_dir = Temp::new();
        let data = DataDir::new(data_dir.path().join("data"));
        std::fs::create_dir_all(data.root()).unwrap();
        let old_folder = home.path().join(".local/share/netstacks");
        std::fs::create_dir_all(&old_folder).unwrap();
        let old_db = old_folder.join("netstacks.db");
        std::fs::write(&old_db, FIXTURE).unwrap();
        // The key profile that reads a file on disk.
        let key_file = home.path().join("id_fixture");
        std::fs::write(
            &key_file,
            "-----BEGIN OPENSSH PRIVATE KEY-----\nfixture-only-not-a-real-key\n-----END OPENSSH PRIVATE KEY-----\n",
        )
        .unwrap();
        rusqlite::Connection::open(&old_db)
            .unwrap()
            .execute(
                "UPDATE credential_profiles SET key_path = ?1 WHERE key_path = 'KEYPATH_PLACEHOLDER'",
                [key_file.to_str().unwrap()],
            )
            .unwrap();
        let store: SharedStore = Arc::new(Mutex::new(data.open_store().unwrap()));
        let vault = Vault::with_kdf_params(
            store.clone(),
            Arc::new(NoKeychain),
            KdfParams {
                m_kib: 32,
                t: 1,
                p: 1,
            },
        );
        let backend = LocalBackend::with_local_shell(
            &store,
            vault.clone(),
            Arc::new(WakeHub::new()),
            data.sftp_edit_dir(),
            None,
        )
        .with_import_places(places(home.path(), data.root()));
        Self {
            home,
            data,
            _data_dir: data_dir,
            store,
            vault,
            backend,
            old_db,
            key_file,
        }
    }

    fn importer(&self) -> &dyn nsn_backend::NetStacksImport {
        self.backend.netstacks_import().expect("an importer")
    }

    async fn create_vault(&self) {
        self.vault
            .create(&Secret::new(NEW_PASSWORD.to_owned()))
            .await
            .unwrap();
    }

    async fn import(&self) -> NetStacksReport {
        self.importer()
            .import(self.old_db.clone(), Secret::new(OLD_PASSWORD.to_owned()))
            .await
            .unwrap()
    }

    async fn secret(&self, kind: RecordKind, record: &str) -> Option<String> {
        self.vault.get(kind, record).await.unwrap().map(|bytes| {
            String::from_utf8(bytes.expose_secret().clone()).expect("the record is text")
        })
    }

    fn with_store<T>(&self, work: impl FnOnce(&Store) -> T) -> T {
        work(&self.store.lock().unwrap())
    }
}

fn places(home: &Path, scratch: &Path) -> ImportPlaces {
    ImportPlaces {
        platform: Platform::Linux,
        environment: DataDirEnv {
            xdg_data_home: None,
            home: Some(home.to_path_buf()),
            local_app_data: None,
        },
        database_override: None,
        scratch: scratch.to_path_buf(),
    }
}

fn digest(path: &Path) -> String {
    use std::fmt::Write as _;
    Sha256::digest(std::fs::read(path).unwrap())
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

fn created(report: &NetStacksReport, item: ImportItem) -> usize {
    report
        .created
        .iter()
        .find(|(known, _)| *known == item)
        .map_or(0, |(_, count)| *count)
}

/// The host keys the old app wrote, and one line of a standard form it left alone.
fn write_known_hosts(home: &Path) {
    let ssh = home.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    let key = |body: &str| {
        use base64::Engine as _;
        let mut blob = 11_u32.to_be_bytes().to_vec();
        blob.extend_from_slice(b"ssh-ed25519");
        blob.extend_from_slice(body.as_bytes());
        base64::engine::general_purpose::STANDARD.encode(blob)
    };
    std::fs::write(
        ssh.join("known_hosts"),
        format!(
            "10.0.0.1:22 ssh-ed25519 {}\ncore.lab.example:2222 ssh-ed25519 {}\n[plain.example]:22 ssh-ed25519 {}\n",
            key("one"),
            key("two"),
            key("standard")
        ),
    )
    .unwrap();
}

#[allow(clippy::too_many_lines)] // one round trip, read top to bottom
#[tokio::test]
async fn every_secret_table_round_trips_into_the_new_vault() {
    let rig = Rig::new();
    write_known_hosts(rig.home.path());
    rig.create_vault().await;
    let report = rig.import().await;

    // Every table is mapped: one created row per old row.
    for (item, count) in [
        (ImportItem::Folders, 3),
        (ImportItem::CredentialProfiles, 4),
        (ImportItem::JumpHosts, 1),
        (ImportItem::Sessions, 4),
        (ImportItem::Tunnels, 4),
        (ImportItem::Snippets, 2),
        (ImportItem::HighlightRules, 2),
        (ImportItem::MappedKeys, 2),
        (ImportItem::ApiKeys, 2),
        (ImportItem::Shortcuts, 1),
        (ImportItem::HostKeys, 2),
    ] {
        assert_eq!(created(&report, item), count, "{item:?}");
    }
    assert_eq!(report.skipped, 0);

    // Every secret decrypts from the new vault to the fixture's value.
    let p = |n| id('p', n);
    assert_eq!(
        rig.secret(RecordKind::CredentialProfile, &format!("{}:password", p(1)))
            .await
            .as_deref(),
        Some("OLDSECRET-pw-lab-admin")
    );
    assert_eq!(
        rig.secret(
            RecordKind::CredentialProfile,
            &format!("{}:snmp-communities", p(1))
        )
        .await
        .as_deref(),
        Some(r#"["OLDSECRET-snmp-ro","OLDSECRET-snmp-rw"]"#)
    );
    assert_eq!(
        rig.secret(
            RecordKind::CredentialProfile,
            &format!("{}:key-passphrase", p(2))
        )
        .await
        .as_deref(),
        Some("OLDSECRET-passphrase-ops")
    );
    assert_eq!(
        rig.secret(
            RecordKind::CredentialProfile,
            &format!("{}:key-passphrase", p(3))
        )
        .await
        .as_deref(),
        Some("OLDSECRET-passphrase-ops2")
    );
    assert_eq!(
        rig.secret(RecordKind::CredentialProfile, &format!("{}:password", p(4)))
            .await
            .as_deref(),
        Some("OLDSECRET-pw-console")
    );
    assert_eq!(
        rig.secret(RecordKind::SshKey, &format!("{}:key", p(3)))
            .await
            .as_deref(),
        Some(std::fs::read_to_string(&rig.key_file).unwrap().as_str())
    );
    assert_eq!(
        rig.secret(
            RecordKind::SessionOverride,
            &format!("{}:override", id('s', 1))
        )
        .await
        .as_deref(),
        Some("OLDSECRET-pw-session-override")
    );
    assert_eq!(
        rig.secret(
            RecordKind::SessionOverride,
            &format!("{}:override-passphrase", id('s', 3))
        )
        .await
        .as_deref(),
        Some("OLDSECRET-passphrase-session")
    );
    assert_eq!(
        rig.secret(RecordKind::ApiKey, "ai.anthropic")
            .await
            .as_deref(),
        Some("OLDSECRET-apikey-anthropic")
    );
    assert_eq!(
        rig.secret(RecordKind::ApiKey, "integration.slack")
            .await
            .as_deref(),
        Some("OLDSECRET-apikey-slack-saltB")
    );
    let mapped = rig.backend.mapped_keys().expect("mapped keys");
    assert_eq!(
        mapped.reveal(&id('m', 2)).await.unwrap().expose_secret(),
        "OLDSECRET-mapped-secret-command"
    );
    // The certificate state is the controller's: it was never decrypted or kept.
    assert!(
        report
            .not_imported
            .iter()
            .any(|line| line.contains("certificate"))
    );
    assert_eq!(
        report
            .not_imported
            .iter()
            .filter(|line| line.contains("CLI flavor"))
            .count(),
        1
    );
}

#[allow(clippy::too_many_lines)] // one table after another, read top to bottom
#[tokio::test]
async fn rows_keep_their_ids_hierarchy_references_and_settings() {
    let rig = Rig::new();
    rig.create_vault().await;
    let report = rig.import().await;
    rig.with_store(|store| {
        let folders = store.folders().list().unwrap();
        assert_eq!(folders.len(), 3, "the topology folder is left out");
        let core = store.folders().get(&id('f', 2)).unwrap().unwrap();
        assert_eq!(core.parent_id, Some(id('f', 1)));
        assert!(store.folders().get(&id('f', 4)).unwrap().is_none());

        let lab = store
            .credential_profiles()
            .get(&id('p', 1))
            .unwrap()
            .unwrap();
        assert_eq!(lab.kind, CredentialKind::Password);
        assert_eq!(lab.username.as_deref(), Some("admin"));
        assert_eq!(
            lab.vault_record_id,
            Some(format!("{}:password", id('p', 1)))
        );
        assert_eq!(
            lab.snmp_community_record_id,
            Some(format!("{}:snmp-communities", id('p', 1)))
        );
        assert_eq!(lab.jump_host_id, Some(id('j', 1)));
        assert_eq!(
            lab.auto_commands.as_deref(),
            Some(r#"["terminal length 0"]"#)
        );
        assert_eq!(lab.settings.terminal_theme_id.as_deref(), Some("dracula"));
        assert_eq!(lab.settings.font_family.as_deref(), Some("Fira Code"));
        assert_eq!(lab.settings.font_size, Some(13));
        assert_eq!(lab.settings.scrollback_lines, Some(5000));
        assert_eq!(lab.settings.reconnect_delay, Some(7));
        assert_eq!(lab.settings.keepalive_seconds, Some(20));
        assert_eq!(lab.settings.connect_timeout_seconds, Some(15));
        let missing = store
            .credential_profiles()
            .get(&id('p', 2))
            .unwrap()
            .unwrap();
        assert_eq!(missing.kind, CredentialKind::Key);
        assert_eq!(missing.vault_record_id, None, "no key file, no key record");
        assert_eq!(missing.settings.default_port, Some(2200));
        let on_disk = store
            .credential_profiles()
            .get(&id('p', 3))
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.vault_record_id, Some(format!("{}:key", id('p', 3))));

        let jump = store.jump_hosts().get(&id('j', 1)).unwrap().unwrap();
        assert_eq!(
            (jump.host.as_str(), jump.port),
            ("bastion.lab.example", 2222)
        );
        assert_eq!(jump.credential_profile_id, Some(id('p', 4)));

        let core_rtr = store.saved_sessions().get(&id('s', 1)).unwrap().unwrap();
        assert_eq!(core_rtr.folder_id, Some(id('f', 2)));
        assert_eq!(core_rtr.protocol, SessionProtocol::Ssh);
        assert_eq!(core_rtr.credential_profile_id, Some(id('p', 1)));
        assert_eq!(
            core_rtr.credential_override_id,
            Some(format!("{}:override", id('s', 1)))
        );
        assert_eq!(core_rtr.jump_host_id, Some(id('j', 1)));
        assert_eq!(core_rtr.terminal_theme_id.as_deref(), Some("nord"));
        assert_eq!(core_rtr.font_family.as_deref(), Some("JetBrains Mono"));
        assert_eq!(core_rtr.font_size, Some(12));
        assert_eq!(core_rtr.scrollback_lines, Some(20_000));
        assert!(core_rtr.local_echo && core_rtr.auto_reconnect && core_rtr.legacy_algorithms);
        assert_eq!(core_rtr.reconnect_delay, Some(9));
        assert_eq!(core_rtr.sftp_start_path.as_deref(), Some("flash:/"));
        assert_eq!(
            core_rtr.auto_commands.as_deref(),
            Some(r#"["show version","terminal length 0"]"#)
        );
        assert_eq!(core_rtr.console_host.as_deref(), Some("ts.lab.example"));
        assert_eq!(core_rtr.console_port, Some(7001));
        assert_eq!(core_rtr.console_protocol, Some(SessionProtocol::Telnet));
        assert_eq!(core_rtr.console_profile_id, Some(id('p', 4)));
        let forwards = store.tunnels().list_for_session(&id('s', 1)).unwrap();
        assert_eq!(forwards.len(), 3);
        let dynamic = forwards
            .iter()
            .find(|f| f.direction == TunnelDirection::Dynamic)
            .unwrap();
        assert_eq!((dynamic.listen_port, dynamic.enabled), (1080, false));
        assert_eq!(dynamic.target_host, None);
        let local = forwards
            .iter()
            .find(|f| f.direction == TunnelDirection::Local)
            .unwrap();
        assert_eq!(local.target_host.as_deref(), Some("10.0.0.9"));
        assert_eq!(local.target_port, Some(443));
        assert_eq!(local.listen_host, "127.0.0.1");

        let edge = store.saved_sessions().get(&id('s', 2)).unwrap().unwrap();
        assert_eq!(
            edge.jump_session_id,
            Some(id('s', 1)),
            "a jump through a session"
        );
        assert_eq!(
            edge.terminal_theme_id, None,
            "an unknown theme is left unset"
        );
        assert!(!edge.auto_reconnect);
        let telnet = store.saved_sessions().get(&id('s', 3)).unwrap().unwrap();
        assert_eq!(telnet.protocol, SessionProtocol::Telnet);
        assert_eq!(telnet.port, Some(23));
        assert_eq!(telnet.folder_id, None);
        let bare = store.saved_sessions().get(&id('s', 4)).unwrap().unwrap();
        assert_eq!(bare.credential_profile_id, None);

        let standalone = store.tunnels().get(&id('t', 1)).unwrap().unwrap();
        assert_eq!(standalone.session_id, None);
        assert_eq!(standalone.host.as_deref(), Some("db.lab.example"));
        assert_eq!(standalone.credential_profile_id, Some(id('p', 1)));
        assert_eq!(standalone.jump_host_id, Some(id('j', 1)));
        assert_eq!(
            (standalone.listen_port, standalone.target_port),
            (15_432, Some(5432))
        );
        assert!(standalone.auto_start);

        let global = store.snippets().get(&id('n', 1)).unwrap().unwrap();
        assert_eq!(
            (global.body.as_str(), global.host_filter.as_deref()),
            ("show version", None)
        );
        let scoped = store.snippets().get(&id('n', 2)).unwrap().unwrap();
        assert_eq!(
            scoped.host_filter.as_deref(),
            Some("10.0.0.1"),
            "the session's host"
        );

        let errors = store.highlight_rules().get(&id('h', 1)).unwrap().unwrap();
        assert!(errors.is_regex && errors.bold && errors.enabled);
        assert_eq!(errors.foreground.as_deref(), Some("#FF0000"));
        assert_eq!(errors.session_id, None);
        let core_only = store.highlight_rules().get(&id('h', 2)).unwrap().unwrap();
        assert_eq!(core_only.session_id, Some(id('s', 1)));
        assert!(!core_only.enabled && core_only.whole_word && core_only.case_sensitive);

        let plain = store.mapped_keys().get(&id('m', 1)).unwrap().unwrap();
        assert_eq!(
            (plain.chord.as_str(), plain.command.as_deref()),
            ("ctrl-shift-1", Some("uptime"))
        );
        let secret = store.mapped_keys().get(&id('m', 2)).unwrap().unwrap();
        assert_eq!(secret.command, None);
        assert!(secret.vault_record_id.is_some());
    });
    let shortcuts: HashMap<String, String> = rig
        .backend
        .settings()
        .unwrap()
        .with_prefix("keyboard.")
        .await
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(shortcuts["keyboard.macos.QuickConnect"], "shift-cmd-k");
    assert_eq!(shortcuts["keyboard.windows.QuickConnect"], "ctrl-shift-k");
    assert!(
        !shortcuts.keys().any(|key| key.ends_with(".OpenSettings")),
        "Settings keeps Ctrl+, so it can always be opened"
    );
    assert_eq!(
        shortcuts.len(),
        3,
        "the unmapped saveDocument is not written"
    );
    let notes = report.not_imported.join("\n");
    assert!(notes.contains("local storage"));
    assert!(notes.contains("1 recording"));
    assert!(notes.contains("ai.terminal_mode"));
    assert!(notes.contains("2 changed keyboard shortcuts"), "{notes}");
    let warnings = report.warnings.join("\n");
    assert!(warnings.contains("unknown-theme-xyz"));
    assert!(
        warnings.contains("shortcut for OpenSettings was not imported"),
        "a skipped shortcut is reported: {warnings}"
    );
    assert!(warnings.contains("no-profile-box"));
    assert!(warnings.contains("id_lab_missing"));
    assert!(!warnings.contains("OLDSECRET"));
}

#[tokio::test]
async fn a_wrong_old_password_is_refused_and_nothing_changes() {
    let rig = Rig::new();
    rig.create_vault().await;
    let wrong = || Secret::new("not the old password".to_owned());
    let refused = |error: BackendError| matches!(&error, BackendError::InvalidInput { field } if field == OLD_PASSWORD_FIELD);
    let preview = rig.importer().preview(rig.old_db.clone(), wrong()).await;
    assert!(refused(preview.unwrap_err()));
    let import = rig.importer().import(rig.old_db.clone(), wrong()).await;
    assert!(refused(import.unwrap_err()));
    rig.with_store(|store| {
        assert_eq!(store.saved_sessions().list().unwrap().len(), 0);
        assert_eq!(store.folders().list().unwrap().len(), 0);
    });
    assert_eq!(
        rig.vault
            .list(RecordKind::CredentialProfile)
            .await
            .unwrap()
            .len(),
        0
    );
}

#[tokio::test]
async fn a_second_run_skips_what_exists_and_says_how_many() {
    let rig = Rig::new();
    write_known_hosts(rig.home.path());
    rig.create_vault().await;
    let first = rig.import().await;
    let rows = |rig: &Rig| {
        rig.with_store(|store| {
            (
                store.saved_sessions().list().unwrap().len(),
                store.folders().list().unwrap().len(),
                store.tunnels().list().unwrap().len(),
                store.snippets().list().unwrap().len(),
                store.mapped_keys().list().unwrap().len(),
                store.vault_records().list().unwrap().len(),
            )
        })
    };
    let after_first = rows(&rig);
    let second = rig.import().await;
    assert_eq!(rows(&rig), after_first, "nothing was added twice");
    assert!(second.created.is_empty(), "{:?}", second.created);
    // Every row the first run created is skipped, forwards and shortcuts excepted
    // (they follow their session and the settings).
    assert!(
        second.skipped >= first.total() - 3 - 2,
        "{}",
        second.skipped
    );
    let preview = rig
        .importer()
        .preview(rig.old_db.clone(), Secret::new(OLD_PASSWORD.to_owned()))
        .await
        .unwrap();
    assert!(preview.existing >= 18, "{}", preview.existing);
}

#[tokio::test]
async fn the_old_files_are_never_touched_and_the_copy_is_removed() {
    let rig = Rig::new();
    rig.create_vault().await;
    let wal = rig.old_db.with_file_name("netstacks.db-wal");
    let shm = rig.old_db.with_file_name("netstacks.db-shm");
    // Side files as a running old app leaves them: empty ones are valid.
    std::fs::write(&wal, b"").unwrap();
    std::fs::write(&shm, b"").unwrap();
    let before = [digest(&rig.old_db), digest(&wal), digest(&shm)];
    let modified = std::fs::metadata(&rig.old_db).unwrap().modified().unwrap();
    rig.import().await;
    rig.importer()
        .preview(rig.old_db.clone(), Secret::new(OLD_PASSWORD.to_owned()))
        .await
        .unwrap();
    assert_eq!(before, [digest(&rig.old_db), digest(&wal), digest(&shm)]);
    assert_eq!(
        std::fs::metadata(&rig.old_db).unwrap().modified().unwrap(),
        modified
    );
    let leftover: Vec<_> = std::fs::read_dir(rig.data.root())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("netstacks-import-")
        })
        .collect();
    assert!(leftover.is_empty(), "the private copy is removed");
}

#[tokio::test]
async fn the_vault_must_exist_and_be_unlocked_first() {
    let rig = Rig::new();
    let import = || {
        rig.importer()
            .import(rig.old_db.clone(), Secret::new(OLD_PASSWORD.to_owned()))
    };
    assert!(matches!(
        import().await,
        Err(BackendError::NotFound { resource }) if resource == "vault"
    ));
    rig.create_vault().await;
    rig.vault.lock();
    assert!(matches!(import().await, Err(BackendError::VaultLocked)));
    rig.with_store(|store| assert_eq!(store.saved_sessions().list().unwrap().len(), 0));
}

#[tokio::test]
async fn the_first_run_offer_needs_no_vault_an_empty_catalogue_and_an_old_database() {
    let rig = Rig::new();
    let offer = || rig.importer().first_run_offer();
    assert_eq!(offer().await.unwrap(), Some(rig.old_db.clone()));
    rig.importer().decline_offer().await.unwrap();
    assert_eq!(
        offer().await.unwrap(),
        None,
        "a declined offer is not made again"
    );

    let second = Rig::new();
    second.create_vault().await;
    assert_eq!(
        second.importer().first_run_offer().await.unwrap(),
        None,
        "a vault exists"
    );

    let third = Rig::new();
    third.import_one_folder();
    assert_eq!(
        third.importer().first_run_offer().await.unwrap(),
        None,
        "the catalogue is not empty"
    );

    let fourth = Rig::new();
    std::fs::remove_file(&fourth.old_db).unwrap();
    assert_eq!(
        fourth.importer().first_run_offer().await.unwrap(),
        None,
        "no old database"
    );
}

impl Rig {
    fn import_one_folder(&self) {
        self.with_store(|store| {
            store
                .folders()
                .create(&nsn_core::NewFolder {
                    id: "mine".to_owned(),
                    name: "Mine".to_owned(),
                    parent_id: None,
                    position: 0,
                    created_at: 1,
                    updated_at: 1,
                })
                .unwrap();
        });
    }
}

#[tokio::test]
async fn the_database_is_found_by_the_environment_the_config_file_and_the_default() {
    let rig = Rig::new();
    let default = rig.old_db.clone();
    assert_eq!(rig.importer().find_database().await, Some(default.clone()));

    // `db_path` in config.json moves it.
    let moved = rig.home.path().join("moved/old.db");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::copy(&default, &moved).unwrap();
    std::fs::write(
        default.with_file_name("config.json"),
        format!("{{\"db_path\": {:?}}}", moved.to_str().unwrap()),
    )
    .unwrap();
    assert_eq!(rig.importer().find_database().await, Some(moved.clone()));

    // NETSTACKS_DB_PATH wins over both.
    let named = rig.home.path().join("named.db");
    std::fs::copy(&default, &named).unwrap();
    let mut with_env = places(rig.home.path(), rig.data.root());
    with_env.database_override = Some(named.clone());
    let backend = LocalBackend::with_local_shell(
        &rig.store,
        rig.vault.clone(),
        Arc::new(WakeHub::new()),
        rig.data.sftp_edit_dir(),
        None,
    )
    .with_import_places(with_env);
    assert_eq!(
        backend.netstacks_import().unwrap().find_database().await,
        Some(named)
    );
}

#[tokio::test]
async fn a_preview_counts_what_the_database_holds_without_writing() {
    let rig = Rig::new();
    let preview = rig
        .importer()
        .preview(rig.old_db.clone(), Secret::new(OLD_PASSWORD.to_owned()))
        .await
        .unwrap();
    let count = |item| {
        preview
            .found
            .iter()
            .find(|(known, _)| *known == item)
            .map_or(0, |(_, count)| *count)
    };
    assert_eq!(count(ImportItem::Sessions), 4);
    assert_eq!(count(ImportItem::Folders), 3);
    assert_eq!(count(ImportItem::Tunnels), 4);
    assert_eq!(count(ImportItem::ApiKeys), 2);
    assert_eq!(preview.existing, 0);
    assert_ne!(preview.not_imported.len(), 0);
    rig.with_store(|store| assert_eq!(store.saved_sessions().list().unwrap().len(), 0));
}
