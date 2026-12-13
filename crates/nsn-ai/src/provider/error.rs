//! Typed provider errors (`docs/01` §7) and the cleaning every message passes.

use std::time::Duration;

use nsn_core::{Acted, NextAction, Page, UserFacing};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::scrub_credentials;

/// Longest provider message kept, in characters.
const MAX_MESSAGE_CHARS: usize = 300;

/// Which wait ran out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeoutPhase {
    /// Opening the connection.
    Connect,
    /// Waiting for the response to start.
    FirstByte,
    /// Waiting for the next piece of a running reply.
    Idle,
}

/// Why a provider call failed. Messages are the provider's own, truncated and
/// scrubbed; none can carry the API key.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum ProviderError {
    /// The provider refused the key (401 or 403).
    #[error("the provider refused the credentials ({status}): {message}")]
    Auth {
        /// HTTP status.
        status: u16,
        /// The provider's message, cleaned.
        message: String,
    },
    /// The provider refused the request (400, 404 or 422, or a redirect).
    #[error("the provider rejected the request ({status}): {message}")]
    Rejected {
        /// HTTP status.
        status: u16,
        /// The provider's message, cleaned.
        message: String,
    },
    /// Too many requests (429).
    #[error("the provider is rate limiting requests: {message}")]
    RateLimited {
        /// The wait the provider asked for, when it said.
        retry_after: Option<Duration>,
        /// The provider's message, cleaned.
        message: String,
    },
    /// The provider is down or overloaded (5xx, or an error event in a stream).
    #[error("the provider is unavailable ({status}): {message}")]
    Unavailable {
        /// HTTP status, 0 for an error event inside a stream.
        status: u16,
        /// The provider's message, cleaned.
        message: String,
    },
    /// A wait ran out.
    #[error("the provider did not answer in time ({phase:?})")]
    Timeout {
        /// Which wait.
        phase: TimeoutPhase,
    },
    /// The caller cancelled the request.
    #[error("the request was cancelled")]
    Cancelled,
    /// The reply did not follow the wire format, or ended early.
    #[error("the provider's reply was not understood: {reason}")]
    Malformed {
        /// What was wrong.
        reason: String,
    },
    /// The connection failed or dropped.
    #[error("the connection to the provider failed: {detail}")]
    Network {
        /// What failed, cleaned.
        detail: String,
        /// The server's certificate was not trusted.
        untrusted_certificate: bool,
    },
}

impl ProviderError {
    pub(crate) fn malformed(reason: &str) -> Self {
        Self::Malformed {
            reason: reason.to_owned(),
        }
    }

    /// Whether the call may be repeated without resending a prompt: only the
    /// model-list call uses this.
    pub(crate) const fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Unavailable { .. } | Self::Timeout { .. } | Self::Network { .. }
        )
    }

    /// The same error with every message cleaned.
    pub(crate) fn cleaned(self, cleaner: &Cleaner) -> Self {
        match self {
            Self::Auth { status, message } => Self::Auth {
                status,
                message: cleaner.clean(&message),
            },
            Self::Rejected { status, message } => Self::Rejected {
                status,
                message: cleaner.clean(&message),
            },
            Self::RateLimited {
                retry_after,
                message,
            } => Self::RateLimited {
                retry_after,
                message: cleaner.clean(&message),
            },
            Self::Unavailable { status, message } => Self::Unavailable {
                status,
                message: cleaner.clean(&message),
            },
            Self::Malformed { reason } => Self::Malformed {
                reason: cleaner.clean(&reason),
            },
            Self::Network {
                detail,
                untrusted_certificate,
            } => Self::Network {
                detail: cleaner.clean(&detail),
                untrusted_certificate,
            },
            other @ (Self::Timeout { .. } | Self::Cancelled) => other,
        }
    }
}

impl UserFacing for ProviderError {
    fn title(&self) -> &'static str {
        match self {
            Self::Auth { .. } => "The provider refused the key",
            Self::Rejected { .. } => "The provider rejected the request",
            Self::RateLimited { .. } => "The provider is rate limiting",
            Self::Unavailable { .. } => "The provider is unavailable",
            Self::Timeout { .. } => "The provider did not answer",
            Self::Cancelled => "Request cancelled",
            Self::Malformed { .. } => "The reply was not understood",
            Self::Network { .. } => "Could not reach the provider",
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::RateLimited {
                retry_after: Some(wait),
                message,
            } => format!(
                "{message} Wait {} seconds before trying again.",
                wait.as_secs()
            ),
            Self::Network {
                untrusted_certificate: true,
                ..
            } => "The server's certificate is not trusted. Add its certificate authority in the provider's settings.".to_owned(),
            Self::Timeout { phase } => format!(
                "No data arrived while {}.",
                match phase {
                    TimeoutPhase::Connect => "connecting",
                    TimeoutPhase::FirstByte => "waiting for the reply to start",
                    TimeoutPhase::Idle => "the reply was running",
                }
            ),
            Self::Cancelled => "Nothing more was received.".to_owned(),
            Self::Auth { message, .. }
            | Self::Rejected { message, .. }
            | Self::RateLimited { message, .. }
            | Self::Unavailable { message, .. } => message.clone(),
            Self::Malformed { reason } => reason.clone(),
            Self::Network { detail, .. } => detail.clone(),
        }
    }

    fn acted(&self) -> Acted {
        Acted::Nothing
    }

    fn next(&self) -> Option<NextAction> {
        match self {
            Self::Auth { .. }
            | Self::Rejected { .. }
            | Self::Network {
                untrusted_certificate: true,
                ..
            } => Some(NextAction::OpenSettings(Page::Ai)),
            Self::Cancelled => None,
            _ => Some(NextAction::Retry),
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::Auth { .. } => "ai.provider.auth",
            Self::Rejected { .. } => "ai.provider.rejected",
            Self::RateLimited { .. } => "ai.provider.rate_limited",
            Self::Unavailable { .. } => "ai.provider.unavailable",
            Self::Timeout { .. } => "ai.provider.timeout",
            Self::Cancelled => "ai.provider.cancelled",
            Self::Malformed { .. } => "ai.provider.malformed",
            Self::Network { .. } => "ai.provider.network",
        }
    }
}

/// Removes the provider's own secrets from a text, truncates it and passes it
/// through `scrub_credentials`: an error body can echo a request.
#[derive(Default)]
pub(crate) struct Cleaner {
    secrets: Vec<Zeroizing<String>>,
}

impl Cleaner {
    pub(crate) fn add(&mut self, secret: &str) {
        if !secret.is_empty() {
            self.secrets.push(Zeroizing::new(secret.to_owned()));
        }
    }

    pub(crate) fn clean(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for secret in &self.secrets {
            text = text.replace(secret.as_str(), "[REDACTED]");
        }
        let truncated: String = text.chars().take(MAX_MESSAGE_CHARS).collect();
        let scrubbed = scrub_credentials(&truncated).text;
        // A secret cut by the truncation could survive as a prefix; run again.
        let mut out = scrubbed;
        for secret in &self.secrets {
            out = out.replace(secret.as_str(), "[REDACTED]");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_removed_truncated_and_scrubbed() {
        let mut cleaner = Cleaner::default();
        cleaner.add("sk-test-key-12345678");
        let text = format!("bad key sk-test-key-12345678 {}", "x".repeat(1000));
        let out = cleaner.clean(&text);
        assert!(!out.contains("sk-test-key"));
        assert!(out.chars().count() <= MAX_MESSAGE_CHARS + 20);
    }

    #[test]
    fn every_error_has_a_title_a_code_and_the_right_next_step() {
        let cases = [
            (
                ProviderError::Auth {
                    status: 401,
                    message: "no".into(),
                },
                "ai.provider.auth",
                Some(NextAction::OpenSettings(Page::Ai)),
            ),
            (ProviderError::Cancelled, "ai.provider.cancelled", None),
            (
                ProviderError::Timeout {
                    phase: TimeoutPhase::Idle,
                },
                "ai.provider.timeout",
                Some(NextAction::Retry),
            ),
        ];
        for (error, code, next) in cases {
            assert_eq!(error.code(), code);
            assert_eq!(error.next(), next);
            assert_ne!(error.title(), "");
            assert_ne!(error.detail(), "");
            assert_eq!(error.acted(), Acted::Nothing);
        }
        let limited = ProviderError::RateLimited {
            retry_after: Some(Duration::from_secs(7)),
            message: "slow down.".into(),
        };
        assert!(limited.detail().contains("7 seconds"));
    }
}
