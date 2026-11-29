//! Terminal colour palettes, including the twelve themes from the old client.

use alacritty_terminal::vte::ansi::Rgb;

/// Convert a `0xRRGGBB` value to an RGB colour.
#[must_use]
pub const fn rgb(hex: u32) -> Rgb {
    Rgb {
        r: ((hex >> 16) & 0xff) as u8,
        g: ((hex >> 8) & 0xff) as u8,
        b: (hex & 0xff) as u8,
    }
}

/// A complete terminal colour theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalTheme {
    /// Stable identifier persisted with a session.
    pub id: String,
    /// Human-readable theme name.
    pub name: String,
    /// Default cell foreground.
    pub foreground: Rgb,
    /// Default cell background.
    pub background: Rgb,
    /// Cursor colour.
    pub cursor: Rgb,
    /// Text colour beneath a block cursor.
    pub cursor_accent: Rgb,
    /// Selection background.
    pub selection: Rgb,
    /// Normal colours 0–7 followed by bright colours 8–15.
    pub palette: [Rgb; 16],
}

impl TerminalTheme {
    /// Construct a custom theme from a base theme, replacing its identity.
    #[must_use]
    pub fn custom(id: impl Into<String>, name: impl Into<String>, base: &Self) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            ..base.clone()
        }
    }

    /// Return all built-in themes in their original display order.
    #[must_use]
    pub fn builtins() -> Vec<Self> {
        BUILTINS.iter().copied().map(Self::from_data).collect()
    }

    /// Look up a built-in theme by its stable identifier.
    #[must_use]
    pub fn builtin(id: &str) -> Option<Self> {
        BUILTINS
            .iter()
            .find(|theme| theme.id == id)
            .copied()
            .map(Self::from_data)
    }

    fn from_data(data: ThemeData) -> Self {
        Self {
            id: data.id.to_owned(),
            name: data.name.to_owned(),
            foreground: rgb(data.foreground),
            background: rgb(data.background),
            cursor: rgb(data.cursor),
            cursor_accent: rgb(data.cursor_accent),
            selection: rgb(data.selection),
            palette: data.palette.map(rgb),
        }
    }
}

impl Default for TerminalTheme {
    fn default() -> Self {
        Self::builtin("default").expect("the default theme is built in")
    }
}

#[derive(Clone, Copy)]
struct ThemeData {
    id: &'static str,
    name: &'static str,
    foreground: u32,
    background: u32,
    cursor: u32,
    cursor_accent: u32,
    selection: u32,
    palette: [u32; 16],
}

// Contiguous six-digit RGB values intentionally mirror the old terminalThemes.ts data.
#[allow(clippy::unreadable_literal)]
const BUILTINS: [ThemeData; 12] = [
    ThemeData {
        id: "netstacks-light",
        name: "NetStacks Light",
        background: 0xd5dce4,
        foreground: 0x22272e,
        cursor: 0x22272e,
        cursor_accent: 0xd5dce4,
        selection: 0xa7c6e4,
        palette: [
            0x22272e, 0xc22f2a, 0x0c7a5e, 0x8a6116, 0x0067b0, 0x8b3fa8, 0x0b7285, 0xbec8d3,
            0x525d6a, 0xe0403a, 0x0e9171, 0xa87718, 0x007ed1, 0xa64dc4, 0x0e8aa0, 0xf4f6f8,
        ],
    },
    ThemeData {
        id: "default",
        name: "Default Dark",
        background: 0x1e1e1e,
        foreground: 0xcccccc,
        cursor: 0xffffff,
        cursor_accent: 0x000000,
        selection: 0x264f78,
        palette: [
            0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
            0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
        ],
    },
    ThemeData {
        id: "monokai",
        name: "Monokai",
        background: 0x272822,
        foreground: 0xf8f8f2,
        cursor: 0xf8f8f0,
        cursor_accent: 0x272822,
        selection: 0x49483e,
        palette: [
            0x272822, 0xf92672, 0xa6e22e, 0xf4bf75, 0x66d9ef, 0xae81ff, 0xa1efe4, 0xf8f8f2,
            0x75715e, 0xf92672, 0xa6e22e, 0xf4bf75, 0x66d9ef, 0xae81ff, 0xa1efe4, 0xf9f8f5,
        ],
    },
    ThemeData {
        id: "dracula",
        name: "Dracula",
        background: 0x282a36,
        foreground: 0xf8f8f2,
        cursor: 0xf8f8f2,
        cursor_accent: 0x282a36,
        selection: 0x44475a,
        palette: [
            0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
            0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
        ],
    },
    ThemeData {
        id: "solarized-dark",
        name: "Solarized Dark",
        background: 0x002b36,
        foreground: 0x839496,
        cursor: 0x839496,
        cursor_accent: 0x002b36,
        selection: 0x073642,
        palette: [
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
            0x002b36, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
        ],
    },
    ThemeData {
        id: "solarized-light",
        name: "Solarized Light",
        background: 0xfdf6e3,
        foreground: 0x657b83,
        cursor: 0x657b83,
        cursor_accent: 0xfdf6e3,
        selection: 0xeee8d5,
        palette: [
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
            0x002b36, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
        ],
    },
    ThemeData {
        id: "nord",
        name: "Nord",
        background: 0x2e3440,
        foreground: 0xd8dee9,
        cursor: 0xd8dee9,
        cursor_accent: 0x2e3440,
        selection: 0x434c5e,
        palette: [
            0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
            0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
        ],
    },
    ThemeData {
        id: "gruvbox-dark",
        name: "Gruvbox Dark",
        background: 0x282828,
        foreground: 0xebdbb2,
        cursor: 0xebdbb2,
        cursor_accent: 0x282828,
        selection: 0x504945,
        palette: [
            0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
            0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
        ],
    },
    ThemeData {
        id: "cisco",
        name: "Cisco Blue",
        background: 0x00274c,
        foreground: 0xffffff,
        cursor: 0x00bceb,
        cursor_accent: 0x00274c,
        selection: 0x005073,
        palette: [
            0x000000, 0xff5252, 0x00d26a, 0xffc107, 0x00bceb, 0xe040fb, 0x00bcd4, 0xffffff,
            0x546e7a, 0xff8a80, 0x69f0ae, 0xffd740, 0x40c4ff, 0xea80fc, 0x84ffff, 0xffffff,
        ],
    },
    ThemeData {
        id: "matrix",
        name: "Matrix Green",
        background: 0x000000,
        foreground: 0x00ff00,
        cursor: 0x00ff00,
        cursor_accent: 0x000000,
        selection: 0x004400,
        palette: [
            0x000000, 0xcc0000, 0x00cc00, 0xcccc00, 0x0066cc, 0xcc00cc, 0x00cccc, 0x00ff00,
            0x006600, 0xff0000, 0x00ff00, 0xffff00, 0x0099ff, 0xff00ff, 0x00ffff, 0xffffff,
        ],
    },
    ThemeData {
        id: "retro-amber",
        name: "Retro Amber",
        background: 0x1a1a1a,
        foreground: 0xffb000,
        cursor: 0xffb000,
        cursor_accent: 0x1a1a1a,
        selection: 0x4d3300,
        palette: [
            0x1a1a1a, 0xff6600, 0xffb000, 0xffd000, 0xcc8800, 0xff9900, 0xffcc00, 0xffb000,
            0x805500, 0xff8833, 0xffcc33, 0xffdd55, 0xddaa33, 0xffbb33, 0xffdd33, 0xffeedd,
        ],
    },
    ThemeData {
        id: "sunnight",
        name: "SunNight",
        background: 0x000000,
        foreground: 0xffd700,
        cursor: 0xffd700,
        cursor_accent: 0x000000,
        selection: 0x4d4d00,
        palette: [
            0x000000, 0xff6b6b, 0x98d85b, 0xffd700, 0x6bb3ff, 0xd98bff, 0x5bc0de, 0xffd700,
            0x666600, 0xff8a8a, 0xb5e878, 0xffe433, 0x8ac4ff, 0xe5a8ff, 0x7ad4f0, 0xffeb99,
        ],
    },
];

#[cfg(test)]
// Hex colours are clearer in the same notation as the original theme data.
#[allow(clippy::unreadable_literal)]
mod tests {
    use super::*;

    #[test]
    fn all_original_theme_ids_and_colors_are_present() {
        let themes = TerminalTheme::builtins();
        let ids: Vec<_> = themes.iter().map(|theme| theme.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "netstacks-light",
                "default",
                "monokai",
                "dracula",
                "solarized-dark",
                "solarized-light",
                "nord",
                "gruvbox-dark",
                "cisco",
                "matrix",
                "retro-amber",
                "sunnight",
            ]
        );
        assert_eq!(themes[0].background, rgb(0xd5dce4));
        assert_eq!(themes[3].palette[1], rgb(0xff5555));
        assert_eq!(themes[11].palette[15], rgb(0xffeb99));
    }

    #[test]
    fn default_builtin_theme_exists() {
        assert!(TerminalTheme::builtin("default").is_some());
    }

    #[test]
    fn custom_theme_preserves_base_colors() {
        let base = TerminalTheme::default();
        let custom = TerminalTheme::custom("mine", "My theme", &base);
        assert_eq!(custom.id, "mine");
        assert_eq!(custom.name, "My theme");
        assert_eq!(custom.palette, base.palette);
        assert_eq!(custom.background, base.background);
    }
}
