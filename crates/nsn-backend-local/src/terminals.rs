//! `TerminalService` for the local backend: SSH and the local shell.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use nsn_backend::{
    HopLabel, SessionCloseReason, SessionEvent, TerminalHandle, TerminalService, WakeHub,
};
use nsn_core::{
    BackendError, BackendIdentity, ConnectError, ConnectTarget, ConsoleTransport, CredentialKind,
    CredentialProfile, CredentialRef, HostKeyEndpoint, Osc52Policy as CorePolicy, ProfileSettings,
    SavedSession, SessionId, SessionProtocol, TermSize,
};
use nsn_log::{Instrument, warn};
use nsn_ssh::{AgentLocation, AuthMethod, ConnectConfig, Keepalive};
use nsn_term::guard::GuardMode;
use nsn_term::{CliFlavour, LocalShellOptions, Osc52Policy, Shell};

use crate::catalog::LocalCatalog;
use crate::credentials::LocalCredentials;
use crate::db::{Db, correlation_id};
use crate::files::SftpRegistry;
use crate::host_keys::LocalHostKeys;
use crate::jump::{JumpRef, resolve_chain};
use crate::local_shell;
use crate::mapped_keys::LocalMappedKeys;
use crate::recordings::RecordingHub;
use crate::serial;
use crate::session::{DEFAULT_SCROLLBACK, SessionTask};
use crate::session_log::SessionLogHub;
use crate::ssh::{self, PreparedHop, SshPlan};
use crate::telnet;
use crate::tunnels::LocalTunnels;

use nsn_serial::SerialSettings;

/// Unanswered keepalives tolerated before an SSH session is closed.
const KEEPALIVE_MISSES: usize = 3;
/// The settings Session Guard reads when a session opens.
const GUARD_PREFIX: &str = "guard.";
const GUARD_ENABLED: &str = "guard.enabled";
const GUARD_MODE: &str = "guard.mode";

/// The settings-table keys of the application values a session falls back to.
const SCROLLBACK_KEY: &str = "terminal.scrollback";
const KEEPALIVE_KEY: &str = "ssh.keepalive_seconds";
const CONNECT_TIMEOUT_KEY: &str = "ssh.connect_timeout_seconds";
/// Seconds of idle time before a keepalive when nothing is set.
const DEFAULT_KEEPALIVE_SECONDS: i64 = 30;
/// Seconds allowed to open a connection when nothing is set.
const DEFAULT_CONNECT_TIMEOUT_SECONDS: i64 = 30;

/// The application settings a session's own and its profile's values fall back to.
#[derive(Clone, Copy)]
pub(crate) struct Defaults {
    pub(crate) scrollback: i64,
    pub(crate) keepalive_seconds: i64,
    pub(crate) connect_timeout_seconds: i64,
}

impl Defaults {
    /// Read the settings table; an absent or unreadable value is the default.
    pub(crate) fn read(store: &nsn_store::Store) -> Result<Self, nsn_store::StoreError> {
        let read = |key: &str, range: std::ops::RangeInclusive<i64>, default: i64| {
            Ok::<_, nsn_store::StoreError>(
                store
                    .settings()
                    .get(key)?
                    .and_then(|setting| setting.value.trim().parse::<i64>().ok())
                    .filter(|value| range.contains(value))
                    .unwrap_or(default),
            )
        };
        Ok(Self {
            scrollback: read(
                SCROLLBACK_KEY,
                1..=nsn_core::limits::SCROLLBACK.end().to_owned(),
                i64::try_from(DEFAULT_SCROLLBACK).unwrap_or(10_000),
            )?,
            keepalive_seconds: read(
                KEEPALIVE_KEY,
                nsn_core::limits::KEEPALIVE_SECONDS,
                DEFAULT_KEEPALIVE_SECONDS,
            )?,
            connect_timeout_seconds: read(
                CONNECT_TIMEOUT_KEY,
                nsn_core::limits::CONNECT_TIMEOUT_SECONDS,
                DEFAULT_CONNECT_TIMEOUT_SECONDS,
            )?,
        })
    }
}

/// How a session overrides its credential profile's default jump.
enum JumpOverride {
    Inherit,
    Direct,
    To(JumpRef),
}

/// An SSH target with every default applied.
struct SshTarget {
    name: String,
    host: String,
    port: u16,
    user: Option<String>,
    credential: Option<CredentialRef>,
    legacy_algorithms: bool,
    keepalive: Option<Duration>,
    connect_timeout: Duration,
    scrollback: usize,
    osc52: CorePolicy,
    /// Opt-in SSH agent forwarding for the target session.
    agent_forwarding: bool,
    /// Effective first jump hop (closest to the target), resolved from session or profile.
    jump_start: Option<JumpRef>,
    /// Saved session id, if this open came from a saved session (for cycle detection).
    origin_session_id: Option<String>,
    /// Application defaults used for intermediate jump hops as well.
    defaults: Defaults,
    /// Session Guard for this session, when it is on and the CLI flavour is one it knows.
    guard: Option<GuardMode>,
    /// Send a wake carriage return this many milliseconds after the shell opens.
    wake_cr_ms: Option<u64>,
}

/// A Telnet target with every default applied.
struct TelnetTarget {
    host: String,
    port: u16,
    credential: Option<CredentialRef>,
    /// Whether to log in at the device's prompts.
    auto_login: bool,
    connect_timeout: Duration,
    scrollback: usize,
    osc52: CorePolicy,
    /// Send a wake carriage return this many milliseconds after connect.
    wake_cr_ms: Option<u64>,
}

/// A console target through a terminal server, resolved from a saved session
/// or a direct open.
struct ConsoleTarget {
    transport: ConsoleTransport,
    host: String,
    port: u16,
    credential: Option<CredentialRef>,
    legacy_algorithms: bool,
    connect_timeout: Duration,
    scrollback: usize,
    osc52: CorePolicy,
    wake_delay_ms: u64,
}

/// What a session names for itself; each `None` falls to its credential profile,
/// then to the application setting.
pub(crate) struct Own {
    pub(crate) port: Option<i64>,
    pub(crate) keepalive_seconds: Option<i64>,
    pub(crate) connect_timeout_seconds: Option<i64>,
    pub(crate) scrollback_lines: Option<i64>,
}

/// The values a session connects with.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Values {
    pub(crate) port: i64,
    pub(crate) keepalive_seconds: i64,
    pub(crate) connect_timeout_seconds: i64,
    pub(crate) scrollback_lines: i64,
}

impl Own {
    /// The session's value, else its credential profile's, else the application's.
    pub(crate) fn resolve(&self, profile: Option<&ProfileSettings>, defaults: Defaults) -> Values {
        Values {
            port: self
                .port
                .or_else(|| profile.and_then(|profile| profile.default_port))
                .unwrap_or(22),
            keepalive_seconds: self
                .keepalive_seconds
                .or_else(|| profile.and_then(|profile| profile.keepalive_seconds))
                .unwrap_or(defaults.keepalive_seconds),
            connect_timeout_seconds: self
                .connect_timeout_seconds
                .or_else(|| profile.and_then(|profile| profile.connect_timeout_seconds))
                .unwrap_or(defaults.connect_timeout_seconds),
            scrollback_lines: self
                .scrollback_lines
                .or_else(|| profile.and_then(|profile| profile.scrollback_lines))
                .unwrap_or(defaults.scrollback),
        }
    }
}

/// Opens interactive sessions for the local backend.
pub(crate) struct LocalTerminals {
    db: Db,
    catalog: LocalCatalog,
    credentials: LocalCredentials,
    host_keys: LocalHostKeys,
    tunnels: LocalTunnels,
    /// Where connected saved sessions offer their connection to the file browser.
    sftp: SftpRegistry,
    wake: Arc<WakeHub>,
    local_shell: Option<Shell>,
    recordings: Arc<RecordingHub>,
    session_logs: Arc<SessionLogHub>,
    mapped: LocalMappedKeys,
    next_id: AtomicU64,
}

impl LocalTerminals {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        db: Db,
        catalog: LocalCatalog,
        credentials: LocalCredentials,
        host_keys: LocalHostKeys,
        tunnels: LocalTunnels,
        sftp: SftpRegistry,
        wake: Arc<WakeHub>,
        local_shell: Option<Shell>,
        recordings: Arc<RecordingHub>,
        session_logs: Arc<SessionLogHub>,
        mapped: LocalMappedKeys,
    ) -> Self {
        Self {
            db,
            catalog,
            credentials,
            host_keys,
            tunnels,
            sftp,
            wake,
            local_shell,
            recordings,
            session_logs,
            mapped,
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
        let (mut task, handle) = SessionTask::new(
            self.next_session(),
            size,
            DEFAULT_SCROLLBACK,
            Arc::clone(&self.wake),
            self.mapped.clone(),
        );
        task.set_recording(self.recordings.register(&task.id, None));
        task.set_session_log(self.session_logs.register(&task.id, None));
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

    fn open_telnet(
        &self,
        target: TelnetTarget,
        size: TermSize,
    ) -> Result<TerminalHandle, ConnectError> {
        let label = format!("{}:{}", target.host.to_lowercase(), target.port);
        if target.host.trim().is_empty() || target.port == 0 {
            return Err(ConnectError::InvalidTarget { target: label });
        }
        let (mut task, handle) = SessionTask::new(
            self.next_session(),
            size,
            target.scrollback,
            Arc::clone(&self.wake),
            self.mapped.clone(),
        );
        // A Telnet tab has no saved-session catalogue entry, so its log carries
        // no saved-session id and writes with the default theme.
        task.set_session_log(self.session_logs.register(&task.id, None));
        task.set_osc52(term_policy(target.osc52));
        let events = task.events.clone();
        let span = nsn_log::span!(session = %task.id, endpoint = %label, "telnet_session");
        let db = self.db.clone();
        let credentials = self.credentials.clone();
        // The profile's user name and password (if any) are resolved inside the
        // session task: they may wait on the vault, and a locked vault is
        // reported through `completion`.
        let session = async move {
            let mut task = task;
            match telnet_plan(&db, &credentials, target, &label).await {
                Ok(plan) => telnet::run(task, plan, size).await,
                Err(error) => task.complete(Err(error)),
            }
        };
        let running = tokio::spawn(session.instrument(span));
        tokio::spawn(async move {
            if let Err(error) = running.await
                && error.is_panic()
            {
                let correlation_id = correlation_id();
                warn!(correlation_id = %correlation_id, "a Telnet session task panicked");
                let _ = events.send(SessionEvent::Closed(SessionCloseReason::Internal {
                    correlation_id,
                }));
            }
        });
        Ok(handle)
    }

    fn open_console(
        &self,
        target: ConsoleTarget,
        size: TermSize,
    ) -> Result<TerminalHandle, ConnectError> {
        match target.transport {
            ConsoleTransport::Ssh => {
                let ssh = SshTarget {
                    name: format!("{} console", target.host),
                    host: target.host,
                    port: target.port,
                    user: None,
                    credential: target.credential,
                    legacy_algorithms: target.legacy_algorithms,
                    keepalive: None,
                    connect_timeout: target.connect_timeout,
                    scrollback: target.scrollback,
                    osc52: target.osc52,
                    agent_forwarding: false,
                    // The console login profile's default jump applies; the
                    // session's own jump never does (`docs/11` M2-T6).
                    jump_start: None,
                    origin_session_id: None,
                    defaults: Defaults {
                        scrollback: i64::try_from(target.scrollback).unwrap_or(10_000),
                        keepalive_seconds: 0,
                        connect_timeout_seconds: i64::try_from(target.connect_timeout.as_secs())
                            .unwrap_or(30),
                    },
                    guard: None,
                    wake_cr_ms: Some(target.wake_delay_ms),
                };
                self.open_ssh(ssh, size)
            }
            ConsoleTransport::Telnet => {
                // A login profile on a Telnet console means the device prompts
                // for it, like any Telnet login.
                let auto_login = target.credential.is_some();
                let telnet = TelnetTarget {
                    host: target.host,
                    port: target.port,
                    credential: target.credential,
                    auto_login,
                    connect_timeout: target.connect_timeout,
                    scrollback: target.scrollback,
                    osc52: target.osc52,
                    wake_cr_ms: Some(target.wake_delay_ms),
                };
                self.open_telnet(telnet, size)
            }
        }
    }

    fn open_ssh(&self, target: SshTarget, size: TermSize) -> Result<TerminalHandle, ConnectError> {
        let label = format!("{}:{}", target.host.to_lowercase(), target.port);
        if target.host.trim().is_empty() || target.port == 0 {
            return Err(ConnectError::InvalidTarget { target: label });
        }
        let (mut task, handle) = SessionTask::new(
            self.next_session(),
            size,
            target.scrollback,
            Arc::clone(&self.wake),
            self.mapped.clone(),
        );
        task.set_recording(
            self.recordings
                .register(&task.id, target.origin_session_id.clone()),
        );
        task.set_session_log(
            self.session_logs
                .register(&task.id, target.origin_session_id.clone()),
        );
        task.set_osc52(term_policy(target.osc52));
        let events = task.events.clone();
        let span = nsn_log::span!(session = %task.id, endpoint = %label, "ssh_session");
        let db = self.db.clone();
        let credentials = self.credentials.clone();
        let host_keys = self.host_keys.clone();
        let tunnels = self.tunnels.clone();
        let share = target
            .origin_session_id
            .clone()
            .map(|saved| (saved, self.sftp.clone()));
        // Resolving the jump chain and credentials happens inside the session task:
        // it may wait on the vault, and a locked vault or missing hop is reported
        // through `completion`.
        let session = async move {
            let mut task = task;
            match prepare(&db, &credentials, host_keys, tunnels, target, &label, true).await {
                Ok(mut plan) => {
                    plan.share = share;
                    ssh::run(task, plan, size).await;
                }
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

    fn open_serial(
        &self,
        settings: SerialSettings,
        scrollback: usize,
        osc52: CorePolicy,
        size: TermSize,
    ) -> Result<TerminalHandle, ConnectError> {
        let label = format!("serial {}", settings.device);
        if settings.device.trim().is_empty() {
            return Err(ConnectError::InvalidTarget { target: label });
        }
        let (mut task, handle) = SessionTask::new(
            self.next_session(),
            size,
            scrollback.max(1),
            Arc::clone(&self.wake),
            self.mapped.clone(),
        );
        // A serial tab has no saved-session catalogue entry, so its log carries
        // no saved-session id and writes with the default theme.
        task.set_session_log(self.session_logs.register(&task.id, None));
        task.set_osc52(term_policy(osc52));
        serial::start(task, settings, size).map_err(|error| {
            let correlation_id = correlation_id();
            warn!(correlation_id = %correlation_id, error = %error, "the serial worker thread could not start");
            ConnectError::Internal {
                target: "serial port".to_owned(),
                correlation_id,
            }
        })?;
        Ok(handle)
    }

    /// Whether Session Guard runs for a new session, and how: the settings `guard.enabled`
    /// and `guard.mode`, read when the session opens (so a change applies to new sessions),
    /// and only for the one flavour the predicate understands (`docs/11` M2-T2).
    pub(crate) async fn guard_mode(&self, flavour: CliFlavour) -> Option<GuardMode> {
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

    /// Apply the resolution order: the session's value, then its credential
    /// profile's, then the application setting.
    #[allow(clippy::too_many_arguments)]
    async fn ssh_target(
        &self,
        name: String,
        endpoint: (String, Option<String>),
        user: Option<String>,
        legacy_algorithms: bool,
        agent_forwarding: bool,
        own: Own,
        osc52: CorePolicy,
        jump_override: JumpOverride,
        origin_session_id: Option<String>,
        guard: Option<GuardMode>,
    ) -> Result<SshTarget, ConnectError> {
        let (host, credential) = endpoint;
        let defaults = self
            .db
            .run("reading the connection settings", |store| {
                Defaults::read(store)
            })
            .await
            .map_err(|error| internal(&error))?;
        let profile = match &credential {
            Some(id) => self
                .credentials
                .profile(id)
                .await
                .map_err(|error| internal(&error))?,
            None => None,
        };
        let profile_jump = profile.as_ref().and_then(|profile| {
            profile
                .jump_host_id
                .clone()
                .map(JumpRef::JumpHost)
                .or_else(|| profile.jump_session_id.clone().map(JumpRef::Session))
        });
        let jump_start = match jump_override {
            JumpOverride::Inherit => profile_jump,
            JumpOverride::Direct => None,
            JumpOverride::To(hop) => Some(hop),
        };
        let values = own.resolve(profile.as_ref().map(|profile| &profile.settings), defaults);
        Ok(SshTarget {
            name,
            host,
            port: u16::try_from(values.port).map_err(|_| ConnectError::InvalidTarget {
                target: "the port".to_owned(),
            })?,
            user,
            credential: credential.map(CredentialRef::from),
            legacy_algorithms,
            keepalive: u64::try_from(values.keepalive_seconds)
                .ok()
                .filter(|seconds| *seconds > 0)
                .map(Duration::from_secs),
            connect_timeout: Duration::from_secs(
                u64::try_from(values.connect_timeout_seconds)
                    .unwrap_or(1)
                    .max(1),
            ),
            scrollback: usize::try_from(values.scrollback_lines)
                .ok()
                .filter(|lines| *lines > 0)
                .unwrap_or(DEFAULT_SCROLLBACK),
            osc52,
            agent_forwarding,
            jump_start,
            origin_session_id,
            defaults,
            guard,
            wake_cr_ms: None,
        })
    }

    /// Build a Telnet target with the session's values resolved to the profile
    /// and application settings.
    #[allow(clippy::too_many_arguments)]
    async fn telnet_target(
        &self,
        host: String,
        port: Option<i64>,
        credential: Option<String>,
        auto_login: bool,
        osc52: CorePolicy,
        scrollback_lines: Option<i64>,
        wake_cr_ms: Option<u64>,
    ) -> Result<TelnetTarget, ConnectError> {
        let defaults = self
            .db
            .run("reading the connection settings", |store| {
                Defaults::read(store)
            })
            .await
            .map_err(|error| internal(&error))?;
        let port = u16::try_from(port.unwrap_or(23)).map_err(|_| ConnectError::InvalidTarget {
            target: "the Telnet port".to_owned(),
        })?;
        Ok(TelnetTarget {
            host,
            port,
            credential: credential.map(CredentialRef::from),
            auto_login,
            connect_timeout: Duration::from_secs(
                u64::try_from(defaults.connect_timeout_seconds)
                    .unwrap_or(1)
                    .max(1),
            ),
            scrollback: usize::try_from(scrollback_lines.unwrap_or(defaults.scrollback))
                .ok()
                .filter(|lines| *lines > 0)
                .unwrap_or(DEFAULT_SCROLLBACK),
            osc52,
            wake_cr_ms,
        })
    }

    /// Build a console target with the terminal-server settings resolved.
    #[allow(clippy::too_many_arguments)]
    async fn console_target(
        &self,
        host: String,
        port: i64,
        transport: ConsoleTransport,
        credential: Option<String>,
        legacy_algorithms: bool,
        osc52: CorePolicy,
        scrollback_lines: Option<i64>,
        wake_delay_ms: u64,
    ) -> Result<ConsoleTarget, ConnectError> {
        let defaults = self
            .db
            .run("reading the connection settings", |store| {
                Defaults::read(store)
            })
            .await
            .map_err(|error| internal(&error))?;
        let port = u16::try_from(port).map_err(|_| ConnectError::InvalidTarget {
            target: "the console port".to_owned(),
        })?;
        Ok(ConsoleTarget {
            transport,
            host,
            port,
            credential: credential.map(CredentialRef::from),
            legacy_algorithms,
            connect_timeout: Duration::from_secs(
                u64::try_from(defaults.connect_timeout_seconds)
                    .unwrap_or(1)
                    .max(1),
            ),
            scrollback: usize::try_from(scrollback_lines.unwrap_or(defaults.scrollback))
                .ok()
                .filter(|lines| *lines > 0)
                .unwrap_or(DEFAULT_SCROLLBACK),
            osc52,
            wake_delay_ms,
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
        match saved.protocol {
            SessionProtocol::Local => Ok(Resolved::LocalShell(saved.osc52_policy)),
            SessionProtocol::Ssh => {
                let guard = self
                    .guard_mode(CliFlavour::from_id(saved.cli_flavour.as_deref()))
                    .await;
                Ok(Resolved::Ssh(Box::new(
                    self.saved_ssh_target(saved, guard).await?,
                )))
            }
            SessionProtocol::Telnet => Ok(Resolved::Telnet(Box::new(
                self.telnet_target(
                    saved.host.clone().unwrap_or_default(),
                    saved.port,
                    saved.credential_profile_id.clone(),
                    saved.telnet_auto_login,
                    saved.osc52_policy,
                    saved.scrollback_lines,
                    None,
                )
                .await?,
            ))),
            SessionProtocol::Console => {
                let (host, port) = match (saved.console_host.as_deref(), saved.console_port) {
                    (Some(host), Some(port)) if !host.trim().is_empty() && port > 0 => {
                        (host.trim().to_owned(), port)
                    }
                    _ => {
                        return Err(ConnectError::InvalidTarget {
                            target: "no console access is configured".to_owned(),
                        });
                    }
                };
                let transport = match saved.console_protocol {
                    Some(SessionProtocol::Telnet) => ConsoleTransport::Telnet,
                    _ => ConsoleTransport::Ssh,
                };
                Ok(Resolved::Console(Box::new(
                    self.console_target(
                        host,
                        port,
                        transport,
                        saved.console_profile_id.clone(),
                        saved.console_legacy_algorithms,
                        saved.osc52_policy,
                        saved.scrollback_lines,
                        console_wake(saved.console_wake_delay_ms),
                    )
                    .await?,
                )))
            }
            SessionProtocol::Serial => {
                let Some(device) = saved.serial_device.clone() else {
                    return Err(ConnectError::InvalidTarget {
                        target: "saved serial session (no device)".to_owned(),
                    });
                };
                Ok(Resolved::Serial(SerialSettings {
                    device,
                    baud_rate: u32::try_from(saved.serial_baud_rate.unwrap_or(9_600)).map_err(
                        |_| ConnectError::InvalidTarget {
                            target: "saved serial baud rate".to_owned(),
                        },
                    )?,
                    data_bits: u8::try_from(saved.serial_data_bits.unwrap_or(8)).unwrap_or(8),
                    parity: saved.serial_parity.unwrap_or(nsn_core::SerialParity::None),
                    stop_bits: u8::try_from(saved.serial_stop_bits.unwrap_or(1)).unwrap_or(1),
                    flow_control: saved
                        .serial_flow_control
                        .unwrap_or(nsn_core::SerialFlowControl::None),
                    read_timeout: std::time::Duration::from_millis(50),
                }))
            }
        }
    }

    /// The SSH target of a saved SSH session, with every default applied.
    async fn saved_ssh_target(
        &self,
        saved: SavedSession,
        guard: Option<GuardMode>,
    ) -> Result<SshTarget, ConnectError> {
        let jump_override = if saved.jump_direct {
            JumpOverride::Direct
        } else if let Some(jh) = saved.jump_host_id {
            JumpOverride::To(JumpRef::JumpHost(jh))
        } else if let Some(js) = saved.jump_session_id {
            JumpOverride::To(JumpRef::Session(js))
        } else {
            JumpOverride::Inherit
        };
        self.ssh_target(
            saved.name,
            (saved.host.unwrap_or_default(), saved.credential_profile_id),
            None,
            saved.legacy_algorithms,
            saved.agent_forwarding,
            Own {
                port: saved.port,
                keepalive_seconds: saved.keepalive_seconds,
                connect_timeout_seconds: None,
                scrollback_lines: saved.scrollback_lines,
            },
            saved.osc52_policy,
            jump_override,
            Some(saved.id),
            guard,
        )
        .await
    }

    /// The saved session `id`, read for the file browser.
    pub(crate) async fn saved_session(&self, id: &str) -> Result<SavedSession, ConnectError> {
        let session_id = id.to_owned();
        self.db
            .run("loading the saved session", move |store| {
                store.saved_sessions().get(&session_id)
            })
            .await
            .map_err(|error| internal(&error))?
            .ok_or_else(|| ConnectError::InvalidTarget {
                target: "saved session".to_owned(),
            })
    }

    /// A live connection of a terminal tab to the saved session `id`, offered
    /// to the file browser so it needs no second login (`docs/11` M2-T10).
    pub(crate) fn shared_connection(&self, id: &str) -> Option<nsn_ssh::SftpOpener> {
        self.sftp.find(id)
    }

    /// How the file browser logs in on its own for the saved SSH session
    /// `saved`: the jump chain, credentials and prompts a terminal would use,
    /// without recording a recent, Session Guard or port forwards.
    pub(crate) async fn files_plan_saved(
        &self,
        saved: SavedSession,
    ) -> Result<SshPlan, ConnectError> {
        if saved.protocol != SessionProtocol::Ssh {
            return Err(unsupported_for_files(saved.protocol));
        }
        let target = self.saved_ssh_target(saved, None).await?;
        self.files_plan(target).await
    }

    /// How Broadcast Command logs in to the saved SSH session `saved`: the
    /// jump chain, credentials and trust a terminal would use, with no recent
    /// recorded and no port forwards started.
    pub(crate) async fn bulk_plan(&self, saved: SavedSession) -> Result<SshPlan, ConnectError> {
        let target = self.saved_ssh_target(saved, None).await?;
        self.files_plan(target).await
    }

    /// How the file browser logs in on its own for a typed SSH target.
    pub(crate) async fn files_plan_direct(
        &self,
        host: String,
        port: u16,
        user: Option<String>,
        credential: Option<String>,
    ) -> Result<SshPlan, ConnectError> {
        let target = self
            .ssh_target(
                host.clone(),
                (host, credential),
                user,
                false,
                false,
                Own {
                    port: Some(i64::from(port)),
                    keepalive_seconds: None,
                    connect_timeout_seconds: None,
                    scrollback_lines: None,
                },
                CorePolicy::Disabled,
                JumpOverride::Inherit,
                None,
                None,
            )
            .await?;
        self.files_plan(target).await
    }

    async fn files_plan(&self, target: SshTarget) -> Result<SshPlan, ConnectError> {
        let label = format!("{}:{}", target.host.to_lowercase(), target.port);
        if target.host.trim().is_empty() || target.port == 0 {
            return Err(ConnectError::InvalidTarget { target: label });
        }
        prepare(
            &self.db,
            &self.credentials,
            self.host_keys.clone(),
            self.tunnels.clone(),
            target,
            &label,
            false,
        )
        .await
    }
}

/// A protocol the file browser does not serve.
pub(crate) fn unsupported_for_files(protocol: SessionProtocol) -> ConnectError {
    ConnectError::InvalidTarget {
        target: format!("{protocol:?} sessions have no file browser").to_lowercase(),
    }
}

enum Resolved {
    LocalShell(CorePolicy),
    Ssh(Box<SshTarget>),
    Telnet(Box<TelnetTarget>),
    Console(Box<ConsoleTarget>),
    Serial(SerialSettings),
}

/// The default console wake delay, matching the old app's constant.
const DEFAULT_CONSOLE_WAKE_MS: u64 = 300;

/// The wake delay a saved session names, or the default.
fn console_wake(stored: Option<i64>) -> u64 {
    stored
        .and_then(|value| u64::try_from(value).ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_CONSOLE_WAKE_MS)
}

/// The terminal model's spelling of a saved OSC 52 policy.
const fn term_policy(policy: CorePolicy) -> Osc52Policy {
    match policy {
        CorePolicy::Disabled => Osc52Policy::Disabled,
        CorePolicy::OnlyCopy => Osc52Policy::OnlyCopy,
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

/// Build one prepared SSH hop with its resolved profile and credentials.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn prepare_hop(
    credentials: &LocalCredentials,
    host: String,
    port: u16,
    explicit_user: Option<String>,
    credential: Option<&str>,
    legacy_algorithms: bool,
    keepalive: Option<Duration>,
    connect_timeout: Duration,
    agent_forwarding: bool,
    hop_label: Option<HopLabel>,
) -> Result<PreparedHop, ConnectError> {
    let endpoint = HostKeyEndpoint::new(host, port);
    let label = endpoint.to_string();
    let profile = match credential {
        Some(reference) => Some(
            credentials
                .profile(reference)
                .await
                .map_err(|error| credential_error(&error, &label))?
                .ok_or_else(|| ConnectError::InvalidTarget {
                    target: "credential profile".to_owned(),
                })?,
        ),
        None => None,
    };
    let username = profile
        .as_ref()
        .and_then(|profile| profile.username.clone())
        .or(explicit_user)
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
        Some(profile) => authentication(credentials, profile, &label).await?,
    };
    let mut config = ConnectConfig::new(endpoint, username, auth);
    config.legacy_algorithms = legacy_algorithms;
    config.connect_timeout = connect_timeout;
    // A zero interval turns keepalive off.
    config.keepalive = Keepalive {
        interval: keepalive.unwrap_or(Duration::ZERO),
        max_misses: KEEPALIVE_MISSES,
    };
    config.agent_forwarding = agent_forwarding.then_some(AgentLocation::Default);
    Ok(PreparedHop {
        config,
        stored_password,
        hop_label,
    })
}

/// Resolve the jump chain and credentials for every hop, and build the connection plan.
/// `with_forwards` loads the saved session's port forwards (a terminal's, not a file browser's).
#[allow(clippy::too_many_lines)]
async fn prepare(
    db: &Db,
    credentials: &LocalCredentials,
    host_keys: LocalHostKeys,
    tunnels: LocalTunnels,
    target: SshTarget,
    label: &str,
    with_forwards: bool,
) -> Result<SshPlan, ConnectError> {
    let jump_start = target.jump_start;
    let origin_session_id = target.origin_session_id;
    let label_owned = label.to_owned();
    let forwards = match origin_session_id.clone().filter(|_| with_forwards) {
        Some(sid) => db
            .run("loading session port forwards", move |store| {
                Ok(store
                    .tunnels()
                    .list_for_session(&sid)?
                    .into_iter()
                    .filter(|fwd| fwd.enabled)
                    .collect::<Vec<_>>())
            })
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let intermediate = db
        .run("resolving jump chain", move |store| {
            Ok(resolve_chain(
                store,
                jump_start,
                &label_owned,
                origin_session_id.as_deref(),
            ))
        })
        .await
        .map_err(|error| internal(&error))??;

    let total_hops = intermediate.len() + 1;
    let mut jump_chain = Vec::with_capacity(intermediate.len());
    let mut hops = Vec::with_capacity(total_hops);

    for (idx, hop) in intermediate.into_iter().enumerate() {
        let hop_profile = match &hop.credential_profile_id {
            Some(id) => credentials
                .profile(id)
                .await
                .map_err(|error| credential_error(&error, &hop.name))?,
            None => None,
        };
        let hop_values = Own {
            port: hop.port,
            keepalive_seconds: hop.keepalive_seconds,
            connect_timeout_seconds: None,
            scrollback_lines: None,
        }
        .resolve(
            hop_profile.as_ref().map(|profile| &profile.settings),
            target.defaults,
        );
        let hop_port = u16::try_from(hop_values.port).map_err(|_| ConnectError::InvalidTarget {
            target: format!("jump hop {} port", hop.name),
        })?;
        let hop_keepalive = u64::try_from(hop_values.keepalive_seconds)
            .ok()
            .filter(|seconds| *seconds > 0)
            .map(Duration::from_secs);
        let hop_timeout = Duration::from_secs(
            u64::try_from(hop_values.connect_timeout_seconds)
                .unwrap_or(1)
                .max(1),
        );
        let hop_label = Some(HopLabel {
            name: hop.name.clone(),
            index: idx + 1,
            total: total_hops,
        });
        jump_chain.push(hop.name);
        hops.push(
            prepare_hop(
                credentials,
                hop.host,
                hop_port,
                None,
                hop.credential_profile_id.as_deref(),
                hop.legacy_algorithms,
                hop_keepalive,
                hop_timeout,
                false,
                hop_label,
            )
            .await?,
        );
    }

    let target_hop_label = (total_hops > 1).then(|| HopLabel {
        name: target.name.clone(),
        index: total_hops,
        total: total_hops,
    });
    hops.push(
        prepare_hop(
            credentials,
            target.host,
            target.port,
            target.user,
            target.credential.as_ref().map(CredentialRef::as_str),
            target.legacy_algorithms,
            target.keepalive,
            target.connect_timeout,
            target.agent_forwarding,
            target_hop_label,
        )
        .await?,
    );

    Ok(SshPlan {
        hops,
        jump_chain,
        host_keys,
        forwards,
        tunnels,
        guard: target.guard,
        share: None,
        wake_cr_ms: target.wake_cr_ms,
    })
}

/// Resolve the login a Telnet plan may send at the device's prompts.
async fn telnet_plan(
    _db: &Db,
    credentials: &LocalCredentials,
    target: TelnetTarget,
    label: &str,
) -> Result<crate::telnet::TelnetPlan, ConnectError> {
    let profile = match target.credential.as_ref() {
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
        .and_then(|profile| profile.username.clone());
    let password = match &profile {
        Some(profile)
            if profile.kind == CredentialKind::Password && profile.vault_record_id.is_some() =>
        {
            Some(
                credentials
                    .secret_text(profile)
                    .await
                    .map_err(|error| credential_error(&error, label))?,
            )
        }
        _ => None,
    };
    let host = target.host.clone();
    let port = target.port;
    let connect_timeout = target.connect_timeout;
    let wake_cr_ms = target.wake_cr_ms;
    Ok(crate::telnet::TelnetPlan {
        host,
        port,
        connect_timeout,
        // Prompt login needs a profile to answer with; without one the switch does nothing.
        auto_login: target.auto_login && profile.is_some(),
        username,
        password,
        wake_cr_ms,
        console_label: None,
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
        CredentialKind::Certificate => {
            let key = credentials
                .secret_bytes(profile)
                .await
                .map_err(|error| credential_error(&error, label))?;
            let certificate = profile
                .certificate_public_key
                .clone()
                .filter(|cert| !cert.trim().is_empty())
                .ok_or_else(|| ConnectError::CertificateInvalid {
                    target: label.to_owned(),
                })?;
            Ok((vec![AuthMethod::Certificate { key, certificate }], None))
        }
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

#[allow(clippy::too_many_lines)]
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
                let credential_id = credential.map(|credential| credential.as_str().to_owned());
                let target = self
                    .ssh_target(
                        host.clone(),
                        (host.clone(), credential_id.clone()),
                        user.clone(),
                        false,
                        false,
                        Own {
                            port: Some(i64::from(port)),
                            keepalive_seconds: None,
                            connect_timeout_seconds: None,
                            scrollback_lines: None,
                        },
                        CorePolicy::Disabled,
                        JumpOverride::Inherit,
                        None,
                        // A direct connection has no declared flavour.
                        None,
                    )
                    .await?;
                let handle = self.open_ssh(target, size)?;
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
                Resolved::Ssh(ssh) => self.open_ssh(*ssh, size),
                Resolved::Telnet(telnet) => self.open_telnet(*telnet, size),
                Resolved::Console(console) => self.open_console(*console, size),
                Resolved::Serial(settings) => {
                    self.open_serial(settings, DEFAULT_SCROLLBACK, CorePolicy::Disabled, size)
                }
            },
            ConnectTarget::Telnet {
                host,
                port,
                credential,
                auto_login,
                ..
            } => {
                let credential_id = credential.map(|credential| credential.as_str().to_owned());
                let target = self
                    .telnet_target(
                        host.clone(),
                        Some(i64::from(port)),
                        credential_id.clone(),
                        auto_login,
                        CorePolicy::Disabled,
                        None,
                        None,
                    )
                    .await?;
                let handle = self.open_telnet(target, size)?;
                if let Err(error) = self
                    .catalog
                    .record_recent_direct(&host, port, None, credential_id.as_deref())
                    .await
                {
                    warn!(
                        code = nsn_core::UserFacing::code(&error),
                        "the recent connection could not be recorded"
                    );
                }
                Ok(handle)
            }
            ConnectTarget::Console {
                host,
                port,
                transport,
                credential,
                legacy_algorithms,
                wake_delay_ms,
                ..
            } => {
                let credential_id = credential.map(|credential| credential.as_str().to_owned());
                let target = self
                    .console_target(
                        host.clone(),
                        i64::from(port),
                        transport,
                        credential_id,
                        legacy_algorithms,
                        CorePolicy::Disabled,
                        None,
                        wake_delay_ms.max(1),
                    )
                    .await?;
                self.open_console(target, size)
            }
            ConnectTarget::Serial {
                device,
                baud_rate,
                data_bits,
                parity,
                stop_bits,
                flow_control,
                ..
            } => {
                let settings = SerialSettings {
                    device,
                    baud_rate,
                    data_bits,
                    parity,
                    stop_bits,
                    flow_control,
                    read_timeout: std::time::Duration::from_millis(50),
                };
                self.open_serial(settings, DEFAULT_SCROLLBACK, CorePolicy::Disabled, size)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULTS: Defaults = Defaults {
        scrollback: 10_000,
        keepalive_seconds: 30,
        connect_timeout_seconds: 30,
    };

    fn own(port: Option<i64>, keepalive: Option<i64>, scrollback: Option<i64>) -> Own {
        Own {
            port,
            keepalive_seconds: keepalive,
            connect_timeout_seconds: None,
            scrollback_lines: scrollback,
        }
    }

    fn profile() -> ProfileSettings {
        ProfileSettings {
            default_port: Some(2222),
            keepalive_seconds: Some(0),
            connect_timeout_seconds: Some(5),
            scrollback_lines: Some(500),
            ..ProfileSettings::default()
        }
    }

    #[test]
    fn nothing_set_anywhere_is_the_application_setting_and_port_22() {
        assert_eq!(
            own(None, None, None).resolve(None, DEFAULTS),
            Values {
                port: 22,
                keepalive_seconds: 30,
                connect_timeout_seconds: 30,
                scrollback_lines: 10_000,
            }
        );
    }

    #[test]
    fn the_profile_fills_what_the_session_leaves_empty() {
        assert_eq!(
            own(None, None, None).resolve(Some(&profile()), DEFAULTS),
            Values {
                port: 2222,
                keepalive_seconds: 0,
                connect_timeout_seconds: 5,
                scrollback_lines: 500,
            }
        );
    }

    #[test]
    fn the_session_wins_over_the_profile_and_zero_keepalive_is_a_choice() {
        let values = own(Some(22), Some(60), Some(200)).resolve(Some(&profile()), DEFAULTS);
        assert_eq!(
            (
                values.port,
                values.keepalive_seconds,
                values.scrollback_lines
            ),
            (22, 60, 200)
        );
        // A session may switch keepalive off over a profile that sets one.
        let mut with_keepalive = profile();
        with_keepalive.keepalive_seconds = Some(45);
        assert_eq!(
            own(None, Some(0), None)
                .resolve(Some(&with_keepalive), DEFAULTS)
                .keepalive_seconds,
            0
        );
    }
}
