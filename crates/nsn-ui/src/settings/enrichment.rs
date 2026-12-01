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
        }
    }

    /// The sources that are on and have something to say about `kind`.
    #[must_use]
    pub fn sources_for(&self, kind: TokenKind) -> Vec<EnrichSource> {
        self.sources
            .iter()
            .copied()
            .filter(|source| source.applies_to(kind))
            .collect()
    }

    /// Whether `source` is on.
    #[must_use]
    pub fn has_source(&self, source: EnrichSource) -> bool {
        self.sources.contains(&source)
    }
}
