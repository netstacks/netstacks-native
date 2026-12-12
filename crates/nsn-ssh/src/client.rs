//! Connection establishment: TCP, handshake, host-key check and authentication.

use std::io::ErrorKind;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use nsn_backend::HOST_KEY_PROMPT_TIMEOUT;
use nsn_log::{debug, warn};
use russh::client::{self, Handle};
use russh::{Channel, ChannelMsg, Disconnect, client::Msg};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::auth::Chain;
use crate::config::{ConnectConfig, PtyRequest, preferred};
use crate::error::SshError;
use crate::forward::{
    ForwardCounters, ForwardHandle, RemoteForwardRegistry, start_dynamic, start_local, start_remote,
};
use crate::handler::{Handler, HandlerError, SharedNegotiated};
use crate::hooks::{HostKeyHook, SecretSource};
use crate::sftp::{SftpClient, SftpOpener, start as start_sftp};
use crate::shell::ShellSession;

/// One hop in an SSH connection chain (`docs/11` M2-T5).
pub struct Hop {
    /// Connection and authentication configuration for this hop.
    pub config: ConnectConfig,
    /// Host-key decision hook for this hop.
    pub host_keys: Arc<dyn HostKeyHook>,
    /// Secret prompt source for this hop.
    pub secrets: Arc<dyn SecretSource>,
}

/// An authenticated SSH connection that has no channel yet.
pub struct SshConnection {
    handle: Arc<Handle<Handler>>,
    /// Intermediate jump connections kept alive for the lifetime of this connection.
    jump_handles: Vec<Arc<Handle<Handler>>>,
    target: String,
    negotiated: SharedNegotiated,
    agent_forwarding: bool,
    remote_forwards: RemoteForwardRegistry,
}

/// The algorithms a connection negotiated, named as the protocol names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Algorithms {
    /// The cipher that protects the traffic.
    pub cipher: String,
    /// The key-exchange algorithm that derived its keys.
    pub kex: String,
}

/// Connect directly to one SSH server, verify its host key and authenticate.
///
/// The TCP connection is bounded by [`ConnectConfig::connect_timeout`]. The SSH
/// handshake that follows may legitimately wait for a host-key answer, so it is
/// bounded by the connect timeout plus `HOST_KEY_PROMPT_TIMEOUT`; the answer
/// itself is bounded by `HOST_KEY_PROMPT_TIMEOUT` alone and reports
/// `ssh.host_key.unanswered`.
///
/// # Errors
///
/// Returns an [`SshError`] describing the first stage that failed. The host key
/// is checked before any authentication method is attempted.
pub async fn connect(
    config: ConnectConfig,
    host_keys: Arc<dyn HostKeyHook>,
    secrets: Arc<dyn SecretSource>,
) -> Result<SshConnection, SshError> {
    connect_chain(vec![Hop {
        config,
        host_keys,
        secrets,
    }])
    .await
}

/// Connect through zero or more intermediate jump hops to the final target hop.
///
/// Hops are ordered from the outermost bastion (`hops[0]`) to the final target
/// (`hops[hops.len() - 1]`). Each hop verifies its own host key and authenticates
/// with its own credentials, keeping its keepalive and connect timeout active.
/// If any hop fails or is cancelled, all earlier hops are disconnected before
/// returning the error.
///
/// # Errors
///
/// Returns an [`SshError`] for the first hop that fails, including
/// [`SshError::JumpForwardRefused`] when a jump hop refuses `direct-tcpip`.
pub async fn connect_chain(hops: Vec<Hop>) -> Result<SshConnection, SshError> {
    let mut hops = hops.into_iter();
    let Some(first) = hops.next() else {
        return Err(SshError::Unreachable {
            target: "empty jump chain".to_owned(),
        });
    };

    let mut current = connect_direct(first).await?;
    let mut jump_handles = Vec::new();

    for next in hops {
        let next_host = next.config.endpoint.host().to_owned();
        let next_port = next.config.endpoint.port();
        let next_target = next.config.endpoint.to_string();
        let prev_target = current.target.clone();

        let channel = match timeout(
            next.config.connect_timeout,
            current.handle.channel_open_direct_tcpip(
                next_host,
                u32::from(next_port),
                "127.0.0.1",
                0,
            ),
        )
        .await
        {
            Ok(Ok(channel)) => channel,
            Ok(Err(_)) => {
                disconnect_all(current.handle, jump_handles).await;
                return Err(SshError::JumpForwardRefused {
                    hop: prev_target,
                    target: next_target,
                });
            }
            Err(_) => {
                disconnect_all(current.handle, jump_handles).await;
                return Err(SshError::Timeout {
                    target: next_target,
                });
            }
        };

        let stream = channel.into_stream();
        jump_handles.push(current.handle);
        match connect_over_stream(next, stream).await {
            Ok(connection) => current = connection,
            Err(error) => {
                disconnect_handles(jump_handles).await;
                return Err(error);
            }
        }
    }

    current.jump_handles = jump_handles;
    Ok(current)
}

pub(crate) async fn disconnect_all(
    active: Arc<Handle<Handler>>,
    mut earlier: Vec<Arc<Handle<Handler>>>,
) {
    earlier.push(active);
    disconnect_handles(earlier).await;
}

async fn disconnect_handles(handles: Vec<Arc<Handle<Handler>>>) {
    for handle in handles.into_iter().rev() {
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
    }
}

async fn connect_direct(hop: Hop) -> Result<SshConnection, SshError> {
    let target = hop.config.endpoint.to_string();
    let tcp = timeout(
        hop.config.connect_timeout,
        TcpStream::connect((hop.config.endpoint.host(), hop.config.endpoint.port())),
    )
    .await
    .map_err(|_| SshError::Timeout {
        target: target.clone(),
    })?
    .map_err(|error| match error.kind() {
        ErrorKind::ConnectionRefused => SshError::ConnectRefused {
            target: target.clone(),
        },
        _ => SshError::Unreachable {
            target: target.clone(),
        },
    })?;
    // Interactive traffic is small and latency-sensitive.
    if tcp.set_nodelay(true).is_err() {
        debug!(endpoint = %hop.config.endpoint, "TCP_NODELAY could not be set");
    }
    connect_over_stream(hop, tcp).await
}

async fn connect_over_stream<S>(hop: Hop, stream: S) -> Result<SshConnection, SshError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Hop {
        config,
        host_keys,
        secrets,
    } = hop;
    let ConnectConfig {
        endpoint,
        username,
        auth,
        connect_timeout,
        legacy_algorithms,
        keepalive,
        agent_forwarding,
    } = config;
    let target = endpoint.to_string();
    if legacy_algorithms {
        warn!(endpoint = %endpoint, "legacy SSH algorithms are enabled for this session");
    }

    let russh_config = Arc::new(client::Config {
        preferred: preferred(legacy_algorithms),
        keepalive_interval: (!keepalive.interval.is_zero()).then_some(keepalive.interval),
        keepalive_max: keepalive.max_misses,
        ..client::Config::default()
    });
    let negotiated = SharedNegotiated::default();
    let forward_enabled = agent_forwarding.is_some();
    let remote_forwards = RemoteForwardRegistry::default();
    let handler = Handler::new(
        endpoint.clone(),
        host_keys,
        Arc::clone(&negotiated),
        agent_forwarding,
        remote_forwards.clone(),
    );
    let mut handle = timeout(
        connect_timeout + HOST_KEY_PROMPT_TIMEOUT,
        client::connect_stream(russh_config, stream, handler),
    )
    .await
    .map_err(|_| SshError::Timeout {
        target: target.clone(),
    })?
    .map_err(|error| handshake_error(&error, &target, legacy_algorithms))?;

    Chain {
        handle: &mut handle,
        endpoint: &endpoint,
        username: &username,
        secrets: secrets.as_ref(),
    }
    .run(auth)
    .await?;
    Ok(SshConnection {
        handle: Arc::new(handle),
        jump_handles: Vec::new(),
        target,
        negotiated,
        agent_forwarding: forward_enabled,
        remote_forwards,
    })
}

fn handshake_error(error: &HandlerError, target: &str, legacy_enabled: bool) -> SshError {
    let target = target.to_owned();
    match error {
        HandlerError::HostKeyRejected => SshError::HostKeyRejected { target },
        HandlerError::HostKeyUnanswered => SshError::HostKeyUnanswered { target },
        HandlerError::HostKeyUnavailable => SshError::HostKeyUnavailable { target },
        HandlerError::Russh(russh::Error::NoCommonAlgo { .. }) => SshError::NoCommonAlgorithm {
            target,
            legacy_enabled,
        },
        HandlerError::Russh(russh::Error::IO(_)) => SshError::Unreachable { target },
        HandlerError::Russh(_) => SshError::Protocol { target },
    }
}

impl SshConnection {
    /// The cipher and key-exchange algorithm the connection negotiated, as the
    /// protocol names them. `None` only if the server never completed a key
    /// exchange, which an authenticated connection has.
    #[must_use]
    pub fn algorithms(&self) -> Option<Algorithms> {
        self.negotiated
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|negotiated| Algorithms {
                cipher: negotiated.cipher.clone(),
                kex: negotiated.kex.clone(),
            })
    }

    /// Whether the underlying SSH transport has already closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Run a health probe over the SSH connection within `limit`.
    pub async fn probe(&self, limit: Duration) -> bool {
        if self.handle.is_closed() {
            return false;
        }
        timeout(limit, self.handle.send_ping())
            .await
            .is_ok_and(|result| result.is_ok())
    }

    /// Start a local (`-L`) port forward riding on this SSH connection.
    ///
    /// # Errors
    /// Returns [`SshError::ForwardBindRefused`] if `bind_address` is not loopback or cannot be bound.
    pub async fn start_local_forward(
        &self,
        bind_address: &str,
        local_port: u16,
        remote_host: String,
        remote_port: u16,
        counters: ForwardCounters,
    ) -> Result<ForwardHandle, SshError> {
        start_local(
            Arc::clone(&self.handle),
            bind_address,
            local_port,
            remote_host,
            remote_port,
            counters,
        )
        .await
    }

    /// Start a remote (`-R`) port forward riding on this SSH connection.
    ///
    /// # Errors
    /// Returns [`SshError::ForwardRefused`] if the SSH server declines `tcpip-forward`.
    pub async fn start_remote_forward(
        &self,
        bind_address: &str,
        remote_port: u16,
        local_host: String,
        local_port: u16,
        counters: ForwardCounters,
    ) -> Result<ForwardHandle, SshError> {
        start_remote(
            Arc::clone(&self.handle),
            self.remote_forwards.clone(),
            bind_address,
            remote_port,
            local_host,
            local_port,
            counters,
        )
        .await
    }

    /// Start a dynamic (`-D`) SOCKS5 proxy riding on this SSH connection.
    ///
    /// # Errors
    /// Returns [`SshError::ForwardBindRefused`] if `bind_address` is not loopback or cannot be bound.
    pub async fn start_dynamic_forward(
        &self,
        bind_address: &str,
        local_port: u16,
        counters: ForwardCounters,
    ) -> Result<ForwardHandle, SshError> {
        start_dynamic(Arc::clone(&self.handle), bind_address, local_port, counters).await
    }

    /// Something that opens SFTP channels on this connection while another
    /// owner (the terminal's shell) keeps it (`docs/11` M2-T10).
    #[must_use]
    pub fn sftp_opener(&self) -> SftpOpener {
        SftpOpener::new(Arc::clone(&self.handle), self.target.clone())
    }

    /// Start SFTP on this connection and hand the connection to the client:
    /// closing the client disconnects it and its jump hops.
    ///
    /// # Errors
    ///
    /// Returns [`SshError::SftpUnavailable`] when the server refuses the
    /// channel or the `sftp` subsystem.
    pub async fn open_sftp(self) -> Result<SftpClient, SshError> {
        let Self {
            handle,
            jump_handles,
            target,
            ..
        } = self;
        match start_sftp(Arc::clone(&handle), Some(jump_handles.clone()), target).await {
            Ok(client) => Ok(client),
            Err(error) => {
                disconnect_all(handle, jump_handles).await;
                Err(error)
            }
        }
    }

    /// Politely disconnect this connection and any intermediate jump hops.
    pub async fn disconnect(self) {
        disconnect_all(self.handle, self.jump_handles).await;
    }

    /// Open a session channel, request a PTY and a shell, and start streaming.
    ///
    /// The returned [`ShellSession`] owns the connection.
    ///
    /// # Errors
    ///
    /// Returns [`SshError::ChannelRefused`] when the channel, PTY or shell
    /// request is refused or the connection drops meanwhile.
    pub async fn open_shell(self, pty: PtyRequest) -> Result<ShellSession, SshError> {
        self.open_shell_with_forwards(pty, Vec::new()).await
    }

    /// Like [`SshConnection::open_shell`], attaching per-session port forwards
    /// that live on this SSH connection and stop when the shell closes.
    ///
    /// # Errors
    ///
    /// Returns [`SshError::ChannelRefused`] when the channel, PTY or shell
    /// request is refused or the connection drops meanwhile.
    pub async fn open_shell_with_forwards(
        self,
        pty: PtyRequest,
        forwards: Vec<ForwardHandle>,
    ) -> Result<ShellSession, SshError> {
        let Self {
            handle,
            jump_handles,
            target,
            agent_forwarding,
            ..
        } = self;
        let refused = || SshError::ChannelRefused {
            target: target.clone(),
        };
        let mut channel = handle.channel_open_session().await.map_err(|_| refused())?;
        if agent_forwarding {
            if channel.agent_forward(true).await.is_ok() {
                if await_reply(&mut channel).await.is_none() {
                    warn!(endpoint = %target, "remote server declined SSH agent forwarding");
                }
            } else {
                warn!(endpoint = %target, "SSH agent forwarding request could not be sent");
            }
        }
        channel
            .request_pty(
                true,
                &pty.term,
                u32::from(pty.size.columns),
                u32::from(pty.size.rows),
                0,
                0,
                &[],
            )
            .await
            .map_err(|_| refused())?;
        await_reply(&mut channel).await.ok_or_else(refused)?;
        channel.request_shell(true).await.map_err(|_| refused())?;
        await_reply(&mut channel).await.ok_or_else(refused)?;
        Ok(ShellSession::start(
            handle,
            jump_handles,
            forwards,
            channel,
            target,
        ))
    }

    /// Run `command` on an exec channel and collect what it prints, then
    /// disconnect: the connection and its jump hops are spent.
    ///
    /// Stdout and stderr are kept together in arrival order, up to `limit`
    /// bytes; the rest is read and dropped so the command can finish.
    ///
    /// # Errors
    ///
    /// Returns [`SshError::ChannelRefused`] when the channel or the exec
    /// request is refused or the connection drops before the command ends.
    pub async fn exec(self, command: &str, limit: usize) -> Result<ExecOutput, SshError> {
        let Self {
            handle,
            jump_handles,
            target,
            ..
        } = self;
        let outcome = run_exec(&handle, command, limit, &target).await;
        disconnect_all(handle, jump_handles).await;
        outcome
    }
}

/// What a command run with [`SshConnection::exec`] printed and how it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecOutput {
    /// Stdout and stderr in arrival order, at most the requested limit.
    pub output: Vec<u8>,
    /// Whether output past the limit was dropped.
    pub truncated: bool,
    /// The command's exit status, when the server reported one.
    pub exit_status: Option<u32>,
}

async fn run_exec(
    handle: &Handle<Handler>,
    command: &str,
    limit: usize,
    target: &str,
) -> Result<ExecOutput, SshError> {
    let refused = || SshError::ChannelRefused {
        target: target.to_owned(),
    };
    let mut channel = handle.channel_open_session().await.map_err(|_| refused())?;
    channel
        .exec(true, command.as_bytes())
        .await
        .map_err(|_| refused())?;
    await_reply(&mut channel).await.ok_or_else(refused)?;
    let mut collected = ExecOutput {
        output: Vec::new(),
        truncated: false,
        exit_status: None,
    };
    while let Some(message) = channel.wait().await {
        match message {
            ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                let room = limit.saturating_sub(collected.output.len());
                collected.truncated |= data.len() > room;
                collected
                    .output
                    .extend_from_slice(&data[..data.len().min(room)]);
            }
            ChannelMsg::ExitStatus { exit_status } => collected.exit_status = Some(exit_status),
            ChannelMsg::Close => break,
            _ => {}
        }
    }
    Ok(collected)
}

/// Wait for the success or failure reply to a channel request.
pub(crate) async fn await_reply(channel: &mut Channel<Msg>) -> Option<()> {
    loop {
        match channel.wait().await? {
            ChannelMsg::Success => return Some(()),
            ChannelMsg::Failure => return None,
            _ => {}
        }
    }
}
