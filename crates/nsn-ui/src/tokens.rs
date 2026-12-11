//! Toolkit-neutral design tokens and per-skin value overrides.

use std::fmt;
use std::time::Duration;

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

/// Animation durations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MotionTokens {
    /// Fast transitions.
    pub fast: Duration,
    /// Normal transitions.
    pub normal: Duration,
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
                // The warm paper family: cream surfaces, terracotta selections
                // and clay-red signals, per the reference card in IMG_0083.
                bg: BackgroundTokens {
                    app: Color::rgb(0xf3, 0xed, 0xe3),
                    content: Color::rgb(0xfb, 0xf7, 0xf0),
                    panel: Color::rgb(0xff, 0xfc, 0xf6),
                    panel_tint: Color::rgb(0xf4, 0xec, 0xdf),
                    chrome: Color::rgb(0x2a, 0x23, 0x18),
                    selected: Color::rgb(0xb4, 0x59, 0x3a),
                    selected_subtle: Color::rgb(0xf6, 0xe6, 0xd9),
                    hover: Color::rgb(0xf0, 0xe7, 0xd8),
                    active: Color::rgb(0xe7, 0xdb, 0xc6),
                },
                fg: ForegroundTokens {
                    text: Color::rgb(0x33, 0x29, 0x1e),
                    muted: Color::rgb(0x66, 0x5a, 0x4b),
                    on_selected: Color::rgb(0xff, 0xfb, 0xf6),
                    on_chrome: Color::rgb(0xf2, 0xe8, 0xda),
                },
                border: BorderTokens {
                    normal: Color::rgb(0xdd, 0xd2, 0xc0),
                    control: Color::rgb(0x8a, 0x7a, 0x64),
                },
                brand: Color::rgb(0xa3, 0x4e, 0x2e),
                link: Color::rgb(0xa3, 0x4e, 0x2e),
                warning: Color::rgb(0x8a, 0x5c, 0x18),
                danger: Color::rgb(0xb3, 0x40, 0x2f),
                success: Color::rgb(0x45, 0x70, 0x3c),
                overlay: OverlayTokens {
                    scrim: Color::rgba(0x28, 0x1e, 0x14, 120),
                },
            },
            Color::rgb(0xc2, 0x6a, 0x48),
        )
    }

    /// Creates the dark theme with the macOS base values.
    #[must_use]
    pub const fn dark() -> Self {
        Self::macos_base(
            ColorTokens {
                // The warm taupe family of the reference card: brown-charcoal
                // surfaces, cream type and salmon accents on burnt sienna.
                bg: BackgroundTokens {
                    app: Color::rgb(0x24, 0x1f, 0x19),
                    content: Color::rgb(0x2b, 0x25, 0x1e),
                    panel: Color::rgb(0x3b, 0x33, 0x2a),
                    panel_tint: Color::rgb(0x46, 0x3d, 0x32),
                    chrome: Color::rgb(0x1e, 0x19, 0x13),
                    selected: Color::rgb(0xa8, 0x5a, 0x35),
                    selected_subtle: Color::rgb(0x24, 0x1a, 0x12),
                    hover: Color::rgb(0x44, 0x3a, 0x2f),
                    active: Color::rgb(0x51, 0x45, 0x39),
                },
                fg: ForegroundTokens {
                    text: Color::rgb(0xef, 0xe4, 0xd3),
                    muted: Color::rgb(0xc2, 0xb7, 0xa5),
                    on_selected: Color::rgb(0xff, 0xfa, 0xf4),
                    on_chrome: Color::rgb(0xe4, 0xd8, 0xc6),
                },
                border: BorderTokens {
                    normal: Color::rgb(0x55, 0x48, 0x3a),
                    control: Color::rgb(0xa0, 0x8e, 0x76),
                },
                brand: Color::rgb(0xe8, 0x96, 0x7e),
                link: Color::rgb(0xf0, 0xa9, 0x8f),
                warning: Color::rgb(0xe0, 0xa4, 0x58),
                danger: Color::rgb(0xeb, 0x9c, 0x90),
                success: Color::rgb(0x8f, 0xbf, 0x7f),
                overlay: OverlayTokens {
                    scrim: Color::rgba(0x14, 0x0f, 0x0a, 160),
                },
            },
            Color::rgb(0xf0, 0xa9, 0x8f),
        )
    }

    const fn macos_base(colors: ColorTokens, focus_color: Color) -> Self {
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
                dialog: 14,
                capsule: 999,
                menu: 10,
            },
            elevation: ElevationTokens {
                popover: shadow(8, 24, 46),
                modal: shadow(16, 48, 61),
            },
            motion: MotionTokens {
                fast: Duration::from_millis(120),
                normal: Duration::from_millis(200),
            },
            focus: FocusTokens {
                color: focus_color,
                width: 2,
                offset: 2,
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

    /// Returns this theme with all animation durations set to zero.
    #[must_use]
    pub fn with_reduced_motion(mut self) -> Self {
        self.motion.fast = Duration::ZERO;
        self.motion.normal = Duration::ZERO;
        self
    }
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
}

/// Applies one skin's exact value overrides to a light or dark base theme.
#[must_use]
// One table of overrides per skin reads best as one function.
#[allow(clippy::too_many_lines)]
pub fn tokens(skin: Skin, theme: Theme) -> Theme {
    let reduced_motion = theme.motion.fast.is_zero() && theme.motion.normal.is_zero();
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
                capsule: 999,
                menu: 4,
            },
            elevation: ElevationTokens {
                popover: shadow(8, 16, 36),
                modal: shadow(16, 32, 51),
            },
            motion: MotionTokens {
                fast: Duration::from_millis(100),
                normal: Duration::from_millis(170),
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
                capsule: 999,
                menu: 12,
            },
            elevation: ElevationTokens {
                popover: shadow(4, 12, 31),
                modal: shadow(8, 24, 41),
            },
            motion: MotionTokens {
                fast: Duration::from_millis(150),
                normal: Duration::from_millis(250),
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
