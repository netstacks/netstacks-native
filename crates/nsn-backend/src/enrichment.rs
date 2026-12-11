//! Hover enrichment: what the backend can say about a token on the screen.
//!
//! The terminal finds identifiers in its text ([`nsn_term::Token`]); the UI
//! asks the backend about one with [`Enrichment::lookup`] and gets one answer
//! per source as each finishes. A backend that serves no enrichment returns
//! `None` from `Backend::enrichment`, and the feature is hidden.

use async_trait::async_trait;
use nsn_term::TokenKind;
use tokio::sync::mpsc;

/// One place an answer comes from. Each has its own switch in the settings.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum EnrichSource {
    /// The vendor of a MAC's OUI, from the bundled IEEE registry.
    OuiVendor,
    /// What kind of MAC it is: broadcast, multicast, locally administered.
    MacType,
    /// Reverse DNS for an address, forward DNS for a hostname.
    Dns,
    /// The origin AS of an address, or the name of an AS, from Team Cymru's
    /// DNS service. It sends the looked-up value to a third party.
    Asn,
    /// The facts of a prefix, worked out locally.
    Subnet,
    /// The device an address or hostname belongs to, from the crawler.
    CrawlerDevice,
    /// The switchport a MAC was last seen on, from the crawler.
    CrawlerMac,
    /// The ports of the session's device and their neighbours, from the
    /// crawler. Needs to know which device the session is on.
    CrawlerPort,
    /// The `CDP` or `LLDP` neighbour of an interface, from the crawler.
    CrawlerNeighbor,
    /// The IP address assignment of an address, from `NetBox`.
    NetboxIp,
    /// The interface record of an interface name, from `NetBox`.
    NetboxInterface,
}

impl EnrichSource {
    /// Every source, in the order a card shows them.
    pub const ALL: [Self; 11] = [
        Self::OuiVendor,
        Self::MacType,
        Self::CrawlerMac,
        Self::Dns,
        Self::Asn,
        Self::CrawlerDevice,
        Self::NetboxIp,
        Self::Subnet,
        Self::CrawlerPort,
        Self::CrawlerNeighbor,
        Self::NetboxInterface,
    ];

    /// A stable name, used in setting keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::OuiVendor => "oui",
            Self::MacType => "mac_type",
            Self::Dns => "dns",
            Self::Asn => "asn",
            Self::Subnet => "subnet",
            Self::CrawlerDevice => "crawler_device",
            Self::CrawlerMac => "crawler_mac",
            Self::CrawlerPort => "crawler_port",
            Self::CrawlerNeighbor => "crawler_neighbor",
            Self::NetboxIp => "netbox_ip",
            Self::NetboxInterface => "netbox_interface",
        }
    }

    /// The section's heading on a card and the source's name in the settings.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::OuiVendor => "Vendor (OUI)",
            Self::MacType => "Address type",
            Self::Dns => "DNS",
            Self::Asn => "AS (Team Cymru)",
            Self::Subnet => "Subnet",
            Self::CrawlerDevice => "Crawler (device)",
            Self::CrawlerMac => "Crawler (MAC)",
            Self::CrawlerPort => "Crawler Port",
            Self::CrawlerNeighbor => "CDP/LLDP Neighbor",
            Self::NetboxIp => "NetBox IPAM",
            Self::NetboxInterface => "NetBox Interface",
        }
    }

    /// Whether the source asks an integration over HTTP rather than answering
    /// locally. An integration stays quiet until its base URL is configured.
    #[must_use]
    pub const fn is_integration(self) -> bool {
        matches!(
            self,
            Self::CrawlerDevice
                | Self::CrawlerMac
                | Self::CrawlerPort
                | Self::CrawlerNeighbor
                | Self::NetboxIp
                | Self::NetboxInterface
        )
    }

    /// Whether the source has anything to say about a token of `kind`.
    #[must_use]
    pub const fn applies_to(self, kind: TokenKind) -> bool {
        match self {
            Self::OuiVendor | Self::MacType | Self::CrawlerMac => {
                matches!(kind, TokenKind::Mac)
            }
            Self::Dns => matches!(
                kind,
                TokenKind::Ipv4 | TokenKind::Ipv6 | TokenKind::Hostname
            ),
            Self::Asn => matches!(kind, TokenKind::Ipv4 | TokenKind::Ipv6 | TokenKind::Asn),
            Self::Subnet => matches!(kind, TokenKind::Cidr),
            Self::CrawlerDevice => {
                matches!(
                    kind,
                    TokenKind::Ipv4 | TokenKind::Ipv6 | TokenKind::Hostname
                )
            }
            Self::NetboxIp => matches!(kind, TokenKind::Ipv4 | TokenKind::Ipv6),
            Self::CrawlerPort | Self::CrawlerNeighbor | Self::NetboxInterface => {
                matches!(kind, TokenKind::Interface)
            }
        }
    }
}

/// The session whose terminal a token was found in, when there is one.
/// Port and neighbour questions need to know which device the pointer rests
/// on; a bare interface name does not say.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SessionInfo {
    /// The host the session connects to.
    pub host: String,
    /// The session's display name.
    pub name: String,
}

/// Where the API integrations live. A base URL that is empty means the
/// integration is unconfigured: its sources stay quiet, the way the old
/// app kept sources without an API resource unbound.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Integrations {
    /// The base URL of the NetStacks-Crawler (`Netdisco`-lineage) service.
    pub crawler_base_url: String,
    /// The base URL of the `NetBox` instance.
    pub netbox_base_url: String,
    /// The `NetBox` API token, sent as `Authorization: Token <token>`.
    pub netbox_api_token: String,
}

impl Integrations {
    /// Whether the crawler has a base URL.
    #[must_use]
    pub fn crawler_configured(&self) -> bool {
        !self.crawler_base_url.trim().is_empty()
    }

    /// Whether `NetBox` has a base URL.
    #[must_use]
    pub fn netbox_configured(&self) -> bool {
        !self.netbox_base_url.trim().is_empty()
    }
}

/// What to look up and where.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnrichRequest {
    /// What the token is.
    pub kind: TokenKind,
    /// The token's normalised value ([`nsn_term::Token::value`]).
    pub value: String,
    /// The sources to ask, in the order the card shows them.
    pub sources: Vec<EnrichSource>,
    /// Where the API integrations live; unconfigured ones stay quiet.
    pub integrations: Integrations,
    /// The session the token was found in, when it is known.
    pub session: Option<SessionInfo>,
}

impl EnrichRequest {
    /// A request for `sources` about one token, with no integration or
    /// session context: the local sources only.
    #[must_use]
    pub fn local(kind: TokenKind, value: impl Into<String>, sources: Vec<EnrichSource>) -> Self {
        Self {
            kind,
            value: value.into(),
            sources,
            integrations: Integrations::default(),
            session: None,
        }
    }
}

/// How a fact's value is drawn on the card.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FactTone {
    /// Good: active, up, enabled.
    Success,
    /// Caution: warning, degraded.
    Warning,
    /// Bad: down, disabled, failed.
    Danger,
    /// Neutral information worth colouring anyway.
    Info,
}

/// One labelled fact of an answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fact {
    /// What the value is.
    pub label: String,
    /// The value.
    pub value: String,
    /// `None` draws the value as plain text; `Some` draws a tinted status
    /// pill, for values like `NetBox`'s Active or Deprecated.
    pub tone: Option<FactTone>,
}

impl Fact {
    /// A fact from text.
    #[must_use]
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            tone: None,
        }
    }

    /// A fact whose value is drawn as a tinted status pill.
    #[must_use]
    pub fn toned(label: impl Into<String>, value: impl Into<String>, tone: FactTone) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            tone: Some(tone),
        }
    }
}

/// What one source found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Facts to show.
    Facts(Vec<Fact>),
    /// Facts from an integration, with the JSON body that answered them
    /// (pretty-printed, never the request, so never a token) for the card's
    /// raw view.
    Record {
        /// The picked facts.
        facts: Vec<Fact>,
        /// The service's answer as indented JSON.
        raw: String,
    },
    /// The source looked and found nothing worth a section ("No PTR record").
    NotFound(String),
    /// The source has nothing to say about this token, so its section is
    /// left out.
    Nothing,
    /// The lookup failed: no resolver, a timeout, a server error.
    Failed(String),
}

/// One source's answer to a lookup.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceAnswer {
    /// Who answered.
    pub source: EnrichSource,
    /// What it found.
    pub outcome: Outcome,
}

/// Hover enrichment of tokens in terminal text.
#[async_trait]
pub trait Enrichment: Send + Sync {
    /// Ask every source of `request` at once. Each answers on the returned
    /// channel as it finishes, in no fixed order; the channel closes when
    /// every source has answered. Dropping the receiver abandons the lookup.
    async fn lookup(&self, request: EnrichRequest) -> mpsc::UnboundedReceiver<SourceAnswer>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_source_has_a_name_of_its_own_and_something_to_say_about_some_token() {
        let mut ids: Vec<&str> = EnrichSource::ALL.iter().map(|source| source.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), EnrichSource::ALL.len());
        for source in EnrichSource::ALL {
            assert!(
                [
                    TokenKind::Ipv4,
                    TokenKind::Ipv6,
                    TokenKind::Mac,
                    TokenKind::Cidr,
                    TokenKind::Asn,
                    TokenKind::Hostname,
                    TokenKind::Interface,
                ]
                .into_iter()
                .any(|kind| source.applies_to(kind)),
                "{source:?}"
            );
        }
    }

    #[test]
    fn sources_apply_to_the_tokens_they_can_answer_for() {
        let applying = |kind| -> Vec<EnrichSource> {
            EnrichSource::ALL
                .into_iter()
                .filter(|source| source.applies_to(kind))
                .collect()
        };
        assert_eq!(
            applying(TokenKind::Mac),
            [
                EnrichSource::OuiVendor,
                EnrichSource::MacType,
                EnrichSource::CrawlerMac
            ]
        );
        assert_eq!(
            applying(TokenKind::Ipv4),
            [
                EnrichSource::Dns,
                EnrichSource::Asn,
                EnrichSource::CrawlerDevice,
                EnrichSource::NetboxIp
            ]
        );
        assert_eq!(applying(TokenKind::Ipv6), applying(TokenKind::Ipv4));
        assert_eq!(
            applying(TokenKind::Hostname),
            [EnrichSource::Dns, EnrichSource::CrawlerDevice]
        );
        assert_eq!(applying(TokenKind::Asn), [EnrichSource::Asn]);
        assert_eq!(applying(TokenKind::Cidr), [EnrichSource::Subnet]);
        assert_eq!(
            applying(TokenKind::Interface),
            [
                EnrichSource::CrawlerPort,
                EnrichSource::CrawlerNeighbor,
                EnrichSource::NetboxInterface
            ]
        );
        // Nothing is known about a VLAN: it is M3's.
        assert_eq!(applying(TokenKind::Vlan), []);
    }
}
