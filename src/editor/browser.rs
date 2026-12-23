//! The Effects and Markers tabs of the Project panel.

use egui::{
    pos2, vec2, Align, Align2, CornerRadius, FontId, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2,
};

use super::fx::{Effect, EffectKind, Look, Transition, TransitionKind};
use super::{fmt_timecode, Clip, Editor, MarkerColor};
use crate::icons::{self, Icon};
use crate::theme::{self, pal};

/// Something from the Effects browser that can be applied to a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BrowserItem {
    Transition(TransitionKind),
    Effect(EffectKind),
    Look(Look),
    Audio(AudioPreset),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AudioPreset {
    EnhanceVoice,
    NoiseRemoval,
    Normalize,
    FadeInOut,
    MonoFromLeft,
}

impl AudioPreset {
    const ALL: [AudioPreset; 5] = [
        AudioPreset::EnhanceVoice,
        AudioPreset::NoiseRemoval,
        AudioPreset::Normalize,
        AudioPreset::FadeInOut,
        AudioPreset::MonoFromLeft,
    ];

    fn label(self) -> &'static str {
        match self {
            AudioPreset::EnhanceVoice => "Enhance Voice",
            AudioPreset::NoiseRemoval => "Noise Removal",
            AudioPreset::Normalize => "Loudness Normalize (−16 LUFS)",
            AudioPreset::FadeInOut => "Fade In & Out (1 s)",
            AudioPreset::MonoFromLeft => "Mic on Left → Both Sides",
        }
    }
}

impl BrowserItem {
    fn label(self) -> &'static str {
        match self {
            BrowserItem::Transition(k) => k.label(),
            BrowserItem::Effect(k) => k.label(),
            BrowserItem::Look(l) => l.label(),
            BrowserItem::Audio(a) => a.label(),
        }
    }

    fn icon(self) -> Icon {
        match self {
            BrowserItem::Transition(_) => Icon::Film,
            BrowserItem::Effect(_) => Icon::Sliders,
            BrowserItem::Look(_) => Icon::Image,
            BrowserItem::Audio(_) => Icon::Speaker,
        }
    }

    /// Applies the item to `clip`. `at_end` picks the clip edge for
    /// transitions. Returns a short description for the status line.
    pub(super) fn apply(self, clip: &mut Clip, at_end: bool) -> String {
        match self {
            BrowserItem::Transition(kind) => {
                let transition = Some(Transition {
                    duration: Transition::DEFAULT_DURATION
                        .min(clip.len() as f32 * 0.5)
                        .max(0.1),
                    ..Transition::new(kind)
                });
                if at_end {
                    clip.transition_out = transition;
                    format!("{} added at the end of the clip", kind.label())
                } else {
                    clip.transition_in = transition;
                    format!("{} added at the start of the clip", kind.label())
                }
            }
            BrowserItem::Effect(kind) => {
                clip.vfx.effects.push(Effect::new(kind));
                format!("{} applied", kind.label())
            }
            BrowserItem::Look(look) => {
                clip.vfx.color.look = look;
                clip.vfx.color.look_amount = 100.0;
                format!("{} look applied", look.label())
            }
            BrowserItem::Audio(preset) => {
                match preset {
                    AudioPreset::EnhanceVoice => clip.afx.enhance_voice(),
                    AudioPreset::NoiseRemoval => clip.afx.denoise = clip.afx.denoise.max(50.0),
                    AudioPreset::Normalize => clip.afx.normalize = true,
                    AudioPreset::FadeInOut => {
                        let d = (clip.len() as f32 * 0.3).min(1.0);
                        clip.afx.fade_in = d;
                        clip.afx.fade_out = d;
                    }
                    AudioPreset::MonoFromLeft => {
                        clip.afx.channels = super::fx::Channels::LeftToBoth
                    }
                }
                format!("{} applied", preset.label())
            }
        }
    }
}

fn matches(query: &str, text: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(&query.to_lowercase())
}

fn group_header(ui: &mut egui::Ui, id: &str, title: &str, count: usize, force_open: bool) -> bool {
    let p = pal();
    let key = ui.scope_id().with(("browser-group", id));
    let mut open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(true) || force_open;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(3),
        if resp.hovered() {
            p.surface_hover
        } else {
            p.panel_header
        },
    );
    super::disclosure(
        ui.painter(),
        pos2(rect.left() + 11.0, rect.center().y),
        open,
        p.text_soft,
    );
    ui.painter().text(
        pos2(rect.left() + 21.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::new(11.0, theme::bold()),
        p.text_soft,
    );
    ui.painter().text(
        pos2(rect.right() - 8.0, rect.center().y),
        Align2::RIGHT_CENTER,
        count.to_string(),
        FontId::monospace(10.0),
        p.muted_dim,
    );
    if resp.clicked() && !force_open {
        open = !open;
        ui.data_mut(|d| d.insert_temp(key, open));
    }
    open
}

impl Editor {
    pub(super) fn effects_browser(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let search_id = ui.scope_id().with("effects-search");
        let mut query: String = ui.data(|d| d.get_temp(search_id)).unwrap_or_default();
        ui.add(
            egui::TextEdit::singleline(&mut query)
                .hint_text("Search effects and transitions")
                .desired_width(f32::INFINITY),
        );
        ui.data_mut(|d| d.insert_temp(search_id, query.clone()));
        ui.add_space(4.0);
        let selected = self.selected.and_then(|id| self.index_of(id));
        ui.label(
            RichText::new(if selected.is_some() {
                "Click to apply to the selected clip, or drag onto any clip."
            } else {
                "Drag onto a clip, or select a clip and click."
            })
            .size(10.5)
            .color(p.muted_dim),
        );
        ui.add_space(4.0);

        let searching = !query.is_empty();
        let groups: Vec<(&str, &str, Vec<BrowserItem>)> = vec![
            (
                "transitions",
                "Video Transitions",
                TransitionKind::ALL
                    .iter()
                    .map(|k| BrowserItem::Transition(*k))
                    .collect(),
            ),
            (
                "effects",
                "Video Effects",
                EffectKind::ALL
                    .iter()
                    .map(|k| BrowserItem::Effect(*k))
                    .collect(),
            ),
            (
                "looks",
                "Color Looks",
                Look::ALL
                    .iter()
                    .filter(|l| **l != Look::None)
                    .map(|l| BrowserItem::Look(*l))
                    .collect(),
            ),
            (
                "audio",
                "Audio",
                AudioPreset::ALL
                    .iter()
                    .map(|a| BrowserItem::Audio(*a))
                    .collect(),
            ),
        ];

        let mut apply: Option<BrowserItem> = None;
        egui::ScrollArea::vertical()
            .id_salt("effects_browser_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (id, title, items) in groups {
                    let items: Vec<BrowserItem> = items
                        .into_iter()
                        .filter(|item| matches(&query, item.label()))
                        .collect();
                    if items.is_empty() {
                        continue;
                    }
                    if !group_header(ui, id, title, items.len(), searching) {
                        continue;
                    }
                    for item in items {
                        let row_id = ui.scope_id().with(("browser-item", item.label(), id));
                        let response = ui
                            .dnd_drag_source(row_id, item, |ui| {
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 24.0),
                                    Sense::hover(),
                                );
                                let hovered = ui.rect_contains_pointer(rect);
                                if hovered {
                                    ui.painter().rect(
                                        rect,
                                        CornerRadius::same(3),
                                        p.surface_elevated,
                                        Stroke::new(1.0, p.border_hi),
                                        StrokeKind::Inside,
                                    );
                                }
                                icons::paint(
                                    ui.painter(),
                                    Rect::from_center_size(
                                        pos2(rect.left() + 14.0, rect.center().y),
                                        Vec2::splat(12.0),
                                    ),
                                    item.icon(),
                                    p.muted,
                                );
                                ui.painter().text(
                                    pos2(rect.left() + 28.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    item.label(),
                                    FontId::proportional(11.5),
                                    p.text_soft,
                                );
                            })
                            .response;
                        // The drag source senses drags only: clicks need a
                        // widget of their own on top of it.
                        let click =
                            ui.interact(response.rect, row_id.with("click"), Sense::click());
                        if click.clicked() {
                            apply = Some(item);
                        }
                    }
                    ui.add_space(4.0);
                }
            });

        if let Some(item) = apply {
            match selected {
                Some(index) => {
                    let at_end = {
                        let c = &self.clips[index];
                        self.playhead > c.timeline_start + c.len() / 2.0
                    };
                    self.apply_browser_item(index, item, at_end);
                }
                None => self.notice = Some("Select a clip on the timeline first.".into()),
            }
        }
    }

    pub(super) fn apply_browser_item(&mut self, index: usize, item: BrowserItem, at_end: bool) {
        if self.clip_locked(&self.clips[index]) {
            self.notice = Some("Unlock the clip's tracks to change it.".into());
            return;
        }
        if matches!(item, BrowserItem::Audio(_)) && !self.clip_has_audio(&self.clips[index]) {
            self.notice = Some("This clip has no sound.".into());
            return;
        }
        self.push_undo();
        let message = item.apply(&mut self.clips[index], at_end);
        self.selected = Some(self.clips[index].id);
        self.notice = Some(message);
        self.after_edit();
    }

    pub(super) fn markers_list(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        ui.horizontal(|ui| {
            if super::inspector::chip(ui, "+ Add at Playhead", false).clicked() {
                self.add_marker();
            }
            if !self.markers.is_empty()
                && super::inspector::chip(ui, "Copy as YouTube Chapters", false)
                    .on_hover_text("Copies \"0:00 Title\" lines for a video description")
                    .clicked()
            {
                ui.ctx().copy_text(self.youtube_chapters());
                self.notice = Some("Chapters copied to the clipboard.".into());
            }
        });
        ui.add_space(6.0);
        if self.markers.is_empty() {
            ui.label(
                RichText::new(
                    "No markers yet. Press M on the timeline to add one at the playhead.",
                )
                .size(11.5)
                .color(p.muted_dim),
            );
            return;
        }
        let mut seek = None;
        let mut remove = None;
        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("markers_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, marker) in self.markers.iter_mut().enumerate() {
                    egui::Frame::new()
                        .fill(p.input_bg)
                        .stroke(Stroke::new(1.0, p.border_soft))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let color = marker.color.color();
                                let (dot, dot_resp) =
                                    ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                ui.painter().circle_filled(dot.center(), 5.5, color);
                                egui::Popup::menu(&dot_resp).show(|ui| {
                                    for c in MarkerColor::ALL {
                                        if ui
                                            .selectable_label(marker.color == c, c.label())
                                            .clicked()
                                        {
                                            marker.color = c;
                                            changed = true;
                                        }
                                    }
                                });
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(fmt_timecode(marker.t))
                                                .font(FontId::monospace(11.0))
                                                .color(p.timecode),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Go to marker")
                                    .clicked()
                                {
                                    seek = Some(marker.t);
                                }
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(RichText::new("×").size(10.0))
                                                .frame(false),
                                        )
                                        .on_hover_text("Delete marker")
                                        .clicked()
                                    {
                                        remove = Some(i);
                                    }
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut marker.name)
                                                .hint_text("Name")
                                                .desired_width(ui.available_width()),
                                        )
                                        .changed();
                                });
                            });
                        });
                    ui.add_space(3.0);
                }
            });
        if let Some(t) = seek {
            self.seek(t);
        }
        if let Some(i) = remove {
            self.markers.remove(i);
            changed = true;
        }
        if changed {
            self.dirty = true;
        }
    }

    /// "0:00 Title" lines; YouTube needs the first chapter at 0:00.
    pub(super) fn youtube_chapters(&self) -> String {
        let stamp = |t: f64| {
            let t = t.max(0.0) as u64;
            let (h, m, s) = (t / 3600, (t / 60) % 60, t % 60);
            if h > 0 {
                format!("{h}:{m:02}:{s:02}")
            } else {
                format!("{m}:{s:02}")
            }
        };
        let mut lines = Vec::new();
        if self.markers.first().is_none_or(|m| m.t >= 1.0) {
            lines.push("0:00 Intro".to_string());
        }
        for (i, marker) in self.markers.iter().enumerate() {
            let name = if marker.name.trim().is_empty() {
                format!("Chapter {}", i + 1)
            } else {
                marker.name.trim().to_string()
            };
            lines.push(format!("{} {name}", stamp(marker.t)));
        }
        lines.join("\n")
    }
}
