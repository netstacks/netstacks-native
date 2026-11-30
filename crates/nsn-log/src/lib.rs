//! Application logging: a rotating file, and macros that cannot name a secret.
//!
//! Every event and span in this workspace goes through the macros here
//! ([`info!`], [`warn!`], [`debug!`], [`error!`], [`span!`]). Each field is
//! written `name = value`, `name = %value` (display) or `name = ?value`
//! (debug), followed by a message literal. The macro turns every field name into
//! a [`LogField`], whose constructor is a `const fn` that panics for a name
//! containing `password`, `secret`, `token`, `key`, `passphrase`, `cookie` or
//! `authorization`, so such a field is a compile error rather than a runtime
//! filter (`docs/03` §3). Only this crate depends on `tracing` (a test checks every
//! manifest), so no other crate can call `tracing`'s own macros and bypass it.
//!
//! Spans and events carry ids and codes: session id, endpoint, correlation id.
//! Message text is a literal, never a format string over user data.
//!
//! ```
//! let session = "s-1";
//! nsn_log::info!(session = %session, endpoint = "device:22", "session open");
//! ```
//!
//! A field whose name looks like a secret does not compile:
//!
//! ```compile_fail
//! let value = "hunter2";
//! nsn_log::info!(password = %value, "logging in");
//! ```
//!
//! Neither does one that merely contains such a word, nor a name built by hand:
//!
//! ```compile_fail
//! let value = "x";
//! nsn_log::warn!(session_key = %value, "rotated");
//! ```
//!
//! ```compile_fail
//! const BAD: nsn_log::LogField = nsn_log::LogField::new("Authorization");
//! ```
//!
//! The same constructor accepts the names this workspace uses:
//!
//! ```
//! const GOOD: nsn_log::LogField = nsn_log::LogField::new("correlation_id");
//! assert_eq!(GOOD.name(), "correlation_id");
//! ```

#![forbid(unsafe_code)]

use std::path::Path;

use thiserror::Error;
use tracing::Level;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{InitError, Rotation};

#[doc(hidden)]
pub use tracing as __tracing;
pub use tracing::Instrument;

/// Daily log files kept before the oldest is deleted.
pub const KEPT_LOG_FILES: usize = 14;

/// File name prefix of the rotating log, followed by the date and `.log`.
pub const LOG_FILE_PREFIX: &str = "netstacks";

/// Substrings that mark a field name as secret-looking, matched ignoring case.
const FORBIDDEN: [&str; 7] = [
    "password",
    "secret",
    "token",
    "key",
    "passphrase",
    "cookie",
    "authorization",
];

/// Whether `name` contains one of the forbidden words, ignoring ASCII case.
#[must_use]
pub const fn is_forbidden(name: &str) -> bool {
    let name = name.as_bytes();
    let mut word = 0;
    while word < FORBIDDEN.len() {
        let needle = FORBIDDEN[word].as_bytes();
        let mut start = 0;
        while start + needle.len() <= name.len() {
            let mut offset = 0;
            while offset < needle.len()
                && name[start + offset].to_ascii_lowercase() == needle[offset]
            {
                offset += 1;
            }
            if offset == needle.len() {
                return true;
            }
            start += 1;
        }
        word += 1;
    }
    false
}

/// The name of a log field that is known not to look like a secret.
///
/// The only constructor is a `const fn` that panics for a forbidden name. Used
/// in a `const` context, as the logging macros do, that panic is a compile error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogField(&'static str);

impl LogField {
    /// A field named `name`.
    ///
    /// # Panics
    /// Panics when `name` contains `password`, `secret`, `token`, `key`,
    /// `passphrase`, `cookie` or `authorization` in any case. In a `const`
    /// context this fails the build.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        assert!(
            !is_forbidden(name),
            "a log field name must not look like a secret (docs/03 section 3)"
        );
        Self(name)
    }

    /// The field name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.0
    }
}

/// Shared expansion of the event and span macros. Not public API.
#[doc(hidden)]
#[macro_export]
macro_rules! __log {
    (@munch $kind:ident $level:ident [$($name:ident)*] [$($acc:tt)*] $message:literal) => {{
        $( const _: $crate::LogField = $crate::LogField::new(::core::stringify!($name)); )*
        $crate::__log!(@emit $kind $level [$($acc)*] $message)
    }};
    (@munch $kind:ident $level:ident [$($name:ident)*] [$($acc:tt)*]
        $field:ident = % $value:expr, $($rest:tt)*) => {
        $crate::__log!(@munch $kind $level [$($name)* $field] [$($acc)* $field = % $value,] $($rest)*)
    };
    (@munch $kind:ident $level:ident [$($name:ident)*] [$($acc:tt)*]
        $field:ident = ? $value:expr, $($rest:tt)*) => {
        $crate::__log!(@munch $kind $level [$($name)* $field] [$($acc)* $field = ? $value,] $($rest)*)
    };
    (@munch $kind:ident $level:ident [$($name:ident)*] [$($acc:tt)*]
        $field:ident = $value:expr, $($rest:tt)*) => {
        $crate::__log!(@munch $kind $level [$($name)* $field] [$($acc)* $field = $value,] $($rest)*)
    };
    (@emit event $level:ident [$($acc:tt)*] $message:literal) => {{
        $crate::__tracing::event!($crate::__tracing::Level::$level, $($acc)* $message);
    }};
    (@emit span $level:ident [$($acc:tt)*] $message:literal) => {{
        $crate::__tracing::span!($crate::__tracing::Level::$level, $message, $($acc)*)
    }};
}

/// Log at `DEBUG`: `debug!(session = %id, "message")`.
#[macro_export]
macro_rules! debug {
    ($($tokens:tt)+) => { $crate::__log!(@munch event DEBUG [] [] $($tokens)+) };
}

/// Log at `INFO`: `info!(session = %id, endpoint = %endpoint, "message")`.
#[macro_export]
macro_rules! info {
    ($($tokens:tt)+) => { $crate::__log!(@munch event INFO [] [] $($tokens)+) };
}

/// Log at `WARN`: `warn!(code = code, correlation_id = %id, "message")`.
#[macro_export]
macro_rules! warn {
    ($($tokens:tt)+) => { $crate::__log!(@munch event WARN [] [] $($tokens)+) };
}

/// Log at `ERROR`: `error!(correlation_id = %id, "message")`.
#[macro_export]
macro_rules! error {
    ($($tokens:tt)+) => { $crate::__log!(@munch event ERROR [] [] $($tokens)+) };
}

/// An `INFO` span carrying ids only: `span!(session = %id, "ssh_session")`.
///
/// The last token is the span's name. Attach it with [`Instrument`].
#[macro_export]
macro_rules! span {
    ($($tokens:tt)+) => { $crate::__log!(@munch span INFO [] [] $($tokens)+) };
}

/// Why file logging could not start.
#[derive(Debug, Error)]
pub enum LogError {
    /// The log directory or file could not be created.
    #[error("the log directory could not be opened")]
    Directory,
    /// A global subscriber was already installed in this process.
    #[error("logging was already started")]
    AlreadyStarted,
}

impl From<InitError> for LogError {
    fn from(_: InitError) -> Self {
        Self::Directory
    }
}

/// Keeps the log writer's thread alive. Dropping it flushes pending lines.
#[must_use = "dropping the guard stops logging and flushes the file"]
pub struct LogGuard {
    _worker: WorkerGuard,
}

/// Start logging at `INFO` to a daily-rotating file in `directory`.
///
/// Files are named `netstacks.<date>.log`; [`KEPT_LOG_FILES`] are kept. The
/// directory is created when missing. Writing happens on a background thread, so
/// logging never blocks a session or the UI.
///
/// # Errors
/// Fails when the directory cannot be created or when a global subscriber is
/// already installed.
pub fn init(directory: &Path) -> Result<LogGuard, LogError> {
    std::fs::create_dir_all(directory).map_err(|_| LogError::Directory)?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix("log")
        .max_log_files(KEPT_LOG_FILES)
        .build(directory)?;
    let (writer, worker) = tracing_appender::non_blocking(appender);
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(Level::INFO)
        .with_ansi(false)
        .with_writer(writer)
        .finish();
    tracing::subscriber::set_global_default(subscriber).map_err(|_| LogError::AlreadyStarted)?;
    Ok(LogGuard { _worker: worker })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_words_match_anywhere_in_any_case() {
        for name in [
            "password",
            "Password",
            "db_password_hash",
            "secret",
            "client_secret",
            "token",
            "access_token",
            "key",
            "api_key",
            "keychain",
            "passphrase",
            "cookie",
            "Set_Cookie",
            "authorization",
            "AUTHORIZATION_header",
        ] {
            assert!(is_forbidden(name), "{name} should be forbidden");
        }
    }

    #[test]
    fn the_names_the_workspace_logs_are_allowed() {
        for name in [
            "session",
            "endpoint",
            "correlation_id",
            "code",
            "method",
            "operation",
            "error",
            "",
            "ke",
        ] {
            assert!(!is_forbidden(name), "{name} should be allowed");
        }
    }

    #[test]
    #[should_panic(expected = "must not look like a secret")]
    fn a_forbidden_name_panics_at_runtime_too() {
        let _ = LogField::new("passphrase");
    }

    #[test]
    fn spans_and_events_accept_every_value_form() {
        let id = 7;
        let _span = span!(session = %id, endpoint = ?"device", count = 3, "unit_test");
        warn!(session = %id, code = "x", "unit test event");
    }

    #[test]
    fn the_rotating_file_receives_info_and_not_debug() {
        let directory = std::env::temp_dir().join(format!("nsn-log-test-{}", std::process::id()));
        let guard = init(&directory).expect("logging starts");
        assert!(matches!(init(&directory), Err(LogError::AlreadyStarted)));
        info!(session = "s-1", "visible line");
        debug!(session = "s-1", "hidden line");
        drop(guard);
        let mut text = String::new();
        for entry in std::fs::read_dir(&directory).expect("log directory") {
            let path = entry.expect("entry").path();
            let name = path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            assert!(
                name.starts_with(LOG_FILE_PREFIX)
                    && path.extension().is_some_and(|ext| ext == "log")
            );
            text.push_str(&std::fs::read_to_string(path).expect("log file"));
        }
        let _ = std::fs::remove_dir_all(&directory);
        assert!(text.contains("visible line") && text.contains("session=\"s-1\""));
        assert!(!text.contains("hidden line"));
    }
}
