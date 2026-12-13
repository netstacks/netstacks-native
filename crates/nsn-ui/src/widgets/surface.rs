//! The chrome's surfaces: the window, the content card, bars, the sidebar,
//! capsules and cards (`docs/06` §4, §9, §10).
//!
//! A skin lays these out; it never picks a fill, border, radius or shadow of
//! its own. Content surfaces are opaque. Chrome-level surfaces (the window
//! and its gutters, bars, the sidebar) are painted at the `material` alpha of
//! the theme, so a window material shows through them uniformly; floating
//! surfaces use the glass recipe (`docs/06` §9).

use gpui::{Div, FontWeight, Hsla, IntoElement, SharedString, div, prelude::*, px};

use super::{gpui_color, gpui_glass_shadows, gpui_shadow};
use crate::tokens::{Color, Theme};

/// `color` at the alpha of a chrome-level surface.
fn chrome_fill(color: Color, alpha: u8) -> Hsla {
    gpui_color(color.with_alpha(alpha))
}

/// A sidebar's fill: `bg.panel_tint` at the chrome alpha, or solid when it
/// overlays content.
fn sidebar_fill(theme: Theme, solid: bool) -> Hsla {
    if solid {
        gpui_color(theme.colors.bg.panel_tint)
    } else {
        chrome_fill(theme.colors.bg.panel_tint, theme.material.chrome)
    }
}

/// Which surface to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    /// The window behind everything, and every gutter: `bg.app`, at the
    /// root alpha of the window material.
    Window,
    /// The opaque area that holds the terminal: `bg.content`.
    Content,
    /// The area around and behind the terminal, in the terminal theme's
    /// background, so the terminal's padding and the macOS header row blend
    /// with the grid.
    Terminal(Hsla),
    /// The hairline frame around one pane of a split tab.
    PaneFrame,
    /// The thin header over a pane of a split tab: its title, on `bg.panel_tint`
    /// with a hairline under it.
    PaneHeader,
    /// The Windows content card: `bg.content`, a hairline border and a rounded
    /// top-left corner where it meets the title bar and the navigation list.
    ContentCard,
    /// A title bar or header bar on `bg.chrome` (Windows; GNOME in dark), at
    /// the root alpha of the material: its light text needs the denser fill.
    Chrome,
    /// A header bar on `bg.panel_tint` with a hairline bottom border (GNOME).
    HeaderBar,
    /// A command row or a content footer: `bg.panel_tint` with a hairline
    /// border on the side that meets the content (`top` for a footer).
    Bar {
        /// Draw the hairline at the top instead of the bottom.
        top: bool,
    },
    /// A floating popover, menu or tooltip: the glass fill, border, top sheen
    /// and deep drop shadow. The caller sets the radius.
    FloatingPanel,
    /// A dialog's panel: [`Surface::FloatingPanel`] with the dialog shadow.
    DialogPanel,
    /// The floating macOS sidebar: `bg.panel_tint`, `radius.panel`, a hairline
    /// border and the popover elevation.
    FloatingSidebar {
        /// Opaque fill: the sidebar overlays content (auto-hide reveal).
        solid: bool,
    },
    /// A docked sidebar with a hairline on its right (Windows, GNOME).
    DockedSidebar {
        /// Opaque fill: the sidebar overlays content (auto-hide reveal).
        solid: bool,
    },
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
        Surface::Window => base.bg(chrome_fill(colors.bg.app, theme.material.root)),
        Surface::Content => base.bg(gpui_color(colors.bg.content)),
        Surface::Terminal(background) => base.bg(background),
        Surface::PaneFrame => base
            .border_1()
            .border_color(gpui_color(colors.border.normal)),
        Surface::ContentCard => base
            .bg(gpui_color(colors.bg.content))
            .border_t_1()
            .border_l_1()
            .border_color(gpui_color(colors.border.normal))
            .rounded_tl(px(f32::from(theme.radius.panel))),
        Surface::Chrome => base
            .bg(chrome_fill(colors.bg.chrome, theme.material.root))
            .text_color(gpui_color(colors.fg.on_chrome)),
        Surface::PaneHeader => base
            .bg(gpui_color(colors.bg.panel_tint))
            .border_b_1()
            .border_color(gpui_color(colors.border.normal)),
        Surface::HeaderBar => base
            .bg(chrome_fill(colors.bg.panel_tint, theme.material.chrome))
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
        Surface::FloatingPanel => base
            .bg(gpui_color(theme.glass.fill))
            .border_1()
            .border_color(gpui_color(theme.glass.border))
            .shadow(gpui_glass_shadows(
                theme.elevation.popover,
                theme.glass.sheen,
            )),
        Surface::DialogPanel => base
            .bg(gpui_color(theme.glass.fill))
            .border_1()
            .border_color(gpui_color(theme.glass.border))
            .shadow(gpui_glass_shadows(theme.elevation.modal, theme.glass.sheen)),
        Surface::FloatingSidebar { solid } => base
            .bg(sidebar_fill(theme, solid))
            .rounded(px(f32::from(theme.radius.panel)))
            .border_1()
            .border_color(gpui_color(colors.border.normal))
            .shadow(vec![gpui_shadow(theme.elevation.popover)]),
        Surface::DockedSidebar { solid } => base
            .bg(sidebar_fill(theme, solid))
            .border_r_1()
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
    /// The large title at the top of a page (Windows settings).
    PageTitle,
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
    styled(
        role,
        theme,
        div().min_w_0().truncate().child(content.into()),
    )
}

fn styled(role: TextRole, theme: Theme, line: Div) -> Div {
    let colors = theme.colors;
    match role {
        TextRole::Title => line
            .text_size(px(f32::from(theme.typography.heading)))
            .font_weight(FontWeight::SEMIBOLD),
        TextRole::Subtitle | TextRole::Caption => line
            .text_size(px(f32::from(theme.typography.caption)))
            .text_color(gpui_color(colors.fg.muted)),
        TextRole::PageTitle => line
            .text_size(px(f32::from(theme.typography.title)))
            .font_weight(FontWeight(f32::from(theme.typography.title_weight))),
        TextRole::Body => line,
        TextRole::Strong => line.font_weight(FontWeight::SEMIBOLD),
        TextRole::Danger => line.text_color(gpui_color(colors.danger)),
    }
}

/// A title over a muted subtitle, as in the macOS content header: the
/// `type.heading` title, semibold, over a `type.caption` line in `fg.muted`.
/// A `tooltip` gives the whole text when the lines are cut short (a file path).
#[must_use]
pub fn title_block(
    theme: Theme,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    tooltip: Option<SharedString>,
) -> impl IntoElement {
    div()
        .id("title-block")
        .when_some(tooltip, |block, tooltip| {
            block.tooltip(move |_window, cx| super::Tooltip::view(tooltip.clone(), theme, cx))
        })
        .flex()
        .flex_col()
        .min_w_0()
        .child(text(TextRole::Title, theme, title))
        .children(subtitle.map(|subtitle| text(TextRole::Subtitle, theme, subtitle)))
}

/// The content of a pane header: the state icon and the title, in `fg.text`
/// and medium weight on the focused pane and muted on the others. The caller
/// adds the id, the handlers and the accessible names.
#[must_use]
pub fn pane_header(
    theme: Theme,
    focused: bool,
    state: super::IconName,
    state_color: crate::tokens::Color,
    title: SharedString,
) -> Div {
    let colors = theme.colors;
    surface(Surface::PaneHeader, theme)
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .gap(px(f32::from(theme.spacing.space_2)))
        .h(px(f32::from(theme.spacing.space_5)))
        .px(px(f32::from(theme.spacing.space_2)))
        .text_size(px(f32::from(theme.typography.caption)))
        .text_color(gpui_color(if focused {
            colors.fg.text
        } else {
            colors.fg.muted
        }))
        .when(focused, |header| header.font_weight(FontWeight::MEDIUM))
        .child(super::Icon::new(
            state,
            super::icon::icon_size(theme.typography.caption),
            gpui_color(state_color),
        ))
        .child(div().flex_1().min_w_0().truncate().child(title))
}
