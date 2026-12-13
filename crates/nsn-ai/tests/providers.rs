//! Provider clients against in-process fake servers on loopback that speak the
//! real wire formats (`docs/12` M3-T2). Nothing here touches the network.

mod fixture;

use std::time::Duration;

use fixture::{Identity, Reply, Server, Tail};
use nsn_ai::{
    ConfigError, HostedKind, HttpProvider, KnownSecrets, Options, Provider, ProviderConfig,
    ProviderError, ProviderEvent, ProviderKind, RawProposal, SanitizedMessage, SanitizedRequest,
    Sanitizer, SelfHostedKind, Timeouts, Usage,
};
use nsn_core::Secret;

const KEY: &str = "sk-canary-key-93b1d7f40a6e";

fn request(text: &str) -> SanitizedRequest {
    let sanitizer = Sanitizer::mandatory_only(KnownSecrets::new());
    let mut run = sanitizer.begin(&[]);
    SanitizedRequest::new(
        Some(run.text("You are a network assistant.")),
        vec![SanitizedMessage::user(run.text(text))],
    )
}

fn options(propose: bool) -> Options {
    Options {
        model: "test-model".into(),
        max_tokens: Some(256),
        temperature: None,
        propose_command: propose,
    }
}

fn fast() -> Timeouts {
    Timeouts {
        connect: Duration::from_secs(2),
        first_byte: Duration::from_secs(5),
        idle: Duration::from_secs(5),
    }
}

fn custom(url: &str) -> HttpProvider {
    let config = ProviderConfig::self_hosted(
        SelfHostedKind::Custom,
        url,
        Some(Secret::new(KEY.to_owned())),
    )
    .unwrap()
    .with_timeouts(fast());
    HttpProvider::new(&config).unwrap()
}

fn ollama(url: &str) -> HttpProvider {
    let config = ProviderConfig::self_hosted(SelfHostedKind::Ollama, url, None)
        .unwrap()
        .with_timeouts(fast());
    HttpProvider::new(&config).unwrap()
}

fn anthropic(url: &str) -> HttpProvider {
    let config = ProviderConfig::hosted(HostedKind::Anthropic, Secret::new(KEY.to_owned()))
        .with_base_url(url)
        .unwrap()
        .with_timeouts(fast());
    HttpProvider::new(&config).unwrap()
}

/// Drain a stream: the events, and the error that ended it, if any.
async fn drain(
    provider: &impl Provider,
    propose: bool,
) -> (Vec<ProviderEvent>, Option<ProviderError>) {
    let mut stream = provider
        .stream(request("show me the routes"), options(propose))
        .await
        .expect("stream starts");
    let mut events = Vec::new();
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => events.push(event),
            Err(error) => return (events, Some(error)),
        }
    }
    (events, None)
}

fn text_of(events: &[ProviderEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            ProviderEvent::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

const ANTHROPIC_SSE: &str = "event: message_start\r\n\
data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":25,\"output_tokens\":1}}}\r\n\r\n\
: a comment\r\n\
event: ping\r\ndata: {\"type\":\"ping\"}\r\n\r\n\
event: content_block_start\r\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\r\n\r\n\
event: content_block_delta\r\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Look at routes. \"}}\r\n\r\n\
event: content_block_start\r\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\r\n\r\n\
event: content_block_delta\r\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Run \"}}\r\n\r\n\
event: content_block_delta\r\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"it \\u00e9\"}}\r\n\r\n\
event: content_block_start\r\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"propose_command\",\"input\":{}}}\r\n\r\n\
event: content_block_delta\r\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"command\\\": \\\"show ip \"}}\r\n\r\n\
event: content_block_delta\r\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"route\\\", \\\"rationale\\\": \\\"routes\\\"}\"}}\r\n\r\n\
event: content_block_stop\r\ndata: {\"type\":\"content_block_stop\",\"index\":2}\r\n\r\n\
event: message_delta\r\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":42}}\r\n\r\n\
event: message_stop\r\ndata: {\"type\":\"message_stop\"}\r\n\r\n";

fn expected_anthropic() -> Vec<ProviderEvent> {
    vec![
        ProviderEvent::Reasoning("Look at routes. ".into()),
        ProviderEvent::Text("Run ".into()),
        ProviderEvent::Text("it \u{e9}".into()),
        ProviderEvent::Proposal(RawProposal {
            command: "show ip route".into(),
            rationale: "routes".into(),
        }),
        ProviderEvent::Usage(Usage {
            input: 25,
            output: 42,
            estimated: false,
        }),
        ProviderEvent::Done,
    ]
}

#[tokio::test]
async fn anthropic_streams_end_to_end_for_any_chunk_size() {
    for split in [1, 5, 64, usize::MAX] {
        let server = Server::start(move |_| Reply::sse(ANTHROPIC_SSE, split)).await;
        let provider = anthropic(&server.http_url());
        let (events, error) = drain(&provider, true).await;
        assert_eq!(error, None, "split {split}");
        assert_eq!(events, expected_anthropic(), "split {split}");
    }
}

#[tokio::test]
async fn anthropic_request_carries_the_key_the_version_the_system_text_and_one_tool() {
    let server = Server::start(|_| Reply::sse(ANTHROPIC_SSE, usize::MAX)).await;
    let provider = anthropic(&server.http_url());
    drain(&provider, true).await;
    let seen = &server.requests()[0];
    assert_eq!(seen.method, "POST");
    assert_eq!(seen.path, "/v1/messages");
    assert_eq!(seen.header("x-api-key"), Some(KEY));
    assert_eq!(seen.header("anthropic-version"), Some("2023-06-01"));
    let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
    assert_eq!(body["stream"], true);
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["max_tokens"], 256);
    assert_eq!(body["system"], "You are a network assistant.");
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["tools"].as_array().unwrap().len(), 1);
    assert_eq!(body["tools"][0]["name"], "propose_command");
    assert!(!seen.path.contains(KEY));

    let plain = Server::start(|_| Reply::sse(ANTHROPIC_SSE, usize::MAX)).await;
    drain(&anthropic(&plain.http_url()), false).await;
    let body: serde_json::Value = serde_json::from_str(&plain.requests()[0].body).unwrap();
    assert!(body.get("tools").is_none());
}

const OPENAI_SSE: &str = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"reasoning_content\":\"think \"}}]}\r\n\r\n\
: keep-alive\r\n\r\n\
data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\r\n\r\n\
data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\r\n\r\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"type\":\"function\",\"function\":{\"name\":\"propose_command\",\"arguments\":\"\"}}]}}]}\r\n\r\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"command\\\":\\\"show vlan\"}}]}}]}\r\n\r\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\",\\\"rationale\\\":\\\"vlans\\\"}\"}}]}}]}\r\n\r\n\
data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\r\n\r\n\
data: {\"choices\":[],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":7}}\r\n\r\n\
data: [DONE]\r\n\r\n";

#[tokio::test]
async fn openai_compatible_streams_end_to_end_for_any_chunk_size() {
    let expected = vec![
        ProviderEvent::Reasoning("think ".into()),
        ProviderEvent::Text("Hel".into()),
        ProviderEvent::Text("lo".into()),
        ProviderEvent::Proposal(RawProposal {
            command: "show vlan".into(),
            rationale: "vlans".into(),
        }),
        ProviderEvent::Usage(Usage {
            input: 11,
            output: 7,
            estimated: false,
        }),
        ProviderEvent::Done,
    ];
    for split in [1, 7, 100, usize::MAX] {
        let server = Server::start(move |_| Reply::sse(OPENAI_SSE, split)).await;
        let provider = custom(&format!("{}/v1", server.http_url()));
        let (events, error) = drain(&provider, true).await;
        assert_eq!(error, None, "split {split}");
        assert_eq!(events, expected, "split {split}");
    }
}

#[tokio::test]
async fn openai_request_carries_a_bearer_key_usage_option_and_the_one_tool() {
    let server = Server::start(|_| Reply::sse(OPENAI_SSE, usize::MAX)).await;
    let provider = custom(&format!("{}/v1", server.http_url()));
    drain(&provider, true).await;
    let seen = &server.requests()[0];
    assert_eq!(seen.path, "/v1/chat/completions");
    assert_eq!(
        seen.header("authorization"),
        Some(format!("Bearer {KEY}").as_str())
    );
    let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["max_tokens"], 256);
    assert_eq!(body["tools"].as_array().unwrap().len(), 1);
    assert_eq!(body["tools"][0]["function"]["name"], "propose_command");
}

#[tokio::test]
async fn custom_headers_are_sent() {
    let server = Server::start(|_| Reply::sse(OPENAI_SSE, usize::MAX)).await;
    let config = ProviderConfig::self_hosted(SelfHostedKind::Custom, &server.http_url(), None)
        .unwrap()
        .with_header("X-Gateway-Token", Secret::new("gw-token-77".into()))
        .unwrap();
    drain(&HttpProvider::new(&config).unwrap(), false).await;
    assert_eq!(
        server.requests()[0].header("x-gateway-token"),
        Some("gw-token-77")
    );
}

const OLLAMA_NDJSON: &str = "{\"message\":{\"role\":\"assistant\",\"thinking\":\"hm \"},\"done\":false}\n\
{\"message\":{\"role\":\"assistant\",\"content\":\"Hi \"},\"done\":false}\n\
{\"message\":{\"role\":\"assistant\",\"content\":\"there\"},\"done\":false}\n\
{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":9,\"eval_count\":3}";

#[tokio::test]
async fn ollama_streams_ndjson_for_any_chunk_size() {
    let expected = vec![
        ProviderEvent::Reasoning("hm ".into()),
        ProviderEvent::Text("Hi ".into()),
        ProviderEvent::Text("there".into()),
        ProviderEvent::Usage(Usage {
            input: 9,
            output: 3,
            estimated: false,
        }),
        ProviderEvent::Done,
    ];
    for split in [1, 9, usize::MAX] {
        let server = Server::start(move |_| Reply::ndjson(OLLAMA_NDJSON, split)).await;
        let (events, error) = drain(&ollama(&server.http_url()), false).await;
        assert_eq!(error, None, "split {split}");
        assert_eq!(events, expected, "split {split}");
        let seen = &server.requests()[0];
        assert_eq!(seen.path, "/api/chat");
        assert!(seen.header("authorization").is_none());
        let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
        assert_eq!(body["options"]["num_predict"], 256);
    }
}

#[tokio::test]
async fn usage_is_estimated_and_marked_when_the_provider_sends_none() {
    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"12345678\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    let server = Server::start(move |_| Reply::sse(body, 3)).await;
    let (events, error) = drain(&custom(&server.http_url()), false).await;
    assert_eq!(error, None);
    let usage = events
        .iter()
        .find_map(|e| match e {
            ProviderEvent::Usage(u) => Some(*u),
            _ => None,
        })
        .expect("a usage event");
    assert!(usage.estimated);
    assert_eq!(usage.output, 2);
    assert!(usage.input >= 1);
    assert_eq!(events.last(), Some(&ProviderEvent::Done));
}

#[tokio::test]
async fn a_stream_cut_in_the_middle_is_a_network_error_after_the_text_so_far() {
    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n";
    let server = Server::start(move |_| Reply::sse(body, usize::MAX).tail(Tail::Cut)).await;
    let (events, error) = drain(&custom(&server.http_url()), false).await;
    assert_eq!(text_of(&events), "partial");
    assert!(
        matches!(error, Some(ProviderError::Network { .. })),
        "{error:?}"
    );
    assert!(!events.contains(&ProviderEvent::Done));
}

#[tokio::test]
async fn a_stream_that_ends_without_its_terminator_is_an_error_not_a_success() {
    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n";
    let server = Server::start(move |_| Reply::sse(body, usize::MAX)).await;
    let (events, error) = drain(&custom(&server.http_url()), false).await;
    assert_eq!(text_of(&events), "partial");
    assert!(
        matches!(error, Some(ProviderError::Malformed { .. })),
        "{error:?}"
    );

    let anthropic_body = "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"x\"}}\n\ndata: {\"type\":\"content";
    let server = Server::start(move |_| Reply::sse(anthropic_body, usize::MAX)).await;
    let (_, error) = drain(&anthropic(&server.http_url()), false).await;
    assert!(
        matches!(error, Some(ProviderError::Malformed { .. })),
        "{error:?}"
    );

    let ndjson = "{\"message\":{\"content\":\"x\"},\"done\":false}\n";
    let server = Server::start(move |_| Reply::ndjson(ndjson, usize::MAX)).await;
    let (_, error) = drain(&ollama(&server.http_url()), false).await;
    assert!(
        matches!(error, Some(ProviderError::Malformed { .. })),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_error_event_inside_a_stream_is_typed() {
    let body = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n";
    let server = Server::start(move |_| Reply::sse(body, 4)).await;
    let (_, error) = drain(&anthropic(&server.http_url()), false).await;
    assert!(
        matches!(error, Some(ProviderError::Unavailable { .. })),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_unknown_tool_is_ignored_and_a_bad_argument_is_text() {
    let body = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"run_command\",\"arguments\":\"{\\\"command\\\":\\\"reload\\\"}\"}},{\"index\":1,\"function\":{\"name\":\"propose_command\",\"arguments\":\"{\\\"comm\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n";
    let server = Server::start(move |_| Reply::sse(body, usize::MAX)).await;
    let (events, error) = drain(&custom(&server.http_url()), true).await;
    assert_eq!(error, None);
    assert_eq!(text_of(&events), "{\"comm");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ProviderEvent::Proposal(_)))
    );
}

#[tokio::test]
async fn a_401_whose_body_echoes_the_key_leaves_no_key_in_the_error() {
    let server = Server::start(|received| {
        let echoed = received
            .header("x-api-key")
            .or(received.header("authorization"))
            .unwrap_or("none")
            .to_owned();
        Reply::json(
            401,
            &format!("{{\"error\":{{\"message\":\"invalid key {echoed}\"}}}}"),
        )
    })
    .await;
    for provider in [anthropic(&server.http_url()), custom(&server.http_url())] {
        let shown = match provider.stream(request("hello"), options(false)).await {
            Err(error @ ProviderError::Auth { status: 401, .. }) => format!("{error} {error:?}"),
            Err(other) => panic!("wrong error {other:?}"),
            Ok(_) => panic!("a 401 must fail"),
        };
        assert!(!shown.contains(KEY), "{shown}");
        assert!(shown.contains("REDACTED"), "{shown}");
    }
    // The canary: the server did receive the key; nothing the client shows has it.
    for seen in server.requests() {
        assert!(seen.everything().contains(KEY));
    }
}

#[tokio::test]
async fn a_429_carries_its_retry_after_and_is_not_retried() {
    let server = Server::start(|_| {
        Reply::json(429, "{\"error\":{\"message\":\"slow down\"}}").with_header("Retry-After", "17")
    })
    .await;
    let error = custom(&server.http_url())
        .stream(request("hello"), options(false))
        .await
        .err()
        .expect("fails");
    assert_eq!(
        error,
        ProviderError::RateLimited {
            retry_after: Some(Duration::from_secs(17)),
            message: "slow down".into()
        }
    );
    assert_eq!(server.requests().len(), 1, "a sent prompt is never resent");
}

#[tokio::test]
async fn a_server_error_is_reported_once_and_never_resent() {
    for (status, kind) in [
        (500u16, "unavailable"),
        (400, "rejected"),
        (404, "rejected"),
    ] {
        let server = Server::start(move |_| Reply::json(status, "{\"message\":\"nope\"}")).await;
        let error = custom(&server.http_url())
            .stream(request("hello"), options(false))
            .await
            .err()
            .expect("fails");
        match (kind, &error) {
            ("unavailable", ProviderError::Unavailable { .. })
            | ("rejected", ProviderError::Rejected { .. }) => {}
            _ => panic!("{status}: {error:?}"),
        }
        assert_eq!(server.requests().len(), 1);
    }
}

#[tokio::test]
async fn cancel_stops_the_request_and_closes_the_connection() {
    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n";
    let server = Server::start(move |_| Reply::sse(body, usize::MAX).tail(Tail::Hang)).await;
    let provider = custom(&server.http_url());
    let mut stream = provider
        .stream(request("go"), options(false))
        .await
        .unwrap();
    assert_eq!(
        stream.next().await.unwrap().unwrap(),
        ProviderEvent::Text("first".into())
    );
    let handle = stream.cancel_handle();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        handle.cancel();
    });
    let outcome = stream.next().await.expect("an outcome");
    assert_eq!(outcome, Err(ProviderError::Cancelled));
    assert!(stream.next().await.is_none());
    canceller.await.unwrap();
    assert!(
        server.wait_for_hangups(1).await,
        "the connection must close"
    );
}

#[tokio::test]
async fn dropping_the_stream_closes_the_connection() {
    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n";
    let server = Server::start(move |_| Reply::sse(body, usize::MAX).tail(Tail::Hang)).await;
    let provider = custom(&server.http_url());
    let mut stream = provider
        .stream(request("go"), options(false))
        .await
        .unwrap();
    stream.next().await.unwrap().unwrap();
    drop(stream);
    assert!(server.wait_for_hangups(1).await);
}

#[tokio::test]
async fn the_three_waits_have_timeouts() {
    let timeouts = Timeouts {
        connect: Duration::from_secs(2),
        first_byte: Duration::from_millis(150),
        idle: Duration::from_millis(150),
    };
    let build = |url: &str| {
        let config = ProviderConfig::self_hosted(SelfHostedKind::Custom, url, None)
            .unwrap()
            .with_timeouts(timeouts);
        HttpProvider::new(&config).unwrap()
    };
    let slow = Server::start(|_| Reply::sse("", usize::MAX).delayed(Duration::from_secs(3))).await;
    let error = build(&slow.http_url())
        .stream(request("x"), options(false))
        .await
        .err()
        .expect("times out");
    assert!(
        matches!(
            error,
            ProviderError::Timeout {
                phase: nsn_ai::TimeoutPhase::FirstByte
            }
        ),
        "{error:?}"
    );

    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n";
    let stalls = Server::start(move |_| Reply::sse(body, usize::MAX).tail(Tail::Hang)).await;
    let (events, error) = drain(&build(&stalls.http_url()), false).await;
    assert_eq!(text_of(&events), "a");
    assert!(
        matches!(
            error,
            Some(ProviderError::Timeout {
                phase: nsn_ai::TimeoutPhase::Idle
            })
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_redirect_to_another_host_is_refused() {
    let server = Server::start(|received| {
        let port = received
            .header("host")
            .and_then(|h| h.rsplit(':').next())
            .unwrap_or("1")
            .to_owned();
        Reply::json(307, "").with_header("Location", &format!("http://localhost:{port}/elsewhere"))
    })
    .await;
    let error = custom(&server.http_url())
        .stream(request("secret prompt"), options(false))
        .await
        .err()
        .expect("refused");
    assert!(
        matches!(error, ProviderError::Rejected { status: 307, .. }),
        "{error:?}"
    );
    assert_eq!(
        server.requests().len(),
        1,
        "the prompt went to one host only"
    );
}

#[tokio::test]
async fn models_list_each_format_retry_once_and_cache() {
    let server = Server::start(|received| match received.path.as_str() {
        "/v1/models?limit=1000" => Reply::json(
            200,
            "{\"data\":[{\"id\":\"claude-x\",\"display_name\":\"Claude X\"}]}",
        ),
        _ => Reply::json(404, "{}"),
    })
    .await;
    let provider = anthropic(&server.http_url());
    let models = provider.models().await.unwrap();
    assert_eq!(models[0].id, "claude-x");
    assert_eq!(models[0].display_name.as_deref(), Some("Claude X"));
    assert_eq!(server.requests()[0].header("x-api-key"), Some(KEY));
    provider.models().await.unwrap();
    assert_eq!(server.requests().len(), 1, "the second call is the cache");

    let server = Server::start(|_| Reply::json(200, "{\"data\":[{\"id\":\"gpt-a\"}]}")).await;
    assert_eq!(
        custom(&server.http_url()).models().await.unwrap()[0].id,
        "gpt-a"
    );
    assert_eq!(server.requests()[0].path, "/models");

    let server = Server::start(|_| Reply::json(200, "{\"models\":[{\"name\":\"llama3\"}]}")).await;
    assert_eq!(
        ollama(&server.http_url()).models().await.unwrap()[0].id,
        "llama3"
    );
    assert_eq!(server.requests()[0].path, "/api/tags");

    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = std::sync::Arc::clone(&count);
    let flaky = Server::start(move |_| {
        if seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            Reply::json(503, "{}")
        } else {
            Reply::json(200, "{\"data\":[{\"id\":\"ok\"}]}")
        }
    })
    .await;
    assert_eq!(
        custom(&flaky.http_url()).models().await.unwrap()[0].id,
        "ok"
    );
    assert_eq!(flaky.requests().len(), 2, "one retry");

    let down = Server::start(|_| Reply::json(503, "{}")).await;
    assert!(custom(&down.http_url()).models().await.is_err());
    assert_eq!(down.requests().len(), 2, "only one retry");
}

fn tls_provider(identity: &Identity, server: &Server, verify: bool, with_ca: bool) -> HttpProvider {
    let mut config = ProviderConfig::self_hosted(
        SelfHostedKind::Custom,
        &server.https_url(),
        Some(Secret::new(KEY.to_owned())),
    )
    .unwrap()
    .verify_tls(verify)
    .unwrap()
    .with_timeouts(fast());
    if with_ca {
        config = config.with_ca_pem(identity.ca_pem.as_bytes()).unwrap();
    }
    HttpProvider::new(&config).unwrap()
}

#[tokio::test]
async fn tls_is_verified_by_default_and_accepts_a_custom_ca_or_verify_off() {
    let identity = Identity::new();
    let server = Server::start_tls(&identity, |_| Reply::sse(OPENAI_SSE, usize::MAX)).await;

    let error = tls_provider(&identity, &server, true, false)
        .stream(request("hello"), options(false))
        .await
        .err()
        .expect("an unknown CA is refused");
    assert!(
        matches!(
            error,
            ProviderError::Network {
                untrusted_certificate: true,
                ..
            }
        ),
        "{error:?}"
    );
    assert!(
        server.requests().is_empty(),
        "no prompt was sent over an untrusted connection"
    );

    let (events, error) = drain(&tls_provider(&identity, &server, true, true), false).await;
    assert_eq!(error, None);
    assert_eq!(events.last(), Some(&ProviderEvent::Done));

    let (events, error) = drain(&tls_provider(&identity, &server, false, false), false).await;
    assert_eq!(error, None);
    assert_eq!(events.last(), Some(&ProviderEvent::Done));
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn a_wrong_ca_is_still_refused() {
    let server_identity = Identity::new();
    let other = Identity::new();
    let server = Server::start_tls(&server_identity, |_| Reply::sse(OPENAI_SSE, usize::MAX)).await;
    let error = tls_provider(&other, &server, true, true)
        .stream(request("hello"), options(false))
        .await
        .err()
        .expect("refused");
    assert!(
        matches!(
            error,
            ProviderError::Network {
                untrusted_certificate: true,
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn the_hosted_kinds_cannot_carry_verify_false() {
    for kind in [
        HostedKind::Anthropic,
        HostedKind::OpenAi,
        HostedKind::OpenRouter,
    ] {
        let config = ProviderConfig::hosted(kind, Secret::new("k".into()));
        assert!(config.verifies_tls());
        assert_eq!(
            config.verify_tls(false).unwrap_err(),
            ConfigError::VerificationLocked
        );
    }
    let config = ProviderConfig::self_hosted(SelfHostedKind::Ollama, "https://h", None).unwrap();
    assert_eq!(config.kind(), ProviderKind::Ollama);
    assert!(!config.verify_tls(false).unwrap().verifies_tls());
}

#[test]
fn a_public_plain_http_address_is_refused() {
    let error = ProviderConfig::self_hosted(SelfHostedKind::Custom, "http://llm.example.com", None)
        .unwrap_err();
    assert_eq!(error, ConfigError::PlainHttpToPublicHost);
}
