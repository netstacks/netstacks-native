//! The tooltip shown for icon-only buttons and for truncated text.

use gpui::{
    AnyView, App, AppContext, Context, IntoElement, Render, SharedString, Window, div, prelude::*,
    px,
};

use super::{gpui_color, gpui_shadow};
use crate::tokens::Theme;

/// A small panel holding the full text of something shown short.
pub struct Tooltip {
    text: SharedString,
    theme: Theme,
}

impl Tooltip {
    /// A tooltip view for `text`, for GPUI's `tooltip` builder.
    pub fn view(text: impl Into<SharedString>, theme: Theme, cx: &mut App) -> AnyView {
        let text = text.into();
        cx.new(|_| Self { text, theme }).into()
    }

    /// The text the tooltip shows.
    #[must_use]
    pub fn text(&self) -> &SharedString {
        &self.text
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        div()
            .max_w(px(f32::from(theme.size.tab_max) * 2.))
            .px(px(f32::from(theme.spacing.space_2)))
            .py(px(f32::from(theme.spacing.space_1)))
            .rounded(px(f32::from(theme.radius.control)))
            .border_1()
            .border_color(gpui_color(theme.colors.border.normal))
            .bg(gpui_color(theme.colors.bg.panel))
            .text_color(gpui_color(theme.colors.fg.text))
            .text_size(px(f32::from(theme.typography.caption)))
            .shadow(vec![gpui_shadow(theme.elevation.popover)])
            .child(self.text.clone())
    }
}
