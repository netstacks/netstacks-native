//! A minimal in-process SSH server: password login, a PTY, and an echo shell.
//!
//! Adapted from `crates/nsn-ssh/tests/fixture`, reduced to what the backend tests use.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, Msg, Session};
use russh::{Channel, ChannelId, MethodKind, MethodSet, Pty};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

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
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestServer {
    pub async fn start() -> Self {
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
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let handler = ServerHandler {
                    events: events_tx.clone(),
                };
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(running) = server::run_stream(config, socket, handler).await {
                        let _ = running.await;
                    }
                });
            }
        });
        Self { addr, events, task }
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
    events: mpsc::UnboundedSender<ServerEvent>,
}

// The `russh` trait fixes these signatures as `async`; the fixture never awaits.
#[allow(clippy::unused_async_trait_impl)]
impl server::Handler for ServerHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == USER && password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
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
        session.channel_success(channel)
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

    /// Echo everything; the line `exit` closes the channel.
    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let _ = self.events.send(ServerEvent::Data(data.to_vec()));
        if data == b"exit\n" {
            return session.close(channel);
        }
        session.data(channel, data.to_vec())
    }
}
