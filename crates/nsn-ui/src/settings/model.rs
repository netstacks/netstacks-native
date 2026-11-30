//! The application's settings as one GPUI entity: read once at start, written
//! through the backend off the UI thread, and announced when they change.
//!
//! Every window observes the one [`SettingsModel`] and applies what changed,
//! so a change made in the settings window shows at once in every pane. A
//! write is applied here first and stored on the runtime; a write that fails
//! is logged and the stored settings are read again. Changes made by anything
//! else that writes through the backend arrive through the source's watch.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{Context, EventEmitter, Task};

use super::{Registry, Settings, Value};
use crate::inbox::event_channel;
use crate::sessions_source::SourceReply;
use crate::settings_source::SettingsSource;

/// What changed in the settings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettingsChanged {
    /// The keys whose stored values changed.
    pub keys: BTreeSet<String>,
}

/// The settings every window reads, and the way to change them.
pub struct SettingsModel {
    settings: Settings,
    source: Option<Rc<dyn SettingsSource>>,
    loaded: bool,
    _watch: Option<Task<()>>,
}

impl EventEmitter<SettingsChanged> for SettingsModel {}

impl SettingsModel {
    /// Settings read through `registry` from `source`, every one at its
    /// default until the first read arrives; without a source they stay at
    /// their defaults and cannot be changed.
    pub fn new(
        registry: Rc<Registry>,
        source: Option<Rc<dyn SettingsSource>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let watch = source.as_ref().map(|source| {
            let (sender, queue) = event_channel();
            source.watch(sender);
            let queue = Rc::new(queue);
            cx.spawn(async move |this, cx| {
                while queue.next().await.is_ok() {
                    if this.update(cx, Self::reload).is_err() {
                        return;
                    }
                }
            })
        });
        let mut model = Self {
            settings: Settings::defaults(registry),
            source,
            loaded: false,
            _watch: watch,
        };
        model.reload(cx);
        model
    }

    /// The settings as last read or written.
    #[must_use]
    pub const fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Whether the stored settings have been read at least once (always, with
    /// no source).
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.loaded || self.source.is_none()
    }

    /// Whether settings can be changed: there is somewhere to store them.
    #[must_use]
    pub fn can_write(&self) -> bool {
        self.source.is_some()
    }

    /// Read every stored setting again and announce what differs.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(source) = &self.source else {
            return;
        };
        let reply = source.with_prefix("");
        cx.spawn(async move |this, cx| {
            let stored = match reply.await {
                Ok(Ok(stored)) => stored,
                Ok(Err(failure)) => {
                    nsn_log::warn!(reason = %failure.text, "the settings could not be read; keeping the ones in use");
                    return;
                }
                Err(_) => return,
            };
            let _ = this.update(cx, |model, cx| {
                let registry = Rc::clone(model.settings.registry());
                let read = Settings::from_stored(registry, stored);
                model.loaded = true;
                model.replace(read, cx);
            });
        })
        .detach();
    }

    fn replace(&mut self, settings: Settings, cx: &mut Context<Self>) {
        let keys = self.settings.changed_keys(&settings);
        self.settings = settings;
        if !keys.is_empty() {
            cx.emit(SettingsChanged { keys });
        }
        cx.notify();
    }

    /// Store `value` for the setting `key`, applying it at once. A value the
    /// declaration does not accept, or a key nothing declares, is refused
    /// with the reason.
    ///
    /// # Errors
    ///
    /// Returns the reason in words for the setting's row.
    pub fn set(&mut self, key: &str, value: &Value, cx: &mut Context<Self>) -> Result<(), String> {
        let encoded = value.encode();
        let setting = self
            .settings
            .registry()
            .get(key)
            .ok_or_else(|| format!("{key} is not a setting."))?;
        setting.parse(&encoded)?;
        let Some(source) = self.source.clone() else {
            return Err("Settings cannot be saved here.".to_owned());
        };
        let mut next = self.settings.clone();
        next.store(key, encoded.clone());
        self.replace(next, cx);
        Self::await_write(source.set(key, &encoded), cx);
        Ok(())
    }

    /// Return `keys` to their defaults, applying it at once.
    pub fn reset(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let stored = keys
            .into_iter()
            .filter(|key| {
                self.settings
                    .registry()
                    .get(key)
                    .is_some_and(|setting| self.settings.is_stored(setting))
            })
            .collect::<Vec<_>>();
        if stored.is_empty() {
            return;
        }
        let mut next = self.settings.clone();
        next.forget(&stored);
        self.replace(next, cx);
        Self::await_write(source.reset(stored), cx);
    }

    fn await_write(reply: SourceReply<()>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let failed = match reply.await {
                Ok(Ok(())) => false,
                Ok(Err(failure)) => {
                    nsn_log::warn!(reason = %failure.text, "a setting could not be saved; reading the stored ones again");
                    true
                }
                Err(_) => true,
            };
            if failed {
                let _ = this.update(cx, Self::reload);
            }
        })
        .detach();
    }
}
