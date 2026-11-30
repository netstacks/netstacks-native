//! Widget set on GPUI, theme tokens, skins, views, modals, popovers, and keymaps.

#![forbid(unsafe_code)]

pub mod backend_source;
mod catalog_tree;
pub mod clip_source;
pub mod dialogs;
pub mod inbox;
pub mod sessions_source;
pub mod shell;
pub mod skin;
pub mod tokens;
pub mod vault_source;
pub mod views;
pub mod widgets;

use gpui::{App, AppContext, Bounds, WindowBounds, px, size};
use std::rc::Rc;

use backend_source::BackendTabSource;
use clip_source::{BackendClipSource, ClipSource};
use nsn_backend::AppCore;
use sessions_source::{BackendSessionsSource, SessionsSource};
use shell::ShellView;
use skin::{ActionSet, install_chrome, window_options};
use tokens::{Skin, Theme, tokens};
use vault_source::{BackendVaultSource, VaultSource};

/// Runs the application event loop with one skinned local-shell window.
///
/// Every tab opens through the local backend of `core`. If the core has none, or
/// GPUI cannot install the static chrome or open the initial window, this prints
/// the error to stderr and exits the process with a non-zero status.
pub fn run(core: &AppCore) {
    let Some(source) = BackendTabSource::local(core) else {
        eprintln!("the application core has no local backend");
        std::process::exit(1);
    };
    let source = Rc::new(source);
    // The history control exists only when the backend keeps a history.
    let clips = BackendClipSource::local(core).map(|clips| Rc::new(clips) as Rc<dyn ClipSource>);
    // The vault menus exist only when the backend keeps a vault.
    let vault = BackendVaultSource::local(core).map(|vault| Rc::new(vault) as Rc<dyn VaultSource>);
    // The sidebar and the session menus exist only when there is a catalogue.
    let sessions = BackendSessionsSource::local(core)
        .map(|sessions| Rc::new(sessions) as Rc<dyn SessionsSource>);
    gpui_platform::application().run(move |cx: &mut App| {
        let skin = Skin::current();
        let theme = tokens(skin, Theme::dark());
        let mut actions = ActionSet::local_shell(skin, false);
        if clips.is_some() {
            actions = actions.with_clipboard_history();
        }
        if vault.is_some() {
            actions = actions.with_vault();
        }
        if sessions.is_some() {
            actions = actions.with_sessions();
        }
        if let Err(error) = install_chrome(cx, skin, &actions) {
            eprintln!("failed to install NetStacks chrome: {error}");
            std::process::exit(1);
        }
        let mut options = window_options(skin);
        options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1200.), px(800.)),
            cx,
        )));
        if let Err(error) = cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                let mut shell =
                    ShellView::new(skin, theme, actions, source.clone(), None, window, cx);
                if let Some(clips) = &clips {
                    shell.set_clip_source(clips.clone(), cx);
                }
                if let Some(vault) = &vault {
                    shell.set_vault_source(vault.clone(), window, cx);
                }
                if let Some(sessions) = &sessions {
                    shell.set_sessions_source(sessions.clone(), window, cx);
                }
                shell
            })
        }) {
            eprintln!("failed to open the NetStacks window: {error}");
            std::process::exit(1);
        }
        cx.activate(true);
    });
}
