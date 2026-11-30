//! The chrome's surfaces: the window, the content card, bars, the sidebar,
//! capsules and cards (`docs/06` §4, §9, §10).
//!
//! A skin lays these out; it never picks a fill, border, radius or shadow of
//! its own. Every surface is opaque except the window itself, which shows the
//! platform material only behind the floating macOS sidebar.

use gpui::{Div, FontWeight, Hsla, IntoElement, SharedString, div, prelude::*, px};

use super::{gpui_color, gpui_shadow};
use crate::tokens::Theme;

/// Which surface to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    /// The window behind everything: `bg.app`.
    Window,
    /// The window with no fill of ours, so the platform's material shows
    /// (macOS, around the floating sidebar; `docs/06` §9).
    Material,
    /// The opaque area that holds the terminal: `bg.panel`.
    Content,
    /// The area around and behind the terminal, in the terminal theme's
    /// background, so the terminal's padding and the macOS header row blend
    /// with the grid.
    Terminal(Hsla),
    /// The hairline frame around one pane of a split tab.
    PaneFrame,
    /// The Windows content card: `bg.panel`, a hairline border and a rounded
    /// top-left corner where it meets the title bar and the navigation list.
    ContentCard,
    /// A title bar or header bar on `bg.chrome` (Windows; GNOME in dark).
    Chrome,
    /// A header bar on `bg.panel_tint` with a hairline bottom border (GNOME).
    HeaderBar,
    /// A command row or a status bar: `bg.panel_tint` with a hairline border
    /// on the side that meets the content (`top` for a status bar).
    Bar {
        /// Draw the hairline at the top instead of the bottom.
        top: bool,
    },
    /// The floating macOS sidebar: `bg.panel_tint`, `radius.panel`, a hairline
    /// border and the popover elevation.
    FloatingSidebar,
    /// A docked sidebar with a hairline on its right (Windows, GNOME).
    DockedSidebar,
    /// A small card inside a sidebar: the vault and mode status.
    Card,
    /// A floating capsule: the tab capsule, the macOS status capsule.
    Capsule,
    /// The strip under a tab whose session ended.
    Banner,
}

/// A `div` drawn as `surface`, ready for the skin to lay out.
#[must_use]
pub fn surface(surface: Surface, theme: Theme) -> Div {
    let colors = theme.colors;
    let base = div().text_color(gpui_color(colors.fg.text));
    match surface {
        Surface::Window => base.bg(gpui_color(colors.bg.app)),
        Surface::Material => base,
        Surface::Content => base.bg(gpui_color(colors.bg.panel)),
        Surface::Terminal(background) => base.bg(background),
        Surface::PaneFrame => base
            .border_1()
            .border_color(gpui_color(colors.border.normal)),
        Surface::ContentCard => base
            .bg(gpui_color(colors.bg.panel))
            .border_t_1()
            .border_l_1()
            .border_color(gpui_color(colors.border.normal))
            .rounded_tl(px(f32::from(theme.radius.panel))),
        Surface::Chrome => base
            .bg(gpui_color(colors.bg.chrome))
            .text_color(gpui_color(colors.fg.on_chrome)),
        Surface::HeaderBar => base
            .bg(gpui_color(colors.bg.panel_tint))
            .border_b_1()
            .border_color(gpui_color(colors.border.normal)),
        Surface::Bar { top } => {
            let bar = base
                .bg(gpui_color(colors.bg.panel_tint))
                .border_color(gpui_color(colors.border.normal));
            if top {
                bar.border_t_1()
            } else {
                bar.border_b_1()
            }
        }
        Surface::FloatingSidebar => base
            .bg(gpui_color(colors.bg.panel_tint))
            .rounded(px(f32::from(theme.radius.panel)))
            .border_1()
            .border_color(gpui_color(colors.border.normal))
            .shadow(vec![gpui_shadow(theme.elevation.popover)]),
        Surface::DockedSidebar => base
            .bg(gpui_color(colors.bg.panel_tint))
            .border_r_1()
            .border_color(gpui_color(colors.border.normal)),
        Surface::Card => base
            .bg(gpui_color(colors.bg.panel))
            .rounded(px(f32::from(theme.radius.panel.min(14))))
            .border_1()
            .border_color(gpui_color(colors.border.normal)),
        Surface::Capsule => base
            .bg(gpui_color(colors.bg.panel))
            .rounded(px(f32::from(theme.radius.capsule)))
            .border_1()
            .border_color(gpui_color(colors.border.normal)),
        Surface::Banner => base
            .bg(gpui_color(colors.bg.panel_tint))
            .border_t_1()
            .border_color(gpui_color(colors.border.normal)),
    }
}

/// How a line of chrome text reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextRole {
    /// A session or page title in a header.
    Title,
    /// A muted line under a title.
    Subtitle,
    /// Muted small text: a status bar, a card's second line.
    Caption,
    /// Body text.
    Body,
    /// A strong line: a card's first line.
    Strong,
    /// Something went wrong.
    Danger,
}

/// One line of chrome text that ends in an ellipsis when it does not fit.
#[must_use]
pub fn text(role: TextRole, theme: Theme, content: impl Into<SharedString>) -> Div {
    let colors = theme.colors;
    let line = div().min_w_0().truncate().child(content.into());
    match role {
        TextRole::Title => line
            .text_size(px(f32::from(theme.typography.body + 1)))
            .font_weight(FontWeight::SEMIBOLD),
        TextRole::Subtitle | TextRole::Caption => line
            .text_size(px(f32::from(theme.typography.caption)))
            .text_color(gpui_color(colors.fg.muted)),
        TextRole::Body => line,
        TextRole::Strong => line.font_weight(FontWeight::SEMIBOLD),
        TextRole::Danger => line.text_color(gpui_color(colors.danger)),
    }
}

/// A title over a muted subtitle, as in the macOS content header.
#[must_use]
pub fn title_block(
    theme: Theme,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(text(TextRole::Title, theme, title))
        .children(subtitle.map(|subtitle| text(TextRole::Subtitle, theme, subtitle)))
}
