//! The raw block: a source's JSON answer, shown as it came, in a dark inset
//! well that scrolls when it is long (`docs/06` §10).

use gpui::{ElementId, FontWeight, IntoElement, Role, SharedString, Window, div, prelude::*, px};

use super::gpui_color;
use crate::tokens::Theme;
use crate::views::resolve_font_family;

/// Text size, in logical pixels.
const TEXT_SIZE: f32 = 10.;
/// Tallest the block grows before it scrolls, in logical pixels.
const MAX_HEIGHT: f32 = 240.;
/// Corner radius, in logical pixels.
const RADIUS: f32 = 3.;
/// Alpha of the black well, about 25%.
const WELL_ALPHA: f32 = 0.25;

/// A scrolling block of monospace text.
#[derive(IntoElement)]
pub struct RawBlock {
    id: ElementId,
    label: SharedString,
    text: SharedString,
    theme: Theme,
}

impl RawBlock {
    /// A block whose accessible name is `label`, showing `text` line by line.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        text: impl Into<SharedString>,
        theme: Theme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            text: text.into(),
            theme,
        }
    }
}

impl RenderOnce for RawBlock {
    fn render(self, window: &mut Window, _cx: &mut gpui::App) -> impl IntoElement {
        let theme = self.theme;
        let mono = resolve_font_family(
            theme.typography.font_mono,
            "monospace",
            window.text_system().as_ref(),
        );
        let selector = format!("raw: {}", self.label);
        div()
            .id(self.id)
            .debug_selector(move || selector.clone())
            .role(Role::Group)
            .aria_label(self.label)
            .mt(px(f32::from(theme.spacing.space_1) / 2.))
            .px(px(f32::from(theme.spacing.space_1)))
            .py(px(2.))
            .max_h(px(MAX_HEIGHT))
            .overflow_y_scroll()
            .rounded(px(RADIUS))
            .bg(gpui::black().opacity(WELL_ALPHA))
            .text_color(gpui_color(theme.colors.fg.text))
            .font_family(mono)
            .font_weight(FontWeight::NORMAL)
            .text_size(px(TEXT_SIZE))
            .flex()
            .flex_col()
            .children(
                self.text
                    .lines()
                    .map(|line| {
                        div()
                            .whitespace_nowrap()
                            .child(SharedString::from(line.to_owned()))
                    })
                    .collect::<Vec<_>>(),
            )
    }
}
