//! The key/value grid: what a lookup card lists under a source. A muted label
//! column and a value column, one row per fact; a value that has a status
//! tone is drawn as a [`Chip`] (`docs/06` §10).

use gpui::{IntoElement, SharedString, Window, div, prelude::*, px};

use super::chip::Chip;
use super::form::Tone;
use super::gpui_color;
use crate::tokens::Theme;

/// Narrowest a label column is, in logical pixels.
const LABEL_MIN_WIDTH: f32 = 56.;
/// Gap between the label and the value, in logical pixels.
const COLUMN_GAP: f32 = 6.;
/// Gap between rows, in logical pixels.
const ROW_GAP: f32 = 1.;

enum Value {
    Text(SharedString),
    Chip(SharedString, Tone),
}

/// Labelled values, one per row.
#[derive(IntoElement)]
pub struct KeyValues {
    rows: Vec<(SharedString, Value)>,
    theme: Theme,
}

impl KeyValues {
    /// An empty grid.
    #[must_use]
    pub fn new(theme: Theme) -> Self {
        Self {
            rows: Vec::new(),
            theme,
        }
    }

    /// A row whose value is plain text.
    #[must_use]
    pub fn row(mut self, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        self.rows.push((label.into(), Value::Text(value.into())));
        self
    }

    /// A row whose value is a status chip tinted with `tone`.
    #[must_use]
    pub fn chip(
        mut self,
        label: impl Into<SharedString>,
        value: impl Into<SharedString>,
        tone: Tone,
    ) -> Self {
        self.rows
            .push((label.into(), Value::Chip(value.into(), tone)));
        self
    }
}

impl RenderOnce for KeyValues {
    fn render(self, _window: &mut Window, _cx: &mut gpui::App) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        div()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .children(self.rows.into_iter().map(|(label, value)| {
                let selector = format!("fact: {label}");
                let value = match value {
                    Value::Text(text) => div().child(text),
                    Value::Chip(text, tone) => div()
                        .flex()
                        .flex_row()
                        .child(Chip::value(text, tone, theme)),
                };
                div()
                    .debug_selector(move || selector.clone())
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(COLUMN_GAP))
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(LABEL_MIN_WIDTH))
                            .text_color(gpui_color(colors.fg.muted))
                            .child(label),
                    )
                    .child(value.flex_1().min_w_0())
            }))
    }
}
