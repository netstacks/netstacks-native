//! The Quick connect modal (`docs/00` §2): host, port, user and authentication,
//! or a physical serial console (`docs/11` M2-T7).

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    ScrollHandle, Subscription, Window,
};
use nsn_backend::RecentConnection;
use nsn_core::{BackendIdentity, ConnectTarget, CredentialProfile, CredentialRef, SerialPortInfo};

use super::DialogEvent;
use super::form::{
    CheckRow, FormState, SharedForm, auth_options, field, parse_host, parse_port, parse_user,
    protocol_options, protocol_options_with_serial,
};
use super::serial_page::{BAUD, DEVICE, SerialFields, SerialValues};
use crate::ago::{ago, unix_now};
use crate::catalog_tree::direct_label;
use crate::serial_source::SerialPortSource;
use crate::tokens::Theme;
use crate::widgets::{
    Button, ButtonVariant, Field, Form, IconName, ListBox, ListRow, Modal, ModalEvent, ModalSize,
    Picker, PickerEvent, TextField, TextFieldEvent,
};

/// The default-authentication choice: no profile.
const ASK: &str = "Ask for a password";

/// The label of the host field, which a refusal names.
const HOST: &str = "Host";
/// The label of the port field, which a refusal names.
const PORT: &str = "Port";

/// A modal that opens an SSH or physical serial tab.
///
/// For SSH, authentication is the default (the SSH agent, then
/// keyboard-interactive, then a password prompt) or one of the saved credential
/// profiles: a key from the vault, the agent, or a stored password. A profile's
/// own user name wins over the one typed here (`docs/01` §3). For serial, a port
/// picker and its settings serve the connection. Nothing is saved: the dialog
/// ends with [`DialogEvent::Connect`] and the shell opens the tab.
pub struct QuickConnectDialog {
    modal: Entity<Modal>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    user: Entity<TextField>,
    auth: Entity<Picker>,
    protocol: Entity<Picker>,
    auto_login: CheckRow,
    serial: Rc<SerialFields>,
    form: SharedForm,
    profiles: Vec<CredentialProfile>,
    serial_source: Rc<dyn SerialPortSource>,
    serial_ports: Vec<SerialPortInfo>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl QuickConnectDialog {
    /// Build the dialog over the saved credential `profiles`.
    #[allow(clippy::too_many_lines)]
    pub fn new(
        profiles: &[CredentialProfile],
        recents: &[RecentConnection],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let host = field(
            "quick-connect-host",
            "Host",
            "core-rtr-01.example.net",
            theme,
            cx,
        );
        let port = field("quick-connect-port", "Port", "22", theme, cx);
        let user = field("quick-connect-user", "User", "", theme, cx);
        let auth = cx.new(|picker_cx| {
            Picker::new(
                "quick-connect-auth",
                "Authentication",
                auth_options(profiles, ASK),
                "",
                theme,
                picker_cx,
            )
        });
        let protocol = cx.new(|picker_cx| {
            Picker::new(
                "quick-connect-protocol",
                "Protocol",
                protocol_options(),
                "ssh",
                theme,
                picker_cx,
            )
        });
        let auto_login = CheckRow::new(
            "quick-connect-telnet-auto-login",
            "Log in at the device's prompts",
            false,
            cx,
        );
        let serial = Rc::new(SerialFields::new(
            &SerialValues::default(),
            &[],
            "quick-connect",
            &crate::dialogs::form::DirtyHook::default(),
            theme,
            cx,
        ));
        let serial_source: Rc<dyn SerialPortSource> =
            Rc::new(crate::serial_source::FakeSerialPortSource::new(Vec::new()));
        let body = Body {
            form: Rc::clone(&form),
            host: host.clone(),
            port: port.clone(),
            user: user.clone(),
            auth: auth.clone(),
            protocol: protocol.clone(),
            auto_login: auto_login.clone(),
            serial: Rc::clone(&serial),
            profiles: profiles.to_vec(),
            recents: recents.to_vec(),
            scroll: ScrollHandle::new(),
            dialog: cx.weak_entity(),
            theme,
        };
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "quick-connect",
                "Quick connect",
                "Cancel",
                "Connect",
                move |_window, cx| body.render(cx),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("Open a session without saving it")
            .with_confirm_keeps_open()
            .with_focusable(host.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(port.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(user.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(auth.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(protocol.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(auto_login.focus())
        });
        let mut subscriptions = vec![
            cx.subscribe_in(
                &modal,
                window,
                |this, _modal, event: &ModalEvent, window, cx| {
                    this.on_modal_event(*event, window, cx);
                },
            ),
            cx.subscribe_in(
                &auth,
                window,
                |this, _auth, _event: &PickerEvent, _window, cx| {
                    this.edited(cx);
                },
            ),
            cx.subscribe_in(
                &protocol,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| {
                    this.relabel_protocol(cx);
                    this.edited(cx);
                },
            ),
        ];
        for text in [&host, &port, &user] {
            subscriptions.push(cx.subscribe_in(
                text,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => this.submit(window, cx),
                    TextFieldEvent::Changed => this.edited(cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        for picker in serial.pickers() {
            subscriptions.push(cx.subscribe_in(
                picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
            ));
        }
        for text in serial.text_fields() {
            subscriptions.push(cx.subscribe_in(
                text,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => this.submit(window, cx),
                    TextFieldEvent::Changed => this.edited(cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        Self {
            modal,
            host,
            port,
            user,
            auth,
            protocol,
            auto_login,
            serial,
            form,
            profiles: profiles.to_vec(),
            serial_source,
            serial_ports: Vec::new(),
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// The protocol picker drives the port placeholder and which fields show.
    fn relabel_protocol(&mut self, cx: &mut Context<Self>) {
        let default = if self.protocol.read(cx).selected() == "telnet" {
            "23"
        } else {
            "22"
        };
        self.port.update(cx, |field, field_cx| {
            field.set_placeholder(default, field_cx);
        });
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
    }

    /// Replace the serial port source and its current ports. A reported port
    /// makes Serial a choice of the protocol picker.
    pub fn set_serial_source(
        &mut self,
        source: Rc<dyn SerialPortSource>,
        ports: Vec<SerialPortInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.serial_source = source;
        self.serial_ports = ports;
        self.serial.refresh(&self.serial_ports, window, cx);
        if !self.serial_ports.is_empty() {
            self.protocol.update(cx, |picker, picker_cx| {
                picker.set_options(protocol_options_with_serial(), window, picker_cx);
            });
        }
    }

    /// The serial device picker, for tests.
    #[must_use]
    pub fn serial_device_picker(&self) -> Entity<Picker> {
        self.serial.device_entity()
    }

    /// Re-enumerate the serial ports into the picker (the **Refresh** button).
    pub fn refresh_ports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = self.serial_source.list();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(ports)) = receiver.await else {
                return;
            };
            let _ = this.update_in(cx, |dialog, window, cx| {
                dialog.set_serial_source(Rc::clone(&dialog.serial_source), ports, window, cx);
            });
        })
        .detach();
    }
    /// Show the dialog with the host field focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The host field.
    #[must_use]
    pub fn host_field(&self) -> Entity<TextField> {
        self.host.clone()
    }

    /// The port field.
    #[must_use]
    pub fn port_field(&self) -> Entity<TextField> {
        self.port.clone()
    }

    /// The user field.
    #[must_use]
    pub fn user_field(&self) -> Entity<TextField> {
        self.user.clone()
    }

    /// The authentication picker.
    #[must_use]
    pub fn auth_picker(&self) -> Entity<Picker> {
        self.auth.clone()
    }

    /// The protocol picker.
    #[must_use]
    pub fn protocol_picker(&self) -> Entity<Picker> {
        self.protocol.clone()
    }

    /// Whether Telnet login at the device's prompts is on.
    #[must_use]
    pub fn auto_login(&self) -> bool {
        self.auto_login.is_on()
    }

    /// Flip the Telnet prompt-login switch (used by the gallery).
    pub fn toggle_auto_login(&mut self) {
        self.auto_login.toggle();
    }

    /// The refusal text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the fields and, when they are valid, connect.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((target, title)) = self.target(window, cx) {
            self.finish(DialogEvent::Connect { target, title }, window, cx);
        }
    }

    /// Check the fields and, when they are valid, ask the shell to save them
    /// as a session under a name the user gives, and connect.
    pub fn save_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((target, title)) = self.target(window, cx) {
            self.finish(DialogEvent::ConnectAndSave { target, title }, window, cx);
        }
    }

    fn finish(&mut self, outcome: DialogEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.outcome = Some(outcome);
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    /// What the fields describe: the target to open and its tab's title, or
    /// nothing after saying what is wrong.
    fn target(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(ConnectTarget, String)> {
        if self.protocol.read(cx).selected() == "serial" {
            return self.serial_target(window, cx);
        }
        let telnet = self.protocol.read(cx).selected() == "telnet";
        let host_text = self.host.read(cx).text().to_owned();
        let host_handle = self.host.clone();
        let host = match parse_host(&host_text) {
            Ok(host) => host,
            Err(text) => {
                self.fail(text, HOST, &host_handle, window, cx);
                return None;
            }
        };
        let default_port = if telnet { 23 } else { 22 };
        let port_text = self.port.read(cx).text().to_owned();
        let port_handle = self.port.clone();
        let port = match parse_port(&port_text) {
            Ok(port) => port.unwrap_or(default_port),
            Err(text) => {
                self.fail(text, PORT, &port_handle, window, cx);
                return None;
            }
        };
        let user = parse_user(self.user.read(cx).text());
        let profile = self.auth.read(cx).selected().to_owned();
        let credential = (!profile.is_empty()
            && self
                .profiles
                .iter()
                .any(|candidate| candidate.id == profile))
        .then(|| CredentialRef::from(profile));
        // The tab is named by the host; the header's subtitle adds the user.
        let title = host.clone();
        let target = if telnet {
            ConnectTarget::Telnet {
                backend: BackendIdentity::Local,
                host,
                port,
                credential: credential.clone(),
                auto_login: self.auto_login.is_on() && credential.is_some(),
            }
        } else {
            ConnectTarget::Ssh {
                backend: BackendIdentity::Local,
                host,
                port,
                user,
                credential,
            }
        };
        Some((target, title))
    }

    /// The serial target: the chosen device and its settings.
    fn serial_target(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(ConnectTarget, String)> {
        let values = self.serial.read(cx);
        if values.device.is_empty() {
            self.refuse(DEVICE, "Choose a serial port.", window, cx);
            return None;
        }
        let baud = match self.serial.baud(cx) {
            Ok(baud) => baud,
            Err(text) => {
                self.refuse(BAUD, text, window, cx);
                return None;
            }
        };
        let device = values.device.clone();
        let title = device.clone();
        Some((
            ConnectTarget::Serial {
                backend: BackendIdentity::Local,
                device,
                baud_rate: baud,
                data_bits: values.data_bits,
                parity: values.parity,
                stop_bits: values.stop_bits,
                flow_control: values.flow_control,
            },
            title,
        ))
    }

    fn refuse(
        &mut self,
        label: &'static str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form.borrow_mut().refuse_field(label, text.to_owned());
        // Focus the offending control where it lives in the serial group.
        self.redraw(cx);
        let _ = window;
    }

    fn fail(
        &mut self,
        text: &str,
        label: &'static str,
        focus: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form.borrow_mut().refuse_field(label, text);
        let handle = focus.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.redraw(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        let cleared = self.form.borrow_mut().clear_error();
        if cleared {
            for text in [&self.host, &self.port] {
                text.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
        }
        self.redraw(cx);
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

/// What the modal body reads on each frame.
struct Body {
    form: SharedForm,
    host: Entity<TextField>,
    port: Entity<TextField>,
    user: Entity<TextField>,
    auth: Entity<Picker>,
    protocol: Entity<Picker>,
    auto_login: CheckRow,
    serial: Rc<SerialFields>,
    profiles: Vec<CredentialProfile>,
    recents: Vec<RecentConnection>,
    scroll: ScrollHandle,
    dialog: gpui::WeakEntity<QuickConnectDialog>,
    theme: Theme,
}

impl Body {
    fn render(&self, cx: &gpui::App) -> Form {
        let selected_protocol = self.protocol.read(cx).selected().to_owned();
        let telnet = selected_protocol == "telnet";
        let serial = selected_protocol == "serial";
        let selected = self.auth.read(cx).selected().to_owned();
        let profile_user = self
            .profiles
            .iter()
            .find(|profile| profile.id == selected)
            .and_then(|profile| profile.username.clone());
        let explanation = if selected.is_empty() {
            if telnet {
                "Without a login profile nothing is sent at the device's prompts.".to_owned()
            } else {
                "Without a profile the SSH agent is tried first, then you are asked for a password."
                    .to_owned()
            }
        } else if let Some(user) = &profile_user {
            format!("The profile signs in as {user}; the user above is not used.")
        } else {
            "The profile supplies the credential.".to_owned()
        };
        let form = self.form.borrow();
        let mut page = Form::new().error(form.form_error()).field(
            Field::new("Protocol", self.protocol.clone()).help(if serial {
                "A physical console on a port of this machine."
            } else {
                "SSH, or Telnet for a device that predates SSH."
            }),
        );
        if serial {
            let serial_form = Form::new()
                .error(form.form_error())
                .field(
                    Field::new(DEVICE, self.serial.device_picker().clone())
                        .error(form.field_error(DEVICE))
                        .accessory(self.refresh_button()),
                )
                .field(Field::new(BAUD, self.baud_field(cx)).error(form.field_error(BAUD)))
                .field(Field::new("Data bits", self.data_bits_field(cx)))
                .field(Field::new("Parity", self.parity_field(cx)))
                .field(Field::new("Stop bits", self.stop_bits_field(cx)))
                .field(Field::new("Flow control", self.flow_control_field(cx)));
            return page
                .section(Some("Serial port"), serial_form)
                .custom(self.save_button());
        }
        page = page
            .field(Field::new(HOST, self.host.clone()).error(form.field_error(HOST)))
            .field(Field::new(PORT, self.port.clone()).error(form.field_error(PORT)))
            .field(Field::new("Authentication", self.auth.clone()).help(explanation));
        if telnet {
            page = page.checkbox(self.auto_login.checkbox());
        } else {
            page = page.field(Field::new("User (optional)", self.user.clone()));
        }
        page.section(
            Some("Recent connections"),
            Form::new().list(self.recent_list()),
        )
        .custom(self.save_button())
    }

    /// A refresh button that re-enumerates the ports, named for tests.
    fn refresh_button(&self) -> Button {
        let dialog = self.dialog.clone();
        Button::new("quick-connect-serial-refresh", "Refresh", self.theme)
            .variant(ButtonVariant::Quiet)
            .on_click(move |_event, window, cx| {
                let _ = dialog.update(cx, |dialog, dialog_cx| {
                    dialog.refresh_ports(window, dialog_cx);
                });
            })
    }

    /// The serial control entities exposed for rendering.
    fn baud_field(&self, cx: &gpui::App) -> Entity<TextField> {
        self.serial.baud_field(cx)
    }
    fn data_bits_field(&self, cx: &gpui::App) -> Entity<Picker> {
        self.serial.data_bits_field(cx)
    }
    fn parity_field(&self, cx: &gpui::App) -> Entity<Picker> {
        self.serial.parity_field(cx)
    }
    fn stop_bits_field(&self, cx: &gpui::App) -> Entity<Picker> {
        self.serial.stop_bits_field(cx)
    }
    fn flow_control_field(&self, cx: &gpui::App) -> Entity<Picker> {
        self.serial.flow_control_field(cx)
    }

    /// The button that connects and also saves the host as a session.
    fn save_button(&self) -> Button {
        let dialog = self.dialog.clone();
        Button::new("quick-connect-save", "Connect & Save…", self.theme)
            .variant(ButtonVariant::Secondary)
            .on_click(move |_event, window, cx| {
                let _ = dialog.update(cx, |dialog, dialog_cx| dialog.save_step(window, dialog_cx));
            })
    }

    /// The last connections, newest first; choosing one fills the fields.
    fn recent_list(&self) -> ListBox {
        let now = unix_now();
        let rows = self.recents.iter().map(|recent| {
            let (host, port, user) = (self.host.clone(), self.port.clone(), self.user.clone());
            let auth = self.auth.clone();
            let protocol = self.protocol.clone();
            let known = self.profiles.clone();
            let recent = recent.clone();
            let label = direct_label(&recent);
            let detail = ago(now, recent.connected_at);
            ListRow::new(label, move |_window, cx| {
                host.update(cx, |field, field_cx| field.set_text(&recent.host, field_cx));
                let port_text = if recent.port == 22 {
                    String::new()
                } else {
                    recent.port.to_string()
                };
                port.update(cx, |field, field_cx| field.set_text(&port_text, field_cx));
                user.update(cx, |field, field_cx| {
                    let _ = &recent.user;
                    field.set_text(recent.user.as_deref().unwrap_or(""), field_cx);
                });
                protocol.update(cx, |picker, picker_cx| picker.choose("ssh", picker_cx));
                let profile = recent
                    .credential_profile_id
                    .clone()
                    .filter(|id| known.iter().any(|profile| profile.id == *id))
                    .unwrap_or_default();
                auth.update(cx, |picker, picker_cx| picker.choose(&profile, picker_cx));
            })
            .icon(Some(IconName::History))
            .detail(detail)
        });
        ListBox::new(
            "quick-connect-recent",
            "Recent connections",
            "No recent connections",
            &self.scroll,
        )
        .rows(rows)
    }
}

impl EventEmitter<DialogEvent> for QuickConnectDialog {}

impl Render for QuickConnectDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
