//! Per-skin GPUI window construction.

use gpui::{
    TitlebarOptions, WindowBackgroundAppearance, WindowDecorations, WindowOptions, point, px, size,
};

use crate::tokens::{Skin, Theme, tokens};

/// The window background a skin asks for. With `translucent` the macOS skin
/// asks for the blurred window material, the Windows skin for Mica, and the
/// GNOME skin for the compositor's blur (only when the desktop frosts windows,
/// `desktop_glass`); the chrome surfaces let it show through (`docs/06` §9).
/// Without `translucent` every skin is opaque.
#[must_use]
pub const fn window_background(skin: Skin, translucent: bool) -> WindowBackgroundAppearance {
    match (skin, translucent) {
        (Skin::MacOs | Skin::Gnome, true) => WindowBackgroundAppearance::Blurred,
        (Skin::Windows11, true) => WindowBackgroundAppearance::MicaBackdrop,
        _ => WindowBackgroundAppearance::Opaque,
    }
}

/// Build the native window options for one skin without selecting by host OS.
///
/// The macOS and Windows transparent title bars keep GPUI's native caption
/// integration. GNOME requests client-side decorations and draws its own header.
/// The window background is the skin's material ([`window_background`] with
/// translucency on, the default of the Translucent Panels setting; GNOME opens
/// opaque until the workspace learns the desktop frosts it); the shell
/// paints the window and every gutter at the material alpha, so the material
/// shows through uniformly (`docs/06` §9). Every skin has the minimum size of
/// `docs/06` §3, below which no layout is designed.
#[must_use]
pub fn window_options(skin: Skin) -> WindowOptions {
    let theme = tokens(skin, Theme::dark());
    let title = Some("NetStacks".into());
    let window_min_size = Some(size(
        px(f32::from(theme.layout.window_min_width)),
        px(f32::from(theme.layout.window_min_height)),
    ));
    let spacing = theme.spacing;
    match skin {
        Skin::MacOs => WindowOptions {
            titlebar: Some(TitlebarOptions {
                title,
                appears_transparent: true,
                // In the floating sidebar's header (docs/06 §4.1); the shell
                // moves them while the sidebar is hidden.
                traffic_light_position: Some(point(
                    px(f32::from(spacing.space_2 * 3 + 2)),
                    px(f32::from(spacing.space_2 + theme.size.header / 2 - 7)),
                )),
            }),
            window_background: window_background(skin, true),
            app_id: Some("netstacks-native".to_owned()),
            window_min_size,
            ..WindowOptions::default()
        },
        Skin::Windows11 => WindowOptions {
            titlebar: Some(TitlebarOptions {
                title,
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: window_background(skin, true),
            app_id: Some("netstacks-native".to_owned()),
            window_min_size,
            ..WindowOptions::default()
        },
        Skin::Gnome => WindowOptions {
            titlebar: Some(TitlebarOptions {
                title,
                appears_transparent: false,
                traffic_light_position: None,
            }),
            window_background: window_background(skin, false),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("netstacks-native".to_owned()),
            window_min_size,
            ..WindowOptions::default()
        },
    }
}
