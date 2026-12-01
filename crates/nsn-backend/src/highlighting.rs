//! Highlight rules: keyword rules that colour terminal output, their presets
//! and their import and export formats (`docs/11` M2-T3).
//!
//! Rules are applied by the terminal as an overlay on cell attributes
//! (`nsn_term::HighlightRule`); this module holds what is stored, how a stored
//! rule becomes a compiled one, and the pure conversions around it.
//!
//! The four built-in presets are copied as data from the old app's
//! `frontend/src/data/highlightPresets/{network,cisco,juniper,linux}.ts` (11,
//! 20, 19 and 22 rules). Only the notation of the six translucent backgrounds
//! changed, from `rgba(r, g, b, a)` to `#rrggbbaa`.

use std::sync::OnceLock;

use async_trait::async_trait;
use nsn_core::BackendError;
use nsn_term::{HighlightStyle, PatternMode, Rgb};
use serde::{Deserialize, Serialize};

/// Where a rule sits in the list, and what it is for.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HighlightCategory {
    /// Addresses, interfaces and protocols.
    Network,
    /// States such as up, down and established.
    Status,
    /// Errors, warnings and denials.
    Security,
    /// Everything else, and what the user adds.
    Custom,
}

impl HighlightCategory {
    /// Every category, in the order the list groups them.
    pub const ALL: [Self; 4] = [Self::Network, Self::Status, Self::Security, Self::Custom];

    /// The category's name, as stored and shown.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Network => "Network",
            Self::Status => "Status",
            Self::Security => "Security",
            Self::Custom => "Custom",
        }
    }

    /// The category named `label`, ignoring case; any other name is
    /// [`HighlightCategory::Custom`].
    #[must_use]
    pub fn from_label(label: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|category| category.label().eq_ignore_ascii_case(label.trim()))
            .unwrap_or(Self::Custom)
    }
}

/// The fields of a highlight rule the user edits.
#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct HighlightRuleDraft {
    /// Display name.
    pub name: String,
    /// What to match.
    pub pattern: String,
    /// The pattern is a regex, not literal text.
    pub is_regex: bool,
    /// Letters match only in the case written.
    pub case_sensitive: bool,
    /// A match must start and end at a word boundary.
    pub whole_word: bool,
    /// Text colour as `#rrggbb`, or none.
    pub foreground: Option<String>,
    /// Background colour as `#rrggbb` or `#rrggbbaa`, or none.
    pub background: Option<String>,
    /// Bold text.
    pub bold: bool,
    /// Italic text.
    pub italic: bool,
    /// Underlined text.
    pub underline: bool,
    /// The group the list shows it under.
    pub category: HighlightCategory,
    /// Where rules overlap, the lower number wins.
    pub priority: i64,
    /// Whether the rule is applied.
    pub enabled: bool,
    /// The saved session the rule is limited to, or none for every tab.
    pub session_id: Option<String>,
}

/// The priority a new rule has.
pub const DEFAULT_PRIORITY: i64 = 100;

impl HighlightRuleDraft {
    /// A global, enabled, case-insensitive literal rule with no colours.
    #[must_use]
    pub fn new(name: impl Into<String>, pattern: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            pattern: pattern.into(),
            is_regex: false,
            case_sensitive: false,
            whole_word: false,
            foreground: None,
            background: None,
            bold: false,
            italic: false,
            underline: false,
            category: HighlightCategory::Custom,
            priority: DEFAULT_PRIORITY,
            enabled: true,
            session_id: None,
        }
    }

    /// How the pattern is matched.
    #[must_use]
    pub const fn mode(&self) -> PatternMode {
        PatternMode {
            regex: self.is_regex,
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
        }
    }

    /// The attributes the rule applies. A colour that cannot be read is left out.
    #[must_use]
    pub fn style(&self) -> HighlightStyle {
        let foreground = self
            .foreground
            .as_deref()
            .and_then(parse_colour)
            .map(|(rgb, _)| rgb);
        let background = self.background.as_deref().and_then(parse_colour);
        HighlightStyle {
            foreground,
            background: background.map(|(rgb, _)| rgb),
            background_tint: background.and_then(|(_, alpha)| alpha),
            bold: self.bold.then_some(true),
            italic: self.italic.then_some(true),
            underline: self.underline.then_some(true),
        }
    }

    /// Compile the rule for the terminal.
    ///
    /// # Errors
    /// Returns the reason the pattern is empty or not a valid regex.
    pub fn compile(&self, id: &str) -> Result<nsn_term::HighlightRule, nsn_term::PatternError> {
        Ok(
            nsn_term::HighlightRule::from_pattern(&self.pattern, self.mode(), self.style())?
                .with_identity(id, &self.name, self.priority),
        )
    }

    /// Whether the rule applies to a tab opened from saved session `session`
    /// (`None` for a tab that is not a saved session).
    #[must_use]
    pub fn applies_to(&self, session: Option<&str>) -> bool {
        self.enabled
            && self
                .session_id
                .as_deref()
                .is_none_or(|scope| Some(scope) == session)
    }

    /// The draft with its text trimmed and its colours written the one way
    /// they are stored, or the field that is wrong.
    ///
    /// # Errors
    /// [`BackendError::InvalidInput`] naming `name`, `pattern`, `foreground` or
    /// `background`.
    pub fn checked(mut self) -> Result<Self, BackendError> {
        let invalid = |field: &str| BackendError::InvalidInput {
            field: field.to_owned(),
        };
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() {
            return Err(invalid("name"));
        }
        if self.pattern.is_empty() || self.compile("").is_err() {
            return Err(invalid("pattern"));
        }
        for (field, colour) in [
            ("foreground", &mut self.foreground),
            ("background", &mut self.background),
        ] {
            *colour = match colour.take().filter(|text| !text.trim().is_empty()) {
                None => None,
                Some(text) => Some(normalize_colour(&text).ok_or_else(|| invalid(field))?),
            };
        }
        self.session_id = self
            .session_id
            .take()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        Ok(self)
    }
}

/// A stored highlight rule.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HighlightRule {
    /// Stable identifier.
    pub id: String,
    /// What the user set.
    pub draft: HighlightRuleDraft,
}

/// The highlight rules of one backend.
///
/// Every call runs on the runtime; the UI never waits on one.
#[async_trait]
pub trait HighlightStore: Send + Sync {
    /// Every rule, in the order they were made.
    async fn list(&self) -> Result<Vec<HighlightRule>, BackendError>;

    /// Store a new rule and return it. A blank name, an empty or invalid
    /// pattern or an unreadable colour is [`BackendError::InvalidInput`].
    async fn create(&self, draft: HighlightRuleDraft) -> Result<HighlightRule, BackendError>;

    /// Store several rules at once, all or none, and return how many.
    async fn create_many(&self, drafts: Vec<HighlightRuleDraft>) -> Result<usize, BackendError>;

    /// Replace the fields of rule `id`. Returns whether it exists.
    async fn update(&self, id: &str, draft: HighlightRuleDraft) -> Result<bool, BackendError>;

    /// Delete rule `id`. Returns whether it existed.
    async fn delete(&self, id: &str) -> Result<bool, BackendError>;
}

/// The compiled rules for a tab: the enabled global rules and those limited to
/// `session`. A rule that does not compile is left out.
#[must_use]
pub fn compile_rules(
    rules: &[HighlightRule],
    session: Option<&str>,
) -> Vec<nsn_term::HighlightRule> {
    rules
        .iter()
        .filter(|rule| rule.draft.applies_to(session))
        .filter_map(|rule| rule.draft.compile(&rule.id).ok())
        .collect()
}

/// Whether a rule with `draft`'s pattern already exists: the one test the
/// imports use to mark "Already exists".
#[must_use]
pub fn is_duplicate(existing: &[HighlightRule], draft: &HighlightRuleDraft) -> bool {
    existing
        .iter()
        .any(|rule| rule.draft.pattern == draft.pattern)
}

// ----- colours -------------------------------------------------------------

/// Read a colour written `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(r, g, b)` or
/// `rgba(r, g, b, a)` (alpha `0` to `1`) as a colour and, when it has one, an
/// alpha out of 255.
#[must_use]
pub fn parse_colour(text: &str) -> Option<(Rgb, Option<u8>)> {
    let lowered = text.trim().to_ascii_lowercase();
    let text = lowered.as_str();
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.chars().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
        return match hex.len() {
            3 => {
                let nibble = |at: usize| u8::from_str_radix(hex.get(at..=at)?, 16).ok();
                Some((
                    Rgb {
                        r: nibble(0)? * 17,
                        g: nibble(1)? * 17,
                        b: nibble(2)? * 17,
                    },
                    None,
                ))
            }
            6 | 8 => {
                let alpha = if hex.len() == 8 { byte(6) } else { None };
                Some((
                    Rgb {
                        r: byte(0)?,
                        g: byte(2)?,
                        b: byte(4)?,
                    },
                    alpha.filter(|alpha| *alpha != u8::MAX),
                ))
            }
            _ => None,
        };
    }
    let (inner, has_alpha) = if let Some(inner) = text.strip_prefix("rgba(") {
        (inner, true)
    } else {
        (text.strip_prefix("rgb(")?, false)
    };
    let parts = inner
        .strip_suffix(')')?
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>();
    if parts.len() != 3 + usize::from(has_alpha) {
        return None;
    }
    let channel = |part: &str| part.parse::<u8>().ok();
    let rgb = Rgb {
        r: channel(parts[0])?,
        g: channel(parts[1])?,
        b: channel(parts[2])?,
    };
    let alpha = if has_alpha {
        let alpha = parts[3].parse::<f32>().ok()?;
        if !(0.0..=1.0).contains(&alpha) {
            return None;
        }
        // Rounded to a whole channel value, which the range above bounds.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let channel = (alpha * 255.0).round() as u8;
        Some(channel)
    } else {
        None
    };
    Some((rgb, alpha.filter(|alpha| *alpha != u8::MAX)))
}

/// A colour written the one way rules store it: `#rrggbb`, or `#rrggbbaa` when
/// it is translucent; lower case. `None` when `text` is not a colour.
#[must_use]
pub fn normalize_colour(text: &str) -> Option<String> {
    let (rgb, alpha) = parse_colour(text)?;
    Some(match alpha {
        Some(alpha) => format!("#{:02x}{:02x}{:02x}{alpha:02x}", rgb.r, rgb.g, rgb.b),
        None => format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b),
    })
}

// ----- presets -------------------------------------------------------------

/// One built-in set of rules.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HighlightPreset {
    /// Stable identifier.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// What it covers.
    pub description: &'static str,
    /// The rules, in the old app's order.
    pub rules: Vec<HighlightRuleDraft>,
}

#[derive(Deserialize)]
#[allow(clippy::struct_excessive_bools)]
struct PresetRule {
    name: String,
    pattern: String,
    is_regex: bool,
    case_sensitive: bool,
    whole_word: bool,
    foreground: Option<String>,
    background: Option<String>,
    bold: bool,
    italic: bool,
    underline: bool,
    category: String,
    priority: i64,
}

fn preset(
    id: &'static str,
    name: &'static str,
    description: &'static str,
    json: &str,
) -> HighlightPreset {
    // The data files are part of the build and covered by tests, so a bad one
    // is a defect found there, not a runtime condition.
    let rules: Vec<PresetRule> = serde_json::from_str(json).unwrap_or_default();
    HighlightPreset {
        id,
        name,
        description,
        rules: rules
            .into_iter()
            .map(|rule| HighlightRuleDraft {
                name: rule.name,
                pattern: rule.pattern,
                is_regex: rule.is_regex,
                case_sensitive: rule.case_sensitive,
                whole_word: rule.whole_word,
                foreground: rule.foreground,
                background: rule.background,
                bold: rule.bold,
                italic: rule.italic,
                underline: rule.underline,
                category: HighlightCategory::from_label(&rule.category),
                priority: rule.priority,
                enabled: true,
                session_id: None,
            })
            .collect(),
    }
}

/// The built-in presets: Network Fundamentals, Cisco IOS, Juniper Junos and
/// Linux / Unix.
#[must_use]
pub fn presets() -> &'static [HighlightPreset] {
    static PRESETS: OnceLock<Vec<HighlightPreset>> = OnceLock::new();
    PRESETS.get_or_init(|| {
        vec![
            preset(
                "network",
                "Network Fundamentals",
                "IP addresses, MAC addresses, interface names, VLAN IDs, and other network basics",
                include_str!("../data/highlight-presets/network.json"),
            ),
            preset(
                "cisco",
                "Cisco IOS",
                "Interface states, BGP/OSPF neighbors, syslog messages, and Cisco-specific patterns",
                include_str!("../data/highlight-presets/cisco.json"),
            ),
            preset(
                "juniper",
                "Juniper Junos",
                "Commit status, interface states, BGP states, and Junos-specific error patterns",
                include_str!("../data/highlight-presets/juniper.json"),
            ),
            preset(
                "linux",
                "Linux / Unix",
                "Systemd states, log levels, process states, and common Unix error messages",
                include_str!("../data/highlight-presets/linux.json"),
            ),
        ]
    })
}

// ----- SecureCRT words.ini -----------------------------------------------

/// What a `SecureCRT` `words.ini` held.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WordsIni {
    /// The rules, in file order.
    pub rules: Vec<HighlightRuleDraft>,
    /// Lines that could not be read, and what is missing.
    pub warnings: Vec<String>,
}

/// The category a `[Section]` name maps to, by keyword.
fn section_category(section: &str) -> HighlightCategory {
    let section = section.to_lowercase();
    if section.contains("network") || section.contains("ip") {
        HighlightCategory::Network
    } else if section.contains("status") || section.contains("state") {
        HighlightCategory::Status
    } else if section.contains("security") || section.contains("error") || section.contains("warn")
    {
        HighlightCategory::Security
    } else {
        HighlightCategory::Custom
    }
}

/// A `SecureCRT` colour, written `BBGGRR`, as `#rrggbb`.
fn bgr_to_rgb(bgr: &str) -> String {
    let padded = format!("{bgr:0>6}").to_lowercase();
    format!("#{}{}{}", &padded[4..6], &padded[2..4], &padded[0..2])
}

/// Read one `"pattern"=enabled,FG,BG` line.
fn words_line(line: &str, category: HighlightCategory) -> Option<HighlightRuleDraft> {
    let rest = line.strip_prefix('"')?;
    let (pattern, settings) = rest.rsplit_once("\"=")?;
    if pattern.is_empty() {
        return None;
    }
    let mut parts = settings.split(',');
    let enabled = parts.next()?;
    let (foreground, background) = (parts.next()?, parts.next()?);
    if parts.next().is_some()
        || enabled.is_empty()
        || !enabled.chars().all(|digit| digit.is_ascii_digit())
        || [foreground, background]
            .iter()
            .any(|colour| colour.is_empty() || !colour.chars().all(|d| d.is_ascii_hexdigit()))
    {
        return None;
    }
    let background = bgr_to_rgb(background);
    let name = if pattern.chars().count() > 30 {
        format!("{}...", pattern.chars().take(30).collect::<String>())
    } else {
        pattern.to_owned()
    };
    Some(HighlightRuleDraft {
        name,
        pattern: pattern.to_owned(),
        is_regex: pattern.contains(|c: char| ".*+?^${}()|[]\\".contains(c)),
        // SecureCRT's own default.
        case_sensitive: true,
        foreground: Some(bgr_to_rgb(foreground)),
        background: (background != "#000000").then_some(background),
        category,
        enabled: enabled == "1",
        ..HighlightRuleDraft::new(String::new(), String::new())
    })
}

/// Read the text of a `SecureCRT` `words.ini`: lines of `"pattern"=enabled,FG,BG`
/// under `[Section]`s, with colours in BGR order. `;` and `#` start comments.
#[must_use]
pub fn parse_words_ini(text: &str) -> WordsIni {
    let mut result = WordsIni::default();
    let mut category = HighlightCategory::Custom;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|section| section.strip_suffix(']'))
        {
            category = section_category(section);
        } else if line.starts_with('"') {
            match words_line(line, category) {
                Some(rule) => result.rules.push(rule),
                None => result
                    .warnings
                    .push(format!("Could not parse line: {line}")),
            }
        }
    }
    if result.rules.is_empty() && !text.trim().is_empty() {
        result.warnings.push(
            "No valid rules found in the file. Make sure it follows SecureCRT words.ini format."
                .to_owned(),
        );
    }
    result
}

// ----- JSON import and export --------------------------------------------

/// The export file's `version`.
const EXPORT_VERSION: &str = "1.0";

#[derive(Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
struct RuleJson {
    name: String,
    pattern: String,
    #[serde(default)]
    is_regex: bool,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    whole_word: bool,
    #[serde(default)]
    foreground: Option<String>,
    #[serde(default)]
    background: Option<String>,
    #[serde(default)]
    bold: bool,
    #[serde(default)]
    italic: bool,
    #[serde(default)]
    underline: bool,
    #[serde(default = "custom_label")]
    category: String,
    #[serde(default = "default_priority")]
    priority: i64,
    #[serde(default = "enabled_by_default", skip_serializing)]
    enabled: bool,
}

fn custom_label() -> String {
    HighlightCategory::Custom.label().to_owned()
}

const fn default_priority() -> i64 {
    DEFAULT_PRIORITY
}

const fn enabled_by_default() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
struct ExportFile {
    version: String,
    exported_at: String,
    source: String,
    rules: Vec<RuleJson>,
}

/// Write `rules` as an export file: `{version, exported_at, source, rules}`
/// with no ids, timestamps, sessions or enabled flags. `exported_at` is an
/// ISO 8601 time.
#[must_use]
pub fn export_json(rules: &[HighlightRule], exported_at: &str) -> String {
    let file = ExportFile {
        version: EXPORT_VERSION.to_owned(),
        exported_at: exported_at.to_owned(),
        source: "NetStacks".to_owned(),
        rules: rules
            .iter()
            .map(|rule| {
                let draft = &rule.draft;
                RuleJson {
                    name: draft.name.clone(),
                    pattern: draft.pattern.clone(),
                    is_regex: draft.is_regex,
                    case_sensitive: draft.case_sensitive,
                    whole_word: draft.whole_word,
                    foreground: draft.foreground.clone(),
                    background: draft.background.clone(),
                    bold: draft.bold,
                    italic: draft.italic,
                    underline: draft.underline,
                    category: draft.category.label().to_owned(),
                    priority: draft.priority,
                    enabled: true,
                }
            })
            .collect(),
    };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// Read an export file, or a bare array of rules, as the old app wrote them.
/// Ids, timestamps and sessions in the file are ignored: imported rules are
/// global.
///
/// # Errors
/// What is wrong with the text, for the user to read.
pub fn parse_json(text: &str) -> Result<Vec<HighlightRuleDraft>, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("Not a JSON file: {error}"))?;
    let rules = match value {
        serde_json::Value::Array(_) => value,
        serde_json::Value::Object(mut object) => object
            .remove("rules")
            .ok_or_else(|| "The file has no \"rules\" list.".to_owned())?,
        _ => return Err("The file holds neither a list of rules nor an export.".to_owned()),
    };
    let rules: Vec<RuleJson> = serde_json::from_value(rules)
        .map_err(|error| format!("A rule could not be read: {error}"))?;
    Ok(rules
        .into_iter()
        .map(|rule| HighlightRuleDraft {
            name: rule.name,
            pattern: rule.pattern,
            is_regex: rule.is_regex,
            case_sensitive: rule.case_sensitive,
            whole_word: rule.whole_word,
            foreground: rule.foreground.as_deref().and_then(normalize_colour),
            background: rule.background.as_deref().and_then(normalize_colour),
            bold: rule.bold,
            italic: rule.italic,
            underline: rule.underline,
            category: HighlightCategory::from_label(&rule.category),
            priority: rule.priority,
            enabled: rule.enabled,
            session_id: None,
        })
        .collect())
}

/// `seconds` since the Unix epoch as an ISO 8601 UTC time, `2026-12-01T09:30:00Z`.
#[must_use]
pub fn iso8601_utc(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3_600,
        time % 3_600 / 60,
        time % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(id: &str, draft: HighlightRuleDraft) -> HighlightRule {
        HighlightRule {
            id: id.to_owned(),
            draft,
        }
    }

    #[test]
    fn the_four_presets_have_the_old_apps_rule_counts() {
        let counts = presets()
            .iter()
            .map(|preset| (preset.id, preset.rules.len()))
            .collect::<Vec<_>>();
        assert_eq!(
            counts,
            vec![
                ("network", 11),
                ("cisco", 20),
                ("juniper", 19),
                ("linux", 22)
            ]
        );
    }

    #[test]
    fn every_preset_rule_is_valid_and_compiles() {
        for preset in presets() {
            for rule in &preset.rules {
                let checked = rule.clone().checked();
                assert!(
                    checked.is_ok(),
                    "{} / {}: {checked:?}",
                    preset.id,
                    rule.name
                );
            }
        }
    }

    #[test]
    fn preset_backgrounds_keep_their_translucency() {
        let cisco = presets()
            .iter()
            .find(|preset| preset.id == "cisco")
            .unwrap();
        let translucent = cisco
            .rules
            .iter()
            .filter_map(|rule| rule.background.as_deref())
            .collect::<Vec<_>>();
        assert_ne!(translucent.len(), 0);
        assert!(translucent.iter().all(|colour| colour.len() == 9));
        let (rgb, alpha) = parse_colour(translucent[0]).unwrap();
        assert_eq!((rgb.r, rgb.g, rgb.b), (0xf4, 0x47, 0x47));
        assert_eq!(alpha, Some(0x26));
    }

    #[test]
    fn preset_duplicates_are_marked_by_pattern() {
        let network = &presets()[0];
        let existing = vec![stored("a", network.rules[0].clone())];
        let marks = network
            .rules
            .iter()
            .map(|rule| is_duplicate(&existing, rule))
            .collect::<Vec<_>>();
        assert_eq!(marks.iter().filter(|mark| **mark).count(), 1);
        assert!(marks[0]);
    }

    #[test]
    fn colours_are_read_in_every_notation_and_stored_one_way() {
        assert_eq!(normalize_colour("#F44"), Some("#ff4444".to_owned()));
        assert_eq!(normalize_colour(" #00D4D4 "), Some("#00d4d4".to_owned()));
        assert_eq!(
            normalize_colour("rgba(244, 71, 71, 0.15)"),
            Some("#f4474726".to_owned())
        );
        assert_eq!(normalize_colour("rgb(1, 2, 3)"), Some("#010203".to_owned()));
        assert_eq!(normalize_colour("#11223344"), Some("#11223344".to_owned()));
        assert_eq!(normalize_colour("#112233ff"), Some("#112233".to_owned()));
        for bad in [
            "",
            "red",
            "#12",
            "#12345",
            "#gg0000",
            "rgba(1,2,3)",
            "rgb(300,0,0)",
        ] {
            assert_eq!(normalize_colour(bad), None, "{bad}");
        }
    }

    #[test]
    fn words_ini_converts_bgr_comments_sections_and_regex_detection() {
        let text = "\
; a comment
# another
[Network things]
\"10.0.0.1\"=1,0000FF,000000
\"error.*\"=0,FF0000,00FFFF
[Interface state]
\"down\"=1,00FF00,FFFFFF
[Warnings]
\"WARN\"=1,0080FF,000000
[Whatever]
\"misc\"=1,FFFFFF,000000
\"broken line\"
";
        let parsed = parse_words_ini(text);
        assert_eq!(parsed.rules.len(), 5);
        assert_eq!(parsed.warnings.len(), 1);
        let first = &parsed.rules[0];
        assert_eq!(
            first.foreground.as_deref(),
            Some("#ff0000"),
            "BGR 0000FF is red"
        );
        assert_eq!(first.background, None, "000000 means none");
        assert_eq!(first.category, HighlightCategory::Network);
        assert!(first.is_regex, "a dot is a metacharacter");
        assert!(first.case_sensitive && first.enabled);
        let second = &parsed.rules[1];
        assert!(!second.enabled);
        assert_eq!(second.foreground.as_deref(), Some("#0000ff"));
        assert_eq!(second.background.as_deref(), Some("#ffff00"));
        assert_eq!(parsed.rules[2].category, HighlightCategory::Status);
        assert!(!parsed.rules[2].is_regex);
        assert_eq!(parsed.rules[3].category, HighlightCategory::Security);
        assert_eq!(parsed.rules[4].category, HighlightCategory::Custom);
    }

    #[test]
    fn words_ini_without_rules_warns() {
        assert_eq!(parse_words_ini("").warnings.len(), 0);
        assert_eq!(parse_words_ini("[x]\nnothing here").warnings.len(), 1);
    }

    #[test]
    fn long_words_ini_patterns_get_a_short_name() {
        let pattern = "a".repeat(40);
        let parsed = parse_words_ini(&format!("\"{pattern}\"=1,0000FF,000000"));
        assert_eq!(parsed.rules[0].name, format!("{}...", "a".repeat(30)));
        assert_eq!(parsed.rules[0].pattern, pattern);
    }

    #[test]
    fn json_round_trips_and_drops_ids_sessions_and_enabled() {
        let mut draft = HighlightRuleDraft::new("Down", "down");
        draft.foreground = Some("#ff0000".to_owned());
        draft.background = Some("#ff000026".to_owned());
        draft.bold = true;
        draft.whole_word = true;
        draft.category = HighlightCategory::Status;
        draft.priority = 7;
        draft.session_id = Some("session-1".to_owned());
        draft.enabled = false;
        let exported = export_json(&[stored("rule-1", draft.clone())], "2026-12-01T00:00:00Z");
        let value: serde_json::Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(value["version"], "1.0");
        assert_eq!(value["source"], "NetStacks");
        assert_eq!(value["exported_at"], "2026-12-01T00:00:00Z");
        let rule = &value["rules"][0];
        for dropped in ["id", "created_at", "updated_at", "session_id", "enabled"] {
            assert!(rule.get(dropped).is_none(), "{dropped} is exported");
        }
        let imported = parse_json(&exported).unwrap();
        assert_eq!(imported.len(), 1);
        draft.session_id = None;
        draft.enabled = true;
        assert_eq!(imported[0], draft);
    }

    #[test]
    fn json_reads_the_old_apps_format_and_a_bare_array() {
        let old = r##"[{
            "id": "x", "name": "Err", "pattern": "error", "is_regex": false,
            "case_sensitive": false, "whole_word": true, "foreground": "#f44747",
            "background": "rgba(244, 71, 71, 0.15)", "bold": true, "italic": false,
            "underline": false, "category": "Security", "priority": 3, "enabled": false,
            "session_id": "s", "created_at": "2025-01-01T00:00:00Z", "updated_at": "2025-01-01T00:00:00Z"
        }, {"name": "Min", "pattern": "x"}]"##;
        let rules = parse_json(old).unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].background.as_deref(), Some("#f4474726"));
        assert_eq!(rules[0].category, HighlightCategory::Security);
        assert!(!rules[0].enabled);
        assert_eq!(rules[0].session_id, None);
        assert_eq!(rules[1].priority, DEFAULT_PRIORITY);
        assert_eq!(rules[1].category, HighlightCategory::Custom);
        assert!(rules[1].enabled);
        assert!(parse_json("{\"version\": \"1.0\"}").is_err());
        assert!(parse_json("nope").is_err());
        assert!(parse_json("[{\"name\": 3}]").is_err());
    }

    #[test]
    fn scope_and_enabled_decide_which_rules_a_tab_gets() {
        let global = HighlightRuleDraft::new("g", "a");
        let mut scoped = HighlightRuleDraft::new("s", "b");
        scoped.session_id = Some("one".to_owned());
        let mut off = HighlightRuleDraft::new("o", "c");
        off.enabled = false;
        let rules = vec![
            stored("g", global),
            stored("s", scoped),
            stored("o", off),
            stored(
                "bad",
                HighlightRuleDraft {
                    is_regex: true,
                    ..HighlightRuleDraft::new("bad", "(")
                },
            ),
        ];
        let ids = |session| {
            compile_rules(&rules, session)
                .iter()
                .map(|rule| rule.id().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(None), ["g"]);
        assert_eq!(ids(Some("two")), ["g"]);
        assert_eq!(ids(Some("one")), ["g", "s"]);
    }

    #[test]
    fn checked_trims_and_refuses_what_cannot_be_stored() {
        let ok = HighlightRuleDraft {
            foreground: Some(" rgb(255, 0, 0) ".to_owned()),
            background: Some("  ".to_owned()),
            session_id: Some(" ".to_owned()),
            ..HighlightRuleDraft::new("  Down ", "down")
        }
        .checked()
        .unwrap();
        assert_eq!(ok.name, "Down");
        assert_eq!(ok.foreground.as_deref(), Some("#ff0000"));
        assert_eq!(ok.background, None);
        assert_eq!(ok.session_id, None);
        let field = |draft: HighlightRuleDraft| match draft.checked() {
            Err(BackendError::InvalidInput { field }) => field,
            other => panic!("{other:?}"),
        };
        assert_eq!(field(HighlightRuleDraft::new(" ", "x")), "name");
        assert_eq!(field(HighlightRuleDraft::new("n", "")), "pattern");
        assert_eq!(
            field(HighlightRuleDraft {
                is_regex: true,
                ..HighlightRuleDraft::new("n", "(")
            }),
            "pattern"
        );
        assert_eq!(
            field(HighlightRuleDraft {
                foreground: Some("red".to_owned()),
                ..HighlightRuleDraft::new("n", "x")
            }),
            "foreground"
        );
    }

    #[test]
    fn category_names_read_back_and_unknown_ones_are_custom() {
        for category in HighlightCategory::ALL {
            assert_eq!(HighlightCategory::from_label(category.label()), category);
        }
        assert_eq!(
            HighlightCategory::from_label(" status "),
            HighlightCategory::Status
        );
        assert_eq!(
            HighlightCategory::from_label("other"),
            HighlightCategory::Custom
        );
    }

    #[test]
    fn iso_times_are_utc() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(1_796_117_400), "2026-12-01T09:30:00Z");
        assert_eq!(iso8601_utc(951_782_400), "2000-02-29T00:00:00Z");
    }
}
