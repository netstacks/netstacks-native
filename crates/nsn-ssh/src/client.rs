//! Connection establishment: TCP, handshake, host-key check and authentication.

use std::io::ErrorKind;
use std::sync::{Arc, PoisonError};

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
use crate::handler::{Handler, HandlerError, SharedNegotiated};
use crate::hooks::{HostKeyHook, SecretSource};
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
    handle: Handle<Handler>,
    /// Intermediate jump connections kept alive for the lifetime of this connection.
    jump_handles: Vec<Handle<Handler>>,
    target: String,
    negotiated: SharedNegotiated,
    agent_forwarding: bool,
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

async fn disconnect_all(active: Handle<Handler>, mut earlier: Vec<Handle<Handler>>) {
    earlier.push(active);
    disconnect_handles(earlier).await;
}

async fn disconnect_handles(handles: Vec<Handle<Handler>>) {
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
    let handler = Handler::new(
        endpoint.clone(),
        host_keys,
        Arc::clone(&negotiated),
        agent_forwarding,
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
        handle,
        jump_handles: Vec::new(),
        target,
        negotiated,
        agent_forwarding: forward_enabled,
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

    /// Open a session channel, request a PTY and a shell, and start streaming.
    ///
    /// The returned [`ShellSession`] owns the connection.
    ///
    /// # Errors
    ///
    /// Returns [`SshError::ChannelRefused`] when the channel, PTY or shell
    /// request is refused or the connection drops meanwhile.
    pub async fn open_shell(self, pty: PtyRequest) -> Result<ShellSession, SshError> {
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
        Ok(ShellSession::start(handle, jump_handles, channel, target))
    }
}

/// Wait for the success or failure reply to a channel request.
async fn await_reply(channel: &mut Channel<Msg>) -> Option<()> {
    loop {
        match channel.wait().await? {
            ChannelMsg::Success => return Some(()),
            ChannelMsg::Failure => return None,
            _ => {}
        }
    }
}
