//! The AI sections' declarations (`docs/12` M3-T4): the optional redaction
//! rules, the custom patterns and the allowlist of Data security. The backend
//! reads the same keys when it sanitizes a request; the providers themselves
//! are rows of their own, not settings.

use gpui::SharedString;
use nsn_backend::{
    SANITIZE_ALLOWLIST, SANITIZE_CUSTOM, SANITIZE_HOSTNAMES, SANITIZE_IPV4, SANITIZE_IPV6,
    SANITIZE_MAC, SANITIZE_USERNAMES,
};

use super::{Kind, Scope, Section, Setting, Value};

/// The group of the five optional rules.
pub const OPTIONAL_GROUP: &str = "Optional redaction";
/// The group of the custom patterns.
pub const PATTERNS_GROUP: &str = "Custom patterns";
/// The group of the allowlist.
pub const ALLOWLIST_GROUP: &str = "Allowlist";

/// The optional rules, in the page's order: key, label, what it does.
pub const OPTIONAL_RULES: [(&str, &str, &str); 5] = [
    (
        SANITIZE_IPV4,
        "IPv4 addresses",
        "Replace each address with a stable placeholder such as [IP-1], so the model can still say \"the first address\". Netmasks are left alone.",
    ),
    (
        SANITIZE_IPV6,
        "IPv6 addresses",
        "Replace each address with a stable placeholder such as [IP-2].",
    ),
    (
        SANITIZE_MAC,
        "MAC addresses",
        "Colon, dash and Cisco dotted forms; one address gets one placeholder in any notation.",
    ),
    (
        SANITIZE_HOSTNAMES,
        "Host names",
        "Dotted names, the names in prompts and hostname lines, and the names of your open sessions.",
    ),
    (
        SANITIZE_USERNAMES,
        "User names",
        "The names on username lines and in Junos login configuration.",
    ),
];

/// The section's declarations.
pub(super) fn declarations() -> Vec<Setting> {
    let mut settings: Vec<Setting> = OPTIONAL_RULES
        .iter()
        .map(|(key, label, help)| Setting {
            key: SharedString::new_static(key),
            kind: Kind::Bool,
            default: Value::Bool(false),
            section: Section::AiSecurity,
            group: OPTIONAL_GROUP,
            label: SharedString::new_static(label),
            help: SharedString::new_static(help),
            keywords: &["redact", "sanitize", "privacy", "placeholder", "assistant"],
            scope: Scope::Global,
        })
        .collect();
    settings.push(Setting {
        key: SharedString::new_static(SANITIZE_CUSTOM),
        kind: Kind::CustomPatterns,
        default: Value::Text(String::new()),
        section: Section::AiSecurity,
        group: PATTERNS_GROUP,
        label: SharedString::new_static("Custom patterns"),
        help: SharedString::new_static(
            "Your own regular expressions, each with a replacement. They run after the optional rules, and never on text a mandatory rule already replaced.",
        ),
        keywords: &["regex", "pattern", "redact", "sanitize", "replacement"],
        scope: Scope::Global,
    });
    settings.push(Setting {
        key: SharedString::new_static(SANITIZE_ALLOWLIST),
        kind: Kind::Lines,
        default: Value::Text(String::new()),
        section: Section::AiSecurity,
        group: ALLOWLIST_GROUP,
        label: SharedString::new_static("Allowlist"),
        help: SharedString::new_static(
            "One entry per line. A match of an optional rule or a custom pattern that contains an entry is kept as it is. The allowlist never applies to the mandatory rules.",
        ),
        keywords: &["keep", "exception", "exclude", "sanitize"],
        scope: Scope::Global,
    });
    settings
}
