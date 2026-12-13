//! The HTTP provider: one client for the three wire formats.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, RETRY_AFTER,
};
use reqwest::redirect::Policy;
use reqwest::{Response, StatusCode, Url};
use serde_json::Value;
use zeroize::Zeroizing;

use super::config::{ConfigError, ProviderConfig, ProviderKind, Timeouts, is_loopback};
use super::error::{Cleaner, ProviderError, TimeoutPhase};
use super::framing::{Framer, NdjsonParser, SseParser};
use super::models::{ModelCache, ModelInfo, parse_models};
use super::stream::EventStream;
use super::wire::{Wire, decoder, request_body};
use super::{Options, Provider, SanitizedRequest};

/// The most of an error body or model list read.
const MAX_BODY: usize = 1024 * 1024;
/// The most of an error body looked at.
const MAX_ERROR_BODY: usize = 16 * 1024;
/// Redirects followed, and only within one host.
const MAX_REDIRECTS: usize = 3;
/// The Anthropic API version this client speaks.
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// A provider reached over HTTP.
pub struct HttpProvider {
    kind: ProviderKind,
    wire: Wire,
    base: Url,
    client: reqwest::Client,
    headers: HeaderMap,
    timeouts: Timeouts,
    cleaner: Arc<Cleaner>,
    cache: Mutex<ModelCache>,
}

impl HttpProvider {
    /// Build the client for a configured provider.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when the key or a header cannot be sent, or the TLS
    /// client cannot be built.
    pub fn new(config: &ProviderConfig) -> Result<Self, ConfigError> {
        let kind = config.kind();
        let wire = Wire::of(kind);
        let mut cleaner = Cleaner::default();
        let mut headers = HeaderMap::new();
        if wire == Wire::Anthropic {
            headers.insert(
                HeaderName::from_static("anthropic-version"),
                HeaderValue::from_static(ANTHROPIC_VERSION),
            );
        }
        if let Some(key) = config.api_key() {
            let key = key.expose_secret();
            cleaner.add(key);
            let (name, text) = if wire == Wire::Anthropic {
                (
                    HeaderName::from_static("x-api-key"),
                    Zeroizing::new(key.clone()),
                )
            } else {
                (AUTHORIZATION, Zeroizing::new(format!("Bearer {key}")))
            };
            headers.insert(name, sensitive(&text).ok_or(ConfigError::BadKey)?);
        }
        for (name, value) in config.extra_headers() {
            cleaner.add(value.expose_secret());
            headers.insert(
                name.clone(),
                sensitive(value.expose_secret()).ok_or(ConfigError::BadHeader)?,
            );
        }
        let timeouts = config.timeouts();
        let mut builder = reqwest::Client::builder()
            .user_agent("netstacks-native")
            .connect_timeout(timeouts.connect)
            // A pooled connection is never reused, so no layer can resend a
            // request that was already written to a dead one.
            .pool_max_idle_per_host(0)
            .redirect(same_host_only())
            .danger_accept_invalid_certs(!config.verifies_tls());
        for certificate in config.ca() {
            builder = builder.add_root_certificate(certificate.clone());
        }
        if is_loopback(config.base()) {
            builder = builder.no_proxy();
        }
        Ok(Self {
            kind,
            wire,
            base: config.base().clone(),
            client: builder
                .build()
                .map_err(|_| ConfigError::ClientUnavailable)?,
            headers,
            timeouts,
            cleaner: Arc::new(cleaner),
            cache: Mutex::new(ModelCache::default()),
        })
    }

    /// The kind this provider was built for.
    #[must_use]
    pub const fn kind(&self) -> ProviderKind {
        self.kind
    }

    pub(crate) fn url(&self, path: &str) -> Result<Url, ProviderError> {
        let mut base = self.base.as_str().trim_end_matches('/');
        if self.wire == Wire::Anthropic {
            base = base.strip_suffix("/v1").unwrap_or(base);
        }
        Url::parse(&format!("{base}{path}"))
            .map_err(|_| ProviderError::malformed("the provider address could not be used"))
    }

    #[cfg(test)]
    pub(crate) const fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    async fn send(&self, builder: reqwest::RequestBuilder) -> Result<Response, ProviderError> {
        let sent = tokio::time::timeout(self.timeouts.first_byte, builder.send()).await;
        match sent {
            Err(_) => Err(ProviderError::Timeout {
                phase: TimeoutPhase::FirstByte,
            }),
            Ok(Err(error)) => Err(network_error(&error).cleaned(&self.cleaner)),
            Ok(Ok(response)) => Ok(response),
        }
    }

    async fn fail(&self, mut response: Response) -> ProviderError {
        let status = response.status();
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let body = read_limited(&mut response, self.timeouts.idle, MAX_ERROR_BODY).await;
        status_error(status, retry_after, &body).cleaned(&self.cleaner)
    }

    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let request = self
            .client
            .get(self.url(self.wire.models_path())?)
            .headers(self.headers.clone())
            .header(ACCEPT, "application/json");
        let mut response = self.send(request).await?;
        if !response.status().is_success() {
            return Err(self.fail(response).await);
        }
        let body = read_limited(&mut response, self.timeouts.idle, MAX_BODY).await;
        parse_models(self.wire, &body).map_err(|e| e.cleaned(&self.cleaner))
    }
}

#[async_trait]
impl Provider for HttpProvider {
    async fn stream(
        &self,
        request: SanitizedRequest,
        options: Options,
    ) -> Result<EventStream, ProviderError> {
        let body = serde_json::to_vec(&request_body(self.kind, &request, &options))
            .map_err(|_| ProviderError::malformed("the request could not be encoded"))?;
        let accept = if self.wire == Wire::Ollama {
            "application/x-ndjson"
        } else {
            "text/event-stream"
        };
        let builder = self
            .client
            .post(self.url(self.wire.chat_path())?)
            .headers(self.headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, accept)
            .body(body);
        // Sent once. A failure here is reported, never retried: a retry would
        // send the prompt again.
        let response = self.send(builder).await?;
        if !response.status().is_success() {
            return Err(self.fail(response).await);
        }
        let framer = if self.wire == Wire::Ollama {
            Framer::Ndjson(NdjsonParser::default())
        } else {
            Framer::Sse(SseParser::default())
        };
        Ok(EventStream::new(
            response,
            framer,
            decoder(self.wire),
            Arc::clone(&self.cleaner),
            self.timeouts.idle,
            request.char_count(),
        ))
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let cached = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(Instant::now());
        if let Some(models) = cached {
            return Ok(models);
        }
        // The one call that is repeated: it carries no prompt.
        let models = match self.fetch_models().await {
            Err(error) if error.is_transient() => self.fetch_models().await,
            other => other,
        }?;
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .put(Instant::now(), models.clone());
        Ok(models)
    }
}

fn sensitive(text: &str) -> Option<HeaderValue> {
    let mut value = HeaderValue::from_str(text).ok()?;
    value.set_sensitive(true);
    Some(value)
}

/// Follow a redirect only within the same host and never from https to http.
fn same_host_only() -> Policy {
    Policy::custom(|attempt| {
        let allowed = attempt.previous().len() < MAX_REDIRECTS
            && attempt.previous().last().is_some_and(|from| {
                from.host_str() == attempt.url().host_str()
                    && !(from.scheme() == "https" && attempt.url().scheme() != "https")
            });
        if allowed {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

async fn read_limited(response: &mut Response, idle: Duration, limit: usize) -> Vec<u8> {
    let mut body = Vec::new();
    while body.len() < limit {
        match tokio::time::timeout(idle, response.chunk()).await {
            Ok(Ok(Some(chunk))) => body.extend_from_slice(&chunk),
            _ => break,
        }
    }
    body.truncate(limit);
    body
}

/// The provider's own message from an error body, whatever its shape.
fn message_of(body: &[u8]) -> String {
    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        let found = value
            .pointer("/error/message")
            .or_else(|| value.get("error"))
            .or_else(|| value.get("message"))
            .or_else(|| value.get("detail"))
            .and_then(Value::as_str);
        if let Some(message) = found {
            return message.to_owned();
        }
    }
    String::from_utf8_lossy(body).trim().to_owned()
}

fn status_error(status: StatusCode, retry_after: Option<Duration>, body: &[u8]) -> ProviderError {
    let code = status.as_u16();
    let message = message_of(body);
    match code {
        401 | 403 => ProviderError::Auth {
            status: code,
            message,
        },
        429 => ProviderError::RateLimited {
            retry_after,
            message,
        },
        408 | 504 => ProviderError::Timeout {
            phase: TimeoutPhase::FirstByte,
        },
        300..=399 => ProviderError::Rejected {
            status: code,
            message: "the provider redirected the request; redirects to another host are refused"
                .to_owned(),
        },
        500..=599 => ProviderError::Unavailable {
            status: code,
            message,
        },
        _ => ProviderError::Rejected {
            status: code,
            message,
        },
    }
}

/// A failed transfer, described without the address or any header.
pub(crate) fn network_error(error: &reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        return ProviderError::Timeout {
            phase: if error.is_connect() {
                TimeoutPhase::Connect
            } else {
                TimeoutPhase::FirstByte
            },
        };
    }
    let mut chain = String::new();
    let mut source: Option<&dyn std::error::Error> = Some(error);
    while let Some(current) = source {
        chain.push_str(&current.to_string().to_ascii_lowercase());
        chain.push(' ');
        source = current.source();
    }
    let untrusted = [
        "certificate",
        "unknownissuer",
        "unknown issuer",
        "invalid peer",
    ]
    .iter()
    .any(|word| chain.contains(word));
    let detail = if untrusted {
        "the server's certificate was not trusted"
    } else if error.is_connect() {
        "could not connect to the server"
    } else if error.is_body() || error.is_decode() {
        "the connection dropped during the reply"
    } else {
        "the request failed"
    };
    ProviderError::Network {
        detail: detail.to_owned(),
        untrusted_certificate: untrusted,
    }
}

#[cfg(test)]
mod tests {
    use nsn_core::Secret;

    use super::*;
    use crate::provider::config::{HostedKind, SelfHostedKind};

    #[test]
    fn the_key_header_is_sensitive_and_the_url_never_holds_it() {
        let key = "sk-test-0123456789abcdef";
        for (kind, name) in [
            (HostedKind::Anthropic, "x-api-key"),
            (HostedKind::OpenAi, "authorization"),
        ] {
            let provider =
                HttpProvider::new(&ProviderConfig::hosted(kind, Secret::new(key.into()))).unwrap();
            let value = provider.headers().get(name).expect("key header");
            assert!(value.is_sensitive());
            assert!(!format!("{:?}", provider.headers()).contains(key));
            let url = provider.url(provider.wire.chat_path()).unwrap();
            assert!(!url.as_str().contains(key));
        }
    }

    #[test]
    fn custom_headers_are_sensitive_too() {
        let config = ProviderConfig::self_hosted(SelfHostedKind::Custom, "https://h/v1", None)
            .unwrap()
            .with_header("X-Gw", Secret::new("gw-secret-1".into()))
            .unwrap();
        let provider = HttpProvider::new(&config).unwrap();
        assert!(provider.headers().get("x-gw").unwrap().is_sensitive());
    }

    #[test]
    fn urls_join_each_format_to_its_path() {
        let anthropic = HttpProvider::new(&ProviderConfig::hosted(
            HostedKind::Anthropic,
            Secret::new("k".into()),
        ))
        .unwrap();
        assert_eq!(
            anthropic.url("/v1/messages").unwrap().as_str(),
            "https://api.anthropic.com/v1/messages"
        );
        let openai = HttpProvider::new(&ProviderConfig::hosted(
            HostedKind::OpenAi,
            Secret::new("k".into()),
        ))
        .unwrap();
        assert_eq!(
            openai.url("/chat/completions").unwrap().as_str(),
            "https://api.openai.com/v1/chat/completions"
        );
    }

    #[test]
    fn statuses_map_to_the_typed_errors() {
        let case = |code: u16, body: &str| {
            status_error(StatusCode::from_u16(code).unwrap(), None, body.as_bytes())
        };
        assert!(matches!(case(401, "{}"), ProviderError::Auth { .. }));
        assert!(matches!(case(403, "{}"), ProviderError::Auth { .. }));
        for code in [400, 404, 422, 413] {
            assert!(
                matches!(case(code, "{}"), ProviderError::Rejected { .. }),
                "{code}"
            );
        }
        assert!(matches!(case(429, "{}"), ProviderError::RateLimited { .. }));
        assert!(matches!(case(503, "{}"), ProviderError::Unavailable { .. }));
        assert!(matches!(case(529, "{}"), ProviderError::Unavailable { .. }));
        assert!(matches!(case(302, ""), ProviderError::Rejected { .. }));
        let ProviderError::Rejected { message, .. } =
            case(400, r#"{"error":{"message":"bad model"}}"#)
        else {
            panic!("rejected");
        };
        assert_eq!(message, "bad model");
        let ProviderError::Rejected { message, .. } = case(400, r#"{"detail":"litellm says"}"#)
        else {
            panic!("rejected");
        };
        assert_eq!(message, "litellm says");
    }
}
