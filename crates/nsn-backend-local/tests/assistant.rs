//! The assistant service through `LocalBackend` (`docs/12` M3-T3): provider
//! selection and capability, the preview that equals what a fake provider
//! received, history windows, stored conversations, quick prompts and failures.
//!
//! The provider is an in-process HTTP server on loopback that records what it
//! received. No external network.

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsn_backend::{Assistant, Backend, BackendEvent, WakeHub};
use nsn_backend_local::{LocalBackend, capabilities_for};
use nsn_core::{
    AssistantContext, AssistantConversation, AssistantEvent, AssistantMessage, AssistantRequest,
    AssistantRole, BackendError, Capabilities, CommandProposal, NextAction, QuickPrompt, Secret,
    UserFacing,
};
use nsn_store::{AiProvider, NewSetting, Store};
use nsn_vault::{KdfParams, Keychain, KeychainError, RecordKind, SharedStore, Vault};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio::time::timeout;

const MASTER: &str = "correct horse battery staple 7";
const WAIT: Duration = Duration::from_secs(20);

struct NoKeychain;

impl Keychain for NoKeychain {
    fn probe(&self) -> Result<(), KeychainError> {
        Err(KeychainError::Unavailable("tests have no keychain".into()))
    }

    fn get(&self, _id: &str) -> Result<Option<Secret<Vec<u8>>>, KeychainError> {
        self.probe().map(|()| None)
    }

    fn set(&self, _id: &str, _value: &Secret<Vec<u8>>) -> Result<(), KeychainError> {
        self.probe()
    }

    fn delete(&self, _id: &str) -> Result<(), KeychainError> {
        self.probe()
    }
}

/// A provider on loopback: it records every request (head and body) and
/// answers each with one scripted reply, then closes the connection.
struct Fake {
    addr: SocketAddr,
    received: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fake {
    async fn start(status: u16, content_type: &'static str, body: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&received);
        let task = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (log, body) = (Arc::clone(&log), body.clone());
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut chunk = [0_u8; 4096];
                    loop {
                        let Ok(read) = socket.read(&mut chunk).await else {
                            return;
                        };
                        if read == 0 {
                            return;
                        }
                        data.extend_from_slice(&chunk[..read]);
                        let text = String::from_utf8_lossy(&data).into_owned();
                        if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                            let wanted = head
                                .lines()
                                .find_map(|line| {
                                    line.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .and_then(|n| n.trim().parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            if rest.len() >= wanted {
                                log.lock().expect("log").push(text);
                                break;
                            }
                        }
                    }
                    let reply = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n{body}"
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Self {
            addr,
            received,
            task,
        }
    }

    /// An Ollama server answering `/api/chat` with a short reply and a proposal.
    async fn ollama() -> Self {
        let body = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"Check \"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"the vlan.\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"propose_command\",\"arguments\":{\"command\":\"show vlan brief\",\"rationale\":\"list vlans\"}}},{\"function\":{\"name\":\"propose_command\",\"arguments\":{\"command\":\"reload\",\"rationale\":\"restart\"}}}]},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":9,\"eval_count\":3}\n",
        );
        Self::start(200, "application/x-ndjson", body.to_owned()).await
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn requests(&self) -> Vec<String> {
        self.received.lock().expect("log").clone()
    }

    /// The last request body, parsed.
    fn last_body(&self) -> serde_json::Value {
        let all = self.requests();
        let last = all.last().expect("a request");
        let (_, body) = last.split_once("\r\n\r\n").expect("body");
        serde_json::from_str(body).expect("json body")
    }
}

struct Rig {
    backend: LocalBackend,
    store: SharedStore,
    vault: Vault,
}

fn provider(id: &str, kind: &str, base_url: &str) -> AiProvider {
    AiProvider {
        id: id.to_owned(),
        kind: kind.to_owned(),
        name: id.to_owned(),
        base_url: base_url.to_owned(),
        enabled: true,
        default_model: Some("test-model".to_owned()),
        models: "[]".to_owned(),
        max_tokens: Some(256),
        header_names: "[]".to_owned(),
        created_at: 1,
        updated_at: 1,
        verify_tls: true,
        ca_pem: String::new(),
    }
}

/// A backend over a store that already holds `providers`.
fn rig(providers: &[AiProvider]) -> Rig {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    for row in providers {
        store
            .lock()
            .expect("store")
            .ai()
            .put_provider(row)
            .expect("provider");
    }
    let vault = Vault::with_kdf_params(
        store.clone(),
        Arc::new(NoKeychain),
        KdfParams {
            m_kib: 32,
            t: 1,
            p: 1,
        },
    );
    let edit = std::env::temp_dir().join(format!("nsn-assistant-test-{}", std::process::id()));
    let backend = LocalBackend::new(&store, vault.clone(), Arc::new(WakeHub::new()), edit);
    Rig {
        backend,
        store,
        vault,
    }
}

impl Rig {
    fn assistant(&self) -> &dyn Assistant {
        self.backend
            .assistant()
            .expect("the local backend serves the assistant")
    }

    async fn unlock(&self) {
        self.backend
            .vault()
            .expect("vault")
            .create(&Secret::new(MASTER.to_owned()))
            .await
            .expect("create vault");
    }

    async fn put_key(&self, record: &str, key: &str) {
        self.vault
            .put(
                RecordKind::ApiKey,
                record,
                &Secret::new(key.as_bytes().to_vec()),
            )
            .await
            .expect("put key");
    }

    fn set_setting(&self, key: &str, value: &str) {
        self.store
            .lock()
            .expect("store")
            .settings()
            .put(&NewSetting {
                key: key.to_owned(),
                value: value.to_owned(),
                updated_at: 1,
            })
            .expect("setting");
    }

    /// Every conversation row and message, as text, for scanning.
    fn conversation_dump(&self) -> String {
        let store = self.store.lock().expect("store");
        let ai = store.ai();
        let mut out = String::new();
        for conversation in ai.conversations().expect("conversations") {
            let _ = writeln!(out, "{conversation:?}");
            for message in ai.messages(&conversation.id, None).expect("messages") {
                let _ = writeln!(out, "{message:?}");
            }
        }
        for prompt in ai.quick_prompts().expect("prompts") {
            let _ = writeln!(out, "{prompt:?}");
        }
        out
    }
}

fn ask(message: &str) -> AssistantRequest {
    AssistantRequest {
        conversation_id: None,
        message: message.to_owned(),
        context: AssistantContext::default(),
    }
}

/// Drain a stream to its end.
async fn drain(
    mut events: tokio::sync::mpsc::Receiver<Result<AssistantEvent, BackendError>>,
) -> Vec<Result<AssistantEvent, BackendError>> {
    let mut out = Vec::new();
    while let Some(event) = timeout(WAIT, events.recv()).await.expect("event in time") {
        let last = matches!(event, Ok(AssistantEvent::Finished) | Err(_));
        out.push(event);
        if last {
            break;
        }
    }
    out
}

#[tokio::test]
async fn a_request_runs_through_a_provider_and_the_preview_equals_what_it_received() {
    let fake = Fake::ollama().await;
    let rig = rig(&[provider("local", "ollama", &fake.url())]);
    assert!(rig.backend.capabilities().contains(Capabilities::ASSISTANT));
    rig.store
        .lock()
        .expect("store")
        .ai()
        .put_profile("Senior engineer, prefers brief answers", 1)
        .expect("profile");

    let marker = "CANARYassistantMARKER9f31";
    let request = AssistantRequest {
        conversation_id: None,
        message: "why is Gi0/1 down?".to_owned(),
        context: AssistantContext {
            terminal_text: format!("core-1#show run\nenable password {marker}\ncore-1#"),
            session_label: Some("core-1".to_owned()),
            ..AssistantContext::default()
        },
    };
    let preview = rig
        .assistant()
        .preview(request.clone())
        .await
        .expect("preview");
    assert_eq!(preview.provider, "local");
    assert_eq!(preview.model, "test-model");
    assert!(preview.status.redactions >= 1);
    assert_eq!(preview.status.rules_version, nsn_ai::RULESET_VERSION);
    let system = preview.system.clone().expect("system");
    assert!(
        system.contains("Senior engineer"),
        "the stored profile is used"
    );
    assert!(system.contains("Session: core-1"));
    assert!(!system.contains(marker));

    let stream = rig.assistant().complete(request).await.expect("complete");
    assert_eq!(
        stream.sanitized, preview,
        "preview and complete run one function"
    );
    let events = drain(stream.events).await;
    let events: Vec<AssistantEvent> = events.into_iter().map(|e| e.expect("event")).collect();
    assert_eq!(
        events,
        vec![
            AssistantEvent::Text("Check ".into()),
            AssistantEvent::Text("the vlan.".into()),
            AssistantEvent::Proposal(CommandProposal {
                command: "show vlan brief".into(),
                read_only: true,
                rationale: "list vlans".into(),
            }),
            AssistantEvent::Proposal(CommandProposal {
                command: "reload".into(),
                read_only: false,
                rationale: "restart".into(),
            }),
            AssistantEvent::Finished,
        ]
    );

    // What the provider received is the preview, turn for turn.
    let body = fake.last_body();
    let sent: Vec<(String, String)> = body["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| {
            (
                m["role"].as_str().expect("role").to_owned(),
                m["content"].as_str().expect("content").to_owned(),
            )
        })
        .collect();
    let mut expected = vec![("system".to_owned(), system)];
    for turn in &preview.turns {
        let role = match turn.role {
            AssistantRole::User => "user",
            AssistantRole::Assistant => "assistant",
        };
        expected.push((role.to_owned(), turn.text.clone()));
    }
    assert_eq!(sent, expected);
    assert!(!fake.requests().join("").contains(marker));

    // The exchange is stored, sanitized, and reads back.
    let saved = rig
        .assistant()
        .conversations()
        .await
        .expect("conversations");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, stream.conversation_id);
    assert_eq!(saved[0].title, "why is Gi0/1 down?");
    assert_eq!(saved[0].messages.len(), 2);
    assert_eq!(saved[0].messages[1].content, "Check the vlan.");
    assert_eq!(saved[0].messages[1].proposals.len(), 2);
    assert!(!saved[0].messages[1].proposals[1].read_only);
    let usage = rig.assistant().token_usage().await;
    assert_eq!((usage.requests, usage.input, usage.output), (1, 9, 3));
    assert!(!usage.estimated);
    rig.assistant().reset_token_usage().await;
    assert_eq!(rig.assistant().token_usage().await.requests, 0);
}

#[tokio::test]
async fn the_default_system_text_alone_redacts_nothing() {
    let rig = rig(&[provider("local", "ollama", "http://127.0.0.1:9")]);
    let preview = rig
        .assistant()
        .preview(ask("hello"))
        .await
        .expect("preview");
    assert_eq!(preview.status.redactions, 0);
    assert_eq!(preview.turns.len(), 1);
}

#[tokio::test]
async fn a_message_typed_with_a_secret_is_stored_redacted() {
    let fake = Fake::ollama().await;
    let rig = rig(&[provider("local", "ollama", &fake.url())]);
    let marker = "CANARYtypedSECRETd41c";
    let stream = rig
        .assistant()
        .complete(ask(&format!(
            "username admin password {marker}\nwhy does this fail?"
        )))
        .await
        .expect("complete");
    drain(stream.events).await;
    assert!(!rig.conversation_dump().contains(marker));
    assert!(!fake.requests().join("").contains(marker));
    let saved = rig
        .assistant()
        .conversations()
        .await
        .expect("conversations");
    assert!(saved[0].messages[0].content.contains("[REDACTED]"));
    assert!(saved[0].messages[0].content.contains("why does this fail?"));
}

#[tokio::test]
async fn the_history_window_truncates_and_a_conversation_continues() {
    let fake = Fake::ollama().await;
    let rig = rig(&[provider("local", "ollama", &fake.url())]);
    let messages: Vec<AssistantMessage> = (0..6)
        .map(|n| AssistantMessage {
            role: if n % 2 == 0 {
                AssistantRole::User
            } else {
                AssistantRole::Assistant
            },
            content: format!("m{n}"),
            proposals: Vec::new(),
        })
        .collect();
    rig.assistant()
        .save_conversation(AssistantConversation {
            id: "c1".to_owned(),
            title: "Saved".to_owned(),
            messages,
        })
        .await
        .expect("save");
    let continued = |text: &str| AssistantRequest {
        conversation_id: Some("c1".to_owned()),
        ..ask(text)
    };
    let texts = |preview: &nsn_core::RequestPreview| -> Vec<String> {
        preview.turns.iter().map(|t| t.text.clone()).collect()
    };

    let all = rig
        .assistant()
        .preview(continued("next"))
        .await
        .expect("preview");
    assert_eq!(texts(&all), ["m0", "m1", "m2", "m3", "m4", "m5", "next"]);

    rig.set_setting("ai.max_conversation_messages", "3");
    let three = rig
        .assistant()
        .preview(continued("next"))
        .await
        .expect("preview");
    // The newest three are m3 (model), m4, m5; a window never opens on a model turn.
    assert_eq!(texts(&three), ["m4", "m5", "next"]);

    rig.set_setting("ai.max_conversation_messages", "0");
    let unlimited = rig
        .assistant()
        .preview(continued("next"))
        .await
        .expect("preview");
    assert_eq!(texts(&unlimited).len(), 7);

    let missing = AssistantRequest {
        conversation_id: Some("nope".to_owned()),
        ..ask("x")
    };
    assert!(matches!(
        rig.assistant().preview(missing).await,
        Err(BackendError::NotFound { .. })
    ));

    // Completing in the conversation appends two messages to it.
    let stream = rig
        .assistant()
        .complete(continued("and then?"))
        .await
        .expect("complete");
    assert_eq!(stream.conversation_id, "c1");
    drain(stream.events).await;
    let saved = rig
        .assistant()
        .conversations()
        .await
        .expect("conversations");
    assert_eq!(saved[0].messages.len(), 8);
    assert_eq!(saved[0].messages[6].content, "and then?");
}

#[tokio::test]
async fn the_capability_follows_the_vault_and_the_key() {
    let rig = rig(&[provider("hosted", "openai", "http://127.0.0.1:9")]);
    let mut events = rig.backend.events();
    assert!(!rig.backend.capabilities().contains(Capabilities::ASSISTANT));
    assert!(matches!(
        rig.assistant().preview(ask("hi")).await,
        Err(BackendError::VaultLocked)
    ));
    assert_eq!(
        BackendError::VaultLocked.next(),
        Some(NextAction::UnlockVault)
    );

    rig.unlock().await;
    // Unlocked, but no key record: still not usable.
    assert!(!rig.backend.capabilities().contains(Capabilities::ASSISTANT));
    assert!(matches!(
        rig.assistant().preview(ask("hi")).await,
        Err(BackendError::Unavailable { .. })
    ));

    rig.put_key("ai.hosted", "sk-test-key-123456").await;
    let vault = rig.backend.vault().expect("vault");
    vault.lock().await;
    vault
        .unlock(&Secret::new(MASTER.to_owned()))
        .await
        .expect("unlock");
    assert!(rig.backend.capabilities().contains(Capabilities::ASSISTANT));
    let mut announced = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let BackendEvent::CapabilitiesChanged(capabilities) = event {
            announced.push(capabilities.contains(Capabilities::ASSISTANT));
        }
    }
    assert_eq!(announced, [false, false, true]);

    vault.lock().await;
    assert!(!rig.backend.capabilities().contains(Capabilities::ASSISTANT));
    assert_eq!(events.try_recv().ok(), Some(BackendEvent::VaultLocked));
    assert_eq!(
        events.try_recv().ok(),
        Some(BackendEvent::CapabilitiesChanged(capabilities_for(
            false,
            rig.backend.capabilities().contains(Capabilities::SERIAL),
            false
        )))
    );
}

#[tokio::test]
async fn a_provider_that_needs_no_key_keeps_the_capability_when_the_vault_locks() {
    let rig = rig(&[
        provider("hosted", "openai", "http://127.0.0.1:9"),
        provider("local", "ollama", "http://127.0.0.1:9"),
    ]);
    assert!(rig.backend.capabilities().contains(Capabilities::ASSISTANT));
    // A locked vault does not block a provider that needs none: the key-needing
    // one is skipped and the request would go to the other.
    let preview = rig.assistant().preview(ask("hi")).await.expect("preview");
    assert_eq!(preview.provider, "local");
}

#[tokio::test]
async fn a_disabled_provider_is_not_used_and_the_default_goes_first() {
    let mut off = provider("a-off", "ollama", "http://127.0.0.1:9");
    off.enabled = false;
    let rig = rig(&[
        off,
        provider("b", "ollama", "http://127.0.0.1:9"),
        provider("c", "ollama", "http://127.0.0.1:9"),
    ]);
    assert_eq!(
        rig.assistant()
            .preview(ask("x"))
            .await
            .expect("preview")
            .provider,
        "b"
    );
    rig.set_setting("ai.default_provider", "c");
    assert_eq!(
        rig.assistant()
            .preview(ask("x"))
            .await
            .expect("preview")
            .provider,
        "c"
    );
}

#[tokio::test]
async fn a_rejected_key_comes_back_as_a_typed_error_without_the_key() {
    let key = "sk-CANARYprovidersKEY77ab12";
    let fake = Fake::start(
        401,
        "application/json",
        format!("{{\"error\":{{\"message\":\"Incorrect API key provided: {key}\"}}}}"),
    )
    .await;
    let mut row = provider("custom", "custom", &fake.url());
    row.name = "Custom".to_owned();
    let rig = rig(&[row]);
    rig.unlock().await;
    rig.put_key("ai.custom", key).await;
    let error = rig
        .assistant()
        .complete(ask("hi"))
        .await
        .err()
        .expect("a 401");
    let BackendError::Provider { code, next, .. } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(*code, "ai.provider.auth");
    assert_eq!(*next, Some(NextAction::OpenSettings(nsn_core::Page::Ai)));
    let shown = format!("{error:?} {error} {} {}", error.title(), error.detail());
    assert!(!shown.contains(key), "{shown}");
    // The server did see the key, as a bearer token.
    assert!(fake.requests()[0].contains(key));
    assert_eq!(
        rig.conversation_dump(),
        "",
        "a refused request stores nothing"
    );
}

#[tokio::test]
async fn a_cut_stream_is_an_error_not_a_silent_success() {
    let fake = Fake::start(
        200,
        "application/x-ndjson",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"partial\"},\"done\":false}\n"
            .to_owned(),
    )
    .await;
    let rig = rig(&[provider("local", "ollama", &fake.url())]);
    let stream = rig.assistant().complete(ask("hi")).await.expect("complete");
    let events = drain(stream.events).await;
    assert!(matches!(events[0], Ok(AssistantEvent::Text(_))));
    assert!(matches!(
        events.last(),
        Some(Err(BackendError::Provider { .. }))
    ));
    // Only the user's message was stored; no reply for a stream that failed.
    let saved = rig
        .assistant()
        .conversations()
        .await
        .expect("conversations");
    assert_eq!(saved[0].messages.len(), 1);
}

#[tokio::test]
async fn conversations_and_quick_prompts_round_trip_and_delete() {
    let rig = rig(&[]);
    let assistant = rig.assistant();
    let marker = "CANARYsavedSECRET55ee";
    assistant
        .save_conversation(AssistantConversation {
            id: "c1".to_owned(),
            title: "Saved".to_owned(),
            messages: vec![AssistantMessage {
                role: AssistantRole::User,
                content: format!("enable password {marker}"),
                proposals: vec![CommandProposal {
                    command: "show clock".to_owned(),
                    read_only: true,
                    rationale: "time".to_owned(),
                }],
            }],
        })
        .await
        .expect("save");
    assert!(!rig.conversation_dump().contains(marker));
    let listed = assistant.conversations().await.expect("list");
    assert_eq!(listed[0].messages[0].proposals[0].command, "show clock");
    assert!(assistant.delete_conversation("c1").await.expect("delete"));
    assert!(!assistant.delete_conversation("c1").await.expect("delete"));
    assert!(matches!(
        assistant
            .save_conversation(AssistantConversation {
                id: " ".to_owned(),
                title: "x".to_owned(),
                messages: Vec::new(),
            })
            .await,
        Err(BackendError::InvalidInput { .. })
    ));

    assistant
        .save_quick_prompt(QuickPrompt {
            id: "q1".to_owned(),
            name: " Explain ".to_owned(),
            text: format!("Explain this:\nenable password {marker}"),
        })
        .await
        .expect("save prompt");
    let prompts = assistant.quick_prompts().await.expect("prompts");
    assert_eq!(prompts[0].name, "Explain");
    assert!(!prompts[0].text.contains(marker));
    for (name, text, field) in [("", "t", "name"), ("n", "  ", "text")] {
        let refused = assistant
            .save_quick_prompt(QuickPrompt {
                id: "q2".to_owned(),
                name: name.to_owned(),
                text: text.to_owned(),
            })
            .await;
        assert!(
            matches!(&refused, Err(BackendError::InvalidInput { field: f }) if f == field),
            "{refused:?}"
        );
    }
    assert!(assistant.delete_quick_prompt("q1").await.expect("delete"));
    assert!(!assistant.delete_quick_prompt("q1").await.expect("delete"));
}
