//! `TerminalService` for the local backend: SSH and the local shell.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use nsn_backend::{SessionCloseReason, SessionEvent, TerminalHandle, TerminalService, WakeHub};
use nsn_core::{
    BackendError, BackendIdentity, ConnectError, ConnectTarget, CredentialKind, CredentialProfile,
    CredentialRef, HostKeyEndpoint, Osc52Policy as CorePolicy, SessionId, SessionProtocol,
    TermSize,
};
use nsn_log::{Instrument, warn};
use nsn_ssh::{AgentLocation, AuthMethod, ConnectConfig, Keepalive};
use nsn_term::guard::GuardMode;
use nsn_term::{CliFlavour, LocalShellOptions, Osc52Policy, Shell};

use crate::catalog::LocalCatalog;
use crate::credentials::LocalCredentials;
use crate::db::{Db, correlation_id};
use crate::host_keys::LocalHostKeys;
use crate::local_shell;
use crate::session::{DEFAULT_SCROLLBACK, SessionTask};
use crate::ssh::{self, SshPlan};

/// Unanswered keepalives tolerated before an SSH session is closed.
const KEEPALIVE_MISSES: usize = 3;
/// The settings Session Guard reads when a session opens.
const GUARD_PREFIX: &str = "guard.";
const GUARD_ENABLED: &str = "guard.enabled";
const GUARD_MODE: &str = "guard.mode";

/// An SSH target with every default applied.
struct SshTarget {
    host: String,
    port: u16,
    user: Option<String>,
    credential: Option<CredentialRef>,
    legacy_algorithms: bool,
    keepalive: Option<Duration>,
    scrollback: usize,
    osc52: CorePolicy,
    /// Session Guard for this session, when it is on and the CLI flavour is one it knows.
    guard: Option<GuardMode>,
}

/// Opens interactive sessions for the local backend.
pub(crate) struct LocalTerminals {
    db: Db,
    catalog: LocalCatalog,
    credentials: LocalCredentials,
    host_keys: LocalHostKeys,
    wake: Arc<WakeHub>,
    local_shell: Option<Shell>,
    next_id: AtomicU64,
}

impl LocalTerminals {
    pub(crate) fn new(
        db: Db,
        catalog: LocalCatalog,
        credentials: LocalCredentials,
        host_keys: LocalHostKeys,
        wake: Arc<WakeHub>,
        local_shell: Option<Shell>,
    ) -> Self {
        Self {
            db,
            catalog,
            credentials,
            host_keys,
            wake,
            local_shell,
            next_id: AtomicU64::new(1),
        }
    }

    fn next_session(&self) -> SessionId {
        SessionId::new(format!(
            "local-{}",
            self.next_id.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn open_local_shell(
        &self,
        size: TermSize,
        osc52: CorePolicy,
    ) -> Result<TerminalHandle, ConnectError> {
        let (task, handle) = SessionTask::new(
            self.next_session(),
            size,
            DEFAULT_SCROLLBACK,
            Arc::clone(&self.wake),
        );
        task.set_osc52(term_policy(osc52));
        let options: LocalShellOptions =
            nsn_term::local_shell::LocalShell::options(self.local_shell.clone());
        local_shell::start(task, options, size).map_err(|error| {
            let correlation_id = correlation_id();
            warn!(correlation_id = %correlation_id, error = %error, "the local-shell worker thread could not start");
            ConnectError::Internal {
                target: "local shell".to_owned(),
                correlation_id,
            }
        })?;
        Ok(handle)
    }

    fn open_ssh(&self, target: SshTarget, size: TermSize) -> Result<TerminalHandle, ConnectError> {
        let label = format!("{}:{}", target.host.to_lowercase(), target.port);
        if target.host.trim().is_empty() || target.port == 0 {
            return Err(ConnectError::InvalidTarget { target: label });
        }
        let (task, handle) = SessionTask::new(
            self.next_session(),
            size,
            target.scrollback,
            Arc::clone(&self.wake),
        );
        task.set_osc52(term_policy(target.osc52));
        let events = task.events.clone();
        let span = nsn_log::span!(session = %task.id, endpoint = %label, "ssh_session");
        let credentials = self.credentials.clone();
        let host_keys = self.host_keys.clone();
        // Resolving the credential happens inside the session task: it may wait
        // on the vault, and a locked vault is reported through `completion`.
        let session = async move {
            let mut task = task;
            match prepare(&credentials, host_keys, target, &label).await {
                Ok(plan) => ssh::run(task, plan, size).await,
                Err(error) => task.complete(Err(error)),
            }
        };
        let running = tokio::spawn(session.instrument(span));
        tokio::spawn(async move {
            if let Err(error) = running.await
                && error.is_panic()
            {
                let correlation_id = correlation_id();
                warn!(correlation_id = %correlation_id, "an SSH session task panicked");
                let _ = events.send(SessionEvent::Closed(SessionCloseReason::Internal {
                    correlation_id,
                }));
            }
        });
        Ok(handle)
    }

    /// Whether Session Guard runs for a new session, and how: the settings `guard.enabled`
    /// and `guard.mode`, read when the session opens (so a change applies to new sessions),
    /// and only for the one flavour the predicate understands (`docs/11` M2-T2).
    async fn guard_mode(&self, flavour: CliFlavour) -> Option<GuardMode> {
        if flavour != CliFlavour::CiscoIos {
            return None;
        }
        let stored = self
            .db
            .run("reading the Session Guard settings", |store| {
                Ok(store
                    .settings()
                    .list()?
                    .into_iter()
                    .filter(|setting| setting.key.starts_with(GUARD_PREFIX))
                    .map(|setting| (setting.key, setting.value))
                    .collect::<Vec<_>>())
            })
            .await
            .unwrap_or_default();
        let value = |key: &str| {
            stored
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        (value(GUARD_ENABLED) == Some("true")).then(|| {
            value(GUARD_MODE)
                .and_then(GuardMode::from_id)
                .unwrap_or(GuardMode::DryRun)
        })
    }

    /// Resolve a saved definition into the target it opens.
    async fn resolve_saved(&self, id: &str) -> Result<Resolved, ConnectError> {
        let session_id = id.to_owned();
        let saved = self
            .db
            .run("loading the saved session", move |store| {
                store.saved_sessions().get(&session_id)
            })
            .await
            .map_err(|error| internal(&error))?
            .ok_or_else(|| ConnectError::InvalidTarget {
                target: "saved session".to_owned(),
            })?;
        if let Err(error) = self.catalog.record_recent(id).await {
            // A missing recent is not worth refusing a connection for.
            warn!(
                code = nsn_core::UserFacing::code(&error),
                "the recent session could not be recorded"
            );
        }
        let scrollback = usize::try_from(saved.scrollback_lines)
            .ok()
            .filter(|lines| *lines > 0)
            .unwrap_or(DEFAULT_SCROLLBACK);
        match saved.protocol {
            SessionProtocol::Local => Ok(Resolved::LocalShell(saved.osc52_policy)),
            SessionProtocol::Ssh => {
                let port = saved.port.unwrap_or(22);
                Ok(Resolved::Ssh(SshTarget {
                    host: saved.host.unwrap_or_default(),
                    user: None,
                    port: u16::try_from(port).map_err(|_| ConnectError::InvalidTarget {
                        target: "saved session port".to_owned(),
                    })?,
                    credential: saved.credential_profile_id.map(CredentialRef::from),
                    legacy_algorithms: saved.legacy_algorithms,
                    keepalive: saved
                        .keepalive_seconds
                        .and_then(|seconds| u64::try_from(seconds).ok())
                        .filter(|seconds| *seconds > 0)
                        .map(Duration::from_secs),
                    scrollback,
                    osc52: saved.osc52_policy,
                    guard: self
                        .guard_mode(CliFlavour::from_id(saved.cli_flavour.as_deref()))
                        .await,
                }))
            }
            SessionProtocol::Telnet | SessionProtocol::Serial | SessionProtocol::Console => {
                Err(unsupported(saved.protocol))
            }
        }
    }
}

enum Resolved {
    LocalShell(CorePolicy),
    Ssh(SshTarget),
}

/// The terminal model's spelling of a saved OSC 52 policy.
const fn term_policy(policy: CorePolicy) -> Osc52Policy {
    match policy {
        CorePolicy::Disabled => Osc52Policy::Disabled,
        CorePolicy::OnlyCopy => Osc52Policy::OnlyCopy,
    }
}

fn unsupported(protocol: SessionProtocol) -> ConnectError {
    ConnectError::InvalidTarget {
        target: format!("{protocol:?} sessions are not available yet").to_lowercase(),
    }
}

fn internal(error: &BackendError) -> ConnectError {
    let correlation_id = correlation_id();
    warn!(code = nsn_core::UserFacing::code(error), correlation_id = %correlation_id, "opening a session failed");
    ConnectError::Internal {
        target: "session".to_owned(),
        correlation_id,
    }
}

/// The login name used when neither a credential profile nor the target names one, as OpenSSH does.
fn os_user() -> Option<String> {
    ["USER", "USERNAME"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok())
        .filter(|user| !user.is_empty())
}

/// Resolve the credential and build the connection configuration.
async fn prepare(
    credentials: &LocalCredentials,
    host_keys: LocalHostKeys,
    target: SshTarget,
    label: &str,
) -> Result<SshPlan, ConnectError> {
    let endpoint = HostKeyEndpoint::new(target.host, target.port);
    let profile = match &target.credential {
        Some(reference) => Some(
            credentials
                .profile(reference.as_str())
                .await
                .map_err(|error| credential_error(&error, label))?
                .ok_or_else(|| ConnectError::InvalidTarget {
                    target: "credential profile".to_owned(),
                })?,
        ),
        None => None,
    };
    let username = profile
        .as_ref()
        .and_then(|profile| profile.username.clone())
        .or(target.user)
        .filter(|user| !user.is_empty())
        .or_else(os_user)
        .ok_or_else(|| ConnectError::InvalidTarget {
            target: format!("{label} (no user name)"),
        })?;
    let (auth, stored_password) = match &profile {
        None => (
            vec![
                AuthMethod::Agent(AgentLocation::Default),
                AuthMethod::KeyboardInteractive,
                AuthMethod::Password,
            ],
            None,
        ),
        Some(profile) => authentication(credentials, profile, label).await?,
    };
    let mut config = ConnectConfig::new(endpoint, username, auth);
    config.legacy_algorithms = target.legacy_algorithms;
    if let Some(interval) = target.keepalive {
        config.keepalive = Keepalive {
            interval,
            max_misses: KEEPALIVE_MISSES,
        };
    }
    Ok(SshPlan {
        config,
        host_keys,
        stored_password,
        guard: target.guard,
    })
}

async fn authentication(
    credentials: &LocalCredentials,
    profile: &CredentialProfile,
    label: &str,
) -> Result<(Vec<AuthMethod>, Option<nsn_core::Secret<String>>), ConnectError> {
    match profile.kind {
        CredentialKind::Password => {
            let stored = if profile.vault_record_id.is_some() {
                Some(
                    credentials
                        .secret_text(profile)
                        .await
                        .map_err(|error| credential_error(&error, label))?,
                )
            } else {
                None
            };
            Ok((
                vec![AuthMethod::Password, AuthMethod::KeyboardInteractive],
                stored,
            ))
        }
        CredentialKind::Key => {
            let key = credentials
                .secret_bytes(profile)
                .await
                .map_err(|error| credential_error(&error, label))?;
            Ok((vec![AuthMethod::PrivateKey { key }], None))
        }
        CredentialKind::Agent => Ok((vec![AuthMethod::Agent(AgentLocation::Default)], None)),
        CredentialKind::Certificate => Err(ConnectError::InvalidTarget {
            target: "certificate credentials are not available yet".to_owned(),
        }),
    }
}

fn credential_error(error: &BackendError, label: &str) -> ConnectError {
    match error {
        BackendError::VaultLocked => ConnectError::VaultLocked {
            target: label.to_owned(),
        },
        BackendError::NotFound { resource } => ConnectError::InvalidTarget {
            target: resource.clone(),
        },
        other => internal(other),
    }
}

#[async_trait]
impl TerminalService for LocalTerminals {
    async fn open(
        &self,
        target: ConnectTarget,
        size: TermSize,
    ) -> Result<TerminalHandle, ConnectError> {
        if *target.backend() != BackendIdentity::Local {
            return Err(ConnectError::InvalidTarget {
                target: "a target of another backend".to_owned(),
            });
        }
        match target {
            ConnectTarget::LocalShell { .. } => self.open_local_shell(size, CorePolicy::Disabled),
            ConnectTarget::Ssh {
                host,
                port,
                user,
                credential,
                ..
            } => {
                let credential_id = credential
                    .as_ref()
                    .map(|credential| credential.as_str().to_owned());
                let handle = self.open_ssh(
                    SshTarget {
                        host: host.clone(),
                        port,
                        user: user.clone(),
                        credential,
                        legacy_algorithms: false,
                        keepalive: None,
                        scrollback: DEFAULT_SCROLLBACK,
                        osc52: CorePolicy::Disabled,
                        // A direct connection has no declared flavour.
                        guard: None,
                    },
                    size,
                )?;
                if let Err(error) = self
                    .catalog
                    .record_recent_direct(&host, port, user.as_deref(), credential_id.as_deref())
                    .await
                {
                    // A missing recent is not worth refusing a connection for.
                    warn!(
                        code = nsn_core::UserFacing::code(&error),
                        "the recent connection could not be recorded"
                    );
                }
                Ok(handle)
            }
            ConnectTarget::Saved { id, .. } => match self.resolve_saved(&id).await? {
                Resolved::LocalShell(osc52) => self.open_local_shell(size, osc52),
                Resolved::Ssh(ssh) => self.open_ssh(ssh, size),
            },
            ConnectTarget::Telnet { .. } => Err(unsupported(SessionProtocol::Telnet)),
            ConnectTarget::Serial { .. } => Err(unsupported(SessionProtocol::Serial)),
            ConnectTarget::Console { .. } => Err(unsupported(SessionProtocol::Console)),
        }
    }
}
