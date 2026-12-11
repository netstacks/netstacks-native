//! Serial sessions and port enumeration on `serialport`.
//!
//! The transport owns a dedicated blocking thread per open port (see
//! `docs/01-architecture.md` §5 and §6.4). Opening and closing a port is
//! synchronous and reports typed, UI-safe errors; once open, the port is handed
//! to the caller's thread, which reads and writes it.

#![forbid(unsafe_code)]

mod error;
mod ports;
pub mod tty;

pub use error::SerialError;
pub use ports::available_ports;
pub use tty::{SerialPort, SerialSettings};

use nsn_core::{SerialFlowControl, SerialParity};

/// How long a Send Break holds the line low (`docs/11` M2-T7).
pub const BREAK_HOLD: std::time::Duration = std::time::Duration::from_millis(300);

/// Open `settings`' device and apply them.
///
/// # Errors
/// Returns a typed [`SerialError`] capturing why the port could not be opened.
pub fn open(settings: &SerialSettings) -> Result<SerialPort, SerialError> {
    let device = settings.device.clone();
    let builder = serialport::new(&settings.device, settings.baud_rate)
        .data_bits(match settings.data_bits {
            5 => serialport::DataBits::Five,
            6 => serialport::DataBits::Six,
            7 => serialport::DataBits::Seven,
            8 => serialport::DataBits::Eight,
            other => {
                return Err(SerialError::InvalidSettings {
                    device,
                    field: "data bits".into(),
                    value: other.to_string(),
                });
            }
        })
        .parity(match settings.parity {
            SerialParity::None => serialport::Parity::None,
            SerialParity::Even => serialport::Parity::Even,
            SerialParity::Odd => serialport::Parity::Odd,
        })
        .stop_bits(match settings.stop_bits {
            1 => serialport::StopBits::One,
            2 => serialport::StopBits::Two,
            other => {
                return Err(SerialError::InvalidSettings {
                    device,
                    field: "stop bits".into(),
                    value: other.to_string(),
                });
            }
        })
        .flow_control(match settings.flow_control {
            SerialFlowControl::None => serialport::FlowControl::None,
            SerialFlowControl::Software => serialport::FlowControl::Software,
            SerialFlowControl::Hardware => serialport::FlowControl::Hardware,
        })
        .timeout(settings.read_timeout);
    let port = builder
        .open()
        .map_err(|source| map_open(&source, &device))?;
    Ok(SerialPort { inner: port })
}

/// Classify an `open()` failure into a typed UI-safe error.
fn map_open(source: &serialport::Error, device: &str) -> SerialError {
    match source.kind() {
        serialport::ErrorKind::InvalidInput => SerialError::InvalidSettings {
            device: device.to_owned(),
            field: "device".into(),
            value: device.to_owned(),
        },
        serialport::ErrorKind::NoDevice => SerialError::Busy {
            device: device.to_owned(),
        },
        serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied) => SerialError::Denied {
            device: device.to_owned(),
        },
        serialport::ErrorKind::Unknown | serialport::ErrorKind::Io(_) => SerialError::Unavailable {
            device: device.to_owned(),
            cause: format!("{source}"),
        },
    }
}
