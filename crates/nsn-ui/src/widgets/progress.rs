//! A progress bar: how much of a known amount is done (`docs/06` §10, M2-T10).
//!
//! Feature code says how far along the work is; the track, the fill, the
//! height and the colours are decided here. An unknown total draws an empty
//! track and reports no value, so an assistive technology says "busy".

use gpui::{
    App, ElementId, IntoElement, Role, SharedString, Window, div, prelude::*, px, relative,
};

use super::gpui_color;
use crate::tokens::Theme;

/// How tall the bar is, in logical pixels.
const HEIGHT: f32 = 4.;

/// How the fill reads.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProgressTone {
    /// Work under way: the brand colour.
    #[default]
    Active,
    /// Done: the success colour.
    Done,
    /// Stopped by a failure or a cancel: the danger colour.
    Stopped,
}

/// A thin bar whose fill shows the fraction of a task that is done.
#[derive(IntoElement)]
pub struct ProgressBar {
    id: ElementId,
    label: SharedString,
    fraction: Option<f32>,
    tone: ProgressTone,
    theme: Theme,
}

impl ProgressBar {
    /// A bar named `label` (its accessible name) at `fraction` done, from 0 to
    /// 1; `None` when the total is not known.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        fraction: Option<f32>,
        theme: Theme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            fraction: fraction.map(|value| value.clamp(0., 1.)),
            tone: ProgressTone::Active,
            theme,
        }
    }

    /// Draw the fill as `tone`.
    #[must_use]
    pub const fn tone(mut self, tone: ProgressTone) -> Self {
        self.tone = tone;
        self
    }

    /// The fraction done, clamped to 0 to 1, when known.
    #[must_use]
    pub const fn fraction(&self) -> Option<f32> {
        self.fraction
    }
}

impl RenderOnce for ProgressBar {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let colors = self.theme.colors;
        let fill = match self.tone {
            ProgressTone::Active => colors.brand,
            ProgressTone::Done => colors.success,
            ProgressTone::Stopped => colors.danger,
        };
        let bar = div()
            .id(self.id)
            .role(Role::ProgressIndicator)
            .aria_label(self.label)
            .w_full()
            .h(px(HEIGHT))
            .rounded(px(HEIGHT / 2.))
            .overflow_hidden()
            .bg(gpui_color(colors.border.normal));
        match self.fraction {
            Some(fraction) => bar
                .aria_min_numeric_value(0.)
                .aria_max_numeric_value(100.)
                .aria_numeric_value(f64::from((fraction * 100.).round()))
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded(px(HEIGHT / 2.))
                        .bg(gpui_color(fill)),
                ),
            None => bar,
        }
    }
}
