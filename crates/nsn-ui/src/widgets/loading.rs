//! The loading dots: three small muted dots that pulse one after another
//! while a lookup is out (`docs/06` §10).
//!
//! The pulse changes opacity only, never the size or position of a dot, so a
//! card does not re-lay-out while it waits. With motion off (a zero motion
//! token, or the system's reduced-motion setting) the dots hold still.

use std::time::Duration;

use gpui::{Animation, AnimationExt, ElementId, IntoElement, Window, div, prelude::*, px};

use super::gpui_color;
use crate::tokens::Theme;

/// How long one pulse takes.
const PERIOD: Duration = Duration::from_millis(1200);
/// How far each dot trails the one before it, as a share of [`PERIOD`].
const STAGGER: f32 = 1. / 6.;
/// The dimmest a dot gets.
const LOW: f32 = 0.3;
/// How many dots there are.
const DOTS: usize = 3;
/// Opacity of a still dot.
const STILL: f32 = 0.6;
/// Gap between dots, in logical pixels.
const GAP: f32 = 3.;

/// Three pulsing dots, each `diameter` logical pixels across.
#[derive(IntoElement)]
pub struct LoadingDots {
    id: ElementId,
    diameter: f32,
    theme: Theme,
}

impl LoadingDots {
    /// Dots named `id`, which must be unique among the animations of the
    /// window, drawn `diameter` pixels across.
    pub fn new(id: impl Into<ElementId>, diameter: f32, theme: Theme) -> Self {
        Self {
            id: id.into(),
            diameter,
            theme,
        }
    }
}

/// The opacity of dot `index` at `progress` (0 to 1) through a pulse: up
/// and down in a triangle, shifted per dot.
fn pulse(index: usize, progress: f32) -> f32 {
    // `index` is at most `DOTS`, which a float holds exactly.
    #[allow(clippy::cast_precision_loss)]
    let shift = STAGGER * index as f32;
    let phase = (progress + 1. - shift).fract();
    let level = (if phase < 0.5 { phase } else { 1. - phase }) * 2.;
    LOW + (1. - LOW) * level
}

impl RenderOnce for LoadingDots {
    fn render(self, _window: &mut Window, _cx: &mut gpui::App) -> impl IntoElement {
        let colour = gpui_color(self.theme.colors.fg.muted);
        let still = self.theme.motion.normal_ms == 0;
        let diameter = px(self.diameter);
        let id = self.id;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(GAP))
            .children((0..DOTS).map(|index| {
                let dot = div().size(diameter).flex_none().rounded_full().bg(colour);
                if still {
                    return dot.opacity(STILL).into_any_element();
                }
                dot.with_animation(
                    (id.clone(), format!("dot-{index}")),
                    Animation::new(PERIOD).repeat(),
                    move |dot, progress| dot.opacity(pulse(index, progress)),
                )
                .into_any_element()
            }))
    }
}
