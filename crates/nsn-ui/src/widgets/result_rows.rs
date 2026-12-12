//! Result rows: one row per target of a batch job, each with a status icon
//! and a title, that opens to the output the target printed (`docs/06` §10,
//! Broadcast Command's results).

use std::rc::Rc;

use gpui::{App, IntoElement, Role, SharedString, Window, div, prelude::*, px};

use super::{Button, ButtonVariant, IconName, RawBlock};
use crate::tokens::Theme;

type ToggleHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// One row: how the target ended, its name, and the text that opens under it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResultRow {
    /// The status icon.
    pub icon: IconName,
    /// The target's name.
    pub title: SharedString,
    /// The status in words, which names the icon for assistive technology.
    pub status: SharedString,
    /// What opens under the row: the output, or why there is none.
    pub body: SharedString,
    /// Whether the body is showing.
    pub expanded: bool,
}

/// A list of [`ResultRow`]s. The owner keeps which rows are open and answers
/// [`ResultRows::on_toggle`].
#[derive(IntoElement)]
pub struct ResultRows {
    id: &'static str,
    rows: Vec<ResultRow>,
    theme: Theme,
    on_toggle: Option<ToggleHandler>,
}

impl ResultRows {
    /// The rows, top to bottom.
    #[must_use]
    pub fn new(id: &'static str, rows: Vec<ResultRow>, theme: Theme) -> Self {
        Self {
            id,
            rows,
            theme,
            on_toggle: None,
        }
    }

    /// Run `handler` with a row's index when its header is activated.
    #[must_use]
    pub fn on_toggle(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ResultRows {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let id = self.id;
        div()
            .id(id)
            .role(Role::List)
            .flex()
            .flex_col()
            .gap(px(f32::from(theme.spacing.space_1) / 2.))
            .children(self.rows.into_iter().enumerate().map(|(index, row)| {
                let label = format!("{} \u{b7} {}", row.title, row.status);
                let chevron = if row.expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                };
                let mut header = Button::new((id, index), label, theme)
                    .variant(ButtonVariant::Quiet)
                    .row(true)
                    .leading_icon(row.icon)
                    .trailing_icon(chevron);
                if let Some(toggle) = self.on_toggle.clone() {
                    header = header.on_click(move |_event, window, cx| toggle(index, window, cx));
                }
                div()
                    .flex()
                    .flex_col()
                    .child(header)
                    .when(row.expanded, |column| {
                        column.child(RawBlock::new(
                            ("result-output", index),
                            format!("Output of {}", row.title),
                            row.body.clone(),
                            theme,
                        ))
                    })
            }))
    }
}
