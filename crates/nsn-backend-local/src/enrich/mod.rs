//! Hover enrichment for the local backend: OUI vendors, MAC types, DNS, AS
//! numbers and subnet facts (`docs/11` M2-T4).

mod cache;
mod cymru;
mod mac_type;
mod oui;
mod resolver;
mod subnet;

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nsn_backend::{EnrichRequest, EnrichSource, Enrichment, Fact, Outcome, SourceAnswer};
use nsn_term::TokenKind;
use tokio::sync::mpsc;

use cache::Cache;
use oui::OuiTable;
use resolver::{ResolveError, Resolver, SystemResolver};

/// How long one source may take before it is reported as failed.
const SOURCE_TIMEOUT: Duration = Duration::from_secs(5);

/// The most records of one kind a card lists.
const MOST_RECORDS: usize = 5;

/// What the sources share: the DNS resolver, the OUI table and the cache.
struct Shared {
    resolver: Arc<dyn Resolver>,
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
        Self {
            shared: Arc::new(Shared {
                resolver,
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
        {
            let shared = Arc::clone(&self.shared);
            let (answers, kind, value) = (answers.clone(), request.kind, request.value.clone());
            tokio::spawn(async move {
                let outcome = shared.answer(source, kind, &value).await;
                // The card may have closed; nobody is waiting then.
                let _ = answers.send(SourceAnswer { source, outcome });
            });
        }
        receiver
    }
}

impl Shared {
    /// The cached answer, or a new one from the source.
    async fn answer(&self, source: EnrichSource, kind: TokenKind, value: &str) -> Outcome {
        if let Some(outcome) = self
            .cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(source, value))
        {
            return outcome;
        }
        let outcome = tokio::time::timeout(SOURCE_TIMEOUT, self.ask(source, kind, value))
            .await
            .unwrap_or_else(|_| Outcome::Failed("The lookup timed out".to_owned()));
        if let Ok(mut cache) = self.cache.lock() {
            cache.put(source, value, &outcome);
        }
        outcome
    }

    async fn ask(&self, source: EnrichSource, kind: TokenKind, value: &str) -> Outcome {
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
        }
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

#[cfg(test)]
mod tests;
