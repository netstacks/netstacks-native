//! Trusted host keys over the `host_keys` table (`docs/03` §5).

use async_trait::async_trait;
use nsn_backend::{
    HopLabel, HostKeyAnswer, HostKeyDecision, HostKeyPrompt, HostKeyPromptKind, HostKeyStore,
    KnownHostKey, KnownHostsImport, SessionEvent, SessionPrompt,
};
use nsn_core::{
    Acted, BackendError, HostKeyEndpoint, HostKeyRecord, HostKeySource, PresentedHostKey,
};
use nsn_log::warn;
use nsn_store::{HostKeyPatch, NewHostKey, RequiredPatch, Store, StoreError};
use tokio::sync::{broadcast, mpsc};

use crate::db::{Db, correlation_id, now};

/// How a presented key compares with what the endpoint already trusts.
enum Classified {
    Known,
    Unknown,
    Changed(HostKeyRecord),
}

/// The host-key trust store in `store.db`.
#[derive(Clone)]
pub(crate) struct LocalHostKeys {
    db: Db,
}

impl LocalHostKeys {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }

    async fn classify(
        &self,
        endpoint: &HostKeyEndpoint,
        presented: &PresentedHostKey,
    ) -> Result<Classified, BackendError> {
        let endpoint = endpoint.clone();
        let presented = presented.clone();
        self.db
            .run("checking the host key", move |store| {
                let stored = store
                    .host_keys()
                    .list_for_endpoint(endpoint.host(), i64::from(endpoint.port()))?;
                let same_type = || {
                    stored
                        .iter()
                        .filter(|key| key.key_type == presented.key_type)
                };
                if let Some(known) = same_type().find(|key| key.public_key == presented.public_key)
                {
                    // Seeing the key again is not worth failing a connection over.
                    let _ = store.host_keys().update(
                        &known.endpoint_host,
                        known.endpoint_port,
                        &known.key_type,
                        known.fingerprint_sha256.as_str(),
                        HostKeyPatch {
                            last_seen: RequiredPatch::Set(now()),
                            source: RequiredPatch::Keep,
                        },
                    );
                    return Ok(Classified::Known);
                }
                Ok(same_type()
                    .next()
                    .cloned()
                    .map_or(Classified::Unknown, Classified::Changed))
            })
            .await
    }

    /// Store `presented` for `endpoint` with `source`.
    ///
    /// A key of the same type that differs is replaced: the user trusted the new
    /// one after seeing the change. The new row is written first, so a failure
    /// never leaves the endpoint with no key.
    async fn store(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
        source: HostKeySource,
    ) -> Result<HostKeyRecord, BackendError> {
        self.db
            .run("trusting the host key", move |store| {
                write_key(store, &endpoint, &presented, source)
            })
            .await?
            .ok_or_else(|| BackendError::OperationFailed {
                operation: "trusting the host key".to_owned(),
                correlation_id: correlation_id(),
                acted: Acted::Partial,
            })
    }
}

fn write_key(
    store: &Store,
    endpoint: &HostKeyEndpoint,
    presented: &PresentedHostKey,
    source: HostKeySource,
) -> Result<Option<HostKeyRecord>, StoreError> {
    let host = endpoint.host();
    let port = i64::from(endpoint.port());
    let fingerprint = presented.fingerprint.as_str();
    let repository = store.host_keys();
    let timestamp = now();
    if let Some(existing) = repository.get(host, port, &presented.key_type, fingerprint)? {
        // An explicit pin outranks first use; nothing else changes.
        if source == HostKeySource::Pinned && existing.source != HostKeySource::Pinned {
            repository.update(
                host,
                port,
                &presented.key_type,
                fingerprint,
                HostKeyPatch {
                    last_seen: RequiredPatch::Set(timestamp),
                    source: RequiredPatch::Set(HostKeySource::Pinned),
                },
            )?;
        }
    } else {
        repository.create(&NewHostKey {
            endpoint_host: host.to_owned(),
            endpoint_port: port,
            key_type: presented.key_type.clone(),
            public_key: presented.public_key.clone(),
            fingerprint_sha256: fingerprint.to_owned(),
            first_seen: timestamp,
            last_seen: timestamp,
            source,
        })?;
        for stale in repository.list_for_endpoint(host, port)? {
            if stale.key_type == presented.key_type
                && stale.fingerprint_sha256.as_str() != fingerprint
            {
                repository.delete(
                    host,
                    port,
                    &stale.key_type,
                    stale.fingerprint_sha256.as_str(),
                )?;
            }
        }
    }
    repository.get(host, port, &presented.key_type, fingerprint)
}

#[async_trait]
impl HostKeyStore for LocalHostKeys {
    async fn list(&self) -> Result<Vec<HostKeyRecord>, BackendError> {
        self.db
            .run("loading trusted host keys", |store| {
                store.host_keys().list()
            })
            .await
    }

    async fn pin(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
    ) -> Result<HostKeyRecord, BackendError> {
        self.store(endpoint, presented, HostKeySource::Pinned).await
    }

    async fn unpin(&self, key: &HostKeyRecord) -> Result<bool, BackendError> {
        let key = key.clone();
        self.db
            .run("removing a trusted host key", move |store| {
                store.host_keys().delete(
                    &key.endpoint_host,
                    key.endpoint_port,
                    &key.key_type,
                    key.fingerprint_sha256.as_str(),
                )
            })
            .await
    }

    async fn import_known_hosts(
        &self,
        keys: Vec<KnownHostKey>,
    ) -> Result<KnownHostsImport, BackendError> {
        self.db
            .run("importing trusted host keys", move |store| {
                let repository = store.host_keys();
                let mut outcome = KnownHostsImport::default();
                for key in keys {
                    let port = i64::from(key.port);
                    let stored = repository.list_for_endpoint(&key.host, port)?;
                    let same_type = stored.iter().find(|known| known.key_type == key.key_type);
                    match same_type {
                        Some(known) if known.public_key == key.public_key => {
                            outcome.already_trusted += 1;
                        }
                        Some(known) => outcome.conflicts.push(format!(
                            "{}:{} already trusts a different {} key ({}), so {} was not imported",
                            key.host,
                            key.port,
                            key.key_type,
                            known.fingerprint_sha256,
                            key.fingerprint,
                        )),
                        None => {
                            let stamp = now();
                            repository.create(&NewHostKey {
                                endpoint_host: key.host,
                                endpoint_port: port,
                                key_type: key.key_type,
                                public_key: key.public_key,
                                fingerprint_sha256: key.fingerprint,
                                first_seen: stamp,
                                last_seen: stamp,
                                source: HostKeySource::Imported,
                            })?;
                            outcome.added += 1;
                        }
                    }
                }
                Ok(outcome)
            })
            .await
    }

    async fn clear(&self) -> Result<(), BackendError> {
        self.db
            .run("clearing trusted host keys", |store| {
                let repository = store.host_keys();
                for key in repository.list()? {
                    repository.delete(
                        &key.endpoint_host,
                        key.endpoint_port,
                        &key.key_type,
                        key.fingerprint_sha256.as_str(),
                    )?;
                }
                Ok(())
            })
            .await
    }

    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
        events: broadcast::Sender<SessionEvent>,
    ) -> Result<HostKeyDecision, BackendError> {
        self.decide_for_hop(endpoint, presented, events, None).await
    }

    async fn decide_for_hop(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
        events: broadcast::Sender<SessionEvent>,
        hop: Option<HopLabel>,
    ) -> Result<HostKeyDecision, BackendError> {
        let kind = match self.classify(&endpoint, &presented).await? {
            Classified::Known => return Ok(HostKeyDecision::Known),
            Classified::Unknown => HostKeyPromptKind::Unknown,
            Classified::Changed(previous) => HostKeyPromptKind::Changed { previous },
        };
        let (respond, mut answers) = mpsc::channel(1);
        let (decision, decisions) = mpsc::channel(1);
        let prompt = HostKeyPrompt {
            endpoint: endpoint.clone(),
            presented: presented.clone(),
            kind,
            hop: hop.map(Box::new),
            respond,
        };
        // Nobody to send to means nobody to trust the key.
        events
            .send(SessionEvent::Prompt(SessionPrompt::HostKey(prompt)))
            .map_err(|_| BackendError::Unavailable {
                service: "host key prompt".to_owned(),
            })?;

        // The answer is persisted before the handshake sees it, so a trusted key
        // is never in use without being on disk. The caller bounds the wait; once
        // it gives up and drops `decisions`, this task ends.
        let store = self.clone();
        tokio::spawn(async move {
            let answer = tokio::select! {
                answer = answers.recv() => answer,
                () = decision.closed() => return,
            };
            let Some(answer) = answer else { return };
            let stored = answer == HostKeyAnswer::Trust
                && store
                    .store(endpoint.clone(), presented, HostKeySource::FirstUse)
                    .await
                    .is_ok();
            let answer = if stored || answer == HostKeyAnswer::Cancel {
                answer
            } else {
                warn!(endpoint = %endpoint, "the trusted host key could not be stored; refusing it");
                HostKeyAnswer::Cancel
            };
            // The handshake may have given up meanwhile.
            let _ = decision.send(answer).await;
        });
        Ok(HostKeyDecision::Prompt(decisions))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use nsn_core::HostKeyFingerprint;
    use nsn_store::Store;

    use super::*;

    fn keys() -> LocalHostKeys {
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        LocalHostKeys::new(Db::new(store))
    }

    fn key(key_type: &str, bytes: &[u8]) -> PresentedHostKey {
        PresentedHostKey {
            key_type: key_type.to_owned(),
            public_key: bytes.to_vec(),
            fingerprint: HostKeyFingerprint::new(format!("SHA256:{key_type}-{bytes:?}")),
        }
    }

    async fn next_prompt(events: &mut broadcast::Receiver<SessionEvent>) -> HostKeyPrompt {
        let Ok(SessionEvent::Prompt(SessionPrompt::HostKey(prompt))) = events.recv().await else {
            panic!("expected a host-key prompt");
        };
        prompt
    }

    async fn answered(decision: HostKeyDecision, deadline: Duration) -> Option<HostKeyAnswer> {
        let HostKeyDecision::Prompt(mut receiver) = decision else {
            panic!("expected a prompt decision");
        };
        tokio::time::timeout(deadline, receiver.recv())
            .await
            .expect("answer in time")
    }

    #[tokio::test]
    async fn unknown_key_prompts_and_trust_is_stored_as_first_use() {
        let store = keys();
        let (events, mut receiver) = broadcast::channel(8);
        let endpoint = HostKeyEndpoint::new("Core-RTR-01.Example.COM", 22);
        let presented = key("ssh-ed25519", &[1, 2, 3]);

        let decision = store
            .decide(endpoint.clone(), presented.clone(), events.clone())
            .await
            .expect("decide");
        let prompt = next_prompt(&mut receiver).await;
        assert_eq!(prompt.kind, HostKeyPromptKind::Unknown);
        assert_eq!(prompt.endpoint.host(), "core-rtr-01.example.com");
        assert_eq!(prompt.presented, presented);
        prompt
            .respond
            .send(HostKeyAnswer::Trust)
            .await
            .expect("answer");
        assert_eq!(
            answered(decision, Duration::from_secs(5)).await,
            Some(HostKeyAnswer::Trust)
        );

        let stored = store.list().await.expect("list");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].source, HostKeySource::FirstUse);
        assert_eq!(stored[0].endpoint_host, "core-rtr-01.example.com");
        assert!(matches!(
            store
                .decide(endpoint, presented, events)
                .await
                .expect("decide again"),
            HostKeyDecision::Known
        ));
    }

    #[tokio::test]
    async fn cancel_stores_nothing() {
        let store = keys();
        let (events, mut receiver) = broadcast::channel(8);
        let decision = store
            .decide(
                HostKeyEndpoint::new("h", 22),
                key("ssh-ed25519", &[9]),
                events,
            )
            .await
            .expect("decide");
        next_prompt(&mut receiver)
            .await
            .respond
            .send(HostKeyAnswer::Cancel)
            .await
            .expect("answer");
        assert_eq!(
            answered(decision, Duration::from_secs(5)).await,
            Some(HostKeyAnswer::Cancel)
        );
        assert_eq!(store.list().await.expect("list").len(), 0);
    }

    #[tokio::test]
    async fn a_different_key_of_the_same_type_is_a_change_and_trusting_it_replaces_the_old_one() {
        let store = keys();
        let endpoint = HostKeyEndpoint::new("h", 2222);
        let old = store
            .pin(endpoint.clone(), key("ssh-ed25519", &[1]))
            .await
            .expect("pin");
        assert_eq!(old.source, HostKeySource::Pinned);

        let (events, mut receiver) = broadcast::channel(8);
        let decision = store
            .decide(endpoint, key("ssh-ed25519", &[2]), events)
            .await
            .expect("decide");
        let prompt = next_prompt(&mut receiver).await;
        assert_eq!(prompt.kind, HostKeyPromptKind::Changed { previous: old });
        prompt
            .respond
            .send(HostKeyAnswer::Trust)
            .await
            .expect("answer");
        assert_eq!(
            answered(decision, Duration::from_secs(5)).await,
            Some(HostKeyAnswer::Trust)
        );
        let stored = store.list().await.expect("list");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].public_key, vec![2]);
        assert_eq!(stored[0].source, HostKeySource::FirstUse);
    }

    #[tokio::test]
    async fn several_key_types_coexist_per_endpoint_and_each_is_judged_by_its_own_type() {
        let store = keys();
        let endpoint = HostKeyEndpoint::new("h", 22);
        store
            .pin(endpoint.clone(), key("ssh-ed25519", &[1]))
            .await
            .expect("pin ed25519");
        store
            .pin(endpoint.clone(), key("ecdsa-sha2-nistp256", &[2]))
            .await
            .expect("pin ecdsa");
        let (events, mut receiver) = broadcast::channel(8);

        for known in [key("ssh-ed25519", &[1]), key("ecdsa-sha2-nistp256", &[2])] {
            assert!(matches!(
                store
                    .decide(endpoint.clone(), known, events.clone())
                    .await
                    .expect("decide"),
                HostKeyDecision::Known
            ));
        }
        // A third type is new to the endpoint, not a change.
        let _decision = store
            .decide(endpoint.clone(), key("ssh-rsa", &[3]), events.clone())
            .await
            .expect("decide rsa");
        assert_eq!(
            next_prompt(&mut receiver).await.kind,
            HostKeyPromptKind::Unknown
        );
        // A different port or a different spelling of the host is another endpoint.
        let _decision = store
            .decide(
                HostKeyEndpoint::new("h", 23),
                key("ssh-ed25519", &[1]),
                events,
            )
            .await
            .expect("decide other port");
        assert_eq!(
            next_prompt(&mut receiver).await.kind,
            HostKeyPromptKind::Unknown
        );
        assert_eq!(store.list().await.expect("list").len(), 2);
    }

    #[tokio::test]
    async fn unpin_deletes_exactly_one_record_and_clear_empties_the_store() {
        let store = keys();
        let endpoint = HostKeyEndpoint::new("h", 22);
        let first = store
            .pin(endpoint.clone(), key("ssh-ed25519", &[1]))
            .await
            .expect("pin");
        store
            .pin(endpoint, key("ssh-rsa", &[2]))
            .await
            .expect("pin");
        assert!(store.unpin(&first).await.expect("unpin"));
        assert!(!store.unpin(&first).await.expect("unpin again"));
        assert_eq!(store.list().await.expect("list").len(), 1);
        store.clear().await.expect("clear");
        assert_eq!(store.list().await.expect("list").len(), 0);
    }

    #[tokio::test]
    async fn a_prompt_with_nobody_listening_is_refused_as_unavailable() {
        let store = keys();
        let (events, receiver) = broadcast::channel(8);
        drop(receiver);
        let result = store
            .decide(
                HostKeyEndpoint::new("h", 22),
                key("ssh-ed25519", &[1]),
                events,
            )
            .await;
        assert!(matches!(result, Err(BackendError::Unavailable { .. })));
    }
}
