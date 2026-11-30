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

use gpui::{
    App, AppContext, Bounds, Pixels, WindowBounds, WindowHandle, WindowOptions, point, px, size,
};

use crate::clip_source::ClipSource;
use crate::host_key_source::HostKeySource;
use crate::layout::{SavedBounds, SavedLayout};
use crate::layout_source::LayoutSource;
use crate::sessions_source::{SessionsSource, SourceReply};
use crate::settings_source::SettingsSource;
use crate::shell::{ShellEvent, ShellView, TabSource, WindowSeed, WindowSpawner};
use crate::skin::ActionSet;
use crate::snippets_source::SnippetsSource;
use crate::tokens::{Skin, Theme};
use crate::vault_source::VaultSource;

/// A new window's size when nothing saved says otherwise, in logical pixels.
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
    /// The vault.
    pub vault: Option<Rc<dyn VaultSource>>,
    /// The saved sessions.
    pub sessions: Option<Rc<dyn SessionsSource>>,
    /// The trusted host keys.
    pub host_keys: Option<Rc<dyn HostKeySource>>,
    /// The layout of the last run.
    pub layouts: Option<Rc<dyn LayoutSource>>,
    /// The application settings.
    pub settings: Option<Rc<dyn SettingsSource>>,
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
        })
    }

    /// Open the windows of the last run, every tab disconnected, or one window
    /// with a local shell when there is nothing to restore.
    pub fn start(self: &Rc<Self>, cx: &mut App) {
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
    pub fn open(self: &Rc<Self>, seed: WindowSeed, cx: &mut App) -> Result<(), WindowSeed> {
        let mut options = (self.window_options)(self.skin);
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
        let seed = Rc::new(RefCell::new(Some(seed)));
        let build_seed = Rc::clone(&seed);
        let workspace = Rc::clone(self);
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let mut shell = ShellView::new_empty(
                    workspace.skin,
                    workspace.theme,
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
                if let Some(vault) = &services.vault {
                    shell.set_vault_source(Rc::clone(vault), window, cx);
                }
                if let Some(sessions) = &services.sessions {
                    shell.set_sessions_source(Rc::clone(sessions), window, cx);
                }
                if let Some(host_keys) = &services.host_keys {
                    shell.set_host_key_source(Rc::clone(host_keys));
                }
                if let Some(settings) = &services.settings {
                    shell.set_settings_source(Rc::clone(settings), window, cx);
                }
                shell.set_window_spawner(Rc::clone(&workspace) as Rc<dyn WindowSpawner>);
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
                    cx.subscribe(&view, move |_view, event: &ShellEvent, cx| {
                        if *event == ShellEvent::LayoutChanged {
                            drop(workspace.save(cx, true));
                        }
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
