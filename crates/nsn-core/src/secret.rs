//! Secret values with explicit exposure and redacted formatting.

use std::fmt;

use secrecy::{ExposeSecret, SecretBox};
use zeroize::Zeroize;

/// A zeroizing secret whose `Debug` and `Display` output never reveals its value.
///
/// Constructing, cloning, serializing, or logging this type does not expose the
/// underlying value. Runtime code must call [`Secret::expose_secret`] explicitly
/// at the narrow boundary where the value is required.
pub struct Secret<T: Zeroize> {
    inner: SecretBox<T>,
}

impl<T: Zeroize> Secret<T> {
    /// Wrap a secret value. The wrapped allocation is zeroized on drop.
    #[must_use]
    pub fn new(value: T) -> Self {
        Self {
            inner: SecretBox::new(Box::new(value)),
        }
    }

    /// Expose the value to runtime code that needs it.
    ///
    /// Do not pass the returned reference to UI code, formatters, or log fields.
    #[must_use]
    pub fn expose_secret(&self) -> &T {
        self.inner.expose_secret()
    }
}

impl<T: Zeroize> From<T> for Secret<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T: Zeroize> fmt::Debug for Secret<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[REDACTED]")
    }
}

impl<T: Zeroize> fmt::Display for Secret<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[REDACTED]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANARY: &str = "nsn-secret-canary-7f38d3";

    #[test]
    fn debug_and_display_are_redacted_without_hiding_explicit_access() {
        let secret = Secret::new(CANARY.to_owned());
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert_eq!(secret.expose_secret(), CANARY);
        assert!(!format!("{secret:?}").contains(CANARY));
        assert!(!format!("{secret}").contains(CANARY));
    }

    #[test]
    fn byte_secrets_are_also_redacted() {
        let secret = Secret::new(CANARY.as_bytes().to_vec());
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(secret.expose_secret(), CANARY.as_bytes());
    }
}
