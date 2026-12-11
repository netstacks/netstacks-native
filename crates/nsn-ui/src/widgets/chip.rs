//! The tag chip: a tiny tinted label. It is the type badge of a lookup card
//! (`ipv4`), the source tag over a section (`NETBOX IPAM`) and a status value
//! (`Active`), which differ only in size, weight and how strong the tint is
//! (`docs/06` §10).

use gpui::{FontWeight, IntoElement, SharedString, Window, div, prelude::*, px, relative};

use super::form::Tone;
use super::gpui_color;
use crate::tokens::Theme;

/// Corner radius of every chip, in logical pixels.
const RADIUS: f32 = 2.;
/// Fill alpha of a type badge, about 15%.
const BADGE_ALPHA: u8 = 38;
/// Fill alpha of a source tag and a status value, about 18%.
const TINT_ALPHA: u8 = 46;
/// Fill alpha of the neutral tag: the text colour at about 6%, which reads on
/// any surface, glass included.
const NEUTRAL_ALPHA: u8 = 15;

/// Which of the three chips this is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Style {
    Badge,
    Value,
    Tag,
}

/// A small tinted label.
#[derive(IntoElement)]
pub struct Chip {
    text: SharedString,
    tone: Option<Tone>,
    style: Style,
    theme: Theme,
}

impl Chip {
    /// A type badge: 9px, lowercase as given, tinted with `tone`.
    pub fn badge(text: impl Into<SharedString>, tone: Tone, theme: Theme) -> Self {
        Self::build(text, Some(tone), Style::Badge, theme)
    }

    /// A status value: 9px semibold, tinted with `tone`.
    pub fn value(text: impl Into<SharedString>, tone: Tone, theme: Theme) -> Self {
        Self::build(text, Some(tone), Style::Value, theme)
    }

    /// A source tag: 8px semibold capitals, tinted with `tone`, or neutral
    /// when there is none.
    pub fn tag(text: impl Into<SharedString>, tone: Option<Tone>, theme: Theme) -> Self {
        Self::build(text, tone, Style::Tag, theme)
    }

    fn build(
        text: impl Into<SharedString>,
        tone: Option<Tone>,
        style: Style,
        theme: Theme,
    ) -> Self {
        Self {
            text: text.into(),
            tone,
            style,
            theme,
        }
    }
}

impl RenderOnce for Chip {
    fn render(self, _window: &mut Window, _cx: &mut gpui::App) -> impl IntoElement {
        let colors = self.theme.colors;
        let (size, padding, alpha, weight) = match self.style {
            Style::Badge => (9., 5., BADGE_ALPHA, FontWeight::NORMAL),
            Style::Value => (9., 5., TINT_ALPHA, FontWeight::SEMIBOLD),
            Style::Tag => (8., 4., TINT_ALPHA, FontWeight::SEMIBOLD),
        };
        let (fill, text_colour) = match self.tone {
            Some(tone) => {
                let colour = tone.color(&self.theme);
                (colour.with_alpha(alpha), colour)
            }
            None => (colors.fg.text.with_alpha(NEUTRAL_ALPHA), colors.fg.muted),
        };
        let selector = format!("chip: {}", self.text);
        let text = if self.style == Style::Tag {
            SharedString::from(self.text.to_uppercase())
        } else {
            self.text
        };
        div()
            .debug_selector(move || selector.clone())
            .flex_none()
            .px(px(padding))
            .rounded(px(RADIUS))
            .bg(gpui_color(fill))
            .text_color(gpui_color(text_colour))
            .text_size(px(size))
            .line_height(relative(1.4))
            .font_weight(weight)
            .child(text)
    }
}
