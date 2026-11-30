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
