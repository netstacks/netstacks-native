//! Where the serial ports live, as the pickers see them (`docs/11` M2-T7).
//!
//! The UI never blocks on enumeration. Each call starts the work on the runtime
//! and returns a [`SourceReply`] the caller awaits on the GPUI foreground.
//! Production uses the local backend over `nsn-serial`; tests use a fake.

use nsn_backend::AppCore;
use nsn_core::{BackendIdentity, SerialPortInfo};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The serial-port operations the session and quick-connect forms use.
pub trait SerialPortSource {
    /// Every port the platform reports now. The picker refreshes on open.
    fn list(&self) -> SourceReply<Vec<SerialPortInfo>>;
}

/// The local backend's port list, run on the application runtime.
pub struct BackendSerialPortSource {
    runtime: Handle,
}

impl BackendSerialPortSource {
    /// A source for the local backend of `core`, or `None` without one.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        core.backend(&BackendIdentity::Local)?;
        Some(Self {
            runtime: core.runtime().clone(),
        })
    }
}

impl SerialPortSource for BackendSerialPortSource {
    fn list(&self) -> SourceReply<Vec<SerialPortInfo>> {
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = nsn_serial::available_ports().map_err(|error| {
                use nsn_core::UserFacing;
                SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
            });
            let _ = reply.send(outcome);
        });
        receiver
    }
}

/// A source that answers with a fixed list, for tests and the gallery.
pub struct FakeSerialPortSource {
    ports: Vec<SerialPortInfo>,
}

impl FakeSerialPortSource {
    /// A source returning `ports` on every read.
    #[must_use]
    pub fn new(ports: Vec<SerialPortInfo>) -> Self {
        Self { ports }
    }

    /// A source with two representative console adapters.
    #[must_use]
    pub fn seeded() -> Self {
        Self::new(Self::seeded_list())
    }

    /// Two representative console adapters.
    #[must_use]
    pub fn seeded_list() -> Vec<SerialPortInfo> {
        vec![
            SerialPortInfo {
                port_name: "/dev/ttyUSB0".into(),
                usb: Some(nsn_core::UsbPortInfo {
                    vendor_id: Some(0x0403),
                    product_id: Some(0x6001),
                    manufacturer: Some("Future Technology Devices".into()),
                    product: Some("USB Serial Converter".into()),
                    serial_number: Some("FT7SEABC".into()),
                }),
            },
            SerialPortInfo {
                port_name: "/dev/ttyUSB1".into(),
                usb: None,
            },
        ]
    }
}

impl SerialPortSource for FakeSerialPortSource {
    fn list(&self) -> SourceReply<Vec<SerialPortInfo>> {
        let (reply, receiver) = oneshot::channel();
        let _ = reply.send(Ok(self.ports.clone()));
        receiver
    }
}
