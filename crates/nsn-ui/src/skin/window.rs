//! Per-skin GPUI window construction.

use gpui::{
    TitlebarOptions, WindowBackgroundAppearance, WindowDecorations, WindowOptions, point, px,
};

use crate::tokens::Skin;

/// Build the native window options for one skin without selecting by host OS.
///
/// The macOS and Windows transparent title bars keep GPUI's native caption
/// integration. GNOME requests client-side decorations and draws its own header.
#[must_use]
pub fn window_options(skin: Skin) -> WindowOptions {
    let title = Some("NetStacks".into());
    match skin {
        Skin::MacOs => WindowOptions {
            titlebar: Some(TitlebarOptions {
                title,
                appears_transparent: true,
                traffic_light_position: Some(point(px(12.), px(12.))),
            }),
            window_background: WindowBackgroundAppearance::Blurred,
            app_id: Some("netstacks-native".to_owned()),
            ..WindowOptions::default()
        },
        Skin::Windows11 => WindowOptions {
            titlebar: Some(TitlebarOptions {
                title,
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: WindowBackgroundAppearance::MicaBackdrop,
            app_id: Some("netstacks-native".to_owned()),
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
            ..WindowOptions::default()
        },
    }
}
