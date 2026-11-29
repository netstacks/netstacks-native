//! Widget set on GPUI, theme tokens, skins, views, modals, popovers, and keymaps.

#![forbid(unsafe_code)]

pub mod tokens;
pub mod views;

use gpui::{
    App, AppContext, Context, IntoElement, Render, TitlebarOptions, Window, WindowOptions, div,
};

struct EmptyWindow;

impl Render for EmptyWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Runs the application event loop with one empty `NetStacks` window.
///
/// # Panics
///
/// Panics if GPUI cannot open the initial window.
pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("NetStacks".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| EmptyWindow),
        )
        .expect("failed to open the NetStacks window");
        cx.activate(true);
    });
}
