//! Broadcast Command (`docs/11` M2-T12): one command on many saved sessions.
//!
//! Each SSH target logs in on its own connection exactly as a terminal tab
//! would (its credential profile, jump chain and stored password, resolved
//! here in the runtime) and runs the command on an exec channel, at most
//! [`MAX_CONCURRENT`] at once. Nothing is ever asked of the user: a host key
//! that is not already trusted, or a secret that is not stored, ends that
//! target as an error. Telnet, serial, console and local-shell sessions have no
//! exec channel and are reported as excluded; Session Guard in Enforce mode
//! holds a target before anything is sent to it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use nsn_backend::{BulkExec, HopLabel, HostKeyDecision, HostKeyStore, SessionEvent};
use nsn_core::{
    BULK_OUTPUT_LIMIT, BackendError, BulkEvent, BulkOutcome, BulkRequest, BulkResult, ConnectError,
    HostKeyEndpoint, PresentedHostKey, SavedSession, SessionProtocol, UserFacing,
};
use nsn_log::info;
use nsn_ssh::{ExecOutput, Hop, HostKeyHook, connect_chain};
use nsn_term::CliFlavour;
use nsn_term::guard::GuardMode;
use tokio::sync::{Semaphore, broadcast, mpsc};

use crate::guard::static_hold;
use crate::host_keys::LocalHostKeys;
use crate::ssh::SessionSecrets;
use crate::terminals::LocalTerminals;

/// Most targets that connect and run at once.
const MAX_CONCURRENT: usize = 10;

/// The local backend's Broadcast Command.
pub(crate) struct LocalBulkExec {
    terminals: Arc<LocalTerminals>,
}

impl LocalBulkExec {
    pub(crate) const fn new(terminals: Arc<LocalTerminals>) -> Self {
        Self { terminals }
    }
}

#[async_trait]
impl BulkExec for LocalBulkExec {
    async fn run(&self, request: BulkRequest) -> Result<mpsc::Receiver<BulkEvent>, BackendError> {
        if request.command.trim().is_empty() {
            return Err(BackendError::InvalidInput {
                field: "command".to_owned(),
            });
        }
        if request.sessions.is_empty() {
            return Err(BackendError::InvalidInput {
                field: "sessions".to_owned(),
            });
        }
        info!(
            targets = request.sessions.len(),
            timeout_secs = request.timeout.as_secs(),
            "Broadcast Command started"
        );
        // Each target sends exactly one event, so this never blocks a sender.
        let (events, receiver) = mpsc::channel(request.sessions.len());
        let permits = Arc::new(Semaphore::new(MAX_CONCURRENT));
        for session in request.sessions {
            let job = Job {
                terminals: Arc::clone(&self.terminals),
                permits: Arc::clone(&permits),
                session,
                command: request.command.clone(),
                timeout: request.timeout,
            };
            let events = events.clone();
            tokio::spawn(async move {
                // The receiver went away: nobody wants this target any more.
                let event = tokio::select! {
                    () = events.closed() => return,
                    event = job.run() => event,
                };
                let _ = events.send(event).await;
            });
        }
        Ok(receiver)
    }
}

/// One target's work.
struct Job {
    terminals: Arc<LocalTerminals>,
    permits: Arc<Semaphore>,
    session: String,
    command: String,
    timeout: Duration,
}

impl Job {
    async fn run(self) -> BulkEvent {
        let started = Instant::now();
        let saved = match self.terminals.saved_session(&self.session).await {
            Ok(saved) => saved,
            Err(error) => {
                let name = self.session.clone();
                return finished(&self.session, name, String::new(), failure(&error), started);
            }
        };
        if let Some(reason) = excluded(saved.protocol) {
            return BulkEvent::Excluded {
                session_id: saved.id,
                name: saved.name,
                reason: reason.to_owned(),
            };
        }
        let flavour = CliFlavour::from_id(saved.cli_flavour.as_deref());
        if self.terminals.guard_mode(flavour).await == Some(GuardMode::Enforce)
            && let Some(reason) = static_hold(&self.command, &saved.name)
        {
            return BulkEvent::Held {
                session_id: saved.id,
                name: saved.name,
                reason,
            };
        }
        let (id, name, host) = (
            saved.id.clone(),
            saved.name.clone(),
            saved.host.clone().unwrap_or_default(),
        );
        // The semaphore is never closed, so waiting for a permit cannot fail.
        let _permit = self.permits.acquire().await;
        let started = Instant::now();
        let ran = tokio::time::timeout(self.timeout, self.connect_and_run(saved)).await;
        let (outcome, output, truncated) = match ran {
            Err(_) => (BulkOutcome::Timeout, String::new(), false),
            Ok(Err(error)) => (failure(&error), String::new(), false),
            Ok(Ok(done)) => (
                BulkOutcome::Success,
                String::from_utf8_lossy(&done.output).into_owned(),
                done.truncated,
            ),
        };
        let mut event = finished(&id, name, host, outcome, started);
        if let BulkEvent::Finished(result) = &mut event {
            result.output = output;
            result.truncated = truncated;
        }
        event
    }

    async fn connect_and_run(&self, saved: SavedSession) -> Result<ExecOutput, ConnectError> {
        let plan = self.terminals.bulk_plan(saved).await?;
        // Nobody listens, so a prompt can never be asked: it ends the target.
        let (silent, _) = broadcast::channel::<SessionEvent>(1);
        let hops = plan
            .hops
            .into_iter()
            .map(|prepared| Hop {
                config: prepared.config,
                host_keys: Arc::new(TrustedOnly {
                    store: plan.host_keys.clone(),
                    silent: silent.clone(),
                    hop: prepared.hop_label,
                }),
                secrets: Arc::new(SessionSecrets::new(
                    prepared.stored_password,
                    silent.clone(),
                )),
            })
            .collect();
        let connection = connect_chain(hops).await.map_err(ConnectError::from)?;
        connection
            .exec(&self.command, BULK_OUTPUT_LIMIT)
            .await
            .map_err(ConnectError::from)
    }
}

/// Why a protocol cannot take a command, or `None` for SSH.
const fn excluded(protocol: SessionProtocol) -> Option<&'static str> {
    match protocol {
        SessionProtocol::Ssh => None,
        SessionProtocol::Telnet => Some("Telnet has no exec channel"),
        SessionProtocol::Serial => Some("serial has no exec channel"),
        SessionProtocol::Console => Some("console has no exec channel"),
        SessionProtocol::Local => Some("a local shell is not a device"),
    }
}

fn finished(
    session_id: &str,
    name: String,
    host: String,
    outcome: BulkOutcome,
    started: Instant,
) -> BulkEvent {
    BulkEvent::Finished(BulkResult {
        session_id: session_id.to_owned(),
        name,
        host,
        outcome,
        output: String::new(),
        truncated: false,
        elapsed: started.elapsed(),
    })
}

/// How a failed login or run reads in the results: a refused login on its own,
/// everything else as the error a terminal would show.
fn failure(error: &ConnectError) -> BulkOutcome {
    match error {
        ConnectError::AuthenticationRejected { .. }
        | ConnectError::Cancelled { .. }
        | ConnectError::CertificateInvalid { .. }
        | ConnectError::CertificateExpired { .. }
        | ConnectError::CertificateRejected { .. } => BulkOutcome::AuthFailed,
        other => BulkOutcome::Error(format!("{}: {}", other.title(), other.detail())),
    }
}

/// A host-key hook that trusts only what the store already trusts. An unknown
/// or changed key would need a prompt; with nobody to ask, the key is refused
/// and nothing is stored.
struct TrustedOnly {
    store: LocalHostKeys,
    silent: broadcast::Sender<SessionEvent>,
    hop: Option<HopLabel>,
}

#[async_trait]
impl HostKeyHook for TrustedOnly {
    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
    ) -> Result<HostKeyDecision, BackendError> {
        let decided = self
            .store
            .decide_for_hop(endpoint, presented, self.silent.clone(), self.hop.clone())
            .await;
        Ok(decided.unwrap_or_else(|_| {
            // An answer channel whose sender is gone reads as "not trusted".
            let (_, refused) = mpsc::channel(1);
            HostKeyDecision::Prompt(refused)
        }))
    }
}
