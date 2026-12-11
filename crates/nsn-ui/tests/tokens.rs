//! Value, snapshot, motion, skin-override, and WCAG contrast tests for UI tokens.

use std::fmt::Write as _;
use std::time::Duration;

use nsn_ui::tokens::{
    Color, ElevationTokens, MotionTokens, RadiusTokens, Skin, SpacingTokens, Theme,
    TypographyTokens, tokens,
};

const SKINS: [(Skin, &str); 3] = [
    (Skin::MacOs, "macos"),
    (Skin::Windows11, "windows11"),
    (Skin::Gnome, "gnome"),
];

#[test]
fn macos_preserves_the_base_theme() {
    for base in [Theme::light(), Theme::dark()] {
        assert_eq!(tokens(Skin::MacOs, base), base);
    }
}

#[test]
fn windows11_applies_exact_value_overrides() {
    let base = Theme::dark();
    let skinned = tokens(Skin::Windows11, base);

    assert_eq!(skinned.colors, base.colors);
    assert_eq!(skinned.focus, base.focus);
    assert_eq!(
        skinned.typography,
        TypographyTokens {
            font_ui: &["Segoe UI Variable", "Segoe UI"],
            font_mono: &["Cascadia Mono", "Consolas", "DejaVu Sans Mono"],
            body: 14,
            caption: 12,
            title: 20,
            title_weight: 600,
            heading: 14,
        }
    );
    assert_eq!(
        skinned.spacing,
        SpacingTokens {
            space_1: 4,
            space_2: 8,
            space_3: 12,
            space_4: 16,
            space_5: 24,
            space_6: 32,
        }
    );
    assert_eq!(
        skinned.radius,
        RadiusTokens {
            control: 4,
            button: 4,
            panel: 8,
            popover: 8,
            dialog: 8,
            compact: 8,
            capsule: 999,
            menu: 4,
        }
    );
    assert_eq!(
        skinned.motion,
        MotionTokens {
            fast_ms: 100,
            normal_ms: 170,
        }
    );
    assert_shadow(skinned.elevation, (0, 8, 20, 128), (0, 8, 28, 102));
}

#[test]
fn gnome_applies_exact_value_overrides() {
    let base = Theme::light();
    let skinned = tokens(Skin::Gnome, base);

    assert_eq!(skinned.colors, base.colors);
    assert_eq!(skinned.focus, base.focus);
    assert_eq!(
        skinned.typography,
        TypographyTokens {
            font_ui: &["Cantarell", "Noto Sans", "DejaVu Sans"],
            font_mono: &["monospace", "DejaVu Sans Mono"],
            body: 14,
            caption: 12,
            title: 15,
            title_weight: 700,
            heading: 15,
        }
    );
    assert_eq!(
        skinned.spacing,
        SpacingTokens {
            space_1: 6,
            space_2: 12,
            space_3: 18,
            space_4: 24,
            space_5: 36,
            space_6: 48,
        }
    );
    assert_eq!(
        skinned.radius,
        RadiusTokens {
            control: 8,
            button: 8,
            panel: 12,
            popover: 12,
            dialog: 16,
            compact: 12,
            capsule: 999,
            menu: 12,
        }
    );
    assert_eq!(
        skinned.motion,
        MotionTokens {
            fast_ms: 150,
            normal_ms: 250,
        }
    );
    assert_shadow(skinned.elevation, (0, 4, 16, 56), (0, 8, 24, 64));
}

#[test]
fn font_tokens_are_nonempty_lists_of_bare_family_names() {
    for (skin, skin_name) in SKINS {
        let typography = tokens(skin, Theme::light()).typography;
        for (token_name, families) in [
            ("font.ui", typography.font_ui),
            ("font.mono", typography.font_mono),
        ] {
            assert!(!families.is_empty(), "{skin_name} {token_name} is empty");
            for family in families {
                assert!(!family.trim().is_empty(), "{skin_name} {token_name}");
                assert_eq!(*family, family.trim(), "{skin_name} {token_name}");
                assert!(!family.contains("->"), "{skin_name} {token_name}");
                for character in ['(', ')', '→'] {
                    assert!(
                        !family.contains(character),
                        "{skin_name} {token_name} contains {character:?}: {family:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn reduced_motion_zeroes_both_durations_for_every_combination() {
    for (skin, _) in SKINS {
        for base in [Theme::light(), Theme::dark()] {
            let reduced = tokens(skin, base).with_reduced_motion();
            assert_eq!(reduced.motion.fast(), Duration::ZERO);
            assert_eq!(reduced.motion.normal(), Duration::ZERO);
        }
    }
}

#[test]
fn reduced_motion_survives_skin_overrides_in_either_order() {
    for (skin, _) in SKINS {
        for base in [Theme::light(), Theme::dark()] {
            for reduced in [
                tokens(skin, base.with_reduced_motion()),
                tokens(skin, base).with_reduced_motion(),
            ] {
                assert_eq!(reduced.motion.fast(), Duration::ZERO, "{skin:?}");
                assert_eq!(reduced.motion.normal(), Duration::ZERO, "{skin:?}");
            }
        }
    }
}

#[test]
fn token_snapshots_match_checked_in_fixtures() {
    for (skin, skin_name) in SKINS {
        for (mode, base) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let actual = canonical_text(skin_name, mode, tokens(skin, base));
            let expected = expected_snapshot(skin_name, mode);
            assert_eq!(
                actual, expected,
                "token snapshot mismatch for {skin_name}/{mode}"
            );
        }
    }
}

#[test]
fn token_snapshot_serialization_is_deterministic() {
    for (skin, skin_name) in SKINS {
        for (mode, base) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let first = canonical_text(skin_name, mode, tokens(skin, base));
            let second = canonical_text(skin_name, mode, tokens(skin, base));
            assert_eq!(first, second, "non-deterministic {skin_name}/{mode}");
        }
    }
}

#[test]
fn all_applicable_pairs_meet_wcag_aa_in_every_combination() {
    for (skin, skin_name) in SKINS {
        for (mode, base) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let theme = tokens(skin, base);
            let colors = theme.colors;
            let context = format!("{skin_name}/{mode}");
            let text_surfaces = [
                ("bg.app", colors.bg.app),
                ("bg.content", colors.bg.content),
                ("bg.panel", colors.bg.panel),
                ("bg.panel.tint", colors.bg.panel_tint),
                ("bg.selected.subtle", colors.bg.selected_subtle),
            ];
            let text_color_name = if mode == "light" { "brand" } else { "link" };
            let text_color = if mode == "light" {
                colors.brand
            } else {
                colors.link
            };
            let text_colors = [
                ("fg.text", colors.fg.text),
                ("fg.muted", colors.fg.muted),
                (text_color_name, text_color),
                ("warning", colors.warning),
                ("danger", colors.danger),
                ("success", colors.success),
            ];

            for (foreground_name, foreground) in text_colors {
                for (background_name, background) in text_surfaces {
                    assert_contrast(
                        &context,
                        foreground_name,
                        foreground,
                        background_name,
                        background,
                        4.5,
                    );
                }
            }

            assert_contrast(
                &context,
                "fg.on-selected",
                colors.fg.on_selected,
                "bg.selected",
                colors.bg.selected,
                4.5,
            );
            assert_contrast(
                &context,
                "fg.on-chrome",
                colors.fg.on_chrome,
                "bg.chrome",
                colors.bg.chrome,
                4.5,
            );

            let control_surfaces = [
                ("bg.app", colors.bg.app),
                ("bg.content", colors.bg.content),
                ("bg.panel", colors.bg.panel),
                ("bg.panel.tint", colors.bg.panel_tint),
                ("bg.selected.subtle", colors.bg.selected_subtle),
                ("bg.chrome", colors.bg.chrome),
            ];
            for (control_name, control) in [
                ("border.control", colors.border.control),
                ("focus", theme.focus.color),
            ] {
                for (background_name, background) in control_surfaces {
                    assert_contrast(
                        &context,
                        control_name,
                        control,
                        background_name,
                        background,
                        3.0,
                    );
                }
            }

            assert_contrast(
                &context,
                "bg.selected pill",
                colors.bg.selected,
                "bg.selected.subtle",
                colors.bg.selected_subtle,
                3.0,
            );
        }
    }
}

#[test]
fn hover_and_pressed_fills_keep_text_and_state_icons_legible() {
    for (skin, skin_name) in SKINS {
        for (mode, base) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let colors = tokens(skin, base).colors;
            let context = format!("{skin_name}/{mode}");
            // Hover and pressed fills, the active capsule segment and toggled
            // buttons carry body and secondary text, and state icons, which
            // are graphics (3:1).
            for (background_name, background) in [
                ("bg.hover", colors.bg.hover),
                ("bg.active", colors.bg.active),
            ] {
                for (foreground_name, foreground) in
                    [("fg.text", colors.fg.text), ("fg.muted", colors.fg.muted)]
                {
                    assert_contrast(
                        &context,
                        foreground_name,
                        foreground,
                        background_name,
                        background,
                        4.5,
                    );
                }
                for (icon_name, icon) in [
                    ("warning", colors.warning),
                    ("danger", colors.danger),
                    ("success", colors.success),
                ] {
                    assert_contrast(&context, icon_name, icon, background_name, background, 3.0);
                }
            }
        }
    }
}

#[test]
fn glass_and_translucent_surfaces_keep_text_legible_over_the_app_background() {
    for (skin, skin_name) in SKINS {
        for (mode, base) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let theme = tokens(skin, base);
            let colors = theme.colors;
            let glass = theme.glass;
            let context = format!("{skin_name}/{mode}");
            let text_colors = [
                ("fg.text", colors.fg.text),
                ("fg.muted", colors.fg.muted),
                ("link", colors.link),
                ("warning", colors.warning),
                ("danger", colors.danger),
                ("success", colors.success),
            ];

            // Floating glass is composited over the window background, and a
            // dialog footer over the glass. The footer holds buttons only, so
            // it is checked for the colours a button label can take.
            let floating = blend(glass.fill, colors.bg.app);
            let footer = blend(glass.footer, floating);
            for (name, color) in text_colors {
                assert_contrast(&context, name, color, "glass.fill", floating, 4.5);
            }
            for (name, color) in [
                ("fg.text", colors.fg.text),
                ("fg.muted", colors.fg.muted),
                ("link", colors.link),
                ("danger", colors.danger),
            ] {
                assert_contrast(&context, name, color, "glass.footer", footer, 4.5);
            }

            // A tinted chip is its tone's colour at low alpha over the glass.
            for (name, tone) in [
                ("link", colors.link),
                ("warning", colors.warning),
                ("danger", colors.danger),
                ("success", colors.success),
            ] {
                let chip = blend(tone.with_alpha(glass.chip_alpha), floating);
                assert_contrast(&context, name, tone, "chip", chip, 4.5);
            }

            // Chrome-level surfaces are the theme's colours at the material
            // alpha over the window root, itself `bg.app` at the root alpha.
            let root = blend(colors.bg.app.with_alpha(theme.material.root), colors.bg.app);
            let sidebar = blend(colors.bg.panel_tint.with_alpha(theme.material.chrome), root);
            let title_bar = blend(colors.bg.chrome.with_alpha(theme.material.root), root);
            for (name, color) in text_colors {
                assert_contrast(&context, name, color, "translucent sidebar", sidebar, 4.5);
            }
            assert_contrast(
                &context,
                "fg.on-chrome",
                colors.fg.on_chrome,
                "translucent title bar",
                title_bar,
                4.5,
            );
            assert_contrast(
                &context,
                "fg.text",
                colors.fg.text,
                "translucent root",
                root,
                4.5,
            );
        }
    }
}

#[test]
fn glass_recipe_is_translucent_and_only_a_little() {
    for (skin, _) in SKINS {
        for base in [Theme::light(), Theme::dark()] {
            let glass = tokens(skin, base).glass;
            assert!((220..255).contains(&glass.fill.alpha), "{skin:?}");
            assert!(glass.border.alpha > 0 && glass.sheen.alpha > 0, "{skin:?}");
        }
    }
}

/// `top` composited over the opaque `bottom`, as the GPU blends it.
fn blend(top: Color, bottom: Color) -> Color {
    let alpha = f64::from(top.alpha) / 255.0;
    Color::rgb(
        mix(alpha, top.red, bottom.red),
        mix(alpha, top.green, bottom.green),
        mix(alpha, top.blue, bottom.blue),
    )
}

// A weighted mean of two channel values is within 0..=255.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn mix(alpha: f64, foreground: u8, background: u8) -> u8 {
    (alpha * f64::from(foreground) + (1.0 - alpha) * f64::from(background)).round() as u8
}

fn assert_contrast(
    context: &str,
    foreground_name: &str,
    foreground: Color,
    background_name: &str,
    background: Color,
    minimum: f64,
) {
    let ratio = contrast_ratio(foreground, background);
    assert!(
        ratio >= minimum,
        "{context}: {foreground_name} on {background_name} has contrast {ratio:.6}:1; expected at least {minimum}:1"
    );
}

fn contrast_ratio(first: Color, second: Color) -> f64 {
    let first_luminance = relative_luminance(first);
    let second_luminance = relative_luminance(second);
    let lighter = first_luminance.max(second_luminance);
    let darker = first_luminance.min(second_luminance);
    (lighter + 0.05) / (darker + 0.05)
}

fn relative_luminance(color: Color) -> f64 {
    fn linearize(channel: u8) -> f64 {
        let srgb = f64::from(channel) / 255.0;
        if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    }

    0.2126 * linearize(color.red) + 0.7152 * linearize(color.green) + 0.0722 * linearize(color.blue)
}

fn assert_shadow(
    elevation: ElevationTokens,
    popover: (i16, i16, u16, u8),
    modal: (i16, i16, u16, u8),
) {
    let actual_popover = elevation.popover;
    assert_eq!(
        (
            actual_popover.offset_x,
            actual_popover.offset_y,
            actual_popover.blur,
            actual_popover.color.alpha,
        ),
        popover
    );
    let actual_modal = elevation.modal;
    assert_eq!(
        (
            actual_modal.offset_x,
            actual_modal.offset_y,
            actual_modal.blur,
            actual_modal.color.alpha,
        ),
        modal
    );
}

fn expected_snapshot(skin: &str, mode: &str) -> &'static str {
    match (skin, mode) {
        ("macos", "light") => include_str!("snapshots/macos-light.txt"),
        ("macos", "dark") => include_str!("snapshots/macos-dark.txt"),
        ("windows11", "light") => include_str!("snapshots/windows11-light.txt"),
        ("windows11", "dark") => include_str!("snapshots/windows11-dark.txt"),
        ("gnome", "light") => include_str!("snapshots/gnome-light.txt"),
        ("gnome", "dark") => include_str!("snapshots/gnome-dark.txt"),
        _ => panic!("unknown snapshot combination: {skin}/{mode}"),
    }
}

// One line per token, in the snapshot order.
#[allow(clippy::too_many_lines)]
fn canonical_text(skin: &str, mode: &str, theme: Theme) -> String {
    macro_rules! line {
        ($output:expr, $($argument:tt)*) => {
            writeln!($output, $($argument)*).expect("writing to a String cannot fail")
        };
    }

    let mut output = String::new();
    line!(output, "[theme]");
    line!(output, "skin={skin}");
    line!(output, "mode={mode}");
    line!(output, "");

    let colors = theme.colors;
    line!(output, "[color]");
    line!(output, "bg.app={}", colors.bg.app);
    line!(output, "bg.content={}", colors.bg.content);
    line!(output, "bg.panel={}", colors.bg.panel);
    line!(output, "bg.panel.tint={}", colors.bg.panel_tint);
    line!(output, "bg.chrome={}", colors.bg.chrome);
    line!(output, "bg.selected={}", colors.bg.selected);
    line!(output, "bg.selected.subtle={}", colors.bg.selected_subtle);
    line!(output, "bg.hover={}", colors.bg.hover);
    line!(output, "bg.active={}", colors.bg.active);
    line!(output, "fg.text={}", colors.fg.text);
    line!(output, "fg.muted={}", colors.fg.muted);
    line!(output, "fg.on-selected={}", colors.fg.on_selected);
    line!(output, "fg.on-chrome={}", colors.fg.on_chrome);
    line!(output, "border={}", colors.border.normal);
    line!(output, "border.control={}", colors.border.control);
    line!(output, "brand={}", colors.brand);
    line!(output, "link={}", colors.link);
    line!(output, "warning={}", colors.warning);
    line!(output, "danger={}", colors.danger);
    line!(output, "success={}", colors.success);
    line!(output, "overlay.scrim={}", colors.overlay.scrim);
    line!(output, "");

    let typography = theme.typography;
    line!(output, "[typography]");
    line!(output, "font.ui={:?}", typography.font_ui);
    line!(output, "font.mono={:?}", typography.font_mono);
    line!(output, "type.body={}", typography.body);
    line!(output, "type.caption={}", typography.caption);
    line!(output, "type.title={}", typography.title);
    line!(output, "type.title.weight={}", typography.title_weight);
    line!(output, "type.heading={}", typography.heading);
    line!(output, "");

    let spacing = theme.spacing;
    line!(output, "[spacing]");
    line!(output, "space.1={}", spacing.space_1);
    line!(output, "space.2={}", spacing.space_2);
    line!(output, "space.3={}", spacing.space_3);
    line!(output, "space.4={}", spacing.space_4);
    line!(output, "space.5={}", spacing.space_5);
    line!(output, "space.6={}", spacing.space_6);
    line!(output, "");

    let radius = theme.radius;
    line!(output, "[radius]");
    line!(output, "radius.control={}", radius.control);
    line!(output, "radius.button={}", radius.button);
    line!(output, "radius.panel={}", radius.panel);
    line!(output, "radius.popover={}", radius.popover);
    line!(output, "radius.dialog={}", radius.dialog);
    line!(output, "radius.compact={}", radius.compact);
    line!(output, "radius.capsule={}", radius.capsule);
    line!(output, "radius.menu={}", radius.menu);
    line!(output, "");

    line!(output, "[elevation.popover]");
    canonical_shadow(&mut output, theme.elevation.popover);
    line!(output, "");
    line!(output, "[elevation.modal]");
    canonical_shadow(&mut output, theme.elevation.modal);
    line!(output, "");

    line!(output, "[motion]");
    line!(output, "motion.fast_ms={}", theme.motion.fast().as_millis());
    line!(
        output,
        "motion.normal_ms={}",
        theme.motion.normal().as_millis()
    );
    line!(output, "");

    line!(output, "[focus]");
    line!(output, "focus.color={}", theme.focus.color);
    line!(output, "focus.width={}", theme.focus.width);
    line!(output, "focus.offset={}", theme.focus.offset);
    line!(output, "focus.halo={}", theme.focus.halo);
    line!(output, "focus.halo_alpha={}", theme.focus.halo_alpha);
    line!(output, "");

    let glass = theme.glass;
    line!(output, "[glass]");
    line!(output, "glass.fill={}", glass.fill);
    line!(output, "glass.border={}", glass.border);
    line!(output, "glass.sheen={}", glass.sheen);
    line!(output, "glass.footer={}", glass.footer);
    line!(output, "glass.chip_alpha={}", glass.chip_alpha);
    line!(output, "");

    line!(output, "[material]");
    line!(output, "material.root={}", theme.material.root);
    line!(output, "material.chrome={}", theme.material.chrome);
    line!(output, "");

    let size = theme.size;
    line!(output, "[size]");
    line!(output, "size.control={}", size.control);
    line!(output, "size.button={}", size.button);
    line!(output, "size.dialog_button={}", size.dialog_button);
    line!(output, "size.icon_button={}", size.icon_button);
    line!(output, "size.capsule={}", size.capsule);
    line!(output, "size.header={}", size.header);
    line!(output, "size.sidebar={}", size.sidebar);
    line!(output, "size.sidebar_row={}", size.sidebar_row);
    line!(output, "size.tab_min={}", size.tab_min);
    line!(output, "size.tab_max={}", size.tab_max);
    line!(output, "size.label_column={}", size.label_column);
    line!(output, "size.menu_row={}", size.menu_row);
    line!(output, "");

    let layout = theme.layout;
    line!(output, "[layout]");
    line!(output, "layout.terminal_pad_x={}", layout.terminal_pad_x);
    line!(output, "layout.terminal_pad_y={}", layout.terminal_pad_y);
    line!(
        output,
        "layout.window_min_width={}",
        layout.window_min_width
    );
    line!(
        output,
        "layout.window_min_height={}",
        layout.window_min_height
    );
    line!(
        output,
        "layout.sidebar_breakpoint={}",
        layout.sidebar_breakpoint
    );
    line!(output, "layout.overlay_margin={}", layout.overlay_margin);
    line!(output, "layout.dialog_centered={}", layout.dialog_centered);
    line!(output, "layout.settings_rows={:?}", layout.settings_rows);
    output
}

fn canonical_shadow(output: &mut String, shadow: nsn_ui::tokens::Shadow) {
    writeln!(output, "shadow.offset_x={}", shadow.offset_x)
        .expect("writing to a String cannot fail");
    writeln!(output, "shadow.offset_y={}", shadow.offset_y)
        .expect("writing to a String cannot fail");
    writeln!(output, "shadow.blur={}", shadow.blur).expect("writing to a String cannot fail");
    writeln!(output, "shadow.color={}", shadow.color).expect("writing to a String cannot fail");
}
