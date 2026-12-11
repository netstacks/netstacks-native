//! The Enrichment section: hover cards and detected identifiers
//! (`docs/11` M2-T4), and the typed view the terminal reads.

use std::time::Duration;

use gpui::SharedString;
use nsn_backend::EnrichSource;
use nsn_term::{Matcher, Matchers, TokenKind};

use super::{Choice, Kind, Scope, Section, Setting, Settings, Value, choice};

/// Show the card and underline detected identifiers.
pub const ENABLED: &str = "enrichment.enabled";
/// How long the pointer rests on an identifier before the card opens, in
/// milliseconds.
pub const DELAY: &str = "enrichment.delay";
/// The base URL of the Crawler (`Netdisco`-lineage) service, or empty for
/// unconfigured: its sources then stay out of every card.
pub const CRAWLER_URL: &str = "enrichment.crawler_url";
/// The base URL of the `NetBox` instance, or empty for unconfigured.
pub const NETBOX_URL: &str = "enrichment.netbox_url";
/// The `NetBox` API token, sent as `Authorization: Token`, stored as typed.
pub const NETBOX_API_TOKEN: &str = "enrichment.netbox_api_token";

/// The choices of the hover delay, in milliseconds.
pub const DELAYS: &[Choice] = &[
    choice("0", "Instant"),
    choice("250", "250 ms"),
    choice("500", "500 ms"),
    choice("1000", "1 second"),
    choice("2000", "2 seconds"),
];

/// The default delay, the old app's.
const DEFAULT_DELAY_MS: u64 = 500;

/// The key of the switch for `source`.
#[must_use]
pub fn source_key(source: EnrichSource) -> String {
    format!("enrichment.source.{}", source.id())
}

/// The key of the switch for `matcher`.
#[must_use]
pub fn matcher_key(matcher: Matcher) -> String {
    format!("enrichment.matcher.{}", matcher.id())
}

/// Whether `source` is on until the user turns it on. Team Cymru's service
/// is a third party that sees the address looked up.
const fn source_default(source: EnrichSource) -> bool {
    !matches!(source, EnrichSource::Asn)
}

const fn source_help(source: EnrichSource) -> &'static str {
    match source {
        EnrichSource::OuiVendor => {
            "The vendor of a MAC address, from the IEEE registry bundled with the application."
        }
        EnrichSource::MacType => {
            "Broadcast, multicast, locally administered and virtual addresses."
        }
        EnrichSource::Dns => {
            "Reverse lookup of addresses and forward lookup of hostnames, through this computer's DNS servers, which see what is looked up."
        }
        EnrichSource::Asn => {
            "The AS of an address, or the name of an AS, from Team Cymru's DNS service, which sees the address looked up. Off until you turn it on."
        }
        EnrichSource::Subnet => {
            "Network, mask, broadcast and usable hosts of a prefix, worked out here."
        }
        EnrichSource::CrawlerDevice => {
            "The device an address or hostname belongs to — name, vendor, model, OS and uptime — from the Crawler. Needs its address below."
        }
        EnrichSource::CrawlerMac => {
            "The switchport a MAC was last seen on, with its VLAN and time, from the Crawler. Needs its address below."
        }
        EnrichSource::CrawlerPort => {
            "The port the session's device shows for an interface and what connects to it, from the Crawler. Needs its address below and a session to place the device on."
        }
        EnrichSource::CrawlerNeighbor => {
            "The CDP or LLDP neighbour of an interface — remote address, port and platform, from the Crawler. Needs its address below and a session to place the device on."
        }
        EnrichSource::NetboxIp => {
            "The IP address assignment of an address — device, VRF and status — from NetBox. Needs its address and token below."
        }
        EnrichSource::NetboxInterface => {
            "The interface record of an interface name — type, MTU, enabled state and mode — from NetBox. Needs its address and token below."
        }
    }
}

fn declaration(
    key: String,
    default: bool,
    group: &'static str,
    label: &'static str,
    help: &'static str,
    keywords: &'static [&'static str],
) -> Setting {
    Setting {
        key: SharedString::from(key),
        kind: Kind::Bool,
        default: Value::Bool(default),
        section: Section::Enrichment,
        group,
        label: SharedString::new_static(label),
        help: SharedString::new_static(help),
        keywords,
        scope: Scope::Global,
    }
}

/// The section's declarations: the switch and the delay, one switch per
/// source and one per built-in matcher.
pub(super) fn declarations() -> Vec<Setting> {
    let mut settings = vec![
        declaration(
            ENABLED.to_owned(),
            true,
            "Hover",
            "Enable hover enrichment",
            "Rest the pointer on an address, MAC, hostname or prefix for a card of what is known about it, and underline them. Right-click one for its actions.",
            &["hover", "popup", "tooltip", "lookup", "detect", "highlight"],
        ),
        Setting {
            key: SharedString::new_static(DELAY),
            kind: Kind::Choice(DELAYS),
            default: Value::Text(DEFAULT_DELAY_MS.to_string()),
            section: Section::Enrichment,
            group: "Hover",
            label: SharedString::new_static("Hover delay"),
            help: SharedString::new_static("How long the pointer rests before the card opens."),
            keywords: &["wait", "time", "popup"],
            scope: Scope::Global,
        },
    ];
    settings.extend(EnrichSource::ALL.map(|source| {
        declaration(
            source_key(source),
            source_default(source),
            "Sources",
            source.label(),
            source_help(source),
            &["lookup", "dns", "oui", "vendor", "asn", "cymru", "subnet"],
        )
    }));
    settings.push(Setting {
        key: SharedString::new_static(CRAWLER_URL),
        kind: Kind::Url,
        default: Value::Text(String::new()),
        section: Section::Enrichment,
        group: "Integrations",
        label: SharedString::new_static("Crawler address"),
        help: SharedString::new_static(
            "The base URL of the NetStacks-Crawler (Netdisco-lineage) service, such as https://crawler.example. Empty leaves its sources out of every card.",
        ),
        keywords: &["netdisco", "integration", "api", "url", "address"],
        scope: Scope::Global,
    });
    settings.push(Setting {
        key: SharedString::new_static(NETBOX_URL),
        kind: Kind::Url,
        default: Value::Text(String::new()),
        section: Section::Enrichment,
        group: "Integrations",
        label: SharedString::new_static("NetBox address"),
        help: SharedString::new_static(
            "The base URL of the NetBox instance, such as https://netbox.example. Empty leaves its sources out of every card.",
        ),
        keywords: &["ipam", "dcim", "integration", "api", "url", "address"],
        scope: Scope::Global,
    });
    settings.push(Setting {
        key: SharedString::new_static(NETBOX_API_TOKEN),
        kind: Kind::Text,
        default: Value::Text(String::new()),
        section: Section::Enrichment,
        group: "Integrations",
        label: SharedString::new_static("NetBox API token"),
        help: SharedString::new_static(
            "A NetBox API token with read access, sent as an Authorization header on lookups and stored on this computer. Without it NetBox answers 401.",
        ),
        keywords: &["token", "secret", "api key", "authorization", "netbox"],
        scope: Scope::Global,
    });
    settings.extend(Matcher::ALL.map(|matcher| {
        declaration(
            matcher_key(matcher),
            true,
            "Detected identifiers",
            matcher.label(),
            matcher.description(),
            &["detect", "matcher", "pattern", "highlight"],
        )
    }));
    settings
}

/// What the terminal reads of the Enrichment section.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnrichSettings {
    /// Whether hovering and right-clicking identifiers does anything.
    pub enabled: bool,
    /// How long the pointer rests before the card opens.
    pub delay: Duration,
    /// The sources that are on.
    pub sources: Vec<EnrichSource>,
    /// The matchers that are on.
    pub matchers: Matchers,
    /// The Crawler's base URL; empty leaves it unconfigured.
    pub crawler_url: String,
    /// The `NetBox` instance's base URL; empty leaves it unconfigured.
    pub netbox_url: String,
    /// The `NetBox` API token, stored as typed.
    pub netbox_api_token: String,
}

impl Default for EnrichSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            delay: Duration::from_millis(DEFAULT_DELAY_MS),
            sources: EnrichSource::ALL
                .into_iter()
                .filter(|source| source_default(*source))
                .collect(),
            matchers: Matchers::all(),
            crawler_url: String::new(),
            netbox_url: String::new(),
            netbox_api_token: String::new(),
        }
    }
}

impl EnrichSettings {
    /// The Enrichment settings of `settings`.
    #[must_use]
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            enabled: settings.flag(ENABLED),
            delay: Duration::from_millis(settings.text(DELAY).parse().unwrap_or(DEFAULT_DELAY_MS)),
            sources: EnrichSource::ALL
                .into_iter()
                .filter(|source| settings.flag(&source_key(*source)))
                .collect(),
            matchers: Matcher::ALL
                .into_iter()
                .fold(Matchers::none(), |set, matcher| {
                    set.with(matcher, settings.flag(&matcher_key(matcher)))
                }),
            crawler_url: settings.text(CRAWLER_URL).clone(),
            netbox_url: settings.text(NETBOX_URL).clone(),
            netbox_api_token: settings.text(NETBOX_API_TOKEN).clone(),
        }
    }

    /// The backend view of where the integrations live.
    #[must_use]
    pub fn integrations(&self) -> nsn_backend::Integrations {
        nsn_backend::Integrations {
            crawler_base_url: self.crawler_url.clone(),
            netbox_base_url: self.netbox_url.clone(),
            netbox_api_token: self.netbox_api_token.clone(),
        }
    }

    /// Whether `source`'s integration has an address configured. An
    /// unconfigured integration is silent, exactly like a switched-off
    /// source, so its switches stay out of cards until then.
    #[must_use]
    pub fn integration_configured(&self, source: EnrichSource) -> bool {
        if matches!(
            source,
            EnrichSource::CrawlerDevice
                | EnrichSource::CrawlerMac
                | EnrichSource::CrawlerPort
                | EnrichSource::CrawlerNeighbor
        ) {
            !self.crawler_url.trim().is_empty()
        } else {
            !self.netbox_url.trim().is_empty()
        }
    }

    /// The sources that are on, configured, and have something to say about
    /// `kind`.
    #[must_use]
    pub fn sources_for(&self, kind: TokenKind) -> Vec<EnrichSource> {
        self.sources
            .iter()
            .copied()
            .filter(|source| source.applies_to(kind))
            .filter(|source| !source.is_integration() || self.integration_configured(*source))
            .collect()
    }

    /// Whether `source` is on.
    #[must_use]
    pub fn has_source(&self, source: EnrichSource) -> bool {
        self.sources.contains(&source)
    }
}
