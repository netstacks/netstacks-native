//! Typed serial errors as the UI can present them (`docs/11` M2-T7).

use nsn_core::{Acted, NextAction, UserFacing};
use thiserror::Error;

/// A serial-port failure safe to show without exposing details.
///
/// Only the device name and, for an internal failure, a support string are
/// carried; nothing else is retained.
#[derive(Debug, Error)]
pub enum SerialError {
    /// The device exists but another session or process holds it.
    #[error("the serial port {device} is in use")]
    Busy {
        /// UI-safe device name.
        device: String,
    },
    /// The operating system refused to open it, usually a permission problem.
    #[error("the serial port {device} could not be opened")]
    Denied {
        /// UI-safe device name.
        device: String,
    },
    /// The device disconnected while a session was running.
    #[error("the serial port {device} disconnected")]
    Disconnected {
        /// UI-safe device name.
        device: String,
    },
    /// A setting is outside the supported range and was not applied.
    #[error("the {field} value {value} is not supported for {device}")]
    InvalidSettings {
        /// UI-safe device name.
        device: String,
        /// The field that was out of range.
        field: String,
        /// The rejected value, as a display string.
        value: String,
    },
    /// An error that carries no untrusted detail, only a support correlation id.
    #[error("a serial operation on {device} failed")]
    Unavailable {
        /// UI-safe device name.
        device: String,
        /// The underlying error, formatted for the log only.
        cause: String,
    },
}

impl UserFacing for SerialError {
    fn title(&self) -> &'static str {
        match self {
            Self::Busy { .. } => "Serial port in use",
            Self::Denied { .. } => "Access to the serial port denied",
            Self::Disconnected { .. } => "Serial port disconnected",
            Self::InvalidSettings { .. } => "Unsupported serial setting",
            Self::Unavailable { .. } => "Serial session failed",
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::Busy { device } => {
                format!(
                    "The serial port {device} is already in use. Close the other session using it and try again."
                )
            }
            Self::Denied { device } => {
                format!(
                    "The operating system would not open {device}. On Linux, add your user to the `dialout` group and sign out and back in."
                )
            }
            Self::Disconnected { device } => {
                format!(
                    "The port {device} disconnected. Check the cable and the device before reconnecting."
                )
            }
            Self::InvalidSettings {
                device,
                field,
                value,
            } => {
                format!("Cannot open {device} with {field} {value}. Choose a supported value.")
            }
            Self::Unavailable { device, .. } => {
                format!("A serial session on {device} failed. See the log for details.")
            }
        }
    }

    fn acted(&self) -> Acted {
        match self {
            Self::Disconnected { .. } => Acted::Partial,
            _ => Acted::Nothing,
        }
    }

    fn next(&self) -> Option<NextAction> {
        match self {
            Self::Busy { .. }
            | Self::Denied { .. }
            | Self::Disconnected { .. }
            | Self::Unavailable { .. } => Some(NextAction::Retry),
            Self::InvalidSettings { .. } => None,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::Busy { .. } => "serial.open.busy",
            Self::Denied { .. } => "serial.open.denied",
            Self::Disconnected { .. } => "serial.disconnected",
            Self::InvalidSettings { .. } => "serial.settings.invalid",
            Self::Unavailable { .. } => "serial.open.unavailable",
        }
    }
}

impl From<SerialError> for nsn_core::ConnectError {
    fn from(error: SerialError) -> Self {
        match error {
            SerialError::Busy { device }
            | SerialError::Denied { device }
            | SerialError::Disconnected { device }
            | SerialError::Unavailable { device, .. } => Self::Unreachable { target: device },
            SerialError::InvalidSettings { device, .. } => Self::InvalidTarget { target: device },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANARY: &str = "serial-error-canary-7a1e";

    #[test]
    fn every_variant_has_safe_detail_and_a_stable_code() {
        for error in [
            SerialError::Busy {
                device: "/dev/ttyUSB0".into(),
            },
            SerialError::Denied {
                device: "/dev/ttyUSB0".into(),
            },
            SerialError::Disconnected {
                device: "/dev/ttyUSB0".into(),
            },
            SerialError::InvalidSettings {
                device: "/dev/ttyUSB0".into(),
                field: "data bits".into(),
                value: "9".into(),
            },
            SerialError::Unavailable {
                device: "/dev/ttyUSB0".into(),
                cause: CANARY.into(),
            },
        ] {
            let title = error.title();
            let detail = error.detail();
            let code = error.code();
            assert_ne!(title, "", "a title names the failure");
            assert_ne!(detail, "", "a detail explains it");
            assert_ne!(code, "", "a code identifies it");
            assert!(!detail.contains(CANARY), "detail must not leak internals");
            assert!(!format!("{error}").contains(CANARY));
        }
    }

    #[test]
    fn codes_are_the_typed_ones_the_packet_names() {
        assert_eq!(
            SerialError::Busy { device: "p".into() }.code(),
            "serial.open.busy"
        );
        assert_eq!(
            SerialError::Denied { device: "p".into() }.code(),
            "serial.open.denied"
        );
        assert_eq!(
            SerialError::Disconnected { device: "p".into() }.code(),
            "serial.disconnected"
        );
    }
}
