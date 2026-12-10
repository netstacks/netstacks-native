//! The `russh` client handler: host-key verification.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use nsn_backend::{HOST_KEY_PROMPT_TIMEOUT, HostKeyAnswer, HostKeyDecision};
use nsn_core::{HostKeyEndpoint, HostKeyFingerprint, PresentedHostKey};
use nsn_log::{debug, warn};
use russh::client::{self, ChannelOpenHandle, Msg, Session};
use russh::keys::{HashAlg, PublicKeyOrCertificate};
use russh::{Channel, ChannelOpenFailure, Names};

use crate::agent;
use crate::config::AgentLocation;
use crate::forward::{RemoteForwardRegistry, bridge_remote_target};
use crate::hooks::HostKeyHook;

/// Why the handler stopped the connection.
#[derive(Debug)]
pub(crate) enum HandlerError {
    /// A transport or protocol error from `russh`.
    Russh(russh::Error),
    /// The user declined, or the presented key cannot be trusted.
    HostKeyRejected,
    /// No answer arrived within the bound.
    HostKeyUnanswered,
    /// The trust store failed.
    HostKeyUnavailable,
}

impl From<russh::Error> for HandlerError {
    fn from(error: russh::Error) -> Self {
        Self::Russh(error)
    }
}

/// The cipher and key exchange a connection negotiated, shared with the
/// connection that owns the handler. A rekey replaces them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Negotiated {
    pub(crate) cipher: String,
    pub(crate) kex: String,
}

pub(crate) type SharedNegotiated = Arc<Mutex<Option<Negotiated>>>;

/// Verifies the server key through the caller's hook and optionally forwards
/// `auth-agent@openssh.com` channels to a configured local SSH agent.
pub(crate) struct Handler {
    endpoint: HostKeyEndpoint,
    hook: Arc<dyn HostKeyHook>,
    negotiated: SharedNegotiated,
    agent_forwarding: Option<AgentLocation>,
    remote_forwards: RemoteForwardRegistry,
}

impl Handler {
    pub(crate) fn new(
        endpoint: HostKeyEndpoint,
        hook: Arc<dyn HostKeyHook>,
        negotiated: SharedNegotiated,
        agent_forwarding: Option<AgentLocation>,
        remote_forwards: RemoteForwardRegistry,
    ) -> Self {
        Self {
            endpoint,
            hook,
            negotiated,
            agent_forwarding,
            remote_forwards,
        }
    }
}

impl client::Handler for Handler {
    type Error = HandlerError;

    fn kex_done(
        &mut self,
        _shared_secret: Option<&[u8]>,
        names: &Names,
        _session: &mut Session,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        // Only the names are kept; the shared secret is not touched.
        *self
            .negotiated
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Negotiated {
            cipher: names.cipher.as_ref().to_owned(),
            kex: names.kex.as_ref().to_owned(),
        });
        std::future::ready(Ok(()))
    }

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Certificates are never advertised, so only a plain key can arrive.
        let PublicKeyOrCertificate::PublicKey { key, .. } = server_public_key else {
            return Err(HandlerError::HostKeyRejected);
        };
        let public_key = key
            .to_bytes()
            .map_err(|_| HandlerError::HostKeyUnavailable)?;
        let presented = PresentedHostKey {
            key_type: key.algorithm().to_string(),
            public_key,
            fingerprint: HostKeyFingerprint::new(key.fingerprint(HashAlg::Sha256).to_string()),
        };
        let decision = self
            .hook
            .decide(self.endpoint.clone(), presented)
            .await
            .map_err(|_| HandlerError::HostKeyUnavailable)?;
        match decision {
            HostKeyDecision::Known => Ok(true),
            HostKeyDecision::Prompt(mut answers) => {
                match tokio::time::timeout(HOST_KEY_PROMPT_TIMEOUT, answers.recv()).await {
                    Ok(Some(HostKeyAnswer::Trust)) => Ok(true),
                    Ok(Some(HostKeyAnswer::Cancel) | None) => Err(HandlerError::HostKeyRejected),
                    Err(_) => Err(HandlerError::HostKeyUnanswered),
                }
            }
        }
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Some(location) = self.agent_forwarding.clone() else {
            debug!(endpoint = %self.endpoint, "refused unsolicited agent forwarding channel");
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        };
        let Ok(agent_client) = agent::connect(&location).await else {
            warn!(endpoint = %self.endpoint, "agent forwarding channel could not reach local SSH agent");
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut remote = channel.into_stream();
            let mut local = agent_client.into_inner();
            let _ = tokio::io::copy_bidirectional(&mut remote, &mut local).await;
        });
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Some(target) = self.remote_forwards.find(connected_address, connected_port) else {
            debug!(endpoint = %self.endpoint, "refused unsolicited forwarded-tcpip channel");
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(bridge_remote_target(channel, target));
        Ok(())
    }
}
