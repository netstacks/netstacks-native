//! Local, remote, and dynamic (SOCKS5) SSH port forwarding (`docs/11` M2-T9).
//!
//! Local and dynamic forwards enforce loopback-only bind addresses (`127.0.0.0/8`,
//! `::1`, or `localhost`). The SOCKS5 server implements RFC 1928 with no-auth
//! (`0x00`) and `CONNECT` (`0x01`) only, supporting IPv4, IPv6, and domain targets.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use nsn_core::is_loopback_bind;
use nsn_log::{debug, warn};
use russh::client::Handle;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::error::SshError;
use crate::handler::Handler;

const SOCKS_VERSION: u8 = 0x05;
const AUTH_NO_AUTH: u8 = 0x00;
const AUTH_NO_ACCEPTABLE: u8 = 0xFF;
const CMD_CONNECT: u8 = 0x01;
const ATYP_IPV4: u8 = 0x01;
const ATYP_DOMAIN: u8 = 0x03;
const ATYP_IPV6: u8 = 0x04;
const REPLY_SUCCESS: u8 = 0x00;
const REPLY_GENERAL_FAILURE: u8 = 0x01;
const REPLY_CMD_NOT_SUPPORTED: u8 = 0x07;
const REPLY_ATYP_NOT_SUPPORTED: u8 = 0x08;

/// Byte counters updated live by an active port forward.
#[derive(Clone, Debug, Default)]
pub struct ForwardCounters {
    /// Bytes sent from client into the SSH tunnel.
    pub tx: Arc<AtomicU64>,
    /// Bytes received from the SSH tunnel back to the client.
    pub rx: Arc<AtomicU64>,
}

impl ForwardCounters {
    /// Total bytes sent.
    #[must_use]
    pub fn tx(&self) -> u64 {
        self.tx.load(Ordering::Relaxed)
    }

    /// Total bytes received.
    #[must_use]
    pub fn rx(&self) -> u64 {
        self.rx.load(Ordering::Relaxed)
    }
}

/// Destination for an active remote (`-R`) forward registered on a [`Handler`].
#[derive(Clone)]
pub(crate) struct RemoteForwardTarget {
    pub(crate) local_host: String,
    pub(crate) local_port: u16,
    pub(crate) counters: ForwardCounters,
}

/// Registry of active remote forwards on one SSH connection.
#[derive(Clone, Default)]
pub(crate) struct RemoteForwardRegistry {
    entries: Arc<Mutex<HashMap<(String, u32), RemoteForwardTarget>>>,
}

impl RemoteForwardRegistry {
    pub(crate) fn insert(&self, bind_address: String, port: u32, target: RemoteForwardTarget) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((bind_address, port), target);
    }

    pub(crate) fn remove(&self, bind_address: &str, port: u32) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(bind_address.to_owned(), port));
    }

    pub(crate) fn find(
        &self,
        connected_address: &str,
        connected_port: u32,
    ) -> Option<RemoteForwardTarget> {
        let guard = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .get(&(connected_address.to_owned(), connected_port))
            .or_else(|| {
                // Some SSH servers report "" or "127.0.0.1" when "localhost" was requested.
                guard
                    .iter()
                    .find(|((_, port), _)| *port == connected_port)
                    .map(|(_, target)| target)
            })
            .cloned()
    }
}

/// A live local, remote, or dynamic port forward. Dropping it stops the forward.
pub struct ForwardHandle {
    kind: ForwardHandleKind,
    bound_addr: Option<SocketAddr>,
    remote_port: Option<u32>,
}

enum ForwardHandleKind {
    Listener {
        stop: Arc<Notify>,
        task: JoinHandle<()>,
    },
    Remote {
        handle: Arc<Handle<Handler>>,
        registry: RemoteForwardRegistry,
        bind_address: String,
        port: u32,
        stopped: bool,
    },
}

impl ForwardHandle {
    /// Actual bound local socket address for local and dynamic forwards.
    #[must_use]
    pub const fn local_addr(&self) -> Option<SocketAddr> {
        self.bound_addr
    }

    /// Actual bound remote port for remote (`-R`) forwards.
    #[must_use]
    pub const fn remote_port(&self) -> Option<u32> {
        self.remote_port
    }

    /// Stop the forward and, for remote forwards, send `cancel-tcpip-forward`.
    pub async fn stop(mut self) {
        match &mut self.kind {
            ForwardHandleKind::Listener { stop, task } => {
                stop.notify_waiters();
                task.abort();
            }
            ForwardHandleKind::Remote {
                handle,
                registry,
                bind_address,
                port,
                stopped,
            } => {
                if !*stopped {
                    *stopped = true;
                    registry.remove(bind_address, *port);
                    let _ = handle
                        .cancel_tcpip_forward(bind_address.clone(), *port)
                        .await;
                }
            }
        }
    }
}

impl Drop for ForwardHandle {
    fn drop(&mut self) {
        match &mut self.kind {
            ForwardHandleKind::Listener { stop, task } => {
                stop.notify_waiters();
                task.abort();
            }
            ForwardHandleKind::Remote {
                handle,
                registry,
                bind_address,
                port,
                stopped,
            } => {
                if !*stopped {
                    *stopped = true;
                    registry.remove(bind_address, *port);
                    let handle = Arc::clone(handle);
                    let address = bind_address.clone();
                    let port = *port;
                    if let Ok(rt) = tokio::runtime::Handle::try_current() {
                        rt.spawn(async move {
                            let _ = handle.cancel_tcpip_forward(address, port).await;
                        });
                    }
                }
            }
        }
    }
}

/// Start a local (`-L`) port forward bound to `bind_address:local_port`.
///
/// # Errors
/// Returns [`SshError::ForwardBindRefused`] if `bind_address` is not loopback or
/// cannot be bound.
pub(crate) async fn start_local(
    handle: Arc<Handle<Handler>>,
    bind_address: &str,
    local_port: u16,
    remote_host: String,
    remote_port: u16,
    counters: ForwardCounters,
) -> Result<ForwardHandle, SshError> {
    if !is_loopback_bind(bind_address) {
        return Err(SshError::ForwardBindRefused {
            address: bind_address.to_owned(),
        });
    }
    let listener = TcpListener::bind((bind_address, local_port))
        .await
        .map_err(|_| SshError::ForwardBindRefused {
            address: format!("{bind_address}:{local_port}"),
        })?;
    let bound_addr = listener.local_addr().ok();
    let stop = Arc::new(Notify::new());
    let task_stop = Arc::clone(&stop);
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                () = task_stop.notified() => break,
                accepted = listener.accept() => match accepted {
                    Ok((stream, peer)) => {
                        let handle = Arc::clone(&handle);
                        let remote_host = remote_host.clone();
                        let counters = counters.clone();
                        tokio::spawn(async move {
                            let origin_ip = peer.ip().to_string();
                            let origin_port = u32::from(peer.port());
                            match handle
                                .channel_open_direct_tcpip(
                                    remote_host,
                                    u32::from(remote_port),
                                    origin_ip,
                                    origin_port,
                                )
                                .await
                            {
                                Ok(channel) => {
                                    bridge_counted(stream, channel.into_stream(), &counters).await;
                                }
                                Err(_) => {
                                    debug!("local forward direct-tcpip channel refused");
                                }
                            }
                        });
                    }
                    Err(_) => break,
                }
            }
        }
    });
    Ok(ForwardHandle {
        kind: ForwardHandleKind::Listener { stop, task },
        bound_addr,
        remote_port: None,
    })
}

/// Start a remote (`-R`) port forward via `tcpip-forward`.
///
/// # Errors
/// Returns [`SshError::ForwardRefused`] if the SSH server declines `tcpip-forward`.
pub(crate) async fn start_remote(
    handle: Arc<Handle<Handler>>,
    registry: RemoteForwardRegistry,
    bind_address: &str,
    remote_port: u16,
    local_host: String,
    local_port: u16,
    counters: ForwardCounters,
) -> Result<ForwardHandle, SshError> {
    let target = RemoteForwardTarget {
        local_host,
        local_port,
        counters,
    };
    let requested = u32::from(remote_port);
    if requested != 0 {
        registry.insert(bind_address.to_owned(), requested, target.clone());
    }
    let bound = if let Ok(port) = handle
        .tcpip_forward(bind_address.to_owned(), requested)
        .await
    {
        let actual = if port == 0 { requested } else { port };
        if actual != requested {
            if requested != 0 {
                registry.remove(bind_address, requested);
            }
            registry.insert(bind_address.to_owned(), actual, target);
        }
        actual
    } else {
        if requested != 0 {
            registry.remove(bind_address, requested);
        }
        return Err(SshError::ForwardRefused {
            target: format!("{bind_address}:{remote_port}"),
        });
    };
    Ok(ForwardHandle {
        kind: ForwardHandleKind::Remote {
            handle,
            registry,
            bind_address: bind_address.to_owned(),
            port: bound,
            stopped: false,
        },
        bound_addr: None,
        remote_port: Some(bound),
    })
}

/// Start a dynamic (`-D`) SOCKS5 proxy bound to `bind_address:local_port`.
///
/// # Errors
/// Returns [`SshError::ForwardBindRefused`] if `bind_address` is not loopback or
/// cannot be bound.
pub(crate) async fn start_dynamic(
    handle: Arc<Handle<Handler>>,
    bind_address: &str,
    local_port: u16,
    counters: ForwardCounters,
) -> Result<ForwardHandle, SshError> {
    if !is_loopback_bind(bind_address) {
        return Err(SshError::ForwardBindRefused {
            address: bind_address.to_owned(),
        });
    }
    let listener = TcpListener::bind((bind_address, local_port))
        .await
        .map_err(|_| SshError::ForwardBindRefused {
            address: format!("{bind_address}:{local_port}"),
        })?;
    let bound_addr = listener.local_addr().ok();
    let stop = Arc::new(Notify::new());
    let task_stop = Arc::clone(&stop);
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                () = task_stop.notified() => break,
                accepted = listener.accept() => match accepted {
                    Ok((stream, peer)) => {
                        let handle = Arc::clone(&handle);
                        let counters = counters.clone();
                        tokio::spawn(async move {
                            if let Err(reason) = serve_socks5(handle, stream, peer, &counters).await {
                                debug!(reason = reason, "SOCKS5 connection ended");
                            }
                        });
                    }
                    Err(_) => break,
                }
            }
        }
    });
    Ok(ForwardHandle {
        kind: ForwardHandleKind::Listener { stop, task },
        bound_addr,
        remote_port: None,
    })
}

/// Handle one incoming `forwarded-tcpip` channel from the SSH server.
pub(crate) async fn bridge_remote_target(
    channel: russh::Channel<russh::client::Msg>,
    target: RemoteForwardTarget,
) {
    let Ok(local) = TcpStream::connect((target.local_host.as_str(), target.local_port)).await
    else {
        warn!("remote forward could not connect to local target");
        let _ = channel.close().await;
        return;
    };
    bridge_counted(local, channel.into_stream(), &target.counters).await;
}

/// RFC 1928 SOCKS5 CONNECT-only, no-auth handler.
async fn serve_socks5(
    handle: Arc<Handle<Handler>>,
    mut stream: TcpStream,
    peer: SocketAddr,
    counters: &ForwardCounters,
) -> Result<(), &'static str> {
    let mut greeting = [0_u8; 2];
    stream
        .read_exact(&mut greeting)
        .await
        .map_err(|_| "short greeting")?;
    if greeting[0] != SOCKS_VERSION {
        return Err("unsupported SOCKS version");
    }
    let mut methods = vec![0_u8; usize::from(greeting[1])];
    stream
        .read_exact(&mut methods)
        .await
        .map_err(|_| "short methods")?;
    if !methods.contains(&AUTH_NO_AUTH) {
        let _ = stream.write_all(&[SOCKS_VERSION, AUTH_NO_ACCEPTABLE]).await;
        return Err("no-auth method not offered");
    }
    stream
        .write_all(&[SOCKS_VERSION, AUTH_NO_AUTH])
        .await
        .map_err(|_| "auth reply failed")?;

    let mut request = [0_u8; 4];
    stream
        .read_exact(&mut request)
        .await
        .map_err(|_| "short request")?;
    if request[0] != SOCKS_VERSION {
        return Err("invalid request version");
    }
    let target_host = match request[3] {
        ATYP_IPV4 => {
            let mut octets = [0_u8; 4];
            stream
                .read_exact(&mut octets)
                .await
                .map_err(|_| "short ipv4")?;
            Ipv4Addr::from(octets).to_string()
        }
        ATYP_DOMAIN => {
            let mut len = [0_u8; 1];
            stream
                .read_exact(&mut len)
                .await
                .map_err(|_| "short domain len")?;
            let mut domain = vec![0_u8; usize::from(len[0])];
            stream
                .read_exact(&mut domain)
                .await
                .map_err(|_| "short domain")?;
            String::from_utf8(domain).map_err(|_| "invalid domain utf8")?
        }
        ATYP_IPV6 => {
            let mut octets = [0_u8; 16];
            stream
                .read_exact(&mut octets)
                .await
                .map_err(|_| "short ipv6")?;
            Ipv6Addr::from(octets).to_string()
        }
        _ => {
            let _ = send_socks_reply(&mut stream, REPLY_ATYP_NOT_SUPPORTED).await;
            return Err("unsupported address type");
        }
    };
    let mut port_bytes = [0_u8; 2];
    stream
        .read_exact(&mut port_bytes)
        .await
        .map_err(|_| "short port")?;
    let target_port = u16::from_be_bytes(port_bytes);

    // The whole request is read before refusing it: a close with unread
    // request bytes makes Windows reset the connection and the client loses
    // the reply.
    if request[1] != CMD_CONNECT {
        let _ = send_socks_reply(&mut stream, REPLY_CMD_NOT_SUPPORTED).await;
        return Err("unsupported SOCKS command");
    }

    let Ok(channel) = handle
        .channel_open_direct_tcpip(
            target_host,
            u32::from(target_port),
            peer.ip().to_string(),
            u32::from(peer.port()),
        )
        .await
    else {
        let _ = send_socks_reply(&mut stream, REPLY_GENERAL_FAILURE).await;
        return Err("direct-tcpip refused");
    };
    send_socks_reply(&mut stream, REPLY_SUCCESS)
        .await
        .map_err(|_| "success reply failed")?;
    bridge_counted(stream, channel.into_stream(), counters).await;
    Ok(())
}

async fn send_socks_reply(stream: &mut TcpStream, code: u8) -> std::io::Result<()> {
    let reply = [SOCKS_VERSION, code, 0x00, ATYP_IPV4, 0, 0, 0, 0, 0, 0];
    stream.write_all(&reply).await
}

/// Copy bytes bidirectionally between `local` and `remote`, updating `counters`.
async fn bridge_counted<L, R>(local: L, remote: R, counters: &ForwardCounters)
where
    L: AsyncRead + AsyncWrite + Unpin,
    R: AsyncRead + AsyncWrite + Unpin,
{
    let (mut local_read, mut local_write) = tokio::io::split(local);
    let (mut remote_read, mut remote_write) = tokio::io::split(remote);
    let tx = Arc::clone(&counters.tx);
    let rx = Arc::clone(&counters.rx);
    let client_to_remote = async {
        let mut buf = vec![0_u8; 16 * 1024];
        while let Ok(read) = local_read.read(&mut buf).await {
            if read == 0 {
                break;
            }
            tx.fetch_add(read as u64, Ordering::Relaxed);
            if remote_write.write_all(&buf[..read]).await.is_err() {
                break;
            }
        }
        let _ = remote_write.shutdown().await;
    };
    let remote_to_client = async {
        let mut buf = vec![0_u8; 16 * 1024];
        while let Ok(read) = remote_read.read(&mut buf).await {
            if read == 0 {
                break;
            }
            rx.fetch_add(read as u64, Ordering::Relaxed);
            if local_write.write_all(&buf[..read]).await.is_err() {
                break;
            }
        }
        let _ = local_write.shutdown().await;
    };
    tokio::join!(client_to_remote, remote_to_client);
}
