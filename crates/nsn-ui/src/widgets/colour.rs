//! A colour field: a swatch and a button that opens a palette popover.
//!
//! The popover offers the 16 terminal colours, the terminal theme's own
//! colours and the application's accent colours as swatches, and a hex field.
//! The system colour panels are platform code, so they are not used
//! (`docs/11` M2-T3).

use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, Role, SharedString, Styled, Subscription, Window, div,
    prelude::*, px, size,
};
use nsn_term::{Rgb, TerminalTheme};

use super::{
    Button, ButtonVariant, Control, Field, Form, Popover, PopoverKind, TextField, TextFieldEvent,
    gpui_color, gpui_focus_ring,
};
use crate::tokens::{Color, Theme};

/// The names of the 16 terminal colours, normal then bright.
const ANSI_NAMES: [&str; 16] = [
    "Black",
    "Red",
    "Green",
    "Yellow",
    "Blue",
    "Magenta",
    "Cyan",
    "White",
    "Bright black",
    "Bright red",
    "Bright green",
    "Bright yellow",
    "Bright blue",
    "Bright magenta",
    "Bright cyan",
    "Bright white",
];

/// Events emitted by a [`ColourField`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColourEvent {
    /// The user chose another colour, or none.
    Changed,
}

/// One colour of the palette.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Swatch {
    /// The visible and accessible name.
    pub name: SharedString,
    /// The colour, as `#rrggbb`.
    pub hex: String,
}

fn hex(rgb: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b)
}

fn hex_of(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
}

/// The palette: the 16 terminal colours, then the terminal theme's own colours
/// and the application's accent colours.
#[must_use]
pub fn palette(terminal: &TerminalTheme, theme: Theme) -> (Vec<Swatch>, Vec<Swatch>) {
    let terminal_colours = terminal
        .palette
        .iter()
        .zip(ANSI_NAMES)
        .map(|(rgb, name)| Swatch {
            name: name.into(),
            hex: hex(*rgb),
        })
        .collect();
    let colors = theme.colors;
    let theme_colours = vec![
        Swatch {
            name: "Terminal text".into(),
            hex: hex(terminal.foreground),
        },
        Swatch {
            name: "Terminal background".into(),
            hex: hex(terminal.background),
        },
        Swatch {
            name: "Terminal selection".into(),
            hex: hex(terminal.selection),
        },
        Swatch {
            name: "Accent".into(),
            hex: hex_of(colors.brand),
        },
        Swatch {
            name: "Success".into(),
            hex: hex_of(colors.success),
        },
        Swatch {
            name: "Warning".into(),
            hex: hex_of(colors.warning),
        },
        Swatch {
            name: "Danger".into(),
            hex: hex_of(colors.danger),
        },
    ];
    (terminal_colours, theme_colours)
}

/// A colour (`#rrggbb`, or `#rrggbbaa` when translucent), or none.
///
/// The swatch and the button show the value; the button opens the palette. A
/// hex typed in the field applies as soon as it reads as a colour.
pub struct ColourField {
    popover: Entity<Popover>,
    hex_field: Entity<TextField>,
    value: Option<String>,
    nullable: bool,
    theme: Theme,
    swatches: Rc<Vec<(Swatch, FocusHandle)>>,
    none_focus: FocusHandle,
    _hex_changes: Subscription,
}

impl ColourField {
    /// A field named `name`. `nullable` adds the "No colour" choice.
    // The popover's body is built inside the constructor, where it can share state.
    #[allow(clippy::too_many_lines)]
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        terminal: &TerminalTheme,
        nullable: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let id: SharedString = id.into();
        let name: SharedString = name.into();
        let (terminal_colours, theme_colours) = palette(terminal, theme);
        let swatches = Rc::new(
            terminal_colours
                .into_iter()
                .chain(theme_colours)
                .map(|swatch| (swatch, cx.focus_handle().tab_stop(true)))
                .collect::<Vec<_>>(),
        );
        let hex_field = cx.new(|field_cx| {
            TextField::new(
                SharedString::from(format!("{id}-hex")),
                format!("{name} hex"),
                "#rrggbb",
                theme,
                field_cx,
            )
        });
        let hex_changes = cx.subscribe(&hex_field, |this, field, event: &TextFieldEvent, cx| {
            if *event != TextFieldEvent::Changed {
                return;
            }
            let typed = field.read(cx).text().trim().to_owned();
            if typed.is_empty() && this.nullable {
                field.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
                this.apply(None, true, cx);
            } else if let Some(colour) = parse_hex(&typed) {
                field.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
                this.apply(Some(colour), true, cx);
            } else {
                field.update(cx, |field, field_cx| field.set_invalid(true, field_cx));
            }
        });
        let this = cx.weak_entity();
        let initial = hex_field.read(cx).focus_handle(cx);
        let body_swatches = Rc::clone(&swatches);
        let none_focus = cx.focus_handle().tab_stop(true);
        let body_none = none_focus.clone();
        let body_field = hex_field.clone();
        let body_id = id.clone();
        let popover = cx.new(|popover_cx| {
            Popover::new(
                SharedString::from(format!("{id}-popover")),
                name.clone(),
                format!("{name} colours"),
                size(px(280.), px(if nullable { 360. } else { 320. })),
                theme,
                popover_cx,
            )
            .with_kind(PopoverKind::Form)
            .with_dropdown()
            .with_anchor_variant(ButtonVariant::Field)
            .with_initial_focus(initial)
            .with_body(move |_window, cx| {
                let Some(field) = this.upgrade() else {
                    return Form::new();
                };
                let selected = field.read(cx).value.clone();
                let (terminal_row, theme_row) = body_swatches.split_at(16);
                let pick = |value: Option<String>| {
                    let this = this.clone();
                    move |window: &mut Window, cx: &mut gpui::App| {
                        let _ = this.update(cx, |field, field_cx| {
                            field.apply(value.clone(), true, field_cx);
                            field.popover.update(field_cx, |popover, popover_cx| {
                                popover.close(window, popover_cx);
                            });
                        });
                    }
                };
                let grid = |swatches: &[(Swatch, FocusHandle)], prefix: &str| {
                    let cells = swatches
                        .iter()
                        .enumerate()
                        .map(|(index, (swatch, focus))| {
                            swatch_button(
                                SharedString::from(format!("{body_id}-{prefix}-{index}")),
                                swatch,
                                focus,
                                selected.as_deref() == Some(swatch.hex.as_str()),
                                theme,
                                pick(Some(swatch.hex.clone())),
                            )
                        })
                        .collect::<Vec<_>>();
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(f32::from(theme.spacing.space_1)))
                        .children(cells)
                };
                let mut form = Form::new()
                    .section(
                        Some("Terminal colours"),
                        Form::new().custom(grid(terminal_row, "terminal")),
                    )
                    .section(
                        Some("Theme colours"),
                        Form::new().custom(grid(theme_row, "theme")),
                    )
                    .field(Field::new("Hex", body_field.clone()));
                if nullable {
                    let pick_none = pick(None);
                    form = form.custom(
                        Button::new(
                            SharedString::from(format!("{body_id}-none")),
                            "No colour",
                            theme,
                        )
                        .focus(&body_none)
                        .on_click(move |_event, window, cx| pick_none(window, cx)),
                    );
                }
                form
            })
        });
        let mut field = Self {
            popover,
            hex_field,
            value: None,
            nullable,
            theme,
            swatches,
            none_focus,
            _hex_changes: hex_changes,
        };
        field.refresh(cx);
        field
    }

    /// The colour as `#rrggbb` or `#rrggbbaa`, or none.
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }

    /// Show `value` without emitting an event, as when it was set elsewhere.
    /// A value that is not a colour is shown as none.
    pub fn set_value(&mut self, value: Option<&str>, cx: &mut Context<Self>) {
        let colour = value.and_then(parse_hex);
        self.apply(colour, false, cx);
    }

    /// Choose `value` as the user would, and emit [`ColourEvent::Changed`].
    pub fn choose(&mut self, value: Option<&str>, cx: &mut Context<Self>) {
        let colour = value.and_then(parse_hex);
        self.apply(colour, true, cx);
    }

    /// The palette's swatches, for tests.
    #[must_use]
    pub fn swatches(&self) -> Vec<Swatch> {
        self.swatches
            .iter()
            .map(|(swatch, _)| swatch.clone())
            .collect()
    }

    /// The hex field in the popover.
    #[must_use]
    pub fn hex_field(&self) -> Entity<TextField> {
        self.hex_field.clone()
    }

    /// The popover entity, for focus and open-state checks.
    #[must_use]
    pub fn popover(&self) -> Entity<Popover> {
        self.popover.clone()
    }

    /// The anchor's focus handle, for the owner's tab order.
    #[must_use]
    pub fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.popover.read(cx).anchor_focus_handle()
    }

    /// The handle of the "No colour" choice, for tests.
    #[must_use]
    pub fn none_focus(&self) -> FocusHandle {
        self.none_focus.clone()
    }

    fn apply(&mut self, value: Option<String>, emit: bool, cx: &mut Context<Self>) {
        let changed = self.value != value;
        self.value = value;
        self.refresh(cx);
        if emit && changed {
            cx.emit(ColourEvent::Changed);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let text = self.value.clone().unwrap_or_else(|| "No colour".to_owned());
        self.popover.update(cx, |popover, popover_cx| {
            popover.set_anchor_text(text, popover_cx);
        });
        let shown = self.value.clone().unwrap_or_default();
        let hex_field = self.hex_field.clone();
        let focused = hex_field.read(cx).text() == shown;
        if !focused {
            hex_field.update(cx, |field, field_cx| {
                field.set_text(&shown, field_cx);
                field.set_invalid(false, field_cx);
            });
        }
        cx.notify();
    }
}

/// A colour typed as `#rgb`, `#rrggbb` or `#rrggbbaa`, written as `#rrggbb[aa]`
/// in lower case.
fn parse_hex(text: &str) -> Option<String> {
    let digits = text.trim().strip_prefix('#')?;
    if !digits.chars().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    match digits.len() {
        3 => {
            let doubled = digits
                .chars()
                .flat_map(|digit| [digit, digit])
                .collect::<String>();
            Some(format!("#{}", doubled.to_ascii_lowercase()))
        }
        6 | 8 => Some(format!("#{}", digits.to_ascii_lowercase())),
        _ => None,
    }
}

/// The colour of `hex` as a drawable colour, translucent when it has alpha.
fn drawable(hex: &str) -> gpui::Hsla {
    let digits = hex.trim_start_matches('#');
    let value = u32::from_str_radix(digits, 16).unwrap_or(0);
    let (rgb, alpha) = if digits.len() == 8 {
        (value >> 8, value & 0xff)
    } else {
        (value, 0xff)
    };
    gpui::rgba((rgb << 8) | alpha).into()
}

fn swatch_button(
    id: SharedString,
    swatch: &Swatch,
    focus: &FocusHandle,
    selected: bool,
    theme: Theme,
    on_pick: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let side = f32::from(theme.size.control - theme.spacing.space_1);
    let label = SharedString::from(format!("{}, {}", swatch.name, swatch.hex));
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(gpui::accesskit::Toggled::from(selected))
        .track_focus(focus)
        .size(px(side))
        .flex_none()
        .rounded(px(f32::from(theme.radius.control)))
        .border_1()
        .border_color(gpui_color(if selected {
            theme.colors.brand
        } else {
            theme.colors.border.control
        }))
        .when(selected, gpui::Styled::border_2)
        .bg(drawable(&swatch.hex))
        .focus_visible(move |style| style.shadow(vec![gpui_focus_ring(theme)]))
        .cursor_pointer()
        .tooltip(move |_window, cx| super::Tooltip::view(label.clone(), theme, cx))
        .on_click(move |_event, window, cx| {
            on_pick(window, cx);
            window.refresh();
        })
}

impl EventEmitter<ColourEvent> for ColourField {}

impl From<Entity<ColourField>> for Control {
    fn from(field: Entity<ColourField>) -> Self {
        Self::Colour(field)
    }
}

impl Render for ColourField {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let side = f32::from(theme.size.control);
        div()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(px(f32::from(theme.spacing.space_2)))
            .child(
                div()
                    .flex_none()
                    .size(px(side))
                    .rounded(px(f32::from(theme.radius.control)))
                    .border_1()
                    .border_color(gpui_color(theme.colors.border.control))
                    .when_some(self.value.as_deref(), |swatch, value| {
                        swatch.bg(drawable(value))
                    }),
            )
            .child(div().flex_1().min_w_0().child(self.popover.clone()))
    }
}
