//! Where the assistant's provider settings live, as the UI sees it
//! (`docs/12` M3-T4).
//!
//! The UI never waits on SQLite, the vault or a provider. Each call starts the
//! work and returns a [`AiReply`] that the caller awaits on the GPUI
//! foreground. A key or a header value goes out inside an [`AiProviderDraft`]
//! as a [`nsn_core::Secret`] and no call returns one. The two sanitizer calls
//! are pure and answer at once. Production uses [`BackendAiSource`]; tests use
//! a fake.

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{
    AiProviderDraft, AiProviderInfo, AiProviderKind, AppCore, Backend, MandatoryRules,
    ProviderUsage, SanitizerOutcome, SanitizerTrial,
};
use nsn_core::{BackendError, BackendIdentity, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::FailureKind;

/// A failed call: a kind to branch on, the short title (the pill's text) and
/// the sentence that says what happened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AiFailure {
    /// What the page branches on.
    pub kind: FailureKind,
    /// Short heading, safe to show.
    pub title: String,
    /// What happened and what to do, scrubbed of credentials by the runtime.
    pub detail: String,
}

impl AiFailure {
    pub(crate) fn from_backend(error: &BackendError) -> Self {
        let kind = match error {
            BackendError::VaultLocked => FailureKind::VaultLocked,
            BackendError::NotFound { resource } if resource == "vault" => FailureKind::VaultMissing,
            _ => FailureKind::Other,
        };
        Self {
            kind,
            title: error.title().to_owned(),
            detail: error.detail(),
        }
    }

    /// The failure as one line.
    #[must_use]
    pub fn text(&self) -> String {
        format!("{}: {}", self.title, self.detail)
    }
}

/// A pending answer.
pub type AiReply<T> = oneshot::Receiver<Result<T, AiFailure>>;

/// The provider settings the Providers and Data security pages and the status
/// line use.
pub trait AiSource {
    /// Every provider with what is saved for it.
    fn providers(&self) -> AiReply<Vec<AiProviderInfo>>;

    /// Save one provider.
    fn save(&self, draft: AiProviderDraft) -> AiReply<()>;

    /// Delete a provider's saved key.
    fn remove_key(&self, kind: AiProviderKind) -> AiReply<()>;

    /// Ask a provider for its models with the draft's values; nothing is saved.
    fn test(&self, draft: AiProviderDraft) -> AiReply<Vec<String>>;

    /// Make a provider the one used first.
    fn set_default(&self, kind: AiProviderKind) -> AiReply<()>;

    /// Token counts per provider.
    fn usage(&self) -> AiReply<Vec<ProviderUsage>>;

    /// Reset every provider's token counts.
    fn reset_usage(&self) -> AiReply<()>;

    /// Run a sample through the sanitizer with the optional rules and custom
    /// patterns of `trial`.
    fn try_sanitizer(&self, trial: &SanitizerTrial) -> SanitizerOutcome;

    /// The mandatory rules and their rule-set version.
    fn mandatory_rules(&self) -> MandatoryRules;
}

/// The provider settings of one backend, run on the application runtime.
pub struct BackendAiSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendAiSource {
    /// The local backend's provider settings, or `None` when `core` has no
    /// local backend or it serves none. The AI pages and menu are hidden then.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.ai_settings()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> AiReply<T> {
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = work.await.map_err(|error| AiFailure::from_backend(&error));
            // The page may have closed; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }

    fn unavailable() -> BackendError {
        BackendError::Unavailable {
            service: "AI settings".to_owned(),
        }
    }
}

impl AiSource for BackendAiSource {
    fn providers(&self) -> AiReply<Vec<AiProviderInfo>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            backend
                .ai_settings()
                .ok_or_else(Self::unavailable)?
                .providers()
                .await
        })
    }

    fn save(&self, draft: AiProviderDraft) -> AiReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            backend
                .ai_settings()
                .ok_or_else(Self::unavailable)?
                .save_provider(draft)
                .await
        })
    }

    fn remove_key(&self, kind: AiProviderKind) -> AiReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            backend
                .ai_settings()
                .ok_or_else(Self::unavailable)?
                .remove_key(kind)
                .await
        })
    }

    fn test(&self, draft: AiProviderDraft) -> AiReply<Vec<String>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            backend
                .ai_settings()
                .ok_or_else(Self::unavailable)?
                .test_connection(draft)
                .await
        })
    }

    fn set_default(&self, kind: AiProviderKind) -> AiReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            backend
                .ai_settings()
                .ok_or_else(Self::unavailable)?
                .set_default(kind)
                .await
        })
    }

    fn usage(&self) -> AiReply<Vec<ProviderUsage>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            Ok(match backend.ai_settings() {
                Some(settings) => settings.usage().await,
                None => Vec::new(),
            })
        })
    }

    fn reset_usage(&self) -> AiReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            if let Some(settings) = backend.ai_settings() {
                settings.reset_usage().await;
            }
            Ok(())
        })
    }

    fn try_sanitizer(&self, trial: &SanitizerTrial) -> SanitizerOutcome {
        match self.backend.ai_settings() {
            Some(settings) => settings.try_sanitizer(trial),
            None => SanitizerOutcome {
                output: String::new(),
                redactions: 0,
                problems: Vec::new(),
            },
        }
    }

    fn mandatory_rules(&self) -> MandatoryRules {
        self.backend.ai_settings().map_or_else(
            || MandatoryRules {
                version: 0,
                rules: Vec::new(),
            },
            nsn_backend::AiSettings::mandatory_rules,
        )
    }
}
