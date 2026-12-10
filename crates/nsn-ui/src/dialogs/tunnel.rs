//! The New and Edit standalone SSH tunnel modal (`docs/11` M2-T9).

use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use nsn_core::{Tunnel, TunnelDirection, is_loopback_bind, limits};

use super::DialogEvent;
use super::form::{
    CheckRow, DirtyHook, FormState, Saving, SharedForm, auth_options, await_save,
    decode_session_jump, encode_session_jump, field, parse_host, parse_port, profile_jump_label,
    session_jump_options,
};
use crate::sessions_source::CatalogData;
use crate::tokens::Theme;
use crate::tunnels_source::TunnelsSource;
use crate::widgets::{
    Field, Form, Modal, ModalEvent, ModalSize, Picker, PickerEvent, PickerOption, TextField,
    TextFieldEvent,
};

const NAME: &str = "Name";
const HOST: &str = "SSH host";
const PORT: &str = "Port";
const LOCAL_PORT: &str = "Local port";
const REMOTE_HOST: &str = "Remote host";
const REMOTE_PORT: &str = "Remote port";
const BIND_ADDRESS: &str = "Bind address";
const MAX_RETRIES: &str = "Max retries";
const DEFAULT_AUTH: &str = "Default: agent, then ask for a password";

fn direction_of(value: &str) -> TunnelDirection {
    match value {
        "remote" => TunnelDirection::Remote,
        "dynamic" => TunnelDirection::Dynamic,
        _ => TunnelDirection::Local,
    }
}

fn fresh_id() -> String {
    let mut bytes = [0_u8; 16];
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().fold(String::with_capacity(32), |mut out, b| {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Modal that creates or edits a standalone SSH tunnel.
pub struct TunnelDialog {
    modal: Entity<Modal>,
    id: Option<String>,
    name: Entity<TextField>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    profile: Entity<Picker>,
    jump: Entity<Picker>,
    direction: Entity<Picker>,
    local_port: Entity<TextField>,
    remote_host: Entity<TextField>,
    remote_port: Entity<TextField>,
    bind_address: Entity<TextField>,
    auto_start: CheckRow,
    auto_reconnect: CheckRow,
    max_retries: Entity<TextField>,
    catalog: CatalogData,
    form: SharedForm,
    source: Rc<dyn TunnelsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl TunnelDialog {
    /// Build the dialog for creating (`edit` is `None`) or editing a standalone tunnel.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn new(
        edit: Option<&Tunnel>,
        catalog: &CatalogData,
        source: Rc<dyn TunnelsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(std::cell::RefCell::new(FormState::default()));
        let hook = DirtyHook::default();
        let name = field("tunnel-name", NAME, "Database tunnel", theme, cx);
        let host = field("tunnel-host", HOST, "bastion.example.net", theme, cx);
        let port = field("tunnel-port", PORT, "22", theme, cx);
        let named_profile = edit
            .and_then(|t| t.credential_profile_id.as_deref())
            .and_then(|id| catalog.profiles.iter().find(|p| p.id == id));
        let profile = cx.new(|picker_cx| {
            Picker::new(
                "tunnel-profile",
                "Profile",
                auth_options(&catalog.profiles, DEFAULT_AUTH),
                edit.and_then(|t| t.credential_profile_id.as_deref())
                    .unwrap_or(""),
                theme,
                picker_cx,
            )
        });
        let initial_jump = edit.map_or_else(String::new, |t| {
            encode_session_jump(
                t.jump_host_id.as_deref(),
                t.jump_session_id.as_deref(),
                false,
            )
        });
        let jump = cx.new(|picker_cx| {
            Picker::new(
                "tunnel-jump",
                "Jump",
                session_jump_options(
                    named_profile,
                    &catalog.snapshot.jump_hosts,
                    &catalog.snapshot.sessions,
                    &catalog.profiles,
                    None,
                ),
                &initial_jump,
                theme,
                picker_cx,
            )
        });
        let direction = cx.new(|picker_cx| {
            Picker::new(
                "tunnel-direction",
                "Type",
                vec![
                    PickerOption::new("local", "Local (-L)"),
                    PickerOption::new("remote", "Remote (-R)"),
                    PickerOption::new("dynamic", "Dynamic (-D SOCKS5)"),
                ],
                edit.map_or("local", |t| t.direction.as_str()),
                theme,
                picker_cx,
            )
        });
        let local_port = field("tunnel-local-port", LOCAL_PORT, "8080", theme, cx);
        let remote_host = field("tunnel-remote-host", REMOTE_HOST, "localhost", theme, cx);
        let remote_port = field("tunnel-remote-port", REMOTE_PORT, "5432", theme, cx);
        let bind_address = field("tunnel-bind", BIND_ADDRESS, "127.0.0.1", theme, cx);
        let max_retries = field("tunnel-retries", MAX_RETRIES, "5", theme, cx);
        let auto_start = CheckRow::new(
            "tunnel-auto-start",
            "Start automatically at launch",
            edit.is_some_and(|t| t.auto_start),
            cx,
        )
        .with_hook(&hook);
        let auto_reconnect = CheckRow::new(
            "tunnel-auto-reconnect",
            "Reconnect automatically",
            edit.is_none_or(|t| t.auto_reconnect),
            cx,
        )
        .with_hook(&hook);

        if let Some(t) = edit {
            name.update(cx, |f, fcx| f.set_text(&t.name, fcx));
            host.update(cx, |f, fcx| {
                f.set_text(t.host.as_deref().unwrap_or(""), fcx);
            });
            if let Some(p) = t.port {
                port.update(cx, |f, fcx| f.set_text(&p.to_string(), fcx));
            }
            local_port.update(cx, |f, fcx| f.set_text(&t.listen_port.to_string(), fcx));
            remote_host.update(cx, |f, fcx| {
                f.set_text(t.target_host.as_deref().unwrap_or("localhost"), fcx);
            });
            if let Some(rp) = t.target_port {
                remote_port.update(cx, |f, fcx| f.set_text(&rp.to_string(), fcx));
            }
            bind_address.update(cx, |f, fcx| f.set_text(&t.listen_host, fcx));
            max_retries.update(cx, |f, fcx| f.set_text(&t.max_retries.to_string(), fcx));
        } else {
            remote_host.update(cx, |f, fcx| f.set_text("localhost", fcx));
            bind_address.update(cx, |f, fcx| f.set_text("127.0.0.1", fcx));
            max_retries.update(cx, |f, fcx| f.set_text("5", fcx));
        }

        let body = Body {
            form: Rc::clone(&form),
            name: name.clone(),
            host: host.clone(),
            port: port.clone(),
            profile: profile.clone(),
            jump: jump.clone(),
            direction: direction.clone(),
            local_port: local_port.clone(),
            remote_host: remote_host.clone(),
            remote_port: remote_port.clone(),
            bind_address: bind_address.clone(),
            auto_start: auto_start.clone(),
            auto_reconnect: auto_reconnect.clone(),
            max_retries: max_retries.clone(),
        };
        let title = if edit.is_some() {
            "Edit tunnel"
        } else {
            "New tunnel"
        };
        let modal = cx.new(|modal_cx| {
            Modal::form(
                "tunnel",
                title,
                "Cancel",
                "Save",
                move |_window, cx| body.render(cx),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("A persistent SSH port forward managed in the background")
            .with_confirm_keeps_open()
            .with_focusable(name.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(host.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(port.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(profile.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(jump.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(direction.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(local_port.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(remote_host.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(remote_port.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(bind_address.read(modal_cx).focus_handle(modal_cx))
            .with_focusable(auto_start.focus())
            .with_focusable(auto_reconnect.focus())
            .with_focusable(max_retries.read(modal_cx).focus_handle(modal_cx))
        });
        hook.attach(&modal);

        let mut subscriptions = vec![
            cx.subscribe_in(
                &modal,
                window,
                |this, _modal, event: &ModalEvent, window, cx| {
                    this.on_modal_event(*event, window, cx);
                },
            ),
            cx.subscribe_in(
                &profile,
                window,
                |this, _picker, _event: &PickerEvent, window, cx| {
                    this.relabel_jump(window, cx);
                    this.edited(cx);
                },
            ),
        ];
        for picker in [&jump, &direction] {
            subscriptions.push(cx.subscribe_in(
                picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
            ));
        }
        for text in [
            &name,
            &host,
            &port,
            &local_port,
            &remote_host,
            &remote_port,
            &bind_address,
            &max_retries,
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

        Self {
            modal,
            id: edit.map(|t| t.id.clone()),
            name,
            host,
            port,
            profile,
            jump,
            direction,
            local_port,
            remote_host,
            remote_port,
            bind_address,
            auto_start,
            auto_reconnect,
            max_retries,
            catalog: catalog.clone(),
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// Show the dialog with the name field focused.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the host window's inert page and tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    fn relabel_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.profile.read(cx).selected();
        let profile = self.catalog.profiles.iter().find(|p| p.id == chosen);
        let resolved = profile_jump_label(
            profile,
            &self.catalog.snapshot.jump_hosts,
            &self.catalog.snapshot.sessions,
        );
        self.jump.update(cx, |picker, picker_cx| {
            picker.set_default_label(
                format!("Inherit from profile ({resolved})"),
                window,
                picker_cx,
            );
        });
    }

    /// Validate fields and save through [`TunnelsSource`].
    #[allow(clippy::too_many_lines)]
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            self.refuse(
                NAME,
                "Give the tunnel a name.",
                &self.name.clone(),
                window,
                cx,
            );
            return;
        }
        let host = match parse_host(self.host.read(cx).text()) {
            Ok(host) => host,
            Err(text) => {
                self.refuse(HOST, text, &self.host.clone(), window, cx);
                return;
            }
        };
        let port = match parse_port(self.port.read(cx).text()) {
            Ok(port) => port.unwrap_or(22),
            Err(text) => {
                self.refuse(PORT, text, &self.port.clone(), window, cx);
                return;
            }
        };
        let direction = direction_of(self.direction.read(cx).selected());
        let local_port = match parse_port(self.local_port.read(cx).text()) {
            Ok(Some(port)) => port,
            Ok(None) => {
                self.refuse(
                    LOCAL_PORT,
                    "Enter a local port from 1 to 65535.",
                    &self.local_port.clone(),
                    window,
                    cx,
                );
                return;
            }
            Err(text) => {
                self.refuse(LOCAL_PORT, text, &self.local_port.clone(), window, cx);
                return;
            }
        };
        let bind_address = {
            let raw = self.bind_address.read(cx).text().trim().to_owned();
            if raw.is_empty() {
                "127.0.0.1".to_owned()
            } else {
                raw
            }
        };
        if matches!(direction, TunnelDirection::Local | TunnelDirection::Dynamic)
            && !is_loopback_bind(&bind_address)
        {
            self.refuse(
                BIND_ADDRESS,
                "Bind address must be loopback (127.0.0.1, ::1, or localhost).",
                &self.bind_address.clone(),
                window,
                cx,
            );
            return;
        }
        let (target_host, target_port) = if direction == TunnelDirection::Dynamic {
            (None, None)
        } else {
            let rhost = self.remote_host.read(cx).text().trim().to_owned();
            let rhost = if rhost.is_empty() {
                "localhost".to_owned()
            } else {
                rhost
            };
            let rport = match parse_port(self.remote_port.read(cx).text()) {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.refuse(
                        REMOTE_PORT,
                        "Enter a remote port from 1 to 65535.",
                        &self.remote_port.clone(),
                        window,
                        cx,
                    );
                    return;
                }
                Err(text) => {
                    self.refuse(REMOTE_PORT, text, &self.remote_port.clone(), window, cx);
                    return;
                }
            };
            (Some(rhost), Some(i64::from(rport)))
        };
        let max_retries = {
            let raw = self.max_retries.read(cx).text().trim();
            if raw.is_empty() {
                5
            } else if let Ok(n) = raw.parse::<i64>()
                && limits::TUNNEL_MAX_RETRIES.contains(&n)
            {
                n
            } else {
                self.refuse(
                    MAX_RETRIES,
                    "Max retries must be a whole number from 0 to 100 (0 for unlimited).",
                    &self.max_retries.clone(),
                    window,
                    cx,
                );
                return;
            }
        };
        let profile_val = self.profile.read(cx).selected();
        let credential_profile_id = (!profile_val.is_empty()).then(|| profile_val.to_owned());
        let (jump_host_id, jump_session_id, _) = decode_session_jump(self.jump.read(cx).selected());

        let tunnel = Tunnel {
            id: self.id.clone().unwrap_or_else(fresh_id),
            name: name.clone(),
            session_id: None,
            host: Some(host),
            port: Some(i64::from(port)),
            credential_profile_id,
            jump_host_id,
            jump_session_id,
            direction,
            listen_host: bind_address,
            listen_port: i64::from(local_port),
            target_host,
            target_port,
            enabled: true,
            auto_start: self.auto_start.is_on(),
            auto_reconnect: self.auto_reconnect.is_on(),
            max_retries,
            created_at: 0,
            updated_at: 0,
        };
        let note = format!("Saved tunnel {name}");
        let reply = self.source.save(tunnel);
        await_save(self, reply, note, window, cx);
    }

    fn refuse(
        &mut self,
        label: &'static str,
        text: &str,
        entity: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        entity.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
        let handle = entity.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.form.borrow_mut().refuse_field(label, text);
        self.redraw(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error() {
            for entity in [
                &self.name,
                &self.host,
                &self.port,
                &self.local_port,
                &self.remote_host,
                &self.remote_port,
                &self.bind_address,
                &self.max_retries,
            ] {
                entity.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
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

impl Saving for TunnelDialog {
    fn form(&self) -> &SharedForm {
        &self.form
    }

    fn modal_entity(&self) -> &Entity<Modal> {
        &self.modal
    }

    fn set_outcome(&mut self, outcome: DialogEvent) {
        self.outcome = Some(outcome);
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

struct Body {
    form: SharedForm,
    name: Entity<TextField>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    profile: Entity<Picker>,
    jump: Entity<Picker>,
    direction: Entity<Picker>,
    local_port: Entity<TextField>,
    remote_host: Entity<TextField>,
    remote_port: Entity<TextField>,
    bind_address: Entity<TextField>,
    auto_start: CheckRow,
    auto_reconnect: CheckRow,
    max_retries: Entity<TextField>,
}

impl Body {
    fn render(&self, cx: &gpui::App) -> Form {
        let form = self.form.borrow();
        let text = |label: &'static str, entity: &Entity<TextField>| {
            Field::new(label, entity.clone()).error(form.field_error(label))
        };
        let dynamic = direction_of(self.direction.read(cx).selected()) == TunnelDirection::Dynamic;
        let mut body = Form::new()
            .error(form.form_error())
            .field(text(NAME, &self.name))
            .field(text(HOST, &self.host))
            .field(text(PORT, &self.port))
            .field(Field::new("Profile", self.profile.clone()))
            .field(Field::new("Jump", self.jump.clone()))
            .field(Field::new("Type", self.direction.clone()))
            .field(text(LOCAL_PORT, &self.local_port));
        if !dynamic {
            body = body
                .field(text(REMOTE_HOST, &self.remote_host))
                .field(text(REMOTE_PORT, &self.remote_port));
        }
        body.field(
            text(BIND_ADDRESS, &self.bind_address)
                .help("Loopback only for local and dynamic forwards (default 127.0.0.1)."),
        )
        .checkbox(self.auto_start.checkbox())
        .checkbox(self.auto_reconnect.checkbox())
        .field(text(MAX_RETRIES, &self.max_retries).help("0 for unlimited retries; default 5."))
    }
}

impl EventEmitter<DialogEvent> for TunnelDialog {}

impl Render for TunnelDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
