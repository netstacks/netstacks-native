//! Toolkit-neutral design tokens and per-skin value overrides.

use std::fmt;
use std::time::Duration;

use crate::cosmic_theme::CosmicTheme;

/// An 8-bit-per-channel sRGB colour with an independent alpha channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Color {
    /// Red channel.
    pub red: u8,
    /// Green channel.
    pub green: u8,
    /// Blue channel.
    pub blue: u8,
    /// Alpha channel, where 255 is opaque.
    pub alpha: u8,
}

impl Color {
    /// Creates an opaque sRGB colour.
    #[must_use]
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self::rgba(red, green, blue, u8::MAX)
    }

    /// This colour with its alpha channel replaced by `alpha`.
    #[must_use]
    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self::rgba(self.red, self.green, self.blue, alpha)
    }

    /// This colour fully opaque.
    #[must_use]
    pub const fn opaque(self) -> Self {
        self.with_alpha(u8::MAX)
    }

    /// This colour blended with `other`, `percent` of the way to it (0 to 100);
    /// the result is opaque.
    #[must_use]
    pub fn mix(self, other: Self, percent: u8) -> Self {
        let percent = u16::from(percent.min(100));
        let blend = |from: u8, to: u8| {
            let mixed = (u16::from(from) * (100 - percent) + u16::from(to) * percent) / 100;
            u8::try_from(mixed).unwrap_or(u8::MAX)
        };
        Self::rgb(
            blend(self.red, other.red),
            blend(self.green, other.green),
            blend(self.blue, other.blue),
        )
    }

    /// Black or white, whichever reads better on this colour.
    #[must_use]
    pub fn readable_on(self) -> Self {
        let luma =
            299 * u32::from(self.red) + 587 * u32::from(self.green) + 114 * u32::from(self.blue);
        if luma > 150_000 {
            Self::rgb(0x05, 0x05, 0x05)
        } else {
            Self::rgb(0xff, 0xff, 0xff)
        }
    }

    /// Creates an sRGB colour with alpha.
    #[must_use]
    pub const fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }
}

impl fmt::Display for Color {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "#{:02x}{:02x}{:02x}",
            self.red, self.green, self.blue
        )?;
        if self.alpha != u8::MAX {
            write!(formatter, "{:02x}", self.alpha)?;
        }
        Ok(())
    }
}

/// Background surfaces used by the shared widget set.
///
/// Terminal backgrounds are deliberately absent: they belong to the separate
/// terminal colour themes, not to the UI theme.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackgroundTokens {
    /// Window background behind panels, and every gutter between them.
    pub app: Color,
    /// The content area: the header row, the terminal and its padding. It is
    /// also the background of the default terminal theme, so they read as one.
    pub content: Color,
    /// Sidebar, sheet, popover, and modal background.
    pub panel: Color,
    /// Flat material background where vibrancy is unavailable.
    pub panel_tint: Color,
    /// Windows title-bar and dark GNOME header-bar background.
    pub chrome: Color,
    /// Selected rows, capsule segments, and the Windows selection pill.
    pub selected: Color,
    /// Inactive-selection background: a selected sidebar row on Windows and GNOME.
    pub selected_subtle: Color,
    /// A control or row under the pointer.
    pub hover: Color,
    /// A pressed control, a toggled button and the active segment of a capsule.
    pub active: Color,
}

/// Foreground colours used by the shared widget set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForegroundTokens {
    /// Body text.
    pub text: Color,
    /// Secondary text and captions.
    pub muted: Color,
    /// Text on `bg.selected`.
    pub on_selected: Color,
    /// Text on `bg.chrome`.
    pub on_chrome: Color,
}

/// Border colours used by the shared widget set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BorderTokens {
    /// Decorative panel and field border.
    pub normal: Color,
    /// Control border meeting the non-text contrast requirement.
    pub control: Color,
}

/// Overlay colours used by the shared widget set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OverlayTokens {
    /// Scrim behind modals.
    pub scrim: Color,
}

/// All colour tokens for one theme.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorTokens {
    /// Background surfaces.
    pub bg: BackgroundTokens,
    /// Foreground colours.
    pub fg: ForegroundTokens,
    /// Borders.
    pub border: BorderTokens,
    /// Primary actions and light-theme links.
    pub brand: Color,
    /// Link text.
    pub link: Color,
    /// Warning text and paths.
    pub warning: Color,
    /// Destructive actions and changed-host-key warnings.
    pub danger: Color,
    /// Connected and trusted states.
    pub success: Color,
    /// Modal overlays.
    pub overlay: OverlayTokens,
}

/// Ordered font-family lists and logical-point type sizes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TypographyTokens {
    /// UI font families, in preference order.
    pub font_ui: &'static [&'static str],
    /// Default monospace font families, in preference order; the user can override them.
    pub font_mono: &'static [&'static str],
    /// Body text size in logical points.
    pub body: u16,
    /// Caption text size in logical points.
    pub caption: u16,
    /// Title text size in logical points.
    pub title: u16,
    /// Title font weight on the CSS/OpenType 1–1000 scale.
    pub title_weight: u16,
    /// A header title: the session name over its subtitle (semibold).
    pub heading: u16,
}

/// The six shared spacing steps, in logical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpacingTokens {
    /// Spacing step 1.
    pub space_1: u16,
    /// Spacing step 2.
    pub space_2: u16,
    /// Spacing step 3.
    pub space_3: u16,
    /// Spacing step 4.
    pub space_4: u16,
    /// Spacing step 5.
    pub space_5: u16,
    /// Spacing step 6.
    pub space_6: u16,
}

/// Corner radii, in logical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadiusTokens {
    /// Controls and rounded list rows.
    pub control: u16,
    /// Text buttons: capsules on macOS, rounded rectangles elsewhere.
    pub button: u16,
    /// Floating panels: the macOS sidebar, the Windows content card, status cards.
    pub panel: u16,
    /// Popovers.
    pub popover: u16,
    /// Dialogs.
    pub dialog: u16,
    /// Compact floating cards: the hover lookup card.
    pub compact: u16,
    /// Capsules and the Windows pill marker.
    pub capsule: u16,
    /// Context and drawn menus: compact native menus on macOS, Windows 11
    /// menus, GNOME popover menus.
    pub menu: u16,
}

/// Fixed sizes of controls and chrome, in logical pixels (`docs/06` §3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SizeTokens {
    /// Height of a text field, a picker and a form row.
    pub control: u16,
    /// Height of a text button.
    pub button: u16,
    /// Height of a modal's action buttons.
    pub dialog_button: u16,
    /// Side of an icon-only button.
    pub icon_button: u16,
    /// Height of a capsule: the tab capsule, the header button groups.
    pub capsule: u16,
    /// Height of the chrome's top row: the macOS sidebar header, the Windows
    /// title bar, the GNOME header bar.
    pub header: u16,
    /// Width of the sidebar.
    pub sidebar: u16,
    /// Height of a sidebar row.
    pub sidebar_row: u16,
    /// Narrowest a tab shrinks to before tabs overflow into a menu.
    pub tab_min: u16,
    /// Widest a tab grows; a longer title ends in an ellipsis.
    pub tab_max: u16,
    /// Width of the label column of a form's label and field grid.
    pub label_column: u16,
    /// Height of a context or drawn menu row.
    pub menu_row: u16,
}

/// Window-level layout: insets, the minimum window and the breakpoints.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LayoutTokens {
    /// Space between the terminal grid and the left and right edges of its pane.
    pub terminal_pad_x: u16,
    /// Space between the terminal grid and the top and bottom edges of its pane.
    pub terminal_pad_y: u16,
    /// The window's minimum width.
    pub window_min_width: u16,
    /// The window's minimum height.
    pub window_min_height: u16,
    /// Below this window width the sidebar collapses by itself.
    pub sidebar_breakpoint: u16,
    /// Space a modal or popover keeps from the window's edges.
    pub overlay_margin: u16,
    /// Dialogs centre their title and give their buttons equal widths (GNOME).
    pub dialog_centered: bool,
    /// How a settings page lays out its rows (`docs/06` §4.4).
    pub settings_rows: RowLayout,
}

impl LayoutTokens {
    /// The chords that change the page of a paged dialog: GNOME's dialogs are
    /// the centred ones, and its tab views use Control+Page Up and Down.
    #[must_use]
    pub const fn page_keys(&self) -> PageKeys {
        if self.dialog_centered {
            PageKeys::ControlPageUpDown
        } else {
            PageKeys::ControlTab
        }
    }
}

/// The chords a platform's tab views use to change page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PageKeys {
    /// Control+Tab and Control+Shift+Tab (macOS and Windows).
    #[default]
    ControlTab,
    /// Control+Page Down and Control+Page Up (GNOME).
    ControlPageUpDown,
}

/// How a form lays out its rows of label and control.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RowLayout {
    /// A dialog's grid: a label column on the left, the control after it.
    #[default]
    Grid,
    /// macOS settings: labels right-aligned against the controls in one
    /// centred column, groups separated by spacing and dividers.
    Aligned,
    /// Windows 11 settings: every row a card, its title and description on
    /// the left and its control on the right.
    Cards,
    /// GNOME preferences: the rows of a group in one box, each a title and
    /// subtitle on the left and the control on the right.
    Boxed,
}

/// A single drop shadow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shadow {
    /// Horizontal offset in logical pixels.
    pub offset_x: i16,
    /// Vertical offset in logical pixels.
    pub offset_y: i16,
    /// Blur radius in logical pixels.
    pub blur: u16,
    /// Shadow colour, including opacity.
    pub color: Color,
}

/// Elevation shadows for transient surfaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ElevationTokens {
    /// Popover shadow.
    pub popover: Shadow,
    /// Modal shadow.
    pub modal: Shadow,
}

/// The floating-glass recipe of popovers, tooltips and dialogs (`docs/06` §9):
/// a cool-tinted, nearly opaque fill, a hairline border, a one-pixel top
/// sheen and a deep soft drop shadow. Nothing behind a floating surface is
/// blurred; the fill is only slightly translucent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GlassTokens {
    /// Fill of a floating surface, about 92% opaque.
    pub fill: Color,
    /// The 1px border: white in dark, black in light, at low alpha.
    pub border: Color,
    /// The 1px inset highlight along the top edge.
    pub sheen: Color,
    /// A dialog's footer bar: a darker tint laid over `fill`.
    pub footer: Color,
    /// Alpha of a tinted chip's fill, over the tone's own colour.
    pub chip_alpha: u8,
}

/// How much of the window material shows through chrome-level surfaces: the
/// alpha of the surface fills. 255 is opaque, which is every value where the
/// window has no material (GNOME) or the user turned translucency off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MaterialTokens {
    /// The window root and the gutters around floating panels.
    pub root: u8,
    /// The sidebar, title bar, tab bar and header bars.
    pub chrome: u8,
}

/// Animation durations, in milliseconds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MotionTokens {
    /// Fast transitions, in milliseconds.
    pub fast_ms: u16,
    /// Normal transitions, in milliseconds.
    pub normal_ms: u16,
}

// `u64::from` is not callable in a const fn; widening u16 to u64 is lossless.
#[allow(clippy::cast_lossless)]
impl MotionTokens {
    /// The duration of a fast transition.
    #[must_use]
    pub const fn fast(&self) -> Duration {
        Duration::from_millis(self.fast_ms as u64)
    }

    /// The duration of a normal transition.
    #[must_use]
    pub const fn normal(&self) -> Duration {
        Duration::from_millis(self.normal_ms as u64)
    }
}

/// Visible keyboard-focus treatment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusTokens {
    /// Focus-ring colour, selected for contrast on panels and chrome.
    pub color: Color,
    /// Ring width in logical pixels.
    pub width: u16,
    /// Outward offset in logical pixels.
    pub offset: u16,
    /// Width in logical pixels of the soft halo around the ring.
    pub halo: u16,
    /// Alpha of the halo, which is `color` and so is never relied on alone.
    pub halo_alpha: u8,
}

/// A complete set of values for the shared widget set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Theme {
    /// Colour tokens.
    pub colors: ColorTokens,
    /// Typography tokens.
    pub typography: TypographyTokens,
    /// Spacing tokens.
    pub spacing: SpacingTokens,
    /// Radius tokens.
    pub radius: RadiusTokens,
    /// Elevation tokens.
    pub elevation: ElevationTokens,
    /// Motion tokens.
    pub motion: MotionTokens,
    /// Focus-ring tokens.
    pub focus: FocusTokens,
    /// Floating-glass recipe.
    pub glass: GlassTokens,
    /// Window-material translucency of chrome surfaces.
    pub material: MaterialTokens,
    /// Control and chrome sizes.
    pub size: SizeTokens,
    /// Window insets, the minimum window and breakpoints.
    pub layout: LayoutTokens,
}

impl Theme {
    /// Creates the light theme with the macOS base values.
    #[must_use]
    pub const fn light() -> Self {
        Self::macos_base(
            ColorTokens {
                bg: BackgroundTokens {
                    app: Color::rgb(0xee, 0xf1, 0xf5),
                    content: Color::rgb(0xff, 0xff, 0xff),
                    panel: Color::rgb(0xff, 0xff, 0xff),
                    panel_tint: Color::rgb(0xf6, 0xf8, 0xfb),
                    chrome: Color::rgb(0x0f, 0x1b, 0x2d),
                    selected: Color::rgb(0x1f, 0x5f, 0xbf),
                    selected_subtle: Color::rgb(0xe4, 0xed, 0xfa),
                    hover: Color::rgb(0xee, 0xf2, 0xf6),
                    active: Color::rgb(0xe1, 0xe7, 0xee),
                },
                fg: ForegroundTokens {
                    text: Color::rgb(0x1b, 0x24, 0x30),
                    muted: Color::rgb(0x5b, 0x66, 0x75),
                    on_selected: Color::rgb(0xff, 0xff, 0xff),
                    on_chrome: Color::rgb(0xe6, 0xed, 0xf3),
                },
                border: BorderTokens {
                    normal: Color::rgb(0xdd, 0xe3, 0xea),
                    control: Color::rgb(0x7a, 0x88, 0x99),
                },
                brand: Color::rgb(0x1f, 0x5f, 0xbf),
                link: Color::rgb(0x1f, 0x5f, 0xbf),
                warning: Color::rgb(0xb5, 0x47, 0x08),
                danger: Color::rgb(0xc6, 0x28, 0x28),
                success: Color::rgb(0x2e, 0x79, 0x32),
                overlay: OverlayTokens {
                    scrim: Color::rgba(0x0f, 0x1b, 0x2d, 102),
                },
            },
            Color::rgb(0x47, 0x76, 0xad),
            GlassTokens {
                fill: Color::rgba(0xfa, 0xfc, 0xff, 235),
                border: Color::rgba(0x00, 0x00, 0x00, 26),
                sheen: Color::rgba(0xff, 0xff, 0xff, 153),
                footer: Color::rgba(0x0f, 0x1b, 0x2d, 20),
                chip_alpha: 24,
            },
            ElevationTokens {
                popover: shadow(8, 28, 56),
                modal: shadow(8, 32, 64),
            },
        )
    }

    /// Creates the dark theme with the macOS base values.
    #[must_use]
    pub const fn dark() -> Self {
        Self::macos_base(
            ColorTokens {
                bg: BackgroundTokens {
                    app: Color::rgb(0x0d, 0x11, 0x17),
                    content: Color::rgb(0x13, 0x14, 0x17),
                    panel: Color::rgb(0x16, 0x1b, 0x22),
                    panel_tint: Color::rgb(0x1b, 0x21, 0x29),
                    chrome: Color::rgb(0x0b, 0x13, 0x20),
                    selected: Color::rgb(0x5b, 0x4b, 0xd6),
                    selected_subtle: Color::rgb(0x14, 0x10, 0x27),
                    hover: Color::rgb(0x22, 0x26, 0x2d),
                    active: Color::rgb(0x2a, 0x2e, 0x35),
                },
                fg: ForegroundTokens {
                    text: Color::rgb(0xe6, 0xed, 0xf3),
                    muted: Color::rgb(0x9d, 0xa5, 0xae),
                    on_selected: Color::rgb(0xff, 0xff, 0xff),
                    on_chrome: Color::rgb(0xe6, 0xed, 0xf3),
                },
                border: BorderTokens {
                    normal: Color::rgb(0x30, 0x36, 0x3d),
                    control: Color::rgb(0x6e, 0x76, 0x81),
                },
                brand: Color::rgb(0x5b, 0x4b, 0xd6),
                link: Color::rgb(0xa9, 0x9c, 0xff),
                warning: Color::rgb(0xf0, 0x88, 0x3e),
                danger: Color::rgb(0xf8, 0x51, 0x49),
                success: Color::rgb(0x3f, 0xb9, 0x50),
                overlay: OverlayTokens {
                    scrim: Color::rgba(0x00, 0x00, 0x00, 153),
                },
            },
            Color::rgb(0xa9, 0x9c, 0xff),
            GlassTokens {
                fill: Color::rgba(0x18, 0x1c, 0x26, 235),
                border: Color::rgba(0xff, 0xff, 0xff, 36),
                sheen: Color::rgba(0xff, 0xff, 0xff, 26),
                footer: Color::rgba(0x00, 0x00, 0x00, 51),
                chip_alpha: 28,
            },
            ElevationTokens {
                popover: shadow(8, 28, 128),
                modal: shadow(8, 32, 102),
            },
        )
    }

    const fn macos_base(
        colors: ColorTokens,
        focus_color: Color,
        glass: GlassTokens,
        elevation: ElevationTokens,
    ) -> Self {
        Self {
            colors,
            typography: TypographyTokens {
                font_ui: &["SF Pro Text", "Helvetica Neue"],
                font_mono: &["SF Mono", "Menlo", "DejaVu Sans Mono"],
                body: 13,
                caption: 11,
                title: 15,
                title_weight: 600,
                heading: 14,
            },
            spacing: SpacingTokens {
                space_1: 4,
                space_2: 8,
                space_3: 12,
                space_4: 16,
                space_5: 24,
                space_6: 32,
            },
            radius: RadiusTokens {
                control: 8,
                button: 999,
                panel: 20,
                popover: 24,
                dialog: 10,
                compact: 10,
                capsule: 999,
                menu: 10,
            },
            elevation,
            motion: MotionTokens {
                fast_ms: 120,
                normal_ms: 200,
            },
            focus: FocusTokens {
                color: focus_color,
                width: 2,
                offset: 2,
                halo: 3,
                halo_alpha: 115,
            },
            glass,
            material: MaterialTokens {
                root: 204,
                chrome: 153,
            },
            size: SizeTokens {
                control: 28,
                button: 30,
                dialog_button: 30,
                icon_button: 36,
                capsule: 36,
                header: 52,
                sidebar: 256,
                sidebar_row: 30,
                tab_min: 96,
                tab_max: 200,
                label_column: 132,
                menu_row: 22,
            },
            layout: LayoutTokens {
                terminal_pad_x: 24,
                terminal_pad_y: 20,
                window_min_width: 640,
                window_min_height: 420,
                sidebar_breakpoint: 900,
                overlay_margin: 16,
                dialog_centered: false,
                settings_rows: RowLayout::Aligned,
            },
        }
    }

    /// Returns this theme with every chrome surface fully opaque, as when the
    /// window has no material or the user turned translucent panels off.
    #[must_use]
    pub fn without_material(mut self) -> Self {
        self.material = MaterialTokens {
            root: u8::MAX,
            chrome: u8::MAX,
        };
        self
    }

    /// Returns this theme for a window the compositor frosts (GNOME on COSMIC,
    /// `docs/06` §9): the window root and gutters at the desktop's own window
    /// alpha `root`, and the chrome at three quarters of it, the ratio of the
    /// macOS skin's 204 and 153.
    #[must_use]
    pub fn frosted(mut self, root: u8) -> Self {
        let chrome = u16::from(root) * 3 / 4;
        self.material = MaterialTokens {
            root,
            chrome: u8::try_from(chrome).unwrap_or(u8::MAX),
        };
        self
    }

    /// Returns this theme following COSMIC's own (`docs/06` §2): the GNOME skin
    /// on a COSMIC desktop. A field the COSMIC theme lacks keeps this theme's
    /// value, and the terminal colours are not part of a UI theme.
    #[must_use]
    pub fn with_cosmic(mut self, cosmic: &CosmicTheme) -> Self {
        let Self {
            colors,
            focus,
            glass,
            radius,
            ..
        } = &mut self;
        let (bg, fg) = (&mut colors.bg, &mut colors.fg);
        if let Some(window) = cosmic.background {
            bg.app = window.opaque();
        }
        if let Some(container) = cosmic.primary {
            let container = container.opaque();
            bg.panel = container;
            bg.panel_tint = container;
            bg.chrome = container;
        }
        if let Some(floating) = cosmic.secondary {
            glass.fill = floating.with_alpha(glass.fill.alpha);
        }
        if let Some(text) = cosmic.background_on.or(cosmic.primary_on) {
            fg.text = text.opaque();
            fg.on_chrome = text.opaque();
        }
        if let Some(text) = cosmic.primary_on {
            fg.on_chrome = text.opaque();
        }
        if cosmic.primary.is_some() || cosmic.background_on.is_some() {
            fg.muted = bg.panel.mix(fg.text, 65);
        }
        if cosmic.primary.is_some() {
            bg.hover = bg.panel.mix(fg.text, 8);
            bg.active = bg.panel.mix(fg.text, 14);
        }
        if let Some(accent) = cosmic.accent {
            let accent = accent.opaque();
            bg.selected = accent;
            bg.selected_subtle = bg.panel.mix(accent, 25);
            fg.on_selected = cosmic.on_accent.unwrap_or_else(|| accent.readable_on());
            colors.brand = accent;
            colors.link = accent;
            focus.color = accent;
        }
        if let Some(divider) = cosmic.divider {
            colors.border.normal = divider.opaque();
        }
        if let Some(border) = cosmic.border {
            colors.border.control = colors.border.normal.mix(border, 50);
        }
        colors.success = cosmic.success.map_or(colors.success, Color::opaque);
        colors.warning = cosmic.warning.map_or(colors.warning, Color::opaque);
        colors.danger = cosmic.destructive.map_or(colors.danger, Color::opaque);
        if let Some(small) = cosmic.radius_s {
            radius.control = small;
            radius.button = small;
            radius.compact = small;
        }
        if let Some(medium) = cosmic.radius_m {
            radius.panel = medium;
            radius.popover = medium;
            radius.dialog = medium;
            radius.menu = medium;
        }
        self
    }

    /// Whether chrome surfaces let the window material show through.
    #[must_use]
    pub const fn has_material(&self) -> bool {
        self.material.root < u8::MAX || self.material.chrome < u8::MAX
    }

    /// Returns this theme with the density of a compact card: caption-size
    /// body text, tighter spacing and shorter controls.
    #[must_use]
    pub fn dense(mut self) -> Self {
        let spacing = self.spacing;
        self.typography.body = self.typography.caption;
        self.spacing.space_2 = spacing.space_1 + spacing.space_1 / 2;
        self.spacing.space_3 = spacing.space_2;
        self.spacing.space_4 = spacing.space_3;
        self.size.control = self.size.control.saturating_sub(6);
        self
    }

    /// Returns this theme with all animation durations set to zero.
    #[must_use]
    pub fn with_reduced_motion(mut self) -> Self {
        self.motion.fast_ms = 0;
        self.motion.normal_ms = 0;
        self
    }

    /// Returns this theme with the type sizes scaled to `percent` of the
    /// skin's own (Settings > Appearance > Text size). Spacing and control
    /// sizes stay as they are. 100 changes nothing.
    #[must_use]
    pub fn with_text_scale(mut self, percent: u16) -> Self {
        let scale = |size: u16| ((u32::from(size) * u32::from(percent) + 50) / 100).max(8);
        let scaled = |size: u16| u16::try_from(scale(size)).unwrap_or(size);
        let typography = &mut self.typography;
        typography.body = scaled(typography.body);
        typography.caption = scaled(typography.caption);
        typography.title = scaled(typography.title);
        typography.heading = scaled(typography.heading);
        self
    }

    /// Returns this theme with `family` first among the UI font families, ahead
    /// of the skin's own, which stay as fallbacks. An empty `family` changes
    /// nothing.
    #[must_use]
    pub fn with_ui_font(mut self, family: &str) -> Self {
        if family.is_empty() {
            return self;
        }
        self.typography.font_ui = ui_font_list(family, self.typography.font_ui);
        self
    }
}

/// The UI font lists made for chosen families, each leaked once so the theme
/// can keep its `'static` lists. The user picks from the installed families,
/// so the set is as small as the number of families they try.
fn ui_font_list(family: &str, fallback: &'static [&'static str]) -> &'static [&'static str] {
    static LISTS: std::sync::Mutex<Vec<&'static [&'static str]>> =
        std::sync::Mutex::new(Vec::new());
    let mut lists = LISTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(list) = lists
        .iter()
        .find(|list| list.first() == Some(&family) && list[1..] == *fallback)
    {
        return list;
    }
    let first: &'static str = Box::leak(family.to_owned().into_boxed_str());
    let list: &'static [&'static str] = Box::leak(
        std::iter::once(first)
            .chain(fallback.iter().copied())
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    lists.push(list);
    list
}

const fn shadow(offset_y: i16, blur: u16, alpha: u8) -> Shadow {
    Shadow {
        offset_x: 0,
        offset_y,
        blur,
        color: Color::rgba(0, 0, 0, alpha),
    }
}

/// A supported native visual skin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Skin {
    /// macOS with SF type and a floating sidebar.
    MacOs,
    /// Windows 11 with Segoe UI type and title-bar tabs.
    Windows11,
    /// GNOME-style Linux with Cantarell type and a header bar.
    Gnome,
}

impl Skin {
    /// Select the native skin for the compilation target.
    #[must_use]
    pub const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows11
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Self::Gnome
        }
    }

    /// This skin's stored id: the value of the `appearance.skin` setting.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::MacOs => "macos",
            Self::Windows11 => "windows",
            Self::Gnome => "gnome",
        }
    }

    /// The skin whose stored id is `id`. `"auto"` and unknown names are
    /// `None`, and the computer's own skin is used then.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "macos" => Some(Self::MacOs),
            "windows" => Some(Self::Windows11),
            "gnome" => Some(Self::Gnome),
            _ => None,
        }
    }
}

/// Applies one skin's exact value overrides to a light or dark base theme.
#[must_use]
// One table of overrides per skin reads best as one function.
#[allow(clippy::too_many_lines)]
pub fn tokens(skin: Skin, theme: Theme) -> Theme {
    let reduced_motion = theme.motion.fast_ms == 0 && theme.motion.normal_ms == 0;
    let themed = match skin {
        Skin::MacOs => theme,
        Skin::Windows11 => Theme {
            typography: TypographyTokens {
                font_ui: &["Segoe UI Variable", "Segoe UI"],
                font_mono: &["Cascadia Mono", "Consolas", "DejaVu Sans Mono"],
                body: 14,
                caption: 12,
                title: 20,
                title_weight: 600,
                heading: 14,
            },
            spacing: SpacingTokens {
                space_1: 4,
                space_2: 8,
                space_3: 12,
                space_4: 16,
                space_5: 24,
                space_6: 32,
            },
            radius: RadiusTokens {
                control: 4,
                button: 4,
                panel: 8,
                popover: 8,
                dialog: 8,
                compact: 8,
                capsule: 999,
                menu: 4,
            },
            elevation: ElevationTokens {
                popover: Shadow {
                    blur: 20,
                    ..theme.elevation.popover
                },
                modal: Shadow {
                    blur: 28,
                    ..theme.elevation.modal
                },
            },
            motion: MotionTokens {
                fast_ms: 100,
                normal_ms: 170,
            },
            size: SizeTokens {
                control: 32,
                button: 30,
                dialog_button: 32,
                icon_button: 32,
                capsule: 32,
                header: 40,
                sidebar: 220,
                sidebar_row: 36,
                tab_min: 96,
                tab_max: 220,
                label_column: 140,
                menu_row: 32,
            },
            layout: LayoutTokens {
                terminal_pad_x: 16,
                terminal_pad_y: 12,
                settings_rows: RowLayout::Cards,
                ..theme.layout
            },
            ..theme
        },
        Skin::Gnome => Theme {
            typography: TypographyTokens {
                font_ui: &["Cantarell", "Noto Sans", "DejaVu Sans"],
                font_mono: &["monospace", "DejaVu Sans Mono"],
                body: 14,
                caption: 12,
                title: 15,
                title_weight: 700,
                heading: 15,
            },
            spacing: SpacingTokens {
                space_1: 6,
                space_2: 12,
                space_3: 18,
                space_4: 24,
                space_5: 36,
                space_6: 48,
            },
            radius: RadiusTokens {
                control: 8,
                button: 8,
                panel: 12,
                popover: 12,
                dialog: 16,
                compact: 12,
                capsule: 999,
                menu: 12,
            },
            elevation: ElevationTokens {
                popover: Shadow {
                    offset_y: 4,
                    blur: 16,
                    ..theme.elevation.popover
                },
                modal: Shadow {
                    offset_y: 8,
                    blur: 24,
                    ..theme.elevation.modal
                },
            },
            // Opaque unless the desktop frosts the window (`Theme::frosted`).
            material: MaterialTokens {
                root: u8::MAX,
                chrome: u8::MAX,
            },
            motion: MotionTokens {
                fast_ms: 150,
                normal_ms: 250,
            },
            size: SizeTokens {
                control: 34,
                button: 34,
                dialog_button: 44,
                icon_button: 34,
                capsule: 34,
                header: 48,
                sidebar: 280,
                sidebar_row: 38,
                tab_min: 96,
                tab_max: 240,
                label_column: 144,
                menu_row: 34,
            },
            layout: LayoutTokens {
                terminal_pad_x: 18,
                terminal_pad_y: 14,
                dialog_centered: true,
                settings_rows: RowLayout::Boxed,
                ..theme.layout
            },
            ..theme
        },
    };
    if reduced_motion {
        themed.with_reduced_motion()
    } else {
        themed
    }
}

#[cfg(test)]
mod tests {
    use super::Skin;

    #[test]
    fn every_skin_has_an_id_of_its_own_and_comes_back_from_it() {
        for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
            assert_eq!(Skin::from_id(skin.id()), Some(skin));
        }
    }

    #[test]
    fn auto_and_unknown_names_pick_no_skin() {
        for name in ["auto", "", "Auto", "linux", "banana"] {
            assert_eq!(Skin::from_id(name), None, "{name}");
        }
    }
}

#[cfg(test)]
mod cosmic_tests {
    use super::{Color, Skin, Theme, tokens};
    use crate::cosmic_theme::CosmicTheme;

    fn cosmic() -> CosmicTheme {
        CosmicTheme {
            accent: Some(Color::rgb(0xff, 0xad, 0x00)),
            on_accent: Some(Color::rgb(5, 5, 5)),
            background: Some(Color::rgb(0x1b, 0x1b, 0x1b)),
            background_on: Some(Color::rgb(0xf5, 0xf5, 0xf5)),
            primary: Some(Color::rgb(0x27, 0x27, 0x27)),
            primary_on: Some(Color::rgb(0xff, 0xff, 0xff)),
            secondary: Some(Color::rgb(0x34, 0x34, 0x34)),
            divider: Some(Color::rgb(0x47, 0x47, 0x47)),
            border: Some(Color::rgb(0xbe, 0xbe, 0xbe)),
            success: Some(Color::rgb(0x92, 0xcf, 0x9c)),
            warning: Some(Color::rgb(0xf7, 0xe0, 0x62)),
            destructive: Some(Color::rgb(0xfd, 0xa1, 0xa0)),
            radius_s: Some(8),
            radius_m: Some(16),
            ..CosmicTheme::default()
        }
    }

    fn gnome() -> Theme {
        tokens(Skin::Gnome, Theme::dark())
    }

    #[test]
    fn an_empty_cosmic_theme_changes_nothing() {
        assert_eq!(gnome().with_cosmic(&CosmicTheme::default()), gnome());
    }

    #[test]
    fn the_accent_lands_on_selection_brand_link_and_focus() {
        let theme = gnome().with_cosmic(&cosmic());
        let accent = Color::rgb(0xff, 0xad, 0x00);
        assert_eq!(theme.colors.bg.selected, accent);
        assert_eq!(theme.colors.brand, accent);
        assert_eq!(theme.colors.link, accent);
        assert_eq!(theme.focus.color, accent);
        assert_eq!(theme.colors.fg.on_selected, Color::rgb(5, 5, 5));
    }

    #[test]
    fn text_on_a_missing_accent_text_is_chosen_for_contrast() {
        let theme = gnome().with_cosmic(&CosmicTheme {
            on_accent: None,
            ..cosmic()
        });
        assert_eq!(theme.colors.fg.on_selected, Color::rgb(5, 5, 5));
        let blue = gnome().with_cosmic(&CosmicTheme {
            on_accent: None,
            accent: Some(Color::rgb(0, 0, 0x80)),
            ..cosmic()
        });
        assert_eq!(blue.colors.fg.on_selected, Color::rgb(255, 255, 255));
    }

    #[test]
    fn surfaces_text_borders_and_status_follow_cosmic() {
        let theme = gnome().with_cosmic(&cosmic());
        assert_eq!(theme.colors.bg.app, Color::rgb(0x1b, 0x1b, 0x1b));
        assert_eq!(theme.colors.bg.panel, Color::rgb(0x27, 0x27, 0x27));
        assert_eq!(theme.colors.bg.chrome, Color::rgb(0x27, 0x27, 0x27));
        assert_eq!(theme.colors.bg.content, gnome().colors.bg.content);
        assert_eq!(
            theme.glass.fill,
            Color::rgba(0x34, 0x34, 0x34, gnome().glass.fill.alpha)
        );
        assert_eq!(theme.colors.fg.text, Color::rgb(0xf5, 0xf5, 0xf5));
        assert_eq!(theme.colors.fg.on_chrome, Color::rgb(0xff, 0xff, 0xff));
        assert_eq!(theme.colors.border.normal, Color::rgb(0x47, 0x47, 0x47));
        assert_eq!(theme.colors.border.control, Color::rgb(0x82, 0x82, 0x82));
        assert_eq!(theme.colors.success, Color::rgb(0x92, 0xcf, 0x9c));
        assert_eq!(theme.colors.warning, Color::rgb(0xf7, 0xe0, 0x62));
        assert_eq!(theme.colors.danger, Color::rgb(0xfd, 0xa1, 0xa0));
        assert_ne!(theme.colors.fg.muted, theme.colors.fg.text);
    }

    #[test]
    fn small_radii_go_to_controls_and_medium_to_floating_panels() {
        let radius = gnome().with_cosmic(&cosmic()).radius;
        assert_eq!((radius.control, radius.button, radius.compact), (8, 8, 8));
        assert_eq!(
            (radius.panel, radius.popover, radius.dialog, radius.menu),
            (16, 16, 16, 16)
        );
        assert_eq!(radius.capsule, gnome().radius.capsule);
    }

    #[test]
    fn the_mix_runs_from_one_colour_to_the_other() {
        let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(255, 255, 255));
        assert_eq!(black.mix(white, 0), black);
        assert_eq!(black.mix(white, 100), white);
        assert_eq!(black.mix(white, 200), white);
        assert_eq!(black.mix(white, 50), Color::rgb(127, 127, 127));
    }
}
