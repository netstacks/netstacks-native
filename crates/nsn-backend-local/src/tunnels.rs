//! Standalone SSH tunnel manager and per-session forward tracker (`docs/11` M2-T9).
//!
//! Standalone tunnels share one SSH connection per `(host, port, profile,
//! resolved jump)`, run a 30 s health probe with a 10 s timeout, reconnect with
//! capped exponential backoff (1, 2, 4, 8, 16, 32, 60 s), publish host-key and
//! secret prompts as [`TunnelEvent::Prompt`] so unknown keys are never trusted
//! silently, and wait for the vault when `auto_start` needs a stored secret.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use nsn_backend::{
    BackendEvent, HopLabel, SessionEvent, TunnelEvent, TunnelService, TunnelSnapshot, TunnelStatus,
};
use nsn_core::{
    BackendError, ConnectError, Tunnel, TunnelDirection, UserFacing, is_loopback_bind, limits,
};
use nsn_log::{info, warn};
use nsn_ssh::{ForwardCounters, ForwardHandle, Hop, SshConnection, SshError, connect_chain};
use nsn_store::{NewTunnel, Patch, RequiredPatch, TunnelPatch};
use tokio::sync::{Notify, broadcast};
use tokio::task::JoinHandle;
use tokio::time::sleep;

use crate::credentials::LocalCredentials;
use crate::db::{Db, now};
use crate::host_keys::LocalHostKeys;
use crate::jump::{JumpRef, resolve_chain, validate_profile_jump_save};
use crate::ssh::{SessionHostKeys, SessionSecrets};
use crate::terminals::{Defaults, Own, prepare_hop};

/// Interval between SSH health probes on active tunnels.
pub const HEALTH_INTERVAL: Duration = Duration::from_secs(30);
/// Timeout for each SSH health probe.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);
const EVENT_BUFFER: usize = 64;

/// Backoff delay before retry `attempt` (1-based): 1, 2, 4, 8, 16, 32, 60 s (capped).
#[must_use]
pub fn backoff_delay(attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(6);
    let secs = 1_u64.checked_shl(shift).unwrap_or(60).min(60);
    Duration::from_secs(secs)
}

/// Key identifying a shareable SSH connection in the tunnel pool.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PoolKey {
    host: String,
    port: u16,
    credential_profile_id: Option<String>,
    jump_chain: Vec<(String, u16, Option<String>)>,
}

struct PooledEntry {
    connection: Arc<SshConnection>,
    users: HashSet<String>,
}

/// Shared pool of SSH connections for standalone tunnels.
#[derive(Default)]
struct ConnectionPool {
    entries: tokio::sync::Mutex<HashMap<PoolKey, PooledEntry>>,
    /// Per-key lock so concurrent tunnels for the same key connect once and share.
    connecting: Mutex<HashMap<PoolKey, Arc<tokio::sync::Mutex<()>>>>,
}

impl ConnectionPool {
    fn key_lock(&self, key: &PoolKey) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self
            .connecting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            map.entry(key.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    /// Acquire an existing live connection for `key` or establish one via `connect_fn`.
    async fn acquire<F, Fut>(
        &self,
        key: PoolKey,
        tunnel_id: &str,
        connect_fn: F,
    ) -> Result<Arc<SshConnection>, ConnectError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<SshConnection, ConnectError>>,
    {
        let gate = self.key_lock(&key);
        let _guard = gate.lock().await;
        {
            let mut entries = self.entries.lock().await;
            if let Some(entry) = entries.get_mut(&key) {
                if !entry.connection.is_closed() {
                    entry.users.insert(tunnel_id.to_owned());
                    return Ok(Arc::clone(&entry.connection));
                }
                entries.remove(&key);
            }
        }
        let connection = Arc::new(connect_fn().await?);
        let mut users = HashSet::new();
        users.insert(tunnel_id.to_owned());
        self.entries.lock().await.insert(
            key,
            PooledEntry {
                connection: Arc::clone(&connection),
                users,
            },
        );
        Ok(connection)
    }

    /// Release `tunnel_id`'s claim on `key`, closing the connection when the last user leaves.
    async fn release(&self, key: &PoolKey, tunnel_id: &str, force_drop: bool) {
        let removed = {
            let mut entries = self.entries.lock().await;
            if let Some(entry) = entries.get_mut(key) {
                entry.users.remove(tunnel_id);
                if force_drop || entry.users.is_empty() {
                    entries.remove(key).map(|e| e.connection)
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(conn) = removed
            && let Ok(owned) = Arc::try_unwrap(conn)
        {
            owned.disconnect().await;
        }
    }
}

/// Live runtime state of one standalone tunnel.
#[derive(Clone)]
struct LiveState {
    status: TunnelStatus,
    connected_at: Option<Instant>,
    counters: ForwardCounters,
    last_error: Option<String>,
    retry_count: u32,
    waiting_for_vault: bool,
}

impl Default for LiveState {
    fn default() -> Self {
        Self {
            status: TunnelStatus::Disconnected,
            connected_at: None,
            counters: ForwardCounters::default(),
            last_error: None,
            retry_count: 0,
            waiting_for_vault: false,
        }
    }
}

struct RunningTask {
    stop: Arc<Notify>,
    task: JoinHandle<()>,
}

/// Active per-session forward registered by `LocalTerminals`.
#[derive(Clone)]
pub(crate) struct ActiveSessionTunnel {
    pub(crate) tunnel: Tunnel,
    pub(crate) via_host: String,
    pub(crate) connected_at: Instant,
    pub(crate) counters: ForwardCounters,
}

/// Standalone tunnel manager + active per-session forward registry.
#[derive(Clone)]
pub(crate) struct LocalTunnels {
    db: Db,
    credentials: LocalCredentials,
    host_keys: LocalHostKeys,
    pool: Arc<ConnectionPool>,
    states: Arc<Mutex<HashMap<String, LiveState>>>,
    tasks: Arc<Mutex<HashMap<String, RunningTask>>>,
    session_forwards: Arc<Mutex<HashMap<String, Vec<ActiveSessionTunnel>>>>,
    events: broadcast::Sender<TunnelEvent>,
}

impl LocalTunnels {
    pub(crate) fn new(
        db: Db,
        credentials: LocalCredentials,
        host_keys: LocalHostKeys,
        mut backend_events: broadcast::Receiver<BackendEvent>,
    ) -> Self {
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let this = Self {
            db,
            credentials,
            host_keys,
            pool: Arc::new(ConnectionPool::default()),
            states: Arc::new(Mutex::new(HashMap::new())),
            tasks: Arc::new(Mutex::new(HashMap::new())),
            session_forwards: Arc::new(Mutex::new(HashMap::new())),
            events,
        };
        // Watch for vault unlock so auto-started tunnels waiting on a locked vault start at once.
        let watcher = this.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                loop {
                    match backend_events.recv().await {
                        Ok(BackendEvent::VaultUnlocked) => {
                            watcher.resume_vault_waiters();
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                        _ => {}
                    }
                }
            });
        }
        this
    }

    /// Register active per-session forwards for `session_key` (a live session id).
    pub(crate) fn register_session_forwards(
        &self,
        session_key: String,
        forwards: Vec<ActiveSessionTunnel>,
    ) {
        if forwards.is_empty() {
            return;
        }
        self.session_forwards
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session_key, forwards);
        let _ = self.events.send(TunnelEvent::Updated);
    }

    /// Unregister per-session forwards when a live session closes.
    pub(crate) fn unregister_session_forwards(&self, session_key: &str) {
        let removed = self
            .session_forwards
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session_key)
            .is_some();
        if removed {
            let _ = self.events.send(TunnelEvent::Updated);
        }
    }

    fn set_state(&self, id: &str, update: impl FnOnce(&mut LiveState)) {
        let mut states = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        let state = states.entry(id.to_owned()).or_default();
        update(state);
        drop(states);
        let _ = self.events.send(TunnelEvent::Updated);
    }

    fn resume_vault_waiters(&self) {
        let waiting: Vec<String> = {
            let states = self.states.lock().unwrap_or_else(PoisonError::into_inner);
            states
                .iter()
                .filter(|(_, state)| state.waiting_for_vault)
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in waiting {
            let this = self.clone();
            tokio::spawn(async move {
                let _ = this.start(&id).await;
            });
        }
    }

    fn stop_task(&self, id: &str) {
        let running = self
            .tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        if let Some(running) = running {
            running.stop.notify_waiters();
            running.task.abort();
        }
    }

    fn spawn_tunnel(&self, tunnel: Tunnel) {
        let id = tunnel.id.clone();
        self.stop_task(&id);
        let stop = Arc::new(Notify::new());
        let task_stop = Arc::clone(&stop);
        let service = self.clone();
        let task = tokio::spawn(async move {
            service.run_tunnel_loop(tunnel, task_stop).await;
        });
        self.tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, RunningTask { stop, task });
    }

    #[allow(clippy::too_many_lines)]
    async fn run_tunnel_loop(&self, tunnel: Tunnel, stop: Arc<Notify>) {
        let id = tunnel.id.clone();
        let mut attempt: u32 = 0;

        loop {
            self.set_state(&id, |state| {
                state.status = if attempt == 0 {
                    TunnelStatus::Connecting
                } else {
                    TunnelStatus::Reconnecting
                };
                state.retry_count = attempt;
                state.waiting_for_vault = false;
                state.connected_at = None;
            });

            let opened = tokio::select! {
                () = stop.notified() => {
                    self.set_state(&id, |state| {
                        state.status = TunnelStatus::Disconnected;
                        state.connected_at = None;
                        state.retry_count = 0;
                    });
                    return;
                }
                res = self.open_tunnel(&tunnel) => res,
            };

            let (pool_key, connection, forward, counters) = match opened {
                Ok(opened) => opened,
                Err(ConnectError::VaultLocked { .. }) => {
                    self.set_state(&id, |state| {
                        state.status = TunnelStatus::Disconnected;
                        state.last_error = Some("Waiting for vault unlock".to_owned());
                        state.waiting_for_vault = true;
                        state.connected_at = None;
                    });
                    return;
                }
                Err(error) => {
                    let message = format!("{}: {}", error.title(), error.detail());
                    let fatal = matches!(
                        error,
                        ConnectError::InvalidTarget { .. }
                            | ConnectError::HostKeyDeclined { .. }
                            | ConnectError::HostKeyUnanswered { .. }
                            | ConnectError::Cancelled { .. }
                            | ConnectError::JumpCycle { .. }
                            | ConnectError::JumpDepthExceeded { .. }
                            | ConnectError::JumpMissing { .. }
                    );
                    if fatal || !tunnel.auto_reconnect {
                        self.set_state(&id, |state| {
                            state.status = TunnelStatus::Failed;
                            state.last_error = Some(message);
                            state.connected_at = None;
                        });
                        return;
                    }
                    attempt = attempt.saturating_add(1);
                    let max = u32::try_from(tunnel.max_retries).unwrap_or(5);
                    if max > 0 && attempt > max {
                        self.set_state(&id, |state| {
                            state.status = TunnelStatus::Failed;
                            state.last_error = Some(message);
                            state.retry_count = attempt.saturating_sub(1);
                            state.connected_at = None;
                        });
                        return;
                    }
                    let delay = backoff_delay(attempt);
                    self.set_state(&id, |state| {
                        state.status = TunnelStatus::Reconnecting;
                        state.last_error = Some(message);
                        state.retry_count = attempt;
                        state.connected_at = None;
                    });
                    tokio::select! {
                        () = stop.notified() => {
                            self.set_state(&id, |state| {
                                state.status = TunnelStatus::Disconnected;
                                state.connected_at = None;
                                state.retry_count = 0;
                            });
                            return;
                        }
                        () = sleep(delay) => continue,
                    }
                }
            };

            // Connected! Reset attempt count and run health probes every 30 s.
            attempt = 0;
            self.set_state(&id, |state| {
                state.status = TunnelStatus::Connected;
                state.connected_at = Some(Instant::now());
                state.counters = counters;
                state.last_error = None;
                state.retry_count = 0;
                state.waiting_for_vault = false;
            });
            info!(tunnel = %tunnel.id, "SSH tunnel connected");

            let lost = loop {
                tokio::select! {
                    () = stop.notified() => break false,
                    () = sleep(HEALTH_INTERVAL) => {
                        if !connection.probe(HEALTH_TIMEOUT).await {
                            warn!(tunnel = %tunnel.id, "SSH tunnel health probe failed");
                            break true;
                        }
                    }
                }
            };

            forward.stop().await;
            self.pool.release(&pool_key, &id, lost).await;

            if !lost {
                self.set_state(&id, |state| {
                    state.status = TunnelStatus::Disconnected;
                    state.connected_at = None;
                    state.retry_count = 0;
                });
                return;
            }

            if !tunnel.auto_reconnect {
                self.set_state(&id, |state| {
                    state.status = TunnelStatus::Failed;
                    state.last_error = Some("Connection lost".to_owned());
                    state.connected_at = None;
                });
                return;
            }
            attempt = attempt.saturating_add(1);
            let max = u32::try_from(tunnel.max_retries).unwrap_or(5);
            if max > 0 && attempt > max {
                self.set_state(&id, |state| {
                    state.status = TunnelStatus::Failed;
                    state.last_error = Some("Connection lost (max retries reached)".to_owned());
                    state.connected_at = None;
                });
                return;
            }
            let delay = backoff_delay(attempt);
            self.set_state(&id, |state| {
                state.status = TunnelStatus::Reconnecting;
                state.last_error = Some("Connection lost".to_owned());
                state.retry_count = attempt;
                state.connected_at = None;
            });
            tokio::select! {
                () = stop.notified() => {
                    self.set_state(&id, |state| {
                        state.status = TunnelStatus::Disconnected;
                        state.connected_at = None;
                        state.retry_count = 0;
                    });
                    return;
                }
                () = sleep(delay) => {}
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    async fn open_tunnel(
        &self,
        tunnel: &Tunnel,
    ) -> Result<(PoolKey, Arc<SshConnection>, ForwardHandle, ForwardCounters), ConnectError> {
        let host = tunnel
            .host
            .as_deref()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .ok_or_else(|| ConnectError::InvalidTarget {
                target: format!("tunnel {}", tunnel.name),
            })?
            .to_owned();
        let defaults = self
            .db
            .run("reading connection defaults", Defaults::read)
            .await
            .map_err(|_| ConnectError::InvalidTarget {
                target: format!("tunnel {}", tunnel.name),
            })?;
        let profile =
            match &tunnel.credential_profile_id {
                Some(pid) => self.credentials.profile(pid).await.map_err(|_| {
                    ConnectError::InvalidTarget {
                        target: format!("tunnel {} profile", tunnel.name),
                    }
                })?,
                None => None,
            };
        let values = Own {
            port: tunnel.port,
            keepalive_seconds: None,
            connect_timeout_seconds: None,
            scrollback_lines: None,
        }
        .resolve(profile.as_ref().map(|p| &p.settings), defaults);
        let port = u16::try_from(values.port).map_err(|_| ConnectError::InvalidTarget {
            target: format!("tunnel {} port", tunnel.name),
        })?;
        let jump_start = if let Some(jh) = &tunnel.jump_host_id {
            Some(JumpRef::JumpHost(jh.clone()))
        } else if let Some(js) = &tunnel.jump_session_id {
            Some(JumpRef::Session(js.clone()))
        } else {
            profile.as_ref().and_then(|p| {
                p.jump_host_id
                    .clone()
                    .map(JumpRef::JumpHost)
                    .or_else(|| p.jump_session_id.clone().map(JumpRef::Session))
            })
        };
        let label = format!("Tunnel {}", tunnel.name);
        let intermediate = self
            .db
            .run("resolving tunnel jump chain", {
                let label = label.clone();
                move |store| Ok(resolve_chain(store, jump_start, &label, None))
            })
            .await
            .map_err(|_| ConnectError::InvalidTarget {
                target: label.clone(),
            })??;

        let mut pool_jump_key = Vec::with_capacity(intermediate.len());
        let total_hops = intermediate.len() + 1;
        let mut prepared_hops = Vec::with_capacity(total_hops);
        for (idx, hop) in intermediate.into_iter().enumerate() {
            let hop_profile = match &hop.credential_profile_id {
                Some(id) => self.credentials.profile(id).await.ok().flatten(),
                None => None,
            };
            let hop_values = Own {
                port: hop.port,
                keepalive_seconds: hop.keepalive_seconds,
                connect_timeout_seconds: None,
                scrollback_lines: None,
            }
            .resolve(hop_profile.as_ref().map(|p| &p.settings), defaults);
            let hop_port = u16::try_from(hop_values.port).unwrap_or(22);
            pool_jump_key.push((
                hop.host.to_lowercase(),
                hop_port,
                hop.credential_profile_id.clone(),
            ));
            let hop_keepalive = u64::try_from(hop_values.keepalive_seconds)
                .ok()
                .filter(|s| *s > 0)
                .map(Duration::from_secs);
            let hop_timeout = Duration::from_secs(
                u64::try_from(hop_values.connect_timeout_seconds)
                    .unwrap_or(1)
                    .max(1),
            );
            let hop_label = Some(HopLabel {
                name: format!("Tunnel {}: {}", tunnel.name, hop.name),
                index: idx + 1,
                total: total_hops,
            });
            prepared_hops.push(
                prepare_hop(
                    &self.credentials,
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

        let keepalive = u64::try_from(values.keepalive_seconds)
            .ok()
            .filter(|s| *s > 0)
            .map(Duration::from_secs);
        let connect_timeout = Duration::from_secs(
            u64::try_from(values.connect_timeout_seconds)
                .unwrap_or(1)
                .max(1),
        );
        let target_label = Some(HopLabel {
            name: format!("Tunnel {}", tunnel.name),
            index: total_hops,
            total: total_hops,
        });
        prepared_hops.push(
            prepare_hop(
                &self.credentials,
                host.clone(),
                port,
                None,
                tunnel.credential_profile_id.as_deref(),
                false,
                keepalive,
                connect_timeout,
                false,
                target_label,
            )
            .await?,
        );

        let pool_key = PoolKey {
            host: host.to_lowercase(),
            port,
            credential_profile_id: tunnel.credential_profile_id.clone(),
            jump_chain: pool_jump_key,
        };

        let host_keys = self.host_keys.clone();
        let tunnel_events = self.events.clone();
        let connection = self
            .pool
            .acquire(pool_key.clone(), &tunnel.id, || async move {
                let (session_tx, mut session_rx) = broadcast::channel::<SessionEvent>(16);
                let relay = tokio::spawn(async move {
                    while let Ok(event) = session_rx.recv().await {
                        if let SessionEvent::Prompt(prompt) = event {
                            let _ = tunnel_events.send(TunnelEvent::Prompt(prompt));
                        }
                    }
                });
                let hops: Vec<Hop> = prepared_hops
                    .into_iter()
                    .map(|prepared| Hop {
                        config: prepared.config,
                        host_keys: Arc::new(SessionHostKeys {
                            store: host_keys.clone(),
                            events: session_tx.clone(),
                            hop: prepared.hop_label,
                        }),
                        secrets: Arc::new(SessionSecrets::new(
                            prepared.stored_password,
                            session_tx.clone(),
                        )),
                    })
                    .collect();
                let res = connect_chain(hops).await.map_err(ConnectError::from);
                drop(session_tx);
                relay.abort();
                res
            })
            .await?;

        let counters = ForwardCounters::default();
        let listen_port =
            u16::try_from(tunnel.listen_port).map_err(|_| ConnectError::InvalidTarget {
                target: format!("tunnel {} port", tunnel.name),
            })?;
        let forward = start_forward_on(&connection, tunnel, listen_port, counters.clone())
            .await
            .map_err(ConnectError::from);
        match forward {
            Ok(handle) => Ok((pool_key, connection, handle, counters)),
            Err(error) => {
                self.pool.release(&pool_key, &tunnel.id, false).await;
                Err(error)
            }
        }
    }
}

/// Start one [`Tunnel`] forward (local, remote, or dynamic) on `connection`.
pub(crate) async fn start_forward_on(
    connection: &SshConnection,
    tunnel: &Tunnel,
    listen_port: u16,
    counters: ForwardCounters,
) -> Result<ForwardHandle, SshError> {
    match tunnel.direction {
        TunnelDirection::Local => {
            let remote_host = tunnel
                .target_host
                .clone()
                .filter(|h| !h.trim().is_empty())
                .unwrap_or_else(|| "localhost".to_owned());
            let remote_port = u16::try_from(tunnel.target_port.unwrap_or(0)).map_err(|_| {
                SshError::ForwardRefused {
                    target: tunnel.name.clone(),
                }
            })?;
            connection
                .start_local_forward(
                    &tunnel.listen_host,
                    listen_port,
                    remote_host,
                    remote_port,
                    counters,
                )
                .await
        }
        TunnelDirection::Remote => {
            let local_host = tunnel
                .target_host
                .clone()
                .filter(|h| !h.trim().is_empty())
                .unwrap_or_else(|| "localhost".to_owned());
            let local_port = u16::try_from(tunnel.target_port.unwrap_or(0)).map_err(|_| {
                SshError::ForwardRefused {
                    target: tunnel.name.clone(),
                }
            })?;
            connection
                .start_remote_forward(
                    &tunnel.listen_host,
                    listen_port,
                    local_host,
                    local_port,
                    counters,
                )
                .await
        }
        TunnelDirection::Dynamic => {
            connection
                .start_dynamic_forward(&tunnel.listen_host, listen_port, counters)
                .await
        }
    }
}

/// Validate a tunnel or per-session forward before persisting.
fn validate_tunnel(tunnel: &Tunnel) -> Result<(), BackendError> {
    if tunnel.name.trim().is_empty() {
        return Err(BackendError::InvalidInput {
            field: "name".to_owned(),
        });
    }
    if matches!(
        tunnel.direction,
        TunnelDirection::Local | TunnelDirection::Dynamic
    ) && !is_loopback_bind(&tunnel.listen_host)
    {
        return Err(BackendError::InvalidInput {
            field: "bind address (must be loopback)".to_owned(),
        });
    }
    if !limits::PORT.contains(&tunnel.listen_port) {
        return Err(BackendError::InvalidInput {
            field: "local port".to_owned(),
        });
    }
    if !limits::TUNNEL_MAX_RETRIES.contains(&tunnel.max_retries) {
        return Err(BackendError::InvalidInput {
            field: "max retries".to_owned(),
        });
    }
    if matches!(
        tunnel.direction,
        TunnelDirection::Local | TunnelDirection::Remote
    ) {
        if tunnel
            .target_host
            .as_deref()
            .is_none_or(|h| h.trim().is_empty())
        {
            return Err(BackendError::InvalidInput {
                field: "remote host".to_owned(),
            });
        }
        if !tunnel
            .target_port
            .is_some_and(|port| limits::PORT.contains(&port))
        {
            return Err(BackendError::InvalidInput {
                field: "remote port".to_owned(),
            });
        }
    }
    if tunnel.is_standalone() {
        if tunnel.host.as_deref().is_none_or(|h| h.trim().is_empty()) {
            return Err(BackendError::InvalidInput {
                field: "SSH host".to_owned(),
            });
        }
        if let Some(port) = tunnel.port
            && !limits::PORT.contains(&port)
        {
            return Err(BackendError::InvalidInput {
                field: "SSH port".to_owned(),
            });
        }
    }
    Ok(())
}

#[async_trait]
impl TunnelService for LocalTunnels {
    async fn list(&self) -> Result<Vec<TunnelSnapshot>, BackendError> {
        let standalone = self
            .db
            .run("loading tunnels", |store| store.tunnels().list_standalone())
            .await?;
        let states = self
            .states
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut snapshots: Vec<TunnelSnapshot> = standalone
            .into_iter()
            .map(|tunnel| {
                let state = states.get(&tunnel.id).cloned().unwrap_or_default();
                let via_host = tunnel.host.clone().unwrap_or_default();
                TunnelSnapshot {
                    tunnel,
                    status: state.status,
                    uptime_secs: state.connected_at.map(|since| since.elapsed().as_secs()),
                    bytes_tx: state.counters.tx(),
                    bytes_rx: state.counters.rx(),
                    last_error: state.last_error,
                    retry_count: state.retry_count,
                    via_host,
                }
            })
            .collect();

        let active_session = self
            .session_forwards
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for forwards in active_session.into_values() {
            for entry in forwards {
                snapshots.push(TunnelSnapshot {
                    tunnel: entry.tunnel,
                    status: TunnelStatus::Connected,
                    uptime_secs: Some(entry.connected_at.elapsed().as_secs()),
                    bytes_tx: entry.counters.tx(),
                    bytes_rx: entry.counters.rx(),
                    last_error: None,
                    retry_count: 0,
                    via_host: entry.via_host,
                });
            }
        }
        Ok(snapshots)
    }

    async fn list_for_session(&self, session_id: &str) -> Result<Vec<Tunnel>, BackendError> {
        let session_id = session_id.to_owned();
        self.db
            .run("loading session port forwards", move |store| {
                store.tunnels().list_for_session(&session_id)
            })
            .await
    }

    async fn save(&self, mut tunnel: Tunnel) -> Result<Tunnel, BackendError> {
        tunnel.name = tunnel.name.trim().to_owned();
        tunnel.listen_host = if tunnel.listen_host.trim().is_empty() {
            "127.0.0.1".to_owned()
        } else {
            tunnel.listen_host.trim().to_owned()
        };
        if tunnel.direction == TunnelDirection::Dynamic {
            tunnel.target_host = None;
            tunnel.target_port = None;
        }
        validate_tunnel(&tunnel)?;
        let jh = tunnel.jump_host_id.clone();
        let js = tunnel.jump_session_id.clone();
        let tid = tunnel.id.clone();
        self.db
            .run("validating tunnel jump", move |store| {
                Ok(validate_profile_jump_save(
                    store,
                    &tid,
                    jh.as_deref(),
                    js.as_deref(),
                ))
            })
            .await??;

        let id = tunnel.id.clone();
        let stamp = now();
        let saved = self
            .db
            .run("saving a tunnel", move |store| {
                let repo = store.tunnels();
                if repo.get(&id)?.is_some() {
                    repo.update(
                        &id,
                        TunnelPatch {
                            name: RequiredPatch::Set(tunnel.name),
                            session_id: tunnel.session_id.map_or(Patch::Clear, Patch::Set),
                            host: tunnel.host.map_or(Patch::Clear, Patch::Set),
                            port: tunnel.port.map_or(Patch::Clear, Patch::Set),
                            credential_profile_id: tunnel
                                .credential_profile_id
                                .map_or(Patch::Clear, Patch::Set),
                            jump_host_id: tunnel.jump_host_id.map_or(Patch::Clear, Patch::Set),
                            jump_session_id: tunnel
                                .jump_session_id
                                .map_or(Patch::Clear, Patch::Set),
                            direction: RequiredPatch::Set(tunnel.direction),
                            listen_host: RequiredPatch::Set(tunnel.listen_host),
                            listen_port: RequiredPatch::Set(tunnel.listen_port),
                            target_host: tunnel.target_host.map_or(Patch::Clear, Patch::Set),
                            target_port: tunnel.target_port.map_or(Patch::Clear, Patch::Set),
                            enabled: RequiredPatch::Set(tunnel.enabled),
                            auto_start: RequiredPatch::Set(tunnel.auto_start),
                            auto_reconnect: RequiredPatch::Set(tunnel.auto_reconnect),
                            max_retries: RequiredPatch::Set(tunnel.max_retries),
                        },
                        stamp,
                    )?;
                } else {
                    repo.create(&NewTunnel {
                        id: id.clone(),
                        name: tunnel.name,
                        session_id: tunnel.session_id,
                        host: tunnel.host,
                        port: tunnel.port,
                        credential_profile_id: tunnel.credential_profile_id,
                        jump_host_id: tunnel.jump_host_id,
                        jump_session_id: tunnel.jump_session_id,
                        direction: tunnel.direction,
                        listen_host: tunnel.listen_host,
                        listen_port: tunnel.listen_port,
                        target_host: tunnel.target_host,
                        target_port: tunnel.target_port,
                        enabled: tunnel.enabled,
                        auto_start: tunnel.auto_start,
                        auto_reconnect: tunnel.auto_reconnect,
                        max_retries: tunnel.max_retries,
                        created_at: stamp,
                        updated_at: stamp,
                    })?;
                }
                repo.get(&id)
            })
            .await?
            .ok_or_else(|| BackendError::NotFound {
                resource: "tunnel".to_owned(),
            })?;
        let _ = self.events.send(TunnelEvent::Updated);
        Ok(saved)
    }

    async fn replace_session_forwards(
        &self,
        session_id: &str,
        forwards: Vec<Tunnel>,
    ) -> Result<Vec<Tunnel>, BackendError> {
        let mut normalized = Vec::with_capacity(forwards.len());
        for mut fwd in forwards {
            fwd.session_id = Some(session_id.to_owned());
            if fwd.name.trim().is_empty() {
                fwd.name = fwd.spec();
            }
            fwd.listen_host = if fwd.listen_host.trim().is_empty() {
                "127.0.0.1".to_owned()
            } else {
                fwd.listen_host.trim().to_owned()
            };
            if fwd.direction == TunnelDirection::Dynamic {
                fwd.target_host = None;
                fwd.target_port = None;
            }
            validate_tunnel(&fwd)?;
            normalized.push(fwd);
        }
        let sid = session_id.to_owned();
        let stamp = now();
        let result = self
            .db
            .run("saving session port forwards", move |store| {
                let repo = store.tunnels();
                for existing in repo.list_for_session(&sid)? {
                    repo.delete(&existing.id)?;
                }
                for fwd in normalized {
                    repo.create(&NewTunnel {
                        id: fwd.id,
                        name: fwd.name,
                        session_id: Some(sid.clone()),
                        host: None,
                        port: None,
                        credential_profile_id: None,
                        jump_host_id: None,
                        jump_session_id: None,
                        direction: fwd.direction,
                        listen_host: fwd.listen_host,
                        listen_port: fwd.listen_port,
                        target_host: fwd.target_host,
                        target_port: fwd.target_port,
                        enabled: fwd.enabled,
                        auto_start: false,
                        auto_reconnect: false,
                        max_retries: 0,
                        created_at: stamp,
                        updated_at: stamp,
                    })?;
                }
                repo.list_for_session(&sid)
            })
            .await?;
        let _ = self.events.send(TunnelEvent::Updated);
        Ok(result)
    }

    async fn delete(&self, id: &str) -> Result<bool, BackendError> {
        self.stop_task(id);
        self.states
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        let row_id = id.to_owned();
        let deleted = self
            .db
            .run("deleting a tunnel", move |store| {
                store.tunnels().delete(&row_id)
            })
            .await?;
        let _ = self.events.send(TunnelEvent::Updated);
        Ok(deleted)
    }

    async fn start(&self, id: &str) -> Result<(), BackendError> {
        let row_id = id.to_owned();
        let tunnel = self
            .db
            .run("loading a tunnel", move |store| {
                store.tunnels().get(&row_id)
            })
            .await?
            .ok_or_else(|| BackendError::NotFound {
                resource: "tunnel".to_owned(),
            })?;
        if !tunnel.is_standalone() {
            return Err(BackendError::InvalidInput {
                field: "tunnel (per-session forwards start with their session)".to_owned(),
            });
        }
        self.spawn_tunnel(tunnel);
        Ok(())
    }

    async fn stop(&self, id: &str) -> Result<(), BackendError> {
        self.stop_task(id);
        self.set_state(id, |state| {
            state.status = TunnelStatus::Disconnected;
            state.connected_at = None;
            state.retry_count = 0;
            state.waiting_for_vault = false;
        });
        Ok(())
    }

    async fn reconnect(&self, id: &str) -> Result<(), BackendError> {
        self.stop(id).await?;
        self.start(id).await
    }

    fn start_auto_tunnels(&self) {
        let this = self.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let Ok(tunnels) = this
                    .db
                    .run("loading auto-start tunnels", |store| {
                        store.tunnels().list_standalone()
                    })
                    .await
                else {
                    return;
                };
                for tunnel in tunnels.into_iter().filter(|t| t.auto_start) {
                    this.spawn_tunnel(tunnel);
                }
            });
        }
    }

    fn events(&self) -> broadcast::Receiver<TunnelEvent> {
        self.events.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_follows_1_2_4_8_16_32_60_schedule() {
        let schedule: Vec<u64> = (1..=9).map(|n| backoff_delay(n).as_secs()).collect();
        assert_eq!(schedule, vec![1, 2, 4, 8, 16, 32, 60, 60, 60]);
    }
}
