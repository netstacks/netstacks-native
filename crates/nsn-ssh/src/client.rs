//! Connection establishment: TCP, handshake, host-key check and authentication.

use std::io::ErrorKind;
use std::sync::{Arc, PoisonError};

use nsn_backend::HOST_KEY_PROMPT_TIMEOUT;
use nsn_log::{debug, warn};
use russh::client::{self, Handle};
use russh::{Channel, ChannelMsg, client::Msg};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::auth::Chain;
use crate::config::{ConnectConfig, PtyRequest, preferred};
use crate::error::SshError;
use crate::handler::{Handler, HandlerError, SharedNegotiated};
use crate::hooks::{HostKeyHook, SecretSource};
use crate::shell::ShellSession;

/// An authenticated SSH connection that has no channel yet.
pub struct SshConnection {
    handle: Handle<Handler>,
    target: String,
    negotiated: SharedNegotiated,
}

/// The algorithms a connection negotiated, named as the protocol names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Algorithms {
    /// The cipher that protects the traffic.
    pub cipher: String,
    /// The key-exchange algorithm that derived its keys.
    pub kex: String,
}

/// Connect, verify the host key through `host_keys` and authenticate.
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
    let ConnectConfig {
        endpoint,
        username,
        auth,
        connect_timeout,
        legacy_algorithms,
        keepalive,
    } = config;
    let target = endpoint.to_string();
    if legacy_algorithms {
        warn!(endpoint = %endpoint, "legacy SSH algorithms are enabled for this session");
    }

    let tcp = timeout(
        connect_timeout,
        TcpStream::connect((endpoint.host(), endpoint.port())),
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
        debug!(endpoint = %endpoint, "TCP_NODELAY could not be set");
    }

    let russh_config = Arc::new(client::Config {
        preferred: preferred(legacy_algorithms),
        keepalive_interval: (!keepalive.interval.is_zero()).then_some(keepalive.interval),
        keepalive_max: keepalive.max_misses,
        ..client::Config::default()
    });
    let negotiated = SharedNegotiated::default();
    let handler = Handler::new(endpoint.clone(), host_keys, Arc::clone(&negotiated));
    let mut handle = timeout(
        connect_timeout + HOST_KEY_PROMPT_TIMEOUT,
        client::connect_stream(russh_config, tcp, handler),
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
        target,
        negotiated,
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
        let Self { handle, target, .. } = self;
        let refused = || SshError::ChannelRefused {
            target: target.clone(),
        };
        let mut channel = handle.channel_open_session().await.map_err(|_| refused())?;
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
        Ok(ShellSession::start(handle, channel, target))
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
