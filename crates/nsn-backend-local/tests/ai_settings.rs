//! The assistant's provider settings through `LocalBackend` (`docs/12` M3-T4):
//! saving providers and their keys, the capability that follows a save, the
//! connection test, the certificate policy, token usage and the data-security
//! settings reaching the sanitizer.
//!
//! The provider is an in-process HTTP server on loopback that records what it
//! received. No external network.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsn_backend::{
    AiProviderDraft, AiProviderKind, AiSettings, Backend, BackendEvent, CustomPatternDraft,
    HeaderChange, KeyChange, KeyState, SANITIZE_ALLOWLIST, SANITIZE_CUSTOM, SANITIZE_IPV4,
    SanitizerTrial, WakeHub, encode_custom_patterns,
};
use nsn_backend_local::LocalBackend;
use nsn_core::{
    AssistantContext, AssistantRequest, BackendError, Capabilities, Secret, UserFacing,
};
use nsn_store::{NewSetting, Store};
use nsn_vault::{KdfParams, Keychain, KeychainError, RecordKind, SharedStore, Vault};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

const MASTER: &str = "correct horse battery staple 7";
const KEY: &str = "sk-canary-settings-4c19e7a2";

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

/// A provider on loopback that records every request and answers each with
/// one scripted reply.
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

    /// An Ollama server: a model list, and a short chat reply.
    async fn ollama() -> Self {
        let body = concat!(
            "{\"models\":[{\"name\":\"llama3:8b\"},{\"name\":\"qwen2:7b\"}],",
            "\"message\":{\"role\":\"assistant\",\"content\":\"ok\"},\"done\":true,",
            "\"prompt_eval_count\":9,\"eval_count\":3}\n",
        );
        Self::start(200, "application/json", body.to_owned()).await
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn requests(&self) -> Vec<String> {
        self.received.lock().expect("log").clone()
    }
}

struct Rig {
    backend: LocalBackend,
    store: SharedStore,
}

fn rig() -> Rig {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let vault = Vault::with_kdf_params(
        store.clone(),
        Arc::new(NoKeychain),
        KdfParams {
            m_kib: 32,
            t: 1,
            p: 1,
        },
    );
    let edit = std::env::temp_dir().join(format!("nsn-ai-settings-test-{}", std::process::id()));
    let backend = LocalBackend::new(&store, vault, Arc::new(WakeHub::new()), edit);
    Rig { backend, store }
}

impl Rig {
    fn settings(&self) -> &dyn AiSettings {
        self.backend
            .ai_settings()
            .expect("the local backend serves AI settings")
    }

    async fn unlock(&self) {
        self.backend
            .vault()
            .expect("vault")
            .create(&Secret::new(MASTER.to_owned()))
            .await
            .expect("create vault");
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

    fn assistant_usable(&self) -> bool {
        self.backend
            .capabilities()
            .contains(Capabilities::ASSISTANT)
    }
}

fn draft(kind: AiProviderKind, base_url: &str) -> AiProviderDraft {
    AiProviderDraft {
        kind,
        enabled: true,
        base_url: base_url.to_owned(),
        default_model: Some("llama3:8b".to_owned()),
        models: vec!["llama3:8b".to_owned()],
        max_tokens: Some(512),
        verify_tls: true,
        ca_pem: String::new(),
        key: KeyChange::Keep,
        headers: Vec::new(),
    }
}

fn ask(message: &str) -> AssistantRequest {
    AssistantRequest {
        conversation_id: None,
        message: message.to_owned(),
        context: AssistantContext::default(),
    }
}

#[tokio::test]
async fn nothing_is_set_up_at_first() {
    let rig = rig();
    let providers = rig.settings().providers().await.expect("providers");
    assert_eq!(
        providers.iter().map(|p| p.kind).collect::<Vec<_>>(),
        AiProviderKind::ALL
    );
    assert!(
        providers
            .iter()
            .all(|p| !p.saved && !p.enabled && !p.configured())
    );
    assert!(providers.iter().all(|p| p.key == KeyState::Locked));
    assert!(providers.iter().all(|p| p.verify_tls && !p.unverified()));
    assert!(!rig.assistant_usable());
}

#[tokio::test]
async fn saving_a_provider_that_needs_no_key_turns_the_assistant_on_and_announces_it() {
    let rig = rig();
    let fake = Fake::ollama().await;
    let mut events = rig.backend.events();
    rig.settings()
        .save_provider(draft(AiProviderKind::Ollama, &fake.url()))
        .await
        .expect("save");
    assert!(rig.assistant_usable());
    let mut announced = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let BackendEvent::CapabilitiesChanged(capabilities) = event {
            announced.push(capabilities.contains(Capabilities::ASSISTANT));
        }
    }
    assert_eq!(announced, [true]);
    let saved = rig.settings().providers().await.expect("providers");
    let ollama = saved
        .iter()
        .find(|p| p.kind == AiProviderKind::Ollama)
        .expect("ollama");
    assert!(ollama.saved && ollama.enabled && ollama.configured());
    assert_eq!(ollama.base_url, fake.url());
    assert_eq!(ollama.default_model.as_deref(), Some("llama3:8b"));
    assert_eq!(ollama.max_tokens, Some(512));

    // Turning it off drops the capability again.
    let mut off = draft(AiProviderKind::Ollama, &fake.url());
    off.enabled = false;
    rig.settings().save_provider(off).await.expect("save");
    assert!(!rig.assistant_usable());
}

#[tokio::test]
async fn a_key_is_stored_under_its_record_and_never_returned() {
    let rig = rig();
    let mut with_key = draft(AiProviderKind::Anthropic, "");
    with_key.key = KeyChange::Set(Secret::new(format!("  {KEY}  ")));
    // Locked: the key cannot be stored, and the action says why.
    let refused = rig.settings().save_provider(with_key).await;
    assert!(matches!(refused, Err(BackendError::VaultLocked)));
    assert!(!rig.assistant_usable());

    rig.unlock().await;
    let mut with_key = draft(AiProviderKind::Anthropic, "");
    with_key.key = KeyChange::Set(Secret::new(format!("  {KEY}  ")));
    rig.settings().save_provider(with_key).await.expect("save");
    assert!(rig.assistant_usable());

    let vault = rig.backend.vault().expect("vault");
    assert!(vault.status().await.expect("status").unlocked);
    let stored = rig
        .vault_key("ai.anthropic")
        .await
        .expect("the key record exists");
    assert_eq!(stored, KEY, "the key is trimmed and stored as typed");

    let listed = rig.settings().providers().await.expect("providers");
    let anthropic = &listed[0];
    assert_eq!(anthropic.kind, AiProviderKind::Anthropic);
    assert_eq!(anthropic.key, KeyState::Saved);
    assert!(!format!("{listed:?}").contains(KEY));

    rig.settings()
        .remove_key(AiProviderKind::Anthropic)
        .await
        .expect("remove");
    assert!(rig.vault_key("ai.anthropic").await.is_none());
    assert!(!rig.assistant_usable(), "no key, no assistant");
    let listed = rig.settings().providers().await.expect("providers");
    assert_eq!(listed[0].key, KeyState::Missing);
    assert!(!listed[0].configured());
}

impl Rig {
    async fn vault_key(&self, record: &str) -> Option<String> {
        let vault = Vault::with_kdf_params(
            self.store.clone(),
            Arc::new(NoKeychain),
            KdfParams {
                m_kib: 32,
                t: 1,
                p: 1,
            },
        );
        // The backend's own vault is not reachable from here, so read through
        // an unlocked copy over the same store.
        vault
            .unlock(&Secret::new(MASTER.to_owned()))
            .await
            .expect("unlock");
        vault
            .get(RecordKind::ApiKey, record)
            .await
            .expect("get")
            .map(|bytes| String::from_utf8(bytes.expose_secret().clone()).expect("utf8"))
    }
}

#[tokio::test]
async fn the_transport_and_certificate_rules_refuse_what_they_must() {
    let rig = rig();
    rig.unlock().await;
    // A hosted kind always verifies.
    let mut hosted = draft(AiProviderKind::OpenAi, "");
    hosted.verify_tls = false;
    assert!(matches!(
        rig.settings().save_provider(hosted).await,
        Err(BackendError::InvalidInput { .. })
    ));
    // A public http:// address is refused.
    assert!(matches!(
        rig.settings()
            .save_provider(draft(AiProviderKind::Custom, "http://8.8.8.8/v1"))
            .await,
        Err(BackendError::InvalidInput { .. })
    ));
    // A self-hosted provider needs its address.
    assert!(matches!(
        rig.settings()
            .save_provider(draft(AiProviderKind::LiteLlm, " "))
            .await,
        Err(BackendError::InvalidInput { .. })
    ));
    // A CA file with no certificate is refused.
    let mut bad_ca = draft(AiProviderKind::Custom, "https://llm.example/v1");
    bad_ca.ca_pem = "not a certificate".to_owned();
    assert!(matches!(
        rig.settings().save_provider(bad_ca).await,
        Err(BackendError::InvalidInput { .. })
    ));
    assert!(
        rig.settings()
            .providers()
            .await
            .expect("providers")
            .iter()
            .all(|p| !p.saved),
        "a refused save writes nothing"
    );
}

#[tokio::test]
async fn turning_verification_off_for_a_self_hosted_provider_is_kept_and_flagged() {
    let rig = rig();
    let mut custom = draft(AiProviderKind::Custom, "https://llm.example/v1");
    custom.verify_tls = false;
    rig.settings().save_provider(custom).await.expect("save");
    let listed = rig.settings().providers().await.expect("providers");
    let custom = listed
        .iter()
        .find(|p| p.kind == AiProviderKind::Custom)
        .expect("custom");
    assert!(!custom.verify_tls);
    assert!(custom.unverified());
    assert!(
        listed
            .iter()
            .filter(|p| p.kind != AiProviderKind::Custom)
            .all(|p| !p.unverified())
    );
}

#[tokio::test]
async fn test_connection_lists_models_and_a_failure_is_typed_and_clean() {
    let rig = rig();
    let fake = Fake::ollama().await;
    let models = rig
        .settings()
        .test_connection(draft(AiProviderKind::Ollama, &fake.url()))
        .await
        .expect("models");
    assert_eq!(models, ["llama3:8b", "qwen2:7b"]);
    assert_eq!(fake.requests().len(), 1);
    assert!(fake.requests()[0].starts_with("GET /api/tags"));
    // Testing saves nothing.
    assert!(!rig.assistant_usable());

    // A key that is refused: the provider's error comes back typed, and it
    // carries neither the key nor the server's echo of it.
    let refusing = Fake::start(
        401,
        "application/json",
        format!("{{\"error\":{{\"message\":\"bad key {KEY}\"}}}}"),
    )
    .await;
    let mut with_key = draft(AiProviderKind::Custom, &refusing.url());
    with_key.key = KeyChange::Set(Secret::new(KEY.to_owned()));
    let failure = rig
        .settings()
        .test_connection(with_key)
        .await
        .expect_err("refused");
    assert!(
        refusing.requests()[0].contains(KEY),
        "the server received the key"
    );
    let BackendError::Provider { code, .. } = &failure else {
        panic!("a typed provider failure, not {failure:?}");
    };
    assert_eq!(*code, "ai.provider.auth");
    let shown = format!("{failure:?} {} {}", failure.title(), failure.detail());
    assert!(!shown.contains(KEY));
}

#[tokio::test]
async fn a_hosted_provider_cannot_be_tested_with_a_locked_vault_and_no_typed_key() {
    let rig = rig();
    assert!(matches!(
        rig.settings()
            .test_connection(draft(AiProviderKind::Anthropic, ""))
            .await,
        Err(BackendError::VaultLocked)
    ));
}

#[tokio::test]
async fn the_default_provider_and_the_usage_counts() {
    let rig = rig();
    let fake = Fake::ollama().await;
    rig.settings()
        .save_provider(draft(AiProviderKind::Ollama, &fake.url()))
        .await
        .expect("save");
    rig.settings()
        .set_default(AiProviderKind::Ollama)
        .await
        .expect("default");
    let listed = rig.settings().providers().await.expect("providers");
    assert!(
        listed
            .iter()
            .filter(|p| p.is_default)
            .map(|p| p.kind)
            .eq([AiProviderKind::Ollama])
    );

    let mut stream = rig
        .backend
        .assistant()
        .expect("assistant")
        .complete(ask("hello"))
        .await
        .expect("complete");
    while let Some(event) = tokio::time::timeout(Duration::from_secs(20), stream.events.recv())
        .await
        .expect("in time")
    {
        event.expect("event");
    }
    let usage = rig.settings().usage().await;
    let ollama = usage
        .iter()
        .find(|row| row.kind == AiProviderKind::Ollama)
        .expect("ollama");
    assert_eq!(ollama.usage.requests, 1);
    assert_eq!(ollama.usage.input, 9);
    assert_eq!(ollama.usage.output, 3);
    assert!(
        usage
            .iter()
            .filter(|row| row.kind != AiProviderKind::Ollama)
            .all(|row| row.usage.requests == 0)
    );
    rig.settings().reset_usage().await;
    assert!(
        rig.settings()
            .usage()
            .await
            .iter()
            .all(|row| row.usage.requests == 0 && row.usage.input == 0)
    );
}

#[tokio::test]
async fn custom_header_values_go_to_the_vault_and_their_names_to_the_row() {
    let rig = rig();
    rig.unlock().await;
    let fake = Fake::ollama().await;
    let mut custom = draft(AiProviderKind::Custom, &fake.url());
    custom.headers = vec![HeaderChange::Set(
        "x-gateway-token".to_owned(),
        Secret::new("hv-canary-settings-0b77".to_owned()),
    )];
    rig.settings().save_provider(custom).await.expect("save");
    let listed = rig.settings().providers().await.expect("providers");
    let custom = listed
        .iter()
        .find(|p| p.kind == AiProviderKind::Custom)
        .expect("custom");
    assert_eq!(custom.header_names, ["x-gateway-token"]);
    let record = rig.vault_key("ai.custom:headers").await.expect("record");
    assert!(record.contains("hv-canary-settings-0b77"));
    assert!(!format!("{listed:?}").contains("hv-canary"));

    let mut forget = draft(AiProviderKind::Custom, &fake.url());
    forget.headers = vec![HeaderChange::Remove("x-gateway-token".to_owned())];
    rig.settings().save_provider(forget).await.expect("save");
    assert!(rig.vault_key("ai.custom:headers").await.is_none());
    // Only the custom kind takes headers.
    let mut other = draft(AiProviderKind::Ollama, &fake.url());
    other.headers = vec![HeaderChange::Set(
        "x".to_owned(),
        Secret::new("y".to_owned()),
    )];
    assert!(matches!(
        rig.settings().save_provider(other).await,
        Err(BackendError::InvalidInput { .. })
    ));
}

#[tokio::test]
async fn data_security_settings_reach_the_sanitizer_and_a_bad_pattern_fails_closed() {
    let rig = rig();
    let fake = Fake::ollama().await;
    rig.settings()
        .save_provider(draft(AiProviderKind::Ollama, &fake.url()))
        .await
        .expect("save");
    let assistant = rig.backend.assistant().expect("assistant");

    let preview = assistant
        .preview(ask("ping 10.20.30.40 for INC12345"))
        .await
        .expect("preview");
    let sent = &preview.turns.last().expect("turn").text;
    assert!(
        sent.contains("10.20.30.40"),
        "optional rules are off by default"
    );

    rig.set_setting(SANITIZE_IPV4, "true");
    rig.set_setting(
        SANITIZE_CUSTOM,
        &encode_custom_patterns(&[CustomPatternDraft {
            name: "Ticket".to_owned(),
            regex: r"INC\d+".to_owned(),
            replacement: "[TICKET]".to_owned(),
        }]),
    );
    let preview = assistant
        .preview(ask("ping 10.20.30.40 for INC12345"))
        .await
        .expect("preview");
    let sent = &preview.turns.last().expect("turn").text;
    assert!(
        sent.contains("[IP-1]") && sent.contains("[TICKET]"),
        "{sent}"
    );

    // The allowlist keeps an optional match; it never defeats a mandatory rule.
    rig.set_setting(SANITIZE_ALLOWLIST, "10.20.30.40");
    let preview = assistant
        .preview(ask("ping 10.20.30.40 snmp-server community s3cretcomm"))
        .await
        .expect("preview");
    let sent = &preview.turns.last().expect("turn").text;
    assert!(
        sent.contains("10.20.30.40") && !sent.contains("s3cretcomm"),
        "{sent}"
    );

    // A pattern the engine refuses stops the request instead of being skipped.
    rig.set_setting(
        SANITIZE_CUSTOM,
        &encode_custom_patterns(&[CustomPatternDraft {
            name: "Broken".to_owned(),
            regex: "(unclosed".to_owned(),
            replacement: "x".to_owned(),
        }]),
    );
    assert!(matches!(
        assistant.preview(ask("hello")).await,
        Err(BackendError::InvalidInput { .. })
    ));
}

#[tokio::test]
async fn the_trial_runs_the_engine_and_reports_a_refused_pattern() {
    let rig = rig();
    let outcome = rig.settings().try_sanitizer(&SanitizerTrial {
        ipv4: true,
        custom: vec![CustomPatternDraft {
            name: "Ticket".to_owned(),
            regex: r"INC\d+".to_owned(),
            replacement: "[TICKET]".to_owned(),
        }],
        sample: "host 10.0.0.1 INC77 enable secret 5 abcdef".to_owned(),
        ..SanitizerTrial::default()
    });
    assert_eq!(outcome.problems, Vec::new());
    assert!(outcome.output.contains("[IP-1]") && outcome.output.contains("[TICKET]"));
    assert!(!outcome.output.contains("abcdef"));
    assert_eq!(outcome.redactions, 3);

    let refused = rig.settings().try_sanitizer(&SanitizerTrial {
        custom: vec![CustomPatternDraft {
            name: "Broken".to_owned(),
            regex: "(unclosed".to_owned(),
            replacement: "x".to_owned(),
        }],
        sample: "text".to_owned(),
        ..SanitizerTrial::default()
    });
    assert_eq!(refused.problems.len(), 1);
    assert_eq!(refused.problems[0].index, 0);
    assert!(refused.output.is_empty(), "the trial fails closed too");

    let rules = rig.settings().mandatory_rules();
    assert_eq!(rules.version, nsn_ai::RULESET_VERSION);
    assert_eq!(rules.rules.len(), 16);
}
