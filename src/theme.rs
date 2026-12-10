//! Scroder dark theme: layered graphite surfaces, crisp 1px panel dividers,
//! the brand green for selection and accents, and Inter typography.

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
    pub focus: Color32,
}

/// The brand green shared by buttons, selection, active indicators and the
/// application icon (`scripts/make_icons.py` draws the icon in this color).
pub const BRAND_PRIMARY: Color32 = Color32::from_rgb(66, 160, 70);

/// Graphite chrome: near-neutral greys with a faint cool cast, stepped so
/// the background, panels, raised controls and hover states read as distinct
/// layers. The tint stays small enough to keep footage, color tools and meters
/// perceptually accurate.
pub const DARK: Palette = Palette {
    bg: Color32::from_rgb(13, 14, 16),
    panel_top: Color32::from_rgb(25, 26, 29),
    panel_header: Color32::from_rgb(21, 22, 25),
    surface: Color32::from_rgb(24, 25, 28),
    surface_elevated: Color32::from_rgb(34, 35, 39),
    surface_hover: Color32::from_rgb(44, 46, 51),
    surface_active: Color32::from_rgb(55, 57, 63),
    input_bg: Color32::from_rgb(17, 18, 21),
    stage_bg: Color32::from_rgb(9, 9, 11),
    border: Color32::from_rgb(41, 43, 48),
    border_soft: Color32::from_rgb(32, 33, 37),
    border_hi: Color32::from_rgb(66, 69, 76),
    text: Color32::from_rgb(237, 238, 241),
    text_soft: Color32::from_rgb(201, 204, 210),
    muted: Color32::from_rgb(145, 149, 157),
    muted_dim: Color32::from_rgb(104, 108, 117),
    accent: BRAND_PRIMARY,
    accent_hi: Color32::from_rgb(104, 196, 100),
    accent_soft: Color32::from_rgb(30, 58, 35),
    accent_tint: Color32::from_rgb(23, 37, 27),
    timecode: Color32::from_rgb(104, 196, 100),
    clip_video: Color32::from_rgb(52, 80, 124),
    clip_video_head: Color32::from_rgb(112, 152, 206),
    clip_image_head: Color32::from_rgb(164, 142, 222),
    clip_audio: Color32::from_rgb(26, 74, 88),
    clip_audio_head: Color32::from_rgb(42, 120, 138),
    wave: Color32::from_rgb(120, 214, 232),
    danger: Color32::from_rgb(222, 58, 68),
    danger_hi: Color32::from_rgb(238, 76, 86),
    danger_soft: Color32::from_rgb(54, 25, 29),
    danger_border: Color32::from_rgb(108, 43, 50),
    danger_text: Color32::from_rgb(252, 148, 154),
    success: Color32::from_rgb(44, 186, 108),
    success_hi: Color32::from_rgb(64, 206, 126),
    success_soft: Color32::from_rgb(23, 50, 37),
    success_text: Color32::from_rgb(104, 222, 152),
    on_success: Color32::from_rgb(8, 20, 12),
    caution: Color32::from_rgb(236, 180, 68),
    caution_soft: Color32::from_rgb(52, 43, 22),
    toggle_off: Color32::from_rgb(52, 55, 61),
    focus: Color32::from_rgb(104, 196, 100),
};

/// Corner radii: controls, and the panels and cards that hold them.
pub const RADIUS: u8 = 4;
pub const RADIUS_PANEL: u8 = 6;

pub fn pal() -> &'static Palette {
    &DARK
}

/// A busy indicator. Unlike `egui::Spinner`, which asks for a new frame at
/// once every frame, it animates at 30 frames a second: on Windows a window
/// that never stops repainting keeps Scroder's other windows from painting.
pub fn spinner(size: f32, color: Color32) -> impl egui::Widget {
    move |ui: &mut egui::Ui| {
        let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
        if ui.is_rect_visible(rect) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
            let radius = rect.height() / 2.0 - 2.0;
            let points = (radius.round() as u32).clamp(8, 128);
            let time = ui.input(|i| i.time);
            let start = time * std::f64::consts::TAU;
            let end = start + 240f64.to_radians() * time.sin();
            let line: Vec<egui::Pos2> = (0..points)
                .map(|i| {
                    let angle = egui::lerp(start..=end, i as f64 / points as f64);
                    let (sin, cos) = angle.sin_cos();
                    rect.center() + radius * egui::vec2(cos as f32, sin as f32)
                })
                .collect();
            ui.painter()
                .add(egui::Shape::line(line, Stroke::new(3.0, color)));
        }
        response
    }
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

    // Icons (see `icons.rs`).
    fonts.font_data.insert(
        "phosphor-bold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../resources/fonts/Phosphor-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "phosphor-fill".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../resources/fonts/Phosphor-Fill.ttf"
        ))),
    );
    fonts
        .families
        .insert(crate::icons::bold(), vec!["phosphor-bold".to_string()]);
    fonts
        .families
        .insert(crate::icons::filled(), vec!["phosphor-fill".to_string()]);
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
        offset: [0, 10],
        blur: 32,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(110),
    };
    v.menu_corner_radius = CornerRadius::same(RADIUS_PANEL);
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
