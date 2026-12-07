//! Video scopes for the Program monitor frame: luma waveform, vectorscope and
//! RGB histogram, computed on the CPU from the preview image.

use egui::{pos2, vec2, Color32, ColorImage, CornerRadius, FontId, Rect, RichText, Sense, Stroke};

use super::Editor;
use crate::theme::pal;

const WAVE_W: usize = 256;
const WAVE_H: usize = 128;
const VECTOR: usize = 160;
const HIST_H: usize = 96;

/// Rec. 709 luma and color difference, 0..1 and -0.5..0.5.
fn ycbcr(c: Color32) -> (f32, f32, f32) {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let cb = (b - y) / 1.8556;
    let cr = (r - y) / 1.5748;
    (y, cb, cr)
}

/// Brightness for a bin hit `count` times, out of `max`.
fn glow(count: u32, max: u32) -> f32 {
    if count == 0 {
        0.0
    } else {
        (0.25 + 0.75 * (count as f32).ln_1p() / (max as f32).ln_1p().max(1.0)).min(1.0)
    }
}

pub struct ScopeImages {
    pub waveform: ColorImage,
    pub vectorscope: ColorImage,
    pub histogram: ColorImage,
}

pub fn compute(image: &ColorImage) -> ScopeImages {
    let [w, h] = image.size;
    let step = ((w * h) / 120_000).max(1);
    let mut wave = vec![0u32; WAVE_W * WAVE_H];
    let mut vector = vec![0u32; VECTOR * VECTOR];
    let mut hist = [[0u32; 256]; 3];
    for (i, c) in image.pixels.iter().enumerate().step_by(step) {
        let x = i % w;
        let (y, cb, cr) = ycbcr(*c);
        let col = x * WAVE_W / w.max(1);
        let row = ((1.0 - y.clamp(0.0, 1.0)) * (WAVE_H - 1) as f32) as usize;
        wave[row * WAVE_W + col] += 1;
        let vx = ((cb + 0.5) * (VECTOR - 1) as f32).clamp(0.0, (VECTOR - 1) as f32) as usize;
        let vy = ((0.5 - cr) * (VECTOR - 1) as f32).clamp(0.0, (VECTOR - 1) as f32) as usize;
        vector[vy * VECTOR + vx] += 1;
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        hist[0][r as usize] += 1;
        hist[1][g as usize] += 1;
        hist[2][b as usize] += 1;
    }

    let wave_max = wave.iter().copied().max().unwrap_or(1);
    let waveform = ColorImage::new(
        [WAVE_W, WAVE_H],
        wave.iter()
            .map(|&n| {
                let v = glow(n, wave_max);
                Color32::from_rgb((v * 120.0) as u8, (v * 255.0) as u8, (v * 140.0) as u8)
            })
            .collect(),
    );
    let vector_max = vector.iter().copied().max().unwrap_or(1);
    let vectorscope = ColorImage::new(
        [VECTOR, VECTOR],
        vector
            .iter()
            .enumerate()
            .map(|(i, &n)| {
                let v = glow(n, vector_max);
                // Tint each point with the hue it represents.
                let (x, y) = ((i % VECTOR) as f32, (i / VECTOR) as f32);
                let cb = x / (VECTOR - 1) as f32 - 0.5;
                let cr = 0.5 - y / (VECTOR - 1) as f32;
                let r = (0.6 + 1.5748 * cr).clamp(0.0, 1.0);
                let b = (0.6 + 1.8556 * cb).clamp(0.0, 1.0);
                let g = (0.6 - 0.1873 * cb - 0.4681 * cr).clamp(0.0, 1.0);
                Color32::from_rgb(
                    (r * v * 255.0) as u8,
                    (g * v * 255.0) as u8,
                    (b * v * 255.0) as u8,
                )
            })
            .collect(),
    );
    let hist_max = hist.iter().flatten().copied().max().unwrap_or(1).max(1);
    let mut pixels = vec![Color32::BLACK; 256 * HIST_H];
    for (channel, bins) in hist.iter().enumerate() {
        for (x, &n) in bins.iter().enumerate() {
            let height = ((n as f32 / hist_max as f32).sqrt() * HIST_H as f32) as usize;
            for y in HIST_H.saturating_sub(height)..HIST_H {
                let px = &mut pixels[y * 256 + x];
                let mut rgb = [px.r(), px.g(), px.b()];
                rgb[channel] = 210;
                *px = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            }
        }
    }
    ScopeImages {
        waveform,
        vectorscope,
        histogram: ColorImage::new([256, HIST_H], pixels),
    }
}

fn scope_frame(ui: &mut egui::Ui, title: &str, texture: &egui::TextureHandle, aspect: f32) -> Rect {
    let p = pal();
    ui.label(RichText::new(title).size(11.0).color(p.muted));
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, w / aspect), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), Color32::from_rgb(8, 10, 12));
    ui.painter().image(
        texture.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    ui.add_space(8.0);
    rect
}

impl Editor {
    pub(super) fn scopes_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let Some(frame) = &self.scope_frame else {
            ui.label(
                RichText::new("Scopes show the Program monitor frame. Add a clip to the timeline.")
                    .size(11.5)
                    .color(p.muted_dim),
            );
            return;
        };
        if self
            .scope_textures
            .as_ref()
            .is_none_or(|(gen, _)| *gen != self.scope_gen)
        {
            let images = compute(frame);
            let ctx = ui.ctx();
            let opts = egui::TextureOptions::LINEAR;
            self.scope_textures = Some((
                self.scope_gen,
                [
                    ctx.load_texture("scope-waveform", images.waveform, opts),
                    ctx.load_texture("scope-vectorscope", images.vectorscope, opts),
                    ctx.load_texture("scope-histogram", images.histogram, opts),
                ],
            ));
        }
        let Some((_, [waveform, vectorscope, histogram])) = &self.scope_textures else {
            return;
        };
        let grid = Stroke::new(1.0, Color32::from_white_alpha(28));
        let label = |ui: &egui::Ui, pos: egui::Pos2, text: &str| {
            ui.painter().text(
                pos,
                egui::Align2::LEFT_CENTER,
                text,
                FontId::monospace(9.0),
                Color32::from_white_alpha(110),
            );
        };

        let rect = scope_frame(ui, "Luma Waveform", waveform, WAVE_W as f32 / WAVE_H as f32);
        for (k, text) in [
            (0.0, "100"),
            (0.25, "75"),
            (0.5, "50"),
            (0.75, "25"),
            (1.0, "0"),
        ] {
            let y = rect.top() + rect.height() * k;
            ui.painter()
                .line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], grid);
            label(
                ui,
                pos2(rect.left() + 3.0, (y + 6.0).min(rect.bottom() - 5.0)),
                text,
            );
        }

        let side = ui.available_width().min(220.0);
        ui.label(RichText::new("Vectorscope").size(11.0).color(p.muted));
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::hover());
        let square = Rect::from_center_size(rect.center(), vec2(side, side));
        ui.painter()
            .rect_filled(square, CornerRadius::same(3), Color32::from_rgb(8, 10, 12));
        ui.painter().image(
            vectorscope.id(),
            square,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let c = square.center();
        ui.painter().circle_stroke(c, side * 0.5 * 0.75, grid);
        ui.painter().circle_stroke(c, side * 0.5 * 0.375, grid);
        ui.painter()
            .line_segment([pos2(square.left(), c.y), pos2(square.right(), c.y)], grid);
        ui.painter()
            .line_segment([pos2(c.x, square.top()), pos2(c.x, square.bottom())], grid);
        // Skin tone line (about 123° on a vectorscope).
        let angle = 123f32.to_radians();
        ui.painter().line_segment(
            [c, c + vec2(-angle.cos(), -angle.sin()) * side * 0.48],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(240, 180, 120, 90)),
        );
        ui.add_space(8.0);

        scope_frame(ui, "RGB Histogram", histogram, 256.0 / HIST_H as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_place_pure_colors_where_expected() {
        let mut pixels = vec![Color32::WHITE; 64 * 8];
        pixels[..64 * 4].fill(Color32::BLACK);
        let images = compute(&ColorImage::new([64, 8], pixels));
        // White lands at the top of the waveform, black at the bottom.
        assert!(images.waveform[(0, 0)].g() > 0);
        assert!(images.waveform[(0, WAVE_H - 1)].g() > 0);
        assert_eq!(images.waveform[(0, WAVE_H / 2)].g(), 0);
        // Neutral colors sit in the center of the vectorscope.
        let mid = VECTOR / 2;
        assert!((mid - 2..=mid + 2)
            .any(|x| images.vectorscope[(x, mid)].g() > 0
                || images.vectorscope[(x, mid - 1)].g() > 0));
        // Histogram has bars at 0 and 255.
        assert_ne!(images.histogram[(0, HIST_H - 1)], Color32::BLACK);
        assert_ne!(images.histogram[(255, HIST_H - 1)], Color32::BLACK);
        assert_eq!(images.histogram[(128, HIST_H - 1)], Color32::BLACK);
    }
}
