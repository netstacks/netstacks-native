//! The canary test (`docs/03` §3, §8): unique markers go into SSH passwords (a
//! session, a jump hop, a tunnel, an SFTP browser), a key passphrase, the vault
//! master password and device output; sessions run through `LocalBackend`
//! against in-process `russh` servers; then the log files, the `clips` rows,
//! the vault rows, the recordings (`.cast`, M2-T8), the session logs (M2-T11)
//! and every byte of the SQLite files, plus (M3-T3) the assistant: an API key, a
//! custom header value, an SNMP community in terminal text, a password the user
//! typed and a password a device echoed go through full requests to fake
//! providers, and the requests they received, the stored conversations and the
//! error text are scanned too
//! (database, `-wal`, `-shm`) are scanned. A marker may appear nowhere, except
//! that the vault's ciphertext hides it.
//!
//! This is a plain tokio test over real sockets: no GPUI, no paused clock.

#[path = "../../nsn-ssh/tests/fixture/sftp_server.rs"]
mod sftp_server;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nsn_backend::{
    Backend, ClipCopy, ClipOrigin, HostKeyAnswer, SecretPromptKind, SessionEvent, SessionPrompt,
    TermInput, TerminalHandle, WakeHub,
};
use nsn_backend_local::LocalBackend;
use nsn_core::{
    BackendError, BackendIdentity, ConnectError, ConnectTarget, CredentialKind, CredentialRef,
    LogRequest, Secret, SessionLogFormat, TermSize, UserFacing,
};
use nsn_store::{DataDir, NewCredentialProfile, Store};
use nsn_term::{FairMutex, TerminalModel};
use nsn_vault::{KdfParams, Keychain, KeychainError, RecordKind, SharedStore, Vault};
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId, ChannelOpenFailure, MethodKind, MethodSet, Pty};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(20);
const SIZE: TermSize = TermSize {
    columns: 100,
    rows: 30,
};
const USER: &str = "canary";

/// A fresh marker. Each carries the process id and a counter, so no two are
/// equal and none is a substring of another.
fn marker(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        "CANARY{label}{:x}n{nanos:x}c{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The markers, by what they stand for.
struct Markers {
    /// The SSH password, stored in the vault and typed at a prompt.
    password: String,
    /// A wrong SSH password, typed at a prompt and rejected.
    wrong_password: String,
    /// The passphrase of the SSH key.
    passphrase: String,
    /// The vault master password.
    master: String,
    /// A secret the device prints inside a credential form.
    device: String,
    /// Password used for an intermediate SSH jump hop (`docs/11` M2-T5).
    jump_password: String,
    /// Password used for a standalone SSH tunnel profile (`docs/11` M2-T9).
    tunnel_password: String,
    /// Password used for a standalone SFTP browser (`docs/11` M2-T10).
    sftp_password: String,
    /// Telnet auto-login password, sent at the device's prompt (`docs/11` M2-T6).
    telnet_password: String,
    /// The command of a secret mapped key, kept in the vault (`docs/11` M2-T13).
    mapped_key_command: String,
    /// An AI provider's API key, kept in the vault and sent as a header (`docs/12` M3-T3).
    api_key: String,
    /// The value of a custom provider header, kept in the vault.
    provider_header: String,
    /// An SNMP community the user's terminal text carries into an assistant request.
    community: String,
    /// A password the user types into an assistant message.
    assistant_typed: String,
}

impl Markers {
    fn new() -> Self {
        Self {
            password: marker("PW"),
            wrong_password: marker("WRONG"),
            passphrase: marker("PASSPHRASE"),
            master: marker("MASTER"),
            device: marker("DEVICE"),
            jump_password: marker("JUMPPW"),
            tunnel_password: marker("TUNNELPW"),
            sftp_password: marker("SFTPPW"),
            telnet_password: marker("TELNETPW"),
            mapped_key_command: marker("MAPPEDKEY"),
            api_key: marker("APIKEY"),
            provider_header: marker("PROVHEADER"),
            community: marker("COMMUNITY"),
            assistant_typed: marker("ASSISTANTTYPED"),
        }
    }

    fn all(&self) -> [(&'static str, &str); 14] {
        [
            ("ssh password", &self.password),
            ("wrong ssh password", &self.wrong_password),
            ("key passphrase", &self.passphrase),
            ("vault master password", &self.master),
            ("device output", &self.device),
            ("jump hop password", &self.jump_password),
            ("tunnel profile password", &self.tunnel_password),
            ("sftp browser password", &self.sftp_password),
            ("telnet auto-login password", &self.telnet_password),
            ("mapped key command", &self.mapped_key_command),
            ("ai api key", &self.api_key),
            ("ai provider header", &self.provider_header),
            ("snmp community in terminal text", &self.community),
            ("assistant typed password", &self.assistant_typed),
        ]
    }
}

/// A directory that is removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(marker("canary-dir").to_lowercase());
        std::fs::create_dir_all(&path).expect("temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

/// An SSH server that takes one password or one public key, and whose shell
/// prints a configuration line with a credential in it, then echoes input.
/// With an SFTP root it also serves the `sftp` subsystem over that folder.
struct Server {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone)]
struct Accepts {
    password: String,
    key: PublicKey,
    greeting: Vec<u8>,
    sftp_root: Option<PathBuf>,
}

impl Server {
    async fn start(accepts: Accepts) -> Self {
        let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("host key");
        let config = Arc::new(server::Config {
            methods: MethodSet::from([MethodKind::Password, MethodKind::PublicKey].as_slice()),
            keys: vec![host],
            auth_rejection_time: Duration::from_millis(1),
            auth_rejection_time_initial: Some(Duration::ZERO),
            inactivity_timeout: None,
            ..server::Config::default()
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let handler = Handler {
                    accepts: accepts.clone(),
                    shell_channels: HashSet::new(),
                    unclaimed: HashMap::new(),
                    echo_off: false,
                };
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(running) = server::run_stream(config, socket, handler).await {
                        let _ = running.await;
                    }
                });
            }
        });
        Self { addr, task }
    }
}

struct Handler {
    accepts: Accepts,
    shell_channels: HashSet<ChannelId>,
    /// Session channels held until their first request: an `sftp` subsystem
    /// takes its channel as a stream; a shell lets it go.
    unclaimed: HashMap<ChannelId, Channel<Msg>>,
    /// After `enable`, the next line is a password: it is not echoed, as a
    /// device's echo-off prompt does not.
    echo_off: bool,
}

// The `russh` trait fixes these signatures as `async`; the handler never awaits.
#[allow(clippy::unused_async_trait_impl)]
impl server::Handler for Handler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == USER && password == self.accepts.password {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(if user == USER && *key.public_key == self.accepts.key {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.shell_channels.insert(channel.id());
        self.unclaimed.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.shell_channels.remove(&channel);
        let claimed = self.unclaimed.remove(&channel);
        match (name, claimed, &self.accepts.sftp_root) {
            ("sftp", Some(claimed), Some(root)) => {
                session.channel_success(channel)?;
                let server =
                    sftp_server::SftpServer::new(root.clone(), Arc::new(AtomicUsize::new(0)));
                russh_sftp::server::run(claimed.into_stream(), server).await;
                Ok(())
            }
            _ => session.channel_failure(channel),
        }
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Ok(port) = u16::try_from(port_to_connect) else {
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        let Ok(mut upstream) = TcpStream::connect((host_to_connect, port)).await else {
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
        });
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.unclaimed.remove(&channel);
        session.channel_success(channel)
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.unclaimed.remove(&channel);
        session.channel_success(channel)?;
        session.data(channel, self.accepts.greeting.clone())
    }

    /// Broadcast Command: print the command and the device's greeting, exit 0.
    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.shell_channels.remove(&channel);
        self.unclaimed.remove(&channel);
        session.channel_success(channel)?;
        session.data(channel, data.to_vec())?;
        session.data(channel, self.accepts.greeting.clone())?;
        session.exit_status_request(channel, 0)?;
        session.eof(channel)?;
        session.close(channel)
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.shell_channels.contains(&channel) {
            return Ok(());
        }
        if data == b"exit\n" {
            return session.close(channel);
        }
        // `show version` prints the device's secret configuration line again,
        // so a recording started after the shell greeting still sees the marker.
        if data == b"show version\n" {
            session.data(channel, data.to_vec())?;
            return session.data(channel, self.accepts.greeting.clone());
        }
        // `enable` asks for a password and does not echo the answer.
        if self.echo_off {
            self.echo_off = false;
            return session.data(channel, b"\r\nlab-rtr(enabled)#".to_vec());
        }
        if data == b"enable\n" {
            self.echo_off = true;
            return session.data(channel, b"enable\r\nPassword: ".to_vec());
        }
        session.data(channel, data.to_vec())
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

fn ssh_target(addr: SocketAddr, credential: &str) -> ConnectTarget {
    ConnectTarget::Ssh {
        backend: BackendIdentity::Local,
        host: addr.ip().to_string(),
        port: addr.port(),
        user: None,
        credential: Some(CredentialRef::from(credential)),
    }
}

/// Open a session and answer its prompts: trust the host key, and answer a
/// secret prompt with `answer` when one comes. Returns the handle when the
/// connection completed, or the typed error.
async fn open_session(
    backend: &LocalBackend,
    addr: SocketAddr,
    credential: &str,
    answer: Option<(SecretPromptKind, &str)>,
) -> Result<TerminalHandle, ConnectError> {
    let mut handle = backend
        .terminals()
        .open(ssh_target(addr, credential), SIZE)
        .await
        .expect("open returns before authentication");
    let deadline = tokio::time::Instant::now() + WAIT;
    let outcome = loop {
        tokio::select! {
            done = &mut handle.completion => break done.expect("completion sent"),
            event = handle.events.recv() => {
                if let Ok(SessionEvent::Prompt(prompt)) = event {
                    match prompt {
                        SessionPrompt::HostKey(prompt) => {
                            prompt.respond.send(HostKeyAnswer::Trust).await.expect("answer");
                        }
                        SessionPrompt::Secret(prompt) => {
                            let (kind, secret) = answer.expect("a secret prompt was expected");
                            assert_eq!(prompt.kind, kind);
                            prompt
                                .respond
                                .send(Secret::new(secret.to_owned()))
                                .await
                                .expect("answer");
                        }
                    }
                }
            }
            () = tokio::time::sleep_until(deadline) => panic!("the session did not complete"),
        }
    };
    outcome.map(|()| handle)
}

/// Every file under `root`, recursively.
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

const DIGITS: &[u8; 16] = b"0123456789abcdef";

/// The ways a marker could be written down: its bytes, as UTF-16, and as hex.
fn encodings(marker: &str) -> Vec<(&'static str, Vec<u8>)> {
    let utf16 = marker
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<u8>>();
    let hex = marker
        .bytes()
        .flat_map(|byte| {
            [
                char::from(DIGITS[usize::from(byte >> 4)]),
                char::from(DIGITS[usize::from(byte & 15)]),
            ]
        })
        .collect::<String>();
    vec![
        ("utf-8", marker.as_bytes().to_vec()),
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

/// Every place a marker was found, as `(marker label, encoding, where)`.
fn leaks(markers: &Markers, name: &str, bytes: &[u8]) -> Vec<String> {
    markers
        .all()
        .iter()
        .flat_map(|(label, value)| {
            encodings(value)
                .into_iter()
                .filter(|(_, needle)| contains(bytes, needle))
                .map(move |(encoding, _)| format!("{label} ({encoding}) in {name}"))
        })
        .collect()
}

#[test]
fn the_scanner_finds_a_marker_in_every_encoding() {
    let markers = Markers::new();
    for (_, encoded) in encodings(&markers.password) {
        let mut bytes = vec![0_u8; 17];
        bytes.extend(&encoded);
        bytes.extend([1, 2, 3]);
        assert_eq!(leaks(&markers, "page", &bytes).len(), 1);
    }
    assert_eq!(leaks(&markers, "page", b"nothing to see").len(), 0);
    assert_eq!(leaks(&markers, "page", &[]).len(), 0);
    let all = markers.all();
    for (index, (_, one)) in all.iter().enumerate() {
        for (other_index, (_, other)) in all.iter().enumerate() {
            assert!(
                index == other_index || !other.contains(one),
                "markers overlap"
            );
        }
    }
}

/// Everything the canary run builds: the server, the vault, the backend and the logs.
struct Rig {
    markers: Markers,
    data: DataDir,
    store: SharedStore,
    vault: Vault,
    backend: LocalBackend,
    server: Server,
    _jump_server: Server,
    tunnel_server: Server,
    sftp_server: Server,
    log: Option<nsn_log::LogGuard>,
    /// Held so the directory outlives the run.
    _directory: TempDir,
    /// The folder the SFTP server serves as its `/`.
    _sftp_root: sftp_server::TempDir,
    /// What the assistant step saw: the requests a fake provider received, what
    /// came back to the caller, and the errors, by name.
    captured: Mutex<Vec<(String, Vec<u8>)>>,
}

impl Rig {
    #[allow(clippy::too_many_lines)]
    async fn new() -> Self {
        let markers = Markers::new();
        let directory = TempDir::new();
        let data = DataDir::new(&directory.0);

        // The real logging mechanism, writing to the real logs directory.
        let log = nsn_log::init(&data.logs_dir()).expect("logging starts");

        // A key whose passphrase is a marker, kept in the vault.
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("key");
        let encrypted = key
            .encrypt(&mut rand::rng(), markers.passphrase.as_str())
            .expect("encrypt the key");
        let encrypted_pem = encrypted
            .to_openssh(LineEnding::LF)
            .expect("encode the key")
            .as_bytes()
            .to_vec();
        let jump_server = Server::start(Accepts {
            password: markers.jump_password.clone(),
            key: key.public_key().clone(),
            greeting: Vec::new(),
            sftp_root: None,
        })
        .await;
        let tunnel_server = Server::start(Accepts {
            password: markers.tunnel_password.clone(),
            key: key.public_key().clone(),
            greeting: Vec::new(),
            sftp_root: None,
        })
        .await;
        let server = Server::start(Accepts {
            password: markers.password.clone(),
            key: key.public_key().clone(),
            // A device printing its configuration: the secret is in a credential form.
            greeting: format!(
                "snmp-server community {} RO\r\nlab-rtr#\r\n",
                markers.device
            )
            .into_bytes(),
            sftp_root: None,
        })
        .await;
        // A file server whose password is a marker: the SFTP browser logs in with it.
        let sftp_root = sftp_server::TempDir::new();
        let home = sftp_root
            .path()
            .join(sftp_server::HOME.trim_start_matches('/'));
        std::fs::create_dir_all(&home).expect("sftp home");
        std::fs::write(home.join("startup-config"), b"hostname lab-rtr\n").expect("sftp file");
        let sftp_server = Server::start(Accepts {
            password: markers.sftp_password.clone(),
            key: key.public_key().clone(),
            greeting: Vec::new(),
            sftp_root: Some(sftp_root.path().to_path_buf()),
        })
        .await;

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
            .create(&Secret::new(markers.master.clone()))
            .await
            .expect("create the vault");
        vault
            .put(
                RecordKind::CredentialProfile,
                "rec-password",
                &Secret::new(markers.password.clone().into_bytes()),
            )
            .await
            .expect("store the password");
        vault
            .put(
                RecordKind::CredentialProfile,
                "rec-jump-password",
                &Secret::new(markers.jump_password.clone().into_bytes()),
            )
            .await
            .expect("store the jump password");
        vault
            .put(
                RecordKind::CredentialProfile,
                "rec-tunnel-password",
                &Secret::new(markers.tunnel_password.clone().into_bytes()),
            )
            .await
            .expect("store the tunnel password");
        vault
            .put(
                RecordKind::CredentialProfile,
                "rec-sftp-password",
                &Secret::new(markers.sftp_password.clone().into_bytes()),
            )
            .await
            .expect("store the sftp password");
        vault
            .put(
                RecordKind::CredentialProfile,
                "rec-telnet-password",
                &Secret::new(markers.telnet_password.clone().into_bytes()),
            )
            .await
            .expect("store the telnet password");
        vault
            .put(RecordKind::SshKey, "rec-key", &Secret::new(encrypted_pem))
            .await
            .expect("store the key");
        for (id, kind, record) in [
            (
                "stored-password",
                CredentialKind::Password,
                Some("rec-password"),
            ),
            (
                "jump-password",
                CredentialKind::Password,
                Some("rec-jump-password"),
            ),
            (
                "tunnel-password",
                CredentialKind::Password,
                Some("rec-tunnel-password"),
            ),
            (
                "sftp-password",
                CredentialKind::Password,
                Some("rec-sftp-password"),
            ),
            (
                "telnet-password",
                CredentialKind::Password,
                Some("rec-telnet-password"),
            ),
            ("typed-password", CredentialKind::Password, None),
            ("vault-key", CredentialKind::Key, Some("rec-key")),
        ] {
            store
                .lock()
                .expect("store")
                .credential_profiles()
                .create(&NewCredentialProfile {
                    id: id.to_owned(),
                    name: id.to_owned(),
                    kind,
                    username: Some(USER.to_owned()),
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
                .expect("credential profile");
        }
        let backend = LocalBackend::new(
            &store,
            vault.clone(),
            Arc::new(WakeHub::new()),
            data.sftp_edit_dir(),
        );
        backend
            .sessions()
            .create_jump_host(nsn_core::NewJumpHost {
                id: "canary-jump".into(),
                name: "Canary Bastion".into(),
                host: jump_server.addr.ip().to_string(),
                port: i64::from(jump_server.addr.port()),
                credential_profile_id: Some("jump-password".into()),
                parent_jump_host_id: None,
                position: 0,
                created_at: 1,
                updated_at: 1,
            })
            .await
            .expect("create jump host");
        backend
            .sessions()
            .create_session(nsn_core::NewSavedSession {
                id: "via-jump".into(),
                name: "Via Canary Bastion".into(),
                folder_id: None,
                position: 0,
                protocol: nsn_core::SessionProtocol::Ssh,
                host: Some(server.addr.ip().to_string()),
                port: Some(i64::from(server.addr.port())),
                credential_profile_id: Some("stored-password".into()),
                credential_override_id: None,
                jump_host_id: Some("canary-jump".into()),
                jump_session_id: None,
                jump_direct: false,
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
                created_at: 1,
                updated_at: 1,
            })
            .await
            .expect("create jumped session");
        Self {
            markers,
            data,
            store,
            vault,
            backend,
            server,
            _jump_server: jump_server,
            tunnel_server,
            sftp_server,
            log: Some(log),
            _directory: directory,
            _sftp_root: sftp_root,
            captured: Mutex::new(Vec::new()),
        }
    }

    /// Open a standalone SFTP browser with the marker password from the vault,
    /// list the home folder and close. Every file event the browser emits is checked
    /// for the marker, as the logs and the files are later.
    async fn browse_files(&self) {
        let files = self.backend.files().expect("files service");
        let mut handle = files
            .open(ssh_target(self.sftp_server.addr, "sftp-password"))
            .await
            .expect("open returns before authentication");
        let mut emitted = Vec::new();
        let mut completion = handle.completion;
        timeout(WAIT, async {
            loop {
                tokio::select! {
                    outcome = &mut completion => {
                        outcome.expect("completion").expect("the browser connected");
                        break;
                    }
                    event = handle.session_events.recv() => match event {
                        Ok(SessionEvent::Prompt(SessionPrompt::HostKey(prompt))) => {
                            prompt.respond.send(HostKeyAnswer::Trust).await.expect("trust");
                        }
                        Ok(SessionEvent::Prompt(SessionPrompt::Secret(_))) => {
                            panic!("the stored password needs no prompt");
                        }
                        _ => {}
                    },
                }
            }
        })
        .await
        .expect("the browser connects");
        assert_eq!(
            files.start_directory(&handle.id).await.expect("start"),
            sftp_server::HOME
        );
        let listed = files
            .list(&handle.id, sftp_server::HOME)
            .await
            .expect("list");
        assert!(listed.iter().any(|entry| entry.name == "startup-config"));
        files.close(&handle.id).await.expect("close");
        while let Ok(event) = handle.events.try_recv() {
            emitted.push(format!("{event:?}"));
        }
        for (index, text) in emitted.iter().enumerate() {
            let leaked = leaks(
                &self.markers,
                &format!("browser event {index}"),
                text.as_bytes(),
            );
            assert!(leaked.is_empty(), "markers leaked: {leaked:#?}");
        }
    }

    /// A wrong password typed at the prompt is rejected, and nothing leaks from the failure.
    async fn fail_a_login(&self) {
        let error = open_session(
            &self.backend,
            self.server.addr,
            "typed-password",
            Some((SecretPromptKind::Password, &self.markers.wrong_password)),
        )
        .await
        .err()
        .expect("the wrong password is rejected");
        assert_eq!(error.code(), "ssh.auth.rejected");
    }

    /// Log in three ways and copy the device's secret line from each session.
    #[allow(clippy::too_many_lines)]
    async fn run_sessions(&self) {
        let markers = &self.markers;
        let mut sessions = Vec::new();
        for (credential, answer) in [
            // The password stored in the vault, resolved inside the session task.
            ("stored-password", None),
            // The same password typed at the prompt.
            (
                "typed-password",
                Some((SecretPromptKind::Password, markers.password.as_str())),
            ),
            // The key, whose passphrase is typed at the prompt.
            (
                "vault-key",
                Some((SecretPromptKind::Passphrase, markers.passphrase.as_str())),
            ),
        ] {
            let handle = open_session(&self.backend, self.server.addr, credential, answer)
                .await
                .unwrap_or_else(|error| {
                    panic!("{credential}: {} {}", error.code(), error.detail())
                });
            sessions.push((credential, handle));
        }

        // Also open the saved session that connects through the canary jump host.
        {
            let mut handle = self
                .backend
                .terminals()
                .open(
                    ConnectTarget::Saved {
                        backend: BackendIdentity::Local,
                        id: "via-jump".into(),
                    },
                    SIZE,
                )
                .await
                .expect("open jumped session");
            let mut completion = handle.completion;
            loop {
                tokio::select! {
                    outcome = &mut completion => {
                        outcome.expect("completion").expect("jumped session connected");
                        break;
                    }
                    event = handle.events.recv() => {
                        if let Ok(SessionEvent::Prompt(SessionPrompt::HostKey(prompt))) = event {
                            let _ = prompt.respond.send(HostKeyAnswer::Trust).await;
                        }
                    }
                }
            }
            handle.completion = tokio::sync::oneshot::channel().1;
            sessions.push(("via-jump", handle));
        }

        // Also open a standalone tunnel using the tunnel-password marker profile.
        {
            let tunnels = self.backend.tunnels().expect("tunnels service");
            let local_port = TcpListener::bind("127.0.0.1:0")
                .await
                .expect("free port")
                .local_addr()
                .expect("addr")
                .port();
            tunnels
                .save(nsn_core::Tunnel {
                    id: "canary-tunnel".into(),
                    name: "Canary Tunnel".into(),
                    session_id: None,
                    host: Some(self.tunnel_server.addr.ip().to_string()),
                    port: Some(i64::from(self.tunnel_server.addr.port())),
                    credential_profile_id: Some("tunnel-password".into()),
                    jump_host_id: None,
                    jump_session_id: None,
                    direction: nsn_core::TunnelDirection::Dynamic,
                    listen_host: "127.0.0.1".into(),
                    listen_port: i64::from(local_port),
                    target_host: None,
                    target_port: None,
                    enabled: true,
                    auto_start: false,
                    auto_reconnect: false,
                    max_retries: 0,
                    created_at: 1,
                    updated_at: 1,
                })
                .await
                .expect("save canary tunnel");
            let mut events = tunnels.events();
            tunnels.start("canary-tunnel").await.expect("start tunnel");
            timeout(WAIT, async {
                loop {
                    if let Ok(nsn_backend::TunnelEvent::Prompt(SessionPrompt::HostKey(prompt))) =
                        events.recv().await
                    {
                        let _ = prompt.respond.send(HostKeyAnswer::Trust).await;
                        break;
                    }
                }
                loop {
                    if tunnels.list().await.expect("list").iter().any(|s| {
                        s.tunnel.id == "canary-tunnel"
                            && s.status == nsn_backend::TunnelStatus::Connected
                    }) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("canary tunnel connects");
            tunnels.stop("canary-tunnel").await.expect("stop tunnel");
        }
        // A Telnet session that logs in at the device's prompts with a vault
        // password, resolved inside the task (`docs/11` M2-T6).
        {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .expect("telnet listener");
            let telnet_addr = listener.local_addr().expect("telnet addr");
            let device = markers.device.clone();
            let _telnet_server = tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut buf = [0_u8; 4096];
                let _ = socket.read(&mut buf).await; // the start negotiation
                socket.write_all(b"login: ").await.expect("write");
                let _ = socket.read(&mut buf).await; // the user name
                socket.write_all(b"password: ").await.expect("write");
                let _ = socket.read(&mut buf).await; // the password
                socket
                    .write_all(format!("\r\nsnmp-server community {device} RO\r\n").as_bytes())
                    .await
                    .expect("write");
                // Echo typed commands as a device does (not the login, and
                // never a Telnet command, which starts with IAC 0xFF), and
                // close the line when the client says exit.
                loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 || buf[..n].windows(4).any(|window| window == b"exit") {
                        break;
                    }
                    if !buf[..n].contains(&0xFF) {
                        let _ = socket.write_all(&buf[..n]).await;
                    }
                }
            });
            let mut handle = self
                .backend
                .terminals()
                .open(
                    ConnectTarget::Telnet {
                        backend: BackendIdentity::Local,
                        host: telnet_addr.ip().to_string(),
                        port: telnet_addr.port(),
                        credential: Some(nsn_core::CredentialRef::from("telnet-password")),
                        auto_login: true,
                    },
                    SIZE,
                )
                .await
                .expect("open telnet");
            let mut completion = handle.completion;
            loop {
                tokio::select! {
                    outcome = &mut completion => {
                        outcome.expect("completion").expect("telnet connected");
                        break;
                    }
                    event = handle.events.recv() => {
                        if let Ok(SessionEvent::Prompt(_)) = event {
                            panic!("telnet has no prompts to answer");
                        }
                    }
                }
            }
            handle.completion = tokio::sync::oneshot::channel().1;
            sessions.push(("telnet", handle));
        }

        let clips = self
            .backend
            .clips()
            .expect("the local backend keeps a history");
        for (credential, handle) in &mut sessions {
            // The device's output reaches the terminal, secret included, as the user sees it.
            let shown = wait_for_text(&handle.model, "snmp-server community").await;
            assert!(shown.contains(&markers.device), "{credential}: on screen");
            handle
                .input
                .send(TermInput::Bytes(b"show version\n".to_vec()))
                .await
                .expect("input");
            wait_for_text(&handle.model, "show version").await;

            // The user selects the device's line and copies it into the history.
            let line = shown
                .lines()
                .find(|line| line.contains("snmp-server community"))
                .expect("the configuration line")
                .trim_end()
                .to_owned();
            let stored = clips
                .record(ClipCopy {
                    content: line,
                    origin: ClipOrigin::Selection,
                    tab: format!("canary {credential}"),
                })
                .await
                .expect("record")
                .expect("stored");
            assert_eq!(stored.content, "snmp-server community [REDACTED] RO");
        }
        for (_, handle) in &sessions {
            handle
                .input
                .send(TermInput::Bytes(b"exit\n".to_vec()))
                .await
                .expect("exit");
        }
        for (_, mut handle) in sessions {
            timeout(WAIT, async {
                while !matches!(
                    handle.events.recv().await,
                    Ok(SessionEvent::Closed(_)) | Err(_)
                ) {}
            })
            .await
            .expect("the session closes");
        }
    }

    /// Broadcast a command to the saved session behind the jump host: both hops
    /// log in with vault passwords inside the runtime, and nothing is asked.
    async fn broadcast_a_command(&self) {
        let mut events = self
            .backend
            .bulk_exec()
            .expect("the local backend broadcasts")
            .run(nsn_core::BulkRequest {
                sessions: vec!["via-jump".to_owned()],
                command: "show version".to_owned(),
                timeout: Duration::from_secs(20),
            })
            .await
            .expect("run");
        let event = timeout(WAIT, events.recv())
            .await
            .expect("in time")
            .expect("a result");
        let nsn_core::BulkEvent::Finished(result) = event else {
            panic!("the session ran");
        };
        assert_eq!(result.outcome, nsn_core::BulkOutcome::Success);
        assert!(
            result.output.starts_with("show version"),
            "{}",
            result.output
        );
        // Results are kept by the caller only; the scan below finds none of
        // them, nor any password, in the logs, the database or the files.
        assert!(!result.output.contains(&self.markers.password));
        assert!(!result.output.contains(&self.markers.jump_password));
    }

    /// Record a session in which the device prints its secret and the user
    /// types a password at an echo-off prompt, then check the `.cast` file
    /// holds those moments and neither marker (`docs/11` M2-T8).
    async fn record_a_session(&self) {
        let mut handle = open_session(&self.backend, self.server.addr, "stored-password", None)
            .await
            .expect("open");
        wait_for_text(&handle.model, "lab-rtr#").await;
        let recordings = self
            .backend
            .recordings()
            .expect("the local backend records");
        recordings
            .start(&handle.id, "canary".to_owned(), SIZE.columns, SIZE.rows)
            .await
            .expect("start");
        let send = |bytes: &[u8]| TermInput::Bytes(bytes.to_vec());
        handle
            .input
            .send(send(b"show version\n"))
            .await
            .expect("input");
        let deadline = tokio::time::Instant::now() + WAIT;
        while text(&handle.model).matches("snmp-server community").count() < 2
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        handle.input.send(send(b"enable\n")).await.expect("input");
        wait_for_text(&handle.model, "Password:").await;
        let typed = format!("{}\n", self.markers.password);
        handle
            .input
            .send(send(typed.as_bytes()))
            .await
            .expect("input");
        let shown = wait_for_text(&handle.model, "(enabled)#").await;
        assert!(shown.contains("(enabled)#"), "the device took the password");
        let row = recordings
            .stop(&handle.id)
            .await
            .expect("stop")
            .expect("the recording row");
        let cast = std::fs::read_to_string(&row.path).expect("read the cast file");
        for moment in [
            "show version",
            "snmp-server community",
            "Password:",
            "(enabled)#",
        ] {
            assert!(
                cast.contains(moment),
                "the recording holds {moment:?}: {cast}"
            );
        }
        assert!(
            row.ended_at.is_some() && row.size_bytes > 0,
            "the row is finished"
        );
        handle.input.send(send(b"exit\n")).await.expect("exit");
        timeout(WAIT, async {
            while !matches!(
                handle.events.recv().await,
                Ok(SessionEvent::Closed(_)) | Err(_)
            ) {}
        })
        .await
        .expect("the session closes");
    }

    /// Log one session in all three formats, each after the device printed
    /// its secret and the user typed a password at an echo-off prompt, then
    /// check every file holds the device's line redacted and neither marker
    /// (`docs/11` M2-T11).
    #[allow(clippy::too_many_lines)]
    async fn log_a_session(&self) {
        let mut handle = open_session(&self.backend, self.server.addr, "stored-password", None)
            .await
            .expect("open");
        wait_for_text(&handle.model, "lab-rtr#").await;
        let logs = self
            .backend
            .session_logs()
            .expect("the local backend keeps session logs");
        let send = |bytes: &[u8]| TermInput::Bytes(bytes.to_vec());
        for (round, (format, stem)) in [
            (0, (SessionLogFormat::Plain, "canary-plain")),
            (1, (SessionLogFormat::Raw, "canary-raw")),
            (2, (SessionLogFormat::Html, "canary-html")),
        ] {
            let log = logs
                .start(
                    &handle.id,
                    LogRequest {
                        name: stem.to_owned(),
                        format,
                        timestamps: true,
                        directory: None,
                    },
                )
                .await
                .expect("start the log");
            handle
                .input
                .send(send(b"show version\n"))
                .await
                .expect("input");
            // The device's line reaches the terminal again; the greeting
            // arrived once at connect, so this round's line makes the count
            // `round + 2`.
            let deadline = tokio::time::Instant::now() + WAIT;
            while text(&handle.model).matches("snmp-server community").count() < round + 2
                && tokio::time::Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(
                text(&handle.model).contains(&self.markers.device),
                "{stem}: the device's secret is on screen"
            );
            handle.input.send(send(b"enable\n")).await.expect("input");
            // The prompt arriving is what tells the fixture the password is
            // next and not echoed; wait for this round's prompt, not a past
            // one, so the two sends never merge into one read.
            let deadline = tokio::time::Instant::now() + WAIT;
            while text(&handle.model).matches("Password:").count() < round + 1
                && tokio::time::Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let typed = format!("{}\n", self.markers.password);
            handle
                .input
                .send(send(typed.as_bytes()))
                .await
                .expect("input");
            let deadline = tokio::time::Instant::now() + WAIT;
            while text(&handle.model).matches("(enabled)#").count() < round + 1
                && tokio::time::Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let stopped = logs
                .stop(&handle.id)
                .await
                .expect("stop")
                .expect("the log row");
            assert_eq!(stopped.format, format, "{stem}: the format is kept");
            assert!(stopped.size_bytes > 0, "{stem}: the file has content");
            let written = std::fs::read_to_string(&log.path).expect("read the log");
            for moment in [
                "show version",
                "snmp-server community",
                "[REDACTED]",
                "Password:",
                "(enabled)#",
            ] {
                assert!(
                    written.contains(moment),
                    "the {} log holds {moment:?}: {written}",
                    format.extension()
                );
            }
            assert!(
                !written.contains(&self.markers.device),
                "{}: the device's secret is redacted",
                log.name
            );
            assert!(
                !written.contains(&self.markers.password),
                "{}: the typed password is nowhere in the log",
                log.name
            );
        }
        handle.input.send(send(b"exit\n")).await.expect("exit");
        timeout(WAIT, async {
            while !matches!(
                handle.events.recv().await,
                Ok(SessionEvent::Closed(_)) | Err(_)
            ) {}
        })
        .await
        .expect("the session closes");
    }

    /// Facts that make a clean scan mean something: the secrets really are stored,
    /// the log really recorded the sessions, and the clips really exist.
    async fn check_the_controls(&self) {
        let casts = files_under(&self.data.root().join("recordings"));
        assert_eq!(
            casts.len(),
            1,
            "one recording was made, so the scan of the `.cast` files means something"
        );
        let logs = files_under(&self.data.root().join("session-logs"));
        assert_eq!(
            logs.len(),
            3,
            "three session logs were written, one per format, so the scan of them means something"
        );
        let stored = self
            .vault
            .get(RecordKind::CredentialProfile, "rec-password")
            .await
            .expect("get")
            .expect("the password is in the vault");
        assert_eq!(stored.expose_secret(), self.markers.password.as_bytes());
        let history = self
            .backend
            .clips()
            .expect("history")
            .list()
            .await
            .expect("list");
        assert_eq!(
            history.len(),
            1,
            "the three identical copies became one entry"
        );
        assert_eq!(history[0].content, "snmp-server community [REDACTED] RO");

        let log_text = files_under(&self.data.logs_dir())
            .iter()
            .map(|path| std::fs::read_to_string(path).expect("log is text"))
            .collect::<String>();
        assert!(
            log_text.matches("SSH session open").count() >= 3,
            "the log recorded the sessions, so its silence about secrets means something:\n{log_text}"
        );
        assert!(
            log_text.contains("ssh_session"),
            "spans carry the session id"
        );
        assert!(
            log_text.contains("SFTP browser open") && log_text.contains("sftp_browser"),
            "the log recorded the SFTP browser"
        );
    }

    /// Save a secret mapped key whose command is a marker, and read it back
    /// through the service the way the list and Reveal do. The scan then finds
    /// the marker in no row, log or file: the command is only in the vault
    /// record, and the listing carries none (`docs/11` M2-T13).
    async fn keep_a_mapped_key(&self) {
        let service = self
            .backend
            .mapped_keys()
            .expect("the local backend maps keys");
        let saved = service
            .create(nsn_backend::MappedKeyDraft {
                chord: "ctrl-shift-9".to_owned(),
                description: "Canary".to_owned(),
                command: nsn_backend::MappedCommand::Secret(Secret::new(
                    self.markers.mapped_key_command.clone(),
                )),
            })
            .await
            .expect("create the mapped key");
        assert!(saved.is_secret());
        let listed = service.list().await.expect("list");
        assert_eq!(listed, std::slice::from_ref(&saved));
        let revealed = service.reveal(&saved.id).await.expect("reveal");
        assert_eq!(revealed.expose_secret(), &self.markers.mapped_key_command);
    }

    /// Two custom providers on the fake servers, their keys and one header value in the vault.
    async fn provision_providers(&self, accepting_url: String, refusing_url: String) {
        for (id, address, headers) in [
            ("canary-accepting", accepting_url, "[\"x-canary-header\"]"),
            ("canary-refusing", refusing_url, "[]"),
        ] {
            self.store
                .lock()
                .expect("store")
                .ai()
                .put_provider(&nsn_store::AiProvider {
                    id: id.to_owned(),
                    kind: "custom".to_owned(),
                    name: id.to_owned(),
                    base_url: address,
                    enabled: true,
                    default_model: Some("canary-model".to_owned()),
                    models: "[]".to_owned(),
                    max_tokens: None,
                    header_names: headers.to_owned(),
                    created_at: 1,
                    updated_at: 1,
                    verify_tls: true,
                    ca_pem: String::new(),
                })
                .expect("provider");
            self.vault
                .put(
                    RecordKind::ApiKey,
                    &format!("ai.{id}"),
                    &Secret::new(self.markers.api_key.clone().into_bytes()),
                )
                .await
                .expect("store the API key");
        }
        self.vault
            .put(
                RecordKind::ApiKey,
                "ai.canary-accepting:headers",
                &Secret::new(
                    format!(
                        "{{\"x-canary-header\":\"{}\"}}",
                        self.markers.provider_header
                    )
                    .into_bytes(),
                ),
            )
            .await
            .expect("store the header value");
    }

    /// Run the assistant three times against fake providers on loopback
    /// (`docs/12` M3-T3, `docs/03` §3): the API key and a header value sit in the
    /// vault; terminal text carries an SNMP community, the SSH password the
    /// device echoed (known to the sanitizer since the sessions resolved it) and
    /// a password the user typed. A second provider refuses with a 401 that
    /// echoes the key. What each fake provider received, what came back and the
    /// error text are kept for the scan; the key and header value must be in
    /// the received headers (the control) and nowhere else.
    async fn ask_the_assistant(&self) {
        let accepting = FakeProvider::start(
            200,
            "text/event-stream",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Look at the interface.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_owned(),
        )
        .await;
        let refusing = FakeProvider::start(
            401,
            "application/json",
            format!(
                "{{\"error\":{{\"message\":\"Incorrect API key provided: {}\"}}}}",
                self.markers.api_key
            ),
        )
        .await;
        self.provision_providers(accepting.url(), refusing.url())
            .await;

        let assistant = self
            .backend
            .assistant()
            .expect("the local backend has an assistant");
        let request = |conversation: Option<String>| nsn_core::AssistantRequest {
            conversation_id: conversation,
            message: format!(
                "enable password {}\nwhy is Gi0/1 down?",
                self.markers.assistant_typed
            ),
            context: nsn_core::AssistantContext {
                terminal_text: format!(
                    "lab-rtr#show run\nsnmp-server community {} RO\nthe device printed {}\nlab-rtr#",
                    self.markers.community, self.markers.password
                ),
                session_label: Some("lab-rtr".to_owned()),
                ..nsn_core::AssistantContext::default()
            },
        };
        let mut seen = String::new();
        let first = assistant.complete(request(None)).await.expect("complete");
        let _ = write!(seen, "{:?}", first.sanitized);
        let conversation = first.conversation_id.clone();
        seen.push_str(&drain_assistant(first.events).await);
        // A second turn in the same conversation sends the stored history again.
        let second = assistant
            .complete(request(Some(conversation)))
            .await
            .expect("complete again");
        let _ = write!(seen, "{:?}", second.sanitized);
        seen.push_str(&drain_assistant(second.events).await);
        self.captured
            .lock()
            .expect("captured")
            .push(("assistant results".to_owned(), seen.into_bytes()));

        self.store
            .lock()
            .expect("store")
            .settings()
            .put(&nsn_store::NewSetting {
                key: "ai.default_provider".to_owned(),
                value: "canary-refusing".to_owned(),
                updated_at: 1,
            })
            .expect("default provider");
        let refused = assistant
            .complete(request(None))
            .await
            .err()
            .expect("the 401");
        let shown = format!(
            "{refused:?} {refused} {} {}",
            refused.title(),
            refused.detail()
        );
        assert!(
            matches!(
                refused,
                BackendError::Provider {
                    code: "ai.provider.auth",
                    ..
                }
            ),
            "{shown}"
        );
        self.captured
            .lock()
            .expect("captured")
            .push(("provider error".to_owned(), shown.into_bytes()));

        self.check_what_the_providers_saw(&accepting, &refusing);
    }

    /// The controls: the accepting server saw the key and the header value, as
    /// headers; its bodies hold none of the markers.
    fn check_what_the_providers_saw(&self, accepting: &FakeProvider, refusing: &FakeProvider) {
        let received = accepting.requests();
        assert_eq!(received.len(), 2, "two requests reached the provider");
        for text in &received {
            let (head, body) = text.split_once("\r\n\r\n").expect("a body");
            assert!(head.contains(&self.markers.api_key), "the key is sent");
            assert!(
                head.contains(&self.markers.provider_header),
                "the header value is sent"
            );
            assert!(body.contains("[REDACTED]"), "the sanitizer ran:\n{body}");
            assert!(body.contains("why is Gi0/1 down?"));
            self.captured
                .lock()
                .expect("captured")
                .push(("provider body".to_owned(), body.as_bytes().to_vec()));
            let head_without_credentials = head
                .replace(&self.markers.api_key, "")
                .replace(&self.markers.provider_header, "");
            self.captured.lock().expect("captured").push((
                "provider headers".to_owned(),
                head_without_credentials.into_bytes(),
            ));
        }
        assert!(refusing.requests()[0].contains(&self.markers.api_key));
    }

    /// The assistant's rows and what the step captured.
    fn scan_assistant(&self, found: &mut Vec<String>) {
        let store = self.store.lock().expect("store");
        let ai = store.ai();
        let mut rows = String::new();
        for provider in ai.providers().expect("providers") {
            let _ = writeln!(rows, "{provider:?}");
        }
        let conversations = ai.conversations().expect("conversations");
        assert_eq!(
            conversations.len(),
            1,
            "the two accepted requests are one conversation; the refused one stored nothing"
        );
        let mut messages = 0;
        for conversation in &conversations {
            let _ = writeln!(rows, "{conversation:?}");
            for message in ai.messages(&conversation.id, None).expect("messages") {
                messages += 1;
                let _ = writeln!(rows, "{message:?}");
            }
        }
        assert_eq!(messages, 4, "two exchanges were stored");
        found.extend(leaks(&self.markers, "ai rows", rows.as_bytes()));
        for (name, bytes) in self.captured.lock().expect("captured").iter() {
            found.extend(leaks(&self.markers, name, bytes));
        }
    }

    /// Export a backup and a seed into the data directory, where the scan reads
    /// them: neither may hold a marker, and the seed holds no vault row at all
    /// (`docs/11` M2-T15).
    async fn export_a_backup_and_a_seed(&self) {
        let files = self
            .backend
            .data_files()
            .expect("the local backend has files");
        let directory = self.data.root().join("exports");
        std::fs::create_dir_all(&directory).expect("exports directory");
        let (backup, seed) = (directory.join("backup.db"), directory.join("seed.db"));
        files.export_backup(backup.clone()).await.expect("backup");
        files.export_seed(seed.clone()).await.expect("seed");

        let backup = Store::open(&backup).expect("open the backup");
        assert_eq!(backup.vault_records().list().expect("records").len(), 10);
        let seed = Store::open(&seed).expect("open the seed");
        assert_eq!(seed.vault_records().list().expect("records"), vec![]);
        assert!(seed.vault_meta().get().expect("meta").is_none());
        assert_eq!(seed.clips().list().expect("clips"), vec![]);
        assert!(
            !seed
                .mapped_keys()
                .list()
                .expect("mapped keys")
                .iter()
                .any(|key| key.vault_record_id.is_some()),
            "no mapped key points at a vault record"
        );
    }

    /// Flush the log, then scan every file and row while the database is open
    /// (its `-wal` and `-shm` exist), close the database, and scan the files again.
    fn scan_everything(mut self) -> Vec<String> {
        drop(self.log.take());
        let mut found = Vec::new();
        let scanned = scan(&self.data, &self.markers, &mut found);
        assert!(
            scanned.iter().any(|name| name == "store.db")
                && scanned
                    .iter()
                    .any(|name| name.starts_with("logs/netstacks"))
                && scanned.iter().any(|name| name.starts_with("recordings/"))
                && scanned.iter().any(|name| name.starts_with("session-logs/")),
            "the scan saw the database, the log, the recording and the session logs: {scanned:?}"
        );
        self.scan_rows(&mut found);
        self.scan_assistant(&mut found);

        // Closing the database checkpoints the -wal into the main file.
        let Self {
            markers,
            data,
            store,
            vault,
            backend,
            ..
        } = self;
        drop((backend, vault, store));
        let scanned = scan(&data, &markers, &mut found);
        assert!(scanned.iter().any(|name| name == "store.db"));
        found
    }

    /// The vault rows and the clips rows, read back through the store.
    fn scan_rows(&self, found: &mut Vec<String>) {
        let store = self.store.lock().expect("store");
        let records = store.vault_records().list().expect("vault records");
        assert_eq!(records.len(), 10);
        for record in &records {
            found.extend(leaks(
                &self.markers,
                &format!("vault record {}", record.id),
                &record.envelope,
            ));
        }
        let meta = store.vault_meta().get().expect("meta").expect("vault meta");
        found.extend(leaks(&self.markers, "vault_meta", &meta.envelope));
        for mapped in store.mapped_keys().list().expect("mapped keys") {
            assert_eq!(mapped.command, None, "a secret command is not in the row");
            for (column, value) in [
                ("mapped_keys.chord", &mapped.chord),
                ("mapped_keys.description", &mapped.description),
            ] {
                found.extend(leaks(&self.markers, column, value.as_bytes()));
            }
        }
        for clip in store.clips().list().expect("clips") {
            found.extend(leaks(
                &self.markers,
                "clips.content",
                clip.content.as_bytes(),
            ));
            found.extend(leaks(&self.markers, "clips.source", clip.source.as_bytes()));
        }
    }
}

#[tokio::test]
async fn no_marker_reaches_a_log_a_clip_or_the_sqlite_files() {
    let rig = Rig::new().await;
    rig.fail_a_login().await;
    rig.run_sessions().await;
    rig.browse_files().await;
    rig.broadcast_a_command().await;
    rig.record_a_session().await;
    rig.log_a_session().await;
    rig.keep_a_mapped_key().await;
    rig.ask_the_assistant().await;
    rig.export_a_backup_and_a_seed().await;
    rig.check_the_controls().await;
    let found = rig.scan_everything();
    assert!(found.is_empty(), "markers leaked: {found:#?}");
}

/// Scan every file under the data directory; returns their relative names.
fn scan(data: &DataDir, markers: &Markers, found: &mut Vec<String>) -> Vec<String> {
    let mut names = Vec::new();
    for path in files_under(data.root()) {
        let name = path
            .strip_prefix(data.root())
            .expect("under the root")
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = std::fs::read(&path).expect("read");
        found.extend(leaks(markers, &name, &bytes));
        names.push(name);
    }
    names
}

/// A provider on loopback: it records every request (head and body) and
/// answers each with one scripted reply, then closes the connection.
struct FakeProvider {
    addr: SocketAddr,
    received: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Drop for FakeProvider {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeProvider {
    async fn start(status: u16, content_type: &'static str, body: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&received);
        let task = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (log, body) = (Arc::clone(&log), body.clone());
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut chunk = [0_u8; 4096];
                    loop {
                        let Ok(read) = socket.read(&mut chunk).await else {
                            return;
                        };
                        if read == 0 {
                            return;
                        }
                        data.extend_from_slice(&chunk[..read]);
                        let text = String::from_utf8_lossy(&data).into_owned();
                        if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                            let wanted = head
                                .lines()
                                .find_map(|line| {
                                    line.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .and_then(|n| n.trim().parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            if rest.len() >= wanted {
                                log.lock().expect("log").push(text);
                                break;
                            }
                        }
                    }
                    let reply = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n{body}"
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Self {
            addr,
            received,
            task,
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn requests(&self) -> Vec<String> {
        self.received.lock().expect("log").clone()
    }
}

/// Read an assistant stream to its end and return everything it said, as text.
async fn drain_assistant(
    mut events: tokio::sync::mpsc::Receiver<
        Result<nsn_core::AssistantEvent, nsn_core::BackendError>,
    >,
) -> String {
    let mut out = String::new();
    while let Some(event) = timeout(WAIT, events.recv()).await.expect("event in time") {
        let last = matches!(event, Ok(nsn_core::AssistantEvent::Finished) | Err(_));
        let _ = writeln!(out, "{event:?}");
        if last {
            break;
        }
    }
    out
}
