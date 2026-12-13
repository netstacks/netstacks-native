//! Pure mapping from the old app's values to this app's (`docs/11` M2-T17).

use std::ops::RangeInclusive;

use nsn_core::{SessionProtocol, TunnelDirection};
use nsn_term::{CliFlavour, TerminalTheme};

/// The session protocol an old `protocol` column names. Anything but `telnet`
/// is SSH, as in the old app.
pub(super) fn protocol(old: &str) -> SessionProtocol {
    if old == "telnet" {
        SessionProtocol::Telnet
    } else {
        SessionProtocol::Ssh
    }
}

/// The built-in theme an old theme name is, or none for a name this app has
/// no theme for. `Err` carries the unknown name.
pub(super) fn theme(old: Option<&str>) -> Result<Option<String>, String> {
    match old.map(str::trim).filter(|name| !name.is_empty()) {
        None => Ok(None),
        Some(name) => TerminalTheme::builtin(name)
            .map(|theme| Some(theme.id))
            .ok_or_else(|| name.to_owned()),
    }
}

/// The stored CLI flavour of an old flavour id: none for Auto and for an id
/// that is not one.
pub(super) fn flavour(old: Option<&str>) -> Option<String> {
    let flavour = CliFlavour::from_id(old.map(str::trim));
    (flavour != CliFlavour::Auto).then(|| flavour.id().to_owned())
}

/// `value` when it lies in `range`; otherwise none, and a line for the report.
pub(super) fn in_range(
    value: Option<i64>,
    range: &RangeInclusive<i64>,
    what: &str,
    owner: &str,
    warnings: &mut Vec<String>,
) -> Option<i64> {
    match value {
        Some(value) if !range.contains(&value) => {
            warnings.push(format!(
                "{owner}: the {what} {value} is outside {} to {}, so it was left unset",
                range.start(),
                range.end()
            ));
            None
        }
        other => other,
    }
}

/// The JSON array of automatic commands, or none when there are none or the
/// old text is not an array of strings.
pub(super) fn commands(old: Option<&str>) -> Option<String> {
    let list = serde_json::from_str::<Vec<String>>(old?).ok()?;
    let list: Vec<String> = list
        .into_iter()
        .map(|command| command.trim_end().to_owned())
        .filter(|command| !command.is_empty())
        .collect();
    if list.is_empty() {
        None
    } else {
        serde_json::to_string(&list).ok()
    }
}

/// One of an old session's port forwards.
#[derive(serde::Deserialize)]
pub(super) struct Forward {
    pub(super) id: Option<String>,
    #[serde(default, rename = "forward_type")]
    pub(super) kind: String,
    pub(super) local_port: Option<i64>,
    pub(super) remote_host: Option<String>,
    pub(super) remote_port: Option<i64>,
    pub(super) bind_address: Option<String>,
    #[serde(default = "enabled")]
    pub(super) enabled: bool,
}

const fn enabled() -> bool {
    true
}

impl Forward {
    pub(super) fn direction(&self) -> Option<TunnelDirection> {
        match self.kind.as_str() {
            "" | "local" => Some(TunnelDirection::Local),
            "remote" => Some(TunnelDirection::Remote),
            "dynamic" => Some(TunnelDirection::Dynamic),
            _ => None,
        }
    }
}

/// The forwards of an old `port_forwards` column; unreadable text has none.
pub(super) fn forwards(old: Option<&str>) -> Vec<Forward> {
    old.and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default()
}

/// The host a snippet that belonged to a session is filtered to: the
/// session's host, as the snippet filter compares it.
pub(super) fn host_filter(host: &str) -> Option<String> {
    let host = host.trim();
    (!host.is_empty()).then(|| host.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocols_themes_and_flavours_map_to_this_apps_ids() {
        assert_eq!(protocol("telnet"), SessionProtocol::Telnet);
        assert_eq!(protocol("ssh"), SessionProtocol::Ssh);
        assert_eq!(protocol("anything"), SessionProtocol::Ssh);
        assert_eq!(theme(Some("dracula")), Ok(Some("dracula".to_owned())));
        assert_eq!(theme(None), Ok(None));
        assert_eq!(theme(Some(" ")), Ok(None));
        assert_eq!(theme(Some("my-theme")), Err("my-theme".to_owned()));
        assert_eq!(flavour(Some("cisco-ios")), Some("cisco-ios".to_owned()));
        assert_eq!(flavour(Some("auto")), None);
        assert_eq!(flavour(Some("made-up")), None);
        assert_eq!(flavour(None), None);
    }

    #[test]
    fn values_outside_their_range_are_dropped_with_a_line() {
        let mut warnings = Vec::new();
        assert_eq!(
            in_range(Some(5), &(1..=10), "x", "S", &mut warnings),
            Some(5)
        );
        assert_eq!(in_range(None, &(1..=10), "x", "S", &mut warnings), None);
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(in_range(Some(50), &(1..=10), "x", "S", &mut warnings), None);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("50"));
    }

    #[test]
    fn commands_and_forwards_read_the_old_json() {
        assert_eq!(
            commands(Some(r#"["show version", " ", "terminal length 0 "]"#)).as_deref(),
            Some(r#"["show version","terminal length 0"]"#)
        );
        assert_eq!(commands(Some("[]")), None);
        assert_eq!(commands(Some("not json")), None);
        assert_eq!(commands(None), None);
        let list = forwards(Some(
            r#"[{"id":"a","forward_type":"dynamic","local_port":1080,"enabled":false},{"forward_type":"local","local_port":1}]"#,
        ));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].direction(), Some(TunnelDirection::Dynamic));
        assert!(!list[0].enabled);
        assert!(list[1].enabled);
        assert!(forwards(Some("{")).is_empty());
        assert_eq!(host_filter(" core "), Some("core".to_owned()));
        assert_eq!(host_filter(" "), None);
    }
}
