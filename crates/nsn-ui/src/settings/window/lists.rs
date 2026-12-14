//! The sections that are lists or actions rather than values: credential
//! profiles, trusted hosts, snippets and the vault. Each reuses the
//! application's dialogs, hosted by the settings window.

use std::rc::Rc;

use gpui::{AppContext, Context, Entity, EventEmitter, SharedString, Window};
use nsn_backend::{DeviceKeyAvailability, Snippet, TunnelEvent, TunnelSnapshot};
use nsn_core::{CredentialKind, CredentialProfile, HostKeyRecord, JumpHost, Tunnel};

use super::{Hosted, HostedDialog, SettingsWindow, SettingsWindowEvent};
use crate::dialogs::{
    ChangePasswordDialog, DeleteDialog, DeleteTarget, DialogEvent, JumpHostDialog, ProfileDialog,
    SnippetDialog, TunnelDialog, UnpinDialog, VaultDialog, VaultDialogKind,
};
use crate::inbox::event_channel;
use crate::shell::format_date;
use crate::widgets::{
    Button, ButtonVariant, Checkbox, Control, Field, Form, Modal, ModalEvent, TextField, Tone,
};

/// What the user types to clear every trusted host key.
pub const CLEAR_CONFIRMATION: &str = "clear all";

/// Whether the trusted key `key` matches the lower-case `filter`: its host and
/// port, key type or fingerprint contains it. An empty filter matches all.
fn host_key_matches(key: &HostKeyRecord, filter: &str) -> bool {
    filter.is_empty()
        || [
            format!("{}:{}", key.endpoint_host, key.endpoint_port),
            key.key_type.clone(),
            key.fingerprint_sha256.as_str().to_owned(),
        ]
        .iter()
        .any(|text| text.to_lowercase().contains(filter))
}

const fn kind_label(kind: CredentialKind) -> &'static str {
    match kind {
        CredentialKind::Password => "Password",
        CredentialKind::Key => "Private key",
        CredentialKind::Agent => "SSH agent",
        CredentialKind::Certificate => "Certificate",
    }
}

impl SettingsWindow {
    /// Read the profiles, the trusted keys, the snippets and the vault's
    /// state again.
    pub fn reload_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sessions) = &self.services.sessions {
            let reply = sessions.load();
            cx.spawn_in(window, async move |this, cx| {
                let outcome = reply.await;
                let _ = this.update(cx, |this, cx| {
                    match outcome {
                        Ok(Ok(data)) => {
                            this.saved_sessions = data
                                .snapshot
                                .sessions
                                .iter()
                                .map(|session| (session.id.clone(), session.name.clone()))
                                .collect();
                            this.jump_hosts.clone_from(&data.snapshot.jump_hosts);
                            this.profiles.clone_from(&data.profiles);
                            this.catalog = data;
                        }
                        Ok(Err(failure)) => this.list_error = Some(failure.text),
                        Err(_) => {}
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        if let Some(host_keys) = &self.services.host_keys {
            let reply = host_keys.all();
            cx.spawn_in(window, async move |this, cx| {
                let outcome = reply.await;
                let _ = this.update(cx, |this, cx| {
                    match outcome {
                        Ok(Ok(keys)) => this.host_keys = keys,
                        Ok(Err(failure)) => this.list_error = Some(failure.text),
                        Err(_) => {}
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        if let Some(snippets) = &self.services.snippets {
            let reply = snippets.list();
            cx.spawn_in(window, async move |this, cx| {
                let outcome = reply.await;
                let _ = this.update(cx, |this, cx| {
                    match outcome {
                        Ok(Ok(snippets)) => this.snippets = snippets,
                        Ok(Err(failure)) => this.list_error = Some(failure.text),
                        Err(_) => {}
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        self.reload_recordings(window, cx);
        self.reload_layouts(window, cx);
        self.reload_session_logs(window, cx);
        self.reload_highlights(window, cx);
        self.reload_mapped_keys(window, cx);
        self.reload_clipboard(window, cx);
        self.reload_tunnels(window, cx);
        self.reload_ai(window, cx);
        self.refresh_vault(window, cx);
    }

    fn reload_tunnels(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tunnels) = &self.services.tunnels else {
            return;
        };
        let reply = tunnels.list();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Ok(list)) => {
                        this.tunnels = list
                            .into_iter()
                            .filter(|snap| snap.tunnel.is_standalone())
                            .collect();
                    }
                    Ok(Err(failure)) => this.list_error = Some(failure.text),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_vault(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = &self.services.vault else {
            return;
        };
        let reply = vault.info();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(info)) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    this.vault = Some(info);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Follow the vault and tunnels as they change.
    pub(super) fn watch_vault(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tunnels) = self.services.tunnels.as_ref() {
            let (sender, queue) = event_channel::<TunnelEvent>();
            tunnels.watch(sender);
            let queue = Rc::new(queue);
            cx.spawn_in(window, async move |this, cx| {
                while queue.next().await.is_ok() {
                    if this
                        .update_in(cx, |this, window, cx| this.reload_tunnels(window, cx))
                        .is_err()
                    {
                        return;
                    }
                }
            })
            .detach();
        }
        let Some(vault) = self.services.vault.as_ref() else {
            return;
        };
        let (sender, queue) = event_channel();
        vault.watch(sender);
        let queue = Rc::new(queue);
        cx.spawn_in(window, async move |this, cx| {
            while queue.next().await.is_ok() {
                if this
                    .update_in(cx, |this, window, cx| this.refresh_vault(window, cx))
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }

    pub(super) fn present<D: EventEmitter<DialogEvent>>(
        &mut self,
        dialog: &Entity<D>,
        kind: Hosted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(
            dialog,
            window,
            |this, _dialog, event: &DialogEvent, window, cx| {
                this.on_dialog_event(event, window, cx);
            },
        );
        self.dialog = Some(HostedDialog {
            kind,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn on_dialog_event(
        &mut self,
        event: &DialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let DialogEvent::NeedsVault(kind) = event {
            self.park_for_vault(*kind, window, cx);
            return;
        }
        let finished = self.dialog.take();
        if let DialogEvent::Answered { note } = event {
            self.note = note.clone().map(SharedString::from);
            if matches!(
                finished.as_ref().map(|hosted| &hosted.kind),
                Some(
                    Hosted::Profile(_)
                        | Hosted::JumpHost(_)
                        | Hosted::Tunnel(_)
                        | Hosted::Delete(_)
                        | Hosted::Snippet(_)
                        | Hosted::Highlight(_)
                        | Hosted::HighlightImport(_)
                        | Hosted::Import(_)
                        | Hosted::NetStacksImport(_)
                        | Hosted::MappedKey(_)
                        | Hosted::PastePreset(_)
                )
            ) {
                cx.emit(SettingsWindowEvent::CatalogChanged);
            }
        }
        if matches!(
            finished.as_ref().map(|hosted| &hosted.kind),
            Some(Hosted::Vault(_))
        ) && let Some(parked) = self.parked.take()
        {
            // The form that asked for the vault comes back, and saves again
            // when the vault is open now.
            let opened = matches!(event, DialogEvent::Answered { .. });
            if let Hosted::Profile(profile) = &parked.kind {
                profile.update(cx, |profile, profile_cx| {
                    profile.resume(opened, window, profile_cx);
                });
            } else if let Hosted::NetStacksImport(import) = &parked.kind {
                import.update(cx, |import, import_cx| {
                    import.resume(opened, window, import_cx);
                });
            }
            self.dialog = Some(parked);
        }
        self.dialog_finished(window, cx);
    }

    /// A modal closed: read what it may have changed and take the keyboard back.
    pub(super) fn dialog_finished(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .dialog
            .as_ref()
            .is_some_and(|hosted| matches!(hosted.kind, Hosted::Alert(_)))
        {
            self.dialog = None;
        }
        if self.dialog.is_none() {
            let focus = self.root_focus.clone();
            window.focus(&focus, cx);
        }
        self.reload_lists(window, cx);
        cx.notify();
    }

    fn park_for_vault(
        &mut self,
        kind: VaultDialogKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.dialog.take() else {
            return;
        };
        self.parked = Some(active);
        self.open_vault_dialog(kind, window, cx);
        if self.dialog.is_none() {
            // The vault modal could not open; the form stays and shows its message.
            self.dialog = self.parked.take();
        }
    }

    pub(super) fn open_vault_dialog(
        &mut self,
        kind: VaultDialogKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(source), Some(info)) = (self.services.vault.clone(), self.vault.clone()) else {
            return;
        };
        let theme = self.theme;
        let dialog =
            cx.new(|dialog_cx| VaultDialog::new(kind, &info, source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Vault(dialog.clone()), window, cx);
    }

    pub(super) fn can_open(&self) -> bool {
        self.dialog.is_none()
    }

    // ----- credential profiles -----------------------------------------

    fn open_profile(
        &mut self,
        edit: Option<&CredentialProfile>,
        duplicate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.sessions.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let settings = self.model.read(cx).settings().clone();
        let catalog = self.catalog.clone();
        let dialog = cx.new(|dialog_cx| match (edit, duplicate) {
            (Some(original), true) => ProfileDialog::duplicate(
                original, &catalog, &settings, source, theme, window, dialog_cx,
            ),
            (edit, _) => {
                ProfileDialog::new(edit, &catalog, &settings, source, theme, window, dialog_cx)
            }
        });
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Profile(dialog.clone()), window, cx);
    }

    fn delete_profile(
        &mut self,
        profile: &CredentialProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.sessions.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let target = DeleteTarget::Profile {
            id: profile.id.clone(),
            name: profile.name.clone(),
        };
        let dialog =
            cx.new(|dialog_cx| DeleteDialog::new(vec![target], source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Delete(dialog.clone()), window, cx);
    }

    pub(super) fn profiles_form(&mut self, cx: &mut Context<Self>) -> Form {
        let theme = self.theme;
        let mut rows = Form::new();
        if self.profiles.is_empty() {
            rows = rows.status(
                "settings-no-profiles",
                Tone::Muted,
                "No credential profiles yet. A profile keeps a user and a password or key for many sessions.",
            );
        }
        for profile in self.profiles.clone() {
            let detail = match &profile.username {
                Some(user) => format!("{} \u{b7} {user}", kind_label(profile.kind)),
                None => kind_label(profile.kind).to_owned(),
            };
            let (edit, copy, delete) = (profile.clone(), profile.clone(), profile.clone());
            rows = rows.field(
                Field::row(profile.name.clone())
                    .help(detail)
                    .accessory(
                        Button::new(
                            SharedString::from(format!("profile-edit-{}", profile.id)),
                            "Edit…",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.open_profile(Some(&edit), false, window, cx);
                            },
                        )),
                    )
                    .accessory(
                        Button::new(
                            SharedString::from(format!("profile-duplicate-{}", profile.id)),
                            "Duplicate…",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.open_profile(Some(&copy), true, window, cx);
                            },
                        )),
                    )
                    .accessory(
                        Button::new(
                            SharedString::from(format!("profile-delete-{}", profile.id)),
                            "Delete…",
                            theme,
                        )
                        .variant(ButtonVariant::Danger)
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.delete_profile(&delete, window, cx);
                            },
                        )),
                    ),
            );
        }
        Form::new()
            .section(Some("Credential profiles"), rows)
            .section(
                None::<SharedString>,
                Form::new().field(
                    Field::row("New credential profile")
                        .help("Secrets are stored in the vault, never in the session list.")
                        .accessory(Button::new("profile-new", "New Profile…", theme).on_click(
                            cx.listener(|this, _event, window, cx| {
                                this.open_profile(None, false, window, cx);
                            }),
                        )),
                ),
            )
    }

    // ----- jump hosts ------------------------------------------------

    /// The jump hosts listed on the Jump Hosts page.
    #[must_use]
    pub fn jump_hosts(&self) -> &[JumpHost] {
        &self.jump_hosts
    }

    /// Open the New or Edit jump host modal.
    pub fn open_jump_host_dialog(
        &mut self,
        edit: Option<&JumpHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_jump_host(edit, window, cx);
    }

    fn open_jump_host(
        &mut self,
        edit: Option<&JumpHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.sessions.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let jump_hosts = self.jump_hosts.clone();
        let profiles = self.profiles.clone();
        let dialog = cx.new(|dialog_cx| {
            JumpHostDialog::new(
                edit,
                &jump_hosts,
                &profiles,
                source,
                theme,
                window,
                dialog_cx,
            )
        });
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::JumpHost(dialog.clone()), window, cx);
    }

    fn delete_jump_host(&mut self, hop: &JumpHost, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.sessions.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let target = DeleteTarget::JumpHost {
            id: hop.id.clone(),
            name: hop.name.clone(),
        };
        let dialog =
            cx.new(|dialog_cx| DeleteDialog::new(vec![target], source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Delete(dialog.clone()), window, cx);
    }

    pub(super) fn jump_hosts_form(&mut self, cx: &mut Context<Self>) -> Form {
        let theme = self.theme;
        let mut rows = Form::new();
        if self.jump_hosts.is_empty() {
            rows = rows.status(
                "settings-no-jump-hosts",
                Tone::Muted,
                "No jump hosts yet. A jump host is a bastion server used to reach internal devices.",
            );
        }
        for hop in self.jump_hosts.clone() {
            let user = hop
                .credential_profile_id
                .as_deref()
                .and_then(|id| self.profiles.iter().find(|p| p.id == id))
                .and_then(|p| p.username.as_deref())
                .filter(|u| !u.is_empty());
            let endpoint = match user {
                Some(user) => format!("{user}@{}:{}", hop.host, hop.port),
                None => format!("{}:{}", hop.host, hop.port),
            };
            let detail = match hop
                .parent_jump_host_id
                .as_deref()
                .and_then(|id| self.jump_hosts.iter().find(|parent| parent.id == id))
            {
                Some(parent) => format!("{endpoint} \u{b7} via {}", parent.name),
                None => endpoint,
            };
            let (edit, delete) = (hop.clone(), hop.clone());
            rows = rows.field(
                Field::row(hop.name.clone())
                    .help(detail)
                    .accessory(
                        Button::new(
                            SharedString::from(format!("jump-host-edit-{}", hop.id)),
                            "Edit…",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.open_jump_host(Some(&edit), window, cx);
                            },
                        )),
                    )
                    .accessory(
                        Button::new(
                            SharedString::from(format!("jump-host-delete-{}", hop.id)),
                            "Delete…",
                            theme,
                        )
                        .variant(ButtonVariant::Danger)
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.delete_jump_host(&delete, window, cx);
                            },
                        )),
                    ),
            );
        }
        Form::new()
            .section(Some("Jump hosts"), rows)
            .section(
                None::<SharedString>,
                Form::new().field(
                    Field::row("New jump host")
                        .help("Bastions can be chained up to 8 hops and selected on any session or profile.")
                        .accessory(
                            Button::new("jump-host-new", "New Jump Host…", theme).on_click(
                                cx.listener(|this, _event, window, cx| {
                                    this.open_jump_host(None, window, cx);
                                }),
                            ),
                        ),
                ),
            )
    }

    // ----- tunnels ---------------------------------------------------

    /// The standalone tunnels listed on the Tunnels page.
    #[must_use]
    pub fn tunnels(&self) -> &[TunnelSnapshot] {
        &self.tunnels
    }

    /// Open the New or Edit standalone tunnel modal.
    pub fn open_tunnel_dialog(
        &mut self,
        edit: Option<&Tunnel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.tunnels.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let catalog = self.catalog.clone();
        let dialog =
            cx.new(|dialog_cx| TunnelDialog::new(edit, &catalog, source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Tunnel(dialog.clone()), window, cx);
    }

    fn delete_tunnel(&mut self, tunnel: &Tunnel, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.tunnels.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let id = tunnel.id.clone();
        let name = tunnel.name.clone();
        let body_text = format!("Tunnel {name} ({}) is stopped and removed.", tunnel.spec());
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "settings-delete-tunnel",
                format!("Delete tunnel {name}?"),
                "Cancel",
                "Delete",
                move |_window, _cx| Form::new().text(body_text.clone()),
                theme,
                modal_cx,
            )
            .with_danger()
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            move |this, _modal, event: &ModalEvent, window, cx| {
                if *event == ModalEvent::Confirmed {
                    let reply = source.delete(&id);
                    let deleted_name = name.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = reply.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            match outcome {
                                Ok(Ok(())) => {
                                    this.note = Some(SharedString::from(format!(
                                        "Deleted tunnel {deleted_name}"
                                    )));
                                }
                                Ok(Err(failure)) => this.list_error = Some(failure.text),
                                Err(_) => {}
                            }
                            this.dialog_finished(window, cx);
                        });
                    })
                    .detach();
                } else {
                    this.dialog_finished(window, cx);
                }
            },
        );
        let opener = self.root_focus.clone();
        modal.update(cx, |modal, modal_cx| {
            modal.open(&opener, window, modal_cx);
        });
        self.dialog = Some(HostedDialog {
            kind: Hosted::Alert(modal),
            _subscription: subscription,
        });
        cx.notify();
    }

    fn toggle_tunnel(
        &mut self,
        id: &str,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.tunnels.clone() else {
            return;
        };
        let reply = if active {
            source.stop(id)
        } else {
            source.start(id)
        };
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Err(failure)) = outcome {
                    this.list_error = Some(failure.text);
                }
                this.reload_tunnels(window, cx);
            });
        })
        .detach();
    }

    pub(super) fn tunnels_form(&mut self, cx: &mut Context<Self>) -> Form {
        let theme = self.theme;
        let mut rows = Form::new();
        if self.tunnels.is_empty() {
            rows = rows.status(
                "settings-no-tunnels",
                Tone::Muted,
                "No standalone tunnels yet. Create one to forward local, remote, or SOCKS5 ports persistently.",
            );
        }
        for snap in self.tunnels.clone() {
            let active = snap.status.is_active();
            let toggle_label = if active { "Stop" } else { "Start" };
            let detail = match &snap.last_error {
                Some(err) => format!(
                    "{} \u{b7} {} via {} \u{b7} {err}",
                    snap.status.label(),
                    snap.tunnel.spec(),
                    snap.via_host
                ),
                None => format!(
                    "{} \u{b7} {} via {}",
                    snap.status.label(),
                    snap.tunnel.spec(),
                    snap.via_host
                ),
            };
            let (id_toggle, edit, delete) = (
                snap.tunnel.id.clone(),
                snap.tunnel.clone(),
                snap.tunnel.clone(),
            );
            rows = rows.field(
                Field::row(snap.tunnel.name.clone())
                    .help(detail)
                    .accessory(
                        Button::new(
                            SharedString::from(format!("tunnel-toggle-{}", snap.tunnel.id)),
                            toggle_label,
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.toggle_tunnel(&id_toggle, active, window, cx);
                            },
                        )),
                    )
                    .accessory(
                        Button::new(
                            SharedString::from(format!("tunnel-edit-{}", snap.tunnel.id)),
                            "Edit…",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.open_tunnel_dialog(Some(&edit), window, cx);
                            },
                        )),
                    )
                    .accessory(
                        Button::new(
                            SharedString::from(format!("tunnel-delete-{}", snap.tunnel.id)),
                            "Delete…",
                            theme,
                        )
                        .variant(ButtonVariant::Danger)
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.delete_tunnel(&delete, window, cx);
                            },
                        )),
                    ),
            );
        }
        Form::new()
            .section(Some("Standalone tunnels"), rows)
            .section(
                None::<SharedString>,
                Form::new().field(
                    Field::row("New tunnel")
                        .help("Local (-L), Remote (-R), and Dynamic SOCKS5 (-D) tunnels share SSH connections per host.")
                        .accessory(
                            Button::new("tunnel-new", "New Tunnel…", theme).on_click(
                                cx.listener(|this, _event, window, cx| {
                                    this.open_tunnel_dialog(None, window, cx);
                                }),
                            ),
                        ),
                ),
            )
    }

    // ----- trusted hosts ---------------------------------------------

    fn unpin(&mut self, key: HostKeyRecord, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.host_keys.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let dialog = cx.new(|dialog_cx| UnpinDialog::new(key, source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Unpin(dialog.clone()), window, cx);
    }

    /// Ask, with a typed confirmation, before forgetting every trusted key.
    pub fn confirm_clear_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.host_keys.clone() else {
            return;
        };
        if !self.can_open() || self.host_keys.is_empty() {
            return;
        }
        let count = self.host_keys.len();
        let consequence = format!(
            "All {count} trusted host keys are forgotten. Every host asks about its key again at the next connection. Type \u{201c}{CLEAR_CONFIRMATION}\u{201d} to confirm."
        );
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "settings-clear-hosts",
                "Clear all trusted host keys?",
                "Cancel",
                "Clear All",
                move |_window, _cx| Form::new().text(consequence.clone()),
                self.theme,
                modal_cx,
            )
            .with_danger()
            .with_typed_confirmation(
                CLEAR_CONFIRMATION,
                format!("Type \u{201c}{CLEAR_CONFIRMATION}\u{201d} to confirm"),
                CLEAR_CONFIRMATION,
                modal_cx,
            )
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            move |this, _modal, event: &ModalEvent, window, cx| {
                if *event == ModalEvent::Confirmed {
                    let reply = source.clear();
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = reply.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.note = Some(SharedString::from(match outcome {
                                Ok(Ok(())) => "Cleared every trusted host key".to_owned(),
                                Ok(Err(failure)) => failure.text,
                                Err(_) => "The trust store did not answer.".to_owned(),
                            }));
                            this.reload_lists(window, cx);
                        });
                    })
                    .detach();
                }
                this.dialog_finished(window, cx);
            },
        );
        let opener = self.root_focus.clone();
        modal.update(cx, |modal, modal_cx| modal.open(&opener, window, modal_cx));
        self.dialog = Some(HostedDialog {
            kind: Hosted::Alert(modal),
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The typed-confirmation alert that is open, for tests.
    #[must_use]
    pub fn alert(&self) -> Option<Entity<Modal>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::Alert(modal)) => Some(modal.clone()),
            _ => None,
        }
    }

    /// The field that narrows the Trusted Hosts list.
    #[must_use]
    pub fn host_filter(&self) -> Entity<TextField> {
        self.host_filter.clone()
    }

    /// The trusted keys as last read.
    #[must_use]
    pub fn host_keys(&self) -> &[HostKeyRecord] {
        &self.host_keys
    }

    pub(super) fn host_keys_form(&mut self, cx: &mut Context<Self>) -> Form {
        let theme = self.theme;
        let mut rows = Form::new();
        if self.host_keys.is_empty() {
            rows = rows.status(
                "settings-no-host-keys",
                Tone::Muted,
                "No host keys are trusted yet. A host's key is trusted when you accept it at the first connection.",
            );
        }
        let filter = self.host_filter.read(cx).text().trim().to_lowercase();
        if !self.host_keys.is_empty() {
            rows = rows.field(Field::new(
                "Filter",
                Control::Text(self.host_filter.clone()),
            ));
        }
        let shown = self
            .host_keys
            .iter()
            .filter(|key| host_key_matches(key, &filter))
            .cloned()
            .collect::<Vec<_>>();
        if shown.is_empty() && !self.host_keys.is_empty() {
            rows = rows.status(
                "settings-no-host-key-match",
                Tone::Muted,
                "No trusted host key matches the filter.",
            );
        }
        for key in shown {
            let id = format!(
                "host-unpin-{}-{}-{}",
                key.endpoint_host,
                key.endpoint_port,
                key.fingerprint_sha256.as_str()
            );
            let unpin = key.clone();
            rows = rows.field(
                Field::row(format!("{}:{}", key.endpoint_host, key.endpoint_port))
                    .help(format!(
                        "{} {} \u{b7} first seen {}",
                        key.key_type,
                        key.fingerprint_sha256.as_str(),
                        format_date(key.first_seen)
                    ))
                    .accessory(
                        Button::new(SharedString::from(id), "Unpin…", theme).on_click(cx.listener(
                            move |this, _event, window, cx| this.unpin(unpin.clone(), window, cx),
                        )),
                    ),
            );
        }
        let mut form = Form::new().section(Some("Trusted host keys"), rows);
        if !self.host_keys.is_empty() {
            form = form.section(
                None::<SharedString>,
                Form::new().field(
                    Field::row("Clear all")
                        .help("Forget every trusted key; each host asks again at its next connection.")
                        .accessory(
                            Button::new("hosts-clear", "Clear All…", theme)
                                .variant(ButtonVariant::Danger)
                                .on_click(cx.listener(|this, _event, window, cx| {
                                    this.confirm_clear_hosts(window, cx);
                                })),
                        ),
                ),
            );
        }
        form
    }

    // ----- snippets --------------------------------------------------

    fn open_snippet(
        &mut self,
        edit: Option<Snippet>,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.snippets.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let dialog = cx.new(|dialog_cx| match (edit, delete) {
            (Some(snippet), true) => {
                SnippetDialog::delete(snippet, source, theme, window, dialog_cx)
            }
            (edit, _) => SnippetDialog::edit(edit, source, theme, window, dialog_cx),
        });
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Snippet(dialog.clone()), window, cx);
    }

    pub(super) fn snippets_form(&mut self, cx: &mut Context<Self>) -> Form {
        let theme = self.theme;
        let mut rows = Form::new();
        if self.snippets.is_empty() {
            rows = rows.status(
                "settings-no-snippets",
                Tone::Muted,
                "No snippets yet. A snippet is text you insert at the prompt.",
            );
        }
        for snippet in self.snippets.clone() {
            let first_line = snippet.body.lines().next().unwrap_or_default().to_owned();
            let mut detail = first_line;
            if let Some(folder) = &snippet.folder {
                detail = format!("{folder} \u{b7} {detail}");
            }
            if let Some(host) = &snippet.host_filter {
                detail = format!("{detail} \u{b7} only on {host}");
            }
            let (edit, delete) = (snippet.clone(), snippet.clone());
            rows = rows.field(
                Field::row(snippet.name.clone())
                    .help(detail)
                    .accessory(
                        Button::new(
                            SharedString::from(format!("snippet-edit-{}", snippet.id)),
                            "Edit…",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.open_snippet(Some(edit.clone()), false, window, cx);
                            },
                        )),
                    )
                    .accessory(
                        Button::new(
                            SharedString::from(format!("snippet-delete-{}", snippet.id)),
                            "Delete…",
                            theme,
                        )
                        .variant(ButtonVariant::Danger)
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.open_snippet(Some(delete.clone()), true, window, cx);
                            },
                        )),
                    ),
            );
        }
        Form::new().section(Some("Snippets"), rows).section(
            None::<SharedString>,
            Form::new().field(
                Field::row("New snippet")
                    .help("Snippets are stored unencrypted. Do not put passwords in them.")
                    .accessory(Button::new("snippet-new", "New Snippet…", theme).on_click(
                        cx.listener(|this, _event, window, cx| {
                            this.open_snippet(None, false, window, cx);
                        }),
                    )),
            ),
        )
    }

    // ----- security ----------------------------------------------------

    /// Open the Change master password dialog.
    pub fn open_change_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.vault.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let theme = self.theme;
        let dialog =
            cx.new(|dialog_cx| ChangePasswordDialog::new(source, theme, window, dialog_cx));
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Password(dialog.clone()), window, cx);
    }

    /// The open Change master password dialog, for tests.
    #[must_use]
    pub fn change_password_dialog(&self) -> Option<Entity<ChangePasswordDialog>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::Password(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    fn lock_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = &self.services.vault else {
            return;
        };
        let reply = vault.lock();
        cx.spawn_in(window, async move |this, cx| {
            let _ = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.note = Some(SharedString::new_static("Vault locked"));
                this.refresh_vault(window, cx);
            });
        })
        .detach();
    }

    fn set_remember(&mut self, remember: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = &self.services.vault else {
            return;
        };
        let reply = vault.set_remember(remember);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.note = Some(SharedString::from(match outcome {
                    Ok(Ok(())) if remember => "This device remembers the vault".to_owned(),
                    Ok(Ok(())) => "This device no longer remembers the vault".to_owned(),
                    Ok(Err(failure)) => nsn_core::UserFacing::detail(&failure),
                    Err(_) => "The vault did not answer.".to_owned(),
                }));
                this.refresh_vault(window, cx);
            });
        })
        .detach();
    }

    pub(super) fn security_extras(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        let theme = self.theme;
        let Some(info) = self.vault.clone() else {
            return form;
        };
        let state = info.state;
        let mut vault = Form::new();
        if !state.exists {
            return form.section(
                Some("Master password"),
                vault.field(
                    Field::new("Vault", Control::Short("Not created".into()))
                        .help("Create the vault to keep passwords and key passphrases encrypted.")
                        .accessory(
                            Button::new("vault-create", "Create Vault…", theme).on_click(
                                cx.listener(|this, _event, window, cx| {
                                    this.open_vault_dialog(VaultDialogKind::Create, window, cx);
                                }),
                            ),
                        ),
                ),
            );
        }
        let status = if state.unlocked { "Unlocked" } else { "Locked" };
        let mut status_row = Field::new("Vault", Control::Short(status.into()));
        status_row = if state.unlocked {
            status_row.accessory(
                Button::new("vault-lock-now", "Lock Now", theme)
                    .on_click(cx.listener(|this, _event, window, cx| this.lock_now(window, cx))),
            )
        } else {
            status_row.accessory(Button::new("vault-unlock", "Unlock…", theme).on_click(
                cx.listener(|this, _event, window, cx| {
                    this.open_vault_dialog(VaultDialogKind::Unlock, window, cx);
                }),
            ))
        };
        vault = vault.field(status_row).field(
            Field::row("Master password")
                .help(if state.unlocked {
                    "Choose a new master password of at least 12 characters."
                } else {
                    "Unlock the vault to change its master password."
                })
                .accessory(
                    Button::new("vault-change-password", "Change…", theme)
                        .enabled(state.unlocked)
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.open_change_password(window, cx);
                        })),
                ),
        );
        vault = match &info.device_key {
            DeviceKeyAvailability::Available => {
                let on = state.device_key_enabled;
                let this = cx.weak_entity();
                vault.field(
                    Field::new(
                        "Remember on this device",
                        Control::Toggle(Checkbox::new(
                            "vault-remember",
                            "Remember on this device",
                            on,
                            &self.remember_focus,
                            move |window, cx| {
                                let _ = this.update(cx, |this, cx| this.set_remember(!on, window, cx));
                            },
                        )),
                    )
                    .help(if state.unlocked || on {
                        "Unlock without the master password on this computer, with the key in the system keychain."
                    } else {
                        "Unlock the vault first to turn this on."
                    }),
                )
            }
            DeviceKeyAvailability::Unavailable { reason } => vault.field(
                Field::new(
                    "Remember on this device",
                    Control::Short("Unavailable".into()),
                )
                .help(reason.clone()),
            ),
        };
        form.section(Some("Master password"), vault)
    }
}
