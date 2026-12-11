//! Titles and color mattes.
//!
//! Text is laid out and rasterized with the same font engine as the
//! interface (Inter), into a transparent image the size of the sequence. The
//! image is saved as a PNG and used like any other still, so titles get
//! motion, fades, transitions and effects for free.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use egui::epaint::text::{Fonts, LayoutJob, TextFormat, TextOptions};
use egui::{Align, Color32, ColorImage, FontFamily, FontId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TitleAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl TitleAlign {
    pub const ALL: [TitleAlign; 3] = [TitleAlign::Left, TitleAlign::Center, TitleAlign::Right];

    pub fn label(self) -> &'static str {
        match self {
            TitleAlign::Left => "Left",
            TitleAlign::Center => "Center",
            TitleAlign::Right => "Right",
        }
    }
}

/// Where the text block sits in the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Placement {
    Top,
    #[default]
    Center,
    LowerThird,
    Bottom,
}

impl Placement {
    pub const ALL: [Placement; 4] = [
        Placement::Top,
        Placement::Center,
        Placement::LowerThird,
        Placement::Bottom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Placement::Top => "Top",
            Placement::Center => "Center",
            Placement::LowerThird => "Lower Third",
            Placement::Bottom => "Bottom",
        }
    }
}

/// A text title. Sizes are pixels on a 1080-pixel-tall frame and scale with
/// the sequence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleSpec {
    pub text: String,
    /// A smaller second line (name and role in a lower third).
    pub subtitle: String,
    pub size: f32,
    pub color: [u8; 4],
    pub bold: bool,
    pub align: TitleAlign,
    pub placement: Placement,
    /// A box behind the text.
    pub background: Option<[u8; 4]>,
    /// A colored bar on the leading edge.
    pub accent: Option<[u8; 4]>,
    pub shadow: bool,
}

impl Default for TitleSpec {
    fn default() -> Self {
        Self {
            text: "Your Title".into(),
            subtitle: String::new(),
            size: 96.0,
            color: [255, 255, 255, 255],
            bold: true,
            align: TitleAlign::Center,
            placement: Placement::Center,
            background: None,
            accent: None,
            shadow: true,
        }
    }
}

impl Hash for TitleSpec {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text.hash(state);
        self.subtitle.hash(state);
        self.size.to_bits().hash(state);
        self.color.hash(state);
        self.bold.hash(state);
        self.align.hash(state);
        self.placement.hash(state);
        self.background.hash(state);
        self.accent.hash(state);
        self.shadow.hash(state);
    }
}

/// Ready-made title styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Title,
    LowerThird,
    Subtitle,
    Callout,
    EndCard,
}

impl Template {
    pub const ALL: [Template; 5] = [
        Template::Title,
        Template::LowerThird,
        Template::Subtitle,
        Template::Callout,
        Template::EndCard,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Template::Title => "Title",
            Template::LowerThird => "Lower Third",
            Template::Subtitle => "Subtitle",
            Template::Callout => "Callout",
            Template::EndCard => "End Card",
        }
    }

    pub fn spec(self) -> TitleSpec {
        match self {
            Template::Title => TitleSpec::default(),
            Template::LowerThird => TitleSpec {
                text: "Jane Doe".into(),
                subtitle: "Product Designer".into(),
                size: 54.0,
                align: TitleAlign::Left,
                placement: Placement::LowerThird,
                background: Some([16, 20, 28, 215]),
                accent: Some([112, 0, 211, 255]),
                shadow: false,
                ..TitleSpec::default()
            },
            Template::Subtitle => TitleSpec {
                text: "Subtitle text".into(),
                size: 44.0,
                bold: false,
                placement: Placement::Bottom,
                background: Some([0, 0, 0, 160]),
                shadow: false,
                ..TitleSpec::default()
            },
            Template::Callout => TitleSpec {
                text: "Click here".into(),
                size: 48.0,
                color: [20, 24, 32, 255],
                background: Some([255, 214, 64, 245]),
                shadow: false,
                ..TitleSpec::default()
            },
            Template::EndCard => TitleSpec {
                text: "Thanks for watching".into(),
                subtitle: "Subscribe for more".into(),
                size: 84.0,
                background: None,
                ..TitleSpec::default()
            },
        }
    }
}

/// The look of the shortcuts shown over a screen recording.
pub fn keycap_spec() -> TitleSpec {
    TitleSpec {
        text: String::new(),
        size: 40.0,
        color: [255, 255, 255, 255],
        bold: true,
        placement: Placement::Bottom,
        background: Some([18, 20, 22, 225]),
        shadow: false,
        ..TitleSpec::default()
    }
}

/// A project item Scroder draws itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Generated {
    Title(TitleSpec),
    Color([u8; 3]),
}

impl Generated {
    pub fn name(&self) -> String {
        match self {
            Generated::Title(spec) => {
                let first = spec.text.lines().next().unwrap_or("").trim();
                if first.is_empty() {
                    "Title".into()
                } else {
                    format!("Title · {first}")
                }
            }
            Generated::Color([r, g, b]) => format!("Color Matte #{r:02X}{g:02X}{b:02X}"),
        }
    }

    /// Draws the item at `size`.
    pub fn render(&self, size: (u32, u32)) -> ColorImage {
        match self {
            Generated::Title(spec) => render_title(spec, size),
            Generated::Color([r, g, b]) => ColorImage::new(
                [size.0.max(2) as usize, size.1.max(2) as usize],
                vec![Color32::from_rgb(*r, *g, *b); (size.0.max(2) * size.1.max(2)) as usize],
            ),
        }
    }

    /// Renders the item to a cached PNG and returns its path.
    pub fn render_to_file(&self, size: (u32, u32)) -> std::io::Result<(PathBuf, ColorImage)> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        match self {
            Generated::Title(spec) => spec.hash(&mut hasher),
            Generated::Color(rgb) => rgb.hash(&mut hasher),
        }
        size.hash(&mut hasher);
        let dir = cache_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{:016x}.png", hasher.finish()));
        let image = self.render(size);
        if !path.exists() {
            let rgba: Vec<u8> = image
                .pixels
                .iter()
                .flat_map(|c| c.to_srgba_unmultiplied())
                .collect();
            crate::util::write_png(&path, size.0.max(2), size.1.max(2), &rgba)?;
        }
        Ok((path, image))
    }
}

fn cache_dir() -> PathBuf {
    crate::util::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("cache")
        .join("titles")
}

fn fonts() -> &'static Mutex<Fonts> {
    static FONTS: OnceLock<Mutex<Fonts>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let options = TextOptions {
            max_texture_side: 8192,
            ..TextOptions::default()
        };
        Mutex::new(Fonts::new(options, crate::theme::fonts()))
    })
}

/// A straight-alpha RGBA canvas.
struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            px: vec![[0.0; 4]; w * h],
        }
    }

    /// Blends `color` (straight alpha, 0..1) at `alpha` coverage.
    fn blend(&mut self, x: usize, y: usize, color: [f32; 4], coverage: f32) {
        let a = color[3] * coverage;
        if a <= 0.0 || x >= self.w || y >= self.h {
            return;
        }
        let dst = &mut self.px[y * self.w + x];
        let out_a = a + dst[3] * (1.0 - a);
        if out_a <= 0.0 {
            return;
        }
        for c in 0..3 {
            dst[c] = (color[c] * a + dst[c] * dst[3] * (1.0 - a)) / out_a;
        }
        dst[3] = out_a;
    }

    /// A filled rectangle with rounded corners and anti-aliased edges.
    fn rounded_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, color: [f32; 4]) {
        let r = radius.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
        let (ix0, iy0) = (x0.floor().max(0.0) as usize, y0.floor().max(0.0) as usize);
        let (ix1, iy1) = (
            (x1.ceil() as usize).min(self.w),
            (y1.ceil() as usize).min(self.h),
        );
        for y in iy0..iy1 {
            for x in ix0..ix1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                // Signed distance to the rounded rectangle.
                let qx = (px - (x0 + x1) / 2.0).abs() - ((x1 - x0) / 2.0 - r);
                let qy = (py - (y0 + y1) / 2.0).abs() - ((y1 - y0) / 2.0 - r);
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
                let d = outside + qx.max(qy).min(0.0) - r;
                let coverage = (0.5 - d).clamp(0.0, 1.0);
                self.blend(x, y, color, coverage);
            }
        }
    }

    fn into_image(self) -> ColorImage {
        let pixels = self
            .px
            .iter()
            .map(|p| {
                Color32::from_rgba_unmultiplied(
                    (p[0] * 255.0).round() as u8,
                    (p[1] * 255.0).round() as u8,
                    (p[2] * 255.0).round() as u8,
                    (p[3] * 255.0).round() as u8,
                )
            })
            .collect();
        ColorImage::new([self.w, self.h], pixels)
    }
}

fn rgba(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| v as f32 / 255.0)
}

/// Lays out one block of text and returns the galley.
fn layout(
    fonts: &mut Fonts,
    text: &str,
    px: f32,
    bold: bool,
    align: TitleAlign,
    wrap: f32,
) -> std::sync::Arc<egui::Galley> {
    let family = if bold {
        crate::theme::bold()
    } else {
        FontFamily::Proportional
    };
    let mut job = LayoutJob::single_section(
        text.to_string(),
        TextFormat::simple(FontId::new(px, family), Color32::WHITE),
    );
    job.wrap.max_width = wrap;
    job.halign = match align {
        TitleAlign::Left => Align::LEFT,
        TitleAlign::Center => Align::Center,
        TitleAlign::Right => Align::RIGHT,
    };
    fonts.with_pixels_per_point(1.0).layout_job(job)
}

/// Draws the glyphs of `galley` with its top-left at (`x`, `y`).
fn draw_galley(
    canvas: &mut Canvas,
    atlas: &ColorImage,
    galley: &egui::Galley,
    x: f32,
    y: f32,
    color: [f32; 4],
) {
    let origin = egui::vec2(x, y) - galley.rect.min.to_vec2();
    for row in &galley.rows {
        for glyph in &row.glyphs {
            let uv = glyph.uv_rect;
            if uv.is_nothing() {
                continue;
            }
            let left = (origin.x + row.pos.x + glyph.pos.x + uv.offset.x).round() as i64;
            let top = (origin.y + row.pos.y + glyph.pos.y + uv.offset.y).round() as i64;
            let (u0, v0) = (uv.min[0] as usize, uv.min[1] as usize);
            let (u1, v1) = (uv.max[0] as usize, uv.max[1] as usize);
            for v in v0..v1 {
                let py = top + (v - v0) as i64;
                if py < 0 {
                    continue;
                }
                for u in u0..u1 {
                    let px = left + (u - u0) as i64;
                    if px < 0 {
                        continue;
                    }
                    let texel = atlas[(u, v)];
                    if texel.a() == 0 {
                        continue;
                    }
                    if glyph.is_color {
                        let [r, g, b, a] = texel.to_srgba_unmultiplied();
                        canvas.blend(
                            px as usize,
                            py as usize,
                            [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0],
                            a as f32 / 255.0 * color[3],
                        );
                    } else {
                        canvas.blend(px as usize, py as usize, color, texel.a() as f32 / 255.0);
                    }
                }
            }
        }
    }
}

/// Rasterizes a title onto a transparent frame of `size`.
pub fn render_title(spec: &TitleSpec, size: (u32, u32)) -> ColorImage {
    let (w, h) = (size.0.max(2) as usize, size.1.max(2) as usize);
    let mut canvas = Canvas::new(w, h);
    let scale = h.min(w * 9 / 16).max(1) as f32 / 1080.0;
    let px = (spec.size * scale).max(4.0);
    let wrap = w as f32
        * match spec.placement {
            Placement::LowerThird => 0.6,
            _ => 0.84,
        };

    let mut fonts = fonts().lock().unwrap_or_else(|e| e.into_inner());
    let main = (!spec.text.trim().is_empty())
        .then(|| layout(&mut fonts, &spec.text, px, spec.bold, spec.align, wrap));
    let sub = (!spec.subtitle.trim().is_empty()).then(|| {
        layout(
            &mut fonts,
            &spec.subtitle,
            px * 0.55,
            false,
            spec.align,
            wrap,
        )
    });
    let atlas = fonts.image();
    drop(fonts);

    let gap = if main.is_some() && sub.is_some() {
        px * 0.2
    } else {
        0.0
    };
    let block_w = main
        .iter()
        .chain(sub.iter())
        .map(|g| g.rect.width())
        .fold(0.0f32, f32::max);
    let block_h = main.as_ref().map_or(0.0, |g| g.rect.height())
        + sub.as_ref().map_or(0.0, |g| g.rect.height())
        + gap;
    if block_w <= 0.0 {
        return canvas.into_image();
    }
    let pad = if spec.background.is_some() {
        px * 0.45
    } else {
        0.0
    };
    let bar = if spec.accent.is_some() {
        px * 0.14
    } else {
        0.0
    };
    let (wf, hf) = (w as f32, h as f32);
    let outer_w = block_w + pad * 2.0 + bar;
    let outer_h = block_h + pad * 2.0;
    let x0 = match spec.align {
        TitleAlign::Left => wf * 0.07,
        TitleAlign::Center => (wf - outer_w) / 2.0,
        TitleAlign::Right => wf * 0.93 - outer_w,
    };
    let y0 = match spec.placement {
        Placement::Top => hf * 0.08,
        Placement::Center => (hf - outer_h) / 2.0,
        Placement::LowerThird => hf * 0.74 - outer_h / 2.0,
        Placement::Bottom => hf * 0.9 - outer_h,
    };

    if let Some(bg) = spec.background {
        canvas.rounded_rect(x0, y0, x0 + outer_w, y0 + outer_h, pad * 0.35, rgba(bg));
    }
    if let Some(accent) = spec.accent {
        canvas.rounded_rect(x0, y0, x0 + bar, y0 + outer_h, 0.0, rgba(accent));
    }

    let inner_x = x0 + bar + pad;
    let place = |g: &egui::Galley| match spec.align {
        TitleAlign::Left => inner_x,
        TitleAlign::Center => inner_x + (block_w - g.rect.width()) / 2.0,
        TitleAlign::Right => inner_x + block_w - g.rect.width(),
    };
    let color = rgba(spec.color);
    let mut y = y0 + pad;
    for (galley, tint) in main.iter().map(|g| (g, color)).chain(
        sub.iter()
            .map(|g| (g, [color[0], color[1], color[2], color[3] * 0.85])),
    ) {
        let x = place(galley);
        if spec.shadow {
            let offset = (px * 0.05).max(1.0);
            draw_galley(
                &mut canvas,
                &atlas,
                galley,
                x + offset,
                y + offset,
                [0.0, 0.0, 0.0, 0.55 * tint[3]],
            );
        }
        draw_galley(&mut canvas, &atlas, galley, x, y, tint);
        y += galley.rect.height() + gap;
    }
    canvas.into_image()
}

/// A smaller copy for thumbnails (box filter).
pub fn downscale(image: &ColorImage, max_h: usize) -> ColorImage {
    let [w, h] = image.size;
    if h <= max_h || h == 0 {
        return image.clone();
    }
    let factor = h.div_ceil(max_h);
    let (nw, nh) = ((w / factor).max(1), (h / factor).max(1));
    let mut pixels = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            for dy in 0..factor {
                for dx in 0..factor {
                    let c = image[((x * factor + dx).min(w - 1), (y * factor + dy).min(h - 1))];
                    for (s, v) in sum.iter_mut().zip(c.to_array()) {
                        *s += v as u32;
                    }
                }
            }
            let n = (factor * factor) as u32;
            pixels.push(Color32::from_rgba_premultiplied(
                (sum[0] / n) as u8,
                (sum[1] / n) as u8,
                (sum[2] / n) as u8,
                (sum[3] / n) as u8,
            ));
        }
    }
    ColorImage::new([nw, nh], pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(image: &ColorImage) -> Option<(usize, usize, usize, usize)> {
        let [w, h] = image.size;
        let mut b: Option<(usize, usize, usize, usize)> = None;
        for y in 0..h {
            for x in 0..w {
                if image[(x, y)].a() > 40 {
                    b = Some(match b {
                        None => (x, y, x, y),
                        Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x), e.max(y)),
                    });
                }
            }
        }
        b
    }

    #[test]
    fn centered_title_is_centered_and_transparent_elsewhere() {
        let image = render_title(&TitleSpec::default(), (640, 360));
        assert_eq!(image.size, [640, 360]);
        let (x0, y0, x1, y1) = bounds(&image).expect("text was drawn");
        let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
        assert!((cx as i32 - 320).abs() < 12, "center x {cx}");
        assert!((cy as i32 - 180).abs() < 12, "center y {cy}");
        assert_eq!(image[(5, 5)].a(), 0);
        // The text is white.
        let mid = image[(cx, cy)];
        assert!(mid.a() == 0 || mid.r() > 200 || mid.r() < 60);
    }

    #[test]
    fn lower_third_sits_low_and_left_with_a_box() {
        let image = render_title(&Template::LowerThird.spec(), (1280, 720));
        let (x0, y0, _, y1) = bounds(&image).expect("drawn");
        assert!(x0 < 1280 / 5, "left {x0}");
        assert!(y0 > 720 / 2 && y1 < 720, "rows {y0}..{y1}");
        // The box is opaque-ish dark, the accent bar purple.
        let bar = image[(x0 + 2, (y0 + y1) / 2)];
        assert!(bar.b() > bar.r() && bar.r() > bar.g(), "{bar:?}");
    }

    #[test]
    fn titles_scale_with_the_frame() {
        let small = bounds(&render_title(&TitleSpec::default(), (640, 360))).unwrap();
        let large = bounds(&render_title(&TitleSpec::default(), (1920, 1080))).unwrap();
        let ratio = (large.2 - large.0) as f32 / (small.2 - small.0) as f32;
        assert!((ratio - 3.0).abs() < 0.3, "ratio {ratio}");
    }

    /// Every symbol the editor interface uses must exist in the bundled
    /// fonts; a missing glyph renders as an empty box.
    #[test]
    fn interface_symbols_are_in_the_fonts() {
        let mut fonts = fonts().lock().unwrap();
        let font = FontId::proportional(12.0);
        let missing: Vec<char> = "·⌘…×−→←⇧◇◆◀▶∞↓↑—°+"
            .chars()
            .filter(|c| !fonts.has_glyph(&font, *c))
            .collect();
        assert!(missing.is_empty(), "missing glyphs: {missing:?}");
    }

    #[test]
    fn color_matte_fills_the_frame() {
        let image = Generated::Color([10, 200, 30]).render((8, 4));
        assert!(image
            .pixels
            .iter()
            .all(|c| *c == Color32::from_rgb(10, 200, 30)));
    }
}
