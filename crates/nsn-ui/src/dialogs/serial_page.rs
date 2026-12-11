//! The Serial page of the session form and the Quick connect serial form
//! (`docs/11` M2-T7): a port picker with refresh, baud, data bits, parity,
//! stop bits and flow control.

use gpui::{App, AppContext, Context, Entity, FocusHandle, Focusable};
use nsn_core::{SerialFlowControl, SerialParity, SerialPortInfo, limits};

use super::form::{DirtyHook, FormState, field, parse_defined};
use crate::tokens::Theme;
use crate::widgets::{Button, Field, Form, Picker, PickerOption, TextField};

/// The label of the port row, which a refusal names.
pub(crate) const DEVICE: &str = "Port";
/// The label of the baud-row, which a refusal names.
pub(crate) const BAUD: &str = "Baud rate";

/// What the Serial page holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SerialValues {
    /// Device path or name.
    pub(crate) device: String,
    /// Baud rate; the default is 9600.
    pub(crate) baud_rate: u32,
    /// Data bits (5 to 8).
    pub(crate) data_bits: u8,
    /// Parity.
    pub(crate) parity: SerialParity,
    /// Stop bits (1 or 2).
    pub(crate) stop_bits: u8,
    /// Flow control.
    pub(crate) flow_control: SerialFlowControl,
}

impl Default for SerialValues {
    fn default() -> Self {
        Self {
            device: String::new(),
            baud_rate: 9_600,
            data_bits: 8,
            parity: SerialParity::None,
            stop_bits: 1,
            flow_control: SerialFlowControl::None,
        }
    }
}

/// The controls of the Serial page.
pub(crate) struct SerialFields {
    device: Entity<Picker>,
    baud: Entity<TextField>,
    data_bits: Entity<Picker>,
    parity: Entity<Picker>,
    stop_bits: Entity<Picker>,
    flow_control: Entity<Picker>,
}

fn data_bit_options() -> Vec<PickerOption> {
    (5..=8)
        .map(|bits| PickerOption::new(bits.to_string(), format!("{bits} bits")))
        .collect()
}

fn stop_bit_options() -> Vec<PickerOption> {
    [1, 2]
        .map(|bits| {
            PickerOption::new(
                bits.to_string(),
                format!("{} stop bit{}", bits, if bits == 1 { "" } else { "s" }),
            )
        })
        .to_vec()
}

fn flow_options() -> Vec<PickerOption> {
    vec![
        PickerOption::new("none", "None"),
        PickerOption::new("software", "Software (XON/XOFF)"),
        PickerOption::new("hardware", "Hardware (RTS/CTS)"),
    ]
}

fn parity_options() -> Vec<PickerOption> {
    vec![
        PickerOption::new("none", "None"),
        PickerOption::new("even", "Even"),
        PickerOption::new("odd", "Odd"),
    ]
}

/// The device choices: each enumerated port, or a "none" placeholder.
fn device_options(ports: &[SerialPortInfo]) -> Vec<PickerOption> {
    if ports.is_empty() {
        return vec![PickerOption::new("", "No serial ports found")];
    }
    ports
        .iter()
        .map(|port| PickerOption::new(port.port_name.clone(), port.description()))
        .collect()
}

impl SerialFields {
    /// Build the controls, filled from `values` and refreshed from `ports`.
    pub(crate) fn new<T: 'static>(
        values: &SerialValues,
        ports: &[SerialPortInfo],
        id: &'static str,
        hook: &DirtyHook,
        theme: Theme,
        cx: &mut Context<T>,
    ) -> Self {
        let _ = hook;
        let device = cx.new(|picker_cx| {
            let mut picker = Picker::new(
                format!("{id}-device"),
                DEVICE,
                device_options(ports),
                &values.device,
                theme,
                picker_cx,
            );
            if values.device.is_empty()
                && let Some(first) = ports.first()
            {
                picker.choose(&first.port_name, picker_cx);
            }
            picker
        });
        let baud = field(format!("{id}-baud"), BAUD, "9600", theme, cx);
        if values.baud_rate != 9_600 {
            baud.update(cx, |field, field_cx| {
                field.set_text(&values.baud_rate.to_string(), field_cx);
            });
        }
        let data_bits = cx.new(|picker_cx| {
            Picker::new(
                format!("{id}-data-bits"),
                "Data bits",
                data_bit_options(),
                &values.data_bits.to_string(),
                theme,
                picker_cx,
            )
        });
        let parity = cx.new(|picker_cx| {
            Picker::new(
                format!("{id}-parity"),
                "Parity",
                parity_options(),
                values.parity.as_str(),
                theme,
                picker_cx,
            )
        });
        let stop_bits = cx.new(|picker_cx| {
            Picker::new(
                format!("{id}-stop-bits"),
                "Stop bits",
                stop_bit_options(),
                &values.stop_bits.to_string(),
                theme,
                picker_cx,
            )
        });
        let flow_control = cx.new(|picker_cx| {
            Picker::new(
                format!("{id}-flow-control"),
                "Flow control",
                flow_options(),
                values.flow_control.as_str(),
                theme,
                picker_cx,
            )
        });
        Self {
            device,
            baud,
            data_bits,
            parity,
            stop_bits,
            flow_control,
        }
    }

    /// Refill the port picker after a refresh and say whether a port appeared.
    pub(crate) fn refresh<C: gpui::AppContext>(
        &self,
        ports: &[SerialPortInfo],
        window: &mut gpui::Window,
        cx: &mut C,
    ) {
        self.device.update(cx, |picker, picker_cx| {
            picker.set_options(device_options(ports), window, picker_cx);
        });
    }

    /// The device the user chose.
    #[must_use]
    pub(crate) fn device(&self, cx: &App) -> String {
        let text = self.device.read(cx).selected().trim().to_owned();
        let named = nsn_core::SerialPortInfo {
            port_name: text.clone(),
            usb: None,
        };
        let _ = named;
        text
    }

    /// The device picker, for a quick connect's serial form.
    #[must_use]
    pub(crate) fn device_picker(&self) -> &Entity<Picker> {
        &self.device
    }

    /// An owned device picker, for tests.
    #[must_use]
    pub(crate) fn device_entity(&self) -> Entity<Picker> {
        self.device.clone()
    }

    /// The baud text field.
    #[must_use]
    pub(crate) fn baud_field(&self, _cx: &App) -> Entity<TextField> {
        self.baud.clone()
    }

    /// The data-bits picker.
    pub(crate) fn data_bits_field(&self, _cx: &App) -> Entity<Picker> {
        self.data_bits.clone()
    }

    /// The parity picker.
    pub(crate) fn parity_field(&self, _cx: &App) -> Entity<Picker> {
        self.parity.clone()
    }

    /// The stop-bits picker.
    pub(crate) fn stop_bits_field(&self, _cx: &App) -> Entity<Picker> {
        self.stop_bits.clone()
    }

    /// The flow-control picker.
    pub(crate) fn flow_control_field(&self, _cx: &App) -> Entity<Picker> {
        self.flow_control.clone()
    }

    /// The baud rate typed, or the default 9600, or an error to show.
    pub(crate) fn baud(&self, cx: &App) -> Result<u32, &'static str> {
        let text = self.baud.read(cx).text();
        if text.trim().is_empty() {
            return Ok(9_600);
        }
        let value = parse_defined(text.trim(), &limits::BAUD, BAUD)?;
        value
            .try_into()
            .map_err(|_| "The baud rate is out of range.")
    }

    /// The data bits chosen (5 to 8).
    pub(crate) fn data_bits(&self, cx: &App) -> u8 {
        self.data_bits.read(cx).selected().parse().unwrap_or(8)
    }

    /// The parity chosen.
    pub(crate) fn parity(&self, cx: &App) -> SerialParity {
        SerialParity::from_persisted(self.parity.read(cx).selected()).unwrap_or(SerialParity::None)
    }

    /// The stop bits chosen (1 or 2).
    pub(crate) fn stop_bits(&self, cx: &App) -> u8 {
        self.stop_bits.read(cx).selected().parse().unwrap_or(1)
    }

    /// The flow control chosen.
    pub(crate) fn flow_control(&self, cx: &App) -> SerialFlowControl {
        SerialFlowControl::from_persisted(self.flow_control.read(cx).selected())
            .unwrap_or(SerialFlowControl::None)
    }

    /// Read the whole page into values.
    #[must_use]
    pub(crate) fn read(&self, cx: &App) -> SerialValues {
        SerialValues {
            device: self.device(cx),
            baud_rate: self.baud(cx).unwrap_or(9_600),
            data_bits: self.data_bits(cx),
            parity: self.parity(cx),
            stop_bits: self.stop_bits(cx),
            flow_control: self.flow_control(cx),
        }
    }

    /// The controls of the page, in Tab order.
    pub(crate) fn focus(&self, cx: &App) -> Vec<FocusHandle> {
        vec![
            self.device.read(cx).focus_handle(cx),
            self.baud.read(cx).focus_handle(cx),
            self.data_bits.read(cx).focus_handle(cx),
            self.parity.read(cx).focus_handle(cx),
            self.stop_bits.read(cx).focus_handle(cx),
            self.flow_control.read(cx).focus_handle(cx),
        ]
    }

    /// Every picker of the page, subscribed for edits.
    pub(crate) fn pickers(&self) -> Vec<&Entity<Picker>> {
        vec![
            &self.device,
            &self.data_bits,
            &self.parity,
            &self.stop_bits,
            &self.flow_control,
        ]
    }

    /// The single text field of the page.
    pub(crate) fn text_fields(&self) -> Vec<&Entity<TextField>> {
        vec![&self.baud]
    }

    /// Render the page's fields.
    /// The line settings appended to `body`, keeping its page capsule and its
    /// refusal; `refresh` hangs off the port row when the form can
    /// re-enumerate the ports.
    pub(crate) fn render_into(
        &self,
        body: Form,
        form: &FormState,
        refresh: Option<Button>,
    ) -> Form {
        let error = |label: &'static str| form.field_error(label);
        let device = Field::new(DEVICE, self.device.clone()).error(error(DEVICE));
        let device = match refresh {
            Some(button) => device.accessory(button),
            None => device,
        };
        body.field(device)
            .field(Field::new(BAUD, self.baud.clone()).error(error(BAUD)))
            .field(Field::new("Data bits", self.data_bits.clone()))
            .field(Field::new("Parity", self.parity.clone()))
            .field(Field::new("Stop bits", self.stop_bits.clone()))
            .field(Field::new("Flow control", self.flow_control.clone()))
    }
}
