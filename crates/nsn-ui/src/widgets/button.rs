//! The one button of the app (`docs/06` §10): text, icon and label, or icon only.
//!
//! Every clickable control that looks like a button is a [`Button`]: modal and
//! popover actions, the tab capsule's +, History, header and command-row
//! actions, find-bar controls and window controls. Its look comes from the
//! theme's tokens only, so each skin styles every button the same way, in
//! every state: rest, hover, pressed, keyboard focus (a ring), selected or
//! toggled, and disabled. Enabled buttons show the pointer cursor.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Div, ElementId, FocusHandle, FontWeight, Hsla,
    IntoElement, Pixels, Role, SharedString, Stateful, Window, div, prelude::*, px,
};

use super::icon::{Icon, IconName, icon_size};
use super::tooltip::Tooltip;
use super::{gpui_color, gpui_focus_ring};
use crate::tokens::Theme;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type ElementHook = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

/// What a button does, which decides its fill.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ButtonVariant {
    /// The one main action of a dialog, popover or header: filled with `brand`.
    Primary,
    /// An ordinary action: a panel fill with a hairline border.
    #[default]
    Secondary,
    /// A destructive action: danger text and border.
    Danger,
    /// A low-emphasis action with no fill until hovered: toolbars and rows.
    Quiet,
    /// A pill on the panel fill: header and capsule actions. Icon-only capsules are circles.
    Capsule,
    /// A control that looks like a field and opens a choice: a picker. It
    /// fills its row and its label starts at the left.
    Field,
}

/// The colours of one button state.
#[derive(Clone, Copy)]
struct Paint {
    fill: Option<Hsla>,
    text: Hsla,
    border: Option<Hsla>,
    hover: Option<Hsla>,
    pressed: Option<Hsla>,
}

/// A themed button with a required accessible name.
///
/// [`Button::new`] shows its name; [`Button::icon`] shows an icon and needs the
/// name for assistive technology and the tooltip, so an icon-only button can
/// never be built without one.
// The flags are independent states a button combines freely, not a state machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    name: SharedString,
    label: Option<SharedString>,
    icon: Option<IconName>,
    trailing_icon: Option<IconName>,
    variant: ButtonVariant,
    theme: Theme,
    focus: Option<FocusHandle>,
    enabled: bool,
    toggled: Option<bool>,
    selected: bool,
    on_chrome: bool,
    fill_width: bool,
    stacked: bool,
    row: bool,
    height: Option<Pixels>,
    shortcut: Option<SharedString>,
    on_click: Option<ClickHandler>,
    hook: Option<ElementHook>,
}

impl Button {
    /// A text button whose visible label is its accessible name.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, theme: Theme) -> Self {
        let label = label.into();
        Self::build(id.into(), label.clone(), Some(label), None, theme)
    }

    /// A text button whose visible label differs from its accessible name, as
    /// for a "+2" overflow named "2 more tabs".
    pub fn labelled(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        name: impl Into<SharedString>,
        theme: Theme,
    ) -> Self {
        Self::build(id.into(), name.into(), Some(label.into()), None, theme)
    }

    /// An icon-only button. `name` is required: it is the accessible name and
    /// the tooltip (`docs/06` §8).
    pub fn icon(
        id: impl Into<ElementId>,
        icon: IconName,
        name: impl Into<SharedString>,
        theme: Theme,
    ) -> Self {
        Self::build(id.into(), name.into(), None, Some(icon), theme)
    }

    /// A button with an icon before its visible label (the Windows command row).
    pub fn icon_label(
        id: impl Into<ElementId>,
        icon: IconName,
        label: impl Into<SharedString>,
        theme: Theme,
    ) -> Self {
        let label = label.into();
        Self::build(id.into(), label.clone(), Some(label), Some(icon), theme)
    }

    fn build(
        id: ElementId,
        name: SharedString,
        label: Option<SharedString>,
        icon: Option<IconName>,
        theme: Theme,
    ) -> Self {
        Self {
            id,
            name,
            label,
            icon,
            trailing_icon: None,
            variant: ButtonVariant::default(),
            theme,
            focus: None,
            enabled: true,
            toggled: None,
            selected: false,
            on_chrome: false,
            fill_width: false,
            stacked: false,
            row: false,
            height: None,
            shortcut: None,
            on_click: None,
            hook: None,
        }
    }

    /// Put the icon above the label, as a toolbar tab does (macOS settings).
    #[must_use]
    pub const fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    /// Fill the row, with the icon and label at its start, as an item of a
    /// navigation list does.
    #[must_use]
    pub const fn row(mut self, row: bool) -> Self {
        self.row = row;
        self
    }

    /// Show `icon` before the visible label.
    #[must_use]
    pub const fn leading_icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Show `icon` after the visible label, at the far end (a picker's chevron).
    #[must_use]
    pub const fn trailing_icon(mut self, icon: IconName) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    /// Choose the variant.
    #[must_use]
    pub const fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Make the button a keyboard focus target with this handle.
    #[must_use]
    pub fn focus(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    /// Enable or disable the button. A disabled button is muted, reports
    /// itself disabled and ignores clicks.
    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Make the button a toggle and report its state.
    #[must_use]
    pub const fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    /// Show the button as the selected one of a group (a capsule segment, a view switcher).
    #[must_use]
    pub const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Draw the button for a `bg.chrome` surface.
    #[must_use]
    pub const fn on_chrome(mut self, on_chrome: bool) -> Self {
        self.on_chrome = on_chrome;
        self
    }

    /// Stretch the button to share its row equally (GNOME dialog buttons).
    #[must_use]
    pub const fn fill_width(mut self, fill: bool) -> Self {
        self.fill_width = fill;
        self
    }

    /// Override the height, for a dialog's action row or a row's small action.
    #[must_use]
    pub const fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// Report a keyboard shortcut to assistive technology.
    #[must_use]
    pub fn shortcut(mut self, shortcut: Option<impl Into<SharedString>>) -> Self {
        self.shortcut = shortcut.map(Into::into);
        self
    }

    /// Run `handler` on a click, or on Enter or Space while focused.
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Let a shared widget add what it needs to the element, such as an
    /// anchor's bounds tracking or a popover's key handling. Never for styling.
    #[must_use]
    pub(crate) fn hook(
        mut self,
        hook: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static,
    ) -> Self {
        self.hook = Some(Box::new(hook));
        self
    }

    /// The accessible name.
    #[must_use]
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The colours of the button's state. Hover and pressed fills are absent
    /// while the button is disabled.
    fn paint(&self) -> Paint {
        let colors = self.theme.colors;
        let surface = if self.on_chrome {
            colors.bg.chrome
        } else {
            colors.bg.panel
        };
        let text = if self.on_chrome {
            colors.fg.on_chrome
        } else {
            colors.fg.text
        };
        let filled = self.variant != ButtonVariant::Quiet;
        let hover = gpui_color(if self.on_chrome {
            colors.bg.panel
        } else {
            colors.bg.hover
        });
        let pressed = gpui_color(colors.bg.active);
        if !self.enabled {
            return Paint {
                fill: filled.then(|| gpui_color(surface)),
                text: gpui_color(colors.fg.muted),
                border: filled.then(|| gpui_color(colors.border.normal)),
                hover: None,
                pressed: None,
            };
        }
        if self.selected || self.toggled == Some(true) {
            return Paint {
                fill: Some(pressed),
                text: gpui_color(colors.fg.text),
                border: Some(gpui_color(if self.toggled == Some(true) {
                    colors.border.control
                } else {
                    colors.border.normal
                })),
                hover: Some(pressed),
                pressed: Some(pressed),
            };
        }
        let brand = gpui_color(colors.brand);
        match self.variant {
            ButtonVariant::Primary => Paint {
                fill: Some(brand),
                text: gpui_color(colors.fg.on_selected),
                border: None,
                hover: Some(brand.opacity(0.86)),
                pressed: Some(brand.opacity(0.72)),
            },
            ButtonVariant::Secondary | ButtonVariant::Capsule => Paint {
                fill: Some(gpui_color(surface)),
                text: gpui_color(text),
                border: Some(gpui_color(colors.border.normal)),
                hover: Some(hover),
                pressed: Some(pressed),
            },
            ButtonVariant::Field => Paint {
                fill: Some(gpui_color(colors.bg.panel)),
                text: gpui_color(colors.fg.text),
                border: Some(gpui_color(colors.border.control)),
                hover: Some(hover),
                pressed: Some(pressed),
            },
            ButtonVariant::Danger => Paint {
                fill: Some(gpui_color(surface)),
                text: gpui_color(colors.danger),
                border: Some(gpui_color(colors.danger)),
                hover: Some(hover),
                pressed: Some(pressed),
            },
            ButtonVariant::Quiet => Paint {
                fill: None,
                text: gpui_color(text),
                border: None,
                hover: Some(hover),
                pressed: Some(pressed),
            },
        }
    }
}

impl RenderOnce for Button {
    // One declared element: name, state, size, colours, then content.
    #[allow(clippy::too_many_lines)]
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let paint = self.paint();
        let icon_only = self.label.is_none();
        let field = self.variant == ButtonVariant::Field;
        let height = self.height.unwrap_or_else(|| {
            px(f32::from(if icon_only {
                theme.size.icon_button
            } else if field {
                theme.size.control
            } else {
                theme.size.button
            }))
        });
        let radius = match self.variant {
            ButtonVariant::Capsule => px(f32::from(theme.radius.capsule)),
            ButtonVariant::Field => px(f32::from(theme.radius.control)),
            _ => px(f32::from(theme.radius.button)),
        };
        // An icon is a little larger than the text, and never crowds a small button.
        let glyph = if self.stacked {
            // A toolbar tab's icon is the larger part of it.
            icon_size(theme.typography.body) * 1.4
        } else {
            icon_size(theme.typography.body)
                .min(height - px(6.))
                .max(px(10.))
        };
        let stacked = self.stacked && !icon_only;
        let enabled = self.enabled;
        let tooltip_text = self.name.clone();
        let selector_name = self.name.clone();
        let mut element = div()
            .id(self.id)
            // Tests find a drawn button by its accessible name.
            .debug_selector(move || format!("button: {selector_name}"))
            .role(Role::Button)
            .aria_label(self.name.clone())
            .when_some(self.shortcut, |element, shortcut| {
                element.aria_keyshortcuts(shortcut)
            })
            .when_some(self.toggled, |element, on| {
                element.aria_toggled(gpui::accesskit::Toggled::from(on))
            })
            .when(!enabled, |element| {
                element.a11y_synthetic_children(|builder| builder.parent_node().set_disabled())
            })
            .when_some(self.focus.as_ref(), |element, focus| {
                element.track_focus(focus)
            })
            .flex()
            .when(!stacked, gpui::Styled::flex_row)
            .when(stacked, gpui::Styled::flex_col)
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(f32::from(theme.spacing.space_1) + 2.))
            .when(!stacked, |element| element.h(height))
            .when(stacked, |element| {
                element
                    .min_h(height)
                    .gap(px(f32::from(theme.spacing.space_1) / 2.))
                    .py(px(f32::from(theme.spacing.space_1)))
                    .px(px(f32::from(theme.spacing.space_2)))
            })
            .min_w(height)
            .when(icon_only, |element| element.w(height))
            .when(!icon_only && !stacked, |element| {
                element.px(px(f32::from(theme.spacing.space_3))).min_w_0()
            })
            .when(self.fill_width, |element| element.flex_1().min_w_0())
            .when(field || self.row, |element| {
                element.w_full().justify_start()
            })
            .rounded(radius)
            .when_some(paint.fill, Styled::bg)
            .when_some(paint.border, |element, border| {
                element.border_1().border_color(border)
            })
            .text_color(paint.text)
            .text_size(px(f32::from(if stacked {
                theme.typography.caption
            } else {
                theme.typography.body
            })))
            .when(
                matches!(self.variant, ButtonVariant::Primary | ButtonVariant::Danger),
                |element| element.font_weight(FontWeight::SEMIBOLD),
            )
            // The ring shows for keyboard focus, not after a click.
            .focus_visible(move |style| style.shadow(vec![gpui_focus_ring(theme)]))
            .when(enabled, gpui::Styled::cursor_pointer)
            .when_some(paint.hover, |element, hover| {
                element.hover(move |style| style.bg(hover))
            })
            .when_some(paint.pressed, |element, pressed| {
                element.active(move |style| style.bg(pressed))
            })
            .when(icon_only, |element| {
                element.tooltip(move |_window, cx| -> AnyView {
                    Tooltip::view(tooltip_text.clone(), theme, cx)
                })
            })
            .when_some(self.icon, |element, icon| {
                element.child(Icon::new(icon, glyph, paint.text))
            })
            .when_some(self.label, |element, label| {
                element.child(
                    div()
                        .min_w_0()
                        .when(field, gpui::Styled::flex_1)
                        .truncate()
                        .child(label),
                )
            })
            .when_some(self.trailing_icon, |element, icon| {
                element.child(Icon::new(icon, glyph, gpui_color(theme.colors.fg.muted)))
            });
        if enabled && let Some(handler) = self.on_click {
            element = element.on_click(move |event, window, cx| handler(event, window, cx));
        }
        if let Some(hook) = self.hook {
            element = hook(element);
        }
        element
    }
}

/// Buttons laid out in one row, as a dialog or popover action row.
///
/// `equal` stretches every button to the same width (GNOME dialogs);
/// otherwise they sit at the end of the row. The row wraps when it is too
/// narrow for its buttons, so none is ever cut off.
pub(crate) fn action_row(theme: Theme, equal: bool, buttons: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .flex_none()
        .items_center()
        .when(!equal, gpui::Styled::justify_end)
        .gap(px(f32::from(theme.spacing.space_2)))
        .children(buttons)
        .into_any_element()
}
