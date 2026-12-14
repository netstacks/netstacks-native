//! The assistant's provider settings (`docs/12` M3-T4): the provider rows,
//! their keys and header values in the vault, the connection test, the default
//! provider, token usage and the sanitizer's trial.
//!
//! A key or a header value is written to the vault here and read back only by
//! the assistant when a request starts or by [`AiSettings::test_connection`];
//! nothing in this module returns one. Saving runs the same
//! [`LocalAssistant::refresh`] the vault's unlock and lock run, then announces
//! the capability change.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use nsn_ai::{
    CustomPattern, Encryption, HttpProvider, KnownSecrets, OptionalRules, Provider, ProviderConfig,
    RULESET_VERSION, Sanitizer, SanitizerConfig, SelfHostedKind,
};
use nsn_backend::{
    AiProviderDraft, AiProviderInfo, AiProviderKind, AiSettings, BackendEvent, DEFAULT_PROVIDER,
    HeaderChange, KeyChange, KeyState, MandatoryRule, MandatoryRules, PatternProblem, Protection,
    ProviderUsage, SanitizerOutcome, SanitizerTrial,
};
use nsn_core::{BackendError, Secret};
use nsn_store::{AiProvider, NewSetting};
use nsn_vault::{RecordKind, Vault};
use serde_json::{Map, Value};
use tokio::sync::broadcast;

use crate::assistant::{
    ConfigParts, LocalAssistant, build_config, headers_record, invalid, key_record,
    provider_failure,
};
use crate::backend::capabilities_for;
use crate::db::{Db, now, vault_error};

/// The most models one provider keeps in its list.
const MAX_MODELS: usize = 200;

/// The provider settings over the shared store and vault.
pub(crate) struct LocalAiSettings {
    db: Db,
    vault: Vault,
    assistant: LocalAssistant,
    events: broadcast::Sender<BackendEvent>,
    serial_available: Arc<AtomicBool>,
}

impl LocalAiSettings {
    pub(crate) fn new(
        db: Db,
        vault: Vault,
        assistant: LocalAssistant,
        events: broadcast::Sender<BackendEvent>,
        serial_available: Arc<AtomicBool>,
    ) -> Self {
        Self {
            db,
            vault,
            assistant,
            events,
            serial_available,
        }
    }

    /// Work out whether the assistant is usable again, as the vault's unlock
    /// and lock do, and announce the capabilities.
    async fn announce(&self) {
        let usable = self.assistant.refresh().await;
        // Nobody subscribed yet is fine; a later subscriber reads the state it needs.
        let _ = self
            .events
            .send(BackendEvent::CapabilitiesChanged(capabilities_for(
                self.vault.is_unlocked(),
                self.serial_available.load(Ordering::Relaxed),
                usable,
            )));
    }

    async fn row(&self, kind: AiProviderKind) -> Result<Option<AiProvider>, BackendError> {
        Ok(self
            .db
            .run("reading the AI providers", |store| store.ai().providers())
            .await?
            .into_iter()
            .find(|row| row.id == kind.id()))
    }

    /// The saved value of a header, for a test that keeps it.
    async fn saved_headers(
        &self,
        row: &AiProvider,
    ) -> Result<Vec<(String, Secret<String>)>, BackendError> {
        if !self.vault.is_unlocked() {
            return Ok(Vec::new());
        }
        let names: Vec<String> = serde_json::from_str(&row.header_names).unwrap_or_default();
        self.assistant.headers(row, &names).await
    }

    /// Write the header values the draft changes into the vault and return
    /// the names that remain.
    async fn write_headers(
        &self,
        kind: AiProviderKind,
        existing: &[String],
        changes: Vec<HeaderChange>,
    ) -> Result<Vec<String>, BackendError> {
        if changes.is_empty() {
            return Ok(existing.to_vec());
        }
        if !kind.takes_headers() {
            return Err(invalid("custom headers"));
        }
        let record = headers_record(kind.id());
        let mut values: Map<String, Value> = match self.vault.get(RecordKind::ApiKey, &record).await
        {
            Ok(Some(bytes)) => serde_json::from_slice(bytes.expose_secret()).unwrap_or_default(),
            Ok(None) => Map::new(),
            Err(error) => return Err(vault_error(&error)),
        };
        let mut names = existing.to_vec();
        for change in changes {
            match change {
                HeaderChange::Set(name, value) => {
                    let name = name.trim().to_owned();
                    if name.is_empty() {
                        return Err(invalid("custom headers"));
                    }
                    values.insert(name.clone(), Value::String(value.expose_secret().clone()));
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                HeaderChange::Remove(name) => {
                    values.remove(&name);
                    names.retain(|existing| *existing != name);
                }
            }
        }
        if values.is_empty() {
            self.vault
                .delete(RecordKind::ApiKey, &record)
                .await
                .map_err(|error| vault_error(&error))?;
        } else {
            let json = Value::Object(values).to_string();
            self.vault
                .put(RecordKind::ApiKey, &record, &Secret::new(json.into_bytes()))
                .await
                .map_err(|error| vault_error(&error))?;
        }
        Ok(names)
    }
}

fn protection_of(kind: AiProviderKind, base_url: &str) -> Protection {
    let self_hosted = match kind {
        AiProviderKind::Ollama => SelfHostedKind::Ollama,
        AiProviderKind::LiteLlm => SelfHostedKind::LiteLlm,
        AiProviderKind::Custom => SelfHostedKind::Custom,
        AiProviderKind::Anthropic | AiProviderKind::OpenAi | AiProviderKind::OpenRouter => {
            return Protection::Tls;
        }
    };
    match ProviderConfig::self_hosted(self_hosted, base_url, None).map(|c| c.encryption()) {
        Ok(Encryption::PlainLoopback) => Protection::Loopback,
        Ok(Encryption::PlainPrivate) => Protection::PlainPrivate,
        Ok(Encryption::Tls) | Err(_) => Protection::Tls,
    }
}

fn clean_models(models: Vec<String>) -> Vec<String> {
    let mut clean: Vec<String> = Vec::new();
    for model in models {
        let model = model.trim().to_owned();
        if !model.is_empty() && !clean.contains(&model) {
            clean.push(model);
        }
        if clean.len() == MAX_MODELS {
            break;
        }
    }
    clean
}

/// A fresh copy of a secret, for the one place a draft's key is both checked
/// and stored.
fn copy_of(secret: &Secret<String>) -> Secret<String> {
    Secret::new(secret.expose_secret().clone())
}

#[async_trait]
impl AiSettings for LocalAiSettings {
    async fn providers(&self) -> Result<Vec<AiProviderInfo>, BackendError> {
        let (rows, default) = self
            .db
            .run("reading the AI providers", |store| {
                Ok((
                    store.ai().providers()?,
                    store.settings().get(DEFAULT_PROVIDER)?.map(|row| row.value),
                ))
            })
            .await?;
        let keys: Option<HashSet<String>> = if self.vault.is_unlocked() {
            self.vault
                .list(RecordKind::ApiKey)
                .await
                .ok()
                .map(|records| records.into_iter().map(|record| record.id).collect())
        } else {
            None
        };
        Ok(AiProviderKind::ALL
            .into_iter()
            .map(|kind| {
                let row = rows.iter().find(|row| row.id == kind.id());
                let base_url = row.map_or_default(|row| row.base_url.clone());
                AiProviderInfo {
                    kind,
                    enabled: row.is_some_and(|row| row.enabled),
                    protection: protection_of(kind, &base_url),
                    base_url,
                    default_model: row.and_then(|row| row.default_model.clone()),
                    models: row
                        .and_then(|row| serde_json::from_str(&row.models).ok())
                        .unwrap_or_default(),
                    max_tokens: row.and_then(|row| row.max_tokens),
                    header_names: row
                        .and_then(|row| serde_json::from_str(&row.header_names).ok())
                        .unwrap_or_default(),
                    verify_tls: row.is_none_or(|row| row.verify_tls),
                    ca_pem: row.map_or_default(|row| row.ca_pem.clone()),
                    key: match &keys {
                        None => KeyState::Locked,
                        Some(keys) if keys.contains(&key_record(kind.id())) => KeyState::Saved,
                        Some(_) => KeyState::Missing,
                    },
                    is_default: default.as_deref() == Some(kind.id()),
                    saved: row.is_some(),
                }
            })
            .collect())
    }

    async fn save_provider(&self, draft: AiProviderDraft) -> Result<(), BackendError> {
        let AiProviderDraft {
            kind,
            enabled,
            base_url,
            default_model,
            models,
            max_tokens,
            verify_tls,
            ca_pem,
            key,
            headers,
        } = draft;
        let base_url = if kind.is_self_hosted() {
            base_url.trim().to_owned()
        } else {
            String::new()
        };
        // The transport and certificate rules, before anything is written.
        let probe_key = match &key {
            KeyChange::Set(key) => Some(copy_of(key)),
            KeyChange::Keep => Some(Secret::new("placeholder".to_owned())),
        };
        build_config(ConfigParts {
            kind: kind.id(),
            base_url: &base_url,
            verify_tls,
            ca_pem: &ca_pem,
            key: probe_key,
            headers: Vec::new(),
        })?;
        if let KeyChange::Set(key) = &key
            && key.expose_secret().trim().is_empty()
        {
            return Err(invalid("API key"));
        }

        let existing = self.row(kind).await?;
        let names: Vec<String> = existing
            .as_ref()
            .and_then(|row| serde_json::from_str(&row.header_names).ok())
            .unwrap_or_default();
        if let KeyChange::Set(key) = key {
            self.vault
                .put(
                    RecordKind::ApiKey,
                    &key_record(kind.id()),
                    &Secret::new(key.expose_secret().trim().as_bytes().to_vec()),
                )
                .await
                .map_err(|error| vault_error(&error))?;
        }
        let names = self.write_headers(kind, &names, headers).await?;
        let stamp = now();
        let row = AiProvider {
            id: kind.id().to_owned(),
            kind: kind.id().to_owned(),
            name: kind.label().to_owned(),
            base_url,
            enabled,
            default_model: default_model
                .map(|model| model.trim().to_owned())
                .filter(|model| !model.is_empty()),
            models: serde_json::to_string(&clean_models(models)).unwrap_or_else(|_| "[]".into()),
            max_tokens: max_tokens.filter(|tokens| *tokens > 0),
            header_names: serde_json::to_string(&names).unwrap_or_else(|_| "[]".into()),
            created_at: stamp,
            updated_at: stamp,
            verify_tls,
            ca_pem: ca_pem.trim().to_owned(),
        };
        self.db
            .run("saving an AI provider", move |store| {
                store.ai().put_provider(&row)
            })
            .await?;
        self.announce().await;
        Ok(())
    }

    async fn remove_key(&self, kind: AiProviderKind) -> Result<(), BackendError> {
        self.vault
            .delete(RecordKind::ApiKey, &key_record(kind.id()))
            .await
            .map_err(|error| vault_error(&error))?;
        self.announce().await;
        Ok(())
    }

    async fn test_connection(&self, draft: AiProviderDraft) -> Result<Vec<String>, BackendError> {
        let kind = draft.kind;
        let saved = self.row(kind).await?;
        let saved_names: Vec<String> = saved
            .as_ref()
            .and_then(|row| serde_json::from_str(&row.header_names).ok())
            .unwrap_or_default();
        let unlocked = self.vault.is_unlocked();
        let key = match draft.key {
            KeyChange::Set(key) => Some(key),
            KeyChange::Keep if unlocked => {
                let record = key_record(kind.id());
                self.assistant.text_secret(&record, &record).await?
            }
            KeyChange::Keep => None,
        };
        let wants_vault = kind.needs_key() || !saved_names.is_empty();
        if !unlocked && key.is_none() && wants_vault {
            return Err(BackendError::VaultLocked);
        }
        let mut headers = match &saved {
            Some(row) => self.saved_headers(row).await?,
            None => Vec::new(),
        };
        for change in draft.headers {
            match change {
                HeaderChange::Set(name, value) => {
                    headers.retain(|(existing, _)| *existing != name);
                    headers.push((name, value));
                }
                HeaderChange::Remove(name) => headers.retain(|(existing, _)| *existing != name),
            }
        }
        let base_url = if kind.is_self_hosted() {
            draft.base_url
        } else {
            String::new()
        };
        let config = build_config(ConfigParts {
            kind: kind.id(),
            base_url: &base_url,
            verify_tls: draft.verify_tls,
            ca_pem: &draft.ca_pem,
            key,
            headers,
        })?;
        let provider = HttpProvider::new(&config).map_err(|_| invalid("provider"))?;
        let models = provider
            .models()
            .await
            .map_err(|error| provider_failure(&error))?;
        Ok(models.into_iter().map(|model| model.id).collect())
    }

    async fn set_default(&self, kind: AiProviderKind) -> Result<(), BackendError> {
        let setting = NewSetting {
            key: DEFAULT_PROVIDER.to_owned(),
            value: kind.id().to_owned(),
            updated_at: now(),
        };
        self.db
            .run("saving the default provider", move |store| {
                store.settings().put(&setting)
            })
            .await
    }

    async fn usage(&self) -> Vec<ProviderUsage> {
        AiProviderKind::ALL
            .into_iter()
            .map(|kind| ProviderUsage {
                kind,
                usage: self.assistant.usage_of(kind.id()),
            })
            .collect()
    }

    async fn reset_usage(&self) {
        self.assistant.reset_usage();
    }

    fn try_sanitizer(&self, trial: &SanitizerTrial) -> SanitizerOutcome {
        let config = SanitizerConfig {
            optional: OptionalRules {
                ipv4: trial.ipv4,
                ipv6: trial.ipv6,
                mac: trial.mac,
                hostnames: trial.hostnames,
                usernames: trial.usernames,
            },
            custom: trial
                .custom
                .iter()
                .map(|pattern| CustomPattern {
                    name: pattern.name.clone(),
                    regex: pattern.regex.clone(),
                    replacement: pattern.replacement.clone(),
                })
                .collect(),
            allowlist: trial.allowlist.clone(),
        };
        match Sanitizer::new(&config, KnownSecrets::new()) {
            Ok(sanitizer) => {
                let mut run = sanitizer.begin(&[]);
                let output = run.text(&trial.sample).into_inner();
                SanitizerOutcome {
                    output,
                    redactions: run.status().redactions,
                    problems: Vec::new(),
                }
            }
            Err(errors) => SanitizerOutcome {
                output: String::new(),
                redactions: 0,
                problems: errors
                    .into_iter()
                    .map(|error| PatternProblem {
                        index: error.index,
                        reason: error.reason,
                    })
                    .collect(),
            },
        }
    }

    fn mandatory_rules(&self) -> MandatoryRules {
        MandatoryRules {
            version: RULESET_VERSION,
            rules: MANDATORY
                .iter()
                .map(|(name, detail)| MandatoryRule { name, detail })
                .collect(),
        }
    }
}

/// The mandatory rules in `docs/03` §4.3 order, as the page names them.
const MANDATORY: &[(&str, &str)] = &[
    (
        "Enable passwords",
        "enable secret and enable password lines (IOS, IOS XR, NX-OS).",
    ),
    (
        "Line passwords",
        "password 0 and password 7 lines, and a bare line password.",
    ),
    ("Local users", "The secret or password of username lines."),
    ("SNMP communities", "snmp-server community strings."),
    (
        "SNMPv3 keys",
        "Authentication and privacy keys (md5, sha, des, aes).",
    ),
    ("TACACS+ and RADIUS keys", "Shared keys of AAA servers."),
    ("Key chains", "key-string values."),
    (
        "Routing protocol keys",
        "OSPF, IS-IS, BGP, NTP and IKE keys.",
    ),
    (
        "Junos secrets",
        "Encrypted passwords, authentication keys and pre-shared keys.",
    ),
    ("Arista secrets", "secret lines with a hash type."),
    (
        "PAN-OS passwords and keys",
        "password and key XML elements.",
    ),
    (
        "PEM blocks",
        "Private keys and certificates, including a block cut off at the end.",
    ),
    (
        "API keys and tokens",
        "Bearer, access and API tokens with a long value.",
    ),
    ("AWS keys", "Access key ids and secret access keys."),
    (
        "Generic assignments",
        "password, passwd, secret and shared-key assignments.",
    ),
    (
        "Known secrets",
        "Every password, passphrase, key and header value this app resolved, \
         wherever it appears, wrapped or JSON-escaped.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_are_trimmed_unique_and_bounded() {
        let many: Vec<String> = (0..300).map(|n| format!(" m{n} ")).collect();
        let clean = clean_models(many);
        assert_eq!(clean.len(), MAX_MODELS);
        assert_eq!(clean[0], "m0");
        assert_eq!(
            clean_models(vec!["a".into(), " a".into(), String::new()]),
            ["a"]
        );
    }

    #[test]
    fn the_table_names_sixteen_rules() {
        assert_eq!(MANDATORY.len(), 16);
    }
}
