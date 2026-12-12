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
    BackendError, BackendIdentity, BulkEvent, BulkOutcome, BulkRequest, Capabilities, ConnectError,
    ConnectTarget, CredentialKind, CredentialRef, Folder, FolderPatch, NewFolder, NewSavedSession,
    Patch, Placement, RequiredPatch, SavedSessionPatch, Secret, SerialFlowControl, SerialParity,
    SessionProtocol, TermSize, TreeNode, UserFacing,
};
use nsn_store::{NewCredentialProfile, NewSetting, Store};
use nsn_term::{FairMutex, Shell, TerminalModel};
use nsn_vault::{KdfParams, Keychain, KeychainError, RecordKind, SharedStore, Vault};
use tokio::sync::broadcast;
use tokio::time::timeout;

use fixture::{HOME, PASSWORD, ServerEvent, TempDir, TestServer, USER};

const MASTER: &str = "correct horse battery staple 7";
const WAIT: Duration = Duration::from_secs(20);
const SIZE: TermSize = TermSize {
    columns: 100,
    rows: 30,
};

// Telnet protocol bytes used by the mock terminal server.
const IAC: u8 = 255;
const WILL: u8 = 251;
const OPT_ECHO: u8 = 1;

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
    /// Where the file browser keeps edit copies.
    edit: TempDir,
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
    let edit = TempDir::new();
    let backend = LocalBackend::with_local_shell(
        &store,
        vault,
        wake.clone(),
        edit.path().to_path_buf(),
        shell,
    );
    Harness {
        backend,
        edit,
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
                jump_session_id: None,
                certificate_public_key: None,
                settings: nsn_core::ProfileSettings::default(),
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

    // What the session details show: who, what was negotiated, and the byte counts.
    let connection = handle.stats.connection().expect("negotiated");
    assert_eq!(connection.user, USER);
    assert!(!connection.cipher.is_empty() && !connection.kex.is_empty());
    assert_eq!(handle.stats.sent(), b"show version\n".len() as u64);
    assert!(handle.stats.received() >= b"show version".len() as u64);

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
    // The second open was a direct target: it is a recent of its own, newest first.
    let keys = snapshot
        .recents
        .iter()
        .map(|recent| recent.key.as_str())
        .collect::<Vec<_>>();
    let direct = format!("ssh:@{}:{}", server.addr.ip(), server.addr.port());
    assert_eq!(keys, [direct.as_str(), "core-rtr"]);
    assert_eq!(
        snapshot.recents[1].saved_session_id.as_deref(),
        Some("core-rtr")
    );
    assert_eq!(snapshot.recents[1].host, server.addr.ip().to_string());
    assert_eq!(
        snapshot.recents[0].credential_profile_id.as_deref(),
        Some("pw")
    );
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
    // A serial target is served since M2-T7; only a nameless port is refused
    // before any work, as the SSH and console refusals below are.
    let serial = open(ConnectTarget::Serial {
        backend: BackendIdentity::Local,
        device: " ".into(),
        baud_rate: 9_600,
        data_bits: 8,
        parity: SerialParity::None,
        stop_bits: 1,
        flow_control: SerialFlowControl::None,
    })
    .await;
    assert!(matches!(serial, Err(ConnectError::InvalidTarget { .. })));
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

fn telnet_target(addr: std::net::SocketAddr, credential: Option<&str>) -> ConnectTarget {
    ConnectTarget::Telnet {
        backend: BackendIdentity::Local,
        host: addr.ip().to_string(),
        port: addr.port(),
        credential: credential.map(CredentialRef::from),
        auto_login: true,
    }
}

#[tokio::test]
async fn telnet_session_connects_and_negotiates_without_commands_across_reads() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("listen");
    let addr = listener.local_addr().expect("addr");
    // A terminal server that answers the client's negotiation across TCP reads
    // in pieces: the OLD app's defects are designed out (`docs/11` M2-T6).
    let server = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = [0_u8; 4096];
        let _ = socket.read(&mut buf).await;
        // WILL ECHO, split over two reads, then a greeting in one.
        socket.write_all(&[IAC, WILL]).await.expect("write");
        socket.write_all(&[OPT_ECHO]).await.expect("write");
        socket.write_all(b"hello\r\n").await.expect("write");
        let mut end = [0_u8; 16];
        let _ = socket.read(&mut end).await;
        0
    });
    let h = harness();
    let mut handle = h
        .backend
        .terminals()
        .open(telnet_target(addr, None), SIZE)
        .await
        .expect("open");
    completion(&mut handle).await.expect("connected");
    assert!(matches!(
        next_event(&mut handle.events).await,
        SessionEvent::Connected
    ));
    let model = handle.model.clone();
    assert!(wait_for_text(&model, "hello").await.contains("hello"));
    drop(handle);
    tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("server done")
        .expect("server ok");
}

#[tokio::test]
async fn telnet_auto_login_sends_each_credential_once_at_the_device_prompts() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("listen");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = [0_u8; 4096];
        let _ = socket.read(&mut buf).await; // the client's start negotiation
        socket.write_all(b"login: ").await.expect("write");
        let n = socket.read(&mut buf).await.expect("read");
        let login = buf[..n].to_vec();
        socket.write_all(b"password: ").await.expect("write");
        let n = socket.read(&mut buf).await.expect("read");
        let password = buf[..n].to_vec();
        socket.write_all(b"ready\r\n").await.expect("write");
        // A second user prompt must not re-send the user name: no further data
        // arrives, and the session closes when the test drops the handle.
        socket.write_all(b"login: ").await.expect("write");
        let mut end = [0_u8; 16];
        let _ = socket.read(&mut end).await;
        (login, password)
    });
    let h = harness();
    h.store_password("telnet-pw", "s3cr3t!").await;
    h.insert_profile("telnet", CredentialKind::Password, Some("telnet-pw"));
    let mut handle = h
        .backend
        .terminals()
        .open(telnet_target(addr, Some("telnet")), SIZE)
        .await
        .expect("open");
    completion(&mut handle).await.expect("connected");
    assert!(matches!(
        next_event(&mut handle.events).await,
        SessionEvent::Connected
    ));
    // The device echoed "ready" after the exchange; the login sent both.
    let model = handle.model.clone();
    assert!(wait_for_text(&model, "ready").await.contains("ready"));
    // End the session so the server sees the socket close.
    drop(handle);
    let (login, password) = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("server done")
        .expect("server ok");
    assert_eq!(login, b"tester\r\n");
    assert_eq!(password, b"s3cr3t!\r\n");
}

#[tokio::test]
async fn console_over_ssh_opens_the_shell_and_sends_the_wake_cr() {
    use nsn_core::ConsoleTransport;
    let mut server = TestServer::start().await;
    let h = harness();
    h.insert_profile("console-profile", CredentialKind::Password, None);
    let target = ConnectTarget::Console {
        backend: BackendIdentity::Local,
        host: server.addr.ip().to_string(),
        port: server.addr.port(),
        transport: ConsoleTransport::Ssh,
        credential: Some(CredentialRef::from("console-profile")),
        legacy_algorithms: false,
        wake_delay_ms: 50,
    };
    let mut handle = h
        .backend
        .terminals()
        .open(target, SIZE)
        .await
        .expect("open");
    let prompt = next_host_key_prompt(&mut handle).await;
    prompt
        .respond
        .send(HostKeyAnswer::Trust)
        .await
        .expect("answer");
    let secret = next_secret_prompt(&mut handle).await;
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
    // The PTY opens first, then the wake carriage return reaches the console line.
    assert_eq!(
        server.next_event().await,
        ServerEvent::Pty {
            columns: 100,
            rows: 30
        }
    );
    assert!(
        matches!(server.next_event().await, ServerEvent::Data(wake) if wake == vec![b'\r']),
        "the wake CR is the first data the console sends"
    );
}

/// Real-server smoke test (`docs/11`): a Telnet session that logs in at the
/// prompts of a live `busybox telnetd`. Runs only with `NSN_SMOKE=1`.
#[tokio::test]
async fn nsn_smoke_telnet_logs_in_at_busybox_telnetd_prompts() {
    use std::process::Stdio;
    if std::env::var_os("NSN_SMOKE").is_none() {
        return;
    }
    let port = 2323;
    let mut child = std::process::Command::new("busybox")
        .args(["telnetd", "-F", "-p", &port.to_string(), "-l", "/bin/sh"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn busybox telnetd");
    // Give the daemon a moment to bind its port.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let h = harness();
    let mut handle = h
        .backend
        .terminals()
        .open(
            ConnectTarget::Telnet {
                backend: BackendIdentity::Local,
                host: "127.0.0.1".into(),
                port,
                credential: None,
                auto_login: false,
            },
            SIZE,
        )
        .await
        .expect("open");
    let outcome = tokio::time::timeout(WAIT, &mut handle.completion).await;
    let result = outcome
        .expect("telnet completion in time")
        .expect("completion sent");
    assert!(result.is_ok(), "connected to busybox telnetd: {result:?}");
    assert!(matches!(
        next_event(&mut handle.events).await,
        SessionEvent::Connected
    ));
    // The NVT Enter (CR LF) runs a command whose echo confirms the line works.
    handle
        .input
        .send(TermInput::Bytes(b"echo NSN_SMOKE_TELNET_6\r".to_vec()))
        .await
        .expect("input");
    let model = handle.model.clone();
    let _ = wait_for_text(&model, "NSN_SMOKE_TELNET_6").await;
    handle
        .input
        .send(TermInput::Bytes(b"exit\r".to_vec()))
        .await
        .expect("input");
    drop(handle);
    let _ = child.kill();
    let _ = child.wait();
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
        jump_session_id: None,
        jump_direct: false,
        cli_flavour: None,
        sftp_start_path: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: Some(1000),
        local_echo: false,
        auto_reconnect: false,
        reconnect_delay: None,
        console_host: None,

        console_port: None,

        console_wake_delay_ms: None,

        console_protocol: None,

        console_profile_id: None,

        console_legacy_algorithms: false,

        telnet_auto_login: false,
        serial_device: None,
        serial_baud_rate: None,
        serial_data_bits: None,
        serial_parity: None,
        serial_stop_bits: None,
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
    let serial = nsn_serial::available_ports().is_ok_and(|ports| !ports.is_empty());
    let base = Capabilities::LOCAL_SHELL
        | Capabilities::HOST_KEY_PIN
        | Capabilities::TUNNELS
        | Capabilities::SFTP
        | Capabilities::RECORDINGS
        | Capabilities::BULK;
    let serial_on = if serial {
        base | Capabilities::SERIAL
    } else {
        base
    };
    assert_eq!(capabilities_for(false, serial), serial_on);
    assert_eq!(
        capabilities_for(true, serial),
        serial_on | Capabilities::CREDENTIAL_REVEAL
    );
    assert_eq!(h.backend.identity(), BackendIdentity::Local);
    assert_eq!(h.backend.capabilities(), capabilities_for(false, serial));
    assert!(h.backend.tunnels().is_some());
    assert!(h.backend.files().is_some());
    assert!(h.backend.topology().is_none());
    assert!(h.backend.assistant().is_none());
    assert!(h.backend.recordings().is_some());

    let mut events = h.backend.events();
    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    assert_eq!(h.backend.capabilities(), capabilities_for(true, serial));
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::VaultUnlocked
    );
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::CapabilitiesChanged(capabilities_for(true, serial))
    );

    h.vault().lock().await;
    assert_eq!(h.backend.capabilities(), capabilities_for(false, serial));
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::VaultLocked
    );
    assert_eq!(
        events.recv().await.expect("event"),
        BackendEvent::CapabilitiesChanged(capabilities_for(false, serial))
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
    async fn the_shell_reports_its_working_directory() {
        let h = harness_with_shell(Some(shell(
            "printf '\\033]7;file://host/tmp/nsn%%20dir\\007'; read line",
        )));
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
        let reported = timeout(WAIT, async {
            loop {
                if let SessionEvent::WorkingDirectory(url) = next_event(&mut handle.events).await {
                    break url;
                }
            }
        })
        .await
        .expect("a working directory report");
        assert_eq!(reported, "file://host/tmp/nsn%20dir");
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
        let recents = h.backend.sessions().list().await.expect("list").recents;
        assert_eq!(recents.len(), 1);
        assert_eq!(recents[0].key, "local-1");
        assert_eq!(recents[0].saved_session_id.as_deref(), Some("local-1"));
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

/// A vault over the harness's store, unlocked, to look at records the backend wrote.
async fn second_vault(h: &Harness) -> Vault {
    let vault = Vault::with_kdf_params(
        h.store.clone(),
        Arc::new(NoKeychain),
        KdfParams {
            m_kib: 32,
            t: 1,
            p: 1,
        },
    );
    vault
        .unlock(&Secret::new(MASTER.to_owned()))
        .await
        .expect("unlock");
    vault
}

fn draft(
    id: &str,
    kind: CredentialKind,
    secret: nsn_backend::SecretChange,
) -> nsn_backend::CredentialDraft {
    nsn_backend::CredentialDraft {
        id: id.to_owned(),
        name: format!("Profile {id}"),
        kind,
        auto_commands: None,
        jump_host_id: None,
        jump_session_id: None,
        certificate_public_key: None,
        settings: nsn_core::ProfileSettings::default(),
        username: Some("admin".to_owned()),
        secret,
    }
}

#[tokio::test]
async fn a_saved_password_goes_to_the_vault_and_the_row_holds_only_a_reference() {
    use nsn_backend::SecretChange;

    let h = harness();
    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    let canary = "nsn-t6-password-canary";
    let saved = h
        .backend
        .credentials()
        .save_profile(draft(
            "p1",
            CredentialKind::Password,
            SecretChange::Password(Secret::new(canary.to_owned())),
        ))
        .await
        .expect("save");
    assert_eq!(saved.name, "Profile p1");
    assert_eq!(saved.username.as_deref(), Some("admin"));
    let record = saved.vault_record_id.clone().expect("a vault reference");
    assert!(!record.contains(canary));
    let resolved = h
        .backend
        .credentials()
        .resolve(&CredentialRef::from("p1"))
        .await
        .expect("resolve");
    assert_eq!(resolved.expose_secret(), canary);
    // Nothing of the secret is in the metadata table.
    let dump = format!("{:?}", h.backend.credentials().list().await.expect("list"));
    assert!(!dump.contains(canary));

    // Keeping the secret while renaming leaves the record in place.
    let mut renamed = draft("p1", CredentialKind::Password, SecretChange::Keep);
    renamed.name = "Renamed".to_owned();
    renamed.username = None;
    let again = h
        .backend
        .credentials()
        .save_profile(renamed)
        .await
        .expect("rename");
    assert_eq!(again.name, "Renamed");
    assert_eq!(again.username, None);
    assert_eq!(again.vault_record_id.as_deref(), Some(record.as_str()));
    assert_eq!(
        h.backend
            .credentials()
            .resolve(&CredentialRef::from("p1"))
            .await
            .expect("resolve")
            .expose_secret(),
        canary
    );
}

#[tokio::test]
async fn saving_a_secret_needs_the_vault_and_a_refusal_changes_nothing() {
    use nsn_backend::SecretChange;

    let h = harness();
    let secret = || SecretChange::Password(Secret::new("pw".to_owned()));
    let missing = h
        .backend
        .credentials()
        .save_profile(draft("p", CredentialKind::Password, secret()))
        .await
        .expect_err("no vault");
    assert_eq!(
        missing,
        BackendError::NotFound {
            resource: "vault".to_owned()
        }
    );
    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    h.vault().lock().await;
    let locked = h
        .backend
        .credentials()
        .save_profile(draft("p", CredentialKind::Password, secret()))
        .await
        .expect_err("locked");
    assert_eq!(locked, BackendError::VaultLocked);
    assert_eq!(locked.next(), Some(nsn_core::NextAction::UnlockVault));
    assert!(
        h.backend
            .credentials()
            .list()
            .await
            .expect("list")
            .is_empty(),
        "a refused save leaves no profile"
    );
    // A password profile without a stored password needs no vault.
    let asks = h
        .backend
        .credentials()
        .save_profile(draft("ask", CredentialKind::Password, SecretChange::Clear))
        .await
        .expect("ask each time");
    assert_eq!(asks.vault_record_id, None);
}

#[tokio::test]
async fn key_files_are_imported_and_kind_changes_replace_the_record() {
    use nsn_backend::SecretChange;

    let h = harness();
    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    let dir = std::env::temp_dir().join(format!("nsn-t6-keys-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let key = dir.join("id_test");
    std::fs::write(
        &key,
        "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n",
    )
    .expect("key");
    let junk = dir.join("junk");
    std::fs::write(&junk, "hello").expect("junk");

    for bad in [junk.clone(), dir.join("missing")] {
        let error = h
            .backend
            .credentials()
            .save_profile(draft("k", CredentialKind::Key, SecretChange::KeyFile(bad)))
            .await
            .expect_err("not a key");
        assert_eq!(
            error,
            BackendError::InvalidInput {
                field: "key file".to_owned()
            }
        );
    }
    let missing_key = h
        .backend
        .credentials()
        .save_profile(draft("k", CredentialKind::Key, SecretChange::Clear))
        .await
        .expect_err("a key profile needs a key");
    assert!(matches!(missing_key, BackendError::InvalidInput { .. }));

    let saved = h
        .backend
        .credentials()
        .save_profile(draft("k", CredentialKind::Key, SecretChange::KeyFile(key)))
        .await
        .expect("import");
    assert_eq!(saved.kind, CredentialKind::Key);
    let vault = second_vault(&h).await;
    assert_eq!(vault.list(RecordKind::SshKey).await.expect("keys").len(), 1);

    // Becoming an agent profile drops the imported key.
    let agent = h
        .backend
        .credentials()
        .save_profile(draft("k", CredentialKind::Agent, SecretChange::Keep))
        .await
        .expect("agent");
    assert_eq!(agent.vault_record_id, None);
    assert!(
        vault
            .list(RecordKind::SshKey)
            .await
            .expect("keys")
            .is_empty(),
        "the imported key is gone"
    );
    std::fs::remove_dir_all(&dir).expect("remove the key directory");
}

#[tokio::test]
async fn deleting_a_profile_removes_its_record_and_unlinks_sessions() {
    use nsn_backend::SecretChange;

    let h = harness();
    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    h.backend
        .credentials()
        .save_profile(draft(
            "p",
            CredentialKind::Password,
            SecretChange::Password(Secret::new("pw".to_owned())),
        ))
        .await
        .expect("save");
    h.backend
        .sessions()
        .create_session(saved_session("s", SessionProtocol::Ssh, None, Some("p")))
        .await
        .expect("session");
    let vault = second_vault(&h).await;
    assert_eq!(
        vault
            .list(RecordKind::CredentialProfile)
            .await
            .expect("records")
            .len(),
        1
    );
    assert!(
        h.backend
            .credentials()
            .delete_profile("p")
            .await
            .expect("delete")
    );
    assert!(
        !h.backend
            .credentials()
            .delete_profile("p")
            .await
            .expect("again")
    );
    assert!(
        vault
            .list(RecordKind::CredentialProfile)
            .await
            .expect("records")
            .is_empty(),
        "the password record is gone"
    );
    let listed = h.backend.sessions().list().await.expect("list");
    assert_eq!(listed.sessions[0].credential_profile_id, None);
}

#[tokio::test]
async fn a_session_may_name_a_built_in_theme_and_no_other() {
    let h = harness();
    let mut themed = saved_session("t", SessionProtocol::Ssh, None, None);
    themed.terminal_theme_id = Some("dracula".to_owned());
    let created = h
        .backend
        .sessions()
        .create_session(themed)
        .await
        .expect("built-in theme");
    assert_eq!(created.terminal_theme_id.as_deref(), Some("dracula"));

    let mut unknown = saved_session("u", SessionProtocol::Ssh, None, None);
    unknown.terminal_theme_id = Some("no-such-theme".to_owned());
    assert_eq!(
        h.backend
            .sessions()
            .create_session(unknown)
            .await
            .expect_err("unknown theme"),
        BackendError::InvalidInput {
            field: "theme".to_owned()
        }
    );

    let patched = h
        .backend
        .sessions()
        .update_session(
            "t",
            SavedSessionPatch {
                terminal_theme_id: Patch::Set("nord".to_owned()),
                ..SavedSessionPatch::default()
            },
            20,
        )
        .await
        .expect("patch theme");
    assert_eq!(patched.terminal_theme_id.as_deref(), Some("nord"));
}

#[tokio::test]
async fn the_window_layout_is_kept_as_one_replaceable_definition() {
    let h = harness();
    let layouts = h
        .backend
        .layouts()
        .expect("the local backend keeps layouts");
    assert_eq!(layouts.load().await.expect("load"), None);
    layouts.save("{\"v\":1}".to_owned()).await.expect("save");
    assert_eq!(
        layouts.load().await.expect("load").as_deref(),
        Some("{\"v\":1}")
    );
    layouts
        .save("{\"v\":2}".to_owned())
        .await
        .expect("save again");
    assert_eq!(
        layouts.load().await.expect("load").as_deref(),
        Some("{\"v\":2}")
    );
    let rows = h
        .store
        .lock()
        .expect("store")
        .window_layouts()
        .list()
        .expect("list");
    assert_eq!(rows.len(), 1, "saving replaces; it never accumulates");
}

#[tokio::test]
async fn settings_are_read_by_key_prefix_in_key_order() {
    let h = harness();
    {
        let store = h.store.lock().expect("store");
        for (key, value) in [
            ("terminal.copy_on_select", "true"),
            ("clips.max_count", "5"),
            ("terminal.bell", "none"),
        ] {
            store
                .settings()
                .create(&nsn_store::NewSetting {
                    key: key.to_owned(),
                    value: value.to_owned(),
                    updated_at: 1,
                })
                .expect("create");
        }
    }
    let settings = h
        .backend
        .settings()
        .expect("the local backend keeps settings");
    assert_eq!(
        settings.with_prefix("terminal.").await.expect("read"),
        vec![
            ("terminal.bell".to_owned(), "none".to_owned()),
            ("terminal.copy_on_select".to_owned(), "true".to_owned()),
        ]
    );
    assert_eq!(
        settings.with_prefix("none.").await.expect("read"),
        Vec::<(String, String)>::new()
    );
}

#[tokio::test]
async fn settings_writes_and_resets_persist_and_are_announced() {
    let h = harness();
    let settings = h
        .backend
        .settings()
        .expect("the local backend keeps settings");
    let mut changes = settings.changes();
    settings
        .set("terminal.bell", "none")
        .await
        .expect("set bell");
    settings
        .set("terminal.bell", "visual")
        .await
        .expect("replace bell");
    settings
        .set("terminal.font_size", "16")
        .await
        .expect("set size");
    for expected in ["terminal.bell", "terminal.bell", "terminal.font_size"] {
        assert_eq!(
            changes.recv().await.expect("a change"),
            nsn_backend::SettingsChanged {
                keys: vec![expected.to_owned()]
            }
        );
    }
    assert_eq!(
        settings.with_prefix("terminal.").await.expect("read"),
        vec![
            ("terminal.bell".to_owned(), "visual".to_owned()),
            ("terminal.font_size".to_owned(), "16".to_owned()),
        ]
    );
    // A reset forgets the stored values and names only the keys it removed.
    settings
        .reset(&["terminal.bell".to_owned(), "terminal.absent".to_owned()])
        .await
        .expect("reset");
    assert_eq!(
        changes.recv().await.expect("a change"),
        nsn_backend::SettingsChanged {
            keys: vec!["terminal.bell".to_owned()]
        }
    );
    assert_eq!(
        settings.with_prefix("terminal.").await.expect("read"),
        vec![("terminal.font_size".to_owned(), "16".to_owned())]
    );
    // Resetting nothing that is stored announces nothing.
    settings
        .reset(&["terminal.bell".to_owned()])
        .await
        .expect("reset again");
    assert!(changes.try_recv().is_err());
}

#[tokio::test]
async fn the_master_password_changes_only_with_the_current_one() {
    let h = harness();
    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    let new = Secret::new("a different long passphrase".to_owned());
    let wrong = h
        .vault()
        .change_password(&Secret::new("not the master password".to_owned()), &new)
        .await
        .expect_err("a wrong current password is refused");
    assert_eq!(wrong.kind, nsn_backend::VaultFailureKind::PasswordWrong);
    let weak = h
        .vault()
        .change_password(
            &Secret::new(MASTER.to_owned()),
            &Secret::new("short".to_owned()),
        )
        .await
        .expect_err("a short password is refused");
    assert!(matches!(
        weak.kind,
        nsn_backend::VaultFailureKind::PasswordWeak(_)
    ));
    h.vault()
        .change_password(&Secret::new(MASTER.to_owned()), &new)
        .await
        .expect("change");
    h.vault().lock().await;
    assert_eq!(
        h.vault()
            .unlock(&Secret::new(MASTER.to_owned()))
            .await
            .expect_err("the old password no longer opens it")
            .kind,
        nsn_backend::VaultFailureKind::PasswordWrong
    );
    h.vault().unlock(&new).await.expect("the new one does");
}

#[tokio::test]
async fn the_backend_serves_snippets_that_survive_in_the_store() {
    let h = harness();
    let snippets = h
        .backend
        .snippets()
        .expect("the local backend keeps snippets");
    let made = snippets
        .create(nsn_backend::SnippetDraft {
            name: "Version".to_owned(),
            body: "show version".to_owned(),
            folder: None,
            host_filter: Some("core-rtr".to_owned()),
        })
        .await
        .expect("create");
    assert_eq!(snippets.list().await.expect("list"), vec![made.clone()]);
    let rows = h
        .store
        .lock()
        .expect("store")
        .snippets()
        .list()
        .expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].body, "show version");
    assert!(snippets.delete(&made.id).await.expect("delete"));
}

#[tokio::test]
async fn a_favourite_is_a_patched_flag_that_new_sessions_start_without() {
    let h = harness();
    let catalog = h.backend.sessions();
    let created = catalog
        .create_session(saved_session("s1", SessionProtocol::Local, None, None))
        .await
        .expect("create");
    assert!(!created.favorite);
    let starred = catalog
        .update_session(
            "s1",
            SavedSessionPatch {
                favorite: RequiredPatch::Set(true),
                ..SavedSessionPatch::default()
            },
            5,
        )
        .await
        .expect("star");
    assert!(starred.favorite);
    assert!(catalog.list().await.expect("list").sessions[0].favorite);
}

fn folder(id: &str, parent: Option<&str>, position: i64) -> NewFolder {
    NewFolder {
        id: id.into(),
        name: id.into(),
        parent_id: parent.map(Into::into),
        position,
        created_at: 1,
        updated_at: 1,
    }
}

fn place(node: TreeNode, parent: Option<&str>, position: i64) -> Placement {
    Placement {
        node,
        parent_id: parent.map(Into::into),
        position,
    }
}

#[tokio::test]
async fn arranging_moves_and_reorders_together_and_refuses_a_folder_inside_itself() {
    let h = harness();
    let catalog = h.backend.sessions();
    for new in [folder("a", None, 0), folder("b", Some("a"), 0)] {
        catalog.create_folder(new).await.expect("folder");
    }
    for id in ["s1", "s2"] {
        catalog
            .create_session(saved_session(id, SessionProtocol::Local, None, None))
            .await
            .expect("session");
    }
    catalog.arrange(Vec::new(), 9).await.expect("nothing to do");
    catalog
        .arrange(
            vec![
                place(TreeNode::Session("s1".into()), Some("b"), 3),
                place(TreeNode::Session("s2".into()), None, 0),
                place(TreeNode::Folder("b".into()), None, 5),
            ],
            50,
        )
        .await
        .expect("arrange");
    let snapshot = catalog.list().await.expect("list");
    let session = |id: &str| {
        snapshot
            .sessions
            .iter()
            .find(|session| session.id == id)
            .expect("session")
            .clone()
    };
    assert_eq!(session("s1").folder_id.as_deref(), Some("b"));
    assert_eq!(session("s1").position, 3);
    assert_eq!(session("s1").updated_at, 50);
    assert_eq!(session("s2").folder_id, None);
    let b = snapshot.folders.iter().find(|f| f.id == "b").expect("b");
    assert_eq!((b.parent_id.clone(), b.position), (None, 5));

    // `a` into `b` would loop (b is no longer a child of a, so use a into a).
    let refused = catalog
        .arrange(
            vec![
                place(TreeNode::Session("s2".into()), Some("a"), 7),
                place(TreeNode::Folder("a".into()), Some("a"), 0),
            ],
            60,
        )
        .await;
    assert!(refused.is_err());
    let after = catalog.list().await.expect("list");
    assert_eq!(after, snapshot, "a refused arrangement changes nothing");
}

async fn open_direct(h: &Harness, addr: std::net::SocketAddr, user: Option<&str>) {
    let handle = h
        .backend
        .terminals()
        .open(
            ConnectTarget::Ssh {
                backend: BackendIdentity::Local,
                host: addr.ip().to_string(),
                port: addr.port(),
                user: user.map(str::to_owned),
                credential: None,
            },
            SIZE,
        )
        .await
        .expect("open");
    drop(handle);
}

#[tokio::test]
async fn direct_connections_are_recents_once_each_newest_first_and_can_be_removed() {
    let server = TestServer::start().await;
    let h = harness();
    open_direct(&h, server.addr, Some("ops")).await;
    open_direct(&h, server.addr, None).await;
    open_direct(&h, server.addr, Some("ops")).await;
    let catalog = h.backend.sessions();
    let recents = catalog.list().await.expect("list").recents;
    let users = recents
        .iter()
        .map(|recent| recent.user.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(users, [Some("ops"), None]);
    assert!(
        recents
            .iter()
            .all(|recent| recent.saved_session_id.is_none())
    );
    assert!(recents[0].connected_at > 0);
    assert_eq!(recents[0].port, server.addr.port());

    assert!(
        catalog
            .remove_recent(&recents[0].key)
            .await
            .expect("remove")
    );
    assert!(!catalog.remove_recent(&recents[0].key).await.expect("again"));
    let left = catalog.list().await.expect("list").recents;
    assert_eq!(left, vec![recents[1].clone()]);
}

#[tokio::test]
async fn recents_written_before_times_were_kept_are_still_read_and_dead_ones_dropped() {
    let h = harness();
    let catalog = h.backend.sessions();
    catalog
        .create_session(saved_session("kept", SessionProtocol::Local, None, None))
        .await
        .expect("create");
    h.store
        .lock()
        .expect("store")
        .settings()
        .create(&NewSetting {
            key: "sessions.recents".into(),
            value: "gone\nkept".into(),
            updated_at: 1,
        })
        .expect("seed");
    let recents = catalog.list().await.expect("list").recents;
    assert_eq!(recents.len(), 1);
    assert_eq!(recents[0].key, "kept");
    assert_eq!(recents[0].connected_at, 0);
}

#[tokio::test]
async fn profile_settings_are_saved_and_listed_and_out_of_range_values_are_refused() {
    use nsn_backend::SecretChange;
    use nsn_core::ProfileSettings;

    let h = harness();
    let settings = ProfileSettings {
        default_port: Some(2222),
        keepalive_seconds: Some(0),
        connect_timeout_seconds: Some(45),
        terminal_theme_id: Some("dracula".to_owned()),
        font_family: Some("Menlo".to_owned()),
        font_size: Some(13),
        scrollback_lines: Some(5_000),
        local_echo: true,
        auto_reconnect: true,
        reconnect_delay: Some(20),
    };
    let mut saved = draft("p1", CredentialKind::Agent, SecretChange::Keep);
    saved.settings = settings.clone();
    saved.auto_commands = Some(r#"["terminal length 0"]"#.to_owned());
    let created = h
        .backend
        .credentials()
        .save_profile(saved)
        .await
        .expect("save");
    assert_eq!(created.settings, settings);
    assert_eq!(
        created.auto_commands.as_deref(),
        Some(r#"["terminal length 0"]"#)
    );
    let listed = h.backend.credentials().list().await.expect("list");
    assert_eq!(listed[0].settings, settings);

    // Saving again replaces the whole set; an empty set inherits everything.
    let again = draft("p1", CredentialKind::Agent, SecretChange::Keep);
    let cleared = h
        .backend
        .credentials()
        .save_profile(again)
        .await
        .expect("save again");
    assert_eq!(cleared.settings, ProfileSettings::default());
    assert_eq!(cleared.auto_commands, None);

    for bad in [
        ProfileSettings {
            font_size: Some(99),
            ..ProfileSettings::default()
        },
        ProfileSettings {
            scrollback_lines: Some(50),
            ..ProfileSettings::default()
        },
        ProfileSettings {
            connect_timeout_seconds: Some(0),
            ..ProfileSettings::default()
        },
        ProfileSettings {
            terminal_theme_id: Some("no-such-theme".to_owned()),
            ..ProfileSettings::default()
        },
    ] {
        let mut refused = draft("p2", CredentialKind::Agent, SecretChange::Keep);
        refused.settings = bad;
        assert!(matches!(
            h.backend.credentials().save_profile(refused).await,
            Err(BackendError::InvalidInput { .. })
        ));
    }
}

#[tokio::test]
async fn a_session_with_no_port_connects_on_its_profiles_default_port() {
    use nsn_core::ProfileSettings;

    let server = TestServer::start().await;
    let h = harness();
    h.insert_profile("pw", CredentialKind::Password, None);
    h.store
        .lock()
        .expect("store")
        .credential_profiles()
        .update(
            "pw",
            nsn_store::CredentialProfilePatch {
                settings: nsn_core::RequiredPatch::Set(ProfileSettings {
                    default_port: Some(i64::from(server.addr.port())),
                    ..ProfileSettings::default()
                }),
                ..nsn_store::CredentialProfilePatch::default()
            },
            2,
        )
        .expect("set the default port");
    let mut saved = saved_session(
        "inherit",
        SessionProtocol::Ssh,
        Some(&server.addr),
        Some("pw"),
    );
    saved.port = None;
    saved.scrollback_lines = None;
    h.backend
        .sessions()
        .create_session(saved)
        .await
        .expect("create");
    let mut handle = h
        .backend
        .terminals()
        .open(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: "inherit".into(),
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

    // An out-of-range session value is refused before it is stored.
    let mut bad = saved_session("bad", SessionProtocol::Ssh, None, None);
    bad.scrollback_lines = Some(10);
    assert!(matches!(
        h.backend.sessions().create_session(bad).await,
        Err(BackendError::InvalidInput { .. })
    ));
}

#[tokio::test]
async fn jump_host_cycles_depth_and_in_use_delete_are_refused() {
    let h = harness();
    let catalog = h.backend.sessions();

    // Build an 8-hop chain: hop-1 <- hop-2 <- ... <- hop-8.
    for i in 1..=8 {
        catalog
            .create_jump_host(nsn_core::NewJumpHost {
                id: format!("hop-{i}"),
                name: format!("Hop {i}"),
                host: format!("10.0.0.{i}"),
                port: 22,
                credential_profile_id: None,
                parent_jump_host_id: (i > 1).then(|| format!("hop-{}", i - 1)),
                position: i,
                created_at: 1,
                updated_at: 1,
            })
            .await
            .expect("create hop");
    }

    // 9th hop exceeds MAX_JUMP_HOPS (8).
    assert!(matches!(
        catalog
            .create_jump_host(nsn_core::NewJumpHost {
                id: "hop-9".into(),
                name: "Hop 9".into(),
                host: "10.0.0.9".into(),
                port: 22,
                credential_profile_id: None,
                parent_jump_host_id: Some("hop-8".into()),
                position: 9,
                created_at: 1,
                updated_at: 1,
            })
            .await,
        Err(BackendError::InvalidInput { .. })
    ));

    // Cycle: hop-1 -> hop-2 is refused.
    assert!(matches!(
        catalog
            .update_jump_host(
                "hop-1",
                nsn_core::JumpHostPatch {
                    parent_jump_host_id: Patch::Set("hop-2".into()),
                    ..nsn_core::JumpHostPatch::default()
                },
                2
            )
            .await,
        Err(BackendError::InvalidInput { .. })
    ));

    // Delete a jump host that another jump host uses -> InUse listing the user.
    let err = catalog.delete_jump_host("hop-1").await.expect_err("in use");
    assert!(
        matches!(&err, BackendError::InUse { users, .. } if users.iter().any(|u| u.contains("Hop 2")))
    );

    // A saved session referencing hop-8 blocks deleting hop-8.
    let mut sess = saved_session("edge", SessionProtocol::Ssh, None, None);
    sess.host = Some("10.1.1.1".into());
    sess.jump_host_id = Some("hop-8".into());
    catalog.create_session(sess).await.expect("create session");
    let err = catalog
        .delete_jump_host("hop-8")
        .await
        .expect_err("used by session");
    assert!(
        matches!(&err, BackendError::InUse { users, .. } if users.iter().any(|u| u.contains("Session edge")))
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn multi_hop_jump_chain_connects_through_local_backend_with_hop_labels_and_locked_vault_check()
 {
    let h = harness();
    let hop1 = TestServer::start_with_options("hop1-pw".to_owned(), true).await;
    let hop2 = TestServer::start_with_options("hop2-pw".to_owned(), true).await;
    let target = TestServer::start_with_options("target-pw".to_owned(), false).await;

    // Create vault and store distinct passwords for each hop.
    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    for (id, pw) in [
        ("p-hop1", "hop1-pw"),
        ("p-hop2", "hop2-pw"),
        ("p-target", "target-pw"),
    ] {
        h.backend
            .credentials()
            .save_profile(nsn_backend::CredentialDraft {
                id: id.into(),
                name: id.into(),
                kind: CredentialKind::Password,
                username: Some(USER.into()),
                auto_commands: None,
                jump_host_id: None,
                jump_session_id: None,
                certificate_public_key: None,
                settings: nsn_core::ProfileSettings::default(),
                secret: nsn_backend::SecretChange::Password(Secret::new(pw.to_owned())),
            })
            .await
            .expect("save profile");
    }

    h.backend
        .sessions()
        .create_jump_host(nsn_core::NewJumpHost {
            id: "j1".into(),
            name: "Bastion 1".into(),
            host: hop1.addr.ip().to_string(),
            port: i64::from(hop1.addr.port()),
            credential_profile_id: Some("p-hop1".into()),
            parent_jump_host_id: None,
            position: 0,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .expect("j1");
    h.backend
        .sessions()
        .create_jump_host(nsn_core::NewJumpHost {
            id: "j2".into(),
            name: "Bastion 2".into(),
            host: hop2.addr.ip().to_string(),
            port: i64::from(hop2.addr.port()),
            credential_profile_id: Some("p-hop2".into()),
            parent_jump_host_id: Some("j1".into()),
            position: 1,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .expect("j2");

    let mut target_sess = saved_session(
        "deep-router",
        SessionProtocol::Ssh,
        Some(&target.addr),
        Some("p-target"),
    );
    target_sess.jump_host_id = Some("j2".into());
    h.backend
        .sessions()
        .create_session(target_sess)
        .await
        .expect("target session");

    // Lock vault -> opening must fail with VaultLocked.
    h.vault().lock().await;
    let mut locked_handle = h
        .backend
        .terminals()
        .open(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: "deep-router".into(),
            },
            SIZE,
        )
        .await
        .expect("open returns handle");
    let locked_err = completion(&mut locked_handle)
        .await
        .expect_err("vault locked");
    assert_eq!(locked_err.code(), "vault.locked");

    // Unlock vault -> all 3 hops prompt in order with hop labels (1 of 3, 2 of 3, 3 of 3).
    h.vault()
        .unlock(&Secret::new(MASTER.to_owned()))
        .await
        .expect("unlock");
    let mut handle = h
        .backend
        .terminals()
        .open(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: "deep-router".into(),
            },
            SIZE,
        )
        .await
        .expect("open");

    let mut seen_hops = Vec::new();
    for expected_index in 1..=3 {
        let prompt = next_host_key_prompt(&mut handle).await;
        let hop = prompt.hop.expect("multi-hop prompt carries HopLabel");
        assert_eq!(hop.index, expected_index);
        assert_eq!(hop.total, 3);
        seen_hops.push(hop.name);
        prompt
            .respond
            .send(HostKeyAnswer::Trust)
            .await
            .expect("trust");
    }
    assert_eq!(
        seen_hops,
        vec!["Bastion 1", "Bastion 2", "Session deep-router"]
    );
    completion(&mut handle)
        .await
        .expect("connected through 2 hops");
    let conn = handle.stats.connection().expect("negotiated");
    assert_eq!(conn.jump_chain, vec!["Bastion 1", "Bastion 2"]);
}

async fn free_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    listener.local_addr().expect("addr").port()
}

async fn echo_server() -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind echo");
    let addr = listener.local_addr().expect("addr");
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0_u8; 4096];
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (addr, task)
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn standalone_tunnels_prompt_host_key_share_connection_and_refuse_non_loopback() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let h = harness();
    let tunnels = h.backend.tunnels().expect("tunnels service");
    let server = TestServer::start().await;
    let (echo_addr, echo_task) = echo_server().await;

    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    h.backend
        .credentials()
        .save_profile(nsn_backend::CredentialDraft {
            id: "tp".into(),
            name: "Tunnel prof".into(),
            kind: CredentialKind::Password,
            username: Some(USER.into()),
            auto_commands: None,
            jump_host_id: None,
            jump_session_id: None,
            certificate_public_key: None,
            settings: nsn_core::ProfileSettings::default(),
            secret: nsn_backend::SecretChange::Password(Secret::new(PASSWORD.to_owned())),
        })
        .await
        .expect("profile");

    // Non-loopback bind is refused on save.
    let bad_port = i64::from(free_port().await);
    let bad = nsn_core::Tunnel {
        id: "bad".into(),
        name: "Bad".into(),
        session_id: None,
        host: Some(server.addr.ip().to_string()),
        port: Some(i64::from(server.addr.port())),
        credential_profile_id: Some("tp".into()),
        jump_host_id: None,
        jump_session_id: None,
        direction: nsn_core::TunnelDirection::Local,
        listen_host: "0.0.0.0".into(),
        listen_port: bad_port,
        target_host: Some(echo_addr.ip().to_string()),
        target_port: Some(i64::from(echo_addr.port())),
        enabled: true,
        auto_start: false,
        auto_reconnect: false,
        max_retries: 5,
        created_at: 1,
        updated_at: 1,
    };
    assert!(matches!(
        tunnels.save(bad).await,
        Err(BackendError::InvalidInput { .. })
    ));

    let port1 = free_port().await;
    let port2 = free_port().await;
    for (id, port) in [("t1", port1), ("t2", port2)] {
        tunnels
            .save(nsn_core::Tunnel {
                id: id.into(),
                name: format!("Tunnel {id}"),
                session_id: None,
                host: Some(server.addr.ip().to_string()),
                port: Some(i64::from(server.addr.port())),
                credential_profile_id: Some("tp".into()),
                jump_host_id: None,
                jump_session_id: None,
                direction: nsn_core::TunnelDirection::Local,
                listen_host: "127.0.0.1".into(),
                listen_port: i64::from(port),
                target_host: Some(echo_addr.ip().to_string()),
                target_port: Some(i64::from(echo_addr.port())),
                enabled: true,
                auto_start: false,
                auto_reconnect: false,
                max_retries: 5,
                created_at: 1,
                updated_at: 1,
            })
            .await
            .expect("save tunnel");
    }

    let mut events = tunnels.events();
    tunnels.start("t1").await.expect("start t1");

    // Answer the tunnel's host-key prompt.
    let prompt_seen = tokio::time::timeout(WAIT, async {
        loop {
            if let Ok(nsn_backend::TunnelEvent::Prompt(SessionPrompt::HostKey(prompt))) =
                events.recv().await
            {
                assert!(
                    prompt
                        .hop
                        .as_ref()
                        .is_some_and(|h| h.name.contains("Tunnel t1"))
                );
                let _ = prompt.respond.send(HostKeyAnswer::Trust).await;
                return true;
            }
        }
    })
    .await
    .expect("host-key prompt");
    assert!(prompt_seen);

    // Wait for t1 to reach Connected.
    tokio::time::timeout(WAIT, async {
        loop {
            let list = tunnels.list().await.expect("list");
            if list
                .iter()
                .any(|s| s.tunnel.id == "t1" && s.status == nsn_backend::TunnelStatus::Connected)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("t1 connected");

    // Start t2: reuses the pooled connection with no new host-key prompt.
    tunnels.start("t2").await.expect("start t2");
    tokio::time::timeout(WAIT, async {
        loop {
            let list = tunnels.list().await.expect("list");
            if list
                .iter()
                .any(|s| s.tunnel.id == "t2" && s.status == nsn_backend::TunnelStatus::Connected)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("t2 connected");

    // Both tunnels forward echo traffic.
    for port in [port1, port2] {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        s.write_all(b"tunnel-ok").await.expect("write");
        let mut out = [0_u8; 9];
        s.read_exact(&mut out).await.expect("read");
        assert_eq!(&out, b"tunnel-ok");
    }

    tunnels.stop("t1").await.expect("stop t1");
    tunnels.stop("t2").await.expect("stop t2");
    echo_task.abort();
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn per_session_forward_starts_with_session_and_stops_on_disconnect() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let h = harness();
    let tunnels = h.backend.tunnels().expect("tunnels service");
    let server = TestServer::start().await;
    let (echo_addr, echo_task) = echo_server().await;

    h.vault()
        .create(&Secret::new(MASTER.to_owned()))
        .await
        .expect("create vault");
    h.backend
        .credentials()
        .save_profile(nsn_backend::CredentialDraft {
            id: "sp".into(),
            name: "Session prof".into(),
            kind: CredentialKind::Password,
            username: Some(USER.into()),
            auto_commands: None,
            jump_host_id: None,
            jump_session_id: None,
            certificate_public_key: None,
            settings: nsn_core::ProfileSettings::default(),
            secret: nsn_backend::SecretChange::Password(Secret::new(PASSWORD.to_owned())),
        })
        .await
        .expect("profile");

    let saved = saved_session(
        "with-fwd",
        SessionProtocol::Ssh,
        Some(&server.addr),
        Some("sp"),
    );
    h.backend
        .sessions()
        .create_session(saved)
        .await
        .expect("create session");
    let local_port = free_port().await;
    tunnels
        .replace_session_forwards(
            "with-fwd",
            vec![nsn_core::Tunnel {
                id: "sf1".into(),
                name: "Echo".into(),
                session_id: Some("with-fwd".into()),
                host: None,
                port: None,
                credential_profile_id: None,
                jump_host_id: None,
                jump_session_id: None,
                direction: nsn_core::TunnelDirection::Local,
                listen_host: "127.0.0.1".into(),
                listen_port: i64::from(local_port),
                target_host: Some(echo_addr.ip().to_string()),
                target_port: Some(i64::from(echo_addr.port())),
                enabled: true,
                auto_start: false,
                auto_reconnect: false,
                max_retries: 0,
                created_at: 1,
                updated_at: 1,
            }],
        )
        .await
        .expect("save forward");

    let mut handle = h
        .backend
        .terminals()
        .open(
            ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: "with-fwd".into(),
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
        .expect("trust");
    completion(&mut handle).await.expect("connected");

    // Forward is active on the session's own connection and listed in stats + tunnels.
    assert_eq!(handle.stats.forwards().len(), 1);
    let list = tunnels.list().await.expect("list");
    assert!(list.iter().any(|s| s.tunnel.id == "sf1"));

    let mut client = tokio::net::TcpStream::connect(("127.0.0.1", local_port))
        .await
        .expect("connect");
    client.write_all(b"sess-echo").await.expect("write");
    let mut out = [0_u8; 9];
    client.read_exact(&mut out).await.expect("read");
    assert_eq!(&out, b"sess-echo");
    drop(client);

    // Closing the session stops the forward and removes it from the list.
    drop(handle);
    tokio::time::timeout(WAIT, async {
        loop {
            if tunnels.list().await.expect("list").is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("session forward unregistered");
    echo_task.abort();
}

/// The file browser against the fixture's SFTP subsystem (`docs/11` M2-T10).
mod files {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering;

    use nsn_backend::{
        ConflictAnswer, ConflictPolicy, FileEvent, FileService, SftpHandle, TransferDirection,
        TransferId, TransferOutcome, TransferRequest,
    };
    use nsn_core::{FileKind, SessionId, TreeCount};
    use tokio::sync::mpsc;

    use super::*;

    fn service(h: &Harness) -> &dyn FileService {
        h.backend.files().expect("the local backend serves files")
    }

    /// Trust every host key and give the password to every secret prompt.
    fn answer_prompts(mut events: broadcast::Receiver<SessionEvent>) {
        tokio::spawn(async move {
            while let Ok(event) = events.recv().await {
                match event {
                    SessionEvent::Prompt(SessionPrompt::HostKey(prompt)) => {
                        let _ = prompt.respond.send(HostKeyAnswer::Trust).await;
                    }
                    SessionEvent::Prompt(SessionPrompt::Secret(prompt)) => {
                        let _ = prompt.respond.send(Secret::new(PASSWORD.to_owned())).await;
                    }
                    _ => {}
                }
            }
        });
    }

    async fn open(
        h: &Harness,
        target: ConnectTarget,
    ) -> (SessionId, mpsc::UnboundedReceiver<FileEvent>) {
        let SftpHandle {
            id,
            events,
            session_events,
            completion,
        } = service(h).open(target).await.expect("open");
        answer_prompts(session_events);
        timeout(WAIT, completion)
            .await
            .expect("completion in time")
            .expect("completion sent")
            .expect("SFTP open");
        (id, events)
    }

    fn saved(id: &str) -> ConnectTarget {
        ConnectTarget::Saved {
            backend: BackendIdentity::Local,
            id: id.to_owned(),
        }
    }

    async fn create(
        h: &Harness,
        server: &TestServer,
        id: &str,
        start: Option<&str>,
        flavour: Option<&str>,
    ) {
        let mut session = saved_session(id, SessionProtocol::Ssh, Some(&server.addr), Some("pw"));
        session.sftp_start_path = start.map(str::to_owned);
        session.cli_flavour = flavour.map(str::to_owned);
        h.backend
            .sessions()
            .create_session(session)
            .await
            .expect("create saved session");
    }

    async fn next(events: &mut mpsc::UnboundedReceiver<FileEvent>) -> FileEvent {
        timeout(WAIT, events.recv())
            .await
            .expect("file event in time")
            .expect("file events open")
    }

    /// Events up to and including the transfer's `Finished`, ignoring progress.
    async fn until_finished(
        events: &mut mpsc::UnboundedReceiver<FileEvent>,
        transfer: TransferId,
    ) -> (Vec<FileEvent>, TransferOutcome) {
        let mut seen = Vec::new();
        loop {
            let event = next(events).await;
            if let FileEvent::Finished {
                transfer: finished,
                outcome,
            } = &event
                && *finished == transfer
            {
                return (seen, outcome.clone());
            }
            seen.push(event);
        }
    }

    fn request(
        direction: TransferDirection,
        local: &Path,
        remote: &str,
        conflict: ConflictPolicy,
    ) -> TransferRequest {
        TransferRequest {
            direction,
            local: local.to_path_buf(),
            remote: remote.to_owned(),
            conflict,
        }
    }

    fn put(root: &Path, remote: &str, bytes: &[u8]) {
        let path = root.join(remote.trim_start_matches('/'));
        fs::create_dir_all(path.parent().expect("parent")).expect("folders");
        fs::write(path, bytes).expect("write");
    }

    fn pattern(length: usize) -> Vec<u8> {
        (0..length)
            .map(|index| u8::try_from(index % 251).expect("below 251"))
            .collect()
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn a_browser_logs_in_lists_streams_and_cleans_up_its_edit_copies() {
        let root = TempDir::new();
        let local = TempDir::new();
        put(root.path(), "/data/notes.txt", b"remote notes");
        let server = TestServer::start_with_sftp(root.path().to_path_buf()).await;
        let h = harness();
        h.insert_profile("pw", CredentialKind::Password, None);
        create(&h, &server, "box", None, None).await;
        let (id, mut events) = open(&h, saved("box")).await;
        let files = service(&h);

        assert_eq!(files.start_directory(&id).await.unwrap(), HOME);
        let listed = files.list(&id, "/data").await.expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (
                listed[0].name.as_str(),
                listed[0].kind,
                listed[0].size_bytes
            ),
            ("notes.txt", FileKind::File, Some(12))
        );
        assert_eq!(
            files.stat(&id, "/data").await.unwrap().kind,
            FileKind::Directory
        );
        assert!(matches!(
            files.list(&id, "/missing").await,
            Err(BackendError::NotFound { .. })
        ));

        // Upload with progress, in the documented order.
        let body = pattern(200 * 1024 + 3);
        let source = local.path().join("upload.bin");
        fs::write(&source, &body).unwrap();
        let up = files
            .transfer(
                &id,
                request(
                    TransferDirection::Upload,
                    &source,
                    "/data/upload.bin",
                    ConflictPolicy::Ask,
                ),
            )
            .await
            .expect("queued");
        let (seen, outcome) = until_finished(&mut events, up).await;
        assert_eq!(outcome, TransferOutcome::Completed);
        assert!(matches!(
            &seen[0],
            FileEvent::Queued { transfer, direction: TransferDirection::Upload, name, .. }
                if *transfer == up && name == "upload.bin"
        ));
        assert!(matches!(
            seen[1],
            FileEvent::Started { transfer, total_bytes: Some(total) } if transfer == up && total == body.len() as u64
        ));
        let progress: Vec<u64> = seen
            .iter()
            .filter_map(|event| match event {
                FileEvent::Progress {
                    bytes_transferred, ..
                } => Some(*bytes_transferred),
                _ => None,
            })
            .collect();
        assert!(progress.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(progress.last().copied(), Some(body.len() as u64));
        assert_eq!(fs::read(root.path().join("data/upload.bin")).unwrap(), body);
        assert!(server.sftp_written.load(Ordering::SeqCst) >= body.len());

        // The edit copy of a remote file lives under the browser's own folder.
        let copy = files
            .edit_path(&id, "/data/notes.txt")
            .await
            .expect("edit path");
        assert!(copy.starts_with(h.edit.path().join(id.as_str())));
        assert!(copy.ends_with("data/notes.txt"));
        let down = files
            .transfer(
                &id,
                request(
                    TransferDirection::Download,
                    &copy,
                    "/data/notes.txt",
                    ConflictPolicy::Replace,
                ),
            )
            .await
            .unwrap();
        assert_eq!(
            until_finished(&mut events, down).await.1,
            TransferOutcome::Completed
        );
        assert_eq!(fs::read(&copy).unwrap(), b"remote notes");
        assert!(matches!(
            files.edit_path(&id, "/data/../etc/passwd").await,
            Err(BackendError::InvalidInput { .. })
        ));
        let device = files.edit_path(&id, "flash:/startup-config").await.unwrap();
        assert!(device.ends_with("flash_/startup-config"));

        // Folders, rename and recursive delete through the service.
        files.create_dir(&id, "/data/sub").await.expect("mkdir");
        files
            .rename(&id, "/data/upload.bin", "/data/sub/moved.bin")
            .await
            .expect("move");
        assert!(matches!(
            files
                .rename(&id, "/data/notes.txt", "/data/sub/moved.bin")
                .await,
            Err(BackendError::FileRefused { .. })
        ));
        assert_eq!(
            files.measure(&id, vec!["/data".into()]).await.unwrap(),
            TreeCount {
                files: 2,
                folders: 2
            }
        );
        files.remove(&id, "/data").await.expect("recursive delete");
        assert!(!root.path().join("data").exists());

        files.close(&id).await.expect("close");
        assert!(
            !h.edit.path().join(id.as_str()).exists(),
            "edit copies removed"
        );
        assert!(files.list(&id, "/").await.is_err());
    }

    #[tokio::test]
    async fn the_start_folder_is_the_session_s_then_the_flavour_s_then_home() {
        let root = TempDir::new();
        let server = TestServer::start_with_sftp(root.path().to_path_buf()).await;
        let h = harness();
        h.insert_profile("pw", CredentialKind::Password, None);
        create(&h, &server, "own", Some("/srv/configs"), Some("cisco-ios")).await;
        create(&h, &server, "ios", None, Some("cisco-ios")).await;
        create(&h, &server, "xr", None, Some("cisco-ios-xr")).await;
        create(&h, &server, "nxos", None, Some("cisco-nxos")).await;
        create(&h, &server, "junos", None, Some("juniper")).await;
        create(&h, &server, "linux", None, Some("linux")).await;
        let files = service(&h);
        for (session, expected) in [
            ("own", "/srv/configs"),
            ("ios", "flash:/"),
            ("xr", "harddisk:/"),
            ("nxos", "bootflash:/"),
            ("junos", "/var/"),
            ("linux", HOME),
        ] {
            let (id, _events) = open(&h, saved(session)).await;
            assert_eq!(
                files.start_directory(&id).await.unwrap(),
                expected,
                "{session}"
            );
            files.close(&id).await.unwrap();
        }
        // A typed target has no flavour: home.
        let (id, _events) = open(&h, ssh_target(server.addr, "pw")).await;
        assert_eq!(files.start_directory(&id).await.unwrap(), HOME);

        assert!(matches!(
            files
                .open(ConnectTarget::LocalShell {
                    backend: BackendIdentity::Local
                })
                .await,
            Err(ConnectError::InvalidTarget { .. })
        ));
    }

    #[tokio::test]
    async fn a_connected_tab_shares_its_login_and_its_loss_closes_the_browser() {
        let root = TempDir::new();
        put(root.path(), "/shared.txt", b"one login");
        let server = TestServer::start_with_sftp(root.path().to_path_buf()).await;
        let h = harness();
        h.insert_profile("pw", CredentialKind::Password, None);
        create(&h, &server, "core", None, None).await;

        let mut terminal = h
            .backend
            .terminals()
            .open(saved("core"), SIZE)
            .await
            .unwrap();
        next_host_key_prompt(&mut terminal)
            .await
            .respond
            .send(HostKeyAnswer::Trust)
            .await
            .unwrap();
        next_secret_prompt(&mut terminal)
            .await
            .respond
            .send(Secret::new(PASSWORD.to_owned()))
            .await
            .unwrap();
        completion(&mut terminal).await.expect("terminal connected");
        assert_eq!(server.logins(), 1);

        let SftpHandle {
            id,
            mut events,
            session_events,
            completion: opened,
        } = service(&h).open(saved("core")).await.unwrap();
        timeout(WAIT, opened)
            .await
            .unwrap()
            .unwrap()
            .expect("SFTP on the tab's connection");
        assert!(session_events.is_empty(), "no prompt: no second login");
        assert_eq!(server.logins(), 1, "one login");
        let names: Vec<_> = service(&h)
            .list(&id, "/")
            .await
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        assert!(names.contains(&"shared.txt".to_owned()));

        // The tab's connection goes away: the browser hears it.
        drop(terminal);
        loop {
            if let FileEvent::Closed(reason) = next(&mut events).await {
                assert_eq!(reason, SessionCloseReason::ConnectionLost);
                break;
            }
        }
        assert!(matches!(
            service(&h).list(&id, "/").await,
            Err(BackendError::Unavailable { .. })
        ));
        service(&h).close(&id).await.unwrap();

        // With no tab connected, the browser logs in on its own.
        let (id, _events) = open(&h, saved("core")).await;
        assert_eq!(server.logins(), 2);
        service(&h).close(&id).await.unwrap();
    }

    #[tokio::test]
    async fn conflicts_replace_skip_or_ask() {
        let root = TempDir::new();
        let local = TempDir::new();
        put(root.path(), "/up/a.txt", b"old remote");
        let source = local.path().join("a.txt");
        fs::write(&source, b"new local").unwrap();
        let server = TestServer::start_with_sftp(root.path().to_path_buf()).await;
        let h = harness();
        h.insert_profile("pw", CredentialKind::Password, None);
        create(&h, &server, "box", None, None).await;
        let (id, mut events) = open(&h, saved("box")).await;
        let files = service(&h);
        let remote = root.path().join("up/a.txt");
        let upload = |policy| request(TransferDirection::Upload, &source, "/up/a.txt", policy);

        let skip = files
            .transfer(&id, upload(ConflictPolicy::Skip))
            .await
            .unwrap();
        assert_eq!(
            until_finished(&mut events, skip).await.1,
            TransferOutcome::Skipped
        );
        assert_eq!(fs::read(&remote).unwrap(), b"old remote");

        for (answer, expected, content) in [
            (
                ConflictAnswer::Skip,
                TransferOutcome::Skipped,
                &b"old remote"[..],
            ),
            (
                ConflictAnswer::Replace,
                TransferOutcome::Completed,
                &b"new local"[..],
            ),
        ] {
            let ask = files
                .transfer(&id, upload(ConflictPolicy::Ask))
                .await
                .unwrap();
            let prompt = loop {
                if let FileEvent::Conflict(prompt) = next(&mut events).await {
                    break prompt;
                }
            };
            assert_eq!(
                (
                    prompt.transfer,
                    prompt.direction,
                    prompt.destination.as_str()
                ),
                (ask, TransferDirection::Upload, "/up/a.txt")
            );
            prompt.answer.send(answer).await.unwrap();
            assert_eq!(until_finished(&mut events, ask).await.1, expected);
            assert_eq!(fs::read(&remote).unwrap(), content);
        }

        // A download onto an existing local file asks too; dropping the prompt skips.
        let target = local.path().join("existing.txt");
        fs::write(&target, b"local copy").unwrap();
        let down = files
            .transfer(
                &id,
                request(
                    TransferDirection::Download,
                    &target,
                    "/up/a.txt",
                    ConflictPolicy::Ask,
                ),
            )
            .await
            .unwrap();
        let prompt = loop {
            if let FileEvent::Conflict(prompt) = next(&mut events).await {
                break prompt;
            }
        };
        assert_eq!(prompt.destination, target.display().to_string());
        drop(prompt);
        assert_eq!(
            until_finished(&mut events, down).await.1,
            TransferOutcome::Skipped
        );
        assert_eq!(fs::read(&target).unwrap(), b"local copy");
        let replace = files
            .transfer(
                &id,
                request(
                    TransferDirection::Download,
                    &target,
                    "/up/a.txt",
                    ConflictPolicy::Replace,
                ),
            )
            .await
            .unwrap();
        assert_eq!(
            until_finished(&mut events, replace).await.1,
            TransferOutcome::Completed
        );
        assert_eq!(fs::read(&target).unwrap(), b"new local");
    }

    #[tokio::test]
    async fn transfers_queue_one_at_a_time_and_cancel_removes_the_partial_file() {
        let root = TempDir::new();
        let local = TempDir::new();
        put(root.path(), "/big.bin", &pattern(32 * 1024 * 1024));
        let tree = local.path().join("tree");
        put(&tree, "/one.txt", b"1");
        put(&tree, "/nested/two.txt", b"22");
        let server = TestServer::start_with_sftp(root.path().to_path_buf()).await;
        let h = harness();
        h.insert_profile("pw", CredentialKind::Password, None);
        create(&h, &server, "box", None, None).await;
        let (id, mut events) = open(&h, saved("box")).await;
        let files = service(&h);
        let partial: PathBuf = local.path().join("big.bin");

        let big = files
            .transfer(
                &id,
                request(
                    TransferDirection::Download,
                    &partial,
                    "/big.bin",
                    ConflictPolicy::Ask,
                ),
            )
            .await
            .unwrap();
        let folder = files
            .transfer(
                &id,
                request(
                    TransferDirection::Upload,
                    &tree,
                    "/tree",
                    ConflictPolicy::Ask,
                ),
            )
            .await
            .unwrap();
        let dropped = files
            .transfer(
                &id,
                request(
                    TransferDirection::Upload,
                    &tree,
                    "/never",
                    ConflictPolicy::Ask,
                ),
            )
            .await
            .unwrap();
        // Cancel the third while it waits, and the first once bytes flow.
        files.cancel(&id, dropped).await.unwrap();
        let mut order = Vec::new();
        let mut finished = Vec::new();
        while finished.len() < 3 {
            match next(&mut events).await {
                FileEvent::Started { transfer, .. } => order.push(("started", transfer)),
                FileEvent::Progress { transfer, .. } if transfer == big => {
                    files.cancel(&id, big).await.unwrap();
                }
                FileEvent::Finished { transfer, outcome } => {
                    order.push(("finished", transfer));
                    finished.push((transfer, outcome));
                }
                _ => {}
            }
        }
        assert_eq!(
            order,
            [
                ("started", big),
                ("finished", big),
                ("started", folder),
                ("finished", folder),
                ("finished", dropped),
            ],
            "one transfer at a time, in order"
        );
        assert_eq!(finished[0].1, TransferOutcome::Cancelled);
        assert!(!partial.exists(), "the partial download is removed");
        assert_eq!(finished[1].1, TransferOutcome::Completed);
        assert_eq!(fs::read(root.path().join("tree/one.txt")).unwrap(), b"1");
        assert_eq!(
            fs::read(root.path().join("tree/nested/two.txt")).unwrap(),
            b"22"
        );
        assert_eq!(finished[2].1, TransferOutcome::Cancelled);
        assert!(!root.path().join("never").exists());
        // Cancelling what already finished does nothing.
        files.cancel(&id, big).await.unwrap();
    }
}

mod broadcast_command {
    use super::*;

    /// A saved SSH session on `server`, logging in with the profile `pw`.
    async fn add_session(h: &Harness, id: &str, server: &TestServer) {
        let saved = saved_session(id, SessionProtocol::Ssh, Some(&server.addr), Some("pw"));
        h.backend
            .sessions()
            .create_session(saved)
            .await
            .expect("create saved session");
    }

    /// Open the saved session `id` once and trust its host key, the way a user
    /// would the first time; how the login ends does not matter.
    async fn trust_host_of(h: &Harness, id: &str) {
        let mut handle = h
            .backend
            .terminals()
            .open(
                ConnectTarget::Saved {
                    backend: BackendIdentity::Local,
                    id: id.into(),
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
        let _ = completion(&mut handle).await;
    }

    /// A harness with the stored password and the profile that names it.
    async fn harness_with_login() -> Harness {
        let h = harness();
        h.store_password("rec-1", PASSWORD).await;
        h.insert_profile("pw", CredentialKind::Password, Some("rec-1"));
        h
    }

    /// Run `command` on `sessions` and collect every event until the stream ends.
    async fn broadcast(
        h: &Harness,
        sessions: &[&str],
        command: &str,
        limit: Duration,
    ) -> Vec<BulkEvent> {
        let mut events = h
            .backend
            .bulk_exec()
            .expect("the local backend serves broadcast")
            .run(BulkRequest {
                sessions: sessions.iter().map(|id| (*id).to_owned()).collect(),
                command: command.to_owned(),
                timeout: limit,
            })
            .await
            .expect("run");
        let mut all = Vec::new();
        while let Some(event) = timeout(WAIT, events.recv()).await.expect("event in time") {
            all.push(event);
        }
        all
    }

    fn outcome_of(events: &[BulkEvent], id: &str) -> BulkOutcome {
        events
            .iter()
            .find_map(|event| match event {
                BulkEvent::Finished(result) if result.session_id == id => {
                    Some(result.outcome.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{id} finished"))
    }

    #[tokio::test]
    async fn each_target_ends_on_its_own_and_unfit_targets_are_left_out() {
        let ok = TestServer::start().await;
        let refusing = TestServer::start_with_options("not the password".to_owned(), true).await;
        let hanging = TestServer::start_hanging_exec().await;
        let h = harness_with_login().await;
        add_session(&h, "s-ok", &ok).await;
        add_session(&h, "s-bad", &refusing).await;
        add_session(&h, "s-hang", &hanging).await;
        for id in ["s-ok", "s-bad", "s-hang"] {
            trust_host_of(&h, id).await;
        }
        for (id, protocol) in [
            ("s-telnet", SessionProtocol::Telnet),
            ("s-serial", SessionProtocol::Serial),
        ] {
            h.backend
                .sessions()
                .create_session(saved_session(id, protocol, Some(&ok.addr), None))
                .await
                .expect("create");
        }

        let events = broadcast(
            &h,
            &["s-ok", "s-bad", "s-hang", "s-telnet", "s-serial"],
            "show version",
            Duration::from_secs(2),
        )
        .await;

        let BulkOutcome::Success = outcome_of(&events, "s-ok") else {
            panic!("the reachable device answers");
        };
        let result = events
            .iter()
            .find_map(|event| match event {
                BulkEvent::Finished(result) if result.session_id == "s-ok" => Some(result),
                _ => None,
            })
            .expect("result");
        assert_eq!(result.output, "ran: show version\n");
        assert_eq!(result.name, "Session s-ok");
        assert!(!result.truncated);
        assert_eq!(outcome_of(&events, "s-bad"), BulkOutcome::AuthFailed);
        assert_eq!(outcome_of(&events, "s-hang"), BulkOutcome::Timeout);
        let excluded = events
            .iter()
            .filter_map(|event| match event {
                BulkEvent::Excluded {
                    session_id, reason, ..
                } => Some((session_id.as_str(), reason.as_str())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(excluded.len(), 2, "{excluded:?}");
        assert!(excluded.iter().any(|(id, _)| *id == "s-telnet"));
        assert!(excluded.iter().any(|(id, _)| *id == "s-serial"));
        assert_eq!(events.len(), 5, "one event per target");
        assert_eq!(ok.logins(), 2, "one login for the broadcast, one to trust");
    }

    #[tokio::test]
    async fn an_untrusted_host_key_is_an_error_and_is_never_trusted() {
        let server = TestServer::start().await;
        let h = harness_with_login().await;
        add_session(&h, "s-new", &server).await;

        let events = broadcast(&h, &["s-new"], "show version", Duration::from_secs(5)).await;

        let BulkOutcome::Error(text) = outcome_of(&events, "s-new") else {
            panic!("an unknown host key ends the target");
        };
        assert!(text.contains("host key"), "{text}");
        assert!(!text.contains(PASSWORD));
        assert_eq!(server.logins(), 0, "no login happened");
        assert_eq!(
            h.backend.host_keys().list().await.expect("list"),
            Vec::new()
        );
    }

    #[tokio::test]
    async fn at_most_ten_targets_run_at_once() {
        let server = TestServer::start().await;
        let h = harness_with_login().await;
        let ids = (0..15)
            .map(|index| format!("s-{index}"))
            .collect::<Vec<_>>();
        for id in &ids {
            add_session(&h, id, &server).await;
        }
        trust_host_of(&h, "s-0").await;

        let refs = ids.iter().map(String::as_str).collect::<Vec<_>>();
        let events = broadcast(&h, &refs, "slow command", Duration::from_secs(20)).await;

        assert_eq!(events.len(), 15);
        for id in &ids {
            assert_eq!(outcome_of(&events, id), BulkOutcome::Success, "{id}");
        }
        let peak = server.exec_peak();
        assert!((2..=10).contains(&peak), "peak was {peak}");
    }

    #[tokio::test]
    async fn enforce_mode_holds_a_shutdown_on_cisco_targets_before_sending() {
        let server = TestServer::start().await;
        let h = harness_with_login().await;
        {
            let store = h.store.lock().expect("store");
            for (key, value) in [("guard.enabled", "true"), ("guard.mode", "enforce")] {
                store
                    .settings()
                    .create(&NewSetting {
                        key: key.to_owned(),
                        value: value.to_owned(),
                        updated_at: 1,
                    })
                    .expect("create");
            }
        }
        add_session(&h, "s-plain", &server).await;
        let mut cisco = saved_session(
            "s-cisco",
            SessionProtocol::Ssh,
            Some(&server.addr),
            Some("pw"),
        );
        cisco.cli_flavour = Some("cisco-ios".to_owned());
        h.backend
            .sessions()
            .create_session(cisco)
            .await
            .expect("create");
        trust_host_of(&h, "s-plain").await;

        let events = broadcast(
            &h,
            &["s-plain", "s-cisco"],
            "conf t\ninterface gi1/0/24\nshutdown",
            Duration::from_secs(5),
        )
        .await;

        assert!(events.iter().any(
            |event| matches!(event, BulkEvent::Held { session_id, .. } if session_id == "s-cisco")
        ));
        assert_eq!(outcome_of(&events, "s-plain"), BulkOutcome::Success);
        assert_eq!(server.logins(), 2, "the held target was never logged in to");
    }
}
