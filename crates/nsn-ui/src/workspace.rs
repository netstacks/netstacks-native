//! The application's windows: opening them, restoring them at start and keeping
//! the layout of the last run (`docs/01` §8).
//!
//! The workspace owns what every window shares: the sources that reach the
//! runtime, the action set and the skin. It opens a window for each saved window
//! at start, opens one for a tab moved out of another, and writes the layout
//! whenever the windows change and again at quit. Restored tabs come back
//! disconnected; nothing connects until the user chooses to.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gpui::{
    App, AppContext, AsyncApp, Bounds, Context, Entity, Pixels, Window, WindowAppearance,
    WindowBounds, WindowHandle, WindowOptions, point, px, size,
};

use crate::ai_source::AiSource;
use crate::bulk_source::BulkSource;
use crate::clip_source::ClipSource;
use crate::cosmic_theme::CosmicTheme;
use crate::data_source::DataSource;
use crate::desktop_glass::DesktopGlass;
use crate::enrichment_source::EnrichmentSource;
use crate::files_source::FilesSource;
use crate::highlights_source::HighlightsSource;
use crate::host_key_source::HostKeySource;
use crate::layout::{SavedBounds, SavedLayout};
use crate::layout_source::LayoutSource;
use crate::mapped_keys_source::MappedKeysSource;
use crate::paste_presets_source::PastePresetsSource;
use crate::recordings_source::RecordingSource;
use crate::serial_source::SerialPortSource;
use crate::session_logs_source::SessionLogSource;
use crate::sessions_source::{SessionsSource, SourceReply};
use crate::settings::{
    AppTheme, Registry, Section, SettingsChanged, SettingsModel, SettingsServices, SettingsTarget,
    SettingsWindow, SettingsWindowEvent, keys as setting_keys,
};
use crate::settings_source::SettingsSource;
use crate::shell::{ShellEvent, ShellView, TabSource, WindowSeed, WindowSpawner};
use crate::skin::{ActionSet, UserShortcuts, rebind_chrome, window_background};
use crate::snippets_source::SnippetsSource;
use crate::tokens::{Skin, Theme, tokens};
use crate::topology_source::TopologySource;
use crate::tunnels_source::TunnelsSource;
use crate::vault_source::VaultSource;
use crate::workspace_source::WorkspaceSource;

/// A new window's size when nothing saved says otherwise, in logical pixels.
/// How often COSMIC's Frosted Glass switch is read again.
const GLASS_CHECK_EVERY: Duration = Duration::from_secs(2);
const DEFAULT_WIDTH: f32 = 1200.0;
const DEFAULT_HEIGHT: f32 = 800.0;

/// What every window needs to reach the runtime. A source is present only when
/// the backend serves it, and the window then shows the feature; without it the
/// feature is hidden (`docs/06` §10).
pub struct Services {
    /// Opens each tab's session.
    pub tabs: Rc<dyn TabSource>,
    /// The clipboard history.
    pub clips: Option<Rc<dyn ClipSource>>,
    /// The snippets.
    pub snippets: Option<Rc<dyn SnippetsSource>>,
    /// The highlight rules.
    pub highlights: Option<Rc<dyn HighlightsSource>>,
    /// The vault.
    pub vault: Option<Rc<dyn VaultSource>>,
    /// The saved sessions.
    pub sessions: Option<Rc<dyn SessionsSource>>,
    /// The trusted host keys.
    pub host_keys: Option<Rc<dyn HostKeySource>>,
    /// The layout of the last run.
    pub layouts: Option<Rc<dyn LayoutSource>>,
    /// Hover enrichment of identifiers in terminal text.
    pub enrichment: Option<Rc<dyn EnrichmentSource>>,
    /// The recordings a backend keeps.
    pub recordings: Option<Rc<dyn RecordingSource>>,
    /// The session logs a backend keeps (`docs/11` M2-T11).
    pub session_logs: Option<Rc<dyn SessionLogSource>>,
    /// The mapped keys a backend keeps (`docs/11` M2-T13).
    pub mapped_keys: Option<Rc<dyn MappedKeysSource>>,
    /// The paste presets a backend keeps (`docs/11` M2-T13).
    pub paste_presets: Option<Rc<dyn PastePresetsSource>>,
    /// The application state and the saved layouts (`docs/11` M2-T14).
    pub workspace: Option<Rc<dyn WorkspaceSource>>,
    /// Session files, the backup, the seed and the database import (`docs/11` M2-T15).
    pub data: Option<Rc<dyn DataSource>>,
    /// Broadcast Command, when the backend serves it (`docs/11` M2-T12).
    pub bulk: Option<Rc<dyn BulkSource>>,
    /// The application settings.
    pub settings: Option<Rc<dyn SettingsSource>>,
    /// Standalone SSH tunnels and per-session port forwards.
    pub tunnels: Option<Rc<dyn TunnelsSource>>,
    /// SFTP: the Files tabs.
    pub files: Option<Rc<dyn FilesSource>>,
    /// The topology library: the Topologies section and its tabs (`docs/12` M3-T10).
    pub topology: Option<Rc<dyn TopologySource>>,
    /// The serial ports the session and quick-connect forms enumerate.
    pub serial: Option<Rc<dyn SerialPortSource>>,
    /// The assistant's providers and data security (`docs/12` M3-T4).
    pub ai: Option<Rc<dyn AiSource>>,
}

impl Services {
    /// Which settings pages these services fill, for the palette's settings hits.
    #[must_use]
    pub fn served(&self) -> crate::settings::Served {
        crate::settings::Served {
            sessions: self.sessions.is_some(),
            tunnels: self.tunnels.is_some(),
            host_keys: self.host_keys.is_some(),
            snippets: self.snippets.is_some(),
            highlights: self.highlights.is_some(),
            recordings: self.recordings.is_some(),
            session_logs: self.session_logs.is_some(),
            vault: self.vault.is_some(),
            enrichment: self.enrichment.is_some(),
            clips: self.clips.is_some(),
            paste_presets: self.paste_presets.is_some(),
            ai: self.ai.is_some(),
        }
    }
}

/// The windows of the application and the layout they are saved as.
pub struct Workspace {
    skin: Skin,
    theme: Theme,
    actions: ActionSet,
    services: Services,
    window_options: fn(Skin) -> WindowOptions,
    this: Weak<Self>,
    windows: RefCell<Vec<WindowHandle<ShellView>>>,
    /// The last definition written, so an unchanged layout is not written again.
    written: RefCell<Option<String>>,
    /// Set while windows are being restored, so a half-restored layout is not saved.
    restoring: Cell<bool>,
    /// The settings every window follows, made at start.
    settings: RefCell<Option<Entity<SettingsModel>>>,
    /// The settings window, while it is open.
    settings_window: RefCell<Option<WindowHandle<SettingsWindow>>>,
    /// Where COSMIC keeps its theme, on the GNOME skin of a COSMIC desktop.
    glass: Option<DesktopGlass>,
    /// COSMIC's theme at the last check, which the windows follow, or `None`
    /// off COSMIC and before the first read.
    cosmic: Cell<Option<CosmicTheme>>,
}

impl Workspace {
    /// A workspace whose windows are made with `window_options(skin)`.
    ///
    /// `actions` is what each window offers; a window can move a tab to a window
    /// of its own, so the set should include [`ActionSet::with_windows`].
    #[must_use]
    pub fn new(
        skin: Skin,
        theme: Theme,
        actions: ActionSet,
        services: Services,
        window_options: fn(Skin) -> WindowOptions,
    ) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            skin,
            theme,
            actions,
            services,
            window_options,
            this: this.clone(),
            windows: RefCell::new(Vec::new()),
            written: RefCell::new(None),
            restoring: Cell::new(false),
            settings: RefCell::new(None),
            settings_window: RefCell::new(None),
            glass: (skin == Skin::Gnome).then(DesktopGlass::from_env).flatten(),
            cosmic: Cell::new(None),
        })
    }

    /// Read the settings, then open the windows of the last run, every tab
    /// disconnected, or one window with a local shell when there is nothing
    /// to restore or the user turned restoring off.
    pub fn start(self: &Rc<Self>, cx: &mut App) {
        if let Some(tunnels) = &self.services.tunnels {
            tunnels.start_auto_tunnels();
        }
        if let Some(workspace) = &self.services.workspace {
            crate::shell::restore_palette_history(workspace, cx);
        }
        let model = self.settings_model(cx);
        self.watch_idle(cx);
        self.watch_glass(cx);
        if model.read(cx).is_loaded() {
            self.restore(cx);
            return;
        }
        // The windows open once the stored settings are read, so they open
        // with the user's font, shortcuts and choices.
        let this = Rc::clone(self);
        let waiting = Rc::new(RefCell::new(None));
        let held = Rc::clone(&waiting);
        *waiting.borrow_mut() = Some(cx.observe(&model, move |model, cx| {
            if model.read(cx).is_loaded() && held.borrow_mut().take().is_some() {
                this.restore(cx);
            }
        }));
    }

    /// The settings every window follows; made, and watched for shortcut
    /// changes, on first use.
    pub fn settings_model(self: &Rc<Self>, cx: &mut App) -> Entity<SettingsModel> {
        if let Some(model) = self.settings.borrow().as_ref() {
            return model.clone();
        }
        let registry = Rc::new(Registry::on_desktop(
            self.skin,
            &self.actions,
            self.glass.is_some(),
        ));
        let source = self.services.settings.clone();
        let model = cx.new(|cx| SettingsModel::new(registry, source, cx));
        let this = Rc::clone(self);
        cx.subscribe(&model, move |model, event: &SettingsChanged, cx| {
            if event
                .keys
                .iter()
                .any(|key| key.starts_with(setting_keys::KEYBOARD_PREFIX))
            {
                this.apply_shortcuts(&model, cx);
            }
            if event.keys.contains(setting_keys::APP_THEME)
                || event.keys.contains(setting_keys::TRANSLUCENT_PANELS)
                || event.keys.contains(setting_keys::WINDOW_OPACITY)
                || event.keys.contains(setting_keys::TEXT_SIZE)
                || event.keys.contains(setting_keys::UI_FONT)
            {
                this.apply_theme(cx);
                this.recheck_glass(cx);
            }
        })
        .detach();
        let this = Rc::clone(self);
        let first = Rc::new(Cell::new(true));
        cx.observe(&model, move |model, cx| {
            // The first read brings the stored shortcuts in.
            if first.get() && model.read(cx).is_loaded() {
                first.set(false);
                this.apply_shortcuts(&model, cx);
            }
        })
        .detach();
        *self.settings.borrow_mut() = Some(model.clone());
        model
    }

    /// Bind the user's shortcuts and show them in the menus.
    fn apply_shortcuts(&self, model: &Entity<SettingsModel>, cx: &mut App) {
        let shortcuts = model.read(cx).settings().shortcuts();
        if cx.try_global::<UserShortcuts>() == Some(&shortcuts) {
            return;
        }
        if let Err(error) = rebind_chrome(cx, self.skin, &self.actions, shortcuts) {
            nsn_log::warn!(error = %error, "a shortcut could not be bound; the menus keep the others");
        }
        for handle in self.windows() {
            let _ = handle.update(cx, |_shell, _window, cx| cx.notify());
        }
    }

    /// Lock the vault after the Security setting's minutes without input.
    fn watch_idle(self: &Rc<Self>, cx: &mut App) {
        let Some(vault) = self.services.vault.clone() else {
            return;
        };
        crate::idle::note_input(cx);
        cx.observe_keystrokes(|_event, _window, cx| crate::idle::note_input(cx))
            .detach();
        let this = Rc::clone(self);
        cx.spawn(async move |cx| {
            let mut wait = crate::idle::CHECK_EVERY;
            loop {
                cx.background_executor().timer(wait).await;
                let lock = cx.update(|cx| {
                    let minutes = this
                        .settings
                        .borrow()
                        .as_ref()
                        .and_then(|model| model.read(cx).settings().idle_lock_minutes());
                    let lock = crate::idle::take_idle_lock(minutes, cx);
                    // The last seconds count down in every status line.
                    let (changed, next) = crate::idle::update_countdown(minutes, cx);
                    wait = next;
                    if changed {
                        for handle in this.windows() {
                            let _ = handle.update(cx, |_shell, _window, cx| cx.notify());
                        }
                    }
                    lock
                });
                if lock {
                    nsn_log::info!("locking the vault after the idle time");
                    let _ = vault.lock().await;
                }
            }
        })
        .detach();
    }

    /// Whether windows opened now have a material that shows through the
    /// chrome: the Translucent Panels setting, which the skin may not offer
    /// (GNOME frosts by the desktop's own switch, so it is on there).
    fn translucent(&self, cx: &App) -> bool {
        self.settings.borrow().as_ref().is_some_and(|model| {
            let settings = model.read(cx).settings();
            settings
                .registry()
                .get(setting_keys::TRANSLUCENT_PANELS)
                .is_none()
                || settings.translucent_panels()
        })
    }

    /// The opacity alpha the user chose for the window root, if any, where the
    /// window has a material to set.
    fn chosen_alpha(&self, cx: &App) -> Option<u8> {
        self.settings
            .borrow()
            .as_ref()
            .and_then(|model| model.read(cx).settings().window_alpha())
    }

    /// The Appearance setting's choice.
    fn app_theme(&self, cx: &App) -> AppTheme {
        self.settings
            .borrow()
            .as_ref()
            .map_or(AppTheme::System, |model| {
                model.read(cx).settings().app_theme()
            })
    }

    /// The window's light or dark that the Appearance setting forces, or
    /// `None` when it follows the system.
    fn forced_light(&self, cx: &App) -> Option<bool> {
        match self.app_theme(cx) {
            AppTheme::Light => Some(true),
            AppTheme::Dark => Some(false),
            AppTheme::System => None,
        }
    }

    /// Whether windows are light: the Appearance setting's choice, or the
    /// system's, which on COSMIC is COSMIC's own mode.
    fn light(&self, cx: &App) -> bool {
        self.forced_light(cx).unwrap_or_else(|| {
            self.cosmic.get().map_or_else(
                || {
                    matches!(
                        cx.window_appearance(),
                        WindowAppearance::Light | WindowAppearance::VibrantLight
                    )
                },
                |cosmic| cosmic.system_light,
            )
        })
    }

    /// The theme of a window opened now, or one `maximized` or not: the
    /// Appearance setting's light or dark, or the system's, opaque when
    /// translucent panels are off. On the GNOME skin of a COSMIC desktop the
    /// theme follows COSMIC's, and the material is there only while COSMIC
    /// frosts windows, and not on a maximized window unless COSMIC frosts those
    /// too (`frosted_maximized_apps`).
    fn window_theme(&self, cx: &App, maximized: bool) -> Theme {
        let theme = self.material_theme(cx, maximized);
        let Some(model) = self.settings.borrow().clone() else {
            return theme;
        };
        let settings = model.read(cx).settings();
        theme
            .with_text_scale(settings.text_scale())
            .with_ui_font(&settings.ui_font())
    }

    fn material_theme(&self, cx: &App, maximized: bool) -> Theme {
        let mut theme = if self.light(cx) {
            tokens(self.skin, Theme::light())
        } else {
            self.theme
        };
        let cosmic = self.cosmic.get().filter(|_| self.skin == Skin::Gnome);
        if let Some(cosmic) = &cosmic {
            theme = theme.with_cosmic(cosmic);
        }
        let frosted = cosmic.and_then(|cosmic| {
            cosmic
                .frosted
                .filter(|_| cosmic.frosted_maximized || !maximized)
        });
        let chosen = self.chosen_alpha(cx);
        if !self.translucent(cx) {
            theme.without_material()
        } else if let Some(alpha) = frosted {
            theme.frosted(chosen.unwrap_or(alpha))
        } else if let Some(alpha) = chosen.filter(|_| self.skin != Skin::Gnome) {
            theme.frosted(alpha)
        } else {
            theme
        }
    }

    /// Read COSMIC's theme on the spot, once, before the first windows open,
    /// and keep watching it every [`GLASS_CHECK_EVERY`] while the app runs;
    /// nothing happens off the GNOME skin or off COSMIC.
    fn watch_glass(self: &Rc<Self>, cx: &mut App) {
        let Some(glass) = self.glass.clone() else {
            nsn_log::debug!("the window stays opaque: the desktop is not COSMIC");
            return;
        };
        let cosmic = glass.theme(self.forced_light(cx));
        self.cosmic.set(Some(cosmic));
        nsn_log::info!(
            frosted = cosmic.frosted.is_some(),
            light = self.light(cx),
            "the COSMIC theme decides the windows' look"
        );
        let this = Rc::clone(self);
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(GLASS_CHECK_EVERY).await;
                this.check_glass(&glass, cx).await;
            }
        })
        .detach();
    }

    /// Read COSMIC's theme for the current light or dark window on the
    /// background executor and restyle every window when it changed.
    async fn check_glass(self: &Rc<Self>, glass: &DesktopGlass, cx: &mut AsyncApp) {
        let forced = cx.update(|cx| self.forced_light(cx));
        let probe = glass.clone();
        let cosmic = cx
            .background_executor()
            .spawn(async move { probe.theme(forced) })
            .await;
        if Some(cosmic) != self.cosmic.replace(Some(cosmic)) {
            nsn_log::info!("the COSMIC theme changed; restyling the windows");
            cx.update(|cx| self.apply_theme(cx));
        }
    }

    /// Read the theme again now, as the app theme may have changed from light
    /// to dark and COSMIC keeps a theme for each.
    fn recheck_glass(self: &Rc<Self>, cx: &mut App) {
        let Some(glass) = self.glass.clone() else {
            return;
        };
        let this = Rc::clone(self);
        cx.spawn(async move |cx| this.check_glass(&glass, cx).await)
            .detach();
    }

    /// Show a terminal window the theme it calls for now, which depends on
    /// whether it is maximized. The material and the chrome's alpha change
    /// together.
    fn restyle(&self, shell: &mut ShellView, window: &mut Window, cx: &mut Context<ShellView>) {
        let theme = self.window_theme(cx, window.is_maximized());
        window.set_background_appearance(window_background(self.skin, theme.has_material()));
        shell.set_theme(theme, window, cx);
    }

    /// Show the theme the Appearance setting and the system call for in every
    /// window, at once: each terminal window restyles itself, and the
    /// settings window opens again in it, where it was and on its page.
    fn apply_theme(self: &Rc<Self>, cx: &mut App) {
        for handle in self.windows() {
            let _ = handle.update(cx, |shell, window, cx| self.restyle(shell, window, cx));
        }
        let theme = self.window_theme(cx, false);
        let Some(handle) = self.settings_window() else {
            return;
        };
        let material_only = handle
            .update(cx, |view, window, cx| {
                let mut same = theme;
                same.material = view.theme().material;
                if view.theme() == theme {
                    return None;
                }
                if view.theme() == same {
                    // Only the material moved, as on every tick of the Window
                    // opacity slider: restyle in place, no flicker.
                    window.set_background_appearance(window_background(
                        self.skin,
                        theme.has_material(),
                    ));
                    view.set_material(theme.material, cx);
                    return None;
                }
                Some((window.window_bounds(), view.section()))
            })
            .ok()
            .flatten();
        let Some((bounds, section)) = material_only else {
            return;
        };
        let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
        *self.settings_window.borrow_mut() = None;
        self.open_settings_window(Some(bounds), &SettingsTarget::Section(section), cx);
    }

    /// Show the settings window: bring it forward when it is open, else open it.
    pub fn show_settings(self: &Rc<Self>, cx: &mut App) {
        self.show_settings_section(Section::General, cx);
    }

    /// Show the settings window on `section`.
    pub fn show_settings_section(self: &Rc<Self>, section: Section, cx: &mut App) {
        self.show_settings_target(&SettingsTarget::Section(section), cx);
    }

    /// Show the settings window on `target`.
    pub fn show_settings_target(self: &Rc<Self>, target: &SettingsTarget, cx: &mut App) {
        let open = self.settings_window.borrow().as_ref().copied();
        if let Some(handle) = open
            && handle
                .update(cx, |view, window, cx| {
                    view.show_target(target, window, cx);
                    window.activate_window();
                })
                .is_ok()
        {
            return;
        }
        self.open_settings_window(None, target, cx);
    }

    fn open_settings_window(
        self: &Rc<Self>,
        bounds: Option<WindowBounds>,
        target: &SettingsTarget,
        cx: &mut App,
    ) {
        let model = self.settings_model(cx);
        let mut options = (self.window_options)(self.skin);
        options.window_background =
            window_background(self.skin, self.window_theme(cx, false).has_material());
        if let Some(titlebar) = options.titlebar.as_mut() {
            titlebar.title = Some("Settings".into());
            if self.skin == Skin::MacOs {
                // The traffic lights float over the top of the sidebar.
                titlebar.traffic_light_position = Some(point(px(12.), px(12.)));
            }
        }
        let (width, height) = match self.skin {
            Skin::MacOs => (960., 680.),
            Skin::Windows11 => (1000., 700.),
            Skin::Gnome => (900., 680.),
        };
        options.window_min_size = Some(size(px(640.), px(320.)));
        options.window_bounds = Some(bounds.unwrap_or_else(|| {
            WindowBounds::Windowed(Bounds::centered(None, size(px(width), px(height)), cx))
        }));
        let services = SettingsServices {
            sessions: self.services.sessions.clone(),
            host_keys: self.services.host_keys.clone(),
            snippets: self.services.snippets.clone(),
            enrichment: self.services.enrichment.clone(),
            highlights: self.services.highlights.clone(),
            recordings: self.services.recordings.clone(),
            session_logs: self.services.session_logs.clone(),
            mapped_keys: self.services.mapped_keys.clone(),
            ai: self.services.ai.clone(),
            paste_presets: self.services.paste_presets.clone(),
            workspace: self.services.workspace.clone(),
            data: self.services.data.clone(),
            clips: self.services.clips.clone(),
            vault: self.services.vault.clone(),
            tunnels: self.services.tunnels.clone(),
        };
        let (skin, theme, actions) = (
            self.skin,
            self.window_theme(cx, false),
            self.actions.clone(),
        );
        let target = target.clone();
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let mut view =
                    SettingsWindow::new(skin, theme, model, actions, services, window, cx);
                view.show_target(&target, window, cx);
                view
            })
        });
        match opened {
            Ok(handle) => {
                if let Ok(view) = handle.entity(cx) {
                    let this = Rc::clone(self);
                    cx.subscribe(&view, move |_view, event: &SettingsWindowEvent, cx| {
                        match event {
                            SettingsWindowEvent::CatalogChanged => {
                                for shell in this.windows() {
                                    let _ = shell.update(cx, |shell, window, cx| {
                                        shell.catalog_changed(window, cx);
                                    });
                                }
                            }
                            SettingsWindowEvent::AiChanged => {
                                for shell in this.windows() {
                                    let _ = shell.update(cx, |shell, window, cx| {
                                        shell.ai_changed(window, cx);
                                    });
                                }
                            }
                            SettingsWindowEvent::OpenLayout(id) => this.open_saved_layout(id, cx),
                            SettingsWindowEvent::Playback(recording) => {
                                // The front-most terminal window, else the newest.
                                let windows = this.windows();
                                let front = cx.window_stack().and_then(|stack| {
                                    stack.into_iter().find_map(|handle| {
                                        windows
                                            .iter()
                                            .find(|shell| shell.window_id() == handle.window_id())
                                            .copied()
                                    })
                                });
                                let Some(shell) = front.or_else(|| windows.last().copied()) else {
                                    return;
                                };
                                let recording = recording.clone();
                                let _ = shell.update(cx, |shell, window, cx| {
                                    window.activate_window();
                                    shell.open_playback(&recording, window, cx);
                                });
                            }
                        }
                    })
                    .detach();
                }
                *self.settings_window.borrow_mut() = Some(handle);
            }
            Err(error) => {
                nsn_log::warn!(error = %error, "the settings window could not open");
            }
        }
    }

    /// The settings window, while it is open.
    #[must_use]
    pub fn settings_window(&self) -> Option<WindowHandle<SettingsWindow>> {
        *self.settings_window.borrow()
    }

    fn restore(self: &Rc<Self>, cx: &mut App) {
        let restore = self.settings.borrow().as_ref().is_none_or(|model| {
            model
                .read(cx)
                .settings()
                .flag(setting_keys::RESTORE_WINDOWS)
        });
        if !restore {
            self.open_saved(None, cx);
            return;
        }
        let Some(layouts) = &self.services.layouts else {
            self.open_saved(None, cx);
            return;
        };
        let reply = layouts.load();
        let this = Rc::clone(self);
        cx.spawn(async move |cx| {
            let saved = reply
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|definition| SavedLayout::from_definition(&definition));
            cx.update(|cx| this.open_saved(saved, cx));
        })
        .detach();
    }

    /// Open the saved layout `id` in a new window, every tab connecting as
    /// Connect All does (`docs/11` M2-T14, open question 9).
    pub fn open_saved_layout(self: &Rc<Self>, id: &str, cx: &mut App) {
        let Some(source) = self.services.workspace.clone() else {
            return;
        };
        let reply = source.layout(id);
        let this = Rc::clone(self);
        cx.spawn(async move |cx| {
            let definition = reply.await.ok().and_then(Result::ok).flatten();
            let window = definition
                .and_then(|definition| SavedLayout::from_definition(&definition))
                .and_then(|layout| layout.windows.into_iter().next());
            let Some(window) = window else {
                nsn_log::warn!("a saved layout could not be read; nothing was opened");
                return;
            };
            cx.update(|cx| {
                if this.open(WindowSeed::Layout(window), cx).is_err() {
                    nsn_log::warn!("a saved layout could not open its window");
                }
            });
        })
        .detach();
    }

    fn open_saved(self: &Rc<Self>, saved: Option<SavedLayout>, cx: &mut App) {
        self.restoring.set(true);
        let mut opened = 0;
        for window in saved.into_iter().flat_map(|layout| layout.windows) {
            if self.open(WindowSeed::Restored(window), cx).is_ok() {
                opened += 1;
            }
        }
        if opened == 0 && self.open(WindowSeed::Fresh, cx).is_err() {
            eprintln!("failed to open the NetStacks window");
            std::process::exit(1);
        }
        self.restoring.set(false);
        drop(self.save(cx, false));
    }

    /// Quit when the last window closes, and keep the layout current: save it
    /// when a window closes and the others remain, and again at quit.
    ///
    /// The layout is not written when the last window closes, so closing the
    /// application by its window leaves the layout it had.
    pub fn watch_lifecycle(self: &Rc<Self>, cx: &mut App) {
        let this = Rc::clone(self);
        cx.on_window_closed(move |cx, _window| {
            if cx.windows().is_empty() {
                cx.quit();
            } else {
                drop(this.save(cx, false));
            }
        })
        .detach();
        let this = Rc::clone(self);
        cx.on_app_quit(move |cx| {
            let reply = this.save(cx, false);
            async move {
                if let Some(reply) = reply {
                    // The write happens on the runtime; wait for it, never past
                    // the time GPUI allows a quit.
                    let _ = reply.await;
                }
            }
        })
        .detach();
    }

    /// Open a window and fill it from `seed`.
    ///
    /// # Errors
    ///
    /// Returns the seed when GPUI cannot open a window, so a moved tab is not lost.
    #[allow(clippy::too_many_lines)]
    pub fn open(self: &Rc<Self>, seed: WindowSeed, cx: &mut App) -> Result<(), WindowSeed> {
        let mut options = (self.window_options)(self.skin);
        options.window_background =
            window_background(self.skin, self.window_theme(cx, false).has_material());
        let displays = cx
            .displays()
            .iter()
            .map(|display| display.bounds())
            .collect::<Vec<_>>();
        options.window_bounds = Some(
            seed.bounds()
                .and_then(|saved| gpui_bounds(&saved, &displays))
                .unwrap_or_else(|| {
                    WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT)),
                        cx,
                    ))
                }),
        );
        let settings = self.settings_model(cx);
        let theme = self.window_theme(cx, false);
        let seed = Rc::new(RefCell::new(Some(seed)));
        let build_seed = Rc::clone(&seed);
        let workspace = Rc::clone(self);
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let mut shell = ShellView::new_empty(
                    workspace.skin,
                    theme,
                    workspace.actions.clone(),
                    Rc::clone(&workspace.services.tabs),
                    window,
                    cx,
                );
                let services = &workspace.services;
                if let Some(clips) = &services.clips {
                    shell.set_clip_source(Rc::clone(clips), cx);
                }
                if let Some(snippets) = &services.snippets {
                    shell.set_snippets_source(Rc::clone(snippets), window, cx);
                }
                if let Some(enrichment) = &services.enrichment {
                    shell.set_enrichment_source(Rc::clone(enrichment), cx);
                }
                if let Some(highlights) = &services.highlights {
                    shell.set_highlights_source(Rc::clone(highlights), window, cx);
                }
                if let Some(vault) = &services.vault {
                    shell.set_vault_source(Rc::clone(vault), window, cx);
                }
                if let Some(sessions) = &services.sessions {
                    shell.set_sessions_source(Rc::clone(sessions), window, cx);
                }
                // The forms enumerate the platform's ports; the picker
                // refreshes when the enumeration lands.
                if let Some(source) = services.serial.clone() {
                    shell.set_serial_source(Rc::clone(&source), Vec::new());
                    let list = source.list();
                    let weak = cx.weak_entity();
                    cx.spawn_in(window, async move |_, cx| {
                        if let Ok(Ok(found)) = list.await {
                            let _ = weak.update_in(cx, |shell, _, _| {
                                shell.set_serial_source(Rc::clone(&source), found);
                            });
                        }
                    })
                    .detach();
                }
                if let Some(host_keys) = &services.host_keys {
                    shell.set_host_key_source(Rc::clone(host_keys));
                }
                if let Some(tunnels) = &services.tunnels {
                    shell.set_tunnels_source(Rc::clone(tunnels), window, cx);
                }
                if let Some(files) = &services.files {
                    shell.set_files_source(Rc::clone(files), cx);
                }
                if let Some(topology) = &services.topology {
                    shell.set_topology_source(Rc::clone(topology), cx);
                }
                if let Some(recordings) = &services.recordings {
                    shell.set_recordings_source(Rc::clone(recordings), window, cx);
                }
                if let Some(bulk) = &services.bulk {
                    shell.set_bulk_source(Rc::clone(bulk), window, cx);
                }
                if let Some(ai) = &services.ai {
                    shell.set_ai_source(Rc::clone(ai), window, cx);
                }
                if let Some(mapped_keys) = &services.mapped_keys {
                    shell.set_mapped_keys_source(Rc::clone(mapped_keys), window, cx);
                }
                if let Some(paste_presets) = &services.paste_presets {
                    shell.set_paste_presets_source(Rc::clone(paste_presets), window, cx);
                }
                if let Some(session_logs) = &services.session_logs {
                    shell.set_session_logs_source(Rc::clone(session_logs), window, cx);
                }
                if let Some(data) = &services.data {
                    shell.set_data_source(Rc::clone(data));
                    shell.offer_netstacks_import(window, cx);
                }
                if let Some(workspace_source) = &services.workspace {
                    shell.set_workspace_source(Rc::clone(workspace_source), window, cx);
                }
                shell.set_served(services.served());
                shell.set_settings(settings.clone(), cx);
                shell.set_window_spawner(Rc::clone(&workspace) as Rc<dyn WindowSpawner>);
                if workspace.glass.is_some() {
                    // COSMIC leaves a maximized window unfrosted, so the
                    // theme changes with the window's state.
                    let (follow, maximized) = (Rc::clone(&workspace), Cell::new(false));
                    cx.observe_window_bounds(window, move |shell, window, cx| {
                        if maximized.replace(window.is_maximized()) != window.is_maximized() {
                            follow.restyle(shell, window, cx);
                        }
                    })
                    .detach();
                }
                if let Some(seed) = build_seed.borrow_mut().take() {
                    shell.populate(seed, window, cx);
                }
                shell
            })
        });
        match opened {
            Ok(handle) => {
                if let Ok(view) = handle.entity(cx) {
                    let workspace = Rc::clone(self);
                    cx.subscribe(&view, move |_view, event: &ShellEvent, cx| match event {
                        ShellEvent::LayoutChanged => drop(workspace.save(cx, true)),
                        ShellEvent::AppearanceChanged => workspace.apply_theme(cx),
                        ShellEvent::WindowCloseRequested => {}
                    })
                    .detach();
                }
                self.windows.borrow_mut().push(handle);
                Ok(())
            }
            Err(error) => {
                eprintln!("failed to open a NetStacks window: {error}");
                // The window was refused before its view was built, so the
                // seed is still here.
                Err(seed.borrow_mut().take().unwrap_or(WindowSeed::Fresh))
            }
        }
    }

    /// The windows as they are now, as the layout that is saved.
    pub fn snapshot(&self, cx: &mut App) -> SavedLayout {
        let open = cx
            .windows()
            .iter()
            .map(gpui::AnyWindowHandle::window_id)
            .collect::<Vec<_>>();
        self.windows
            .borrow_mut()
            .retain(|handle| open.contains(&handle.window_id()));
        let mut windows = Vec::new();
        for handle in self.windows() {
            // A window that is busy is not closed; it is left out of this snapshot only.
            let _ = handle.update(cx, |shell, window, cx| {
                windows.push(shell.layout_snapshot(window, cx));
            });
        }
        windows.retain(|window| !window.tabs.is_empty());
        SavedLayout::new(windows)
    }

    /// Write the layout of the windows that are open.
    ///
    /// Returns the pending write, for a caller that must wait for it. Nothing is
    /// written while windows are being restored, when the layout has not changed
    /// since the last write, or, unless `allow_empty`, when no window has a tab:
    /// then the last layout stays.
    pub fn save(&self, cx: &mut App, allow_empty: bool) -> Option<SourceReply<()>> {
        let layouts = self.services.layouts.as_ref()?;
        if self.restoring.get() {
            return None;
        }
        let layout = self.snapshot(cx);
        if layout.windows.is_empty() && !allow_empty {
            return None;
        }
        let definition = layout.to_definition().ok()?;
        if self.written.borrow().as_deref() == Some(definition.as_str()) {
            return None;
        }
        *self.written.borrow_mut() = Some(definition.clone());
        Some(layouts.save(definition))
    }

    /// The handles of the windows that are open, in the order they were opened.
    #[must_use]
    pub fn windows(&self) -> Vec<WindowHandle<ShellView>> {
        self.windows.borrow().clone()
    }
}

impl WindowSpawner for Workspace {
    fn open_window(&self, seed: WindowSeed, cx: &mut App) -> Result<(), WindowSeed> {
        match self.this.upgrade() {
            Some(workspace) => workspace.open(seed, cx),
            None => Err(seed),
        }
    }

    fn open_settings(&self, cx: &mut App) {
        if let Some(workspace) = self.this.upgrade() {
            workspace.show_settings(cx);
        }
    }

    fn open_settings_section(&self, section: Section, cx: &mut App) {
        if let Some(workspace) = self.this.upgrade() {
            workspace.show_settings_section(section, cx);
        }
    }

    fn open_settings_target(&self, target: &SettingsTarget, cx: &mut App) {
        if let Some(workspace) = self.this.upgrade() {
            workspace.show_settings_target(target, cx);
        }
    }

    fn open_saved_layout(&self, id: &str, cx: &mut App) {
        if let Some(workspace) = self.this.upgrade() {
            workspace.open_saved_layout(id, cx);
        }
    }
}

/// GPUI bounds for saved ones, when their top-left corner is on a display.
///
/// A window whose corner is on no display (a monitor was unplugged) would open
/// out of reach, so it is placed by the default instead.
#[must_use]
pub fn gpui_bounds(saved: &SavedBounds, displays: &[Bounds<Pixels>]) -> Option<WindowBounds> {
    let bounds = Bounds {
        origin: point(px(saved.x), px(saved.y)),
        size: size(px(saved.width), px(saved.height)),
    };
    displays
        .iter()
        .any(|display| display.contains(&bounds.origin))
        .then_some(if saved.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        })
}
