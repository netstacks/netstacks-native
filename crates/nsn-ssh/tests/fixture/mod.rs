//! In-process SSH server, proxy, scripted callbacks and log capture for the tests.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::{self, Write as _};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use nsn_backend::{HostKeyAnswer, HostKeyDecision, SecretPromptKind};
use nsn_core::{BackendError, HostKeyEndpoint, PresentedHostKey, Secret};
use nsn_ssh::{HostKeyHook, SecretSource};
use russh::keys::{Algorithm, Certificate, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Session, VerifiedPublicKey};
use russh::{
    Channel, ChannelId, ChannelOpenFailure, MethodKind, MethodSet, Preferred, Pty, cipher, kex, mac,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

mod sftp_server;

#[cfg(unix)]
pub use sftp_server::HOME;
pub use sftp_server::TempDir;

/// The only user name the server accepts.
pub const USER: &str = "tester";

/// What the server saw from its clients.
#[derive(Debug, PartialEq, Eq)]
pub enum ServerEvent {
    Pty {
        term: String,
        columns: u32,
        rows: u32,
    },
    WindowChange {
        columns: u32,
        rows: u32,
    },
    AgentForwardRequested,
    Data(Vec<u8>),
}

/// How the server behaves.
pub struct Spec {
    pub password: Option<String>,
    pub authorized: Vec<PublicKey>,
    pub trusted_user_ca: Option<PublicKey>,
    /// `(prompt, expected answer)`.
    pub interactive: Option<(String, String)>,
    pub preferred: Preferred,
    pub refuse_shell: bool,
    pub allow_direct_tcpip: bool,
    pub allow_remote_forward: bool,
    /// Serve the `sftp` subsystem over this directory.
    pub sftp_root: Option<PathBuf>,
}

impl Spec {
    pub fn new() -> Self {
        Self {
            password: None,
            authorized: Vec::new(),
            trusted_user_ca: None,
            interactive: None,
            preferred: Preferred::DEFAULT,
            refuse_shell: false,
            allow_direct_tcpip: false,
            allow_remote_forward: false,
            sftp_root: None,
        }
    }

    /// Only SHA-1 key exchange, CBC and HMAC-SHA1, which the default client refuses.
    pub fn legacy_only(mut self) -> Self {
        self.preferred = Preferred {
            kex: Cow::Borrowed(&[kex::DH_G14_SHA1]),
            cipher: Cow::Borrowed(&[cipher::AES_128_CBC]),
            mac: Cow::Borrowed(&[mac::HMAC_SHA1]),
            ..Preferred::DEFAULT
        };
        self
    }

    fn methods(&self) -> MethodSet {
        let mut kinds = Vec::new();
        if self.password.is_some() {
            kinds.push(MethodKind::Password);
        }
        if !self.authorized.is_empty() || self.trusted_user_ca.is_some() {
            kinds.push(MethodKind::PublicKey);
        }
        if self.interactive.is_some() {
            kinds.push(MethodKind::KeyboardInteractive);
        }
        MethodSet::from(kinds.as_slice())
    }
}

pub struct TestServer {
    pub addr: SocketAddr,
    pub host_key: PublicKey,
    pub events: mpsc::UnboundedReceiver<ServerEvent>,
    /// Authentication requests of every kind that reached the server.
    pub attempts: Arc<AtomicUsize>,
    /// Currently open SSH sessions on this server.
    pub active_connections: Arc<AtomicUsize>,
    /// Bytes SFTP clients wrote into files.
    pub sftp_written: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestServer {
    pub async fn start(spec: Spec) -> Self {
        let host = new_key();
        let host_key = host.public_key().clone();
        let config = Arc::new(server::Config {
            methods: spec.methods(),
            keys: vec![host],
            preferred: spec.preferred.clone(),
            auth_rejection_time: std::time::Duration::from_millis(1),
            auth_rejection_time_initial: Some(std::time::Duration::ZERO),
            inactivity_timeout: None,
            ..server::Config::default()
        });
        let spec = Arc::new(spec);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (events_tx, events) = mpsc::unbounded_channel();
        let attempts = Arc::new(AtomicUsize::new(0));
        let active_connections = Arc::new(AtomicUsize::new(0));
        let sftp_written = Arc::new(AtomicUsize::new(0));
        let task = tokio::spawn({
            let attempts = Arc::clone(&attempts);
            let active_connections = Arc::clone(&active_connections);
            let sftp_written = Arc::clone(&sftp_written);
            async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let handler = ServerHandler {
                        spec: Arc::clone(&spec),
                        events: events_tx.clone(),
                        attempts: Arc::clone(&attempts),
                        shell_channels: HashSet::new(),
                        unclaimed: HashMap::new(),
                        sftp_written: Arc::clone(&sftp_written),
                        remote_listeners: HashMap::new(),
                    };
                    let config = Arc::clone(&config);
                    let active = Arc::clone(&active_connections);
                    tokio::spawn(async move {
                        active.fetch_add(1, Ordering::SeqCst);
                        if let Ok(running) = server::run_stream(config, socket, handler).await {
                            let _ = running.await;
                        }
                        active.fetch_sub(1, Ordering::SeqCst);
                    });
                }
            }
        });
        Self {
            addr,
            host_key,
            events,
            attempts,
            active_connections,
            sftp_written,
            task,
        }
    }

    pub fn active_connections(&self) -> usize {
        self.active_connections.load(Ordering::SeqCst)
    }

    pub fn attempts(&self) -> usize {
        self.attempts.load(Ordering::SeqCst)
    }

    /// Wait for the next event the server recorded.
    pub async fn next_event(&mut self) -> ServerEvent {
        tokio::time::timeout(std::time::Duration::from_secs(10), self.events.recv())
            .await
            .expect("server event in time")
            .expect("server alive")
    }
}

struct ServerHandler {
    spec: Arc<Spec>,
    events: mpsc::UnboundedSender<ServerEvent>,
    attempts: Arc<AtomicUsize>,
    shell_channels: HashSet<ChannelId>,
    /// Session channels whose first request has not come yet; a subsystem
    /// request takes its channel's stream, anything else lets it go.
    unclaimed: HashMap<ChannelId, Channel<Msg>>,
    sftp_written: Arc<AtomicUsize>,
    remote_listeners: HashMap<(String, u32), JoinHandle<()>>,
}

impl ServerHandler {
    fn attempt(&self) {
        self.attempts.fetch_add(1, Ordering::SeqCst);
    }
}

// The `russh` trait fixes these signatures as `async`; the fixture never awaits.
#[allow(clippy::unused_async_trait_impl)]
impl server::Handler for ServerHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.attempt();
        let accepted = user == USER && self.spec.password.as_deref() == Some(password);
        Ok(if accepted {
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
        self.attempt();
        let accepted = user == USER && self.spec.authorized.iter().any(|k| k == key.public_key);
        Ok(if accepted {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        self.attempt();
        let Some((prompt, expected)) = self.spec.interactive.clone() else {
            return Ok(Auth::reject());
        };
        match response {
            None => Ok(Auth::Partial {
                name: Cow::Borrowed("test"),
                instructions: Cow::Borrowed(""),
                prompts: Cow::Owned(vec![(Cow::Owned(prompt), false)]),
            }),
            Some(mut response) => {
                let answered = response
                    .next()
                    .is_some_and(|bytes| bytes.as_ref() == expected.as_bytes());
                Ok(if user == USER && answered {
                    Auth::Accept
                } else {
                    Auth::reject()
                })
            }
        }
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
        match (name, claimed, &self.spec.sftp_root) {
            ("sftp", Some(claimed), Some(root)) => {
                session.channel_success(channel)?;
                let server =
                    sftp_server::SftpServer::new(root.clone(), Arc::clone(&self.sftp_written));
                russh_sftp::server::run(claimed.into_stream(), server).await;
                Ok(())
            }
            _ => session.channel_failure(channel),
        }
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.unclaimed.remove(&channel);
        let _ = self.events.send(ServerEvent::Pty {
            term: term.to_owned(),
            columns: col_width,
            rows: row_height,
        });
        session.channel_success(channel)
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.unclaimed.remove(&channel);
        if self.spec.refuse_shell {
            session.channel_failure(channel)
        } else {
            session.channel_success(channel)
        }
    }

    async fn auth_openssh_certificate(
        &mut self,
        user: &str,
        certificate: &Certificate,
    ) -> Result<Auth, Self::Error> {
        self.attempt();
        let Some(ca) = &self.spec.trusted_user_ca else {
            return Ok(Auth::reject());
        };
        let ca_matches = certificate.signature_key() == ca.key_data();
        let principal_matches = certificate.valid_principals().iter().any(|p| p == user);
        Ok(if user == USER && ca_matches && principal_matches {
            Auth::Accept
        } else {
            Auth::reject()
        })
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
        if !self.spec.allow_direct_tcpip {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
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

    async fn agent_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        self.unclaimed.remove(&channel);
        let _ = self.events.send(ServerEvent::AgentForwardRequested);
        session.channel_success(channel)?;
        Ok(true)
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if !self.spec.allow_remote_forward {
            return Ok(false);
        }
        let bind_ip = if address.is_empty() || address == "localhost" {
            "127.0.0.1"
        } else {
            address
        };
        let requested_port = u16::try_from(*port).unwrap_or(0);
        let Ok(listener) = TcpListener::bind((bind_ip, requested_port)).await else {
            return Ok(false);
        };
        let bound_port = u32::from(listener.local_addr().expect("local addr").port());
        *port = bound_port;
        let handle = session.handle();
        let addr_owned = address.to_owned();
        let task = tokio::spawn(async move {
            while let Ok((mut tcp, peer)) = listener.accept().await {
                let handle = handle.clone();
                let addr_owned = addr_owned.clone();
                tokio::spawn(async move {
                    if let Ok(channel) = handle
                        .channel_open_forwarded_tcpip(
                            addr_owned,
                            bound_port,
                            peer.ip().to_string(),
                            u32::from(peer.port()),
                        )
                        .await
                    {
                        let mut stream = channel.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
                    }
                });
            }
        });
        self.remote_listeners
            .insert((address.to_owned(), bound_port), task);
        Ok(true)
    }

    async fn cancel_tcpip_forward(
        &mut self,
        address: &str,
        port: u32,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if let Some(task) = self.remote_listeners.remove(&(address.to_owned(), port)) {
            task.abort();
            return Ok(true);
        }
        Ok(false)
    }

    async fn window_change_request(
        &mut self,
        _channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let _ = self.events.send(ServerEvent::WindowChange {
            columns: col_width,
            rows: row_height,
        });
        Ok(())
    }

    /// Echo everything on session channels; the line `exit` closes the channel.
    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.shell_channels.contains(&channel) {
            return Ok(());
        }
        let _ = self.events.send(ServerEvent::Data(data.to_vec()));
        if data == b"exit\n" {
            return session.close(channel);
        }
        session.data(channel, data.to_vec())
    }
}

pub fn new_key() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("generate key")
}

/// A TCP forwarder whose traffic can be silenced to imitate a dead peer.
pub struct Proxy {
    pub addr: SocketAddr,
    pub mute: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Proxy {
    pub async fn start(target: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let mute = Arc::new(AtomicBool::new(false));
        let task = tokio::spawn({
            let mute = Arc::clone(&mute);
            async move {
                while let Ok((client, _)) = listener.accept().await {
                    let Ok(upstream) = TcpStream::connect(target).await else {
                        continue;
                    };
                    let (client_read, client_write) = client.into_split();
                    let (upstream_read, upstream_write) = upstream.into_split();
                    tokio::spawn(forward(client_read, upstream_write, Arc::clone(&mute)));
                    tokio::spawn(forward(upstream_read, client_write, Arc::clone(&mute)));
                }
            }
        });
        Self { addr, mute, task }
    }
}

async fn forward(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    mute: Arc<AtomicBool>,
) {
    let mut buffer = [0_u8; 4096];
    while let Ok(read) = from.read(&mut buffer).await {
        if read == 0 {
            break;
        }
        if mute.load(Ordering::SeqCst) {
            continue;
        }
        if to.write_all(&buffer[..read]).await.is_err() {
            break;
        }
    }
}

/// Host-key hook with a scripted outcome.
pub struct ScriptedHostKeys {
    behaviour: HostKeyBehaviour,
    held_senders: Mutex<Vec<mpsc::Sender<HostKeyAnswer>>>,
    pub presented: Mutex<Vec<(HostKeyEndpoint, PresentedHostKey)>>,
}

#[derive(Clone, Copy)]
pub enum HostKeyBehaviour {
    Known,
    Answer(HostKeyAnswer),
    /// Publish a prompt and never answer it.
    Silent,
}

impl ScriptedHostKeys {
    pub fn new(behaviour: HostKeyBehaviour) -> Arc<Self> {
        Arc::new(Self {
            behaviour,
            held_senders: Mutex::new(Vec::new()),
            presented: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl HostKeyHook for ScriptedHostKeys {
    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
    ) -> Result<HostKeyDecision, BackendError> {
        self.presented
            .lock()
            .expect("lock")
            .push((endpoint, presented));
        let (sender, receiver) = mpsc::channel(1);
        match self.behaviour {
            HostKeyBehaviour::Known => return Ok(HostKeyDecision::Known),
            HostKeyBehaviour::Answer(answer) => {
                sender.try_send(answer).expect("room for one answer");
            }
            // Keep the sender alive so the receiver stays pending, not closed. Pause the
            // clock only now: no more socket traffic is due until the prompt is answered,
            // so auto-advance reaches the prompt timeout instead of racing real I/O
            // against the connect timeout (which failed on slower macOS runners).
            HostKeyBehaviour::Silent => {
                self.held_senders.lock().expect("lock").push(sender);
                tokio::time::pause();
            }
        }
        Ok(HostKeyDecision::Prompt(receiver))
    }
}

/// Secret source with scripted answers that records what it was asked.
pub struct ScriptedSecrets {
    password: Option<String>,
    passphrase: Option<String>,
    interactive: Mutex<VecDeque<Option<String>>>,
    pub asked: Mutex<Vec<(SecretPromptKind, String)>>,
}

impl ScriptedSecrets {
    pub fn new() -> Self {
        Self {
            password: None,
            passphrase: None,
            interactive: Mutex::new(VecDeque::new()),
            asked: Mutex::new(Vec::new()),
        }
    }

    pub fn password(mut self, value: &str) -> Self {
        self.password = Some(value.to_owned());
        self
    }

    pub fn passphrase(mut self, value: &str) -> Self {
        self.passphrase = Some(value.to_owned());
        self
    }

    pub fn interactive(self, answers: &[&str]) -> Self {
        *self.interactive.lock().expect("lock") =
            answers.iter().map(|a| Some((*a).to_owned())).collect();
        self
    }

    pub fn into_arc(self) -> Arc<Self> {
        Arc::new(self)
    }
}

#[async_trait]
impl SecretSource for ScriptedSecrets {
    async fn secret(
        &self,
        kind: SecretPromptKind,
        message: &str,
        _echo: bool,
    ) -> Option<Secret<String>> {
        self.asked
            .lock()
            .expect("lock")
            .push((kind, message.to_owned()));
        let value = match kind {
            SecretPromptKind::Password => self.password.clone(),
            SecretPromptKind::Passphrase => self.passphrase.clone(),
            SecretPromptKind::KeyboardInteractive => {
                self.interactive.lock().expect("lock").pop_front().flatten()
            }
        };
        value.map(Secret::new)
    }
}

/// Captures every `tracing` event as text so tests can assert on logs.
struct Capture;

fn captured() -> &'static Mutex<Vec<String>> {
    static LOG: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    LOG.get_or_init(|| Mutex::new(Vec::new()))
}

struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        let _ = write!(self.0, "{}={value:?} ", field.name());
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields(String::new());
        event.record(&mut fields);
        captured().lock().expect("lock").push(fields.0);
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// Install the capturing subscriber once for the whole test binary.
pub fn capture_logs() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        tracing::subscriber::set_global_default(Capture).expect("single subscriber");
    });
}

/// Every log line captured so far.
pub fn log_lines() -> Vec<String> {
    captured().lock().expect("lock").clone()
}
