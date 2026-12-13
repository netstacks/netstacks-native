//! What a provider is: its kind, base URL, key, headers, TLS policy and
//! timeouts, and the transport rules that decide whether it may be built.

use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use nsn_core::Secret;
use reqwest::Certificate;
use reqwest::Url;
use reqwest::header::{HeaderName, HeaderValue};
use thiserror::Error;

/// The kinds of provider (owner decision, 2026-12-13: three wire formats).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProviderKind {
    /// Anthropic's own API.
    Anthropic,
    /// `OpenAI`'s own API.
    OpenAi,
    /// `OpenRouter`.
    OpenRouter,
    /// A `LiteLLM` proxy the user runs.
    LiteLlm,
    /// Any other OpenAI-compatible server.
    Custom,
    /// An Ollama server.
    Ollama,
}

/// A kind that runs on the vendor's servers. Its certificate is always verified.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostedKind {
    /// Anthropic.
    Anthropic,
    /// `OpenAI`.
    OpenAi,
    /// `OpenRouter`.
    OpenRouter,
}

/// A kind the user runs or points at: the only kinds whose certificate check
/// may be switched off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelfHostedKind {
    /// `LiteLLM`.
    LiteLlm,
    /// Any other OpenAI-compatible server.
    Custom,
    /// Ollama.
    Ollama,
}

/// How the connection is protected, for the "not encrypted" marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encryption {
    /// `https://`.
    Tls,
    /// `http://` to this computer. Nothing leaves it.
    PlainLoopback,
    /// `http://` to a private-range host. The UI shows a "not encrypted" marker.
    PlainPrivate,
}

/// Why a provider could not be configured.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum ConfigError {
    /// The base URL does not parse.
    #[error("the address is not a valid URL")]
    InvalidUrl,
    /// A scheme other than http and https.
    #[error("the address must start with https:// or http://")]
    UnsupportedScheme,
    /// The URL carries a user name, password, query or fragment.
    #[error(
        "the address must not contain a user name, password, query or fragment; the key is set separately"
    )]
    UnsafeUrl,
    /// `http://` to a host that is not loopback or in a private range.
    #[error("plain http:// is allowed only for this computer or a private network; use https://")]
    PlainHttpToPublicHost,
    /// The CA file holds no certificate this client can read.
    #[error("the certificate authority file holds no readable PEM certificate")]
    BadCertificate,
    /// A header name or value is not valid.
    #[error("a custom header has an invalid name or value")]
    BadHeader,
    /// Custom headers belong to the custom provider only.
    #[error("custom headers are available on the custom provider only")]
    HeadersNotSupported,
    /// The API key cannot be sent as an HTTP header (it holds a control character).
    #[error("the API key cannot be sent as an HTTP header")]
    BadKey,
    /// The HTTP client could not be built.
    #[error("the HTTP client could not be built")]
    ClientUnavailable,
    /// Turning verification off is offered for self-hosted kinds only.
    #[error(
        "certificate verification can be turned off only for custom, `LiteLLM` and Ollama providers"
    )]
    VerificationLocked,
}

/// The three waits of a stream (`docs/12` T2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timeouts {
    /// Opening the connection.
    pub connect: Duration,
    /// From sending the request to the response starting.
    pub first_byte: Duration,
    /// Between two pieces of a running reply.
    pub idle: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            first_byte: Duration::from_secs(60),
            idle: Duration::from_secs(60),
        }
    }
}

/// One configured provider. Built only through the constructors, which apply
/// the transport rules; the key and header values are secrets and never
/// printed.
pub struct ProviderConfig {
    kind: ProviderKind,
    base: Url,
    encryption: Encryption,
    api_key: Option<Secret<String>>,
    headers: Vec<(HeaderName, Secret<String>)>,
    verify_tls: bool,
    ca: Vec<Certificate>,
    timeouts: Timeouts,
}

impl fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("kind", &self.kind)
            .field("host", &self.base.host_str())
            .field("verify_tls", &self.verify_tls)
            .field("has_key", &self.api_key.is_some())
            .field("headers", &self.headers.len())
            .finish_non_exhaustive()
    }
}

impl ProviderConfig {
    /// A provider on the vendor's servers, with its key.
    ///
    /// # Panics
    ///
    /// Never: the base addresses are constants.
    #[must_use]
    pub fn hosted(kind: HostedKind, api_key: Secret<String>) -> Self {
        let (kind, base) = match kind {
            HostedKind::Anthropic => (ProviderKind::Anthropic, "https://api.anthropic.com"),
            HostedKind::OpenAi => (ProviderKind::OpenAi, "https://api.openai.com/v1"),
            HostedKind::OpenRouter => (ProviderKind::OpenRouter, "https://openrouter.ai/api/v1"),
        };
        Self::new(
            kind,
            Url::parse(base).expect("constant URL"),
            Encryption::Tls,
            Some(api_key),
        )
    }

    /// A provider at an address the user typed, with an optional key.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when the address breaks the transport rules.
    pub fn self_hosted(
        kind: SelfHostedKind,
        base_url: &str,
        api_key: Option<Secret<String>>,
    ) -> Result<Self, ConfigError> {
        let kind = match kind {
            SelfHostedKind::LiteLlm => ProviderKind::LiteLlm,
            SelfHostedKind::Custom => ProviderKind::Custom,
            SelfHostedKind::Ollama => ProviderKind::Ollama,
        };
        let (base, encryption) = check_base_url(base_url)?;
        Ok(Self::new(kind, base, encryption, api_key))
    }

    fn new(
        kind: ProviderKind,
        base: Url,
        encryption: Encryption,
        key: Option<Secret<String>>,
    ) -> Self {
        Self {
            kind,
            base,
            encryption,
            api_key: key,
            headers: Vec::new(),
            verify_tls: true,
            ca: Vec::new(),
            timeouts: Timeouts::default(),
        }
    }

    /// Use another address, for a proxy in front of a hosted kind.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when the address breaks the transport rules.
    pub fn with_base_url(mut self, base_url: &str) -> Result<Self, ConfigError> {
        (self.base, self.encryption) = check_base_url(base_url)?;
        Ok(self)
    }

    /// Trust another certificate authority (PEM, one or more certificates) in
    /// addition to the operating system's.
    ///
    /// # Errors
    ///
    /// [`ConfigError::BadCertificate`] when no certificate can be read.
    pub fn with_ca_pem(mut self, pem: &[u8]) -> Result<Self, ConfigError> {
        let certs = Certificate::from_pem_bundle(pem).map_err(|_| ConfigError::BadCertificate)?;
        if certs.is_empty() {
            return Err(ConfigError::BadCertificate);
        }
        self.ca = certs;
        Ok(self)
    }

    /// Turn certificate verification on or off. Only the custom, `LiteLLM` and
    /// Ollama kinds accept `false`.
    ///
    /// # Errors
    ///
    /// [`ConfigError::VerificationLocked`] for a hosted kind.
    pub fn verify_tls(mut self, verify: bool) -> Result<Self, ConfigError> {
        if !verify
            && matches!(
                self.kind,
                ProviderKind::Anthropic | ProviderKind::OpenAi | ProviderKind::OpenRouter
            )
        {
            return Err(ConfigError::VerificationLocked);
        }
        self.verify_tls = verify;
        Ok(self)
    }

    /// Send one more header with every request (custom provider only). The
    /// value is a secret: it is marked sensitive and never printed.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] for another kind or an invalid name or value.
    pub fn with_header(mut self, name: &str, value: Secret<String>) -> Result<Self, ConfigError> {
        if self.kind != ProviderKind::Custom {
            return Err(ConfigError::HeadersNotSupported);
        }
        let header =
            HeaderName::from_bytes(name.trim().as_bytes()).map_err(|_| ConfigError::BadHeader)?;
        let reserved = [
            "host",
            "content-length",
            "content-type",
            "accept",
            "transfer-encoding",
        ];
        if reserved.contains(&header.as_str())
            || HeaderValue::from_str(value.expose_secret()).is_err()
        {
            return Err(ConfigError::BadHeader);
        }
        self.headers.push((header, value));
        Ok(self)
    }

    /// Change the timeouts from the defaults.
    #[must_use]
    pub const fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    /// The kind.
    #[must_use]
    pub const fn kind(&self) -> ProviderKind {
        self.kind
    }

    /// How the connection is protected.
    #[must_use]
    pub const fn encryption(&self) -> Encryption {
        self.encryption
    }

    /// Whether the server's certificate is checked.
    #[must_use]
    pub const fn verifies_tls(&self) -> bool {
        self.verify_tls
    }

    pub(crate) const fn base(&self) -> &Url {
        &self.base
    }

    pub(crate) const fn api_key(&self) -> Option<&Secret<String>> {
        self.api_key.as_ref()
    }

    pub(crate) fn extra_headers(&self) -> &[(HeaderName, Secret<String>)] {
        &self.headers
    }

    pub(crate) fn ca(&self) -> &[Certificate] {
        &self.ca
    }

    pub(crate) const fn timeouts(&self) -> Timeouts {
        self.timeouts
    }
}

/// The transport rules for a base URL.
fn check_base_url(text: &str) -> Result<(Url, Encryption), ConfigError> {
    let url = Url::parse(text.trim()).map_err(|_| ConfigError::InvalidUrl)?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ConfigError::UnsafeUrl);
    }
    let class = classify(url.host_str().ok_or(ConfigError::InvalidUrl)?);
    let encryption = match url.scheme() {
        "https" => Encryption::Tls,
        "http" => match class {
            HostClass::Loopback => Encryption::PlainLoopback,
            HostClass::Private => Encryption::PlainPrivate,
            HostClass::Public => return Err(ConfigError::PlainHttpToPublicHost),
        },
        _ => return Err(ConfigError::UnsupportedScheme),
    };
    Ok((url, encryption))
}

enum HostClass {
    Loopback,
    Private,
    Public,
}

/// Names cannot be resolved here, so a name counts as private only when its
/// shape says so: a single label, or a local-network suffix.
fn classify(host: &str) -> HostClass {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return classify_ip(ip);
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if name == "localhost" || name.ends_with(".localhost") {
        HostClass::Loopback
    } else if !name.contains('.')
        || [".local", ".lan", ".home.arpa", ".internal"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
    {
        HostClass::Private
    } else {
        HostClass::Public
    }
}

fn classify_ip(ip: IpAddr) -> HostClass {
    if ip.is_loopback() {
        return HostClass::Loopback;
    }
    let private = match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
        }
    };
    if private {
        HostClass::Private
    } else {
        HostClass::Public
    }
}

/// Whether a base URL points at this computer.
pub(crate) fn is_loopback(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|host| matches!(classify(host), HostClass::Loopback))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(url: &str) -> Result<ProviderConfig, ConfigError> {
        ProviderConfig::self_hosted(SelfHostedKind::Custom, url, None)
    }

    #[test]
    fn http_is_for_this_computer_and_private_networks_only() {
        for (url, expected) in [
            ("http://localhost:11434", Encryption::PlainLoopback),
            ("http://127.0.0.1:8080/v1", Encryption::PlainLoopback),
            ("http://[::1]:11434", Encryption::PlainLoopback),
            ("http://192.168.1.20:11434", Encryption::PlainPrivate),
            ("http://10.0.0.5", Encryption::PlainPrivate),
            ("http://172.16.4.4", Encryption::PlainPrivate),
            ("http://[fd00::1]", Encryption::PlainPrivate),
            ("http://gpu-box:11434", Encryption::PlainPrivate),
            ("http://ollama.lan", Encryption::PlainPrivate),
            ("https://llm.example.com/v1", Encryption::Tls),
            ("https://8.8.8.8", Encryption::Tls),
        ] {
            assert_eq!(custom(url).unwrap().encryption(), expected, "{url}");
        }
        for url in [
            "http://llm.example.com",
            "http://8.8.8.8",
            "http://172.32.0.1",
            "http://[2001:db8::1]",
        ] {
            assert_eq!(
                custom(url).unwrap_err(),
                ConfigError::PlainHttpToPublicHost,
                "{url}"
            );
        }
        assert_eq!(
            custom("ftp://localhost").unwrap_err(),
            ConfigError::UnsupportedScheme
        );
        assert_eq!(custom("not a url").unwrap_err(), ConfigError::InvalidUrl);
    }

    #[test]
    fn a_key_can_never_ride_in_the_url() {
        for url in [
            "https://user:pw@host/v1",
            "https://host/v1?key=abc",
            "https://host/v1#frag",
        ] {
            assert_eq!(custom(url).unwrap_err(), ConfigError::UnsafeUrl, "{url}");
        }
    }

    #[test]
    fn hosted_kinds_cannot_turn_certificate_checks_off() {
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
        for kind in [
            SelfHostedKind::LiteLlm,
            SelfHostedKind::Custom,
            SelfHostedKind::Ollama,
        ] {
            let config = ProviderConfig::self_hosted(kind, "https://h", None).unwrap();
            assert!(!config.verify_tls(false).unwrap().verifies_tls());
        }
    }

    #[test]
    fn headers_are_for_the_custom_kind_and_the_debug_output_is_clean() {
        let marker = "hdr-secret-3d2c1b";
        let config = custom("https://h").unwrap();
        let config = config
            .with_header("X-Gateway-Token", Secret::new(marker.into()))
            .unwrap();
        assert!(!format!("{config:?}").contains(marker));
        let ollama =
            ProviderConfig::self_hosted(SelfHostedKind::Ollama, "http://localhost:11434", None)
                .unwrap();
        assert_eq!(
            ollama
                .with_header("x", Secret::new("v".into()))
                .unwrap_err(),
            ConfigError::HeadersNotSupported
        );
        assert_eq!(
            custom("https://h")
                .unwrap()
                .with_header("Host", Secret::new("v".into()))
                .unwrap_err(),
            ConfigError::BadHeader
        );
    }

    #[test]
    fn a_ca_file_without_a_certificate_is_refused() {
        assert_eq!(
            custom("https://h")
                .unwrap()
                .with_ca_pem(b"hello")
                .unwrap_err(),
            ConfigError::BadCertificate
        );
    }
}
