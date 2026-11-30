//! SSH sessions: the prompt adapters and the session task over `nsn-ssh`.
//!
//! Both adapters publish their prompt as a [`SessionEvent`] on the channel that
//! belongs to this one open and wait for the UI's answer on a channel inside the
//! prompt, so concurrent sessions cannot answer each other's prompts.

use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use nsn_backend::{
    HOST_KEY_PROMPT_TIMEOUT, HostKeyDecision, HostKeyStore, SecretPrompt, SecretPromptKind,
    SessionCloseReason, SessionConnection, SessionEvent, SessionPrompt, TermInput,
};
use nsn_core::{BackendError, ConnectError, HostKeyEndpoint, PresentedHostKey, Secret, TermSize};
use nsn_log::{info, warn};
use nsn_ssh::{
    ConnectConfig, HostKeyHook, PtyRequest, SecretSource, ShellEvent, ShellSession, SshError,
    connect,
};
use tokio::sync::{broadcast, mpsc};

use crate::host_keys::LocalHostKeys;
use crate::local_shell::signal_byte;
use crate::session::{SessionTask, window_size};

/// `TERM` requested for SSH sessions.
const TERM: &str = "xterm-256color";

/// Asks the host-key store, publishing any prompt on this session's channel.
pub(crate) struct SessionHostKeys {
    pub(crate) store: LocalHostKeys,
    pub(crate) events: broadcast::Sender<SessionEvent>,
}

#[async_trait]
impl HostKeyHook for SessionHostKeys {
    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
    ) -> Result<HostKeyDecision, BackendError> {
        self.store
            .decide(endpoint, presented, self.events.clone())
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

/// What the task needs to connect, with every secret already resolved.
pub(crate) struct SshPlan {
    pub(crate) config: ConnectConfig,
    pub(crate) host_keys: LocalHostKeys,
    pub(crate) stored_password: Option<Secret<String>>,
}

/// Connect, open a shell, and run it until it closes or the tab goes away.
pub(crate) async fn run(mut task: SessionTask, plan: SshPlan, size: TermSize) {
    let target = plan.config.endpoint.to_string();
    let user = plan.config.username.clone();
    let stats = Arc::clone(&task.stats);
    let hook = Arc::new(SessionHostKeys {
        store: plan.host_keys,
        events: task.events.clone(),
    });
    let secrets = Arc::new(SessionSecrets::new(
        plan.stored_password,
        task.events.clone(),
    ));

    // Input typed while connecting is not replayed: the user has not seen the
    // device, and a password prompt must not receive stale keystrokes. The
    // latest size is kept, and a closed input channel cancels the connect.
    let latest = Mutex::new(size);
    let opened = {
        let connecting = async {
            let connection = connect(plan.config, hook, secrets).await?;
            if let Some(algorithms) = connection.algorithms() {
                stats.set_connection(SessionConnection {
                    user: user.clone(),
                    cipher: algorithms.cipher,
                    kex: algorithms.kex,
                });
            }
            let size = *latest.lock().unwrap_or_else(PoisonError::into_inner);
            let shell = connection.open_shell(pty(size)).await?;
            Ok::<_, SshError>((shell, size))
        };
        tokio::pin!(connecting);
        loop {
            tokio::select! {
                opened = &mut connecting => break opened.map_err(ConnectError::from),
                input = task.input.recv() => match input {
                    Some(TermInput::Resize(resized)) => {
                        *latest.lock().unwrap_or_else(PoisonError::into_inner) = resized;
                    }
                    Some(TermInput::Bytes(_) | TermInput::Signal(_)) => {}
                    None => break Err(ConnectError::Cancelled { target: target.clone() }),
                },
            }
        }
    };
    let (mut shell, requested) = match opened {
        Ok(opened) => opened,
        Err(error) => {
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
    task.complete(Ok(()));
    task.publish(SessionEvent::Connected);
    let reason = pump(&mut task, &mut shell, size).await;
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
) -> SessionCloseReason {
    let mut grid = window_size(size);
    loop {
        tokio::select! {
            event = shell.recv() => match event {
                Some(ShellEvent::Output(bytes)) => {
                    let feed = task.feed(&bytes, grid);
                    for reply in feed.replies {
                        if shell.write(reply).await.is_err() {
                            break;
                        }
                    }
                    if feed.exit {
                        shell.close().await;
                    }
                }
                Some(ShellEvent::Closed(reason)) => return reason,
                None => return SessionCloseReason::ConnectionLost,
            },
            input = task.input.recv() => match input {
                Some(TermInput::Bytes(bytes)) => {
                    task.stats.record_sent(bytes.len());
                    if let Err(error) = shell.write(bytes).await {
                        warn!(session = %task.id, code = nsn_core::UserFacing::code(&error), "input could not be sent");
                    }
                }
                Some(TermInput::Resize(size)) => {
                    grid = window_size(size);
                    task.resize_model(size);
                    // A failed resize means the session is ending; its close arrives as an event.
                    let _ = shell.resize(size).await;
                }
                Some(TermInput::Signal(signal)) => {
                    let _ = shell.write(vec![signal_byte(signal)]).await;
                }
                None => {
                    shell.close().await;
                    return SessionCloseReason::UserClosed;
                }
            },
        }
    }
}
