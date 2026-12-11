//! The HTTP integrations: the Crawler (`Netdisco`-lineage) and `NetBox`.
//!
//! Each source is a path template over the integration's base URL, the
//! answer is unwrapped by a dotted path and reduced to picked fields — the
//! same shape the old app's agent used (`agent/src/db/mod.rs`'s seeds and
//! `agent/src/enrich/pipeline.rs`), ported so the answers are byte-similar
//! while the native app keeps ownership of matching itself. An integration
//! with no base URL is unconfigured: its sources stay quiet, never error.
//!
//! The port and neighbour sources answer from `/neighbors` for the
//! session's device exactly as the old app did — the first recorded
//! neighbour — because the old app's templates carried no `{token}` marker
//! for them either. Behaviour parity is deliberate here.

use std::fmt::Write as _;

use async_trait::async_trait;
use nsn_backend::{EnrichSource, Fact, FactTone, Outcome, SessionInfo};
use serde_json::Value;

/// One picked field of a source: where the value lives, what the card
/// labels it, and how the value is drawn.
pub struct Field {
    /// The dotted (or bracketed) path of the value in the answer.
    pub key: &'static str,
    /// The label the card shows.
    pub label: &'static str,
    /// How the value is drawn.
    pub format: Format,
}

/// How a picked value is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// The value's own text.
    String,
    /// Seconds up, as `Nd`, `Nh` or `Nm`.
    Uptime,
    /// A moment, as "just now", "5 min ago", … or a date.
    DateTime,
    /// A tinted status pill.
    StatusPill,
}

/// Percent-encode a value for a URL's query string, keeping the RFC 3986
/// unreserved set alone (the old app used the `urlencoding` crate).
#[must_use]
pub fn encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char);
            }
            _ => {
                encoded.push('%');
                encoded.push(HEX[(byte >> 4) as usize] as char);
                encoded.push(HEX[(byte & 0xf) as usize] as char);
            }
        }
    }
    encoded
}

/// Substitute the template markers. `{token}` and `{token_url}` are the
/// hovered value; `{session_host}` (`{sessions_host}` is accepted as the old
/// app's typo alias) and `{session_name}` describe the session. Markers that
/// remain — notably `{session_host_ip}`, which no built-in source uses — are
/// left as they are so a missing context stays visible.
#[must_use]
pub fn substitute(template: &str, token: &str, session: Option<&SessionInfo>) -> String {
    let host = session.map_or("", |session| session.host.as_str());
    let name = session.map_or("", |session| session.name.as_str());
    template
        .replace("{token_url}", &encode(token))
        .replace("{token}", token)
        .replace("{session_host}", host)
        .replace("{sessions_host}", host)
        .replace("{session_name}", name)
}

/// Walk a dotted or bracketed path (`assigned_object.device.name`,
/// `results[0].name`); an empty path is the value itself. A part that is not
/// there — or an array asked for a name instead of an index — stops the walk
/// at `None`, the way the old app stopped at null.
#[must_use]
pub fn walk<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let flat = path.replace(['[', ']'], ".");
    let parts: Vec<&str> = flat.split('.').filter(|part| !part.is_empty()).collect();
    let mut current = value;
    for part in parts {
        current = match current {
            Value::Object(map) => map.get(part)?,
            Value::Array(items) => items.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
        if current.is_null() {
            return None;
        }
    }
    Some(current)
}

/// Search endpoints answer with arrays; the old app projected them to the
/// first element without asking for a `0` in the unwrap. An empty array
/// projects to nothing, which drops the source's section.
#[must_use]
pub fn project_first(unwrapped: &Value) -> Option<&Value> {
    match unwrapped {
        Value::Array(items) => items.first(),
        other => Some(other),
    }
}

/// A value's text the way the old renderer showed it: strings and numbers as
/// themselves, arrays with their scalars comma-joined and anything nested
/// JSON-stringified, objects and nulls dropped.
#[must_use]
pub fn display(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Array(items) => {
            let mut parts = Vec::new();
            for item in items {
                match item {
                    Value::Null => {}
                    Value::String(text) => parts.push(text.clone()),
                    Value::Number(number) => parts.push(number.to_string()),
                    Value::Bool(flag) => parts.push(flag.to_string()),
                    nested => parts.push(nested.to_string()),
                }
            }
            (!parts.is_empty()).then(|| parts.join(", "))
        }
        _ => None,
    }
}

/// Seconds up as the old renderer drew it: whole days, else hours, else
/// minutes. Zero and negatives draw nothing.
#[must_use]
pub fn format_uptime(seconds: f64) -> Option<String> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    // Finite and positive above; no real uptime comes near u64's range.
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
    let seconds = seconds as u64;
    let days = seconds / 86_400;
    if days >= 1 {
        return Some(format!("{days}d"));
    }
    let hours = seconds / 3_600;
    if hours >= 1 {
        return Some(format!("{hours}h"));
    }
    Some(format!("{}m", seconds / 60))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A moment as the old renderer drew it: within a minute "just now", then
/// minutes, hours and days ago, and beyond a month the local date. Values
/// that parse as neither an ISO 8601 string nor a unix timestamp fall
/// through as their own text.
#[must_use]
pub fn relative_time(value: &Value, now_secs: i64) -> Option<String> {
    let when = match value {
        Value::String(text) => match parse_moment(text)? {
            Moment::Unix(secs) => secs,
            // A string that reads as no moment at all is shown as itself,
            // the way the old renderer fell back to plain text.
            Moment::Iso(iso) => match parse_iso(&iso) {
                Some(secs) => secs,
                None => return display(value),
            },
        },
        Value::Number(number) => {
            let raw = number.as_i64()?;
            // Below ~year 2286 the number is seconds; above, milliseconds.
            if raw < 10_000_000_000 {
                raw
            } else {
                raw / 1_000
            }
        }
        _ => return display(value),
    };
    let diff = now_secs.saturating_sub(when);
    Some(match diff {
        d if d < 60 => "just now".to_owned(),
        d if d < 3_600 => format!("{} min ago", d / 60),
        d if d < 86_400 => format!("{} hr ago", d / 3_600),
        d if d < 86_400 * 30 => format!("{} days ago", d / 86_400),
        _ => {
            let (year, month, day) = civil_from_unix(when);
            let mut dated = String::new();
            let _ = write!(dated, "{} {}, {}", MONTHS[(month - 1) as usize], day, year);
            dated
        }
    })
}

enum Moment {
    Unix(i64),
    Iso(String),
}

/// Split a string into a unix moment: a numeric string is seconds or (past
/// ~year 2286) milliseconds; anything else must read as ISO 8601. An empty
/// string is no moment at all.
fn parse_moment(text: &str) -> Option<Moment> {
    let number = text.parse::<f64>().ok().filter(|number| number.is_finite());
    if let Some(number) = number {
        let seconds = if number < 10_000_000_000.0 {
            number
        } else {
            number / 1_000.0
        };
        // Finite above; unix seconds fit an i64 until year 292 billion.
        #[allow(clippy::cast_possible_truncation)]
        let seconds = seconds as i64;
        return Some(Moment::Unix(seconds));
    }
    if text.is_empty() {
        return None;
    }
    Some(Moment::Iso(text.to_owned()))
}

/// An ISO 8601 date or datetime as unix seconds. Only the shapes the
/// crawler and `NetBox` emit are supported: `YYYY-MM-DD` with an optional
/// `THH:MM:SS` and an optional trailing `Z`; anything else is unreadable.
fn parse_iso(text: &str) -> Option<i64> {
    let (date, time) = match text.split_once(['T', ' ']) {
        Some((date, rest)) => (date, rest.trim_end_matches('Z')),
        None => (text, ""),
    };
    let mut parts = date.split('-');
    let (year, month, day) = (
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
    );
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hour, minute, second) = if time.is_empty() {
        (0, 0, 0)
    } else {
        let mut parts = time.split(':');
        (
            parts.next()?.parse::<i64>().ok()?,
            parts
                .next()
                .and_then(|p| p.parse::<i64>().ok())
                .unwrap_or(0),
            parts
                .next()
                .and_then(|p| p.split('.').next())
                .and_then(|p| p.parse::<i64>().ok())
                .unwrap_or(0),
        )
    };
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Howard Hinnant's `days_from_civil`: days since 1970-01-01.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of [`days_from_civil`], for drawing an old date.
#[must_use]
pub fn civil_from_unix(secs: i64) -> (i64, u32, u32) {
    let days = secs.div_euclid(86_400);
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    // The algorithm above keeps the day in 1..=31 and the month in 1..=12.
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
    let month = (shifted_month + if shifted_month < 10 { 3 } else { -9 }) as u32;
    (year + i64::from(month <= 2), month, day)
}

/// The tone of a status word, mirroring the old renderer: anything that says
/// "up", or reads Active or Enabled, is good; Down, Disabled and Failed are
/// bad; Warning and Degraded caution; everything else is plain information.
#[must_use]
pub fn status_tone(text: &str) -> FactTone {
    let lower = text.to_ascii_lowercase();
    if lower.contains("up") || lower == "active" || lower == "enabled" {
        FactTone::Success
    } else if lower.contains("down") || lower == "disabled" || lower == "failed" {
        FactTone::Danger
    } else if lower == "warning" || lower == "degraded" {
        FactTone::Warning
    } else {
        FactTone::Info
    }
}

/// Draw one picked value by its format: a fact from plain text, or one whose
/// value becomes a tinted pill.
fn fact(field: &Field, value: &Value) -> Option<Fact> {
    let text = display(value)?;
    match field.format {
        Format::String => Some(Fact::new(field.label, text)),
        Format::Uptime => {
            let seconds = value.as_f64()?;
            Some(Fact::new(field.label, format_uptime(seconds)?))
        }
        Format::DateTime => Some(Fact::new(field.label, relative_time(value, now_secs())?)),
        Format::StatusPill => {
            let tone = status_tone(&text);
            Some(Fact::toned(field.label, text, tone))
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Reduce an unwrapped answer to facts: project arrays to their first
/// element, pick each field's dotted key, drop what is not there. With no
/// field resolving, nothing is shown — the old app fell back to a raw dump
/// nobody asked for.
#[must_use]
pub fn facts(fields: &[Field], unwrapped: &Value) -> Vec<Fact> {
    let Some(projected) = project_first(unwrapped) else {
        return Vec::new();
    };
    fields
        .iter()
        .filter_map(|field| walk(projected, field.key).and_then(|value| fact(field, value)))
        .collect()
}

/// How an integration is reached. Production sends real requests; the tests
/// serve canned answers, so no socket is ever opened in a test run.
#[async_trait]
pub trait Transport: Send + Sync {
    /// `GET url`, optionally with `NetBox`'s `Authorization: Token` header,
    /// the body read as JSON. A 404 is `Ok(None)` — the old app dropped a
    /// missing resource without complaint; any other unhappy status is an
    /// error naming it.
    async fn get(&self, url: &str, auth: Option<&str>) -> Result<Option<Value>, String>;
}

/// The real transport: reqwest over rustls with the system's roots. One
/// client serves every request; connections pool on their own.
pub struct Http;

static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

fn client() -> &'static reqwest::Client {
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .default_headers(reqwest::header::HeaderMap::from_iter([(
                reqwest::header::USER_AGENT,
                reqwest::header::HeaderValue::from_static("netstacks-native"),
            )]))
            .build()
            .expect("the http client builds with the platform's roots")
    })
}

#[async_trait]
impl Transport for Http {
    async fn get(&self, url: &str, auth: Option<&str>) -> Result<Option<Value>, String> {
        let mut request = client().get(url);
        if let Some(token) = auth.filter(|token| !token.trim().is_empty()) {
            let value = reqwest::header::HeaderValue::from_str(&format!("Token {token}"))
                .map_err(|_| "The NetBox API token is not a valid header".to_owned())?;
            request = request.header(reqwest::header::AUTHORIZATION, value);
        }
        let response = request
            .send()
            .await
            .map_err(|error| format!("network: {error}"))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(format!("HTTP {status}"));
        }
        let body: Value = response
            .json()
            .await
            .map_err(|error| format!("not JSON: {error}"))?;
        Ok(Some(body))
    }
}

/// The picked fields of each integration source, verbatim from the old app's
/// seeds (`agent/src/db/mod.rs`).
const CRAWLER_MAC: &[Field] = &[
    Field {
        key: "switch",
        label: "Switch",
        format: Format::String,
    },
    Field {
        key: "port",
        label: "Port",
        format: Format::String,
    },
    Field {
        key: "vlan",
        label: "VLAN",
        format: Format::String,
    },
    Field {
        key: "time_last",
        label: "Last Seen",
        format: Format::DateTime,
    },
];

const CRAWLER_DEVICE: &[Field] = &[
    Field {
        key: "name",
        label: "Name",
        format: Format::String,
    },
    Field {
        key: "vendor",
        label: "Vendor",
        format: Format::String,
    },
    Field {
        key: "model",
        label: "Model",
        format: Format::String,
    },
    Field {
        key: "os",
        label: "OS",
        format: Format::String,
    },
    Field {
        key: "uptime",
        label: "Uptime",
        format: Format::Uptime,
    },
];

const CRAWLER_PORT: &[Field] = &[
    Field {
        key: "port",
        label: "Port",
        format: Format::String,
    },
    Field {
        key: "remote_dns",
        label: "Remote",
        format: Format::String,
    },
    Field {
        key: "remote_port",
        label: "Remote Port",
        format: Format::String,
    },
];

const CRAWLER_NEIGHBOR: &[Field] = &[
    Field {
        key: "remote_ip",
        label: "Remote IP",
        format: Format::String,
    },
    Field {
        key: "remote_dns",
        label: "Remote DNS",
        format: Format::String,
    },
    Field {
        key: "remote_port",
        label: "Remote Port",
        format: Format::String,
    },
    Field {
        key: "remote_type",
        label: "Platform",
        format: Format::String,
    },
];

const NETBOX_IP: &[Field] = &[
    Field {
        key: "assigned_object.device.name",
        label: "Device",
        format: Format::String,
    },
    Field {
        key: "vrf.name",
        label: "VRF",
        format: Format::String,
    },
    Field {
        key: "status.label",
        label: "Status",
        format: Format::StatusPill,
    },
];

const NETBOX_INTERFACE: &[Field] = &[
    Field {
        key: "type.label",
        label: "Type",
        format: Format::String,
    },
    Field {
        key: "mtu",
        label: "MTU",
        format: Format::String,
    },
    Field {
        key: "enabled",
        label: "Enabled",
        format: Format::String,
    },
    Field {
        key: "mode.label",
        label: "Mode",
        format: Format::String,
    },
];

/// An integration source's path template, unwrap path and picked fields —
/// verbatim from the old app's seeds. Only the six integration sources have
/// one; every other source answers locally.
#[must_use]
pub fn plan(source: EnrichSource) -> Option<(&'static str, &'static str, &'static [Field])> {
    Some(match source {
        EnrichSource::CrawlerMac => ("/api/v1/search/node?q={token_url}", "", CRAWLER_MAC),
        EnrichSource::CrawlerDevice => ("/api/v1/search/device?q={token_url}", "", CRAWLER_DEVICE),
        EnrichSource::CrawlerPort | EnrichSource::CrawlerNeighbor => (
            "/api/v1/device/{session_host}/neighbors",
            "",
            if source == EnrichSource::CrawlerPort {
                CRAWLER_PORT
            } else {
                CRAWLER_NEIGHBOR
            },
        ),
        EnrichSource::NetboxIp => (
            "/api/ipam/ip-addresses/?address={token_url}",
            "results.0",
            NETBOX_IP,
        ),
        EnrichSource::NetboxInterface => (
            "/api/dcim/interfaces/?name={token_url}",
            "results.0",
            NETBOX_INTERFACE,
        ),
        _ => return None,
    })
}

/// The most raw JSON a card keeps: a list answer can be huge and the card
/// only shows a window onto it.
const RAW_LIMIT: usize = 16 * 1024;

/// The service's whole answer as indented JSON for the card's raw view, cut
/// at [`RAW_LIMIT`] bytes. It is the response body only: the request, and so
/// the API token, is not in it.
fn raw_text(body: &Value) -> String {
    let mut text = serde_json::to_string_pretty(body).unwrap_or_default();
    if text.len() > RAW_LIMIT {
        let mut end = RAW_LIMIT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n\u{2026}");
    }
    text
}

/// Fetch one source's URL, unwrap it, and reduce it to facts. `base` is the
/// integration's configured base URL; `template` the source's path template;
/// `auth` an API token sent as `NetBox`'s `Authorization: Token`, when there
/// is one.
#[allow(clippy::too_many_arguments)]
pub async fn answer(
    transport: &dyn Transport,
    base: &str,
    template: &str,
    unwrap: &str,
    fields: &[Field],
    auth: Option<&str>,
    token: &str,
    session: Option<&SessionInfo>,
) -> Outcome {
    let url = format!(
        "{}/{}",
        base.trim_end_matches('/'),
        substitute(template, token, session).trim_start_matches('/')
    );
    match transport.get(&url, auth).await {
        Ok(None) => Outcome::NotFound("The service has no record of this".to_owned()),
        Ok(Some(body)) => {
            let Some(unwrapped) = walk(&body, unwrap) else {
                return Outcome::NotFound(
                    "The service answered without the expected data".to_owned(),
                );
            };
            let found = facts(fields, unwrapped);
            if found.is_empty() {
                Outcome::NotFound("Nothing to show for this".to_owned())
            } else {
                Outcome::Record {
                    facts: found,
                    raw: raw_text(&body),
                }
            }
        }
        Err(reason) => Outcome::Failed(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn encoding_keeps_the_unreserved_set_and_escapes_everything_else() {
        assert_eq!(encode("Gi0/1"), "Gi0%2F1");
        assert_eq!(encode("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(encode("plain-Text_1.0~ok"), "plain-Text_1.0~ok");
        // The old app's MAC queries arrive colon-separated and encoded.
        assert_eq!(encode("00:11:22:33:44:55"), "00%3A11%3A22%3A33%3A44%3A55");
    }

    #[test]
    fn substitution_fills_every_marker_the_seeds_use() {
        let session = SessionInfo {
            host: "sw1.example".to_owned(),
            name: "core switch".to_owned(),
        };
        assert_eq!(
            substitute(
                "/api/v1/device/{session_host}/neighbors?x={token_url}&y={token}",
                "a/b",
                Some(&session)
            ),
            "/api/v1/device/sw1.example/neighbors?x=a%2Fb&y=a/b"
        );
        // The old app's typo alias still resolves to the session's host,
        // and an unknown marker is left for the logs to notice.
        assert_eq!(
            substitute("{sessions_host}", "t", Some(&session)),
            "sw1.example"
        );
        assert_eq!(substitute("{session_name}", "t", None), "");
        assert_eq!(
            substitute("{session_host_ip}", "t", None),
            "{session_host_ip}"
        );
    }

    #[test]
    fn walking_handles_dots_brackets_and_stops_at_missing_parts() {
        let value = json!({
            "results": [{ "assigned_object": { "device": { "name": "r1" } } }],
            "empty": null,
            "list": ["a", "b"],
        });
        assert_eq!(
            walk(&value, "results.0.assigned_object.device.name")
                .unwrap()
                .as_str(),
            Some("r1")
        );
        assert_eq!(
            walk(&value, "results[0].assigned_object.device.name")
                .unwrap()
                .as_str(),
            Some("r1")
        );
        assert_eq!(walk(&value, "").unwrap(), &value);
        assert!(walk(&value, "empty").is_none());
        assert!(walk(&value, "list.name").is_none());
        assert!(walk(&value, "list.5").is_none());
    }

    #[test]
    fn arrays_project_to_their_first_element_and_empty_ones_to_nothing() {
        assert_eq!(project_first(&json!([])), None);
        assert_eq!(
            project_first(&json!([{"a": 1}, {"b": 2}])).unwrap(),
            &json!({"a": 1})
        );
        assert_eq!(project_first(&json!({"a": 1})).unwrap(), &json!({"a": 1}));
    }

    #[test]
    fn display_shows_scalars_and_joined_arrays_but_never_objects() {
        assert_eq!(display(&json!("s")).as_deref(), Some("s"));
        assert_eq!(display(&json!(7)).as_deref(), Some("7"));
        assert_eq!(display(&json!(true)).as_deref(), Some("true"));
        assert_eq!(
            display(&json!(["a", 1, null, ["x"]])).as_deref(),
            Some("a, 1, [\"x\"]")
        );
        assert_eq!(display(&json!({"k": "v"})), None);
        assert_eq!(display(&json!(null)), None);
    }

    #[test]
    fn uptimes_draw_whole_days_hours_or_minutes() {
        assert_eq!(format_uptime(90_061.0).as_deref(), Some("1d"));
        assert_eq!(format_uptime(86_399.0).as_deref(), Some("23h"));
        assert_eq!(format_uptime(3_600.0).as_deref(), Some("1h"));
        assert_eq!(format_uptime(300.0).as_deref(), Some("5m"));
        // Under a minute is still "0m", exactly as the old renderer drew it;
        // only zero and negatives draw nothing.
        assert_eq!(format_uptime(30.0).as_deref(), Some("0m"));
        assert_eq!(format_uptime(0.0), None);
        assert_eq!(format_uptime(-1.0), None);
    }

    #[test]
    fn moments_draw_relatively_then_as_a_date() {
        let now = days_from_civil(2026, 12, 11) * 86_400 + 43_200;
        assert_eq!(
            relative_time(&json!(now - 10), now).as_deref(),
            Some("just now")
        );
        assert_eq!(
            relative_time(&json!(now - 300), now).as_deref(),
            Some("5 min ago")
        );
        assert_eq!(
            relative_time(&json!(now - 7_200), now).as_deref(),
            Some("2 hr ago")
        );
        assert_eq!(
            relative_time(&json!(now - 5 * 86_400), now).as_deref(),
            Some("5 days ago")
        );
        let old = days_from_civil(2026, 11, 1) * 86_400;
        assert_eq!(
            relative_time(&json!(old), now).as_deref(),
            Some("Nov 1, 2026")
        );
        // Milliseconds past ~year 2286 are scaled down, like the old app.
        assert_eq!(
            relative_time(&json!(old * 1_000), now).as_deref(),
            Some("Nov 1, 2026")
        );
        // An ISO string and its unix seconds draw the same moment.
        assert_eq!(
            relative_time(&json!("2026-12-11T12:00:00Z"), now).as_deref(),
            relative_time(&json!(days_from_civil(2026, 12, 11) * 86_400 + 43_200), now).as_deref()
        );
        // Unreadable values fall through as their own text.
        assert_eq!(
            relative_time(&json!("hello"), now).as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn the_calendar_round_trips_through_known_dates() {
        assert_eq!(civil_from_unix(0), (1970, 1, 1));
        assert_eq!(
            civil_from_unix(days_from_civil(2024, 2, 29) * 86_400),
            (2024, 2, 29)
        );
        assert_eq!(
            civil_from_unix(days_from_civil(2000, 3, 1) * 86_400),
            (2000, 3, 1)
        );
        for year in [1999, 2000, 2024, 2026] {
            for (month, day) in [(1, 1), (3, 15), (12, 31)] {
                assert_eq!(
                    civil_from_unix(
                        days_from_civil(year, i64::from(month), i64::from(day)) * 86_400
                    ),
                    (year, month, day)
                );
            }
        }
    }

    #[test]
    fn status_words_take_the_tone_the_old_renderer_gave_them() {
        assert_eq!(status_tone("Active"), FactTone::Success);
        assert_eq!(status_tone("enabled"), FactTone::Success);
        assert_eq!(status_tone("connected-up"), FactTone::Success);
        // "Deprecated" matches none of the renderer's words — it is plain
        // information, not bad. Parity with the old pill colours matters
        // more than the semantics here.
        assert_eq!(status_tone("Deprecated"), FactTone::Info);
        assert_eq!(status_tone("disabled"), FactTone::Danger);
        assert_eq!(status_tone("Failed"), FactTone::Danger);
        assert_eq!(status_tone("degraded"), FactTone::Warning);
        assert_eq!(status_tone("warning"), FactTone::Warning);
        assert_eq!(status_tone("something else"), FactTone::Info);
    }

    #[test]
    fn every_integration_source_has_a_plan_of_its_own() {
        let integrations = [
            EnrichSource::CrawlerDevice,
            EnrichSource::CrawlerMac,
            EnrichSource::CrawlerPort,
            EnrichSource::CrawlerNeighbor,
            EnrichSource::NetboxIp,
            EnrichSource::NetboxInterface,
        ];
        for source in integrations {
            let (template, _, fields) = plan(source).expect("planned");
            assert!(!template.is_empty() && !fields.is_empty(), "{source:?}");
        }
        assert!(plan(EnrichSource::Dns).is_none());
        // The port and neighbour sources share the neighbours endpoint, as
        // the old seeds did — the answers differ in what they pick.
        assert_eq!(
            plan(EnrichSource::CrawlerPort).unwrap().0,
            plan(EnrichSource::CrawlerNeighbor).unwrap().0
        );
    }

    #[test]
    fn a_netbox_answer_becomes_facts_with_a_toned_status() {
        let body = json!({"results": [{
            "assigned_object": {"device": {"name": "r1"}},
            "vrf": {"name": "mgmt"},
            "status": {"label": "Active"},
        }]});
        let found = facts(NETBOX_IP, walk(&body, "results.0").unwrap());
        assert_eq!(
            found
                .iter()
                .map(|fact| (fact.label.as_str(), fact.value.as_str()))
                .collect::<Vec<_>>(),
            [("Device", "r1"), ("VRF", "mgmt"), ("Status", "Active")]
        );
        assert_eq!(found[2].tone, Some(FactTone::Success));
        // A search answer with nothing picked drops the section entirely.
        assert_eq!(facts(NETBOX_IP, &json!({})), Vec::new());
    }

    #[test]
    fn the_raw_view_is_the_indented_body_cut_to_a_limit() {
        let body = json!({"results": [{"status": {"label": "Active"}}]});
        assert!(raw_text(&body).contains("\n  \"results\""));
        let long = json!({"text": "\u{e9}".repeat(RAW_LIMIT)});
        let text = raw_text(&long);
        assert!(text.len() <= RAW_LIMIT + 8);
        assert!(text.ends_with('\u{2026}'));
    }
}
