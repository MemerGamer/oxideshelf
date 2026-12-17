use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Visuals};
use oxideshelf_catalog::Category;

/// 8 px spacing scale constants.
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 16.0;
pub const SPACE_LG: f32 = 24.0;

/// Type scale (in logical pixels).
pub const TEXT_CAPTION: f32 = 12.0;
pub const TEXT_BODY: f32 = 13.5;
pub const TEXT_SUBTITLE: f32 = 14.5;
pub const TEXT_TITLE: f32 = 16.0;
pub const TEXT_HEADING: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy)]
pub struct TileColors {
    pub bg: Color32,
    pub fg: Color32,
    pub border: Color32,
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub bg: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_pressed: Color32,
    pub surface_selected: Color32,
    pub input_bg: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub ink: Color32,
    pub ink_muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_pressed: Color32,
    pub accent_on: Color32,
    pub accent_link: Color32,
    pub accent_soft: Color32,
    pub accent_soft_ink: Color32,
    pub button_secondary_bg: Color32,
    pub button_secondary_hover: Color32,
    pub button_secondary_pressed: Color32,
    pub button_secondary_ink: Color32,
    pub button_disabled_bg: Color32,
    pub button_disabled_ink: Color32,
    pub progress_track: Color32,
    pub progress_fill: Color32,
    pub progress_ink: Color32,
    pub badge_usable_bg: Color32,
    pub badge_usable_ink: Color32,
    pub badge_early_bg: Color32,
    pub badge_early_ink: Color32,
    pub badge_exp_bg: Color32,
    pub badge_exp_ink: Color32,
    pub info_bg: Color32,
    pub info_ink: Color32,
    pub danger: Color32,
    pub danger_on: Color32,
    pub danger_soft: Color32,
    pub danger_ink: Color32,
    pub focus: Color32,
}

pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    bg: Color32::from_rgb(244, 241, 234),      // #F4F1EA warm paper
    sidebar: Color32::from_rgb(235, 230, 219), // #EBE6DB deeper warm paper
    surface: Color32::from_rgb(252, 251, 247), // #FCFBF7 elevated card
    surface_hover: Color32::from_rgb(248, 245, 238), // #F8F5EE
    surface_pressed: Color32::from_rgb(240, 235, 224), // #F0EBE0
    surface_selected: Color32::from_rgb(245, 236, 229), // #F5ECE5 soft oxide wash
    input_bg: Color32::from_rgb(255, 255, 253), // #FFFFFD
    border: Color32::from_rgb(214, 207, 193),  // #D6CFC1
    border_strong: Color32::from_rgb(183, 174, 158), // #B7AE9E
    ink: Color32::from_rgb(27, 35, 32),        // #1B2320 deep charcoal-green
    ink_muted: Color32::from_rgb(71, 82, 76),  // #47524C (>= 6.5:1 on sidebar)
    accent: Color32::from_rgb(156, 61, 30),    // #9C3D1E oxide terracotta
    accent_hover: Color32::from_rgb(134, 51, 24), // #863318
    accent_pressed: Color32::from_rgb(112, 41, 18), // #702912
    accent_on: Color32::from_rgb(255, 253, 249), // #FFFDF9
    accent_link: Color32::from_rgb(138, 52, 24), // #8A3418
    accent_soft: Color32::from_rgb(246, 228, 218), // #F6E4DA
    accent_soft_ink: Color32::from_rgb(122, 43, 19), // #7A2B13
    button_secondary_bg: Color32::from_rgb(236, 232, 222), // #ECE8DE
    button_secondary_hover: Color32::from_rgb(226, 220, 208), // #E2DCD0
    button_secondary_pressed: Color32::from_rgb(214, 207, 194), // #D6CFC2
    button_secondary_ink: Color32::from_rgb(27, 35, 32), // #1B2320
    button_disabled_bg: Color32::from_rgb(234, 230, 222), // #EAE6DE
    button_disabled_ink: Color32::from_rgb(80, 88, 84), // #505854 (>= 5.6:1 on disabled bg)
    progress_track: Color32::from_rgb(242, 228, 220), // #F2E4DC
    progress_fill: Color32::from_rgb(228, 193, 174), // #E4C1AE (dark ink stays >= 4.5:1 on both)
    progress_ink: Color32::from_rgb(76, 26, 11), // #4C1A0B
    badge_usable_bg: Color32::from_rgb(227, 240, 232), // #E3F0E8
    badge_usable_ink: Color32::from_rgb(25, 84, 51), // #195433
    badge_early_bg: Color32::from_rgb(247, 237, 218), // #F7EDDA
    badge_early_ink: Color32::from_rgb(104, 65, 8), // #684108
    badge_exp_bg: Color32::from_rgb(244, 228, 230), // #F4E4E6
    badge_exp_ink: Color32::from_rgb(128, 35, 48), // #802330
    info_bg: Color32::from_rgb(235, 240, 246), // #EBF0F6
    info_ink: Color32::from_rgb(29, 64, 102),  // #1D4066
    danger: Color32::from_rgb(164, 41, 36),    // #A42924
    danger_on: Color32::from_rgb(255, 252, 252), // #FFFCFC
    danger_soft: Color32::from_rgb(251, 233, 232), // #FBE9E8
    danger_ink: Color32::from_rgb(134, 28, 24), // #861C18
    focus: Color32::from_rgb(0, 85, 184),      // #0055B8
};

pub const DARK_PALETTE: ThemePalette = ThemePalette {
    bg: Color32::from_rgb(20, 25, 24),            // #141918 dark slate
    sidebar: Color32::from_rgb(16, 20, 19),       // #101413 deeper slate
    surface: Color32::from_rgb(28, 35, 33),       // #1C2321 elevated card
    surface_hover: Color32::from_rgb(35, 43, 41), // #232B29
    surface_pressed: Color32::from_rgb(42, 51, 49), // #2A3331
    surface_selected: Color32::from_rgb(44, 36, 32), // #2C2420 warm oxide dark wash
    input_bg: Color32::from_rgb(22, 28, 26),      // #161C1A
    border: Color32::from_rgb(46, 56, 53),        // #2E3835
    border_strong: Color32::from_rgb(70, 84, 79), // #46544F
    ink: Color32::from_rgb(241, 237, 228),        // #F1EDE4 warm off-white
    ink_muted: Color32::from_rgb(178, 188, 182),  // #B2BCB6 (>= 7.5:1 on surface)
    accent: Color32::from_rgb(218, 114, 72),      // #DA7248 oxide copper
    accent_hover: Color32::from_rgb(230, 130, 89), // #E68259
    accent_pressed: Color32::from_rgb(198, 99, 60), // #C6633C
    accent_on: Color32::from_rgb(20, 16, 14),     // #14100E dark ink on copper (>= 5.2:1)
    accent_link: Color32::from_rgb(240, 154, 116), // #F09A74 (>= 6.8:1 on surface)
    accent_soft: Color32::from_rgb(56, 35, 27),   // #38231B
    accent_soft_ink: Color32::from_rgb(246, 187, 159), // #F6BB9F
    button_secondary_bg: Color32::from_rgb(41, 50, 47), // #29322F
    button_secondary_hover: Color32::from_rgb(50, 61, 57), // #323D39
    button_secondary_pressed: Color32::from_rgb(35, 43, 41), // #232B29
    button_secondary_ink: Color32::from_rgb(241, 237, 228), // #F1EDE4
    button_disabled_bg: Color32::from_rgb(34, 41, 39), // #222927
    button_disabled_ink: Color32::from_rgb(154, 165, 160), // #9AA5A0 (>= 5.3:1 on disabled bg)
    progress_track: Color32::from_rgb(46, 33, 28), // #2E211C
    progress_fill: Color32::from_rgb(92, 51, 36), // #5C3324 (light ink stays >= 4.5:1 on both)
    progress_ink: Color32::from_rgb(252, 236, 228), // #FCECE4
    badge_usable_bg: Color32::from_rgb(26, 47, 36), // #1A2F24
    badge_usable_ink: Color32::from_rgb(151, 220, 180), // #97DCB4
    badge_early_bg: Color32::from_rgb(51, 41, 24), // #332918
    badge_early_ink: Color32::from_rgb(242, 206, 138), // #F2CE8A
    badge_exp_bg: Color32::from_rgb(56, 29, 34),  // #381D22
    badge_exp_ink: Color32::from_rgb(245, 173, 182), // #F5ADB6
    info_bg: Color32::from_rgb(26, 40, 56),       // #1A2838
    info_ink: Color32::from_rgb(166, 206, 245),   // #A6CEF5
    danger: Color32::from_rgb(225, 96, 88),       // #E16058
    danger_on: Color32::from_rgb(22, 11, 10),     // #160B0A (>= 5.0:1)
    danger_soft: Color32::from_rgb(58, 29, 29),   // #3A1D1D
    danger_ink: Color32::from_rgb(247, 180, 176), // #F7B4B0
    focus: Color32::from_rgb(130, 189, 255),      // #82BDFF
};

pub fn palette(mode: ThemeMode) -> &'static ThemePalette {
    match mode {
        ThemeMode::Light => &LIGHT_PALETTE,
        ThemeMode::Dark => &DARK_PALETTE,
    }
}

/// Quiet, tasteful letter-tile colours derived from the app's category.
pub fn category_tile(mode: ThemeMode, category: Category) -> TileColors {
    match mode {
        ThemeMode::Light => match category {
            Category::Office => TileColors {
                bg: Color32::from_rgb(242, 225, 215),
                fg: Color32::from_rgb(120, 46, 22),
                border: Color32::from_rgb(224, 198, 184),
            },
            Category::Mail => TileColors {
                bg: Color32::from_rgb(222, 232, 242),
                fg: Color32::from_rgb(31, 66, 102),
                border: Color32::from_rgb(196, 211, 226),
            },
            Category::Notes => TileColors {
                bg: Color32::from_rgb(244, 234, 210),
                fg: Color32::from_rgb(104, 68, 14),
                border: Color32::from_rgb(224, 209, 176),
            },
            Category::Chat => TileColors {
                bg: Color32::from_rgb(220, 236, 231),
                fg: Color32::from_rgb(24, 80, 68),
                border: Color32::from_rgb(192, 216, 209),
            },
            Category::Files => TileColors {
                bg: Color32::from_rgb(228, 229, 244),
                fg: Color32::from_rgb(53, 56, 114),
                border: Color32::from_rgb(203, 205, 228),
            },
            Category::Remote => TileColors {
                bg: Color32::from_rgb(238, 226, 238),
                fg: Color32::from_rgb(94, 44, 94),
                border: Color32::from_rgb(218, 200, 218),
            },
            Category::Gaming => TileColors {
                bg: Color32::from_rgb(229, 237, 219),
                fg: Color32::from_rgb(56, 82, 26),
                border: Color32::from_rgb(204, 218, 188),
            },
            Category::System => TileColors {
                bg: Color32::from_rgb(228, 231, 229),
                fg: Color32::from_rgb(48, 60, 56),
                border: Color32::from_rgb(202, 208, 204),
            },
            Category::Dev => TileColors {
                bg: Color32::from_rgb(241, 230, 216),
                fg: Color32::from_rgb(108, 59, 22),
                border: Color32::from_rgb(222, 204, 184),
            },
        },
        ThemeMode::Dark => match category {
            Category::Office => TileColors {
                bg: Color32::from_rgb(58, 37, 29),
                fg: Color32::from_rgb(245, 188, 162),
                border: Color32::from_rgb(82, 54, 43),
            },
            Category::Mail => TileColors {
                bg: Color32::from_rgb(29, 44, 60),
                fg: Color32::from_rgb(172, 208, 244),
                border: Color32::from_rgb(45, 65, 86),
            },
            Category::Notes => TileColors {
                bg: Color32::from_rgb(55, 45, 26),
                fg: Color32::from_rgb(242, 210, 146),
                border: Color32::from_rgb(79, 65, 39),
            },
            Category::Chat => TileColors {
                bg: Color32::from_rgb(26, 49, 44),
                fg: Color32::from_rgb(154, 222, 204),
                border: Color32::from_rgb(40, 71, 64),
            },
            Category::Files => TileColors {
                bg: Color32::from_rgb(38, 40, 62),
                fg: Color32::from_rgb(190, 194, 246),
                border: Color32::from_rgb(56, 59, 88),
            },
            Category::Remote => TileColors {
                bg: Color32::from_rgb(52, 35, 52),
                fg: Color32::from_rgb(230, 184, 230),
                border: Color32::from_rgb(76, 52, 76),
            },
            Category::Gaming => TileColors {
                bg: Color32::from_rgb(38, 49, 29),
                fg: Color32::from_rgb(192, 224, 158),
                border: Color32::from_rgb(56, 72, 43),
            },
            Category::System => TileColors {
                bg: Color32::from_rgb(38, 46, 44),
                fg: Color32::from_rgb(198, 210, 205),
                border: Color32::from_rgb(56, 67, 64),
            },
            Category::Dev => TileColors {
                bg: Color32::from_rgb(56, 42, 28),
                fg: Color32::from_rgb(242, 198, 156),
                border: Color32::from_rgb(80, 60, 41),
            },
        },
    }
}

pub fn apply_theme(ctx: &egui::Context, mode: ThemeMode, reduce_motion: bool) {
    let p = palette(mode);
    let mut visuals = match mode {
        ThemeMode::Light => Visuals::light(),
        ThemeMode::Dark => Visuals::dark(),
    };

    visuals.panel_fill = p.bg;
    visuals.window_fill = p.surface;
    visuals.faint_bg_color = p.sidebar;
    visuals.extreme_bg_color = p.input_bg;
    visuals.override_text_color = Some(p.ink);
    visuals.hyperlink_color = p.accent_link;
    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.5, p.focus);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);

    visuals.widgets.noninteractive.bg_fill = p.surface;
    visuals.widgets.noninteractive.weak_bg_fill = p.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.ink);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = p.button_secondary_bg;
    visuals.widgets.inactive.weak_bg_fill = p.button_secondary_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.button_secondary_ink);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = p.button_secondary_hover;
    visuals.widgets.hovered.weak_bg_fill = p.button_secondary_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.button_secondary_ink);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = p.button_secondary_pressed;
    visuals.widgets.active.weak_bg_fill = p.button_secondary_pressed;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, p.focus);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.button_secondary_ink);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = p.surface_selected;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, p.border_strong);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, p.ink);

    let mut style = (*ctx.global_style()).clone();
    style.visuals = visuals;
    style.animation_time = if reduce_motion { 0.0 } else { 0.10 };
    style.spacing.item_spacing = egui::vec2(SPACE_SM, SPACE_SM);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = true;

    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(TEXT_CAPTION, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        FontId::new(TEXT_BODY, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(TEXT_BODY, crate::fonts::semibold_family()),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(TEXT_HEADING, crate::fonts::semibold_family()),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.5, FontFamily::Monospace),
    );

    ctx.set_global_style(style);
}

/// WCAG 2.1 relative luminance for an sRGB `Color32`.
#[cfg(test)]
pub fn relative_luminance(c: Color32) -> f64 {
    fn channel(v: u8) -> f64 {
        let s = f64::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
}

/// WCAG 2.1 contrast ratio between two opaque colours (1.0 ..= 21.0).
#[cfg(test)]
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}
