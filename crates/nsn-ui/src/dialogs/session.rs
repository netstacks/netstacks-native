//! The New session and Edit session modal.
//!
//! A paged form (`docs/06` §10): General holds where and how to connect,
//! Terminal holds what the tab looks like and sends, and the Serial page holds
//! a physical console's port and line settings (`docs/11` M2-T7). A saved session has no
//! user name of its own: the login comes from its credential profile, or else
//! from the OS login (`docs/01` §3). A field left empty inherits from the
//! credential profile the session names, then from Settings, and says so.
//! Console fields arrive with the task that serves them.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Subscription, Window,
};
use nsn_core::{
    BackendIdentity, ConnectTarget, ConsoleTransport, CredentialProfile, CredentialRef, JumpHost,
    Osc52Policy, SavedSession, SerialPortInfo, SessionProtocol, Tunnel, TunnelDirection, limits,
};
use nsn_term::CliFlavour;

use super::form::{
    CheckRow, DirtyHook, FormState, Saving, SharedForm, auth_options, await_save,
    console_auth_options, console_transport_options, decode_session_jump, encode_session_jump,
    field, flavour_options, folder_options, parse_host, parse_inherited, parse_optional_host,
    parse_port, profile_jump_label, session_jump_options, ssh_agent_reachable,
};
use super::serial_page::{BAUD, DEVICE, SerialFields, SerialValues};
use super::terminal_page::{TerminalFields, TerminalValues};
use super::{DialogEvent, PreviewTarget, TerminalPreview};
use crate::serial_source::{FakeSerialPortSource, SerialPortSource};
use crate::session_settings::{Application, Labels, labels, parse_auto_commands};
use crate::sessions_source::{CatalogData, SessionDraft, SessionsSource};
use crate::settings::Settings;
use crate::tokens::Theme;
use crate::tunnels_source::TunnelsSource;
use crate::widgets::{
    Button, ButtonVariant, Field, Form, Modal, ModalEvent, ModalSize, Pages, Picker, PickerEvent,
    PickerOption, TextField, TextFieldEvent, Tone,
};

/// The choice for a session that names no profile.
const DEFAULT_AUTH: &str = "Default: agent, then ask for a password";
/// The pages of the form, in order.
const PAGES: [&str; 6] = [
    "General",
    "Connection",
    "Terminal",
    "Console",
    "Serial",
    "Forwards",
];
/// The Console page, which "Open Console" opens on when no console is set.
const CONSOLE_PAGE: usize = 3;
/// The Serial page: a physical console's port and line settings (`docs/11` M2-T7).
const SERIAL_PAGE: usize = 4;
const NAME: &str = "Name";
const HOST: &str = "Host";
const PORT: &str = "Port";
const KEEPALIVE: &str = "Keepalive seconds";
const SFTP_START: &str = "SFTP starting directory";

fn fresh_forward_id() -> String {
    let mut bytes = [0_u8; 16];
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().fold(String::with_capacity(32), |mut out, b| {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn direction_from_str(value: &str) -> TunnelDirection {
    match value {
        "remote" => TunnelDirection::Remote,
        "dynamic" => TunnelDirection::Dynamic,
        _ => TunnelDirection::Local,
    }
}

const CONSOLE_HOST: &str = "Console terminal server";
const CONSOLE_PORT: &str = "Console port";
const CONSOLE_WAKE: &str = "Console wake delay ms";
const PROTOCOL: &str = "Protocol";

/// The modal that creates a saved session or edits one.
///
/// Saving goes through the [`SessionsSource`]; the modal stays open while it
/// runs and a refusal is shown in the body. On success the dialog ends with
/// [`DialogEvent::Answered`] and the shell reloads the sidebar.
pub struct SessionDialog {
    modal: Entity<Modal>,
    id: Option<String>,
    name: Entity<TextField>,
    folder: Entity<Picker>,
    protocol: Entity<Picker>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    auth: Entity<Picker>,
    jump: Entity<Picker>,
    legacy: CheckRow,
    agent_forwarding: CheckRow,
    agent_available: bool,
    keepalive: Entity<TextField>,
    sftp_start: Entity<TextField>,
    serial: Rc<SerialFields>,
    terminal: Rc<TerminalFields>,
    flavour: Entity<Picker>,
    osc52: CheckRow,
    forwards: Rc<RefCell<Vec<Tunnel>>>,
    tunnels: Option<Rc<dyn TunnelsSource>>,
    telnet_auto_login: CheckRow,
    console_protocol: Entity<Picker>,
    console_host: Entity<TextField>,
    console_port: Entity<TextField>,
    console_auth: Entity<Picker>,
    console_legacy: CheckRow,
    console_wake: Entity<TextField>,
    record: CheckRow,
    log_to_file: CheckRow,
    fwd_direction: Entity<Picker>,
    fwd_local_port: Entity<TextField>,
    fwd_remote_host: Entity<TextField>,
    fwd_remote_port: Entity<TextField>,
    pages: Pages,
    profiles: Vec<CredentialProfile>,
    jump_hosts: Vec<JumpHost>,
    sessions: Vec<SavedSession>,
    serial_source: Rc<dyn SerialPortSource>,
    serial_ports: Vec<SerialPortInfo>,
    application: Application,
    form: SharedForm,
    source: Rc<dyn SessionsSource>,
    outcome: Option<DialogEvent>,
    /// How the dialog ends when the save succeeded, in "Save and Open Console"
    /// mode: a connect to the console the user just configured.
    then_connect: Option<(ConnectTarget, String)>,
    _subscriptions: Vec<Subscription>,
}

/// The fields of the form, before they are placed in a modal.
struct Fields {
    name: Entity<TextField>,
    folder: Entity<Picker>,
    protocol: Entity<Picker>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    auth: Entity<Picker>,
    jump: Entity<Picker>,
    legacy: CheckRow,
    agent_forwarding: CheckRow,
    keepalive: Entity<TextField>,
    sftp_start: Entity<TextField>,
    serial: Rc<SerialFields>,
    terminal: Rc<TerminalFields>,
    flavour: Entity<Picker>,
    osc52: CheckRow,
    fwd_direction: Entity<Picker>,
    fwd_local_port: Entity<TextField>,
    fwd_remote_host: Entity<TextField>,
    fwd_remote_port: Entity<TextField>,
    telnet_auto_login: CheckRow,
    console_protocol: Entity<Picker>,
    console_host: Entity<TextField>,
    console_port: Entity<TextField>,
    console_auth: Entity<Picker>,
    console_legacy: CheckRow,
    console_wake: Entity<TextField>,
    record: CheckRow,
    log_to_file: CheckRow,
}

/// The choices of the Protocol picker: SSH and Telnet always, plus Serial
/// when the platform reports a port or a saved serial session exists
/// (`docs/11` M2-T7).
fn protocol_options(serial_available: bool) -> Vec<PickerOption> {
    let mut options = vec![
        PickerOption::new("ssh", "SSH"),
        PickerOption::new("telnet", "Telnet"),
    ];
    if serial_available {
        options.push(PickerOption::new("serial", "Serial"));
    }
    options
}

/// The CLI flavour picker, on the flavour `edit` declares.
fn flavour_picker(
    edit: Option<&SavedSession>,
    theme: Theme,
    cx: &mut Context<SessionDialog>,
) -> Entity<Picker> {
    cx.new(|picker_cx| {
        Picker::new(
            "session-flavour",
            "CLI flavour",
            flavour_options(),
            edit.and_then(|session| session.cli_flavour.as_deref())
                .filter(|id| CliFlavour::from_id(Some(id)) != CliFlavour::Auto)
                .unwrap_or(""),
            theme,
            picker_cx,
        )
    })
}

impl Fields {
    /// Fields for a new session starting in `folder`, or filled from `edit`.
    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    fn new(
        edit: Option<&SavedSession>,
        folder: Option<&str>,
        catalog: &CatalogData,
        serial_ports: &[SerialPortInfo],
        application: &Application,
        hook: &DirtyHook,
        theme: Theme,
        cx: &mut Context<SessionDialog>,
    ) -> Self {
        let named = edit
            .and_then(|session| session.credential_profile_id.as_deref())
            .and_then(|id| catalog.profiles.iter().find(|profile| profile.id == id));
        let inherited = labels(named, application);
        let name = field("session-name", NAME, "Core router", theme, cx);
        let host = field("session-host", HOST, "core-rtr-01.example.net", theme, cx);
        let port = field("session-port", PORT, "22", theme, cx);
        let keepalive = field(
            "session-keepalive",
            KEEPALIVE,
            inherited.keepalive.clone(),
            theme,
            cx,
        );
        let sftp_start = field("session-sftp-start", SFTP_START, "flash:/", theme, cx);
        let telnet_auto_login = CheckRow::new(
            "session-telnet-auto-login",
            "Log in at the device's prompts",
            edit.is_some_and(|session| session.telnet_auto_login),
            cx,
        )
        .with_hook(hook);
        let console_protocol = cx.new(|picker_cx| {
            Picker::new(
                "session-console-transport",
                "Protocol",
                console_transport_options(),
                match edit.and_then(|session| session.console_protocol) {
                    Some(SessionProtocol::Telnet) => "telnet",
                    _ => "ssh",
                },
                theme,
                picker_cx,
            )
        });
        let console_host = field(
            "session-console-host",
            CONSOLE_HOST,
            "ts-01.example.net",
            theme,
            cx,
        );
        let console_port = field("session-console-port", CONSOLE_PORT, "3001", theme, cx);
        let console_auth = cx.new(|picker_cx| {
            Picker::new(
                "session-console-auth",
                "Login profile",
                console_auth_options(&catalog.profiles),
                edit.and_then(|session| session.console_profile_id.as_deref())
                    .unwrap_or(""),
                theme,
                picker_cx,
            )
        });
        let console_legacy = CheckRow::new(
            "session-console-legacy",
            "Enable legacy SSH algorithms",
            edit.is_some_and(|session| session.console_legacy_algorithms),
            cx,
        )
        .with_hook(hook);
        let console_wake = field("session-console-wake", CONSOLE_WAKE, "300", theme, cx);
        let start_folder = edit
            .and_then(|session| session.folder_id.as_deref())
            .or(folder)
            .unwrap_or("");
        let folder_picker = cx.new(|picker_cx| {
            Picker::new(
                "session-folder",
                "Folder",
                folder_options(&catalog.snapshot.folders, None, "No folder"),
                start_folder,
                theme,
                picker_cx,
            )
        });
        let auth = cx.new(|picker_cx| {
            Picker::new(
                "session-auth",
                "Authentication",
                auth_options(&catalog.profiles, DEFAULT_AUTH),
                edit.and_then(|session| session.credential_profile_id.as_deref())
                    .unwrap_or(""),
                theme,
                picker_cx,
            )
        });
        let initial_jump = edit.map_or_else(String::new, |session| {
            encode_session_jump(
                session.jump_host_id.as_deref(),
                session.jump_session_id.as_deref(),
                session.jump_direct,
            )
        });
        let jump = cx.new(|picker_cx| {
            Picker::new(
                "session-jump",
                "Jump",
                session_jump_options(
                    named,
                    &catalog.snapshot.jump_hosts,
                    &catalog.snapshot.sessions,
                    &catalog.profiles,
                    edit.map(|session| session.id.as_str()),
                ),
                &initial_jump,
                theme,
                picker_cx,
            )
        });
        let values = edit.map_or_else(TerminalValues::default, |session| TerminalValues {
            scrollback_lines: session.scrollback_lines,
            theme_id: session.terminal_theme_id.clone(),
            font_family: session.font_family.clone(),
            font_size: session.font_size,
            local_echo: session.local_echo,
            auto_reconnect: session.auto_reconnect,
            reconnect_delay: session.reconnect_delay,
            auto_commands: parse_auto_commands(session.auto_commands.as_deref()),
        });
        let terminal = Rc::new(TerminalFields::new(
            &values, &inherited, "session", hook, theme, cx,
        ));
        let flavour = flavour_picker(edit, theme, cx);
        // Serial is a choice when a port exists now or a saved serial session
        // does; set_serial_source adds it once the shell reports the ports.
        let serial_available = !serial_ports.is_empty()
            || catalog
                .snapshot
                .sessions
                .iter()
                .any(|session| session.protocol == SessionProtocol::Serial);
        let protocol = cx.new(|picker_cx| {
            let mut picker = Picker::new(
                "session-protocol",
                PROTOCOL,
                protocol_options(serial_available),
                "",
                theme,
                picker_cx,
            );
            if let Some(session) = edit {
                let selected = match session.protocol {
                    SessionProtocol::Serial => "serial",
                    SessionProtocol::Telnet => "telnet",
                    _ => "ssh",
                };
                picker.choose(selected, picker_cx);
            }
            picker
        });
        let serial_values = edit.map_or_else(SerialValues::default, |session| SerialValues {
            device: session.serial_device.clone().unwrap_or_default(),
            baud_rate: u32::try_from(session.serial_baud_rate.unwrap_or(9_600)).unwrap_or(9_600),
            data_bits: u8::try_from(session.serial_data_bits.unwrap_or(8)).unwrap_or(8),
            parity: session
                .serial_parity
                .unwrap_or(nsn_core::SerialParity::None),
            stop_bits: u8::try_from(session.serial_stop_bits.unwrap_or(1)).unwrap_or(1),
            flow_control: session
                .serial_flow_control
                .unwrap_or(nsn_core::SerialFlowControl::None),
        });
        let serial = Rc::new(SerialFields::new(
            &serial_values,
            serial_ports,
            "session",
            hook,
            theme,
            cx,
        ));
        if let Some(session) = edit {
            name.update(cx, |field, field_cx| {
                field.set_text(&session.name, field_cx);
            });
            host.update(cx, |field, field_cx| {
                field.set_text(session.host.as_deref().unwrap_or(""), field_cx);
            });
            if let Some(number) = session.port {
                port.update(cx, |field, field_cx| {
                    field.set_text(&number.to_string(), field_cx);
                });
            }
            if let Some(seconds) = session.keepalive_seconds {
                keepalive.update(cx, |field, field_cx| {
                    field.set_text(&seconds.to_string(), field_cx);
                });
            }
            if let Some(start) = &session.sftp_start_path {
                sftp_start.update(cx, |field, field_cx| field.set_text(start, field_cx));
            }
            if let Some(console_host_value) = session.console_host.as_deref() {
                console_host.update(cx, |field, field_cx| {
                    field.set_text(console_host_value, field_cx);
                });
            }
            if let Some(number) = session.console_port {
                console_port.update(cx, |field, field_cx| {
                    field.set_text(&number.to_string(), field_cx);
                });
            }
            if let Some(ms) = session.console_wake_delay_ms {
                console_wake.update(cx, |field, field_cx| {
                    field.set_text(&ms.to_string(), field_cx);
                });
            }
        }
        Self {
            telnet_auto_login,
            name,
            folder: folder_picker,
            protocol,
            host,
            port,
            auth,
            jump,
            legacy: CheckRow::new(
                "session-legacy",
                "Enable legacy SSH algorithms",
                edit.is_some_and(|session| session.legacy_algorithms),
                cx,
            )
            .with_hook(hook),
            agent_forwarding: CheckRow::new(
                "session-agent-forwarding",
                "Forward SSH agent",
                edit.is_some_and(|session| session.agent_forwarding),
                cx,
            )
            .with_hook(hook),
            keepalive,
            sftp_start,
            serial,
            terminal,
            flavour,
            osc52: CheckRow::new(
                "session-osc52",
                "Allow programs to copy to the clipboard (OSC 52)",
                edit.is_some_and(|session| session.osc52_policy == Osc52Policy::OnlyCopy),
                cx,
            )
            .with_hook(hook),
            fwd_direction: cx.new(|picker_cx| {
                Picker::new(
                    "session-fwd-dir",
                    "Type",
                    vec![
                        PickerOption::new("local", "Local (-L)"),
                        PickerOption::new("remote", "Remote (-R)"),
                        PickerOption::new("dynamic", "Dynamic (-D SOCKS5)"),
                    ],
                    "local",
                    theme,
                    picker_cx,
                )
            }),
            fwd_local_port: field("session-fwd-local-port", "Local port", "8080", theme, cx),
            fwd_remote_host: field(
                "session-fwd-remote-host",
                "Remote host",
                "localhost",
                theme,
                cx,
            ),
            fwd_remote_port: field("session-fwd-remote-port", "Remote port", "80", theme, cx),
            console_protocol,
            console_host,
            console_port,
            console_auth,
            console_legacy,
            console_wake,
            record: CheckRow::new(
                "session-record",
                "Record automatically",
                edit.is_some_and(|session| session.record),
                cx,
            )
            .with_hook(hook),
            log_to_file: CheckRow::new(
                "session-log-to-file",
                "Log to file automatically",
                edit.is_some_and(|session| session.log_to_file),
                cx,
            )
            .with_hook(hook),
        }
    }
}

impl SessionDialog {
    /// Build the dialog. `edit` is the session to change, or none for a new one;
    /// `folder` is the folder a new session starts in; `settings` are the
    /// application settings that empty fields fall back to.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        edit: Option<&SavedSession>,
        folder: Option<&str>,
        catalog: &CatalogData,
        settings: &Settings,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_agent_available(
            edit,
            folder,
            catalog,
            settings,
            source,
            ssh_agent_reachable(),
            false,
            theme,
            window,
            cx,
        )
    }

    /// Build the dialog for **Open Console…**: it starts on its Console page
    /// and its confirm both saves and opens the console.
    #[allow(clippy::too_many_arguments)]
    pub fn for_open_console(
        edit: Option<&SavedSession>,
        folder: Option<&str>,
        catalog: &CatalogData,
        settings: &Settings,
        source: Rc<dyn SessionsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_agent_available(
            edit,
            folder,
            catalog,
            settings,
            source,
            ssh_agent_reachable(),
            true,
            theme,
            window,
            cx,
        )
    }

    /// Build the dialog with an explicit `agent_available` flag (used by tests
    /// and the gallery to show or hide the Forward SSH agent switch deterministically).
    /// `open_console` starts the dialog on its Console page, labels the confirm
    /// "Save and Open Console" and, after the save, opens the console tab.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn with_agent_available(
        edit: Option<&SavedSession>,
        folder: Option<&str>,
        catalog: &CatalogData,
        settings: &Settings,
        source: Rc<dyn SessionsSource>,
        agent_available: bool,
        open_console: bool,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(std::cell::RefCell::new(FormState::default()));
        let hook = DirtyHook::default();
        let application = Application::from_settings(settings);
        let serial_ports = Vec::new();
        let fields = Fields::new(
            edit,
            folder,
            catalog,
            &serial_ports,
            &application,
            &hook,
            theme,
            cx,
        );
        let pages = Pages::new("session", &PAGES, theme.layout.page_keys());
        let forwards: Rc<RefCell<Vec<Tunnel>>> = Rc::new(RefCell::new(Vec::new()));
        let body = Body {
            form: Rc::clone(&form),
            pages: pages.clone(),
            name: fields.name.clone(),
            folder: fields.folder.clone(),
            protocol: fields.protocol.clone(),
            host: fields.host.clone(),
            port: fields.port.clone(),
            auth: fields.auth.clone(),
            jump: fields.jump.clone(),
            legacy: fields.legacy.clone(),
            agent_forwarding: fields.agent_forwarding.clone(),
            agent_available,
            keepalive: fields.keepalive.clone(),
            sftp_start: fields.sftp_start.clone(),
            serial: Rc::clone(&fields.serial),
            terminal: Rc::clone(&fields.terminal),
            flavour: fields.flavour.clone(),
            osc52: fields.osc52.clone(),
            forwards: Rc::clone(&forwards),
            fwd_direction: fields.fwd_direction.clone(),
            fwd_local_port: fields.fwd_local_port.clone(),
            fwd_remote_host: fields.fwd_remote_host.clone(),
            fwd_remote_port: fields.fwd_remote_port.clone(),
            hook: hook.clone(),
            telnet_auto_login: fields.telnet_auto_login.clone(),
            console_protocol: fields.console_protocol.clone(),
            console_host: fields.console_host.clone(),
            console_port: fields.console_port.clone(),
            console_auth: fields.console_auth.clone(),
            console_legacy: fields.console_legacy.clone(),
            console_wake: fields.console_wake.clone(),
            record: fields.record.clone(),
            log_to_file: fields.log_to_file.clone(),
            profiles: catalog.profiles.clone(),
            dialog: cx.weak_entity(),
            theme,
        };
        let title = if edit.is_some() {
            "Edit session"
        } else {
            "New session"
        };
        let confirm = if open_console {
            "Save and Open Console"
        } else {
            "Save"
        };
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "session",
                title,
                "Cancel",
                confirm,
                move |window, cx| body.render(window, cx),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("A saved session in the sidebar")
            .with_confirm_keeps_open()
            .with_pages(pages.clone())
        });
        hook.attach(&modal);
        let subscriptions = Self::subscribe(&modal, &fields, window, cx);
        if open_console {
            let _ = pages.select(CONSOLE_PAGE);
        }
        let mut dialog = Self {
            modal,
            id: edit.map(|session| session.id.clone()),
            name: fields.name,
            folder: fields.folder,
            protocol: fields.protocol,
            host: fields.host,
            port: fields.port,
            auth: fields.auth,
            jump: fields.jump,
            legacy: fields.legacy,
            agent_forwarding: fields.agent_forwarding,
            agent_available,
            keepalive: fields.keepalive,
            sftp_start: fields.sftp_start,
            serial: fields.serial,
            terminal: fields.terminal,
            flavour: fields.flavour,
            osc52: fields.osc52,
            forwards,
            tunnels: None,
            telnet_auto_login: fields.telnet_auto_login,
            console_protocol: fields.console_protocol,
            console_host: fields.console_host,
            console_port: fields.console_port,
            console_auth: fields.console_auth,
            console_legacy: fields.console_legacy,
            console_wake: fields.console_wake,
            record: fields.record,
            log_to_file: fields.log_to_file,
            fwd_direction: fields.fwd_direction,
            fwd_local_port: fields.fwd_local_port,
            fwd_remote_host: fields.fwd_remote_host,
            fwd_remote_port: fields.fwd_remote_port,
            pages,
            profiles: catalog.profiles.clone(),
            jump_hosts: catalog.snapshot.jump_hosts.clone(),
            sessions: catalog.snapshot.sessions.clone(),
            serial_source: Rc::new(FakeSerialPortSource::new(Vec::new())),
            serial_ports,
            application,
            form,
            source,
            outcome: None,
            then_connect: None,
            _subscriptions: subscriptions,
        };
        dialog.apply_page_focus(cx);
        dialog
    }

    /// Attach a [`TunnelsSource`] so existing per-session forwards load and
    /// changes persist when the session saves.
    pub fn set_tunnels_source(
        &mut self,
        tunnels: Rc<dyn TunnelsSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.id.as_deref() {
            let reply = tunnels.list_for_session(id);
            cx.spawn_in(window, async move |this, cx| {
                if let Ok(Ok(list)) = reply.await {
                    let _ = this.update(cx, |dialog, cx| {
                        *dialog.forwards.borrow_mut() = list;
                        dialog.redraw(cx);
                    });
                }
            })
            .detach();
        }
        self.tunnels = Some(tunnels);
    }

    /// The per-session port forwards currently configured in the form.
    #[must_use]
    pub fn forwards(&self) -> Vec<Tunnel> {
        self.forwards.borrow().clone()
    }

    /// Replace the serial port source and its current ports, as the shell does
    /// before showing the form and when the user refreshes the picker. A
    /// reported port makes Serial a choice of the protocol picker.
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
                picker.set_options(protocol_options(true), window, picker_cx);
            });
        }
    }

    /// The serial port source, for tests.
    #[must_use]
    pub fn serial_source(&self) -> Rc<dyn SerialPortSource> {
        Rc::clone(&self.serial_source)
    }

    /// Re-enumerate the serial ports into the picker (the **Refresh** button
    /// on the Serial page), as Quick connect does.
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

    /// Each page's tab order under the current protocol: Serial hides the
    /// General page's Host and Port and quiets the Connection page, whose
    /// fields describe an SSH or Telnet session only.
    fn apply_page_focus(&mut self, cx: &gpui::App) {
        let serial = self.is_serial_session(cx);
        let mut general = vec![
            self.name.read(cx).focus_handle(cx),
            self.folder.read(cx).focus_handle(cx),
            self.protocol.read(cx).focus_handle(cx),
        ];
        if !serial {
            general.push(self.host.read(cx).focus_handle(cx));
            general.push(self.port.read(cx).focus_handle(cx));
        }
        let mut connection = if serial {
            Vec::new()
        } else {
            vec![
                self.auth.read(cx).focus_handle(cx),
                self.jump.read(cx).focus_handle(cx),
                self.keepalive.read(cx).focus_handle(cx),
                self.sftp_start.read(cx).focus_handle(cx),
                self.legacy.focus(),
            ]
        };
        if self.agent_available && !serial {
            connection.push(self.agent_forwarding.focus());
        }
        let mut terminal = self.terminal.controls(cx);
        terminal.push(self.flavour.read(cx).focus_handle(cx));
        terminal.push(self.osc52.focus());
        terminal.push(self.record.focus());
        terminal.push(self.log_to_file.focus());
        let pages = [
            general,
            connection,
            terminal,
            vec![
                self.console_protocol.read(cx).focus_handle(cx),
                self.console_host.read(cx).focus_handle(cx),
                self.console_port.read(cx).focus_handle(cx),
                self.console_auth.read(cx).focus_handle(cx),
                self.console_wake.read(cx).focus_handle(cx),
                self.console_legacy.focus(),
            ],
            self.serial.focus(cx),
            vec![
                self.fwd_direction.read(cx).focus_handle(cx),
                self.fwd_local_port.read(cx).focus_handle(cx),
                self.fwd_remote_host.read(cx).focus_handle(cx),
                self.fwd_remote_port.read(cx).focus_handle(cx),
            ],
        ];
        for (page, handles) in pages.into_iter().enumerate() {
            self.pages.set_focus(page, handles);
        }
    }

    #[allow(clippy::too_many_lines)]
    fn subscribe(
        modal: &Entity<Modal>,
        fields: &Fields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subscriptions = vec![
            cx.subscribe_in(
                modal,
                window,
                |this, _modal, event: &ModalEvent, window, cx| {
                    this.on_modal_event(*event, window, cx);
                },
            ),
            cx.subscribe_in(
                &fields.auth,
                window,
                |this, _picker, _event: &PickerEvent, window, cx| {
                    this.relabel(window, cx);
                    this.edited(cx);
                },
            ),
        ];
        subscriptions.push(cx.subscribe_in(
            &fields.jump,
            window,
            |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
        ));
        subscriptions.push(cx.subscribe_in(
            &fields.fwd_direction,
            window,
            |this, _picker, _event: &PickerEvent, _window, cx| this.redraw(cx),
        ));
        subscriptions.push(cx.subscribe_in(
            &fields.flavour,
            window,
            |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
        ));
        subscriptions.push(cx.subscribe_in(
            &fields.folder,
            window,
            |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
        ));
        subscriptions.push(cx.subscribe_in(
            &fields.protocol,
            window,
            |this, _picker, _event: &PickerEvent, window, cx| {
                // Switching to or from Serial redraws the pages whose fields
                // come and go: General loses Host and Port, Connection goes
                // quiet, and the Serial page takes their place in Tab order.
                this.relabel_port(window, cx);
                this.apply_page_focus(cx);
                this.edited(cx);
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &fields.console_protocol,
            window,
            |this, _picker, _event: &PickerEvent, window, cx| {
                this.relabel_console_transport(window, cx);
                this.edited(cx);
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &fields.console_auth,
            window,
            |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
        ));
        for picker in fields.serial.pickers() {
            subscriptions.push(cx.subscribe_in(
                picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
            ));
        }
        for text in fields.serial.text_fields() {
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
        for picker in fields.terminal.pickers() {
            subscriptions.push(cx.subscribe_in(
                picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| {
                    this.edited(cx);
                    this.preview_font(cx);
                },
            ));
        }
        for text in [
            &fields.name,
            &fields.host,
            &fields.port,
            &fields.keepalive,
            &fields.sftp_start,
        ] {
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
        for text in [
            &fields.console_host,
            &fields.console_port,
            &fields.console_wake,
        ] {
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
        for text in fields.terminal.text_fields() {
            subscriptions.push(cx.subscribe_in(
                text,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => {
                        // Enter in the command field adds the command; with
                        // nothing typed it saves, as in every other field.
                        if this.terminal.commands().add_typed(cx) {
                            this.edited(cx);
                        } else {
                            this.submit(window, cx);
                        }
                    }
                    TextFieldEvent::Changed => {
                        this.edited(cx);
                        this.preview_font(cx);
                    }
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        subscriptions
    }

    /// Show the dialog with the name field focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The pages of the form and which one shows.
    #[must_use]
    pub fn pages(&self) -> Pages {
        self.pages.clone()
    }

    /// The session being edited, or none for a new one.
    #[must_use]
    pub fn editing(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// The name field.
    #[must_use]
    pub fn name_field(&self) -> Entity<TextField> {
        self.name.clone()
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

    /// The protocol picker of the General page.
    #[must_use]
    pub fn protocol_picker(&self) -> Entity<Picker> {
        self.protocol.clone()
    }

    /// Whether Telnet login at the device's prompts is on.
    #[must_use]
    pub fn telnet_auto_login(&self) -> bool {
        self.telnet_auto_login.is_on()
    }

    /// Flip the Telnet prompt-login switch (used by the gallery and tests).
    pub fn toggle_telnet_auto_login(&mut self, cx: &mut Context<Self>) {
        self.telnet_auto_login.toggle();
        self.edited(cx);
    }

    /// The console transport picker of the Console page.
    #[must_use]
    pub fn console_protocol_picker(&self) -> Entity<Picker> {
        self.console_protocol.clone()
    }

    /// The terminal-server host field of the Console page.
    #[must_use]
    pub fn console_host_field(&self) -> Entity<TextField> {
        self.console_host.clone()
    }

    /// The terminal-server port field of the Console page.
    #[must_use]
    pub fn console_port_field(&self) -> Entity<TextField> {
        self.console_port.clone()
    }

    /// The console login-profile picker.
    #[must_use]
    pub fn console_auth_picker(&self) -> Entity<Picker> {
        self.console_auth.clone()
    }

    /// Whether the console's legacy-algorithms switch is on.
    #[must_use]
    pub fn console_legacy_algorithms(&self) -> bool {
        self.console_legacy.is_on()
    }

    /// The keepalive field.
    #[must_use]
    pub fn keepalive_field(&self) -> Entity<TextField> {
        self.keepalive.clone()
    }

    /// The folder picker.
    #[must_use]
    pub fn folder_picker(&self) -> Entity<Picker> {
        self.folder.clone()
    }

    /// The authentication picker.
    #[must_use]
    pub fn auth_picker(&self) -> Entity<Picker> {
        self.auth.clone()
    }

    /// The jump picker.
    #[must_use]
    pub fn jump_picker(&self) -> Entity<Picker> {
        self.jump.clone()
    }

    /// Whether the **Forward SSH agent** switch is shown (agent reachable).
    #[must_use]
    pub fn agent_forwarding_visible(&self) -> bool {
        self.agent_available
    }

    /// Whether **Forward SSH agent** is ticked.
    #[must_use]
    pub fn agent_forwarding(&self) -> bool {
        self.agent_forwarding.is_on()
    }

    /// Tick or untick **Forward SSH agent**, as a click would.
    pub fn toggle_agent_forwarding(&mut self, cx: &mut Context<Self>) {
        self.agent_forwarding.toggle();
        self.edited(cx);
    }

    /// The terminal theme picker.
    #[must_use]
    pub fn theme_picker(&self) -> Entity<Picker> {
        self.terminal.theme_picker()
    }

    /// The CLI flavour picker.
    #[must_use]
    pub fn flavour_picker(&self) -> Entity<Picker> {
        self.flavour.clone()
    }

    /// Whether the form currently holds a Serial session.
    #[must_use]
    pub fn is_serial_session(&self, cx: &gpui::App) -> bool {
        self.protocol.read(cx).selected() == "serial"
    }

    /// The serial device picker, for tests.
    #[must_use]
    pub fn serial_device_picker(&self) -> Entity<Picker> {
        self.serial.device_entity()
    }

    /// Choose a serial device as a user would.
    pub fn choose_serial_device(
        &mut self,
        device: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.serial.device_entity().update(cx, |picker, picker_cx| {
            picker.choose(device, picker_cx);
        });
        self.edited(cx);
        let _ = window;
    }

    /// The scrollback field.
    #[must_use]
    pub fn scrollback_field(&self) -> Entity<TextField> {
        self.terminal.scrollback_field()
    }

    /// The font family picker.
    #[must_use]
    pub fn font_picker(&self) -> Entity<Picker> {
        self.terminal.font_picker()
    }

    /// The font size field.
    #[must_use]
    pub fn font_size_field(&self) -> Entity<TextField> {
        self.terminal.font_size_field()
    }

    /// The field new commands are typed into.
    #[must_use]
    pub fn command_field(&self) -> Entity<TextField> {
        self.terminal.commands().input().clone()
    }

    /// The commands sent after connecting, as the form holds them.
    #[must_use]
    pub fn commands(&self) -> Vec<String> {
        self.terminal.commands().commands()
    }

    /// What empty fields say they fall back to now.
    #[must_use]
    pub fn inherited(&self, cx: &gpui::App) -> Labels {
        let chosen = self.auth.read(cx).selected();
        let profile = self.profiles.iter().find(|profile| profile.id == chosen);
        labels(profile, &self.application)
    }

    /// Whether **Enable legacy SSH algorithms** is ticked.
    #[must_use]
    pub fn legacy_algorithms(&self) -> bool {
        self.legacy.is_on()
    }

    /// Tick or untick **Enable legacy SSH algorithms**, as a click would.
    pub fn toggle_legacy_algorithms(&mut self, cx: &mut Context<Self>) {
        self.legacy.toggle();
        self.edited(cx);
    }

    /// Whether **Local echo** is ticked.
    #[must_use]
    pub fn local_echo(&self) -> bool {
        self.terminal.echo().is_on()
    }

    /// Tick or untick **Local echo**, as a click would.
    pub fn toggle_local_echo(&mut self, cx: &mut Context<Self>) {
        self.terminal.echo().toggle();
        self.edited(cx);
    }

    /// Whether programs may copy to the clipboard.
    #[must_use]
    pub fn osc52_allowed(&self) -> bool {
        self.osc52.is_on()
    }

    /// Tick or untick the OSC 52 switch, as a click would.
    pub fn toggle_osc52(&mut self, cx: &mut Context<Self>) {
        self.osc52.toggle();
        self.edited(cx);
    }

    /// Add the command typed in the command field, as Enter does. Returns
    /// whether there was one.
    pub fn add_typed_command(&mut self, cx: &mut Context<Self>) -> bool {
        let added = self.terminal.commands().add_typed(cx);
        if added {
            self.edited(cx);
        }
        added
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Whether the save is under way.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.form.borrow().busy
    }

    /// Say what the empty fields fall back to under the profile now chosen.
    fn relabel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inherited = self.inherited(cx);
        let chosen = self.auth.read(cx).selected();
        let profile = self.profiles.iter().find(|profile| profile.id == chosen);
        let jump_resolved = profile_jump_label(profile, &self.jump_hosts, &self.sessions);
        self.jump.update(cx, |picker, picker_cx| {
            picker.set_default_label(
                format!("Inherit from profile ({jump_resolved})"),
                window,
                picker_cx,
            );
        });
        self.port.update(cx, |field, field_cx| {
            field.set_placeholder(inherited.port.clone(), field_cx);
        });
        self.keepalive.update(cx, |field, field_cx| {
            field.set_placeholder(inherited.keepalive.clone(), field_cx);
        });
        self.terminal.relabel(&inherited, window, cx);
        self.preview_font(cx);
    }

    /// The General page's port placeholder follows the protocol: 22 or the
    /// profile's default for SSH, 23 for Telnet.
    ///
    /// A port that still holds the other protocol's well-known default moves
    /// to this one's, so a saved SSH session switched to Telnet is not left on 22.
    fn relabel_port(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let protocol = self.protocol.read(cx).selected().to_owned();
        let (from, to) = match protocol.as_str() {
            "telnet" => ("22", "23"),
            "ssh" => ("23", "22"),
            _ => ("", ""),
        };
        if !from.is_empty() && self.port.read(cx).text() == from {
            self.port
                .update(cx, |field, field_cx| field.set_text(to, field_cx));
        }
        if protocol == "telnet" {
            self.port.update(cx, |field, field_cx| {
                field.set_placeholder("23", field_cx);
            });
            return;
        }
        let inherited = self.inherited(cx);
        self.port.update(cx, |field, field_cx| {
            field.set_placeholder(inherited.port.clone(), field_cx);
        });
    }

    /// The Console page's terminal-server placeholder follows the transport:
    /// 3001 for SSH, 2001 for Telnet.
    fn relabel_console_transport(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = if self.console_protocol.read(cx).selected() == "telnet" {
            "2001"
        } else {
            "3001"
        };
        self.console_host.update(cx, |field, field_cx| {
            field.set_placeholder(placeholder, field_cx);
        });
    }

    /// Show the font as it stands in the form on the open tabs of this session.
    fn preview_font(&self, cx: &mut Context<Self>) {
        let Some(id) = self.id.clone() else {
            return;
        };
        let (font_family, font_size) = self.terminal.font(cx);
        cx.emit(DialogEvent::Preview(TerminalPreview {
            target: PreviewTarget::Session(id),
            font_family,
            font_size,
        }));
    }

    /// Check the fields and save.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let draft = match self.draft(cx) {
            Ok(draft) => draft,
            Err((page, label, text)) => {
                self.refuse(page, label, &text, window, cx);
                return;
            }
        };
        // In "Save and Open Console" mode the dialog ends by opening a console
        // tab for the session just saved.
        self.then_connect = connection_to_save(&draft);
        let note = format!("Saved session {}", draft.name);
        let reply = self.source.save_session(self.id.as_deref(), draft);
        let tunnels = self.tunnels.clone();
        let forwards = self.forwards.borrow().clone();
        if let Some(tunnels) = tunnels {
            let (done_tx, done_rx) = tokio::sync::oneshot::channel();
            cx.spawn(async move |_this, _cx| {
                let outcome = match reply.await {
                    Ok(Ok(saved_id)) => {
                        match tunnels.replace_session_forwards(&saved_id, forwards).await {
                            Ok(Ok(_)) => Ok(saved_id),
                            Ok(Err(err)) => Err(err),
                            Err(_) => Err(crate::sessions_source::SourceFailure::other(
                                "The tunnel service did not answer.",
                            )),
                        }
                    }
                    Ok(Err(err)) => Err(err),
                    Err(_) => Err(crate::sessions_source::SourceFailure::other(
                        "The catalogue did not answer.",
                    )),
                };
                let _ = done_tx.send(outcome);
            })
            .detach();
            await_save(self, done_rx, note, window, cx);
        } else {
            await_save(self, reply, note, window, cx);
        }
    }

    /// The values typed, or the page and row to flag and why they were refused.
    #[allow(clippy::too_many_lines)]
    fn draft(&self, cx: &Context<Self>) -> Result<SessionDraft, (usize, &'static str, String)> {
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return Err((0, NAME, "Give the session a name.".to_owned()));
        }
        let serial_uses = self.is_serial_session(cx);
        let protocol = if serial_uses {
            SessionProtocol::Serial
        } else {
            match self.protocol.read(cx).selected() {
                "telnet" => SessionProtocol::Telnet,
                _ => SessionProtocol::Ssh,
            }
        };
        let host = if serial_uses {
            String::new()
        } else {
            parse_host(self.host.read(cx).text()).map_err(|text| (0, HOST, text.to_owned()))?
        };
        let port = if serial_uses {
            None
        } else {
            parse_port(self.port.read(cx).text()).map_err(|text| (0, PORT, text.to_owned()))?
        };
        let serial_values = if serial_uses {
            let values = self.serial.read(cx);
            if values.device.is_empty() {
                return Err((SERIAL_PAGE, DEVICE, "Choose a serial port.".to_owned()));
            }
            self.serial
                .baud(cx)
                .map_err(|text| (SERIAL_PAGE, BAUD, text.to_owned()))?;
            Some(values)
        } else {
            None
        };
        let keepalive_seconds = if serial_uses {
            None
        } else {
            parse_inherited(
                self.keepalive.read(cx).text(),
                &limits::KEEPALIVE_SECONDS,
                "The keepalive",
            )
            .map_err(|text| (1, KEEPALIVE, text))?
        };
        let terminal = self
            .terminal
            .read(cx)
            .map_err(|(label, text)| (2, label, text))?;
        let optional = |picker: &Entity<Picker>| {
            let value = picker.read(cx).selected();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let (jump_host_id, jump_session_id, jump_direct) = if serial_uses {
            (None, None, false)
        } else {
            decode_session_jump(self.jump.read(cx).selected())
        };
        let console_host = parse_optional_host(self.console_host.read(cx).text())
            .map_err(|text| (3, CONSOLE_HOST, text.to_owned()))?;
        let console_port = parse_port(self.console_port.read(cx).text())
            .map_err(|text| (3, CONSOLE_PORT, text.to_owned()))?;
        match (&console_host, console_port) {
            (Some(_), None) => {
                return Err((
                    3,
                    CONSOLE_PORT,
                    "A console port goes with the terminal server.".to_owned(),
                ));
            }
            (None, Some(_)) => {
                return Err((
                    3,
                    CONSOLE_HOST,
                    "A terminal server goes with the console port.".to_owned(),
                ));
            }
            _ => {}
        }
        let console_wake = parse_inherited(
            self.console_wake.read(cx).text(),
            &(1..=60_000),
            "The console wake delay",
        )
        .map_err(|text| (3, CONSOLE_WAKE, text.clone()))?
        .unwrap_or(300);
        let console_protocol = match self.console_protocol.read(cx).selected() {
            "telnet" => Some(SessionProtocol::Telnet),
            _ => Some(SessionProtocol::Ssh),
        };
        Ok(SessionDraft {
            name,
            folder_id: optional(&self.folder),
            host,
            port,
            serial_device: serial_values
                .as_ref()
                .map_or_else(String::new, |values| values.device.clone()),
            serial_baud_rate: serial_values.as_ref().map(|values| values.baud_rate),
            serial_data_bits: serial_values.as_ref().map_or(8, |values| values.data_bits),
            serial_parity: serial_values
                .as_ref()
                .map_or(nsn_core::SerialParity::None, |values| values.parity),
            serial_stop_bits: serial_values.as_ref().map_or(1, |values| values.stop_bits),
            serial_flow_control: serial_values
                .as_ref()
                .map_or(nsn_core::SerialFlowControl::None, |values| {
                    values.flow_control
                }),
            credential_profile_id: optional(&self.auth),
            jump_host_id,
            jump_session_id,
            jump_direct,
            legacy_algorithms: self.legacy.is_on(),
            agent_forwarding: self.agent_forwarding.is_on(),
            keepalive_seconds,
            terminal_theme_id: terminal.theme_id,
            cli_flavour: optional(&self.flavour),
            sftp_start_path: Some(self.sftp_start.read(cx).text().trim().to_owned())
                .filter(|start| !start.is_empty()),
            scrollback_lines: terminal.scrollback_lines,
            font_family: terminal.font_family,
            font_size: terminal.font_size,
            local_echo: terminal.local_echo,
            auto_reconnect: terminal.auto_reconnect,
            reconnect_delay: terminal.reconnect_delay,
            auto_commands: terminal.auto_commands,
            osc52_policy: if self.osc52.is_on() {
                Osc52Policy::OnlyCopy
            } else {
                Osc52Policy::Disabled
            },
            protocol,
            telnet_auto_login: self.telnet_auto_login.is_on(),
            console_host,
            console_port,
            console_protocol,
            console_profile_id: optional(&self.console_auth),
            console_legacy_algorithms: self.console_legacy.is_on(),
            console_wake_delay_ms: (console_port.is_some()).then_some(console_wake),
            record: self.record.is_on(),
            log_to_file: self.log_to_file.is_on(),
        })
    }

    /// Show `page`, flag the row `label` and give it the keyboard.
    fn refuse(
        &mut self,
        page: usize,
        label: &'static str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.pages.select(page);
        if page == SERIAL_PAGE {
            if label == BAUD {
                let field = self.serial.baud_field(cx);
                field.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
                let handle = field.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
            self.form.borrow_mut().refuse_field(label, text);
            self.redraw(cx);
            return;
        }
        let entity = match label {
            NAME => Some(self.name.clone()),
            HOST => Some(self.host.clone()),
            PORT => Some(self.port.clone()),
            KEEPALIVE => Some(self.keepalive.clone()),
            CONSOLE_HOST => Some(self.console_host.clone()),
            CONSOLE_PORT => Some(self.console_port.clone()),
            CONSOLE_WAKE => Some(self.console_wake.clone()),
            super::terminal_page::SCROLLBACK => Some(self.terminal.scrollback_field()),
            super::terminal_page::RECONNECT_DELAY => Some(self.terminal.reconnect_delay_field()),
            _ => Some(self.terminal.font_size_field()),
        };
        if let Some(entity) = entity {
            entity.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            let handle = entity.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        self.form.borrow_mut().refuse_field(label, text);
        self.redraw(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error() {
            for text in [
                self.name.clone(),
                self.host.clone(),
                self.port.clone(),
                self.keepalive.clone(),
                self.console_host.clone(),
                self.console_port.clone(),
                self.console_wake.clone(),
                self.serial.baud_field(cx),
                self.terminal.scrollback_field(),
                self.terminal.font_size_field(),
                self.terminal.reconnect_delay_field(),
            ] {
                text.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
        }
        self.redraw(cx);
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

impl Saving for SessionDialog {
    fn form(&self) -> &SharedForm {
        &self.form
    }

    fn modal_entity(&self) -> &Entity<Modal> {
        &self.modal
    }

    fn set_outcome(&mut self, outcome: DialogEvent) {
        self.outcome = Some(outcome);
    }

    fn success_outcome(&self, note: String) -> DialogEvent {
        match &self.then_connect {
            Some((target, title)) => {
                let _ = note;
                DialogEvent::Connect {
                    target: target.clone(),
                    title: title.clone(),
                }
            }
            None => DialogEvent::Answered { note: Some(note) },
        }
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

struct Body {
    form: SharedForm,
    pages: Pages,
    name: Entity<TextField>,
    folder: Entity<Picker>,
    protocol: Entity<Picker>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    auth: Entity<Picker>,
    jump: Entity<Picker>,
    legacy: CheckRow,
    agent_forwarding: CheckRow,
    agent_available: bool,
    keepalive: Entity<TextField>,
    sftp_start: Entity<TextField>,
    serial: Rc<SerialFields>,
    terminal: Rc<TerminalFields>,
    flavour: Entity<Picker>,
    osc52: CheckRow,
    forwards: Rc<RefCell<Vec<Tunnel>>>,
    fwd_direction: Entity<Picker>,
    fwd_local_port: Entity<TextField>,
    fwd_remote_host: Entity<TextField>,
    fwd_remote_port: Entity<TextField>,
    hook: DirtyHook,
    telnet_auto_login: CheckRow,
    console_protocol: Entity<Picker>,
    console_host: Entity<TextField>,
    console_port: Entity<TextField>,
    console_auth: Entity<Picker>,
    console_legacy: CheckRow,
    console_wake: Entity<TextField>,
    record: CheckRow,
    log_to_file: CheckRow,
    profiles: Vec<CredentialProfile>,
    dialog: gpui::WeakEntity<SessionDialog>,
    theme: Theme,
}

/// The console target "Save and Open Console" opens, when the draft configures one.
fn connection_to_save(draft: &SessionDraft) -> Option<(ConnectTarget, String)> {
    let host = draft.console_host.clone()?;
    let port = draft.console_port?;
    let transport = match draft.console_protocol {
        Some(SessionProtocol::Telnet) => ConsoleTransport::Telnet,
        _ => ConsoleTransport::Ssh,
    };
    let target = ConnectTarget::Console {
        backend: BackendIdentity::Local,
        host: host.clone(),
        port,
        transport,
        credential: draft.console_profile_id.clone().map(CredentialRef::from),
        legacy_algorithms: draft.console_legacy_algorithms,
        wake_delay_ms: draft
            .console_wake_delay_ms
            .map_or(300, |ms| u64::try_from(ms).unwrap_or(300).max(1)),
    };
    Some((target, format!("{} — console", draft.name)))
}

impl Body {
    #[allow(clippy::too_many_lines)]
    fn render(&self, _window: &Window, cx: &gpui::App) -> Form {
        let form = self.form.borrow();
        // The body scrolls in a short window, so a refusal goes first, where it is seen.
        let body = Form::new().error(form.form_error()).pages(&self.pages);
        let text = |label: &'static str, entity: &Entity<TextField>| {
            Field::new(label, entity.clone()).error(form.field_error(label))
        };
        match self.pages.current() {
            0 => {
                let telnet = self.protocol.read(cx).selected() == "telnet";
                let mut page = body
                    .field(text(NAME, &self.name))
                    .field(Field::new("Folder", self.folder.clone()))
                    .field(Field::new(PROTOCOL, self.protocol.clone()));
                if !self.is_serial(cx) {
                    page = page
                        .field(text(HOST, &self.host))
                        .field(text(PORT, &self.port));
                }
                if telnet {
                    page = page
                        .checkbox(self.telnet_auto_login.checkbox())
                        .help("Send the profile's user name and password when the device asks for them.");
                }
                page
            }
            1 => {
                let telnet = self.protocol.read(cx).selected() == "telnet";
                let selected = self.auth.read(cx).selected().to_owned();
                let user_note = match self.profiles.iter().find(|profile| profile.id == selected) {
                    Some(profile) => match &profile.username {
                        Some(user) => format!("Signs in as {user}."),
                        None => "The profile names no user; your login name is used.".to_owned(),
                    },
                    None => {
                        if telnet {
                            "Used when logging in at the device's prompts.".to_owned()
                        } else {
                            "Signs in with your login name.".to_owned()
                        }
                    }
                };
                let mut page = body
                    .field(Field::new("Authentication", self.auth.clone()).help(user_note))
                    .checkbox(self.legacy.checkbox());
                if telnet {
                    return page;
                }
                page = page
                    .field(
                        Field::new("Jump", self.jump.clone()).help(
                            "Connect through a bastion jump host or another SSH session. Manage jump hosts in Settings > Jump Hosts.",
                        ),
                    )
                    .field(text(KEEPALIVE, &self.keepalive))
                    .field(text(SFTP_START, &self.sftp_start).help(
                        "The folder the file browser opens in. Empty: the CLI flavour's own (flash:/ for Cisco IOS), else your home folder.",
                    ));
                if self.agent_available {
                    page = page
                        .checkbox(self.agent_forwarding.checkbox())
                        .help("A forwarded agent can be used by the remote host's administrators.");
                }
                page
            }
            2 => self
                .terminal
                .render(body, &form, self.theme)
                .field(Field::new("CLI flavour", self.flavour.clone()).help(
                    "Which vendor's command line this device speaks. The command warning and Session Guard use it.",
                ))
                .checkbox(self.osc52.checkbox())
                .checkbox(self.record.checkbox())
                .help("Starts recording the session as soon as it connects; the REC pill shows it is on.")
                .checkbox(self.log_to_file.checkbox())
                .help("Starts a session log as soon as the session connects, in the default format from Settings > Session logs; the LOG pill shows it is on."),
            CONSOLE_PAGE => {
                let telnet = self.console_protocol.read(cx).selected() == "telnet";
                let page = body
                    .field(Field::new("Protocol", self.console_protocol.clone()).help(
                        "How the console reaches its terminal server.",
                    ))
                    .field(text(CONSOLE_HOST, &self.console_host))
                    .field(text(CONSOLE_PORT, &self.console_port))
                    .field(
                        Field::new("Login profile", self.console_auth.clone()).help(if telnet {
                            "Optional login sent at the terminal server's prompts."
                        } else {
                            "The terminal server login; its default jump applies."
                        }),
                    )
                    .field(text(CONSOLE_WAKE, &self.console_wake).help(
                        "How long to wait after connecting before sending the carriage return that wakes the console.",
                    ));
                if telnet {
                    page
                } else {
                    page.checkbox(self.console_legacy.checkbox())
                }
                .custom(self.clear_console_button())
            }
            SERIAL_PAGE => {
                let dialog = self.dialog.clone();
                let refresh = Button::new("session-serial-refresh", "Refresh", self.theme)
                    .variant(ButtonVariant::Quiet)
                    .on_click(move |_event, window, cx| {
                        let _ = dialog.update(cx, |dialog, dialog_cx| {
                            dialog.refresh_ports(window, dialog_cx);
                        });
                    });
                self.serial.render_into(body, &form, Some(refresh))
            }
            _ => self.render_forwards(body, cx),
        }
    }

    #[allow(clippy::too_many_lines)]
    fn render_forwards(&self, mut body: Form, cx: &gpui::App) -> Form {
        let list = self.forwards.borrow().clone();
        if list.is_empty() {
            body = body.status(
                "session-no-forwards",
                Tone::Muted,
                "No port forwards configured for this session. Forwards ride on this session's SSH connection.",
            );
        } else {
            for (index, fwd) in list.iter().enumerate() {
                let forwards_toggle = Rc::clone(&self.forwards);
                let forwards_remove = Rc::clone(&self.forwards);
                let hook_toggle = self.hook.clone();
                let hook_remove = self.hook.clone();
                let toggle_label = if fwd.enabled { "Disable" } else { "Enable" };
                let status = if fwd.enabled { "Enabled" } else { "Disabled" };
                body = body.field(
                    Field::row(fwd.spec())
                        .help(status)
                        .accessory(
                            Button::new(
                                SharedString::from(format!("session-fwd-toggle-{index}")),
                                toggle_label,
                                self.theme,
                            )
                            .on_click(move |_event, window, cx| {
                                if let Some(entry) = forwards_toggle.borrow_mut().get_mut(index) {
                                    entry.enabled = !entry.enabled;
                                }
                                hook_toggle.mark(window, cx);
                            }),
                        )
                        .accessory(
                            Button::new(
                                SharedString::from(format!("session-fwd-remove-{index}")),
                                "Remove",
                                self.theme,
                            )
                            .variant(ButtonVariant::Danger)
                            .on_click(move |_event, window, cx| {
                                let mut list = forwards_remove.borrow_mut();
                                if index < list.len() {
                                    list.remove(index);
                                }
                                drop(list);
                                hook_remove.mark(window, cx);
                            }),
                        ),
                );
            }
        }
        let dir = direction_from_str(self.fwd_direction.read(cx).selected());
        let mut add = Form::new()
            .field(Field::new("Type", self.fwd_direction.clone()))
            .field(Field::new("Local port", self.fwd_local_port.clone()));
        if dir != TunnelDirection::Dynamic {
            add = add
                .field(Field::new("Remote host", self.fwd_remote_host.clone()))
                .field(Field::new("Remote port", self.fwd_remote_port.clone()));
        }
        let forwards_add = Rc::clone(&self.forwards);
        let form_add = Rc::clone(&self.form);
        let hook_add = self.hook.clone();
        let dir_entity = self.fwd_direction.clone();
        let local_port_field = self.fwd_local_port.clone();
        let remote_host_field = self.fwd_remote_host.clone();
        let remote_port_field = self.fwd_remote_port.clone();
        add = add.field(Field::row("Add forward").accessory(
            Button::new("session-fwd-add", "Add forward", self.theme).on_click(
                move |_event, window, cx| {
                    let direction = direction_from_str(dir_entity.read(cx).selected());
                    let Ok(Some(local_port)) = parse_port(local_port_field.read(cx).text()) else {
                        form_add
                            .borrow_mut()
                            .refuse("Enter a local port from 1 to 65535.");
                        window.refresh();
                        return;
                    };
                    let (target_host, target_port) = if direction == TunnelDirection::Dynamic {
                        (None, None)
                    } else {
                        let host_raw = remote_host_field.read(cx).text().trim().to_owned();
                        let host = if host_raw.is_empty() {
                            "localhost".to_owned()
                        } else {
                            host_raw
                        };
                        let Ok(Some(remote_port)) = parse_port(remote_port_field.read(cx).text())
                        else {
                            form_add
                                .borrow_mut()
                                .refuse("Enter a remote port from 1 to 65535.");
                            window.refresh();
                            return;
                        };
                        (Some(host), Some(i64::from(remote_port)))
                    };
                    let mut entry = Tunnel {
                        id: fresh_forward_id(),
                        name: String::new(),
                        session_id: None,
                        host: None,
                        port: None,
                        credential_profile_id: None,
                        jump_host_id: None,
                        jump_session_id: None,
                        direction,
                        listen_host: "127.0.0.1".to_owned(),
                        listen_port: i64::from(local_port),
                        target_host,
                        target_port,
                        enabled: true,
                        auto_start: false,
                        auto_reconnect: false,
                        max_retries: 0,
                        created_at: 0,
                        updated_at: 0,
                    };
                    entry.name = entry.spec();
                    forwards_add.borrow_mut().push(entry);
                    local_port_field.update(cx, TextField::clear);
                    remote_port_field.update(cx, TextField::clear);
                    form_add.borrow_mut().clear_error();
                    hook_add.mark(window, cx);
                },
            ),
        ));
        body.section(Some("Add port forward"), add)
    }

    /// Empty the console fields; the equivalent of the old "Clear console access".
    fn clear_console_button(&self) -> Button {
        let dialog = self.dialog.clone();
        Button::new("session-console-clear", "Clear console access", self.theme).on_click(
            move |_event, window, cx| {
                let _ = dialog.update(cx, |dialog, dialog_cx| {
                    dialog.clear_console_fields(window, dialog_cx);
                });
            },
        )
    }

    /// Whether the form currently holds a Serial session.
    fn is_serial(&self, cx: &gpui::App) -> bool {
        self.protocol.read(cx).selected() == "serial"
    }
}

impl SessionDialog {
    /// Clear the console fields: host, port, wake delay, login profile and the
    /// legacy-algorithms switch.
    fn clear_console_fields(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.console_host.update(cx, TextField::clear);
        self.console_port.update(cx, TextField::clear);
        self.console_wake.update(cx, TextField::clear);
        self.console_auth
            .update(cx, |picker, picker_cx| picker.choose("", picker_cx));
        self.console_legacy.set(false);
        self.redraw(cx);
    }
}

impl EventEmitter<DialogEvent> for SessionDialog {}

impl Render for SessionDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
