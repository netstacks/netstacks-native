//! Per-skin GPUI window construction.

use gpui::{
    TitlebarOptions, WindowBackgroundAppearance, WindowDecorations, WindowOptions, point, px, size,
};

use crate::tokens::{Skin, Theme, tokens};

/// Build the native window options for one skin without selecting by host OS.
///
/// The macOS and Windows transparent title bars keep GPUI's native caption
/// integration. GNOME requests client-side decorations and draws its own header.
/// Every skin's window background is opaque in v1: the shell paints `bg.app`
/// behind everything, so no gutter shows the desktop (`docs/06` §9). Every
/// skin has the minimum size of `docs/06` §3, below which no layout is designed.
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
            window_background: WindowBackgroundAppearance::Opaque,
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
            window_background: WindowBackgroundAppearance::Opaque,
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
            window_background: WindowBackgroundAppearance::Opaque,
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("netstacks-native".to_owned()),
            window_min_size,
            ..WindowOptions::default()
        },
    }
}
