//! Simple mode: the preview, a short timeline and one panel that walks
//! through what Scroder does with a recording by itself — the shape of the
//! video, the zooms, cursor and background, cutting the pauses, chapters —
//! and ends with Export. The full editor is one click away in the title bar.

use egui::{pos2, vec2, Margin, Rect, RichText, Ui};

use super::export::ScaleMode;
use super::inspector::chip;
use super::{nle_section, Editor};
use crate::gui::{wide_button, ButtonKind};
use crate::icons::Icon;
use crate::media::AspectRatio;
use crate::theme::{self, pal, GAP};

/// Width of the panel on the right.
const PANEL_W: f32 = 340.0;
const PANEL_MIN: f32 = 280.0;
/// Narrowest the preview gets before the panel narrows.
const CENTER_MIN: f32 = 360.0;

/// The shapes offered, by what they are for.
const SHAPES: [(AspectRatio, &str, &str); 4] = [
    (
        AspectRatio::Auto,
        "As Recorded",
        "The recording's own shape",
    ),
    (
        AspectRatio::Ratio16x9,
        "Wide 16:9",
        "For YouTube and presentations",
    ),
    (
        AspectRatio::Ratio9x16,
        "Tall 9:16",
        "For Shorts, Reels and TikTok, framed around the cursor",
    ),
    (
        AspectRatio::Ratio1x1,
        "Square 1:1",
        "For posts, framed around the cursor",
    ),
];

/// Where Simple mode's panels go in `area`: the preview, the panel and the
/// timeline under both.
pub(super) fn rects(area: Rect) -> (Rect, Rect, Rect) {
    let timeline_h = (area.height() * 0.28).clamp(150.0, 260.0);
    let top = Rect::from_min_max(
        area.min,
        pos2(area.right(), area.bottom() - timeline_h - GAP),
    );
    let timeline = Rect::from_min_max(pos2(area.left(), top.bottom() + GAP), area.max);
    let panel_w = PANEL_W.min(top.width() - CENTER_MIN - GAP).max(PANEL_MIN);
    let panel = Rect::from_min_max(pos2(top.right() - panel_w, top.top()), top.max);
    let center = Rect::from_min_max(top.min, pos2(panel.left() - GAP, top.bottom()));
    (center, panel, timeline)
}

impl Editor {
    /// The clip Simple mode works on: the selected one if it has a picture
    /// from a video, else the one under the playhead, else the first.
    pub(super) fn simple_target(&self) -> Option<usize> {
        let usable = |i: &usize| {
            let clip = &self.clips[*i];
            self.sources.get(clip.source).is_some_and(|s| {
                s.generated.is_none() && s.info.as_ref().is_some_and(|i| i.has_video && !i.is_image)
            })
        };
        let selected = self
            .selected
            .and_then(|id| self.index_of(id))
            .filter(usable);
        let under = (0..self.clips.len()).filter(usable).find(|&i| {
            let c = &self.clips[i];
            self.playhead >= c.timeline_start && self.playhead < c.timeline_end()
        });
        selected
            .or(under)
            .or_else(|| (0..self.clips.len()).find(usable))
    }

    /// Simple mode's panel.
    pub(super) fn simple_panel(&mut self, ui: &mut Ui) {
        let p = pal();
        let avail_w = ui.available_width().max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("simple_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(avail_w);
                egui::Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_max_width((avail_w - 24.0).max(100.0));
                    let Some(index) = self.simple_target() else {
                        ui.label(
                            RichText::new("Add a recording")
                                .size(theme::TEXT_TITLE)
                                .family(theme::bold())
                                .color(p.text),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Make a recording or import a video. Scroder places the zooms, \
                                 smooths the cursor and frames it for you.",
                            )
                            .size(theme::TEXT_BODY)
                            .color(p.muted),
                        );
                        ui.add_space(10.0);
                        if wide_button(ui, Some(Icon::Record), "New Recording", ButtonKind::Primary, 32.0)
                            .clicked()
                        {
                            self.requests.push(super::EditorEvent::NewRecording);
                        }
                        ui.add_space(6.0);
                        if wide_button(ui, Some(Icon::Import), "Import Video…", ButtonKind::Secondary, 32.0)
                            .clicked()
                        {
                            let ctx = ui.ctx().clone();
                            self.import_dialog(&ctx);
                        }
                        return;
                    };

                    // 1. The shape of the video.
                    nle_section(ui, "Shape");
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for (ratio, label, tip) in SHAPES {
                            if chip(ui, label, self.aspect_ratio == ratio).on_hover_text(tip).clicked() {
                                self.set_shape(ratio);
                            }
                        }
                    });
                    ui.add_space(10.0);

                    // 2. Zooms, cursor, background and shortcuts.
                    nle_section(ui, "Screen");
                    self.screen_controls_for(ui, index);
                    ui.add_space(10.0);

                    // 3. Tidying up.
                    nle_section(ui, "Tidy Up");
                    let id = self.clips[index].id;
                    if wide_button(ui, Some(Icon::Scissors), "Cut the Pauses", ButtonKind::Secondary, 28.0)
                        .on_hover_text("Cut silences longer than 0.7 s out of this clip")
                        .clicked()
                    {
                        self.selected = Some(id);
                        self.remove_pauses();
                    }
                    ui.add_space(4.0);
                    if wide_button(ui, Some(Icon::Marker), "Add Chapters", ButtonKind::Secondary, 28.0)
                        .on_hover_text("Add a chapter marker wherever the recording moved to another program")
                        .clicked()
                    {
                        self.markers_from_apps();
                    }
                    ui.add_space(14.0);

                    // 4. Export.
                    let can_export = !self.is_exporting();
                    ui.add_enabled_ui(can_export, |ui| {
                        if wide_button(ui, Some(Icon::Export), "Export Video…", ButtonKind::Primary, 34.0)
                            .clicked()
                        {
                            self.open_export();
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Trimming, titles, captions, color and more are in the Full editor.")
                            .size(theme::TEXT_SMALL)
                            .color(p.muted_dim),
                    );
                });
            });
    }

    /// Gives the sequence another shape. A screen recording then fills it,
    /// with the camera following the cursor.
    pub(super) fn set_shape(&mut self, ratio: AspectRatio) {
        if self.aspect_ratio == ratio {
            return;
        }
        self.aspect_ratio = ratio;
        if ratio != AspectRatio::Auto && self.has_tracked_clips() {
            self.scale_mode = ScaleMode::Fill;
        }
        self.frame_key = None;
        self.dirty = true;
    }
}
