//! Agent connection: `SSH_AUTH_SOCK` on Unix, Pageant on Windows.

use russh::keys::agent::client::{AgentClient, AgentStream};

use crate::config::AgentLocation;

/// A connected agent whose stream type is erased.
pub(crate) type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

/// Connect to the agent at `location`.
#[cfg(unix)]
pub(crate) async fn connect(location: &AgentLocation) -> Result<Agent, russh::keys::Error> {
    let client = match location {
        AgentLocation::Default => AgentClient::connect_env().await?,
        AgentLocation::Path(path) => AgentClient::connect_uds(path).await?,
    };
    Ok(client.dynamic())
}

/// Connect to the agent at `location`.
#[cfg(windows)]
pub(crate) async fn connect(location: &AgentLocation) -> Result<Agent, russh::keys::Error> {
    match location {
        AgentLocation::Default => Ok(AgentClient::connect_pageant().await?.dynamic()),
        AgentLocation::Path(path) => Ok(AgentClient::connect_named_pipe(path).await?.dynamic()),
    }
}

/// Whether an SSH agent at `location` can currently be connected to.
pub async fn is_reachable(location: &AgentLocation) -> bool {
    connect(location).await.is_ok()
}

/// Quick, non-blocking check of whether a default SSH agent appears configured
/// on this machine (used to decide whether to show the agent-forwarding switch).
#[cfg(unix)]
#[must_use]
pub fn default_agent_configured() -> bool {
    std::env::var_os("SSH_AUTH_SOCK")
        .filter(|value| !value.is_empty())
        .is_some_and(|path| std::path::Path::new(&path).exists())
}

/// Quick, non-blocking check of whether a default SSH agent appears configured
/// on Windows (Pageant or OpenSSH agent pipe).
#[cfg(windows)]
#[must_use]
pub fn default_agent_configured() -> bool {
    std::env::var_os("SSH_AUTH_SOCK").is_some_and(|value| !value.is_empty())
        || std::path::Path::new(r"\\.\pipe\openssh-ssh-agent").exists()
}
