//! Widget set on GPUI, theme tokens, skins, views, modals, popovers, and keymaps.

#![forbid(unsafe_code)]

pub mod tokens;
pub mod views;
pub mod widgets;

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
/// If GPUI cannot open the initial window, this prints the error to stderr and
/// exits the process with a non-zero status.
pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        if let Err(error) = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("NetStacks".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| EmptyWindow),
        ) {
            eprintln!("failed to open the NetStacks window: {error}");
            std::process::exit(1);
        }
        cx.activate(true);
    });
}
