//! The parts a lookup card is laid out from: a section per source, and the
//! one-line notes that stand in for facts (`docs/06` §10).
//!
//! The card's frame, header, close button and drag handle come from the
//! [`Popover`](super::Popover) it hangs in ([`CardChrome`](super::popover::CardChrome));
//! the key/value rows, chips, raw block, toggle and loading dots are their own
//! widgets. This file only arranges them.

use gpui::{AnyElement, App, ElementId, IntoElement, SharedString, Window, div, prelude::*, px};

use super::chip::Chip;
use super::form::Tone;
use super::icon_toggle::IconToggle;
use super::loading::LoadingDots;
use super::{gpui_color, raw_block::RawBlock};
use crate::tokens::Theme;

/// Padding of a section, in logical pixels: sides, top and bottom.
const SIDE: f32 = 7.;
const TOP: f32 = 3.;
const BOTTOM: f32 = 4.;
/// Gap between a section's header row and its body, in logical pixels.
const BODY_GAP: f32 = 2.;
/// Diameter of the loading dots, in logical pixels.
const DOT: f32 = 5.;

/// What a section shows under its tag.
enum Body {
    /// The question is out.
    Looking,
    /// The rows, and the source's raw answer when it is switched on.
    Content(Vec<AnyElement>),
}

/// One source's part of a card: its tag chip on the left and, when the source
/// has a raw answer, the `{}` toggle on the right, over the rows.
#[derive(IntoElement)]
pub struct LookupSection {
    id: ElementId,
    tag: Chip,
    toggle: Option<IconToggle>,
    body: Body,
    raw: Option<(SharedString, SharedString)>,
    last: bool,
    theme: Theme,
}

impl LookupSection {
    /// A section named `id` (unique in the window) under `tag`.
    pub fn new(id: impl Into<ElementId>, tag: Chip, theme: Theme) -> Self {
        Self {
            id: id.into(),
            tag,
            toggle: None,
            body: Body::Content(Vec::new()),
            raw: None,
            last: false,
            theme,
        }
    }

    /// The `{}` toggle in the header row.
    #[must_use]
    pub fn toggle(mut self, toggle: IconToggle) -> Self {
        self.toggle = Some(toggle);
        self
    }

    /// Show loading dots in place of rows.
    #[must_use]
    pub fn looking(mut self) -> Self {
        self.body = Body::Looking;
        self
    }

    /// Add `row` under the header.
    #[must_use]
    pub fn row(mut self, row: impl IntoElement) -> Self {
        if let Body::Content(rows) = &mut self.body {
            rows.push(row.into_any_element());
        }
        self
    }

    /// Show `text`, named `label`, in a raw block under the rows.
    #[must_use]
    pub fn raw(mut self, label: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        self.raw = Some((label.into(), text.into()));
        self
    }

    /// Mark the last section, which has no hairline under it.
    #[must_use]
    pub const fn last(mut self, last: bool) -> Self {
        self.last = last;
        self
    }
}

impl RenderOnce for LookupSection {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let id = self.id;
        let selector = format!("card-section: {id}");
        let body = match self.body {
            Body::Looking => vec![
                div()
                    .flex()
                    .flex_row()
                    .justify_center()
                    .py(px(2.))
                    .child(LoadingDots::new((id.clone(), "dots"), DOT, theme))
                    .into_any_element(),
            ],
            Body::Content(rows) => rows,
        };
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .flex_col()
            .gap(px(BODY_GAP))
            .px(px(SIDE))
            .pt(px(TOP))
            .pb(px(BOTTOM))
            .when(!self.last, |section| {
                section
                    .border_b_1()
                    .border_color(gpui_color(theme.colors.border.normal))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(self.tag)
                    .children(self.toggle),
            )
            .children(body)
            .children(
                self.raw
                    .map(|(label, text)| RawBlock::new((id, "raw"), label, text, theme)),
            )
    }
}

/// A line that stands in for facts: what the source found nothing to say
/// about, in italic muted text, or how it failed, in the danger colour.
#[derive(IntoElement)]
pub struct CardNote {
    text: SharedString,
    tone: Tone,
    theme: Theme,
}

impl CardNote {
    /// A note in `tone`: muted for an empty answer, danger for a failure.
    pub fn new(text: impl Into<SharedString>, tone: Tone, theme: Theme) -> Self {
        Self {
            text: text.into(),
            tone,
            theme,
        }
    }
}

impl RenderOnce for CardNote {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .w_full()
            .text_center()
            .italic()
            .text_color(gpui_color(self.tone.color(&self.theme)))
            .child(self.text)
    }
}
