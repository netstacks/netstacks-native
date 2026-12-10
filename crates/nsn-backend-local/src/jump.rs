//! Jump-chain validation, in-use checks, and hop resolution (`docs/11` M2-T5).

use std::collections::HashSet;

use nsn_core::{BackendError, ConnectError, SessionProtocol, limits::MAX_JUMP_HOPS};
use nsn_store::{Store, StoreError};

/// A reference to either a dedicated jump host or a saved SSH session used as a jump.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum JumpRef {
    /// A row in `jump_hosts`.
    JumpHost(String),
    /// A row in `saved_sessions` with `protocol = 'ssh'`.
    Session(String),
}

impl JumpRef {
    /// Combine an optional `(jump_host_id, jump_session_id)` pair.
    ///
    /// Returns `Err` when both are set simultaneously.
    pub(crate) fn from_pair(
        jump_host_id: Option<&str>,
        jump_session_id: Option<&str>,
    ) -> Result<Option<Self>, BackendError> {
        match (
            jump_host_id.filter(|id| !id.trim().is_empty()),
            jump_session_id.filter(|id| !id.trim().is_empty()),
        ) {
            (Some(_), Some(_)) => Err(BackendError::InvalidInput {
                field: "jump host".to_owned(),
            }),
            (Some(id), None) => Ok(Some(Self::JumpHost(id.to_owned()))),
            (None, Some(id)) => Ok(Some(Self::Session(id.to_owned()))),
            (None, None) => Ok(None),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::JumpHost(id) => format!("Jump host {id}"),
            Self::Session(id) => format!("Jump session {id}"),
        }
    }
}

/// One resolved intermediate SSH jump hop, ready for credential and config preparation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HopSpec {
    /// Display name shown in host-key prompts and Session details.
    pub(crate) name: String,
    /// Host name or IP literal.
    pub(crate) host: String,
    /// Optional TCP port (`None` falls back to the hop profile's default port, then 22).
    pub(crate) port: Option<i64>,
    /// Optional credential profile id for this hop.
    pub(crate) credential_profile_id: Option<String>,
    /// Whether legacy SSH algorithms are enabled on this hop.
    pub(crate) legacy_algorithms: bool,
    /// Optional keepalive override on this hop.
    pub(crate) keepalive_seconds: Option<i64>,
}

/// Find the names of all jump hosts, sessions, and credential profiles that use `jump_host_id`.
pub(crate) fn jump_host_users(
    store: &Store,
    jump_host_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut users = Vec::new();
    for hop in store.jump_hosts().list()? {
        if hop.parent_jump_host_id.as_deref() == Some(jump_host_id) {
            users.push(format!("jump host {}", hop.name));
        }
    }
    for session in store.saved_sessions().list()? {
        if session.jump_host_id.as_deref() == Some(jump_host_id) {
            users.push(format!("session {}", session.name));
        }
    }
    for profile in store.credential_profiles().list()? {
        if profile.jump_host_id.as_deref() == Some(jump_host_id) {
            users.push(format!("profile {}", profile.name));
        }
    }
    for tunnel in store.tunnels().list_standalone()? {
        if tunnel.jump_host_id.as_deref() == Some(jump_host_id) {
            users.push(format!("tunnel {}", tunnel.name));
        }
    }
    Ok(users)
}

/// Find the names of all sessions, credential profiles, and tunnels that use `session_id` as a jump session.
pub(crate) fn session_jump_users(
    store: &Store,
    session_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut users = Vec::new();
    for session in store.saved_sessions().list()? {
        if session.id != session_id && session.jump_session_id.as_deref() == Some(session_id) {
            users.push(format!("session {}", session.name));
        }
    }
    for profile in store.credential_profiles().list()? {
        if profile.jump_session_id.as_deref() == Some(session_id) {
            users.push(format!("profile {}", profile.name));
        }
    }
    for tunnel in store.tunnels().list_standalone()? {
        if tunnel.jump_session_id.as_deref() == Some(session_id) {
            users.push(format!("tunnel {}", tunnel.name));
        }
    }
    Ok(users)
}

/// Validate a jump host save: no self-cycle, no loop, and depth at most `MAX_JUMP_HOPS`.
pub(crate) fn validate_jump_host_save(
    store: &Store,
    id: &str,
    parent_jump_host_id: Option<&str>,
) -> Result<(), BackendError> {
    let Some(parent) = parent_jump_host_id.filter(|parent| !parent.trim().is_empty()) else {
        return Ok(());
    };
    if parent == id {
        return Err(BackendError::InvalidInput {
            field: "through jump host (cannot jump through itself)".to_owned(),
        });
    }
    let hops = store
        .jump_hosts()
        .list()
        .map_err(|_| BackendError::InvalidInput {
            field: "through jump host".to_owned(),
        })?;
    let mut visited = HashSet::new();
    visited.insert(id.to_owned());
    let mut cursor = Some(parent);
    let mut depth = 1_usize; // `id` itself is hop 1
    while let Some(current_id) = cursor {
        if !visited.insert(current_id.to_owned()) {
            return Err(BackendError::InvalidInput {
                field: "through jump host (jump chain contains a cycle)".to_owned(),
            });
        }
        depth += 1;
        if depth > MAX_JUMP_HOPS {
            return Err(BackendError::InvalidInput {
                field: format!("through jump host (maximum {MAX_JUMP_HOPS} hops)"),
            });
        }
        let Some(hop) = hops.iter().find(|hop| hop.id == current_id) else {
            return Err(BackendError::InvalidInput {
                field: "through jump host".to_owned(),
            });
        };
        cursor = hop.parent_jump_host_id.as_deref();
    }
    // Also check if any existing jump host chaining through `id` would now exceed MAX_JUMP_HOPS.
    for existing in &hops {
        if existing.id == id {
            continue;
        }
        let mut seen = HashSet::new();
        seen.insert(existing.id.clone());
        let mut next = if existing.parent_jump_host_id.as_deref() == Some(id) {
            Some(parent.to_owned())
        } else {
            existing.parent_jump_host_id.clone()
        };
        let mut total = if existing.parent_jump_host_id.as_deref() == Some(id) {
            2
        } else {
            1
        };
        while let Some(cur) = next {
            if !seen.insert(cur.clone()) {
                return Err(BackendError::InvalidInput {
                    field: "through jump host (jump chain contains a cycle)".to_owned(),
                });
            }
            total += 1;
            if total > MAX_JUMP_HOPS {
                return Err(BackendError::InvalidInput {
                    field: format!("through jump host (maximum {MAX_JUMP_HOPS} hops)"),
                });
            }
            if cur == id {
                next = Some(parent.to_owned());
            } else {
                next = hops
                    .iter()
                    .find(|hop| hop.id == cur)
                    .and_then(|hop| hop.parent_jump_host_id.clone());
            }
        }
    }
    Ok(())
}

/// Validate a saved session's jump settings before persisting.
pub(crate) fn validate_session_jump_save(
    store: &Store,
    session_id: &str,
    jump_host_id: Option<&str>,
    jump_session_id: Option<&str>,
    jump_direct: bool,
) -> Result<(), BackendError> {
    let chosen = JumpRef::from_pair(jump_host_id, jump_session_id)?;
    if jump_direct && chosen.is_some() {
        return Err(BackendError::InvalidInput {
            field: "jump host".to_owned(),
        });
    }
    let Some(start) = chosen else {
        return Ok(());
    };
    if matches!(&start, JumpRef::Session(id) if id == session_id) {
        return Err(BackendError::InvalidInput {
            field: "jump host (session cannot jump through itself)".to_owned(),
        });
    }
    validate_chain_from(store, start, Some(session_id))
}

/// Validate a credential profile's default jump settings before persisting.
pub(crate) fn validate_profile_jump_save(
    store: &Store,
    profile_id: &str,
    jump_host_id: Option<&str>,
    jump_session_id: Option<&str>,
) -> Result<(), BackendError> {
    let Some(start) = JumpRef::from_pair(jump_host_id, jump_session_id)? else {
        return Ok(());
    };
    if let JumpRef::Session(ref sid) = start {
        // Check whether that session itself relies on this profile without overriding its jump.
        if let Ok(Some(session)) = store.saved_sessions().get(sid)
            && !session.jump_direct
            && session.jump_host_id.is_none()
            && session.jump_session_id.is_none()
            && session.credential_profile_id.as_deref() == Some(profile_id)
        {
            return Err(BackendError::InvalidInput {
                field: "default jump (jump chain contains a cycle)".to_owned(),
            });
        }
    }
    validate_chain_from(store, start, None)
}

fn validate_chain_from(
    store: &Store,
    start: JumpRef,
    origin_session_id: Option<&str>,
) -> Result<(), BackendError> {
    match resolve_chain(store, Some(start), "jump chain", origin_session_id) {
        Ok(_) => Ok(()),
        Err(ConnectError::JumpCycle { .. }) => Err(BackendError::InvalidInput {
            field: "jump host (jump chain contains a cycle)".to_owned(),
        }),
        Err(ConnectError::JumpDepthExceeded { max, .. }) => Err(BackendError::InvalidInput {
            field: format!("jump host (maximum {max} hops)"),
        }),
        Err(_) => Err(BackendError::InvalidInput {
            field: "jump host".to_owned(),
        }),
    }
}

/// Resolve the intermediate jump chain starting from `start` (closest jump to the target).
///
/// Returns hops ordered from outermost bastion (connected directly over TCP) to
/// innermost hop (forwarding directly to the target). Returns an empty `Vec` for
/// direct connections.
pub(crate) fn resolve_chain(
    store: &Store,
    start: Option<JumpRef>,
    target_label: &str,
    origin_session_id: Option<&str>,
) -> Result<Vec<HopSpec>, ConnectError> {
    let Some(first) = start else {
        return Ok(Vec::new());
    };
    let mut visited = HashSet::new();
    if let Some(origin) = origin_session_id {
        visited.insert(JumpRef::Session(origin.to_owned()));
    }
    let mut reverse_hops = Vec::new();
    let mut cursor = Some(first);

    while let Some(node) = cursor {
        if !visited.insert(node.clone()) {
            return Err(ConnectError::JumpCycle {
                target: target_label.to_owned(),
            });
        }
        if reverse_hops.len() >= MAX_JUMP_HOPS {
            return Err(ConnectError::JumpDepthExceeded {
                target: target_label.to_owned(),
                max: MAX_JUMP_HOPS,
            });
        }
        match node {
            JumpRef::JumpHost(ref id) => {
                let hop = store
                    .jump_hosts()
                    .get(id)
                    .map_err(|_| ConnectError::JumpMissing { hop: node.label() })?
                    .ok_or_else(|| ConnectError::JumpMissing { hop: node.label() })?;
                reverse_hops.push(HopSpec {
                    name: hop.name,
                    host: hop.host,
                    port: Some(hop.port),
                    credential_profile_id: hop.credential_profile_id,
                    legacy_algorithms: false,
                    keepalive_seconds: None,
                });
                cursor = hop.parent_jump_host_id.map(JumpRef::JumpHost);
            }
            JumpRef::Session(ref id) => {
                let session = store
                    .saved_sessions()
                    .get(id)
                    .map_err(|_| ConnectError::JumpMissing { hop: node.label() })?
                    .ok_or_else(|| ConnectError::JumpMissing { hop: node.label() })?;
                if session.protocol != SessionProtocol::Ssh {
                    return Err(ConnectError::InvalidTarget {
                        target: format!("jump session {} is not SSH", session.name),
                    });
                }
                let host = session
                    .host
                    .filter(|host| !host.trim().is_empty())
                    .ok_or_else(|| ConnectError::InvalidTarget {
                        target: format!("jump session {} has no host", session.name),
                    })?;
                let next_jump = if session.jump_direct {
                    None
                } else if let Some(jh) = session.jump_host_id {
                    Some(JumpRef::JumpHost(jh))
                } else if let Some(js) = session.jump_session_id {
                    Some(JumpRef::Session(js))
                } else if let Some(ref pid) = session.credential_profile_id {
                    let profile = store.credential_profiles().get(pid).map_err(|_| {
                        ConnectError::JumpMissing {
                            hop: format!("Profile {pid}"),
                        }
                    })?;
                    match profile {
                        Some(p) if p.jump_host_id.is_some() => {
                            p.jump_host_id.map(JumpRef::JumpHost)
                        }
                        Some(p) if p.jump_session_id.is_some() => {
                            p.jump_session_id.map(JumpRef::Session)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                reverse_hops.push(HopSpec {
                    name: session.name,
                    host,
                    port: session.port,
                    credential_profile_id: session.credential_profile_id,
                    legacy_algorithms: session.legacy_algorithms,
                    keepalive_seconds: session.keepalive_seconds,
                });
                cursor = next_jump;
            }
        }
    }

    reverse_hops.reverse();
    Ok(reverse_hops)
}
