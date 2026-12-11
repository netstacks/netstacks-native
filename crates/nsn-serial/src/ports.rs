//! Serial port enumeration with USB details (`docs/11` M2-T7).

use nsn_core::{SerialPortInfo, UsbPortInfo};

use crate::SerialError;

/// Every serial port the platform reports.
///
/// # Errors
/// Returns a structured error when the platform cannot enumerate ports.
pub fn available_ports() -> Result<Vec<SerialPortInfo>, SerialError> {
    let ports = serialport::available_ports().map_err(|source| SerialError::Unavailable {
        device: "the port list".into(),
        cause: format!("{source}"),
    })?;
    Ok(ports
        .into_iter()
        .map(|info| SerialPortInfo {
            port_name: info.port_name,
            usb: match info.port_type {
                serialport::SerialPortType::UsbPort(usb) => Some(UsbPortInfo {
                    vendor_id: Some(usb.vid),
                    product_id: Some(usb.pid),
                    manufacturer: usb.manufacturer,
                    product: usb.product,
                    serial_number: usb.serial_number,
                }),
                _ => None,
            },
        })
        .collect())
}
