//! Mapped keys in `store.db`; a secret command in the vault (`docs/11` M2-T13).

use async_trait::async_trait;
use nsn_backend::{MappedCommand, MappedKeyDraft, MappedKeyService, TermInput};
use nsn_core::{BackendError, MappedKey, Secret};
use nsn_log::warn;
use nsn_store::{MappedKeyPatch, NewMappedKey, Patch, RequiredPatch};
use nsn_vault::{RecordKind, Vault};
use tokio::sync::mpsc;
use zeroize::Zeroize;

use crate::db::{Db, correlation_id, now, vault_error};

/// The longest command stored, as for snippets.
const MAX_COMMAND_BYTES: usize = 64 * 1024;

/// The mapped keys over the shared store and the vault.
#[derive(Clone)]
pub(crate) struct LocalMappedKeys {
    db: Db,
    vault: Vault,
}

fn invalid(field: &str) -> BackendError {
    BackendError::InvalidInput {
        field: field.to_owned(),
    }
}

/// The vault record that holds the secret command of mapped key `id`.
fn record_id(id: &str) -> String {
    format!("mapped-key:{id}")
}

fn key(row: nsn_store::MappedKey) -> MappedKey {
    MappedKey {
        cleared: row.is_secret && row.vault_record_id.is_none(),
        id: row.id,
        chord: row.chord,
        description: row.description,
        command: row.command,
    }
}

/// The command as it is stored, once checked.
enum Checked {
    Plain(String),
    Secret(Secret<Vec<u8>>),
    KeepSecret,
}

fn check_command(command: MappedCommand) -> Result<Checked, BackendError> {
    match command {
        MappedCommand::Plain(text) => {
            if text.trim().is_empty() || text.len() > MAX_COMMAND_BYTES {
                return Err(invalid("command"));
            }
            Ok(Checked::Plain(text))
        }
        MappedCommand::Secret(text) => {
            let text = text.expose_secret();
            if text.trim().is_empty() || text.len() > MAX_COMMAND_BYTES {
                return Err(invalid("command"));
            }
            Ok(Checked::Secret(Secret::new(text.clone().into_bytes())))
        }
        MappedCommand::KeepSecret => Ok(Checked::KeepSecret),
    }
}

impl LocalMappedKeys {
    pub(crate) fn new(db: Db, vault: Vault) -> Self {
        Self { db, vault }
    }

    async fn row(&self, id: &str) -> Result<Option<nsn_store::MappedKey>, BackendError> {
        let id = id.to_owned();
        self.db
            .run("loading a mapped key", move |store| {
                store.mapped_keys().get(&id)
            })
            .await
    }

    /// Writing a secret needs an unlocked vault; say which way it is not.
    async fn require_unlocked(&self) -> Result<(), BackendError> {
        if self.vault.is_unlocked() {
            return Ok(());
        }
        match self.vault.status().await {
            Ok(status) if status.exists => Err(BackendError::VaultLocked),
            Ok(_) => Err(BackendError::NotFound {
                resource: "vault".to_owned(),
            }),
            Err(error) => Err(vault_error(&error)),
        }
    }

    /// Refuse a chord another mapped key holds.
    async fn require_free_chord(&self, chord: &str, own: Option<&str>) -> Result<(), BackendError> {
        let chord = chord.to_owned();
        let own = own.map(str::to_owned);
        let taken = self
            .db
            .run("checking a mapped key", move |store| {
                Ok(store
                    .mapped_keys()
                    .list()?
                    .iter()
                    .any(|row| row.chord == chord && Some(&row.id) != own.as_ref()))
            })
            .await?;
        if taken {
            return Err(invalid("chord"));
        }
        Ok(())
    }

    async fn drop_record(&self, record: &str) {
        if let Err(error) = self.vault.delete(RecordKind::MappedKey, record).await {
            // No key points at it any more; an orphan is harmless and rare.
            warn!(
                code = nsn_core::UserFacing::code(&error),
                "an unused vault record could not be removed"
            );
        }
    }

    /// The text of secret mapped key `id`, read inside the runtime.
    async fn secret_text(&self, id: &str) -> Result<Secret<String>, BackendError> {
        let not_found = || BackendError::NotFound {
            resource: "mapped key".to_owned(),
        };
        let row = self.row(id).await?.ok_or_else(not_found)?;
        // A key whose record Wipe Vault removed has nothing to read; refuse
        // before the vault is touched.
        let record = row
            .vault_record_id
            .filter(|_| row.is_secret)
            .ok_or_else(not_found)?;
        let bytes = self
            .vault
            .get(RecordKind::MappedKey, &record)
            .await
            .map_err(|error| vault_error(&error))?
            .ok_or_else(not_found)?;
        match String::from_utf8(bytes.expose_secret().clone()) {
            Ok(text) => Ok(Secret::new(text)),
            Err(error) => {
                let mut rejected = error.into_bytes();
                rejected.zeroize();
                Err(invalid("command"))
            }
        }
    }

    /// Pass a session's input on to its task, typing the command of each
    /// secret mapped key as Enter-terminated bytes.
    ///
    /// The bytes then take the path typed input takes, so Guard checks them in
    /// the task. A key that cannot be resolved (a locked vault, a deleted key)
    /// types nothing; the UI says so beforehand when the vault is locked.
    pub(crate) async fn forward(
        self,
        mut from_ui: mpsc::Receiver<TermInput>,
        to_task: mpsc::Sender<TermInput>,
    ) {
        while let Some(input) = from_ui.recv().await {
            let input = match input {
                TermInput::MappedKey(id) => match self.secret_text(&id).await {
                    Ok(command) => {
                        let mut bytes = command.expose_secret().clone().into_bytes();
                        bytes.push(b'\r');
                        TermInput::Bytes(bytes)
                    }
                    Err(error) => {
                        warn!(
                            code = nsn_core::UserFacing::code(&error),
                            "a mapped key could not be typed"
                        );
                        continue;
                    }
                },
                other => other,
            };
            if to_task.send(input).await.is_err() {
                break;
            }
        }
    }
}

#[async_trait]
impl MappedKeyService for LocalMappedKeys {
    async fn list(&self) -> Result<Vec<MappedKey>, BackendError> {
        self.db
            .run("loading mapped keys", |store| {
                Ok(store.mapped_keys().list()?.into_iter().map(key).collect())
            })
            .await
    }

    async fn create(&self, draft: MappedKeyDraft) -> Result<MappedKey, BackendError> {
        let chord = draft.chord.trim().to_owned();
        if chord.is_empty() {
            return Err(invalid("chord"));
        }
        let command = check_command(draft.command)?;
        self.require_free_chord(&chord, None).await?;
        let id = format!("mapped-key-{}", correlation_id());
        let (plain, record) = match command {
            Checked::Plain(text) => (Some(text), None),
            Checked::Secret(bytes) => {
                self.require_unlocked().await?;
                let record = record_id(&id);
                self.vault
                    .put(RecordKind::MappedKey, &record, &bytes)
                    .await
                    .map_err(|error| vault_error(&error))?;
                (None, Some(record))
            }
            Checked::KeepSecret => return Err(invalid("command")),
        };
        let description = draft.description.trim().to_owned();
        let row = NewMappedKey {
            id,
            chord,
            command: plain,
            description,
            is_secret: record.is_some(),
            vault_record_id: record.clone(),
            position: 0,
            created_at: now(),
            updated_at: now(),
        };
        let saved = self
            .db
            .run("saving a mapped key", move |store| {
                let repository = store.mapped_keys();
                let new = NewMappedKey {
                    position: repository.next_position()?,
                    ..row
                };
                repository.create(&new)?;
                Ok(MappedKey {
                    id: new.id,
                    chord: new.chord,
                    description: new.description,
                    command: new.command,
                    cleared: false,
                })
            })
            .await;
        if saved.is_err()
            && let Some(record) = record
        {
            self.drop_record(&record).await;
        }
        saved
    }

    async fn update(&self, id: &str, draft: MappedKeyDraft) -> Result<bool, BackendError> {
        let chord = draft.chord.trim().to_owned();
        if chord.is_empty() {
            return Err(invalid("chord"));
        }
        let command = check_command(draft.command)?;
        let Some(existing) = self.row(id).await? else {
            return Ok(false);
        };
        self.require_free_chord(&chord, Some(id)).await?;
        let record = record_id(id);
        let (command, is_secret, vault_record_id) = match command {
            Checked::Plain(text) => (Patch::Set(text), false, Patch::Clear),
            Checked::Secret(bytes) => {
                self.require_unlocked().await?;
                self.vault
                    .put(RecordKind::MappedKey, &record, &bytes)
                    .await
                    .map_err(|error| vault_error(&error))?;
                (Patch::Clear, true, Patch::Set(record.clone()))
            }
            Checked::KeepSecret if existing.is_secret && existing.vault_record_id.is_some() => {
                (Patch::Clear, true, Patch::Keep)
            }
            Checked::KeepSecret => return Err(invalid("command")),
        };
        let patch = MappedKeyPatch {
            chord: RequiredPatch::Set(chord),
            command,
            description: RequiredPatch::Set(draft.description.trim().to_owned()),
            is_secret: RequiredPatch::Set(is_secret),
            vault_record_id,
        };
        let key_id = id.to_owned();
        let updated = self
            .db
            .run("saving a mapped key", move |store| {
                store.mapped_keys().update(&key_id, patch, now())
            })
            .await?;
        if !is_secret && let Some(old) = existing.vault_record_id {
            self.drop_record(&old).await;
        }
        Ok(updated)
    }

    async fn delete(&self, id: &str) -> Result<bool, BackendError> {
        let existing = self.row(id).await?;
        let key_id = id.to_owned();
        let deleted = self
            .db
            .run("deleting a mapped key", move |store| {
                store.mapped_keys().delete(&key_id)
            })
            .await?;
        if let Some(record) = existing.and_then(|row| row.vault_record_id) {
            self.drop_record(&record).await;
        }
        Ok(deleted)
    }

    async fn reveal(&self, id: &str) -> Result<Secret<String>, BackendError> {
        self.secret_text(id).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use nsn_store::Store;
    use nsn_vault::{KdfParams, Keychain, KeychainError};

    use super::*;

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

    async fn keys(unlocked: bool) -> LocalMappedKeys {
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        let vault = Vault::with_kdf_params(
            Arc::clone(&store),
            Arc::new(NoKeychain),
            KdfParams {
                m_kib: 32,
                t: 1,
                p: 1,
            },
        );
        let password = Secret::new("correct horse battery staple".to_owned());
        vault.create(&password).await.expect("create the vault");
        if !unlocked {
            vault.lock();
        }
        LocalMappedKeys::new(Db::new(store), vault)
    }

    fn draft(chord: &str, command: MappedCommand) -> MappedKeyDraft {
        MappedKeyDraft {
            chord: chord.to_owned(),
            description: "Version".to_owned(),
            command,
        }
    }

    fn plain(chord: &str) -> MappedKeyDraft {
        draft(chord, MappedCommand::Plain("show version".to_owned()))
    }

    fn secret(chord: &str, command: &str) -> MappedKeyDraft {
        draft(
            chord,
            MappedCommand::Secret(Secret::new(command.to_owned())),
        )
    }

    #[tokio::test]
    async fn plain_and_secret_keys_round_trip() {
        let keys = keys(true).await;
        let first = keys.create(plain("ctrl-1")).await.unwrap();
        let second = keys
            .create(secret("ctrl-2", "enable secret"))
            .await
            .unwrap();
        assert_eq!(first.command.as_deref(), Some("show version"));
        assert!(second.is_secret());
        assert_eq!(keys.list().await.unwrap(), [first.clone(), second.clone()]);
        assert_eq!(
            keys.reveal(&second.id).await.unwrap().expose_secret(),
            "enable secret"
        );
        // A plain command has no vault record to reveal.
        assert!(matches!(
            keys.reveal(&first.id).await,
            Err(BackendError::NotFound { .. })
        ));
    }

    #[tokio::test]
    async fn an_edit_moves_a_command_between_the_row_and_the_vault() {
        let keys = keys(true).await;
        let key = keys.create(plain("ctrl-1")).await.unwrap();
        assert!(
            keys.update(&key.id, secret("ctrl-1", "hidden"))
                .await
                .unwrap()
        );
        assert_eq!(
            keys.reveal(&key.id).await.unwrap().expose_secret(),
            "hidden"
        );
        assert!(
            keys.update(&key.id, draft("ctrl-3", MappedCommand::KeepSecret))
                .await
                .unwrap()
        );
        let listed = keys.list().await.unwrap();
        assert_eq!(listed[0].chord, "ctrl-3");
        assert!(listed[0].is_secret());
        assert_eq!(
            keys.reveal(&key.id).await.unwrap().expose_secret(),
            "hidden"
        );
        assert!(keys.update(&key.id, plain("ctrl-3")).await.unwrap());
        assert!(matches!(
            keys.reveal(&key.id).await,
            Err(BackendError::NotFound { .. })
        ));
        assert!(!keys.update("missing", plain("ctrl-9")).await.unwrap());
        assert!(keys.delete(&key.id).await.unwrap());
        assert!(!keys.delete(&key.id).await.unwrap());
    }

    #[tokio::test]
    async fn wipe_vault_leaves_a_secret_key_with_no_command() {
        let keys = keys(true).await;
        let key = keys.create(secret("ctrl-1", "hidden")).await.unwrap();
        keys.vault.wipe().await.unwrap();
        let listed = keys.list().await.unwrap();
        assert_eq!(listed[0].chord, "ctrl-1");
        assert!(listed[0].cleared && listed[0].is_secret());
        // Firing and revealing are refused, and keeping the secret is invalid.
        assert!(matches!(
            keys.secret_text(&key.id).await,
            Err(BackendError::NotFound { .. })
        ));
        assert!(matches!(
            keys.update(&key.id, draft("ctrl-1", MappedCommand::KeepSecret))
                .await,
            Err(BackendError::InvalidInput { field }) if field == "command"
        ));
        // A command typed again is saved into a new vault.
        let password = Secret::new("correct horse battery staple".to_owned());
        keys.vault.create(&password).await.unwrap();
        assert!(
            keys.update(&key.id, secret("ctrl-1", "again"))
                .await
                .unwrap()
        );
        assert!(!keys.list().await.unwrap()[0].cleared);
        assert_eq!(keys.reveal(&key.id).await.unwrap().expose_secret(), "again");
    }

    #[tokio::test]
    async fn a_chord_is_held_by_one_key_and_blank_fields_are_refused() {
        let keys = keys(true).await;
        let first = keys.create(plain("ctrl-1")).await.unwrap();
        let other = keys.create(plain("ctrl-2")).await.unwrap();
        for refused in [
            keys.create(plain("ctrl-1")).await.map(|_| ()),
            keys.update(&other.id, plain("ctrl-1")).await.map(|_| ()),
            keys.create(plain("  ")).await.map(|_| ()),
            keys.create(draft("ctrl-4", MappedCommand::Plain(" ".into())))
                .await
                .map(|_| ()),
            keys.create(draft("ctrl-4", MappedCommand::KeepSecret))
                .await
                .map(|_| ()),
        ] {
            assert!(matches!(refused, Err(BackendError::InvalidInput { .. })));
        }
        // Saving a key under its own chord is not a conflict.
        assert!(keys.update(&first.id, plain("ctrl-1")).await.unwrap());
    }

    #[tokio::test]
    async fn a_locked_vault_refuses_a_secret_and_reveals_nothing() {
        let locked = keys(false).await;
        assert!(matches!(
            locked.create(secret("ctrl-1", "x")).await,
            Err(BackendError::VaultLocked)
        ));
        assert_eq!(locked.list().await.unwrap().len(), 0);
        let unlocked = keys(true).await;
        let key = unlocked.create(secret("ctrl-1", "x")).await.unwrap();
        unlocked.vault.lock();
        assert!(matches!(
            unlocked.reveal(&key.id).await,
            Err(BackendError::VaultLocked)
        ));
    }

    #[tokio::test]
    async fn the_session_input_types_a_secret_command_and_enter() {
        let keys = keys(true).await;
        let key = keys.create(secret("ctrl-1", "show secret")).await.unwrap();
        let (ui_tx, ui_rx) = mpsc::channel(8);
        let (task_tx, mut task_rx) = mpsc::channel(8);
        let vault = keys.vault.clone();
        tokio::spawn(keys.forward(ui_rx, task_tx));

        ui_tx.send(TermInput::Bytes(b"a".to_vec())).await.unwrap();
        ui_tx
            .send(TermInput::MappedKey(key.id.clone()))
            .await
            .unwrap();
        ui_tx.send(TermInput::Break).await.unwrap();
        let mut seen = Vec::new();
        for _ in 0..3 {
            seen.push(task_rx.recv().await.unwrap());
        }
        assert!(matches!(&seen[0], TermInput::Bytes(bytes) if bytes == b"a"));
        assert!(matches!(&seen[1], TermInput::Bytes(bytes) if bytes == b"show secret\r"));
        assert!(matches!(seen[2], TermInput::Break));

        // A locked vault types nothing, and the input after it still flows.
        vault.lock();
        ui_tx.send(TermInput::MappedKey(key.id)).await.unwrap();
        ui_tx.send(TermInput::Break).await.unwrap();
        assert!(matches!(task_rx.recv().await.unwrap(), TermInput::Break));
        drop(ui_tx);
        assert!(task_rx.recv().await.is_none());
    }
}
