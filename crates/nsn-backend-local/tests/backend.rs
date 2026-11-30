//! `LocalBackend` through the `Backend` traits: catalogue, host keys, credentials,
//! capabilities, and sessions against an in-process SSH server and a real shell.

mod fixture;

#[cfg(unix)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsn_backend::{
    Backend, BackendEvent, HostKeyAnswer, SecretPromptKind, SessionCloseReason, SessionEvent,
    SessionPrompt, TermInput, TerminalHandle, WakeHub,
};
use nsn_backend_local::{LocalBackend, capabilities_for};
use nsn_core::{
    BackendError, BackendIdentity, Capabilities, ConnectError, ConnectTarget, CredentialKind,
    CredentialRef, Folder, FolderPatch, NewFolder, NewSavedSession, Patch, RequiredPatch,
    SavedSessionPatch, Secret, SessionProtocol, TermSize, UserFacing,
};
use nsn_store::{NewCredentialProfile, Store};
use nsn_term::{FairMutex, Shell, TerminalModel};
use nsn_vault::{KdfParams, Keychain, KeychainError, RecordKind, SharedStore, Vault};
use tokio::sync::broadcast;
use tokio::time::timeout;

use fixture::{PASSWORD, ServerEvent, TestServer, USER};

const MASTER: &str = "correct horse battery staple 7";
const WAIT: Duration = Duration::from_secs(20);
const SIZE: TermSize = TermSize {
    columns: 100,
    rows: 30,
};

/// A keychain that is never available, so the vault runs on its password alone.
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
    backend: LocalBackend,
    store: SharedStore,
    #[cfg(unix)]
    wake: Arc<WakeHub>,
}

fn harness_with_shell(shell: Option<Shell>) -> Harness {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let vault = Vault::with_kdf_params(
        store.clone(),
        Arc::new(NoKeychain),
        KdfParams {
            m_kib: 32,
            t: 1,
            p: 1,
        },
    );
    let wake = Arc::new(WakeHub::new());
    let backend = LocalBackend::with_local_shell(store.clone(), vault, wake.clone(), shell);
    Harness {
        backend,
        store,
        #[cfg(unix)]
        wake,
    }
}

fn harness() -> Harness {
    harness_with_shell(None)
}

impl Harness {
    fn vault(&self) -> &dyn nsn_backend::VaultService {
        self.backend
            .vault()
            .expect("the local backend serves the vault")
    }

    fn insert_profile(&self, id: &str, kind: CredentialKind, record: Option<&str>) {
        self.insert_profile_for(id, kind, record, Some(USER));
    }

    fn insert_profile_for(
        &self,
        id: &str,
        kind: CredentialKind,
        record: Option<&str>,
        username: Option<&str>,
    ) {
        self.store
            .lock()
            .expect("store")
            .credential_profiles()
            .create(&NewCredentialProfile {
                id: id.to_owned(),
                name: id.to_owned(),
                kind,
                username: username.map(str::to_owned),
                vault_record_id: record.map(str::to_owned),
                snmp_version: None,
                snmp_community_record_id: None,
                auto_commands: None,
                jump_host_id: None,
                created_at: 1,
                updated_at: 1,
            })
            .expect("insert credential profile");
    }

    async fn store_password(&self, record: &str, password: &str) {
        self.vault()
            .create(&Secret::new(MASTER.to_owned()))
            .await
            .expect("create vault");
        let vault = Vault::with_kdf_params(
            self.store.clone(),
            Arc::new(NoKeychain),
            KdfParams {
                m_kib: 32,
                t: 1,
                p: 1,
            },
        );
        // A second `Vault` over the same store shares the records but not the
        // unlocked state, so unlock it to write.
        vault
            .unlock(&Secret::new(MASTER.to_owned()))
            .await
            .expect("unlock");
        vault
            .put(
                RecordKind::CredentialProfile,
                record,
                &Secret::new(password.as_bytes().to_vec()),
            )
            .await
            .expect("store password");
    }
}

fn ssh_target(addr: std::net::SocketAddr, credential: &str) -> ConnectTarget {
    ConnectTarget::Ssh {
        backend: BackendIdentity::Local,
        host: addr.ip().to_string(),
        port: addr.port(),
        user: None,
        credential: Some(CredentialRef::from(credential)),
    }
}

async fn next_event(events: &mut broadcast::Receiver<SessionEvent>) -> SessionEvent {
    loop {
        match timeout(WAIT, events.recv()).await.expect("event in time") {
            Ok(event) => return event,
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => panic!("session events closed"),
        }
    }
}

async fn next_host_key_prompt(handle: &mut TerminalHandle) -> nsn_backend::HostKeyPrompt {
    loop {
        if let SessionEvent::Prompt(SessionPrompt::HostKey(prompt)) =
            next_event(&mut handle.events).await
        {
            return prompt;
        }
    }
}

async fn next_secret_prompt(handle: &mut TerminalHandle) -> nsn_backend::SecretPrompt {
    loop {
        if let SessionEvent::Prompt(SessionPrompt::Secret(prompt)) =
            next_event(&mut handle.events).await
        {
            return prompt;
        }
    }
}

async fn next_closed(events: &mut broadcast::Receiver<SessionEvent>) -> SessionCloseReason {
    loop {
        if let SessionEvent::Closed(reason) = next_event(events).await {
            return reason;
        }
    }
}

fn text(model: &Arc<FairMutex<TerminalModel>>) -> String {
    model.lock().snapshot().plain_text()
}

async fn wait_for_text(model: &Arc<FairMutex<TerminalModel>>, needle: &str) -> String {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let current = text(model);
        if current.contains(needle) || tokio::time::Instant::now() >= deadline {
            return current;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn completion(handle: &mut TerminalHandle) -> Result<(), ConnectError> {
    timeout(WAIT, &mut handle.completion)
        .await
        .expect("completion in time")
        .expect("completion sent")
}

#[tokio::test]
async fn ssh_open_answers_the_host_key_and_password_prompts_through_session_events() {
    let mut server = TestServer::start().await;
    let h = harness();
    h.insert_profile("pw", CredentialKind::Password, None);

    let mut handle = h
        .backend
        .terminals()
        .open(ssh_target(server.addr, "pw"), SIZE)
        .await
        .expect("open returns before authentication");

    let prompt = next_host_key_prompt(&mut handle).await;
    assert_eq!(prompt.kind, nsn_backend::HostKeyPromptKind::Unknown);
    assert_eq!(prompt.endpoint.port(), server.addr.port());
    prompt
        .respond
        .send(HostKeyAnswer::Trust)
        .await
        .expect("answer");

    let secret = next_secret_prompt(&mut handle).await;
    assert_eq!(secret.kind, SecretPromptKind::Password);
    assert!(secret.message.contains(USER));
    secret
        .respond
        .send(Secret::new(PASSWORD.to_owned()))
        .await
        .expect("answer");

    completion(&mut handle).await.expect("connected");
    assert!(matches!(
        next_event(&mut handle.events).await,
        SessionEvent::Connected
    ));
    assert_eq!(
        server.next_event().await,
        ServerEvent::Pty {
            columns: 100,
            rows: 30
        }
    );

    // Trusting wrote the key as first use, under the lower-cased endpoint.
    let trusted = h.backend.host_keys().list().await.expect("list");
    assert_eq!(trusted.len(), 1);
    assert_eq!(trusted[0].source, nsn_core::HostKeySource::FirstUse);
    assert_eq!(trusted[0].endpoint_port, i64::from(server.addr.port()));

    // Input reaches the device and its echo reaches the model under the shared lock.
    handle
        .input
        .send(TermInput::Bytes(b"show version\n".to_vec()))
        .await
        .expect("input");
    assert_eq!(
        server.next_event().await,
        ServerEvent::Data(b"show version\n".to_vec())
    );
    assert!(
        wait_for_text(&handle.model, "show version")
            .await
            .contains("show version")
    );
    handle
        .input
        .send(TermInput::Resize(TermSize {
            columns: 120,
            rows: 40,
        }))
        .await
        .expect("resize");
    assert_eq!(
        server.next_event().await,
        ServerEvent::WindowChange {
            columns: 120,
            rows: 40
        }
    );
    assert_eq!(handle.model.lock().size().columns, 120);

    // The device closing the channel is a typed close reason.
    handle
        .input
        .send(TermInput::Bytes(b"exit\n".to_vec()))
        .await
        .expect("input");
    assert_eq!(
        next_closed(&mut handle.events).await,
        SessionCloseReason::RemoteClosed
    );
}

#[tokio::test]
async fn a_trusted_key_skips_the_prompt_and_a_saved_session_opens_and_becomes_a_recent() {
    let server = TestServer::start().await;
    let h = harness();
    h.insert_profile("pw", CredentialKind::Password, None);
    let saved = saved_session(
        "core-rtr",
        SessionProtocol::Ssh,
        Some(&server.addr),
        Some("pw"),
    );
    h.backend
        .sessions()
        .create_session(saved)
        .await
        .expect("create saved session");

    // First open: trust the key.
    let mut handle = h
        .backend
        .terminals()
        .open(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: "core-rtr".into(),
            },
            SIZE,
        )
        .await
        .expect("open");
    next_host_key_prompt(&mut handle)
        .await
        .respond
        .send(HostKeyAnswer::Trust)
        .await
        .expect("answer");
    next_secret_prompt(&mut handle)
        .await
        .respond
        .send(Secret::new(PASSWORD.to_owned()))
        .await
        .expect("answer");
    completion(&mut handle).await.expect("connected");
    drop(handle);

    // Second open: known key, so the first prompt is the password.
    let mut handle = h
        .backend
        .terminals()
        .open(ssh_target(server.addr, "pw"), SIZE)
        .await
        .expect("open");
    let secret = next_secret_prompt(&mut handle).await;
    secret
        .respond
        .send(Secret::new(PASSWORD.to_owned()))
        .await
        .expect("answer");
    completion(&mut handle)
        .await
        .expect("connected without a host-key prompt");

    let snapshot = h.backend.sessions().list().await.expect("list");
    assert_eq!(snapshot.recents, vec!["core-rtr".to_owned()]);
}

#[tokio::test]
async fn declining_the_host_key_fails_the_open_and_stores_nothing() {
    let server = TestServer::start().await;
    let h = harness();
    h.insert_profile("pw", CredentialKind::Password, None);
    let mut handle = h
        .backend
        .terminals()
        .open(ssh_target(server.addr, "pw"), SIZE)
        .await
        .expect("open");
    next_host_key_prompt(&mut handle)
        .await
        .respond
        .send(HostKeyAnswer::Cancel)
        .await
        .expect("answer");
    let error = completion(&mut handle).await.expect_err("declined");
    assert_eq!(error.code(), "ssh.host_key.declined");
    assert_eq!(h.backend.host_keys().list().await.expect("list").len(), 0);
}

#[tokio::test]
async fn a_wrong_password_is_rejected_and_the_secret_is_not_in_the_error() {
    let server = TestServer::start().await;
    let h = harness();
    h.insert_profile("pw", CredentialKind::Password, None);
    let mut handle = h
        .backend
        .terminals()
        .open(ssh_target(server.addr, "pw"), SIZE)
        .await
        .expect("open");
    next_host_key_prompt(&mut handle)
        .await
        .respond
        .send(HostKeyAnswer::Trust)
        .await
        .expect("answer");
    next_secret_prompt(&mut handle)
        .await
        .respond
        .send(Secret::new("not-the-password-1f3c".to_owned()))
        .await
        .expect("answer");
    let error = completion(&mut handle).await.expect_err("rejected");
    assert_eq!(error.code(), "ssh.auth.rejected");
    assert!(!format!("{error:?} {}", error.detail()).contains("not-the-password"));
}

#[tokio::test]
async fn closing_the_tab_while_connecting_cancels_the_connection() {
    let server = TestServer::start().await;
    let h = harness();
    h.insert_profile("pw", CredentialKind::Password, None);
    let mut handle = h
        .backend
        .terminals()
        .open(ssh_target(server.addr, "pw"), SIZE)
        .await
        .expect("open");
    let _prompt = next_host_key_prompt(&mut handle).await;
    let TerminalHandle {
        completion, input, ..
    } = handle;
    drop(input);
    let error = timeout(WAIT, completion)
        .await
        .expect("completion in time")
        .expect("completion sent")
        .expect_err("cancelled");
    assert_eq!(error.code(), "session.cancelled");
}

#[tokio::test]
async fn a_stored_password_is_resolved_inside_the_session_and_a_locked_vault_is_typed() {
    let server = TestServer::start().await;
    let h = harness();
    h.store_password("rec-1", PASSWORD).await;
    h.insert_profile("pw", CredentialKind::Password, Some("rec-1"));

    // Unlocked: no password prompt, only the host-key prompt.
    let mut handle = h
        .backend
        .terminals()
        .open(ssh_target(server.addr, "pw"), SIZE)
        .await
        .expect("open");
    next_host_key_prompt(&mut handle)
        .await
        .respond
        .send(HostKeyAnswer::Trust)
        .await
        .expect("answer");
    completion(&mut handle)
        .await
        .expect("connected with the stored password");
    drop(handle);

    let reference = CredentialRef::from("pw");
    assert_eq!(
        h.backend
            .credentials()
            .resolve(&reference)
            .await
            .expect("resolve")
            .expose_secret(),
        PASSWORD
    );

    // Locked: the typed error, from `resolve` and from `completion`.
    h.vault().lock().await;
    let error = h
        .backend
        .credentials()
        .resolve(&reference)
        .await
        .expect_err("locked");
    assert_eq!(error, BackendError::VaultLocked);
    assert_eq!(error.next(), Some(nsn_core::NextAction::UnlockVault));
    let mut handle = h
        .backend
        .terminals()
        .open(ssh_target(server.addr, "pw"), SIZE)
        .await
        .expect("open");
    let error = completion(&mut handle).await.expect_err("locked");
    assert!(matches!(error, ConnectError::VaultLocked { .. }));
    assert_eq!(error.next(), Some(nsn_core::NextAction::UnlockVault));
}

#[tokio::test]
async fn unsupported_and_foreign_targets_are_refused_before_any_work() {
    let h = harness();
    let open = |target| async { h.backend.terminals().open(target, SIZE).await };
    let telnet = open(ConnectTarget::Telnet {
        backend: BackendIdentity::Local,
        host: "h".into(),
        port: 23,
        credential: None,
    })
    .await;
    assert!(matches!(telnet, Err(ConnectError::InvalidTarget { .. })));
    let foreign = open(ConnectTarget::LocalShell {
        backend: BackendIdentity::Controller {
            profile_id: "p".into(),
            org: "o".into(),
            url: "https://controller.example".into(),
        },
    })
    .await;
    assert!(matches!(foreign, Err(ConnectError::InvalidTarget { .. })));
    let empty = open(ConnectTarget::Ssh {
        backend: BackendIdentity::Local,
        host: " ".into(),
        port: 22,
        user: None,
        credential: None,
    })
    .await;
    assert!(matches!(empty, Err(ConnectError::InvalidTarget { .. })));
    let missing = open(ConnectTarget::Saved {
        backend: BackendIdentity::Local,
        id: "nope".into(),
    })
    .await;
    assert!(matches!(missing, Err(ConnectError::InvalidTarget { .. })));
}

fn saved_session(
    id: &str,
    protocol: SessionProtocol,
    addr: Option<&std::net::SocketAddr>,
    credential: Option<&str>,
) -> NewSavedSession {
    NewSavedSession {
        id: id.to_owned(),
        name: format!("Session {id}"),
        folder_id: None,
        position: 0,
        protocol,
        host: addr.map(|addr| addr.ip().to_string()),
        port: addr.map(|addr| i64::from(addr.port())),
        credential_profile_id: credential.map(str::to_owned),
        credential_override_id: None,
        jump_host_id: None,
        cli_flavour: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: 1000,
        auto_reconnect: false,
        console_host: None,
        console_port: None,
        console_wake_delay_ms: None,
        serial_device: None,
        serial_baud_rate: None,
        serial_parity: None,
        serial_flow_control: None,
        legacy_algorithms: false,
        keepalive_seconds: None,
        auto_commands: None,
        osc52_policy: nsn_core::Osc52Policy::Disabled,
        log_to_file: false,
        record: false,
        agent_forwarding: false,
        created_at: 10,
        updated_at: 10,
    }
}

#[tokio::test]
async fn catalogue_crud_round_trips_with_typed_patches() {
    let h = harness();
    let catalog = h.backend.sessions();
    assert_eq!(
        catalog.list().await.expect("list"),
        nsn_backend::SessionCatalogSnapshot::default()
    );

    let folder = catalog
        .create_folder(NewFolder {
            id: "f1".into(),
            name: "Core".into(),
            parent_id: None,
            position: 0,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .expect("create folder");
    assert_eq!(
        folder,
        Folder {
            id: "f1".into(),
            name: "Core".into(),
            parent_id: None,
            position: 0,
            created_at: 1,
            updated_at: 1,
        }
    );
    let renamed = catalog
        .update_folder(
            "f1",
            FolderPatch {
                name: RequiredPatch::Set("Core routers".into()),
                ..FolderPatch::default()
            },
            2,
        )
        .await
        .expect("rename folder");
    assert_eq!(renamed.name, "Core routers");
    assert_eq!(renamed.updated_at, 2);

    let mut new = saved_session("s1", SessionProtocol::Ssh, None, None);
    new.folder_id = Some("f1".into());
    new.host = Some("core-rtr-01".into());
    new.port = Some(22);
    let created = catalog.create_session(new).await.expect("create session");
    assert_eq!(created.host.as_deref(), Some("core-rtr-01"));

    // Set changes, Clear removes, Keep leaves alone.
    let updated = catalog
        .update_session(
            "s1",
            SavedSessionPatch {
                name: RequiredPatch::Set("Core 1".into()),
                port: Patch::Clear,
                host: Patch::Keep,
                font_size: Patch::Set(14),
                ..SavedSessionPatch::default()
            },
            20,
        )
        .await
        .expect("update session");
    assert_eq!(updated.name, "Core 1");
    assert_eq!(updated.port, None);
    assert_eq!(updated.host.as_deref(), Some("core-rtr-01"));
    assert_eq!(updated.font_size, Some(14));
    assert_eq!(updated.updated_at, 20);

    let snapshot = catalog.list().await.expect("list");
    assert_eq!(snapshot.sessions, vec![updated.clone()]);
    assert_eq!(snapshot.folders, vec![renamed]);

    // Deleting a folder moves its sessions to the root.
    assert!(catalog.delete_folder("f1").await.expect("delete folder"));
    assert!(!catalog.delete_folder("f1").await.expect("delete again"));
    let snapshot = catalog.list().await.expect("list");
    assert_eq!(snapshot.folders.len(), 0);
    assert_eq!(snapshot.sessions[0].folder_id, None);

    assert!(catalog.delete_session("s1").await.expect("delete session"));
    assert!(!catalog.delete_session("s1").await.expect("delete again"));
    assert_eq!(catalog.list().await.expect("list").sessions.len(), 0);

    // Typed failures: a missing row is NotFound, a duplicate id is a reported failure.
    let missing = catalog
        .update_session("s1", SavedSessionPatch::default(), 30)
        .await
        .expect_err("gone");
    assert!(matches!(missing, BackendError::NotFound { .. }));
    catalog
        .create_session(saved_session("dup", SessionProtocol::Local, None, None))
        .await
        .expect("create");
    let duplicate = catalog
        .create_session(saved_session("dup", SessionProtocol::Local, None, None))
        .await
        .expect_err("duplicate id");
    assert!(matches!(duplicate, BackendError::OperationFailed { .. }));
}

#[tokio::test]
async fn credentials_list_references_without_secrets() {
    let h = harness();
    h.insert_profile("agent", CredentialKind::Agent, None);
    let listed = h.backend.credentials().list().await.expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, "agent");
    // An agent profile holds no secret to resolve.
    let error = h
        .backend
        .credentials()
        .resolve(&CredentialRef::from("agent"))
        .await
        .expect_err("no secret");
    assert!(matches!(error, BackendError::InvalidInput { .. }));
    let unknown = h
        .backend
        .credentials()
        .resolve(&CredentialRef::from("unknown"))
        .await
        .expect_err("unknown");
    assert!(matches!(unknown, BackendError::NotFound { .. }));
}

#[tokio::test]
async fn capabilities_follow_the_vault_and_optional_services_are_absent() {
    let h = harness();
    assert_eq!(
        capabilities_for(false),
        Capabilities::LOCAL_SHELL | Capabilities::HOST_KEY_PIN
    );
    assert_eq!(
        capabilities_for(true),
        Capabilities::LOCAL_SHELL | Capabilities::HOST_KEY_PIN | Capabilities::CREDENTIAL_REVEAL
    );
    assert_eq!(h.backend.identity(), BackendIdentity::Local);
    assert_eq!(h.backend.capabilities(), capabilities_for(false));
    assert!(h.backend.files().is_none());
    assert!(h.backend.topology().is_none());
    assert!(h.backend.assistant().is_none());
    assert!(h.backend.recordings().is_none());

    let mut events = h.backend.events();
    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    assert_eq!(h.backend.capabilities(), capabilities_for(true));
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::VaultUnlocked
    );
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::CapabilitiesChanged(capabilities_for(true))
    );

    h.vault().lock().await;
    assert_eq!(h.backend.capabilities(), capabilities_for(false));
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::VaultLocked
    );
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::CapabilitiesChanged(capabilities_for(false))
    );
    // Locking a locked vault announces nothing.
    h.vault().lock().await;
    h.vault()
        .unlock(&Secret::new(MASTER.to_owned()))
        .await
        .expect("unlock");
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::VaultUnlocked
    );
    assert!(h.vault().status().await.expect("status").unlocked);
}

#[cfg(unix)]
mod local_shell {
    use super::*;

    fn shell(script: &str) -> Shell {
        Shell::new(
            "/bin/sh".to_owned(),
            vec!["-c".to_owned(), script.to_owned()],
        )
    }

    #[tokio::test]
    async fn a_local_shell_opens_through_the_trait_and_runs_to_exit() {
        let h = harness_with_shell(Some(shell(
            "printf '\\033]0;nsn-title\\007'; read line; echo got-$line",
        )));
        let mut handle = h
            .backend
            .terminals()
            .open(
                ConnectTarget::LocalShell {
                    backend: BackendIdentity::Local,
                },
                TermSize {
                    columns: 80,
                    rows: 24,
                },
            )
            .await
            .expect("open");
        let wakes = Arc::new(AtomicUsize::new(0));
        let _registration = h.wake.register(handle.id.clone(), {
            let wakes = Arc::clone(&wakes);
            move || {
                wakes.fetch_add(1, Ordering::SeqCst);
            }
        });
        completion(&mut handle).await.expect("started");
        let mut saw = (false, false);
        while saw != (true, true) {
            match next_event(&mut handle.events).await {
                SessionEvent::Connected => saw.0 = true,
                SessionEvent::Title(Some(title)) => {
                    assert_eq!(title, "nsn-title");
                    saw.1 = true;
                }
                _ => {}
            }
        }
        handle
            .input
            .send(TermInput::Bytes(b"ping\n".to_vec()))
            .await
            .expect("input");
        assert!(
            wait_for_text(&handle.model, "got-ping")
                .await
                .contains("got-ping")
        );
        assert_eq!(
            next_closed(&mut handle.events).await,
            SessionCloseReason::RemoteClosed
        );
        assert!(wakes.load(Ordering::SeqCst) > 1, "output wakes the UI");
    }

    #[tokio::test]
    async fn dropping_the_handle_ends_the_shell() {
        let h = harness_with_shell(Some(shell("sleep 30")));
        let mut handle = h
            .backend
            .terminals()
            .open(
                ConnectTarget::LocalShell {
                    backend: BackendIdentity::Local,
                },
                SIZE,
            )
            .await
            .expect("open");
        completion(&mut handle).await.expect("started");
        let TerminalHandle { input, events, .. } = handle;
        let mut events = events;
        drop(input);
        // The worker stops without a close event nobody could read; the channel closes.
        let closed = timeout(WAIT, async {
            loop {
                if let Err(broadcast::error::RecvError::Closed) = events.recv().await {
                    break;
                }
            }
        })
        .await;
        assert!(
            closed.is_ok(),
            "the session task ends when the tab drops its handle"
        );
    }

    #[tokio::test]
    async fn a_saved_local_session_opens_a_shell_and_is_recorded_as_a_recent() {
        let h = harness_with_shell(Some(shell("echo saved-local")));
        h.backend
            .sessions()
            .create_session(saved_session("local-1", SessionProtocol::Local, None, None))
            .await
            .expect("create");
        let mut handle = h
            .backend
            .terminals()
            .open(
                ConnectTarget::Saved {
                    backend: BackendIdentity::Local,
                    id: "local-1".into(),
                },
                SIZE,
            )
            .await
            .expect("open");
        assert!(
            wait_for_text(&handle.model, "saved-local")
                .await
                .contains("saved-local")
        );
        completion(&mut handle).await.expect("started");
        assert_eq!(
            h.backend.sessions().list().await.expect("list").recents,
            vec!["local-1".to_owned()]
        );
    }
}

#[tokio::test]
async fn the_vault_service_reports_typed_failures_and_device_key_availability() {
    use nsn_backend::{DeviceKeyAvailability, VaultFailureKind, WeakPassword};

    let h = harness();
    let vault = h.vault();
    let state = vault.status().await.expect("status");
    assert!(!state.exists && !state.unlocked && !state.device_key_enabled);
    let weak = vault
        .create(&Secret::new("short".to_owned()))
        .await
        .expect_err("too short");
    assert_eq!(
        weak.kind,
        VaultFailureKind::PasswordWeak(WeakPassword::TooShort)
    );
    assert_eq!(weak.code(), "vault.password.weak");
    assert_eq!(
        vault
            .unlock(&Secret::new(MASTER.to_owned()))
            .await
            .expect_err("no vault")
            .kind,
        VaultFailureKind::NotCreated
    );
    vault
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create");
    vault.lock().await;
    let wrong = vault
        .unlock(&Secret::new("not the master password".to_owned()))
        .await
        .expect_err("wrong");
    assert_eq!(wrong.kind, VaultFailureKind::PasswordWrong);
    assert!(!format!("{wrong:?}").contains("not the master"));
    assert!(matches!(
        vault.device_key_availability().await,
        DeviceKeyAvailability::Unavailable { .. }
    ));
    vault
        .unlock(&Secret::new(MASTER.to_owned()))
        .await
        .expect("unlock");
    assert_eq!(
        vault
            .enable_device_key()
            .await
            .expect_err("no keychain")
            .kind,
        VaultFailureKind::KeychainUnavailable
    );
    assert!(vault.status().await.expect("status").unlocked);
}

#[tokio::test]
async fn the_user_comes_from_the_profile_first_then_the_target() {
    let server = TestServer::start().await;
    let h = harness();
    // A profile without a user name: the target's user is used.
    h.insert_profile_for("anon", CredentialKind::Password, None, None);
    // A profile with a user name beats a different user on the target.
    h.insert_profile("named", CredentialKind::Password, None);
    for (profile, typed, expect_ok) in [("anon", USER, true), ("named", "someone-else", true)] {
        let mut target = ssh_target(server.addr, profile);
        if let ConnectTarget::Ssh { user, .. } = &mut target {
            *user = Some(typed.to_owned());
        }
        let mut handle = h
            .backend
            .terminals()
            .open(target, SIZE)
            .await
            .expect("open");
        if profile == "anon" {
            next_host_key_prompt(&mut handle)
                .await
                .respond
                .send(HostKeyAnswer::Trust)
                .await
                .expect("answer");
        }
        next_secret_prompt(&mut handle)
            .await
            .respond
            .send(Secret::new(PASSWORD.to_owned()))
            .await
            .expect("answer");
        assert_eq!(
            completion(&mut handle).await.is_ok(),
            expect_ok,
            "{profile}"
        );
    }
}
