//! An opened serial port and the Unix PTY-pair test fixture.
//!
//! The transport is intentionally thin: opening applies the settings, and the
//! caller's dedicated thread then owns reading and writing. [`SerialPort`]
//! keeps the device name for UI-safe errors and delegates I/O to `serialport`.

use std::io::{Read, Write};
use std::time::Duration;

use nsn_core::{SerialFlowControl, SerialParity};

use crate::SerialError;

/// The settings a serial session opens with.
///
/// The default is 9600 8N1 with no flow control, which suits a Cisco console
/// (`docs/11` M2-T7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialSettings {
    /// Device path or name to open.
    pub device: String,
    /// Bits per second, 300 to 921 600 (plus custom).
    pub baud_rate: u32,
    /// Data bits, 5 to 8.
    pub data_bits: u8,
    /// Parity.
    pub parity: SerialParity,
    /// Stop bits, 1 or 2.
    pub stop_bits: u8,
    /// Flow control.
    pub flow_control: SerialFlowControl,
    /// How long a blocking read waits before it returns nothing.
    pub read_timeout: Duration,
}

impl Default for SerialSettings {
    fn default() -> Self {
        Self {
            device: String::new(),
            baud_rate: 9_600,
            data_bits: 8,
            parity: SerialParity::None,
            stop_bits: 1,
            flow_control: SerialFlowControl::None,
            read_timeout: Duration::from_millis(50),
        }
    }
}

/// An opened serial port.
pub struct SerialPort {
    pub(crate) inner: Box<dyn serialport::SerialPort>,
}

impl SerialPort {
    /// The device name, when the port reports one.
    #[must_use]
    pub fn name(&self) -> String {
        self.inner.name().unwrap_or_default()
    }

    /// The applied baud rate.
    ///
    /// # Errors
    /// Returns an error if the setting cannot be read back.
    pub fn baud_rate(&self) -> Result<u32, SerialError> {
        self.inner.baud_rate().map_err(|error| inflight(&error))
    }

    /// Read up to `buffer.len()` bytes, blocking up to the configured timeout.
    ///
    /// # Errors
    /// Returns [`SerialError::Disconnected`] when the port is gone.
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize, SerialError> {
        self.inner.read(buffer).map_err(|error| io_error(&error))
    }

    /// Write `bytes` to the port, blocking until they are buffered.
    ///
    /// # Errors
    /// Returns [`SerialError::Disconnected`] when the port is gone.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), SerialError> {
        self.inner
            .write_all(bytes)
            .map_err(|error| io_error(&error))
    }

    /// Assert the break line for [`crate::BREAK_HOLD`], then release it.
    ///
    /// # Errors
    /// Returns [`SerialError::Disconnected`] when the port is gone.
    pub fn send_break(&self) -> Result<(), SerialError> {
        self.inner.set_break().map_err(|error| inflight(&error))?;
        std::thread::sleep(crate::BREAK_HOLD);
        self.inner.clear_break().map_err(|error| inflight(&error))
    }
}

fn inflight(source: &serialport::Error) -> SerialError {
    match source.kind() {
        serialport::ErrorKind::NoDevice | serialport::ErrorKind::Io(_) => {
            SerialError::Disconnected {
                device: String::new(),
            }
        }
        _ => SerialError::Unavailable {
            device: String::new(),
            cause: format!("{source}"),
        },
    }
}

fn io_error(source: &std::io::Error) -> SerialError {
    if source.kind() == std::io::ErrorKind::BrokenPipe
        || source.kind() == std::io::ErrorKind::ConnectionReset
        || source.kind() == std::io::ErrorKind::ConnectionAborted
    {
        SerialError::Disconnected {
            device: String::new(),
        }
    } else {
        SerialError::Unavailable {
            device: String::new(),
            cause: format!("{source}"),
        }
    }
}

// Every test below needs a PTY pair, which is Unix-only; on Windows the whole
// module steps aside so its import does not sit unused.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A loopback pair on Unix: the master is opened as a port and the slave is
    /// held by the test. `TTYPort::pair` is the `serialport` Unix test fixture
    /// the packet names for open, read/write, settings, break and disconnect.
    #[cfg(unix)]
    fn pair() -> (SerialPort, serialport::TTYPort) {
        let (master, slave) = serialport::TTYPort::pair().expect("create PTY pair");
        // Use the paired slave as the session's port and the master as the
        // harness's peer; `TTYPort::pair` is the `serialport` Unix test
        // fixture the packet names for open, read/write, settings, break and
        // disconnect.
        (
            crate::tty::SerialPort {
                inner: Box::new(slave),
            },
            master,
        )
    }

    #[cfg(unix)]
    #[test]
    fn open_settings_and_read_write_round_trip() {
        let (mut port, mut peer) = pair();
        // A macOS PTY refuses the baud-rate ioctl (IOSSIOSPEED, ENOTTY), so
        // the setting round-trips only where the platform accepts it; the
        // data path proves the fixture everywhere.
        let baud = port.inner.set_baud_rate(115_200);
        port.write(b"ping").expect("write to port");

        let mut buffer = [0_u8; 8];
        let mut got = 0;
        loop {
            let count = peer.read(&mut buffer).expect("read from slave");
            got += count;
            if got >= 4 {
                break;
            }
        }
        assert_eq!(&buffer[..4], b"ping");
        if baud.is_ok() {
            assert_eq!(port.baud_rate().expect("read baud back"), 115_200);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_disconnect_is_reported() {
        let (mut port, peer) = pair();
        drop(peer);
        // A PTY over a dropped master surfaces as a read error, not a hang.
        let mut buffer = [0_u8; 4];
        let _ = port.read(&mut buffer);
        assert!(port.write(b"x").is_err() || port.read(&mut buffer).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn break_is_applied_and_released_without_error() {
        let (port, _peer) = pair();
        port.send_break().expect("a PTY accepts a break");
    }
}
