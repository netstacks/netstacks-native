//! SSH sessions: the prompt adapters and the session task over `nsn-ssh`.
//!
//! Both adapters publish their prompt as a [`SessionEvent`] on the channel that
//! belongs to this one open and wait for the UI's answer on a channel inside the
//! prompt, so concurrent sessions cannot answer each other's prompts.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use nsn_backend::{
    ActiveForward, HOST_KEY_PROMPT_TIMEOUT, HopLabel, HostKeyDecision, HostKeyStore, SecretPrompt,
    SecretPromptKind, SessionCloseReason, SessionConnection, SessionEvent, SessionPrompt,
    TermInput, TermSignal,
};
use nsn_core::{
    BackendError, ConnectError, HostKeyEndpoint, PresentedHostKey, Secret, TermSize, Tunnel,
};
use nsn_log::{info, warn};
use nsn_ssh::{
    ConnectConfig, ForwardCounters, Hop, HostKeyHook, PtyRequest, SecretSource, ShellEvent,
    ShellSession, SshError, connect_chain,
};
use nsn_term::command_line::ECHO_TICK;
use nsn_term::guard::GuardMode;
use tokio::sync::{broadcast, mpsc};
use tokio::time::{MissedTickBehavior, interval};

use crate::files::SftpRegistry;
use crate::guard::{Guarded, Outcome};
use crate::host_keys::LocalHostKeys;
use crate::local_shell::signal_byte;
use crate::session::{SessionTask, window_size};
use crate::tunnels::{ActiveSessionTunnel, LocalTunnels, start_forward_on};

/// `TERM` requested for SSH sessions.
const TERM: &str = "xterm-256color";

/// Asks the host-key store, publishing any prompt on this session's channel.
pub(crate) struct SessionHostKeys {
    pub(crate) store: LocalHostKeys,
    pub(crate) events: broadcast::Sender<SessionEvent>,
    pub(crate) hop: Option<HopLabel>,
}

#[async_trait]
impl HostKeyHook for SessionHostKeys {
    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
    ) -> Result<HostKeyDecision, BackendError> {
        self.store
            .decide_for_hop(endpoint, presented, self.events.clone(), self.hop.clone())
            .await
    }
}

/// Supplies secrets to the authentication chain: a stored password first, then the user.
pub(crate) struct SessionSecrets {
    /// A password resolved from the vault inside the session task. Used once.
    stored: Mutex<Option<Secret<String>>>,
    events: broadcast::Sender<SessionEvent>,
}

impl SessionSecrets {
    pub(crate) fn new(
        stored: Option<Secret<String>>,
        events: broadcast::Sender<SessionEvent>,
    ) -> Self {
        Self {
            stored: Mutex::new(stored),
            events,
        }
    }
}

#[async_trait]
impl SecretSource for SessionSecrets {
    async fn secret(
        &self,
        kind: SecretPromptKind,
        message: &str,
        echo: bool,
    ) -> Option<Secret<String>> {
        if kind == SecretPromptKind::Password {
            let stored = self
                .stored
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if stored.is_some() {
                return stored;
            }
        }
        let (respond, mut answers) = mpsc::channel(1);
        let prompt = SecretPrompt {
            kind,
            message: message.to_owned(),
            echo,
            respond,
        };
        // Nobody to ask means no answer; the chain reports the authentication as cancelled.
        self.events
            .send(SessionEvent::Prompt(SessionPrompt::Secret(prompt)))
            .ok()?;
        tokio::time::timeout(HOST_KEY_PROMPT_TIMEOUT, answers.recv())
            .await
            .ok()
            .flatten()
    }
}

/// One prepared hop in an [`SshPlan`], with its own resolved credential and hop label.
pub(crate) struct PreparedHop {
    pub(crate) config: ConnectConfig,
    pub(crate) stored_password: Option<Secret<String>>,
    pub(crate) hop_label: Option<HopLabel>,
}

/// What the task needs to connect, with every hop's secret already resolved.
pub(crate) struct SshPlan {
    /// Ordered from outermost jump hop to final target hop (at least one element).
    pub(crate) hops: Vec<PreparedHop>,
    /// Intermediate jump hop display names in connection order, for Session details.
    pub(crate) jump_chain: Vec<String>,
    pub(crate) host_keys: LocalHostKeys,
    /// Enabled per-session port forwards to start on this session's own SSH connection.
    pub(crate) forwards: Vec<Tunnel>,
    /// Tunnel registry for publishing active session forwards to the Tunnels popover.
    pub(crate) tunnels: LocalTunnels,
    /// Session Guard for this session, when it is on and the flavour is one it knows.
    pub(crate) guard: Option<GuardMode>,
    /// The saved session this opens and where its connection is offered to the
    /// file browser while it is up (`docs/11` M2-T10).
    pub(crate) share: Option<(String, SftpRegistry)>,
    /// Send a wake carriage return this many milliseconds after the shell opens.
    pub(crate) wake_cr_ms: Option<u64>,
}

/// Connect, open a shell, and run it until it closes or the tab goes away.
#[allow(clippy::too_many_lines)]
pub(crate) async fn run(mut task: SessionTask, plan: SshPlan, size: TermSize) {
    let Some(final_hop) = plan.hops.last() else {
        task.complete(Err(ConnectError::InvalidTarget {
            target: "empty jump chain".to_owned(),
        }));
        return;
    };
    let target = final_hop.config.endpoint.to_string();
    let target_host = final_hop.config.endpoint.host().to_owned();
    let user = final_hop.config.username.clone();
    let guard = plan
        .guard
        .map(|mode| (final_hop.config.endpoint.host().to_owned(), mode));
    let jump_chain = plan.jump_chain;
    let forwards_spec = plan.forwards;
    let tunnels = plan.tunnels;
    let share = plan.share;
    let session_key = task.id.as_str().to_owned();
    let stats = Arc::clone(&task.stats);
    let hops: Vec<Hop> = plan
        .hops
        .into_iter()
        .map(|prepared| Hop {
            config: prepared.config,
            host_keys: Arc::new(SessionHostKeys {
                store: plan.host_keys.clone(),
                events: task.events.clone(),
                hop: prepared.hop_label,
            }),
            secrets: Arc::new(SessionSecrets::new(
                prepared.stored_password,
                task.events.clone(),
            )),
        })
        .collect();

    // Input typed while connecting is not replayed: the user has not seen the
    // device, and a password prompt must not receive stale keystrokes. The
    // latest size is kept, and a closed input channel cancels the connect.
    let latest = Mutex::new(size);
    let opened = {
        let connecting = async {
            let connection = connect_chain(hops).await?;
            let sftp = connection.sftp_opener();
            if let Some(algorithms) = connection.algorithms() {
                stats.set_connection(SessionConnection {
                    user: user.clone(),
                    cipher: algorithms.cipher,
                    kex: algorithms.kex,
                    jump_chain: jump_chain.clone(),
                });
            }
            let mut forward_handles = Vec::new();
            let mut active_stats = Vec::new();
            let mut active_tunnels = Vec::new();
            for fwd in &forwards_spec {
                let Ok(listen_port) = u16::try_from(fwd.listen_port) else {
                    continue;
                };
                let counters = ForwardCounters::default();
                match start_forward_on(&connection, fwd, listen_port, counters.clone()).await {
                    Ok(handle) => {
                        forward_handles.push(handle);
                        active_stats.push(ActiveForward {
                            name: fwd.name.clone(),
                            spec: fwd.spec(),
                        });
                        active_tunnels.push(ActiveSessionTunnel {
                            tunnel: fwd.clone(),
                            via_host: target_host.clone(),
                            connected_at: Instant::now(),
                            counters,
                        });
                    }
                    Err(error) => {
                        warn!(
                            code = nsn_core::UserFacing::code(&error),
                            "a per-session port forward could not start"
                        );
                    }
                }
            }
            let size = *latest.lock().unwrap_or_else(PoisonError::into_inner);
            let shell = connection
                .open_shell_with_forwards(pty(size), forward_handles)
                .await?;
            stats.set_forwards(active_stats);
            tunnels.register_session_forwards(session_key.clone(), active_tunnels);
            Ok::<_, SshError>((shell, size, sftp))
        };
        tokio::pin!(connecting);
        loop {
            tokio::select! {
                opened = &mut connecting => break opened.map_err(ConnectError::from),
                input = task.input.recv() => match input {
                    Some(TermInput::Resize(resized)) => {
                        *latest.lock().unwrap_or_else(PoisonError::into_inner) = resized;
                    }
                    Some(TermInput::Bytes(_)
                        | TermInput::Signal(_)
                        | TermInput::Break
                        | TermInput::MappedKey(_)) => {}
                    None => break Err(ConnectError::Cancelled { target: target.clone() }),
                },
            }
        }
    };
    let (mut shell, requested, sftp) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            tunnels.unregister_session_forwards(&session_key);
            info!(session = %task.id, code = error_code(&error), "SSH session did not open");
            task.complete(Err(error));
            return;
        }
    };
    let size = *latest.lock().unwrap_or_else(PoisonError::into_inner);
    info!(session = %task.id, endpoint = %target, "SSH session open");
    task.resize_model(size);
    if size != requested {
        // The tab was resized while connecting; tell the device.
        let _ = shell.resize(size).await;
    }
    let shared = share.map(|(saved, registry)| (registry.register(saved, sftp), registry));
    task.complete(Ok(()));
    task.publish(SessionEvent::Connected);
    if let Some(delay_ms) = plan.wake_cr_ms {
        // A console line shows nothing until it sees input; nudge it once.
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        let _ = shell.write(vec![b'\r']).await;
    }
    let reason = pump(&mut task, &mut shell, size, guard).await;
    if let Some((token, registry)) = shared {
        registry.unregister(token);
    }
    tunnels.unregister_session_forwards(&session_key);
    stats.set_forwards(Vec::new());
    task.publish(SessionEvent::Closed(reason));
}

fn error_code(error: &ConnectError) -> &'static str {
    nsn_core::UserFacing::code(error)
}

fn pty(size: TermSize) -> PtyRequest {
    PtyRequest {
        term: TERM.to_owned(),
        size,
    }
}

/// Move bytes between the shell and the model until the session ends.
async fn pump(
    task: &mut SessionTask,
    shell: &mut ShellSession,
    size: TermSize,
    guard: Option<(String, GuardMode)>,
) -> SessionCloseReason {
    let mut grid = window_size(size);
    // Session Guard, when it is on: between the keyboard and the device. Without
    // it the outcomes channel never yields and the ticker never runs.
    let (mut guard, mut outcomes) = match guard {
        Some((device, mode)) => {
            let (gate, outcomes) =
                Guarded::new(&device, mode, Arc::clone(&task.model), task.events.clone());
            (Some(gate), outcomes)
        }
        None => (None, mpsc::unbounded_channel().1),
    };
    let mut ticker = interval(ECHO_TICK);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let awaiting_echo = guard.as_ref().is_some_and(Guarded::is_awaiting_echo);
        tokio::select! {
            event = shell.recv() => match event {
                Some(ShellEvent::Output(bytes)) => {
                    let feed = task.feed(&bytes, grid);
                    for reply in feed.replies {
                        if shell.write(reply).await.is_err() {
                            break;
                        }
                    }
                    if let Some(gate) = &mut guard {
                        let outcome = gate.output(&bytes);
                        write_guarded(task, shell, outcome, &mut ticker).await;
                    }
                    if feed.exit {
                        shell.close().await;
                    }
                }
                Some(ShellEvent::Closed(reason)) => return reason,
                None => return SessionCloseReason::ConnectionLost,
            },
            decision = outcomes.recv(), if guard.is_some() => {
                if let (Some(gate), Some(decision)) = (&mut guard, decision) {
                    let outcome = gate.decide(decision);
                    write_guarded(task, shell, outcome, &mut ticker).await;
                }
            }
            _ = ticker.tick(), if awaiting_echo => {
                if let Some(gate) = &mut guard {
                    let outcome = gate.tick();
                    write_guarded(task, shell, outcome, &mut ticker).await;
                }
            }
            input = task.input.recv() => match input {
                Some(TermInput::Bytes(bytes)) => match &mut guard {
                    Some(gate) => {
                        let outcome = gate.input(&bytes);
                        write_guarded(task, shell, outcome, &mut ticker).await;
                    }
                    None => send(task, shell, bytes).await,
                },
                Some(TermInput::Resize(size)) => {
                    grid = window_size(size);
                    task.resize_model(size);
                    // A failed resize means the session is ending; its close arrives as an event.
                    let _ = shell.resize(size).await;
                }
                Some(TermInput::Signal(signal)) => {
                    if let Some(byte) = signal_byte(signal) {
                        let _ = shell.write(vec![byte]).await;
                    } else if signal == TermSignal::Break {
                        // RFC 4335 break needs a channel request that russh does
                        // not expose (docs/11 M2-T6); the UI hides Send Break for
                        // SSH tabs, so this is only reached defensively.
                        warn!(session = %task.id, "SSH break is not supported");
                    }
                }
                // SSH has no break line; a requested break does nothing.
                Some(TermInput::Break | TermInput::MappedKey(_)) => {}
                None => {
                    shell.close().await;
                    return SessionCloseReason::UserClosed;
                }
            },
        }
    }
}

/// Write input bytes to the device and count them.
async fn send(task: &SessionTask, shell: &mut ShellSession, bytes: Vec<u8>) {
    task.stats.record_sent(bytes.len());
    if let Err(error) = shell.write(bytes).await {
        warn!(session = %task.id, code = nsn_core::UserFacing::code(&error), "input could not be sent");
    }
}

/// Carry out what Session Guard decided: write the bytes it let through, and
/// start the echo ticker afresh when an Enter began to wait.
async fn write_guarded(
    task: &SessionTask,
    shell: &mut ShellSession,
    outcome: Outcome,
    ticker: &mut tokio::time::Interval,
) {
    if outcome.awaiting_echo {
        ticker.reset();
    }
    for bytes in outcome.writes {
        send(task, shell, bytes).await;
    }
}
