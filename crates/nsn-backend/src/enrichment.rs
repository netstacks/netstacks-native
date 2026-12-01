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
}

impl EnrichSource {
    /// Every source, in the order a card shows them.
    pub const ALL: [Self; 5] = [
        Self::OuiVendor,
        Self::MacType,
        Self::Dns,
        Self::Asn,
        Self::Subnet,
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
        }
    }

    /// Whether the source has anything to say about a token of `kind`.
    #[must_use]
    pub const fn applies_to(self, kind: TokenKind) -> bool {
        match self {
            Self::OuiVendor | Self::MacType => matches!(kind, TokenKind::Mac),
            Self::Dns => matches!(
                kind,
                TokenKind::Ipv4 | TokenKind::Ipv6 | TokenKind::Hostname
            ),
            Self::Asn => matches!(kind, TokenKind::Ipv4 | TokenKind::Ipv6 | TokenKind::Asn),
            Self::Subnet => matches!(kind, TokenKind::Cidr),
        }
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
}

/// One labelled fact of an answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fact {
    /// What the value is.
    pub label: String,
    /// The value.
    pub value: String,
}

impl Fact {
    /// A fact from text.
    #[must_use]
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
        }
    }
}

/// What one source found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Facts to show.
    Facts(Vec<Fact>),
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
            [EnrichSource::OuiVendor, EnrichSource::MacType]
        );
        assert_eq!(
            applying(TokenKind::Ipv4),
            [EnrichSource::Dns, EnrichSource::Asn]
        );
        assert_eq!(applying(TokenKind::Ipv6), applying(TokenKind::Ipv4));
        assert_eq!(applying(TokenKind::Hostname), [EnrichSource::Dns]);
        assert_eq!(applying(TokenKind::Asn), [EnrichSource::Asn]);
        assert_eq!(applying(TokenKind::Cidr), [EnrichSource::Subnet]);
        // Nothing is known about an interface or a VLAN: they are M3's.
        assert_eq!(applying(TokenKind::Interface), []);
        assert_eq!(applying(TokenKind::Vlan), []);
    }
}
