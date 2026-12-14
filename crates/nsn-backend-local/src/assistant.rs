//! The assistant service (`docs/12` M3-T3): provider selection and keys from
//! the vault, context assembly through the sanitizer, the provider stream, and
//! the stored conversations, quick prompts, profile and prompt overrides.
//!
//! Preview and the real call run the same [`LocalAssistant::prepare`], so the
//! preview shows exactly what the provider client receives. Keys are read from
//! the vault inside this module when a request starts and never leave it;
//! conversation text is stored only after the sanitizer ran.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use nsn_ai::{
    ContextInput, ContextSettings, CustomPattern, DEFAULT_MAX_HISTORY, EventStream, HistoryTurn,
    HostedKind, HttpProvider, KnownSecrets, OptionalRules, Options, Provider, ProviderConfig,
    ProviderError, ProviderEvent, RequestStatus, Role, SanitizedRequest, Sanitizer,
    SanitizerConfig, SelfHostedKind, assemble, classify,
};
use nsn_backend::{
    Assistant, AssistantStream, DEFAULT_PROVIDER, SANITIZE_ALLOWLIST, SANITIZE_CUSTOM,
    SANITIZE_HOSTNAMES, SANITIZE_IPV4, SANITIZE_IPV6, SANITIZE_MAC, SANITIZE_USERNAMES,
    parse_custom_patterns,
};
use nsn_core::{
    AssistantConversation, AssistantEvent, AssistantMessage, AssistantRequest, AssistantRole,
    BackendError, CommandProposal, PreviewTurn, QuickPrompt, RequestPreview, SanitizerStatus,
    Secret, TokenUsage, UserFacing,
};
use nsn_store::{AiMessage, AiProvider, QuickPromptRow};
use nsn_vault::{RecordKind, SharedStore, Vault};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use zeroize::Zeroize;

use crate::db::{Db, correlation_id, now, vault_error};

/// The settings key for `Max Conversation Messages`.
const MAX_HISTORY_KEY: &str = "ai.max_conversation_messages";
/// The `ai_prompts` key of the role prompt override.
const PROMPT_KEY: &str = "system";
/// The longest title a conversation gets from its first message, in characters.
const TITLE_CHARS: usize = 60;
/// Events queued between the provider task and the UI.
const EVENT_BUFFER: usize = 32;

/// The vault record holding a provider's API key.
pub(crate) fn key_record(provider: &str) -> String {
    format!("ai.{provider}")
}

/// The vault record holding a custom provider's header values, as JSON.
pub(crate) fn headers_record(provider: &str) -> String {
    format!("ai.{provider}:headers")
}

/// Whether the kind cannot work without a key.
fn needs_key(kind: &str) -> bool {
    matches!(kind, "anthropic" | "openai" | "openrouter")
}

fn header_names(row: &AiProvider) -> Vec<String> {
    serde_json::from_str(&row.header_names).unwrap_or_default()
}

/// Whether a provider can be used, given the key records of an unlocked vault
/// (`None` while it is locked).
fn usable(row: &AiProvider, keys: Option<&HashSet<String>>) -> bool {
    if !row.enabled {
        return false;
    }
    if needs_key(&row.kind) {
        return keys.is_some_and(|keys| keys.contains(&key_record(&row.id)));
    }
    keys.is_some() || header_names(row).is_empty()
}

/// The settings a request is assembled with, read together.
struct Loaded {
    sanitizer: SanitizerConfig,
    providers: Vec<AiProvider>,
    default_provider: Option<String>,
    max_history: usize,
    prompt: Option<String>,
    profile: Option<String>,
}

/// The provider a request goes to, with its secrets.
struct Selected {
    row: AiProvider,
    key: Option<Secret<String>>,
    headers: Vec<(String, Secret<String>)>,
}

/// A request ready to send, and everything its preview shows.
struct Prepared {
    request: SanitizedRequest,
    status: RequestStatus,
    options: Options,
    config: ProviderConfig,
    provider_name: String,
    /// The sanitized text of the new message, as stored.
    message: String,
    /// The conversation the request continues.
    conversation: Option<String>,
    /// The sanitized title a new conversation gets.
    title: String,
    /// The provider row's id, which its token counts are kept under.
    provider_id: String,
}

struct Inner {
    db: Db,
    vault: Vault,
    known: KnownSecrets,
    usable: AtomicBool,
    usage: Mutex<BTreeMap<String, TokenUsage>>,
}

/// The assistant over the shared store and vault.
#[derive(Clone)]
pub(crate) struct LocalAssistant {
    inner: Arc<Inner>,
}

impl LocalAssistant {
    /// A service whose capability is worked out now from the stored providers,
    /// with the vault as it is (locked at start).
    pub(crate) fn new(db: Db, vault: Vault, known: KnownSecrets, store: &SharedStore) -> Self {
        let rows = store
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ai()
            .providers()
            .unwrap_or_default();
        // The vault is locked at start: only providers that need no key count.
        let initial = rows.iter().any(|row| usable(row, None));
        Self {
            inner: Arc::new(Inner {
                db,
                vault,
                known,
                usable: AtomicBool::new(initial),
                usage: Mutex::new(BTreeMap::new()),
            }),
        }
    }

    /// The token counts of the provider with this row id.
    pub(crate) fn usage_of(&self, provider: &str) -> TokenUsage {
        self.inner
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(provider)
            .copied()
            .unwrap_or_default()
    }

    /// Set every provider's token counts to zero.
    pub(crate) fn reset_usage(&self) {
        self.inner
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Whether a provider is enabled and usable right now; `ASSISTANT` follows it.
    pub(crate) fn is_usable(&self) -> bool {
        self.inner.usable.load(Ordering::Relaxed)
    }

    /// Work out [`Self::is_usable`] again, after the vault or the providers changed.
    pub(crate) async fn refresh(&self) -> bool {
        let rows = self
            .inner
            .db
            .run("checking the AI providers", |store| store.ai().providers())
            .await
            .unwrap_or_default();
        let keys = if self.inner.vault.is_unlocked() {
            self.inner
                .vault
                .list(RecordKind::ApiKey)
                .await
                .ok()
                .map(|records| records.into_iter().map(|record| record.id).collect())
        } else {
            None
        };
        let now_usable = rows.iter().any(|row| usable(row, keys.as_ref()));
        self.inner.usable.store(now_usable, Ordering::Relaxed);
        now_usable
    }

    /// The vault locked: every secret registered for redaction is forgotten.
    pub(crate) fn forget_secrets(&self) {
        self.inner.known.clear();
    }

    async fn load(&self) -> Result<Loaded, BackendError> {
        self.inner
            .db
            .run("reading the AI settings", |store| {
                let setting = |key: &str| -> Result<Option<String>, nsn_store::StoreError> {
                    Ok(store.settings().get(key)?.map(|row| row.value))
                };
                let flag = |key: &str| -> Result<bool, nsn_store::StoreError> {
                    Ok(setting(key)?.is_some_and(|value| value.trim() == "true"))
                };
                Ok(Loaded {
                    sanitizer: SanitizerConfig {
                        optional: OptionalRules {
                            ipv4: flag(SANITIZE_IPV4)?,
                            ipv6: flag(SANITIZE_IPV6)?,
                            mac: flag(SANITIZE_MAC)?,
                            hostnames: flag(SANITIZE_HOSTNAMES)?,
                            usernames: flag(SANITIZE_USERNAMES)?,
                        },
                        custom: setting(SANITIZE_CUSTOM)?
                            .map_or_default(|stored| parse_custom_patterns(&stored))
                            .into_iter()
                            .map(|pattern| CustomPattern {
                                name: pattern.name,
                                regex: pattern.regex,
                                replacement: pattern.replacement,
                            })
                            .collect(),
                        allowlist: setting(SANITIZE_ALLOWLIST)?.map_or_default(|stored| {
                            stored
                                .lines()
                                .map(|line| line.trim().to_owned())
                                .filter(|line| !line.is_empty())
                                .collect()
                        }),
                    },
                    providers: store.ai().providers()?,
                    default_provider: setting(DEFAULT_PROVIDER)?,
                    max_history: setting(MAX_HISTORY_KEY)?
                        .and_then(|value| value.trim().parse().ok())
                        .unwrap_or(DEFAULT_MAX_HISTORY),
                    prompt: store.ai().prompt(PROMPT_KEY)?,
                    profile: store.ai().profile()?,
                })
            })
            .await
    }

    /// A secret record as text, registered for redaction under `owner`.
    pub(crate) async fn text_secret(
        &self,
        record: &str,
        owner: &str,
    ) -> Result<Option<Secret<String>>, BackendError> {
        let Some(bytes) = self
            .inner
            .vault
            .get(RecordKind::ApiKey, record)
            .await
            .map_err(|error| vault_error(&error))?
        else {
            return Ok(None);
        };
        match String::from_utf8(bytes.expose_secret().clone()) {
            Ok(text) => {
                self.register(owner, &text);
                Ok(Some(Secret::new(text)))
            }
            Err(error) => {
                let mut rejected = error.into_bytes();
                rejected.zeroize();
                Err(BackendError::InvalidInput {
                    field: "API key".to_owned(),
                })
            }
        }
    }

    fn register(&self, owner: &str, secret: &str) {
        self.inner.known.release(owner);
        // A secret too short to register is not worth matching.
        let _ = self.inner.known.register(owner, secret);
    }

    /// The first usable provider: the user's default first, then by name.
    async fn select(&self, loaded: &Loaded) -> Result<Selected, BackendError> {
        let mut rows: Vec<&AiProvider> = loaded.providers.iter().filter(|r| r.enabled).collect();
        rows.sort_by_key(|row| loaded.default_provider.as_deref() != Some(row.id.as_str()));
        let unlocked = self.inner.vault.is_unlocked();
        let mut blocked_by_lock = false;
        for row in rows {
            let names = header_names(row);
            if !unlocked {
                if needs_key(&row.kind) || !names.is_empty() {
                    blocked_by_lock = true;
                    continue;
                }
                return Ok(Selected {
                    row: row.clone(),
                    key: None,
                    headers: Vec::new(),
                });
            }
            let owner = key_record(&row.id);
            let key = self.text_secret(&owner, &owner).await?;
            if needs_key(&row.kind) && key.is_none() {
                continue;
            }
            let headers = self.headers(row, &names).await?;
            return Ok(Selected {
                row: row.clone(),
                key,
                headers,
            });
        }
        Err(if blocked_by_lock {
            BackendError::VaultLocked
        } else {
            BackendError::Unavailable {
                service: "an AI provider (none is set up and enabled)".to_owned(),
            }
        })
    }

    /// The custom headers' values: one JSON object in a vault record.
    pub(crate) async fn headers(
        &self,
        row: &AiProvider,
        names: &[String],
    ) -> Result<Vec<(String, Secret<String>)>, BackendError> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let owner = headers_record(&row.id);
        let Some(json) = self.text_secret(&owner, &owner).await? else {
            return Ok(Vec::new());
        };
        let values: serde_json::Map<String, Value> = serde_json::from_str(json.expose_secret())
            .map_err(|_| BackendError::InvalidInput {
                field: "custom headers".to_owned(),
            })?;
        let mut headers = Vec::new();
        for name in names {
            if let Some(Value::String(value)) = values.get(name) {
                self.register(&format!("{owner}/{name}"), value);
                headers.push((name.clone(), Secret::new(value.clone())));
            }
        }
        Ok(headers)
    }

    /// The one function behind preview and the real call.
    async fn prepare(&self, request: &AssistantRequest) -> Result<Prepared, BackendError> {
        let loaded = self.load().await?;
        let selected = self.select(&loaded).await?;
        let history = self
            .history(request.conversation_id.as_deref(), loaded.max_history)
            .await?;

        let settings = ContextSettings {
            max_history: loaded.max_history,
            prompt: loaded.prompt.clone(),
            ..ContextSettings::default()
        };
        let context = &request.context;
        let profile = context
            .engineer_profile
            .as_deref()
            .or(loaded.profile.as_deref());
        // A custom pattern the engine refuses stops the request: the sanitizer
        // fails closed rather than sending text a pattern was meant to catch.
        let sanitizer = Sanitizer::new(&loaded.sanitizer, self.inner.known.clone())
            .map_err(|_| invalid("custom patterns"))?;
        let identity: Vec<String> = context.session_label.iter().cloned().collect();
        let mut run = sanitizer.begin(&identity);
        let assembled = assemble(
            &mut run,
            &ContextInput {
                settings: &settings,
                engineer_profile: profile,
                knowledge: context.knowledge_pack.as_deref(),
                session_label: context.session_label.as_deref(),
                terminal_text: &context.terminal_text,
                topology_text: context.topology_text.as_deref(),
                history: &history,
                message: &request.message,
            },
        );
        let status = run.status();
        let message = assembled
            .messages()
            .last()
            .map_or_else(String::new, |last| last.text().to_owned());
        let title = title_of(&message);

        let model = model_of(&selected.row).ok_or_else(|| BackendError::InvalidInput {
            field: "model".to_owned(),
        })?;
        let options = Options {
            model,
            max_tokens: selected.row.max_tokens,
            temperature: None,
            propose_command: false,
        };
        let provider_name = selected.row.name.clone();
        let provider_id = selected.row.id.clone();
        let config = config_of(selected)?;
        Ok(Prepared {
            request: assembled,
            status,
            options,
            config,
            provider_name,
            message,
            conversation: request.conversation_id.clone(),
            title,
            provider_id,
        })
    }

    /// The stored turns a request continues from.
    async fn history(
        &self,
        conversation: Option<&str>,
        max_history: usize,
    ) -> Result<Vec<HistoryTurn>, BackendError> {
        let Some(id) = conversation else {
            return Ok(Vec::new());
        };
        let id = id.to_owned();
        // One more than the window, so a window that starts on a model turn can
        // drop it and still hold `max_history` turns.
        let last = (max_history != 0).then(|| max_history.saturating_add(1));
        let rows = self
            .inner
            .db
            .run("loading a conversation", move |store| {
                if store.ai().conversation(&id)?.is_none() {
                    return Ok(None);
                }
                store.ai().messages(&id, last).map(Some)
            })
            .await?
            .ok_or_else(|| BackendError::NotFound {
                resource: "conversation".to_owned(),
            })?;
        Ok(rows
            .into_iter()
            .map(|row| HistoryTurn {
                role: if row.role == "user" {
                    Role::User
                } else {
                    Role::Assistant
                },
                text: row.content,
            })
            .collect())
    }

    /// Run text through the sanitizer for storage (mandatory rules and the known
    /// secrets).
    fn clean(&self, text: &str) -> String {
        let sanitizer = Sanitizer::mandatory_only(self.inner.known.clone());
        let mut run = sanitizer.begin(&[]);
        run.text(text).into_inner()
    }

    fn add_usage(&self, provider: &str, input: u64, output: u64, estimated: bool) {
        let mut all = self
            .inner
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let usage = all.entry(provider.to_owned()).or_default();
        usage.input = usage.input.saturating_add(input);
        usage.output = usage.output.saturating_add(output);
        usage.estimated |= estimated;
    }
}

fn model_of(row: &AiProvider) -> Option<String> {
    row.default_model
        .clone()
        .filter(|model| !model.trim().is_empty())
        .or_else(|| {
            serde_json::from_str::<Vec<String>>(&row.models)
                .ok()
                .and_then(|models| models.into_iter().next())
        })
}

/// A new conversation's title: the first line of its first message.
fn title_of(message: &str) -> String {
    let line = message.lines().find(|line| !line.trim().is_empty());
    let title: String = line
        .unwrap_or("")
        .trim()
        .chars()
        .take(TITLE_CHARS)
        .collect();
    if title.is_empty() {
        "New conversation".to_owned()
    } else {
        title
    }
}

pub(crate) fn invalid(field: &str) -> BackendError {
    BackendError::InvalidInput {
        field: field.to_owned(),
    }
}

/// What a provider client is built from: a saved row and its secrets, or an
/// unsaved draft being tested.
pub(crate) struct ConfigParts<'a> {
    pub(crate) kind: &'a str,
    pub(crate) base_url: &'a str,
    pub(crate) verify_tls: bool,
    pub(crate) ca_pem: &'a str,
    pub(crate) key: Option<Secret<String>>,
    pub(crate) headers: Vec<(String, Secret<String>)>,
}

/// The provider client's configuration for a selected provider.
fn config_of(selected: Selected) -> Result<ProviderConfig, BackendError> {
    let Selected { row, key, headers } = selected;
    build_config(ConfigParts {
        kind: &row.kind,
        base_url: &row.base_url,
        verify_tls: row.verify_tls,
        ca_pem: &row.ca_pem,
        key,
        headers,
    })
}

/// The provider client's configuration, with the transport and certificate
/// rules applied (`docs/03` §4.5).
pub(crate) fn build_config(parts: ConfigParts<'_>) -> Result<ProviderConfig, BackendError> {
    let ConfigParts {
        kind,
        base_url,
        verify_tls,
        ca_pem,
        key,
        headers,
    } = parts;
    let base = base_url.trim();
    let config = match kind {
        "anthropic" | "openai" | "openrouter" => {
            let kind = match kind {
                "anthropic" => HostedKind::Anthropic,
                "openai" => HostedKind::OpenAi,
                _ => HostedKind::OpenRouter,
            };
            let key = key.ok_or_else(|| invalid("API key"))?;
            let config = ProviderConfig::hosted(kind, key);
            if base.is_empty() {
                config
            } else {
                config.with_base_url(base).map_err(|_| invalid("address"))?
            }
        }
        kind => {
            let kind = match kind {
                "litellm" => SelfHostedKind::LiteLlm,
                "ollama" => SelfHostedKind::Ollama,
                _ => SelfHostedKind::Custom,
            };
            ProviderConfig::self_hosted(kind, base, key).map_err(|_| invalid("address"))?
        }
    };
    let config = config
        .verify_tls(verify_tls)
        .map_err(|_| invalid("certificate verification"))?;
    let config = if ca_pem.trim().is_empty() {
        config
    } else {
        config
            .with_ca_pem(ca_pem.as_bytes())
            .map_err(|_| invalid("certificate authority"))?
    };
    headers
        .into_iter()
        .try_fold(config, |config, (name, value)| {
            config
                .with_header(&name, value)
                .map_err(|_| invalid("custom headers"))
        })
}

/// A provider failure as the typed backend error.
pub(crate) fn provider_failure(error: &ProviderError) -> BackendError {
    BackendError::Provider {
        code: error.code(),
        title: error.title(),
        detail: error.detail(),
        next: error.next(),
    }
}

fn preview_of(prepared: &Prepared) -> RequestPreview {
    RequestPreview {
        provider: prepared.provider_name.clone(),
        model: prepared.options.model.clone(),
        system: prepared.request.system().map(str::to_owned),
        turns: prepared
            .request
            .messages()
            .iter()
            .map(|turn| PreviewTurn {
                role: match turn.role() {
                    Role::User => AssistantRole::User,
                    Role::Assistant => AssistantRole::Assistant,
                },
                text: turn.text().to_owned(),
            })
            .collect(),
        status: SanitizerStatus {
            rules_version: prepared.status.rules_version,
            redactions: prepared.status.redactions,
        },
    }
}

fn encode_proposals(proposals: &[CommandProposal]) -> String {
    Value::Array(
        proposals
            .iter()
            .map(|p| {
                json!({
                    "command": p.command,
                    "read_only": p.read_only,
                    "rationale": p.rationale,
                })
            })
            .collect(),
    )
    .to_string()
}

fn decode_proposals(text: &str) -> Vec<CommandProposal> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            Some(CommandProposal {
                command: item.get("command")?.as_str()?.to_owned(),
                read_only: item.get("read_only")?.as_bool()?,
                rationale: item
                    .get("rationale")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect()
}

fn role_name(role: AssistantRole) -> &'static str {
    match role {
        AssistantRole::User => "user",
        AssistantRole::Assistant => "assistant",
    }
}

fn message_of(row: AiMessage) -> AssistantMessage {
    AssistantMessage {
        role: if row.role == "user" {
            AssistantRole::User
        } else {
            AssistantRole::Assistant
        },
        content: row.content,
        proposals: decode_proposals(&row.proposals),
    }
}

/// Forward the provider's events to the UI and store the reply when it is done.
async fn forward(
    assistant: LocalAssistant,
    mut stream: EventStream,
    sender: mpsc::Sender<Result<AssistantEvent, BackendError>>,
    (conversation, provider): (String, String),
) {
    let mut reply = String::new();
    let mut proposals: Vec<CommandProposal> = Vec::new();
    loop {
        // Dropping the receiver cancels: the stream is dropped with this task.
        let next = tokio::select! {
            () = sender.closed() => return,
            next = stream.next() => next,
        };
        let event = match next {
            Some(Ok(event)) => event,
            Some(Err(error)) => {
                let _ = sender.send(Err(provider_failure(&error))).await;
                return;
            }
            None => {
                let ended = ProviderError::Malformed {
                    reason: "the reply ended before it was complete".to_owned(),
                };
                let _ = sender.send(Err(provider_failure(&ended))).await;
                return;
            }
        };
        let out = match event {
            ProviderEvent::Text(text) => {
                reply.push_str(&text);
                Some(AssistantEvent::Text(text))
            }
            ProviderEvent::Reasoning(_) => None,
            ProviderEvent::Proposal(raw) => {
                let proposal = CommandProposal {
                    read_only: classify(&raw.command).is_read_only(),
                    command: raw.command,
                    rationale: raw.rationale,
                };
                proposals.push(proposal.clone());
                Some(AssistantEvent::Proposal(proposal))
            }
            ProviderEvent::Usage(usage) => {
                assistant.add_usage(&provider, usage.input, usage.output, usage.estimated);
                None
            }
            ProviderEvent::Done => {
                assistant
                    .store_reply(&conversation, &reply, &proposals)
                    .await;
                let _ = sender.send(Ok(AssistantEvent::Finished)).await;
                return;
            }
        };
        if let Some(out) = out
            && sender.send(Ok(out)).await.is_err()
        {
            return;
        }
    }
}

impl LocalAssistant {
    /// Store the model's reply, sanitized. A failure is logged by the store
    /// layer; the reply was already shown, so it does not fail the stream.
    async fn store_reply(&self, conversation: &str, reply: &str, proposals: &[CommandProposal]) {
        let clean: Vec<CommandProposal> = proposals
            .iter()
            .map(|p| CommandProposal {
                command: self.clean(&p.command),
                read_only: p.read_only,
                rationale: self.clean(&p.rationale),
            })
            .collect();
        let message = AiMessage {
            role: "assistant".to_owned(),
            content: self.clean(reply),
            proposals: encode_proposals(&clean),
        };
        let id = conversation.to_owned();
        let _ = self
            .inner
            .db
            .run("saving the assistant's reply", move |store| {
                store.ai().append_messages(&id, &[message], now())
            })
            .await;
    }
}

#[async_trait]
impl Assistant for LocalAssistant {
    async fn complete(&self, request: AssistantRequest) -> Result<AssistantStream, BackendError> {
        let prepared = self.prepare(&request).await?;
        let provider = HttpProvider::new(&prepared.config).map_err(|_| invalid("provider"))?;
        let sanitized = preview_of(&prepared);
        let Prepared {
            request: sanitized_request,
            options,
            message,
            conversation,
            title,
            provider_id,
            ..
        } = prepared;
        self.inner
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(provider_id.clone())
            .or_default()
            .requests += 1;
        let stream = provider
            .stream(sanitized_request, options)
            .await
            .map_err(|error| provider_failure(&error))?;

        let is_new = conversation.is_none();
        let id = conversation.unwrap_or_else(|| format!("conversation-{}", correlation_id()));
        let stored = id.clone();
        self.inner
            .db
            .run("saving the conversation", move |store| {
                let stamp = now();
                if is_new {
                    store.ai().put_conversation(&stored, &title, stamp)?;
                }
                store.ai().append_messages(
                    &stored,
                    &[AiMessage {
                        role: "user".to_owned(),
                        content: message,
                        proposals: "[]".to_owned(),
                    }],
                    stamp,
                )
            })
            .await?;

        let (sender, events) = mpsc::channel(EVENT_BUFFER);
        tokio::spawn(forward(
            self.clone(),
            stream,
            sender,
            (id.clone(), provider_id),
        ));
        Ok(AssistantStream {
            conversation_id: id,
            sanitized,
            events,
        })
    }

    async fn preview(&self, request: AssistantRequest) -> Result<RequestPreview, BackendError> {
        Ok(preview_of(&self.prepare(&request).await?))
    }

    async fn conversations(&self) -> Result<Vec<AssistantConversation>, BackendError> {
        self.inner
            .db
            .run("loading conversations", |store| {
                let ai = store.ai();
                ai.conversations()?
                    .into_iter()
                    .map(|conversation| {
                        Ok(AssistantConversation {
                            messages: ai
                                .messages(&conversation.id, None)?
                                .into_iter()
                                .map(message_of)
                                .collect(),
                            id: conversation.id,
                            title: conversation.title,
                        })
                    })
                    .collect()
            })
            .await
    }

    async fn save_conversation(
        &self,
        conversation: AssistantConversation,
    ) -> Result<(), BackendError> {
        if conversation.id.trim().is_empty() {
            return Err(invalid("id"));
        }
        let title = self.clean(conversation.title.trim());
        if title.is_empty() {
            return Err(invalid("title"));
        }
        let messages: Vec<AiMessage> = conversation
            .messages
            .iter()
            .map(|message| AiMessage {
                role: role_name(message.role).to_owned(),
                content: self.clean(&message.content),
                proposals: encode_proposals(
                    &message
                        .proposals
                        .iter()
                        .map(|p| CommandProposal {
                            command: self.clean(&p.command),
                            read_only: p.read_only,
                            rationale: self.clean(&p.rationale),
                        })
                        .collect::<Vec<_>>(),
                ),
            })
            .collect();
        let id = conversation.id;
        self.inner
            .db
            .run("saving the conversation", move |store| {
                store
                    .ai()
                    .replace_conversation(&id, &title, &messages, now())
            })
            .await
    }

    async fn delete_conversation(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.inner
            .db
            .run("deleting a conversation", move |store| {
                store.ai().delete_conversation(&id)
            })
            .await
    }

    async fn quick_prompts(&self) -> Result<Vec<QuickPrompt>, BackendError> {
        self.inner
            .db
            .run("loading quick prompts", |store| {
                Ok(store
                    .ai()
                    .quick_prompts()?
                    .into_iter()
                    .map(|row| QuickPrompt {
                        id: row.id,
                        name: row.name,
                        text: row.text,
                    })
                    .collect())
            })
            .await
    }

    async fn save_quick_prompt(&self, prompt: QuickPrompt) -> Result<(), BackendError> {
        if prompt.id.trim().is_empty() {
            return Err(invalid("id"));
        }
        let name = prompt.name.trim().to_owned();
        if name.is_empty() {
            return Err(invalid("name"));
        }
        if prompt.text.trim().is_empty() {
            return Err(invalid("text"));
        }
        let row = QuickPromptRow {
            id: prompt.id,
            name,
            text: self.clean(&prompt.text),
        };
        self.inner
            .db
            .run("saving a quick prompt", move |store| {
                store.ai().put_quick_prompt(&row, now())
            })
            .await
    }

    async fn delete_quick_prompt(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.inner
            .db
            .run("deleting a quick prompt", move |store| {
                store.ai().delete_quick_prompt(&id)
            })
            .await
    }

    async fn token_usage(&self) -> TokenUsage {
        self.inner
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .fold(TokenUsage::default(), |total, one| TokenUsage {
                requests: total.requests.saturating_add(one.requests),
                input: total.input.saturating_add(one.input),
                output: total.output.saturating_add(one.output),
                estimated: total.estimated || one.estimated,
            })
    }

    async fn reset_token_usage(&self) {
        self.reset_usage();
    }
}
