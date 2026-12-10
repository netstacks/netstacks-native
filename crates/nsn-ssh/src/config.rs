//! Connection configuration and algorithm policy.

use std::borrow::Cow;
use std::path::PathBuf;
use std::time::Duration;

use nsn_core::{HostKeyEndpoint, Secret, TermSize};
use russh::keys::Algorithm;
use russh::{Preferred, cipher, kex, mac};

/// Default time allowed for the TCP connection.
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Where to find an SSH agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentLocation {
    /// `SSH_AUTH_SOCK` on Unix, Pageant on Windows.
    Default,
    /// A Unix-domain socket path, or a Windows named-pipe name.
    Path(PathBuf),
}

/// One step of the authentication chain.
///
/// Methods are tried in order until one succeeds.
#[derive(Debug)]
pub enum AuthMethod {
    /// Password, obtained from the [`crate::SecretSource`] as a password prompt.
    Password,
    /// A private key in OpenSSH, PEM or `PuTTY` format. A passphrase is requested
    /// from the [`crate::SecretSource`] only when the key is encrypted.
    PrivateKey {
        /// Key file contents.
        key: Secret<Vec<u8>>,
    },
    /// A private key paired with an OpenSSH user certificate (`docs/11` M2-T5).
    Certificate {
        /// Private key file contents.
        key: Secret<Vec<u8>>,
        /// OpenSSH public user certificate text (`ssh-ed25519-cert-v01@openssh.com ...`).
        certificate: String,
    },
    /// Keyboard-interactive; each prompt is answered through the secret source.
    KeyboardInteractive,
    /// Sign with keys held by an SSH agent.
    Agent(AgentLocation),
}

/// Keepalive policy for a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keepalive {
    /// Idle time after which a keepalive request is sent; zero sends none.
    pub interval: Duration,
    /// Unanswered keepalives tolerated before the connection is closed.
    /// Zero never closes the connection.
    pub max_misses: usize,
}

impl Default for Keepalive {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(30),
            max_misses: 3,
        }
    }
}

/// Everything needed to establish one authenticated SSH connection.
#[derive(Debug)]
pub struct ConnectConfig {
    /// Host and port; also the host-key trust key.
    pub endpoint: HostKeyEndpoint,
    /// Remote user name.
    pub username: String,
    /// Authentication methods in the order they are tried.
    pub auth: Vec<AuthMethod>,
    /// Time allowed for the TCP connection.
    pub connect_timeout: Duration,
    /// Per-session switch that adds SHA-1, CBC and group1/group14-sha1 algorithms.
    pub legacy_algorithms: bool,
    /// Keepalive policy.
    pub keepalive: Keepalive,
    /// Opt-in SSH agent forwarding (`auth-agent@openssh.com`). `None` refuses all agent channels.
    pub agent_forwarding: Option<AgentLocation>,
}

impl ConnectConfig {
    /// A configuration with modern algorithms, a 15 s connect timeout and the
    /// default keepalive of 30 s with three tolerated misses.
    #[must_use]
    pub fn new(
        endpoint: HostKeyEndpoint,
        username: impl Into<String>,
        auth: Vec<AuthMethod>,
    ) -> Self {
        Self {
            endpoint,
            username: username.into(),
            auth,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            legacy_algorithms: false,
            keepalive: Keepalive::default(),
            agent_forwarding: None,
        }
    }
}

/// PTY and shell request parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PtyRequest {
    /// `TERM` value, for example `xterm-256color`.
    pub term: String,
    /// Initial size.
    pub size: TermSize,
}

/// Algorithm preferences: modern defaults, plus legacy ones when requested.
///
/// russh's own defaults already exclude SHA-1 key exchange, MACs and CBC
/// ciphers, but still offer the SHA-1 `ssh-rsa` host key, which is removed here.
pub(crate) fn preferred(legacy: bool) -> Preferred {
    let mut preferred = Preferred::DEFAULT;
    let mut keys: Vec<Algorithm> = preferred
        .key
        .iter()
        .filter(|algorithm| **algorithm != Algorithm::Rsa { hash: None })
        .cloned()
        .collect();
    if legacy {
        let mut kex_names = preferred.kex.to_vec();
        kex_names.extend([kex::DH_G14_SHA1, kex::DH_G1_SHA1]);
        preferred.kex = Cow::Owned(kex_names);
        let mut ciphers = preferred.cipher.to_vec();
        ciphers.extend([
            cipher::AES_256_CBC,
            cipher::AES_192_CBC,
            cipher::AES_128_CBC,
        ]);
        preferred.cipher = Cow::Owned(ciphers);
        let mut macs = preferred.mac.to_vec();
        macs.extend([mac::HMAC_SHA1_ETM, mac::HMAC_SHA1]);
        preferred.mac = Cow::Owned(macs);
        keys.push(Algorithm::Rsa { hash: None });
    }
    preferred.key = Cow::Owned(keys);
    preferred
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_defaults_exclude_sha1_and_cbc() {
        let modern = preferred(false);
        assert!(!modern.kex.contains(&kex::DH_G14_SHA1));
        assert!(!modern.kex.contains(&kex::DH_G1_SHA1));
        assert!(!modern.cipher.contains(&cipher::AES_128_CBC));
        assert!(!modern.mac.contains(&mac::HMAC_SHA1));
        assert!(!modern.key.contains(&Algorithm::Rsa { hash: None }));
        assert!(modern.key.contains(&Algorithm::Ed25519));
    }

    #[test]
    fn legacy_adds_to_the_modern_set_without_replacing_it() {
        let modern = preferred(false);
        let legacy = preferred(true);
        assert!(legacy.kex.contains(&kex::DH_G14_SHA1));
        assert!(legacy.kex.contains(&kex::DH_G1_SHA1));
        assert!(legacy.cipher.contains(&cipher::AES_256_CBC));
        assert!(legacy.mac.contains(&mac::HMAC_SHA1));
        assert!(legacy.key.contains(&Algorithm::Rsa { hash: None }));
        assert!(modern.kex.iter().all(|name| legacy.kex.contains(name)));
        assert_eq!(modern.kex[0], legacy.kex[0], "modern stays preferred");
    }

    #[test]
    fn keepalive_defaults_to_30_seconds_and_three_misses() {
        assert_eq!(
            Keepalive::default(),
            Keepalive {
                interval: Duration::from_secs(30),
                max_misses: 3
            }
        );
    }
}
