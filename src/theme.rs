//! Scroder Pro Studio & NLE dark theme: neutral charcoal surfaces, crisp 1px
//! panel dividers, Premiere-style blue selection/timecode accents, and Inter
//! typography.

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Shadow, Stroke};

pub struct Palette {
    pub bg: Color32,
    pub panel_top: Color32,
    pub panel_header: Color32,
    pub surface: Color32,
    pub surface_elevated: Color32,
    pub surface_hover: Color32,
    pub surface_active: Color32,
    pub input_bg: Color32,
    pub stage_bg: Color32,
    pub border: Color32,
    pub border_soft: Color32,
    pub border_hi: Color32,
    pub text: Color32,
    pub text_soft: Color32,
    pub muted: Color32,
    pub muted_dim: Color32,
    pub accent: Color32,
    pub accent_hi: Color32,
    pub accent_soft: Color32,
    pub accent_tint: Color32,
    pub accent_border: Color32,
    pub timecode: Color32,
    pub clip_video: Color32,
    pub clip_video_head: Color32,
    pub clip_image_head: Color32,
    pub clip_audio: Color32,
    pub clip_audio_head: Color32,
    pub wave: Color32,
    pub danger: Color32,
    pub danger_hi: Color32,
    pub danger_soft: Color32,
    pub danger_border: Color32,
    pub danger_text: Color32,
    pub success: Color32,
    pub success_hi: Color32,
    pub success_soft: Color32,
    pub success_text: Color32,
    pub on_success: Color32,
    pub caution: Color32,
    pub caution_soft: Color32,
    pub toggle_off: Color32,
    pub toggle_off_hover: Color32,
    pub knob_off: Color32,
    pub focus: Color32,
}

/// Centralized primary sky-blue accent shared by UI buttons, active indicators,
/// and the application logo icon.
pub const BRAND_SKY_BLUE: Color32 = Color32::from_rgb(45, 140, 235);

/// Authentic Adobe Premiere Pro Spectrum Dark tones keep surrounding chrome
/// ultra-neutral so color, footage, and meters remain perceptually accurate.
pub const DARK: Palette = Palette {
    bg: Color32::from_rgb(22, 22, 22),
    panel_top: Color32::from_rgb(31, 31, 31),
    panel_header: Color32::from_rgb(29, 29, 29),
    surface: Color32::from_rgb(35, 35, 35),
    surface_elevated: Color32::from_rgb(46, 46, 46),
    surface_hover: Color32::from_rgb(58, 58, 58),
    surface_active: Color32::from_rgb(68, 68, 68),
    input_bg: Color32::from_rgb(25, 25, 25),
    stage_bg: Color32::from_rgb(15, 15, 15),
    border: Color32::from_rgb(57, 57, 57),
    border_soft: Color32::from_rgb(45, 45, 45),
    border_hi: Color32::from_rgb(80, 80, 80),
    text: Color32::from_rgb(235, 235, 235),
    text_soft: Color32::from_rgb(202, 202, 202),
    muted: Color32::from_rgb(150, 150, 150),
    muted_dim: Color32::from_rgb(112, 112, 112),
    accent: BRAND_SKY_BLUE,
    accent_hi: Color32::from_rgb(76, 163, 250),
    accent_soft: Color32::from_rgb(28, 55, 86),
    accent_tint: Color32::from_rgb(28, 40, 56),
    accent_border: BRAND_SKY_BLUE,
    timecode: Color32::from_rgb(45, 157, 247),
    clip_video: Color32::from_rgb(56, 86, 126),
    clip_video_head: Color32::from_rgb(114, 154, 204),
    clip_image_head: Color32::from_rgb(166, 144, 224),
    clip_audio: Color32::from_rgb(42, 95, 73),
    clip_audio_head: Color32::from_rgb(61, 140, 106),
    wave: Color32::from_rgb(112, 224, 174),
    danger: Color32::from_rgb(220, 56, 66),
    danger_hi: Color32::from_rgb(238, 76, 86),
    danger_soft: Color32::from_rgb(56, 26, 30),
    danger_border: Color32::from_rgb(110, 44, 50),
    danger_text: Color32::from_rgb(252, 148, 154),
    success: Color32::from_rgb(44, 186, 108),
    success_hi: Color32::from_rgb(64, 206, 126),
    success_soft: Color32::from_rgb(24, 52, 38),
    success_text: Color32::from_rgb(104, 222, 152),
    on_success: Color32::from_rgb(8, 20, 12),
    caution: Color32::from_rgb(236, 180, 68),
    caution_soft: Color32::from_rgb(54, 44, 22),
    toggle_off: Color32::from_rgb(64, 66, 76),
    toggle_off_hover: Color32::from_rgb(80, 83, 95),
    knob_off: Color32::from_rgb(228, 231, 238),
    focus: Color32::from_rgb(96, 165, 250),
};

/// Tight, crisp desktop radii (Premiere Pro / NLE precision).
pub const RADIUS: u8 = 3;
pub const RADIUS_PANEL: u8 = 4;

pub fn pal() -> &'static Palette {
    &DARK
}

/// The SemiBold Inter face, for headings and emphasis.
pub fn bold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub(crate) fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "inter-medium".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../resources/fonts/Inter-Medium.ttf"
        ))),
    );
    fonts.font_data.insert(
        "inter-semibold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../resources/fonts/Inter-SemiBold.ttf"
        ))),
    );

    // Keep egui's bundled fonts as fallbacks for symbols and emoji.
    let fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut proportional = vec!["inter-medium".to_string()];
    proportional.extend(fallbacks.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Proportional, proportional);

    let mut semibold = vec!["inter-semibold".to_string()];
    semibold.extend(fallbacks);
    fonts.families.insert(bold(), semibold);
    fonts
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals(&DARK));
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::Vec2::new(6.0, 6.0);
        style.spacing.button_padding = egui::Vec2::new(9.0, 5.0);
        style.spacing.interact_size = egui::Vec2::new(36.0, 26.0);
        style.spacing.slider_width = 160.0;
        style.spacing.combo_width = 150.0;
        style.spacing.scroll.floating = true;
        style.spacing.scroll.bar_width = 6.0;
        style.spacing.scroll.handle_min_length = 24.0;
        for (text_style, font) in style.text_styles.iter_mut() {
            font.size = match text_style {
                egui::TextStyle::Small => 11.0,
                egui::TextStyle::Body | egui::TextStyle::Button => 12.5,
                egui::TextStyle::Monospace => 12.0,
                egui::TextStyle::Heading => 16.0,
                _ => font.size,
            };
        }
    });
}

fn visuals(p: &Palette) -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    let r = CornerRadius::same(RADIUS);
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(RADIUS_PANEL);
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(100),
    };
    v.menu_corner_radius = r;
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent_hi);
    v.hyperlink_color = p.accent_hi;
    v.warn_fg_color = p.caution;
    v.error_fg_color = p.danger;
    v.extreme_bg_color = p.input_bg;
    v.text_edit_bg_color = Some(p.input_bg);
    v.code_bg_color = p.surface_elevated;
    v.faint_bg_color = p.surface_elevated;
    v.slider_trailing_fill = true;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = p.toggle_off;
    w.inactive.weak_bg_fill = p.surface_elevated;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = r;

    w.hovered.bg_fill = p.accent_hi;
    w.hovered.weak_bg_fill = p.surface_hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border_hi);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = r;

    w.active.bg_fill = p.accent;
    w.active.weak_bg_fill = p.surface_active;
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = r;

    w.open.bg_fill = p.surface_elevated;
    w.open.weak_bg_fill = p.surface_elevated;
    w.open.bg_stroke = Stroke::new(1.0, p.border_hi);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = r;
    v
}
