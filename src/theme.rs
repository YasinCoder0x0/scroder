//! Scroder's dark theme: graphite panels with a faint green cast on a near
//! black window, darker wells for fields and lists, and a deep purple
//! (#7000D3) for the selected tool, switches, focus and the main action,
//! with white text and icons on it. Numbers and timecodes are a lighter
//! purple, which reads better on the dark panels, the
//! playhead is amber so it stands out over clips, and the text is Inter at
//! 11 and 12 px.
//!
//! Spacing follows a 4 px grid: controls are 24 px tall with 4 px corners,
//! and panels have 6 px corners and sit 4 px apart.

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
    /// A hovered accent fill.
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub accent_tint: Color32,
    /// Text and icons drawn on the accent.
    pub on_accent: Color32,
    pub timecode: Color32,
    pub playhead: Color32,
    pub clip_video: Color32,
    pub clip_video_head: Color32,
    pub clip_image_head: Color32,
    pub clip_audio: Color32,
    pub clip_audio_head: Color32,
    /// The zoom blocks and other things Scroder works out by itself.
    pub smart: Color32,
    pub smart_hi: Color32,
    pub wave: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub danger_border: Color32,
    pub danger_text: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub success_text: Color32,
    pub caution: Color32,
    pub caution_soft: Color32,
    pub toggle_off: Color32,
    pub focus: Color32,
}

/// The purple of the application icon and the logo in the title bar, the same
/// as the accent (`scripts/make_icons.py` draws the icon in this color).
#[cfg_attr(not(test), allow(dead_code))]
pub const BRAND_PRIMARY: Color32 = Color32::from_rgb(0x70, 0x00, 0xD3);

/// Graphite with a little green in it, so the window feels like Scroder's
/// own while footage and color tools are still judged against near-neutral
/// greys.
pub const DARK: Palette = Palette {
    bg: Color32::from_rgb(0x0C, 0x0F, 0x0E),
    panel_top: Color32::from_rgb(0x16, 0x1A, 0x18),
    panel_header: Color32::from_rgb(0x16, 0x1A, 0x18),
    surface: Color32::from_rgb(0x16, 0x1A, 0x18),
    surface_elevated: Color32::from_rgb(0x1E, 0x23, 0x21),
    surface_hover: Color32::from_rgb(0x25, 0x2B, 0x28),
    surface_active: Color32::from_rgb(0x33, 0x3D, 0x38),
    input_bg: Color32::from_rgb(0x0A, 0x0D, 0x0C),
    stage_bg: Color32::from_rgb(0x12, 0x15, 0x14),
    border: Color32::from_rgb(0x28, 0x2F, 0x2C),
    border_soft: Color32::from_rgb(0x1F, 0x25, 0x22),
    border_hi: Color32::from_rgb(0x3E, 0x4A, 0x44),
    text: Color32::from_rgb(0xE2, 0xE8, 0xE4),
    text_soft: Color32::from_rgb(0xC0, 0xC9, 0xC4),
    muted: Color32::from_rgb(0x93, 0x9E, 0x98),
    muted_dim: Color32::from_rgb(0x5F, 0x69, 0x64),
    // Fills carry white text and icons. The purple is too dark to read as
    // text on the panels, so numbers, timecodes and links use a lighter tint
    // of it.
    accent: Color32::from_rgb(0x70, 0x00, 0xD3),
    accent_hi: Color32::from_rgb(0xB3, 0x85, 0xFF),
    accent_hover: Color32::from_rgb(0x82, 0x1A, 0xE6),
    accent_soft: Color32::from_rgb(0x2C, 0x16, 0x4D),
    accent_tint: Color32::from_rgb(0x1E, 0x12, 0x35),
    on_accent: Color32::WHITE,
    timecode: Color32::from_rgb(0xB3, 0x85, 0xFF),
    playhead: Color32::from_rgb(0xFF, 0xB8, 0x4D),
    // Video clips are teal, stills rose and sound slate blue, so none of
    // them reads as the purple of the controls.
    clip_video: Color32::from_rgb(0x1C, 0x52, 0x55),
    clip_video_head: Color32::from_rgb(0x1C, 0x52, 0x55),
    clip_image_head: Color32::from_rgb(0x6E, 0x2E, 0x48),
    clip_audio: Color32::from_rgb(0x2B, 0x46, 0x6E),
    clip_audio_head: Color32::from_rgb(0x2B, 0x46, 0x6E),
    smart: Color32::from_rgb(0x3C, 0xC4, 0x7C),
    smart_hi: Color32::from_rgb(0x9B, 0xEB, 0xBE),
    wave: Color32::from_rgb(0xCC, 0xE4, 0xF5),
    danger: Color32::from_rgb(0xF0, 0x60, 0x60),
    danger_soft: Color32::from_rgb(0x3A, 0x1A, 0x1A),
    danger_border: Color32::from_rgb(0x6E, 0x2C, 0x2C),
    danger_text: Color32::from_rgb(0xFF, 0x9C, 0x96),
    success: Color32::from_rgb(0x2E, 0x9E, 0x5B),
    success_soft: Color32::from_rgb(0x17, 0x30, 0x22),
    success_text: Color32::from_rgb(0x7F, 0xE0, 0xA6),
    caution: Color32::from_rgb(0xF0, 0xBE, 0x5A),
    caution_soft: Color32::from_rgb(0x34, 0x2B, 0x16),
    toggle_off: Color32::from_rgb(0x3E, 0x47, 0x43),
    focus: Color32::from_rgb(0x9A, 0x55, 0xFF),
};

/// Corner radii: controls, and the panels and cards that hold them.
pub const RADIUS: u8 = 4;
pub const RADIUS_PANEL: u8 = 6;

/// Height of buttons, fields and other controls.
pub const CONTROL_H: f32 = 24.0;
/// Space between panels and between controls in a row.
pub const GAP: f32 = 4.0;

/// Type sizes: small labels, body text, panel titles.
pub const TEXT_SMALL: f32 = 11.0;
pub const TEXT_BODY: f32 = 12.0;
pub const TEXT_TITLE: f32 = 13.0;

/// Interface icons.
pub const ICON: f32 = 16.0;

/// Length of hover and open/close transitions (never used for the playhead
/// or for dragging clips).
pub const MOTION_SECS: f32 = 0.14;

pub fn pal() -> &'static Palette {
    &DARK
}

/// Text and icons to draw on `fill`: dark on light colors such as the
/// accent, white on dark ones.
pub fn ink_on(fill: Color32) -> Color32 {
    let lum = 0.2126 * fill.r() as f32 + 0.7152 * fill.g() as f32 + 0.0722 * fill.b() as f32;
    if lum > 150.0 {
        DARK.on_accent
    } else {
        Color32::WHITE
    }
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
    semibold.extend(fallbacks.iter().cloned());
    fonts.families.insert(bold(), semibold);

    // Numbers (timecodes, sizes, values) use Inter with its same-width digits
    // made the default, so counting values don't jitter and the zero is plain
    // (egui's default monospace font, Hack, draws a dot inside it).
    fonts.font_data.insert(
        "inter-tabular".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../resources/fonts/Inter-Medium-Tabular.ttf"
        ))),
    );
    let mut numbers = vec!["inter-tabular".to_string()];
    numbers.extend(fallbacks);
    fonts.families.insert(FontFamily::Monospace, numbers);

    // Icons (see `icons.rs`).
    fonts.font_data.insert(
        "scroder-icons".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../resources/fonts/ScroderIcons.ttf"
        ))),
    );
    fonts
        .families
        .insert(crate::icons::family(), vec!["scroder-icons".to_string()]);
    fonts
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals(&DARK));
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::Vec2::new(GAP, GAP);
        style.spacing.button_padding = egui::Vec2::new(8.0, 4.0);
        style.spacing.interact_size = egui::Vec2::new(36.0, CONTROL_H);
        style.animation_time = MOTION_SECS;
        style.spacing.slider_width = 160.0;
        style.spacing.combo_width = 150.0;
        style.spacing.scroll.floating = true;
        style.spacing.scroll.bar_width = 6.0;
        style.spacing.scroll.handle_min_length = 24.0;
        for (text_style, font) in style.text_styles.iter_mut() {
            font.size = match text_style {
                egui::TextStyle::Small => TEXT_SMALL,
                egui::TextStyle::Body | egui::TextStyle::Button => TEXT_BODY,
                egui::TextStyle::Monospace => TEXT_SMALL,
                egui::TextStyle::Heading => TEXT_TITLE,
                _ => font.size,
            };
        }
    });
}

fn visuals(p: &Palette) -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    let r = CornerRadius::same(RADIUS);
    v.panel_fill = p.bg;
    v.window_fill = p.surface_elevated;
    v.window_stroke = Stroke::NONE;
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
    v.selection.stroke = Stroke::new(1.0, p.accent);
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
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border_soft);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = p.toggle_off;
    w.inactive.weak_bg_fill = p.surface_elevated;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = r;

    w.hovered.bg_fill = p.muted;
    w.hovered.weak_bg_fill = p.surface_hover;
    w.hovered.bg_stroke = Stroke::NONE;
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = r;

    w.active.bg_fill = p.text;
    w.active.weak_bg_fill = p.surface_active;
    w.active.bg_stroke = Stroke::new(1.0, p.focus);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = r;

    w.open.bg_fill = p.surface_elevated;
    w.open.weak_bg_fill = p.surface_elevated;
    w.open.bg_stroke = Stroke::NONE;
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = r;
    v
}
