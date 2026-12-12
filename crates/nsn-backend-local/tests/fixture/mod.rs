//! A minimal in-process SSH server: password login, a PTY, and an echo shell.
//!
//! Adapted from `crates/nsn-ssh/tests/fixture`, reduced to what the backend tests use.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, Msg, Session};
use russh::{Channel, ChannelId, ChannelOpenFailure, MethodKind, MethodSet, Pty};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

#[path = "../../../nsn-ssh/tests/fixture/sftp_server.rs"]
mod sftp_server;

pub use sftp_server::{HOME, TempDir};

/// The only user name the server accepts.
pub const USER: &str = "tester";
/// The only password the server accepts.
pub const PASSWORD: &str = "correct horse";

/// What the server saw from its client.
#[derive(Debug, PartialEq, Eq)]
pub enum ServerEvent {
    Pty { columns: u32, rows: u32 },
    WindowChange { columns: u32, rows: u32 },
    Data(Vec<u8>),
}

pub struct TestServer {
    pub addr: SocketAddr,
    pub events: mpsc::UnboundedReceiver<ServerEvent>,
    /// Logins the server accepted.
    logins: Arc<AtomicUsize>,
    /// Bytes SFTP clients wrote into files.
    pub sftp_written: Arc<AtomicUsize>,
    /// Most exec commands that ran at the same moment, over all connections.
    exec_peak: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestServer {
    pub async fn start() -> Self {
        Self::start_with_options(PASSWORD.to_owned(), true).await
    }

    pub async fn start_with_options(password: String, allow_direct_tcpip: bool) -> Self {
        Self::start_full(password, allow_direct_tcpip, None, false).await
    }

    /// A server that also serves the `sftp` subsystem over `root`.
    pub async fn start_with_sftp(root: PathBuf) -> Self {
        Self::start_full(PASSWORD.to_owned(), false, Some(root), false).await
    }

    /// A server that accepts a login and then never answers an exec request.
    pub async fn start_hanging_exec() -> Self {
        Self::start_full(PASSWORD.to_owned(), false, None, true).await
    }

    async fn start_full(
        password: String,
        allow_direct_tcpip: bool,
        sftp_root: Option<PathBuf>,
        hang_exec: bool,
    ) -> Self {
        let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("host key");
        let config = Arc::new(server::Config {
            methods: MethodSet::from(
                [MethodKind::Password, MethodKind::KeyboardInteractive].as_slice(),
            ),
            keys: vec![host],
            auth_rejection_time: Duration::from_millis(1),
            auth_rejection_time_initial: Some(Duration::ZERO),
            inactivity_timeout: None,
            ..server::Config::default()
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (events_tx, events) = mpsc::unbounded_channel();
        let password = Arc::new(password);
        let logins = Arc::new(AtomicUsize::new(0));
        let sftp_written = Arc::new(AtomicUsize::new(0));
        let exec_active = Arc::new(AtomicUsize::new(0));
        let exec_peak = Arc::new(AtomicUsize::new(0));
        let sftp_root = sftp_root.map(Arc::new);
        let (counted, written) = (Arc::clone(&logins), Arc::clone(&sftp_written));
        let (active, peak) = (Arc::clone(&exec_active), Arc::clone(&exec_peak));
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let handler = ServerHandler {
                    password: Arc::clone(&password),
                    allow_direct_tcpip,
                    events: events_tx.clone(),
                    shell_channels: HashSet::new(),
                    unclaimed: HashMap::new(),
                    logins: Arc::clone(&counted),
                    sftp_root: sftp_root.clone(),
                    sftp_written: Arc::clone(&written),
                    exec_active: Arc::clone(&active),
                    exec_peak: Arc::clone(&peak),
                    hang_exec,
                };
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(running) = server::run_stream(config, socket, handler).await {
                        let _ = running.await;
                    }
                });
            }
        });
        Self {
            addr,
            events,
            logins,
            sftp_written,
            exec_peak,
            task,
        }
    }

    /// Logins the server accepted so far.
    pub fn logins(&self) -> usize {
        self.logins.load(Ordering::SeqCst)
    }

    /// The most exec commands that were running at the same moment.
    pub fn exec_peak(&self) -> usize {
        self.exec_peak.load(Ordering::SeqCst)
    }

    /// Wait for the next event the server recorded.
    pub async fn next_event(&mut self) -> ServerEvent {
        tokio::time::timeout(Duration::from_secs(10), self.events.recv())
            .await
            .expect("server event in time")
            .expect("server alive")
    }
}

struct ServerHandler {
    password: Arc<String>,
    allow_direct_tcpip: bool,
    events: mpsc::UnboundedSender<ServerEvent>,
    shell_channels: HashSet<ChannelId>,
    /// Session channels whose first request has not come yet.
    unclaimed: HashMap<ChannelId, Channel<Msg>>,
    logins: Arc<AtomicUsize>,
    sftp_root: Option<Arc<PathBuf>>,
    sftp_written: Arc<AtomicUsize>,
    exec_active: Arc<AtomicUsize>,
    exec_peak: Arc<AtomicUsize>,
    hang_exec: bool,
}

// The `russh` trait fixes these signatures as `async`; the fixture never awaits.
#[allow(clippy::unused_async_trait_impl)]
impl server::Handler for ServerHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == USER && password == self.password.as_str() {
            self.logins.fetch_add(1, Ordering::SeqCst);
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
        match (name, claimed, &self.sftp_root) {
            ("sftp", Some(claimed), Some(root)) => {
                session.channel_success(channel)?;
                let server = sftp_server::SftpServer::new(
                    root.as_ref().clone(),
                    Arc::clone(&self.sftp_written),
                );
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
        if !self.allow_direct_tcpip {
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

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.unclaimed.remove(&channel);
        let _ = self.events.send(ServerEvent::Pty {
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
        session.channel_success(channel)
    }

    /// Exec requests: a hanging server never answers, `slow` answers after a pause, and
    /// anything else prints `ran: <command>` and exits 0.
    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.shell_channels.remove(&channel);
        self.unclaimed.remove(&channel);
        let command = String::from_utf8_lossy(data).into_owned();
        if self.hang_exec {
            return Ok(());
        }
        session.channel_success(channel)?;
        let running = self.exec_active.fetch_add(1, Ordering::SeqCst) + 1;
        self.exec_peak.fetch_max(running, Ordering::SeqCst);
        if command.starts_with("slow") {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        self.exec_active.fetch_sub(1, Ordering::SeqCst);
        session.data(channel, format!("ran: {command}\n").into_bytes())?;
        session.exit_status_request(channel, 0)?;
        session.eof(channel)?;
        session.close(channel)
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
