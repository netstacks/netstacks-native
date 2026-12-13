//! The canary for the import from the old app (`docs/03` §3 and §8, `docs/11`
//! M2-T17): after an import, the old secrets are in the vault as ciphertext only.
//! No log, clip row, SQLite page or other file under the data directory holds
//! one in any encoding, and the private copy of the old database is gone.
//!
//! It is a binary of its own because the log is process-wide and `canary.rs`
//! starts it too.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nsn_backend::{Backend, WakeHub};
use nsn_backend_local::{ImportPlaces, LocalBackend};
use nsn_core::Secret;
use nsn_store::{DataDir, DataDirEnv, Platform};
use nsn_vault::{KdfParams, Keychain, KeychainError, SharedStore, Vault};

/// Every plaintext the fixture old database holds (`tests/fixtures/README.md`),
/// and its master password. The certificate key is in the old database but is
/// never imported; it must not appear either.
const OLD_SECRETS: [&str; 13] = [
    "old-master-password-2026",
    "OLDSECRET-pw-lab-admin",
    "OLDSECRET-snmp-ro",
    "OLDSECRET-snmp-rw",
    "OLDSECRET-passphrase-ops",
    "OLDSECRET-passphrase-ops2",
    "OLDSECRET-pw-console",
    "OLDSECRET-pw-session-override",
    "OLDSECRET-passphrase-session",
    "OLDSECRET-mapped-secret-command",
    "OLDSECRET-apikey-anthropic",
    "OLDSECRET-apikey-slack-saltB",
    "OLDSECRET-cert-private-key",
];

const DIGITS: &[u8; 16] = b"0123456789abcdef";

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

/// A directory that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!("nsn-canary-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The ways a secret could be written down: its bytes, as UTF-16, and as hex.
fn encodings(secret: &str) -> Vec<(&'static str, Vec<u8>)> {
    let utf16 = secret
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<u8>>();
    let hex = secret
        .bytes()
        .flat_map(|byte| {
            [
                char::from(DIGITS[usize::from(byte >> 4)]),
                char::from(DIGITS[usize::from(byte & 15)]),
            ]
        })
        .collect::<String>();
    vec![
        ("utf-8", secret.as_bytes().to_vec()),
        ("utf-16le", utf16),
        ("hex", hex.into_bytes()),
    ]
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Where each old secret is found in `bytes`, named `name`.
fn leaks(name: &str, bytes: &[u8]) -> Vec<String> {
    OLD_SECRETS
        .iter()
        .flat_map(|secret| {
            encodings(secret)
                .into_iter()
                .filter(|(_, needle)| contains(bytes, needle))
                .map(move |(encoding, _)| format!("{secret} ({encoding}) in {name}"))
        })
        .collect()
}

fn scan(data: &DataDir) -> Vec<String> {
    files_under(data.root())
        .into_iter()
        .flat_map(|path| {
            let name = path
                .strip_prefix(data.root())
                .expect("under the root")
                .to_string_lossy()
                .replace('\\', "/");
            leaks(&name, &std::fs::read(&path).expect("read"))
        })
        .collect()
}

#[test]
fn the_scanner_finds_a_secret_in_every_encoding() {
    for (_, encoded) in encodings(OLD_SECRETS[1]) {
        let mut bytes = vec![0_u8; 9];
        bytes.extend(&encoded);
        assert_eq!(leaks("page", &bytes).len(), 1);
    }
    assert_eq!(leaks("page", b"nothing to see"), Vec::<String>::new());
}

#[tokio::test]
async fn no_old_secret_reaches_a_log_a_clip_or_the_sqlite_files_after_an_import() {
    let home = TempDir::new("home");
    let directory = TempDir::new("data");
    let data = DataDir::new(directory.0.join("data"));
    std::fs::create_dir_all(data.root()).expect("data dir");
    let old_folder = home.0.join(".local/share/netstacks");
    std::fs::create_dir_all(&old_folder).expect("old folder");
    let old_db = old_folder.join("netstacks.db");
    std::fs::write(&old_db, include_bytes!("fixtures/old-netstacks.db")).expect("old database");

    let log = nsn_log::init(&data.logs_dir()).expect("logging starts");
    let store: SharedStore = Arc::new(Mutex::new(data.open_store().expect("store")));
    let vault = Vault::with_kdf_params(
        store.clone(),
        Arc::new(NoKeychain),
        KdfParams {
            m_kib: 32,
            t: 1,
            p: 1,
        },
    );
    vault
        .create(&Secret::new("a brand new master password 42".to_owned()))
        .await
        .expect("create the vault");
    let backend = LocalBackend::with_local_shell(
        &store,
        vault.clone(),
        Arc::new(WakeHub::new()),
        data.sftp_edit_dir(),
        None,
    )
    .with_import_places(ImportPlaces {
        platform: Platform::Linux,
        environment: DataDirEnv {
            xdg_data_home: None,
            home: Some(home.0.clone()),
            local_app_data: None,
        },
        database_override: None,
        scratch: data.root().to_path_buf(),
    });
    let importer = backend.netstacks_import().expect("an importer");
    let password = || Secret::new("old-master-password-2026".to_owned());
    importer
        .preview(old_db.clone(), password())
        .await
        .expect("preview");
    let report = importer
        .import(old_db.clone(), password())
        .await
        .expect("import");
    assert!(report.total() > 0);
    // A wrong password too: its failure is logged.
    assert!(
        importer
            .import(old_db, Secret::new("a wrong old password".to_owned()))
            .await
            .is_err()
    );
    drop(log);

    let mut found = scan(&data);
    {
        let store = store.lock().expect("store");
        assert_eq!(store.clips().list().expect("clips").len(), 0);
        let records = store.vault_records().list().expect("vault records");
        assert!(
            records.len() >= 10,
            "the secrets are in the vault: {}",
            records.len()
        );
        for record in &records {
            found.extend(leaks(
                &format!("vault record {}", record.id),
                &record.envelope,
            ));
        }
    }
    let names = files_under(data.root());
    assert!(
        names.iter().any(|path| path.ends_with("store.db"))
            && names
                .iter()
                .any(|path| path.to_string_lossy().contains("logs")),
        "the scan saw the database and the log: {names:?}"
    );
    // Closing the database checkpoints the -wal into the main file.
    drop((backend, vault, store));
    found.extend(scan(&data));
    assert!(found.is_empty(), "old secrets leaked: {found:#?}");
    let leftover = std::fs::read_dir(data.root())
        .expect("data dir")
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("netstacks-import-")
        });
    assert!(
        !leftover,
        "the private copy of the old database was removed"
    );
}
