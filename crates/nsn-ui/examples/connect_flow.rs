//! The connect flow's modals on a fake tab source, for the visual check.
//!
//! `connect_flow hostkey-unknown`, `hostkey-changed`, `password` or `vault-unlock`
//! opens the shell with one tab whose fake session raises that prompt. Nothing
//! connects anywhere: the source emits the prompt and the vault accepts any
//! password.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{App, AppContext, Bounds, WindowBounds, px, size};
use nsn_backend::{
    DeviceKeyAvailability, HostKeyPrompt, HostKeyPromptKind, SecretPrompt, SecretPromptKind,
    SessionPrompt, VaultFailure, VaultState,
};
use nsn_core::{
    HostKeyEndpoint, HostKeyFingerprint, HostKeyRecord, HostKeySource, PresentedHostKey, Secret,
};
use nsn_ui::inbox::EventSender;
use nsn_ui::shell::{
    ShellView, TabCommand, TabEvent, TabEventSender, TabPrompt, TabRequest, TabSource,
};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome, window_options};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::vault_source::{VaultInfo, VaultReply, VaultSource};
use nsn_ui::widgets::Assets;
use russh::keys::ssh_key::{HashAlg, PublicKey};
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

const NEW_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIsfoHGGvNfLgsWJdbSVF3pKaaCrtkfFbfYGq7u6Ruei";
const OLD_KEY: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBP1fcG9iiVxSKU9vOJ3ul3V9mIjCMA8dLfqVzzQGTTrBep7mVIoWK6xMxQgKjYACmTtx8P1gcXT3VMsWsnfaEh8=";

#[derive(Clone, Copy)]
enum Scene {
    HostKeyUnknown,
    HostKeyChanged,
    Password,
    VaultUnlock,
}

struct PromptSource {
    scene: Scene,
    /// The fake sessions never end, so their event senders stay alive.
    sessions: RefCell<Vec<TabEventSender>>,
}

fn key(text: &str) -> PublicKey {
    PublicKey::from_openssh(text).expect("a valid public key")
}

fn presented(text: &str) -> PresentedHostKey {
    let key = key(text);
    PresentedHostKey {
        key_type: key.algorithm().to_string(),
        public_key: key.to_bytes().expect("key bytes"),
        fingerprint: HostKeyFingerprint::new(key.fingerprint(HashAlg::Sha256).to_string()),
    }
}

impl TabSource for PromptSource {
    fn open(
        &self,
        _request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let endpoint = HostKeyEndpoint::new("edge-rtr-01.example.net", 22);
        let prompt = match self.scene {
            Scene::HostKeyUnknown | Scene::HostKeyChanged => {
                let (respond, _answers) = tokio_mpsc::channel(1);
                let new = presented(NEW_KEY);
                let kind = if matches!(self.scene, Scene::HostKeyChanged) {
                    let old = presented(OLD_KEY);
                    HostKeyPromptKind::Changed {
                        previous: HostKeyRecord {
                            endpoint_host: endpoint.host().to_owned(),
                            endpoint_port: i64::from(endpoint.port()),
                            key_type: old.key_type,
                            public_key: old.public_key,
                            fingerprint_sha256: old.fingerprint,
                            first_seen: 0,
                            last_seen: 0,
                            source: HostKeySource::FirstUse,
                        },
                    }
                } else {
                    HostKeyPromptKind::Unknown
                };
                Some(SessionPrompt::HostKey(HostKeyPrompt {
                    endpoint,
                    presented: new,
                    kind,
                    hop: None,
                    respond,
                }))
            }
            Scene::Password => {
                let (respond, _answers) = tokio_mpsc::channel::<Secret<String>>(1);
                Some(SessionPrompt::Secret(SecretPrompt {
                    kind: SecretPromptKind::Password,
                    message: "Password for admin@edge-rtr-01.example.net".to_owned(),
                    echo: false,
                    respond,
                }))
            }
            Scene::VaultUnlock => None,
        };
        if let Some(prompt) = prompt {
            events.send(TabEvent::Prompt(TabPrompt(prompt)));
        }
        self.sessions.borrow_mut().push(events);
        Ok(mpsc::channel().0)
    }
}

struct AnyPassword;

fn answered<T: Send + 'static>(value: Result<T, VaultFailure>) -> VaultReply<T> {
    let (reply, receiver) = oneshot::channel();
    let _ = reply.send(value);
    receiver
}

impl VaultSource for AnyPassword {
    fn info(&self) -> VaultReply<VaultInfo> {
        answered(Ok(VaultInfo {
            state: VaultState {
                exists: true,
                unlocked: false,
                device_key_enabled: false,
            },
            device_key: DeviceKeyAvailability::Available,
        }))
    }

    fn create(
        &self,
        _password: Secret<String>,
        _remember: bool,
    ) -> VaultReply<Option<VaultFailure>> {
        answered(Ok(None))
    }

    fn unlock(
        &self,
        _password: Secret<String>,
        _remember: bool,
    ) -> VaultReply<Option<VaultFailure>> {
        answered(Ok(None))
    }

    fn change_password(&self, _current: Secret<String>, _new: Secret<String>) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn set_remember(&self, _remember: bool) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn lock(&self) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn wipe(&self) -> VaultReply<()> {
        answered(Ok(()))
    }

    fn watch(&self, _changes: EventSender<()>) {}
}

fn scene_from_args() -> Scene {
    match std::env::args().nth(1).as_deref() {
        Some("hostkey-changed") => Scene::HostKeyChanged,
        Some("password") => Scene::Password,
        Some("vault-unlock") => Scene::VaultUnlock,
        _ => Scene::HostKeyUnknown,
    }
}

fn main() {
    let scene = scene_from_args();
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            let skin = Skin::current();
            let theme = tokens(skin, Theme::dark());
            let actions = ActionSet::local_shell(skin, false).with_vault();
            install_chrome(cx, skin, &actions).expect("chrome installs");
            let mut options = window_options(skin);
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1100.), px(720.)),
                cx,
            )));
            let window = cx
                .open_window(options, |window, cx| {
                    cx.new(|cx| {
                        let mut shell = ShellView::new(
                            skin,
                            theme,
                            actions,
                            Rc::new(PromptSource {
                                scene,
                                sessions: RefCell::default(),
                            }),
                            None,
                            window,
                            cx,
                        );
                        shell.set_vault_source(Rc::new(AnyPassword), window, cx);
                        shell
                    })
                })
                .expect("the example window opens");
            if matches!(scene, Scene::VaultUnlock) {
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        shell.perform(ChromeAction::UnlockVault, window, cx);
                    });
                })
                .detach();
            }
            cx.activate(true);
        });
}
