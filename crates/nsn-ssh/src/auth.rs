//! The authentication chain.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use nsn_backend::SecretPromptKind;
use nsn_core::{HostKeyEndpoint, Secret};
use nsn_log::{info, warn};
use russh::client::{Handle, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::ssh_key::certificate::CertType;
use russh::keys::{
    Certificate, Error as KeyError, PrivateKey, PrivateKeyWithHashAlg, decode_secret_key,
};

use crate::agent;
use crate::config::{AgentLocation, AuthMethod};
use crate::error::SshError;
use crate::handler::Handler;
use crate::hooks::SecretSource;

/// Upper bound on keyboard-interactive rounds, so a hostile server cannot loop forever.
const MAX_KEYBOARD_ROUNDS: usize = 16;

/// Outcome of one method: it either authenticated, was rejected, or aborts the chain.
enum Step {
    Accepted,
    Rejected,
}

pub(crate) struct Chain<'a> {
    pub(crate) handle: &'a mut Handle<Handler>,
    pub(crate) endpoint: &'a HostKeyEndpoint,
    pub(crate) username: &'a str,
    pub(crate) secrets: &'a dyn SecretSource,
}

impl Chain<'_> {
    fn target(&self) -> String {
        self.endpoint.to_string()
    }

    fn cancelled(&self) -> SshError {
        SshError::AuthCancelled {
            target: self.target(),
        }
    }

    fn closed(&self) -> SshError {
        SshError::Protocol {
            target: self.target(),
        }
    }

    /// Try each method in order. Succeeds on the first accepted one.
    pub(crate) async fn run(mut self, methods: Vec<AuthMethod>) -> Result<(), SshError> {
        let mut rejected_any = false;
        let mut cert_rejected = false;
        for method in methods {
            let is_cert = matches!(method, AuthMethod::Certificate { .. });
            let (name, attempt) = match method {
                AuthMethod::Password => ("password", self.password().await),
                AuthMethod::PrivateKey { key } => ("private-key", self.private_key(&key).await),
                AuthMethod::Certificate { key, certificate } => {
                    ("certificate", self.certificate(&key, &certificate).await)
                }
                AuthMethod::KeyboardInteractive => {
                    ("keyboard-interactive", self.keyboard_interactive().await)
                }
                AuthMethod::Agent(location) => ("agent", self.agent(&location).await),
            };
            let step = match attempt {
                Ok(step) => step,
                // A server that has no method left for us ends the connection
                // right after its failure reply, so the next attempt finds it
                // closed. After a rejection that is a rejection, not a protocol error.
                Err(SshError::Protocol { .. }) if rejected_any => break,
                Err(error) => return Err(error),
            };
            match step {
                Step::Accepted => {
                    info!(method = name, endpoint = %self.endpoint, "authentication accepted");
                    return Ok(());
                }
                Step::Rejected => {
                    rejected_any = true;
                    cert_rejected |= is_cert;
                    info!(method = name, endpoint = %self.endpoint, "authentication method rejected");
                }
            }
        }
        if cert_rejected {
            return Err(SshError::CertificateRejected {
                target: self.target(),
            });
        }
        Err(SshError::AuthRejected {
            target: self.target(),
        })
    }

    async fn password(&mut self) -> Result<Step, SshError> {
        let message = format!("Password for {}@{}", self.username, self.endpoint);
        let password = self
            .secrets
            .secret(SecretPromptKind::Password, &message, false)
            .await
            .ok_or_else(|| self.cancelled())?;
        let result = self
            .handle
            .authenticate_password(self.username, password.expose_secret().as_str())
            .await
            .map_err(|_| self.closed())?;
        Ok(step(result.success()))
    }

    async fn private_key(&mut self, bytes: &Secret<Vec<u8>>) -> Result<Step, SshError> {
        let Ok(text) = std::str::from_utf8(bytes.expose_secret()) else {
            warn!(endpoint = %self.endpoint, "private key is not valid text");
            return Ok(Step::Rejected);
        };
        let key = match decode_secret_key(text, None) {
            Ok(key) => key,
            Err(KeyError::KeyIsEncrypted) => {
                let message = format!("Passphrase for the private key of {}", self.endpoint);
                let passphrase = self
                    .secrets
                    .secret(SecretPromptKind::Passphrase, &message, false)
                    .await
                    .ok_or_else(|| self.cancelled())?;
                let Ok(key) = decode_secret_key(text, Some(passphrase.expose_secret().as_str()))
                else {
                    warn!(endpoint = %self.endpoint, "private key could not be decrypted");
                    return Ok(Step::Rejected);
                };
                key
            }
            Err(_) => {
                warn!(endpoint = %self.endpoint, "private key could not be read");
                return Ok(Step::Rejected);
            }
        };
        let hash = self.rsa_hash(&key).await?;
        let result = self
            .handle
            .authenticate_publickey(
                self.username,
                PrivateKeyWithHashAlg::new(Arc::new(key), hash),
            )
            .await
            .map_err(|_| self.closed())?;
        Ok(step(result.success()))
    }

    async fn certificate(
        &mut self,
        bytes: &Secret<Vec<u8>>,
        cert_text: &str,
    ) -> Result<Step, SshError> {
        let cert = Certificate::from_openssh(cert_text.trim()).map_err(|_| {
            warn!(endpoint = %self.endpoint, "OpenSSH certificate could not be parsed");
            SshError::CertificateInvalid {
                target: self.target(),
            }
        })?;
        if cert.cert_type() != CertType::User {
            warn!(endpoint = %self.endpoint, "certificate is not a user certificate");
            return Err(SshError::CertificateInvalid {
                target: self.target(),
            });
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        if now < cert.valid_after() || now > cert.valid_before() {
            warn!(endpoint = %self.endpoint, "OpenSSH certificate is outside its validity window");
            return Err(SshError::CertificateExpired {
                target: self.target(),
            });
        }
        let Ok(text) = std::str::from_utf8(bytes.expose_secret()) else {
            warn!(endpoint = %self.endpoint, "certificate private key is not valid text");
            return Err(SshError::CertificateInvalid {
                target: self.target(),
            });
        };
        let key = match decode_secret_key(text, None) {
            Ok(key) => key,
            Err(KeyError::KeyIsEncrypted) => {
                let message = format!("Passphrase for the private key of {}", self.endpoint);
                let passphrase = self
                    .secrets
                    .secret(SecretPromptKind::Passphrase, &message, false)
                    .await
                    .ok_or_else(|| self.cancelled())?;
                decode_secret_key(text, Some(passphrase.expose_secret().as_str())).map_err(|_| {
                    warn!(endpoint = %self.endpoint, "certificate private key could not be decrypted");
                    SshError::CertificateInvalid {
                        target: self.target(),
                    }
                })?
            }
            Err(_) => {
                warn!(endpoint = %self.endpoint, "certificate private key could not be read");
                return Err(SshError::CertificateInvalid {
                    target: self.target(),
                });
            }
        };
        if cert.public_key() != key.public_key().key_data() {
            warn!(endpoint = %self.endpoint, "OpenSSH certificate does not match private key");
            return Err(SshError::CertificateInvalid {
                target: self.target(),
            });
        }
        let result = self
            .handle
            .authenticate_openssh_cert(self.username, Arc::new(key), cert)
            .await
            .map_err(|_| self.closed())?;
        Ok(step(result.success()))
    }

    async fn rsa_hash(&self, key: &PrivateKey) -> Result<Option<russh::keys::HashAlg>, SshError> {
        if !key.algorithm().is_rsa() {
            return Ok(None);
        }
        Ok(self
            .handle
            .best_supported_rsa_hash()
            .await
            .map_err(|_| self.closed())?
            .flatten())
    }

    async fn keyboard_interactive(&mut self) -> Result<Step, SshError> {
        let mut response = self
            .handle
            .authenticate_keyboard_interactive_start(self.username, None)
            .await
            .map_err(|_| self.closed())?;
        for _ in 0..MAX_KEYBOARD_ROUNDS {
            match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(Step::Accepted),
                KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(Step::Rejected),
                KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    let mut answers = Vec::with_capacity(prompts.len());
                    for prompt in &prompts {
                        let secret = self
                            .secrets
                            .secret(
                                SecretPromptKind::KeyboardInteractive,
                                &prompt.prompt,
                                prompt.echo,
                            )
                            .await
                            .ok_or_else(|| self.cancelled())?;
                        answers.push(secret.expose_secret().clone());
                    }
                    response = self
                        .handle
                        .authenticate_keyboard_interactive_respond(answers)
                        .await
                        .map_err(|_| self.closed())?;
                }
            }
        }
        Ok(Step::Rejected)
    }

    async fn agent(&mut self, location: &AgentLocation) -> Result<Step, SshError> {
        let Ok(mut agent) = agent::connect(location).await else {
            warn!(endpoint = %self.endpoint, "no SSH agent is reachable");
            return Ok(Step::Rejected);
        };
        let Ok(identities) = agent.request_identities().await else {
            warn!(endpoint = %self.endpoint, "the SSH agent did not list identities");
            return Ok(Step::Rejected);
        };
        for identity in identities {
            let AgentIdentity::PublicKey { key, .. } = identity else {
                continue;
            };
            let hash = if key.algorithm().is_rsa() {
                self.handle
                    .best_supported_rsa_hash()
                    .await
                    .map_err(|_| self.closed())?
                    .flatten()
            } else {
                None
            };
            match self
                .handle
                .authenticate_publickey_with(self.username, key, hash, &mut agent)
                .await
            {
                Ok(result) if result.success() => return Ok(Step::Accepted),
                Ok(_) => {}
                Err(_) => warn!(endpoint = %self.endpoint, "the SSH agent could not sign"),
            }
        }
        Ok(Step::Rejected)
    }
}

/// Validate that `text` is a syntactically valid OpenSSH user certificate.
#[must_use]
pub fn validate_user_certificate(text: &str) -> bool {
    Certificate::from_openssh(text.trim())
        .is_ok_and(|certificate| certificate.cert_type() == CertType::User)
}

fn step(accepted: bool) -> Step {
    if accepted {
        Step::Accepted
    } else {
        Step::Rejected
    }
}
