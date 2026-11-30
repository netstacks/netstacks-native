//! Widget set on GPUI, theme tokens, skins, views, modals, popovers, and keymaps.

#![forbid(unsafe_code)]

pub mod backend_source;
pub mod shell;
pub mod skin;
pub mod tokens;
pub mod views;
pub mod widgets;

use gpui::{App, AppContext, Bounds, WindowBounds, px, size};
use std::rc::Rc;

use backend_source::BackendTabSource;
use nsn_backend::AppCore;
use shell::ShellView;
use skin::{ActionSet, install_chrome, window_options};
use tokens::{Skin, Theme, tokens};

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
    gpui_platform::application().run(move |cx: &mut App| {
        let skin = Skin::current();
        let theme = tokens(skin, Theme::dark());
        let actions = ActionSet::local_shell(skin, false);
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
            cx.new(|cx| ShellView::new(skin, theme, actions, source.clone(), None, window, cx))
        }) {
            eprintln!("failed to open the NetStacks window: {error}");
            std::process::exit(1);
        }
        cx.activate(true);
    });
}
