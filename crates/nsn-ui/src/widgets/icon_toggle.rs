//! The glyph toggle: a small bordered button whose label is a short mono
//! glyph such as `{}`, lit with the success tint while it is on. It is the
//! raw-response switch of a lookup card section (`docs/06` §10).

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, Role, SharedString, Window, div, prelude::*, px};

use super::{Tooltip, gpui_color, gpui_focus_ring};
use crate::tokens::Theme;
use crate::views::resolve_font_family;

/// Text size of the glyph, in logical pixels.
const GLYPH_SIZE: f32 = 9.;
/// Corner radius, in logical pixels.
const RADIUS: f32 = 2.;
/// Fill alpha when on, about 15%.
const ON_FILL_ALPHA: u8 = 38;
/// Border alpha when on, about 30%.
const ON_BORDER_ALPHA: u8 = 77;

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A two-state button labelled with a glyph.
#[derive(IntoElement)]
pub struct IconToggle {
    id: ElementId,
    glyph: SharedString,
    name: SharedString,
    on: bool,
    theme: Theme,
    on_click: Option<Handler>,
}

impl IconToggle {
    /// A toggle drawn as `glyph`, whose `name` says what it switches (the
    /// accessible name and the tooltip), currently `on` or off.
    pub fn new(
        id: impl Into<ElementId>,
        glyph: impl Into<SharedString>,
        name: impl Into<SharedString>,
        on: bool,
        theme: Theme,
    ) -> Self {
        Self {
            id: id.into(),
            glyph: glyph.into(),
            name: name.into(),
            on,
            theme,
            on_click: None,
        }
    }

    /// What a click, or Enter or Space on the focused toggle, runs.
    #[must_use]
    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IconToggle {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let mono = resolve_font_family(
            theme.typography.font_mono,
            "monospace",
            window.text_system().as_ref(),
        );
        let (text, border, fill) = if self.on {
            (
                colors.success,
                colors.success.with_alpha(ON_BORDER_ALPHA),
                Some(colors.success.with_alpha(ON_FILL_ALPHA)),
            )
        } else {
            (colors.fg.muted, colors.border.control, None)
        };
        let name = self.name.clone();
        let selector = format!("toggle: {}", self.name);
        let hover = colors.bg.hover;
        div()
            .id(self.id)
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(self.name)
            .aria_toggled(gpui::accesskit::Toggled::from(self.on))
            .tab_index(0)
            .flex_none()
            .px(px(f32::from(theme.spacing.space_1)))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(gpui_color(border))
            .when_some(fill, |toggle, fill| toggle.bg(gpui_color(fill)))
            .text_color(gpui_color(text))
            .font_family(mono)
            .text_size(px(GLYPH_SIZE))
            .line_height(gpui::relative(1.4))
            .cursor_pointer()
            .when(!self.on, |toggle| {
                toggle.hover(move |style| style.bg(gpui_color(hover)))
            })
            .focus_visible(move |style| style.shadow(gpui_focus_ring(theme)))
            .tooltip(move |_window, cx| Tooltip::view(name.clone(), theme, cx))
            .when_some(self.on_click, |toggle, handler| {
                toggle.on_click(move |_event, window, cx| handler(window, cx))
            })
            .child(self.glyph)
    }
}
