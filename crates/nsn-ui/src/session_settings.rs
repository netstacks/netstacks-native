//! How a session's terminal and connection values are resolved (`docs/01` §3).
//!
//! A value the session sets wins; else the value of its credential profile;
//! else the application setting. The inheritance is live: a profile or setting
//! change reaches every session that did not set its own. The session and
//! profile forms show the inherited value as "Default (from Staging: 10 000)".

use nsn_core::{CredentialProfile, SavedSession};

use crate::settings::{Settings, keys};

/// Where a resolved value came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    /// The saved session set it.
    Session,
    /// The session's credential profile set it.
    Profile,
    /// The application setting.
    Application,
}

/// A value and the level that supplied it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resolved<T> {
    /// The value in force.
    pub value: T,
    /// The level that supplied it.
    pub origin: Origin,
}

/// `session`, else `profile`, else `application`.
#[must_use]
pub fn resolve<T: Clone>(session: Option<&T>, profile: Option<&T>, application: &T) -> Resolved<T> {
    if let Some(value) = session {
        Resolved {
            value: value.clone(),
            origin: Origin::Session,
        }
    } else if let Some(value) = profile {
        Resolved {
            value: value.clone(),
            origin: Origin::Profile,
        }
    } else {
        Resolved {
            value: application.clone(),
            origin: Origin::Application,
        }
    }
}

/// The application settings a session falls back to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Application {
    /// Scrollback lines.
    pub scrollback_lines: i64,
    /// The font family, empty for the skin's own.
    pub font_family: String,
    /// The font size in points.
    pub font_size: i64,
    /// The terminal theme id, empty for the application's colours.
    pub theme_id: String,
    /// SSH keepalive seconds, `0` for none.
    pub keepalive_seconds: i64,
    /// SSH connection timeout in seconds.
    pub connect_timeout_seconds: i64,
}

impl Application {
    /// The values of `settings`, each the declared default when nothing readable is stored.
    #[must_use]
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            scrollback_lines: settings.number(keys::SCROLLBACK),
            font_family: settings.text(keys::FONT_FAMILY),
            font_size: settings.number(keys::FONT_SIZE),
            theme_id: settings.text(keys::TERMINAL_THEME),
            keepalive_seconds: settings.number(keys::SSH_KEEPALIVE),
            connect_timeout_seconds: settings.number(keys::SSH_CONNECT_TIMEOUT),
        }
    }
}

/// What a session's tab uses, each value with where it came from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Effective {
    /// Scrollback lines.
    pub scrollback_lines: Resolved<i64>,
    /// The font family, empty for the skin's own.
    pub font_family: Resolved<String>,
    /// The font size in points.
    pub font_size: Resolved<i64>,
    /// The terminal theme id, empty for the application's colours.
    pub theme_id: Resolved<String>,
    /// SSH keepalive seconds, `0` for none.
    pub keepalive_seconds: Resolved<i64>,
    /// Seconds between reconnection attempts, 1 to 60.
    pub reconnect_delay: Resolved<i64>,
    /// Whether typed input is also shown in the terminal.
    pub local_echo: bool,
    /// Whether a lost transport reconnects by itself.
    pub auto_reconnect: bool,
}

/// The values `session` resolves to under `profile` and `application`.
#[must_use]
pub fn effective(
    session: &SavedSession,
    profile: Option<&CredentialProfile>,
    application: &Application,
) -> Effective {
    let inherited = profile.map(|profile| &profile.settings);
    Effective {
        scrollback_lines: resolve(
            session.scrollback_lines.as_ref(),
            inherited.and_then(|settings| settings.scrollback_lines.as_ref()),
            &application.scrollback_lines,
        ),
        font_family: resolve(
            session.font_family.as_ref(),
            inherited.and_then(|settings| settings.font_family.as_ref()),
            &application.font_family,
        ),
        font_size: resolve(
            session.font_size.as_ref(),
            inherited.and_then(|settings| settings.font_size.as_ref()),
            &application.font_size,
        ),
        theme_id: resolve(
            session.terminal_theme_id.as_ref(),
            inherited.and_then(|settings| settings.terminal_theme_id.as_ref()),
            &application.theme_id,
        ),
        keepalive_seconds: resolve(
            session.keepalive_seconds.as_ref(),
            inherited.and_then(|settings| settings.keepalive_seconds.as_ref()),
            &application.keepalive_seconds,
        ),
        reconnect_delay: resolve(
            session.reconnect_delay.as_ref(),
            inherited.and_then(|settings| settings.reconnect_delay.as_ref()),
            &DEFAULT_RECONNECT_DELAY,
        ),
        local_echo: session.local_echo || inherited.is_some_and(|settings| settings.local_echo),
        auto_reconnect: session.auto_reconnect
            || inherited.is_some_and(|settings| settings.auto_reconnect),
    }
}

/// The picker or field text for an unset value: "Default (from Staging: 10 000)".
///
/// `inherited` is what the session would use now; `profile_name` names the
/// profile when it supplies the value.
#[must_use]
pub fn default_label<T>(inherited: &Resolved<T>, profile_name: &str, shown: &str) -> String {
    match inherited.origin {
        Origin::Profile => format!("Default (from {profile_name}: {shown})"),
        Origin::Application | Origin::Session => format!("Default (from Settings: {shown})"),
    }
}

/// `10000` as `10 000`.
#[must_use]
pub fn group_digits(number: i64) -> String {
    let digits = number.unsigned_abs().to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(' ');
        }
        grouped.push(digit);
    }
    if number < 0 {
        grouped.insert(0, '-');
    }
    grouped
}

/// The commands of a stored JSON array, or none when it is absent or unreadable.
#[must_use]
pub fn parse_auto_commands(stored: Option<&str>) -> Vec<String> {
    stored
        .and_then(|json| serde_json::from_str::<Vec<String>>(json).ok())
        .unwrap_or_default()
}

/// The JSON array to store for `commands`, or none for an empty list.
#[must_use]
pub fn encode_auto_commands(commands: &[String]) -> Option<String> {
    if commands.is_empty() {
        return None;
    }
    serde_json::to_string(commands).ok()
}

/// The commands a session sends after connecting: its own list, else its
/// profile's.
#[must_use]
pub fn auto_commands(session: &SavedSession, profile: Option<&CredentialProfile>) -> Vec<String> {
    let own = parse_auto_commands(session.auto_commands.as_deref());
    if own.is_empty() {
        parse_auto_commands(profile.and_then(|profile| profile.auto_commands.as_deref()))
    } else {
        own
    }
}

/// Whether typed input is also shown in the terminal: the session's own
/// switch, or its credential profile's.
#[must_use]
pub fn local_echo(session: &SavedSession, profile: Option<&CredentialProfile>) -> bool {
    session.local_echo || profile.is_some_and(|profile| profile.settings.local_echo)
}

/// Seconds a tab waits between reconnection attempts when nothing sets it:
/// the old app's default (`docs/00` §16.15, Profiles).
pub const DEFAULT_RECONNECT_DELAY: i64 = 5;

/// The delay a tab waits between reconnection attempts: the session's own,
/// else its credential profile's, else [`DEFAULT_RECONNECT_DELAY`].
#[must_use]
pub fn reconnect_delay(session: &SavedSession, profile: Option<&CredentialProfile>) -> i64 {
    resolve(
        session.reconnect_delay.as_ref(),
        profile.and_then(|profile| profile.settings.reconnect_delay.as_ref()),
        &DEFAULT_RECONNECT_DELAY,
    )
    .value
}

/// Whether a lost transport reconnects by itself: the session's own switch, or
/// its credential profile's.
#[must_use]
pub fn auto_reconnect(session: &SavedSession, profile: Option<&CredentialProfile>) -> bool {
    session.auto_reconnect || profile.is_some_and(|profile| profile.settings.auto_reconnect)
}

/// What a local echo shows of `typed`: printable text as it is, Enter as a new
/// line, Backspace as an erase, and nothing for a key that moves the cursor or
/// sends a control (an arrow key, an escape sequence, Tab).
#[must_use]
pub fn local_echo_bytes(typed: &[u8]) -> Vec<u8> {
    let mut echo = Vec::with_capacity(typed.len());
    let mut bytes = typed.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        match byte {
            0x1b => {
                // An escape sequence: `ESC [` parameters then a final byte, `ESC O x`,
                // or `ESC` and one more byte.
                match bytes.next() {
                    Some(b'[') => {
                        for next in bytes.by_ref() {
                            if (0x40..=0x7e).contains(&next) {
                                break;
                            }
                        }
                    }
                    Some(b'O') => {
                        bytes.next();
                    }
                    Some(_) | None => {}
                }
            }
            b'\r' => echo.extend_from_slice(b"\r\n"),
            0x08 | 0x7f => echo.extend_from_slice(b"\x08 \x08"),
            0x20..=0x7e | 0x80..=0xff => echo.push(byte),
            _ => {}
        }
    }
    echo
}

/// Whether `line` ends in a prompt: `>`, `#`, `$` or `%` once trailing space goes.
#[must_use]
pub fn ends_in_prompt(line: &str) -> bool {
    line.trim_end()
        .chars()
        .last()
        .is_some_and(|last| matches!(last, '>' | '#' | '$' | '%'))
}

/// The text each unset field of the session and profile forms shows, naming the
/// level that fills it: "Default (from Staging: 10 000)".
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Labels {
    /// The port.
    pub port: String,
    /// The SSH keepalive.
    pub keepalive: String,
    /// The connection timeout.
    pub connect_timeout: String,
    /// The scrollback.
    pub scrollback: String,
    /// The terminal theme.
    pub theme: String,
    /// The font family.
    pub font_family: String,
    /// The font size.
    pub font_size: String,
    /// The reconnect delay.
    pub reconnect_delay: String,
}

/// What an empty field falls back to when the session names `profile` (or
/// none) and the application settings are `application`.
#[must_use]
pub fn labels(profile: Option<&CredentialProfile>, application: &Application) -> Labels {
    let inherited = profile.map(|profile| &profile.settings);
    let name = profile.map_or("", |profile| profile.name.as_str());
    let number = |own: Option<&i64>, app: i64, show: fn(i64) -> String| {
        let resolved = resolve(None, own, &app);
        default_label(&resolved, name, &show(resolved.value))
    };
    let text = |own: Option<&String>, app: &String, show: fn(&str) -> String| {
        let resolved = resolve(None, own, app);
        default_label(&resolved, name, &show(&resolved.value))
    };
    Labels {
        port: number(
            inherited.and_then(|settings| settings.default_port.as_ref()),
            22,
            |port| port.to_string(),
        ),
        keepalive: number(
            inherited.and_then(|settings| settings.keepalive_seconds.as_ref()),
            application.keepalive_seconds,
            seconds,
        ),
        connect_timeout: number(
            inherited.and_then(|settings| settings.connect_timeout_seconds.as_ref()),
            application.connect_timeout_seconds,
            seconds,
        ),
        scrollback: number(
            inherited.and_then(|settings| settings.scrollback_lines.as_ref()),
            application.scrollback_lines,
            group_digits,
        ),
        theme: text(
            inherited.and_then(|settings| settings.terminal_theme_id.as_ref()),
            &application.theme_id,
            theme_name,
        ),
        font_family: text(
            inherited.and_then(|settings| settings.font_family.as_ref()),
            &application.font_family,
            |family| {
                if family.is_empty() {
                    "system default".to_owned()
                } else {
                    family.to_owned()
                }
            },
        ),
        font_size: number(
            inherited.and_then(|settings| settings.font_size.as_ref()),
            application.font_size,
            |size| size.to_string(),
        ),
        reconnect_delay: number(
            inherited.and_then(|settings| settings.reconnect_delay.as_ref()),
            DEFAULT_RECONNECT_DELAY,
            seconds,
        ),
    }
}

fn seconds(seconds: i64) -> String {
    if seconds == 0 {
        "off".to_owned()
    } else {
        format!("{seconds} s")
    }
}

fn theme_name(id: &str) -> String {
    nsn_term::TerminalTheme::builtin(id).map_or_else(
        || "the application's colours".to_owned(),
        |theme| theme.name,
    )
}

/// How many bytes of output are examined for a prompt before the auto commands
/// are given up on.
pub const PROMPT_WINDOW_BYTES: u64 = 8 * 1024;

#[cfg(test)]
mod tests;
