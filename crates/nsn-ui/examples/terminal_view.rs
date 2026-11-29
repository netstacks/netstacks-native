//! Bare terminal-view example with deterministic scheduled output.

use std::time::Duration;

use gpui::{App, Context, Entity, Render, Window, prelude::*};
use nsn_term::{OutputGenerator, TerminalModel};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::TerminalView;

struct TerminalExample {
    terminal: Entity<TerminalView>,
    generator: OutputGenerator,
    smoke_frames_remaining: Option<usize>,
}

impl TerminalExample {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let terminal = cx.new(|cx| {
            TerminalView::new(
                TerminalModel::new(100, 30, 10_000),
                tokens(Skin::Gnome, Theme::dark()),
                cx,
            )
        });
        let smoke_frames_remaining = std::env::var_os("NSN_TERMINAL_EXAMPLE_SMOKE")
            .filter(|value| value == "1")
            .map(|_| 30);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_running = this.update_in(cx, |this, _window, cx| {
                    let output = this.generator.chunk(4096);
                    this.terminal.update(cx, |terminal, cx| {
                        terminal.feed(&output, cx);
                    });
                    if let Some(remaining) = &mut this.smoke_frames_remaining {
                        *remaining = remaining.saturating_sub(1);
                        if *remaining == 0 {
                            cx.quit();
                            return false;
                        }
                    }
                    true
                });
                if !matches!(keep_running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        Self {
            terminal,
            generator: OutputGenerator::new(),
            smoke_frames_remaining,
        }
    }
}

impl Render for TerminalExample {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        self.terminal.clone()
    }
}

#[allow(clippy::default_trait_access)] // This example deliberately uses only bare default window options.
fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.open_window(Default::default(), |window, cx| {
            cx.new(|cx| TerminalExample::new(window, cx))
        })
        .expect("failed to open the terminal example window");
        cx.activate(true);
    });
}
