//! Hover enrichment for the local backend: OUI vendors, MAC types, DNS, AS
//! numbers, subnet facts (`docs/11` M2-T4) and, when their base URLs are
//! configured, the Crawler and `NetBox` integrations ([`integrations`]).

mod cache;
mod cymru;
mod integrations;
mod mac_type;
mod oui;
mod resolver;
mod subnet;

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nsn_backend::{
    EnrichRequest, EnrichSource, Enrichment, Fact, Integrations, Outcome, SessionInfo, SourceAnswer,
};
use nsn_term::TokenKind;
use tokio::sync::mpsc;

use cache::Cache;
use integrations::Transport;
use oui::OuiTable;
use resolver::{ResolveError, Resolver, SystemResolver};

/// How long one source may take before it is reported as failed.
const SOURCE_TIMEOUT: Duration = Duration::from_secs(5);

/// The most records of one kind a card lists.
const MOST_RECORDS: usize = 5;

/// What the sources share: the DNS resolver, the OUI table, the HTTP
/// transport and the cache.
struct Shared {
    resolver: Arc<dyn Resolver>,
    transport: Arc<dyn Transport>,
    oui: &'static OuiTable,
    cache: Mutex<Cache>,
}

/// The local backend's enrichment.
pub struct LocalEnrichment {
    shared: Arc<Shared>,
}

impl LocalEnrichment {
    /// Enrichment through this computer's DNS configuration and the bundled
    /// OUI table.
    #[must_use]
    pub fn new() -> Self {
        Self::with_resolver(Arc::new(SystemResolver::default()))
    }

    fn with_resolver(resolver: Arc<dyn Resolver>) -> Self {
        Self::with_all(resolver, Arc::new(integrations::Http))
    }

    fn with_all(resolver: Arc<dyn Resolver>, transport: Arc<dyn Transport>) -> Self {
        Self {
            shared: Arc::new(Shared {
                resolver,
                transport,
                oui: OuiTable::bundled(),
                cache: Mutex::new(Cache::default()),
            }),
        }
    }
}

impl Default for LocalEnrichment {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Enrichment for LocalEnrichment {
    async fn lookup(&self, request: EnrichRequest) -> mpsc::UnboundedReceiver<SourceAnswer> {
        let (answers, receiver) = mpsc::unbounded_channel();
        for source in request
            .sources
            .iter()
            .copied()
            .filter(|source| source.applies_to(request.kind))
            .filter(|source| Shared::available(*source, &request))
        {
            let shared = Arc::clone(&self.shared);
            let integrations = request.integrations.clone();
            let session = request.session.clone();
            let (answers, kind, value) = (answers.clone(), request.kind, request.value.clone());
            tokio::spawn(async move {
                let outcome = shared
                    .answer(source, kind, &value, &integrations, session.as_ref())
                    .await;
                // The card may have closed; nobody is waiting then.
                let _ = answers.send(SourceAnswer { source, outcome });
            });
        }
        receiver
    }
}

impl Shared {
    /// Whether a source can answer this request at all: local sources
    /// always; integrations only when their base URL is configured, and the
    /// port questions only with a session to place the device on. An
    /// unavailable source is not asked — the old app's unconfigured sources
    /// were silent no-ops, not empty sections.
    fn available(source: EnrichSource, request: &EnrichRequest) -> bool {
        if !source.is_integration() {
            return true;
        }
        let crawler = matches!(
            source,
            EnrichSource::CrawlerDevice
                | EnrichSource::CrawlerMac
                | EnrichSource::CrawlerPort
                | EnrichSource::CrawlerNeighbor
        );
        if crawler && !request.integrations.crawler_configured() {
            return false;
        }
        if !crawler && !request.integrations.netbox_configured() {
            return false;
        }
        !matches!(
            source,
            EnrichSource::CrawlerPort | EnrichSource::CrawlerNeighbor
        ) || request.session.is_some()
    }

    /// The cached answer, or a new one from the source. Integration answers
    /// are keyed by the base URL they were asked of, so changing a URL never
    /// serves the previous service's answer.
    async fn answer(
        &self,
        source: EnrichSource,
        kind: TokenKind,
        value: &str,
        integrations: &Integrations,
        session: Option<&SessionInfo>,
    ) -> Outcome {
        let key = cache_key(source, integrations, value);
        if let Some(outcome) = self
            .cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(source, &key))
        {
            return outcome;
        }
        let outcome = tokio::time::timeout(
            SOURCE_TIMEOUT,
            self.ask(source, kind, value, integrations, session),
        )
        .await
        .unwrap_or_else(|_| Outcome::Failed("The lookup timed out".to_owned()));
        if let Ok(mut cache) = self.cache.lock() {
            cache.put(source, &key, &outcome);
        }
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    async fn ask(
        &self,
        source: EnrichSource,
        kind: TokenKind,
        value: &str,
        integrations: &Integrations,
        session: Option<&SessionInfo>,
    ) -> Outcome {
        match source {
            EnrichSource::OuiVendor => self.vendor(value),
            EnrichSource::MacType => mac_type::classify(value).map_or(Outcome::Nothing, |found| {
                Outcome::Facts(vec![
                    Fact::new("Type", found.kind),
                    Fact::new("Notes", found.notes),
                ])
            }),
            EnrichSource::Dns => self.dns(kind, value).await,
            EnrichSource::Asn => self.asn(kind, value).await,
            EnrichSource::Subnet => match subnet::facts(value) {
                Ok(facts) => Outcome::Facts(facts),
                Err(reason) => Outcome::Failed(reason),
            },
            // Every integration source lands here; unconfigured ones stay
            // quiet above this line's callers (the settings filter) and here.
            _ if source.is_integration() => {
                self.integration(source, integrations, session, value).await
            }
            _ => Outcome::Nothing,
        }
    }

    /// One integration source's answer: its plan over its integration's
    /// base URL. An unconfigured integration, or a port question with no
    /// session to place the device on, is nothing to say — not a failure.
    #[allow(clippy::too_many_arguments)]
    async fn integration(
        &self,
        source: EnrichSource,
        integrations: &Integrations,
        session: Option<&SessionInfo>,
        value: &str,
    ) -> Outcome {
        let (base, configured, auth) = match source {
            EnrichSource::CrawlerDevice
            | EnrichSource::CrawlerMac
            | EnrichSource::CrawlerPort
            | EnrichSource::CrawlerNeighbor => (
                integrations.crawler_base_url.as_str(),
                integrations.crawler_configured(),
                None,
            ),
            EnrichSource::NetboxIp | EnrichSource::NetboxInterface => (
                integrations.netbox_base_url.as_str(),
                integrations.netbox_configured(),
                Some(integrations.netbox_api_token.as_str()),
            ),
            _ => return Outcome::Nothing,
        };
        if !configured {
            return Outcome::Nothing;
        }
        if matches!(
            source,
            EnrichSource::CrawlerPort | EnrichSource::CrawlerNeighbor
        ) && session.is_none()
        {
            return Outcome::Nothing;
        }
        let Some((template, unwrap, fields)) = integrations::plan(source) else {
            return Outcome::Nothing;
        };
        integrations::answer(
            self.transport.as_ref(),
            base,
            template,
            unwrap,
            fields,
            auth,
            value,
            session,
        )
        .await
    }

    fn vendor(&self, mac: &str) -> Outcome {
        match self.oui.lookup(mac) {
            Some(vendor) => Outcome::Facts(vec![
                Fact::new("Vendor", vendor.organisation),
                Fact::new("Registry", format!("{} {}", vendor.registry, vendor.block)),
            ]),
            None => Outcome::NotFound("No vendor is registered for this prefix".to_owned()),
        }
    }

    async fn dns(&self, kind: TokenKind, value: &str) -> Outcome {
        if kind == TokenKind::Hostname {
            return match self.resolver.forward(value).await {
                Ok(addresses) if !addresses.is_empty() => Outcome::Facts(
                    addresses
                        .iter()
                        .take(MOST_RECORDS)
                        .map(|address| {
                            Fact::new(
                                if address.is_ipv4() { "A" } else { "AAAA" },
                                address.to_string(),
                            )
                        })
                        .collect(),
                ),
                Ok(_) | Err(ResolveError::NotFound) => {
                    Outcome::NotFound("The name does not resolve".to_owned())
                }
                Err(ResolveError::Failed(reason)) => Outcome::Failed(reason),
            };
        }
        let Ok(address) = value.parse::<IpAddr>() else {
            return Outcome::Failed("Not an address".to_owned());
        };
        match self.resolver.reverse(address).await {
            Ok(names) if !names.is_empty() => Outcome::Facts(
                names
                    .into_iter()
                    .take(MOST_RECORDS)
                    .map(|name| Fact::new("PTR", name))
                    .collect(),
            ),
            Ok(_) | Err(ResolveError::NotFound) => {
                Outcome::NotFound("No reverse record".to_owned())
            }
            Err(ResolveError::Failed(reason)) => Outcome::Failed(reason),
        }
    }

    async fn asn(&self, kind: TokenKind, value: &str) -> Outcome {
        if kind == TokenKind::Asn {
            return match value
                .strip_prefix("AS")
                .and_then(|number| number.parse().ok())
            {
                Some(number) => cymru::lookup_number(self.resolver.as_ref(), number).await,
                None => Outcome::Failed("Not an AS number".to_owned()),
            };
        }
        match value.parse::<IpAddr>() {
            Ok(address) => cymru::lookup_address(self.resolver.as_ref(), address).await,
            Err(_) => Outcome::Failed("Not an address".to_owned()),
        }
    }
}

/// What was asked of a source: local sources ask about a plain value; the
/// integrations answer per base URL, so their key carries it. The `\u{1}`
/// separator cannot appear in either part, so keys never collide.
fn cache_key(source: EnrichSource, integrations: &Integrations, value: &str) -> String {
    let base = match source {
        EnrichSource::CrawlerDevice
        | EnrichSource::CrawlerMac
        | EnrichSource::CrawlerPort
        | EnrichSource::CrawlerNeighbor => &integrations.crawler_base_url,
        EnrichSource::NetboxIp | EnrichSource::NetboxInterface => &integrations.netbox_base_url,
        _ => return value.to_owned(),
    };
    format!("{base}\u{1}{value}")
}

#[cfg(test)]
mod tests;
