//! Effect Controls: everything about the selected clip — motion, opacity,
//! crop, speed, color, effects, transitions and audio — with keyframes for
//! the animatable values.

use egui::{
    pos2, vec2, Align, Align2, CornerRadius, FontId, Rect, RichText, Sense, Stroke,
    Vec2,
};

use super::fx::{Anim, Channels, Ease, Effect, EffectKind, Look, Transition, TransitionKind};
use super::title::{Generated, Placement, TitleAlign};
use super::{fmt_time, Clip, Editor, MIN_CLIP};
use crate::gui::{button_sized, select_enum, ButtonKind};
use crate::icons::{self, Icon};
use crate::kit;
use crate::theme::{self, pal};

mod screen_panel;

/// The key of the Video / Screen / Audio choice.
fn media_tab_key() -> egui::Id {
    egui::Id::NULL.with("inspector-media-tab")
}

/// Opens the Screen tab of Effect Controls.
pub(super) fn show_screen_tab(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(media_tab_key(), 2usize));
}

/// Whether the Screen tab of Effect Controls is showing.
pub(super) fn screen_tab_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<usize>(media_tab_key())) == Some(2)
}

/// What an Effect Controls row asks the editor to do besides editing.
#[derive(Default)]
struct Requests {
    /// Move the playhead to this many seconds into the clip.
    seek: Option<f64>,
    split: bool,
    duplicate: bool,
    delete: bool,
    ripple_delete: bool,
}

/// Width of a single value field, and of each field in a pair.
const FIELD_W: f32 = 104.0;
const PAIR_W: f32 = 76.0;
/// The slot at the right of a row for its keyframe or reset button.
const SLOT_W: f32 = 20.0;

/// A section header that remembers whether it is open. Returns whether the
/// body should be shown and whether its reset button was clicked.
fn section(
    ui: &mut egui::Ui,
    id: &str,
    title: &str,
    default_open: bool,
    highlight: bool,
) -> (bool, bool) {
    let p = pal();
    let key = ui.scope_id().with(("fx-section", id));
    let mut open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(default_open);
    ui.add_space(2.0);
    let (rect, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), theme::CONTROL_H), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme::RADIUS), p.surface_elevated);
    }
    super::disclosure(
        ui.painter(),
        pos2(rect.left() + 8.0, rect.center().y),
        open,
        p.muted,
    );
    let galley = ui.painter().layout_no_wrap(
        title.to_string(),
        FontId::new(theme::TEXT_BODY, theme::bold()),
        p.text,
    );
    let text_pos = pos2(rect.left() + 20.0, rect.center().y - galley.size().y / 2.0);
    let text_right = text_pos.x + galley.size().x;
    ui.painter().galley(text_pos, galley, p.text);
    if highlight {
        // Something in this section differs from its default.
        ui.painter()
            .circle_filled(pos2(text_right + 8.0, rect.center().y), 2.5, p.muted);
    }
    let reset_rect = Rect::from_center_size(
        pos2(rect.right() - SLOT_W / 2.0, rect.center().y),
        Vec2::splat(SLOT_W),
    );
    let mut reset_clicked = false;
    if hovered && highlight {
        let reset = ui.interact(reset_rect, key.with("reset"), Sense::click());
        icons::paint(
            ui.painter(),
            reset_rect.shrink(3.0),
            Icon::Refresh,
            if reset.hovered() { p.text } else { p.muted },
        );
        reset_clicked = reset.on_hover_text(format!("Reset {title}")).clicked();
    }
    if resp.clicked() && !reset_clicked {
        open = !open;
        ui.data_mut(|d| d.insert_temp(key, open));
    }
    (open, reset_clicked)
}

/// A small heading inside a section, such as "Basic Correction".
fn label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(
        RichText::new(text)
            .size(theme::TEXT_SMALL)
            .family(theme::bold())
            .color(pal().muted),
    );
}

/// A left-aligned row label of the standard width.
fn field_label(ui: &mut egui::Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(92.0, theme::CONTROL_H - 4.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(theme::TEXT_BODY),
        pal().muted,
    );
}

/// What a property row reports besides what its fields returned.
struct Row {
    /// The pointer is over the row.
    hovered: bool,
    /// Where the keyframe or reset button goes.
    slot: Rect,
    /// The row's name, which resets the value when double-clicked.
    label: egui::Response,
}

/// One property row: its name on the left and `fields` on the right (laid
/// out right to left), leaving a slot at the far right for a keyframe or
/// reset button. `strong` brightens the name of a changed value.
fn prop_row<R>(
    ui: &mut egui::Ui,
    text: &str,
    strong: bool,
    fields: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, Row) {
    let p = pal();
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), theme::CONTROL_H), Sense::hover());
    let slot = Rect::from_min_size(
        pos2(rect.right() - SLOT_W, rect.top()),
        vec2(SLOT_W, rect.height()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(
                rect.min,
                pos2(slot.left() - theme::GAP, rect.bottom()),
            ))
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = theme::GAP;
    let out = fields(&mut child);
    let label_rect = Rect::from_min_max(
        rect.min,
        pos2((child.min_rect().left() - 8.0).max(rect.left()), rect.bottom()),
    );
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let label = ui.interact(label_rect, id, Sense::click());
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        FontId::proportional(theme::TEXT_BODY),
        p.text,
    );
    ui.painter().with_clip_rect(label_rect).galley(
        pos2(label_rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        if strong { p.text } else { p.muted },
    );
    let hovered = ui.rect_contains_pointer(rect);
    (out, Row { hovered, slot, label })
}

/// A reset button in a row's slot, shown while the row is hovered and its
/// value differs from the default.
fn reset_slot(ui: &mut egui::Ui, row: &Row, modified: bool, what: &str) -> bool {
    if !(row.hovered && modified) {
        return false;
    }
    let p = pal();
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let resp = ui.interact(row.slot, id, Sense::click());
    icons::paint(
        ui.painter(),
        Rect::from_center_size(row.slot.center(), Vec2::splat(13.0)),
        Icon::Refresh,
        if resp.hovered() { p.text } else { p.muted },
    );
    resp.on_hover_text(format!("Reset {what}")).clicked()
}

/// A number that can be dragged or typed, with a reset button on hover;
/// double-click the name to reset it too.
fn slider_row(
    ui: &mut egui::Ui,
    text: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    suffix: &str,
    decimals: usize,
) -> bool {
    let modified = (*value - default).abs() > 1e-4;
    let speed = (((range.end() - range.start()) / 300.0) as f64).max(0.001);
    let (mut changed, row) = prop_row(ui, text, modified, |ui| {
        kit::value_field(ui, "", value, speed, range, suffix, decimals, FIELD_W).changed()
    });
    let reset = reset_slot(ui, &row, modified, text);
    if reset || row.label.on_hover_text("Double-click to reset").double_clicked() {
        *value = default;
        changed = true;
    }
    changed
}

/// Two numbers on one row, such as Left and Right.
#[allow(clippy::too_many_arguments)]
fn pair_row(
    ui: &mut egui::Ui,
    text: &str,
    a: (&str, &mut f32),
    b: (&str, &mut f32),
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    suffix: &str,
    decimals: usize,
) -> bool {
    let modified = (*a.1 - default).abs() > 1e-4 || (*b.1 - default).abs() > 1e-4;
    let speed = (((range.end() - range.start()) / 300.0) as f64).max(0.001);
    let (mut changed, row) = prop_row(ui, text, modified, |ui| {
        let second = kit::value_field(ui, b.0, &mut *b.1, speed, range.clone(), suffix, decimals, PAIR_W);
        let first = kit::value_field(ui, a.0, &mut *a.1, speed, range, suffix, decimals, PAIR_W);
        first.changed() || second.changed()
    });
    if reset_slot(ui, &row, modified, text) {
        *a.1 = default;
        *b.1 = default;
        changed = true;
    }
    changed
}

/// One animatable parameter: its value and, at the right, the keyframe
/// button (a stopwatch on hover until the value is animated, then a
/// diamond whose right-click menu moves between keyframes).
#[allow(clippy::too_many_arguments)]
fn anim_row(
    ui: &mut egui::Ui,
    text: &str,
    anim: &mut Anim,
    local: Option<f32>,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
    suffix: &str,
    requests: &mut Requests,
) -> bool {
    anim_fields(ui, text, &mut [("", anim)], local, range, speed, suffix, requests)
}

/// Two parameters animated together on one row, such as Position X and Y.
#[allow(clippy::too_many_arguments)]
fn anim_pair_row(
    ui: &mut egui::Ui,
    text: &str,
    a: (&str, &mut Anim),
    b: (&str, &mut Anim),
    local: Option<f32>,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
    suffix: &str,
    requests: &mut Requests,
) -> bool {
    anim_fields(ui, text, &mut [a, b], local, range, speed, suffix, requests)
}

#[allow(clippy::too_many_arguments)]
fn anim_fields(
    ui: &mut egui::Ui,
    text: &str,
    anims: &mut [(&str, &mut Anim)],
    local: Option<f32>,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
    suffix: &str,
    requests: &mut Requests,
) -> bool {
    let t = local.unwrap_or(0.0);
    let width = if anims.len() > 1 { PAIR_W } else { FIELD_W };
    let animated = anims.iter().any(|(_, a)| a.animated());
    let (mut changed, row) = prop_row(ui, text, animated, |ui| {
        let mut changed = false;
        // Right to left: the last field first.
        for (prefix, anim) in anims.iter_mut().rev() {
            let mut value = anim.at(t as f64);
            let before = value;
            kit::value_field(ui, prefix, &mut value, speed, range.clone(), suffix, 1, width);
            if (value - before).abs() > 1e-6 {
                anim.set_at(t, value);
                changed = true;
            }
        }
        changed
    });
    changed |= key_slot(ui, &row, anims, local, requests);
    changed
}

/// The keyframe button of an animatable row.
fn key_slot(
    ui: &mut egui::Ui,
    row: &Row,
    anims: &mut [(&str, &mut Anim)],
    local: Option<f32>,
    requests: &mut Requests,
) -> bool {
    let p = pal();
    let t = local.unwrap_or(0.0);
    let animated = anims.iter().any(|(_, a)| a.animated());
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let resp = ui.interact(row.slot, id, Sense::click());
    let hovered = resp.hovered();
    let mut changed = false;
    if !animated {
        if row.hovered {
            icons::paint(
                ui.painter(),
                Rect::from_center_size(row.slot.center(), Vec2::splat(14.0)),
                Icon::Stopwatch,
                if hovered { p.text } else { p.muted },
            );
            let resp = resp.on_hover_text("Animate: add a keyframe at the playhead");
            if resp.clicked() {
                for (_, anim) in anims.iter_mut() {
                    let value = anim.at(t as f64);
                    anim.set_key(t, value);
                }
                changed = true;
            }
        }
        return changed;
    }

    let on_key = anims.iter().any(|(_, a)| a.key_near(t).is_some());
    let c = row.slot.center();
    let r = 5.0;
    let points = vec![
        c + vec2(0.0, -r),
        c + vec2(r, 0.0),
        c + vec2(0.0, r),
        c + vec2(-r, 0.0),
    ];
    let color = if hovered { p.text } else { p.text_soft };
    if on_key {
        ui.painter()
            .add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    } else {
        ui.painter()
            .add(egui::Shape::closed_line(points, Stroke::new(1.5, color)));
    }
    let tip = if local.is_none() {
        "Move the playhead over the clip to set keyframes · right-click for more"
    } else if on_key {
        "Remove keyframe · right-click for more"
    } else {
        "Add keyframe · right-click for more"
    };
    let resp = resp.on_hover_text(tip);
    if resp.clicked() && local.is_some() {
        for (_, anim) in anims.iter_mut() {
            if on_key {
                anim.remove_key_near(t);
            } else {
                let value = anim.at(t as f64);
                anim.set_key(t, value);
            }
        }
        changed = true;
    }
    let prev = anims
        .iter()
        .filter_map(|(_, a)| a.keys.iter().rev().find(|k| k.t < t - 1e-3).map(|k| k.t))
        .reduce(f32::max);
    let next = anims
        .iter()
        .filter_map(|(_, a)| a.keys.iter().find(|k| k.t > t + 1e-3).map(|k| k.t))
        .reduce(f32::min);
    resp.context_menu(|ui| {
        if ui
            .add_enabled(prev.is_some(), egui::Button::new("Previous Keyframe"))
            .clicked()
        {
            requests.seek = prev.map(f64::from);
            ui.close();
        }
        if ui
            .add_enabled(next.is_some(), egui::Button::new("Next Keyframe"))
            .clicked()
        {
            requests.seek = next.map(f64::from);
            ui.close();
        }
        let current = anims
            .iter()
            .find_map(|(_, a)| a.key_near(t).map(|i| a.keys[i].ease));
        if let Some(current) = current {
            ui.separator();
            ui.label(
                RichText::new("Interpolation to next keyframe")
                    .size(theme::TEXT_SMALL)
                    .color(p.muted),
            );
            for ease in Ease::ALL {
                if ui.radio(current == ease, ease.label()).clicked() {
                    for (_, anim) in anims.iter_mut() {
                        if let Some(i) = anim.key_near(t) {
                            anim.keys[i].ease = ease;
                        }
                    }
                    changed = true;
                    ui.close();
                }
            }
        }
        ui.separator();
        if ui.button("Stop Animating").clicked() {
            for (_, anim) in anims.iter_mut() {
                anim.value = anim.at(t as f64);
                anim.keys.clear();
            }
            changed = true;
            ui.close();
        }
    });
    changed
}

fn small_button(ui: &mut egui::Ui, text: &str, tip: &str) -> egui::Response {
    let p = pal();
    ui.add(
        egui::Button::new(RichText::new(text).size(theme::TEXT_SMALL).color(p.text_soft))
            .fill(p.surface_elevated)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .min_size(vec2(22.0, 22.0)),
    )
    .on_hover_text(tip)
}

/// A color picker that only writes back real edits: egui's picker converts
/// through floating point, which can nudge a stored color by one step on
/// every frame.
fn color_button(ui: &mut egui::Ui, color: &mut [u8; 4]) -> bool {
    let mut edited = *color;
    let changed = ui
        .color_edit_button_srgba_unmultiplied(&mut edited)
        .changed();
    if changed {
        *color = edited;
    }
    changed
}

fn color_button_rgb(ui: &mut egui::Ui, color: &mut [u8; 3]) -> bool {
    let mut edited = *color;
    let changed = ui.color_edit_button_srgb(&mut edited).changed();
    if changed {
        *color = edited;
    }
    changed
}

/// A variable-width chip button; `active` marks a toggle that is on.
pub(super) fn chip(ui: &mut egui::Ui, text: &str, active: bool) -> egui::Response {
    let p = pal();
    let font = FontId::proportional(theme::TEXT_SMALL);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), p.text);
    let size = vec2(galley.size().x + 18.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered() && ui.is_enabled();
    let fill = match (active, hovered) {
        (true, true) => p.accent_soft,
        (true, false) => p.accent_tint,
        (false, true) => p.surface_hover,
        (false, false) => p.surface_elevated,
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(theme::RADIUS), fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        font,
        if active { p.accent_hi } else { p.text_soft },
    );
    kit::focus_ring(ui, &resp, rect);
    resp
}

fn seconds_row(ui: &mut egui::Ui, text: &str, value: &mut f32, max: f32) -> bool {
    slider_row(ui, text, value, 0.0..=max.max(0.0), 0.0, " s", 2)
}

fn transition_row(
    ui: &mut egui::Ui,
    id: &str,
    text: &str,
    slot: &mut Option<Transition>,
    max: f32,
) -> bool {
    let p = pal();
    let mut changed = false;
    ui.label(RichText::new(text).size(11.5).color(p.muted));
    let current = slot.map(|t| t.kind.label()).unwrap_or("None");
    let mut choice: Option<TransitionKind> = slot.map(|t| t.kind);
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .selected_text(RichText::new(current).size(11.5))
        .height(320.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut choice, None, "None");
            let mut category = "";
            for kind in TransitionKind::ALL {
                if kind.category() != category {
                    category = kind.category();
                    ui.label(RichText::new(category).size(10.5).color(p.muted_dim));
                }
                ui.selectable_value(&mut choice, Some(kind), kind.label());
            }
        });
    if choice != slot.map(|t| t.kind) {
        *slot = choice.map(|kind| Transition {
            kind,
            duration: slot
                .map(|t| t.duration)
                .unwrap_or(Transition::DEFAULT_DURATION)
                .min(max.max(0.1)),
        });
        changed = true;
    }
    if let Some(t) = slot {
        let mut d = t.duration;
        if seconds_row(ui, "Duration", &mut d, max.max(0.1)) {
            t.duration = d.max(0.04);
            changed = true;
        }
    }
    ui.add_space(4.0);
    changed
}

impl Editor {
    /// The Effect Controls for clip `index`.
    pub(super) fn effect_controls(&mut self, ui: &mut egui::Ui, index: usize) {
        let p = pal();
        let mut clip = self.clips[index].clone();
        let Some(source) = self.sources.get(clip.source) else {
            return;
        };
        let info = source.info.clone();
        let is_image = info.as_ref().is_some_and(|i| i.is_image);
        let has_audio = info.as_ref().is_some_and(|i| i.has_audio);
        let has_video = info.as_ref().is_none_or(|i| i.has_video);
        let source_len = info.as_ref().map(|i| i.duration).unwrap_or(clip.end);
        let name = source.name.clone();
        let locked = self.clip_locked(&clip);
        let local = {
            let t = self.playhead - clip.timeline_start;
            (t >= -1e-6 && t <= clip.len() + 1e-6).then_some(t as f32)
        };
        let mut req = Requests::default();

        // Header: the clip's color, name, length and tracks.
        let tracks = match (has_video, has_audio) {
            (true, true) => format!("V{} · A{}", clip.v_track + 1, clip.a_track + 1),
            (true, false) => format!("V{}", clip.v_track + 1),
            _ => format!("A{}", clip.a_track + 1),
        };
        {
            let (row, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), theme::CONTROL_H), Sense::hover());
            let painter = ui.painter();
            let swatch = Rect::from_center_size(pos2(row.left() + 5.0, row.center().y), Vec2::splat(10.0));
            painter.rect_filled(
                swatch,
                CornerRadius::same(2),
                if has_video { p.clip_video } else { p.clip_audio },
            );
            let length = painter.layout_no_wrap(
                fmt_time(clip.len(), true),
                FontId::monospace(theme::TEXT_SMALL),
                p.muted,
            );
            let length_x = row.right() - length.size().x;
            painter.galley(pos2(length_x, row.center().y - length.size().y / 2.0), length, p.muted);
            let name_left = swatch.right() + 8.0;
            let title = painter.layout(
                name.clone(),
                FontId::new(theme::TEXT_TITLE, theme::bold()),
                p.text,
                f32::INFINITY,
            );
            painter.with_clip_rect(Rect::from_min_max(
                pos2(name_left, row.top()),
                pos2(length_x - 10.0, row.bottom()),
            ))
            .galley(pos2(name_left, row.center().y - title.size().y / 2.0), title, p.text);
        }
        ui.label(RichText::new(tracks).size(theme::TEXT_SMALL).color(p.muted));
        if locked {
            ui.label(
                RichText::new(format!(
                    "Track V{} / A{} is locked.",
                    clip.v_track + 1,
                    clip.a_track + 1
                ))
                .size(11.0)
                .color(p.caution),
            );
        }
        ui.add_space(6.0);

        if self.sources[clip.source].generated.is_some() {
            self.generated_controls(ui, clip.source);
            ui.add_space(6.0);
        }

        // Video, Screen and Audio tabs (0, 2 and 1) for what the clip has.
        let tab_key = media_tab_key();
        let mut tab: usize = ui.data(|d| d.get_temp(tab_key)).unwrap_or(0);
        let screen_capable =
            has_video && !is_image && self.sources[clip.source].generated.is_none();
        let mut tabs: Vec<(usize, &str)> = Vec::new();
        if has_video {
            tabs.push((0, "Video"));
        }
        if screen_capable {
            tabs.push((2, "Screen"));
        }
        if has_audio {
            tabs.push((1, "Audio"));
        }
        if !tabs.iter().any(|t| t.0 == tab) {
            tab = tabs.first().map(|t| t.0).unwrap_or(0);
        }
        if tabs.len() > 1 {
            ui.add_space(4.0);
            let labels: Vec<&str> = tabs.iter().map(|t| t.1).collect();
            let mut shown = tabs.iter().position(|t| t.0 == tab).unwrap_or(0);
            if kit::tab_strip(ui, "inspector-media", &mut shown, &labels) {
                tab = tabs[shown].0;
                ui.data_mut(|d| d.insert_temp(tab_key, tab));
            }
        }
        let screen_view = screen_capable && tab == 2;
        let video_view = has_video && tab == 0;
        let audio_view = has_audio && tab == 1;
        // Timing belongs to the whole clip: shown with the picture, or with
        // the sound when there is no picture.
        let timing_view = video_view || !has_video;
        ui.add_space(4.0);
        if screen_view {
            ui.add_enabled_ui(!locked, |ui| {
                if let Some(t) = self.screen_controls(ui, &mut clip) {
                    req.seek = Some(t - clip.timeline_start);
                }
            });
        }

        ui.add_enabled_ui(!locked, |ui| {
            if video_view {
                let (_, _) = prop_row(ui, "Show picture", !clip.video_on, |ui| {
                    kit::switch(ui, &mut clip.video_on, "Show this clip's picture")
                });
            }
            if audio_view && has_video {
                let (_, _) = prop_row(ui, "Play sound", !clip.audio_on, |ui| {
                    kit::switch(ui, &mut clip.audio_on, "Play this clip's sound")
                });
            }

            // Placement ------------------------------------------------------
            let (open, _) = if timing_view {
                section(ui, "placement", "Placement", false, false)
            } else {
                (false, false)
            };
            if open {
                let mut ts = clip.timeline_start;
                prop_row(ui, "Start", false, |ui| {
                    kit::value_field(ui, "", &mut ts, 0.05, 0.0..=86_400.0, " s", 2, FIELD_W)
                });
                if (ts - clip.timeline_start).abs() > 1e-4 {
                    clip.timeline_start = ts.max(0.0);
                }
                if has_video {
                    ui.horizontal_wrapped(|ui| {
                        field_label(ui, "Video Track");
                        for v in 0..self.video_tracks.len() {
                            if super::pill_choice(ui, &format!("V{}", v + 1), clip.v_track == v, p.accent).clicked()
                                && !self.is_video_track_locked(v)
                            {
                                clip.v_track = v;
                            }
                        }
                    });
                }
                if has_audio {
                    ui.horizontal_wrapped(|ui| {
                        field_label(ui, "Audio Track");
                        for a in 0..self.audio_tracks.len() {
                            if super::pill_choice(ui, &format!("A{}", a + 1), clip.a_track == a, p.clip_audio_head)
                                .clicked()
                                && !self.is_audio_track_locked(a)
                            {
                                clip.a_track = a;
                            }
                        }
                    });
                }
                ui.add_space(6.0);
            }

            // Motion ---------------------------------------------------------
            if video_view {
            let moved = clip.vfx.has_motion();
            let (open, reset) = section(ui, "motion", "Motion", true, moved);
            if reset {
                clip.vfx.scale = Anim::new(100.0);
                clip.vfx.pos_x = Anim::new(0.0);
                clip.vfx.pos_y = Anim::new(0.0);
                clip.vfx.rotation = Anim::new(0.0);
                clip.vfx.flip_h = false;
                clip.vfx.flip_v = false;
            }
            if open {
                let (w, h) = self.project_size();
                let reach = (w.max(h) as f32) * 2.0;
                anim_pair_row(
                    ui,
                    "Position",
                    ("X", &mut clip.vfx.pos_x),
                    ("Y", &mut clip.vfx.pos_y),
                    local,
                    -reach..=reach,
                    1.0,
                    "",
                    &mut req,
                );
                anim_row(ui, "Scale", &mut clip.vfx.scale, local, 1.0..=1000.0, 0.5, "%", &mut req);
                anim_row(ui, "Rotation", &mut clip.vfx.rotation, local, -3600.0..=3600.0, 0.5, "°", &mut req);
                ui.horizontal(|ui| {
                    if chip(ui, "Flip H", clip.vfx.flip_h).clicked() {
                        clip.vfx.flip_h = !clip.vfx.flip_h;
                    }
                    if chip(ui, "Flip V", clip.vfx.flip_v).clicked() {
                        clip.vfx.flip_v = !clip.vfx.flip_v;
                    }
                    if chip(ui, "Fill Frame", false)
                        .on_hover_text("Scale the clip until it covers the whole frame")
                        .clicked()
                    {
                        if let Some(info) = &info {
                            let (sw, sh) = (info.width.max(2) as f32, info.height.max(2) as f32);
                            let fit = (w as f32 / sw).min(h as f32 / sh);
                            let fill = (w as f32 / sw).max(h as f32 / sh);
                            clip.vfx.scale = Anim::new((fill / fit * 100.0).ceil());
                            clip.vfx.pos_x = Anim::new(0.0);
                            clip.vfx.pos_y = Anim::new(0.0);
                        }
                    }
                });
                ui.add_space(6.0);
            }

            // Opacity & fades -------------------------------------------------
            let faded = clip.vfx.opacity.animated()
                || clip.vfx.opacity.value < 99.99
                || clip.vfx.fade_in > 0.0
                || clip.vfx.fade_out > 0.0;
            let (open, reset) = section(ui, "opacity", "Opacity & Fades", true, faded);
            if reset {
                clip.vfx.opacity = Anim::new(100.0);
                clip.vfx.fade_in = 0.0;
                clip.vfx.fade_out = 0.0;
            }
            if open {
                anim_row(ui, "Opacity", &mut clip.vfx.opacity, local, 0.0..=100.0, 0.5, "%", &mut req);
                let max = clip.len() as f32;
                pair_row(
                    ui,
                    "Fade in · out",
                    ("In", &mut clip.vfx.fade_in),
                    ("Out", &mut clip.vfx.fade_out),
                    0.0..=max.max(0.0),
                    0.0,
                    " s",
                    1,
                );
                ui.add_space(6.0);
            }

            // Crop -------------------------------------------------------------
            let cropped = clip.vfx.crop.iter().any(|c| *c > 0.0);
            let (open, reset) = section(ui, "crop", "Crop", false, cropped);
            if reset {
                clip.vfx.crop = [0.0; 4];
            }
            if open {
                let [left, top, right, bottom] = &mut clip.vfx.crop;
                pair_row(ui, "Left · Right", ("L", left), ("R", right), 0.0..=90.0, 0.0, "%", 0);
                pair_row(ui, "Top · Bottom", ("T", top), ("B", bottom), 0.0..=90.0, 0.0, "%", 0);
                ui.add_space(6.0);
            }

            }

            // Speed --------------------------------------------------------------
            if !timing_view {
            } else if !is_image {
                let changed_speed = (clip.speed - 1.0).abs() > 1e-6;
                let (open, reset) = section(ui, "speed", "Speed & Duration", false, changed_speed);
                if reset {
                    clip.speed = 1.0;
                }
                if open {
                    let mut percent = (clip.speed * 100.0) as f32;
                    slider_row(ui, "Speed", &mut percent, 5.0..=2000.0, 100.0, "%", 0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for preset in [25.0f32, 50.0, 100.0, 150.0, 200.0, 400.0] {
                            if chip(ui, &format!("{preset:.0}%"), (percent - preset).abs() < 0.5).clicked() {
                                percent = preset;
                            }
                        }
                    });
                    clip.speed = (percent as f64 / 100.0).clamp(0.05, 20.0);
                    ui.add_space(2.0);
                    super::prop_row(ui, "Duration", &fmt_time(clip.len(), true));
                    ui.label(
                        RichText::new("Later clips on the track move to make room.")
                            .size(10.5)
                            .color(p.muted_dim),
                    );
                    ui.add_space(6.0);
                }
            } else {
                let (open, _) = section(ui, "duration", "Duration", true, false);
                if open {
                    let mut dur = clip.len();
                    prop_row(ui, "Duration", false, |ui| {
                        kit::value_field(ui, "", &mut dur, 0.1, MIN_CLIP..=3600.0, " s", 2, FIELD_W)
                    });
                    if (dur - clip.len()).abs() > 1e-4 {
                        clip.start = 0.0;
                        clip.end = dur;
                    }
                    ui.add_space(6.0);
                }
            }
            if timing_view && !is_image {
                let (open, _) = section(ui, "trim", "Source In / Out", false, false);
                if open {
                    let (start_max, end_min) = (clip.end - MIN_CLIP, clip.start + MIN_CLIP);
                    prop_row(ui, "In · Out", false, |ui| {
                        kit::value_field(ui, "Out", &mut clip.end, 0.05, end_min..=source_len, " s", 2, PAIR_W);
                        kit::value_field(ui, "In", &mut clip.start, 0.05, 0.0..=start_max, " s", 2, PAIR_W);
                    });
                    ui.add_space(6.0);
                }
            }

            // Color ----------------------------------------------------------------
            if video_view {
            let graded = !clip.vfx.color.is_neutral() || clip.vfx.color.lut.is_some();
            let (open, reset) = section(ui, "color", "Color", false, graded);
            if reset {
                clip.vfx.color = Default::default();
            }
            if open {
                let c = &mut clip.vfx.color;
                label(ui, "Basic Correction");
                slider_row(ui, "Exposure", &mut c.exposure, -4.0..=4.0, 0.0, "", 2);
                slider_row(ui, "Contrast", &mut c.contrast, -100.0..=100.0, 0.0, "", 0);
                slider_row(ui, "Highlights", &mut c.highlights, -100.0..=100.0, 0.0, "", 0);
                slider_row(ui, "Shadows", &mut c.shadows, -100.0..=100.0, 0.0, "", 0);
                slider_row(ui, "Whites", &mut c.whites, -100.0..=100.0, 0.0, "", 0);
                slider_row(ui, "Blacks", &mut c.blacks, -100.0..=100.0, 0.0, "", 0);
                ui.add_space(4.0);
                label(ui, "White Balance & Color");
                slider_row(ui, "Temperature", &mut c.temperature, -100.0..=100.0, 0.0, "", 0);
                slider_row(ui, "Tint", &mut c.tint, -100.0..=100.0, 0.0, "", 0);
                slider_row(ui, "Saturation", &mut c.saturation, -100.0..=100.0, 0.0, "", 0);
                slider_row(ui, "Vibrance", &mut c.vibrance, -100.0..=100.0, 0.0, "", 0);
                ui.add_space(4.0);
                label(ui, "Creative Look");
                let looks: Vec<(Look, &str)> = Look::ALL.iter().map(|l| (*l, l.label())).collect();
                select_enum(ui, "fx-look", c.look.label(), &looks, &mut c.look);
                if c.look != Look::None {
                    slider_row(ui, "Intensity", &mut c.look_amount, 0.0..=100.0, 100.0, "%", 0);
                }
                ui.add_space(4.0);
                label(ui, "LUT (.cube)");
                ui.horizontal(|ui| {
                    let lut_name = c
                        .lut
                        .as_deref()
                        .map(|l| crate::gui::file_name(std::path::Path::new(l)))
                        .unwrap_or_else(|| "None".into());
                    ui.add(egui::Label::new(RichText::new(lut_name).size(11.5).color(p.text_soft)).truncate());
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if c.lut.is_some() && small_button(ui, "×", "Remove LUT").clicked() {
                            c.lut = None;
                        }
                        if small_button(ui, "Load…", "Apply a 3D LUT file").clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_title("Choose a LUT")
                                .add_filter("3D LUT", &["cube", "3dl", "dat", "m3d", "csp"])
                                .pick_file()
                            {
                                c.lut = Some(path.to_string_lossy().into_owned());
                            }
                        }
                    });
                });
                ui.add_space(6.0);
            }

            // Effects --------------------------------------------------------------
            let active_fx = clip.vfx.effects.iter().filter(|e| e.enabled).count();
            let title = if clip.vfx.effects.is_empty() {
                "Effects".to_string()
            } else {
                format!("Effects ({})", clip.vfx.effects.len())
            };
            let (open, reset) = section(ui, "effects", &title, true, active_fx > 0);
            if reset {
                clip.vfx.effects.clear();
            }
            if open {
                let mut remove = None;
                let mut swap = None;
                let count = clip.vfx.effects.len();
                for (i, effect) in clip.vfx.effects.iter_mut().enumerate() {
                    egui::Frame::new()
                        .fill(p.input_bg)
                        .stroke(Stroke::new(1.0, p.border_soft))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut effect.enabled, "");
                                ui.label(RichText::new(effect.kind.label()).size(11.5).family(theme::bold()).color(p.text));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if small_button(ui, "×", "Remove effect").clicked() {
                                        remove = Some(i);
                                    }
                                    ui.add_enabled_ui(i + 1 < count, |ui| {
                                        if small_button(ui, "↓", "Move down").clicked() {
                                            swap = Some((i, i + 1));
                                        }
                                    });
                                    ui.add_enabled_ui(i > 0, |ui| {
                                        if small_button(ui, "↑", "Move up").clicked() {
                                            swap = Some((i - 1, i));
                                        }
                                    });
                                });
                            });
                            ui.add_enabled_ui(effect.enabled, |ui| {
                                for (k, spec) in effect.kind.params().iter().enumerate() {
                                    while effect.values.len() <= k {
                                        effect.values.push(spec.default);
                                    }
                                    slider_row(
                                        ui,
                                        spec.label,
                                        &mut effect.values[k],
                                        spec.min..=spec.max,
                                        spec.default,
                                        spec.suffix,
                                        0,
                                    );
                                }
                                if effect.kind.has_color() {
                                    ui.horizontal(|ui| {
                                        field_label(ui, "Key Color");
                                        color_button_rgb(ui, &mut effect.color);
                                        for (name, rgb) in [("Green", [0, 255, 0]), ("Blue", [0, 0, 255])] {
                                            if chip(ui, name, effect.color == rgb).clicked() {
                                                effect.color = rgb;
                                            }
                                        }
                                    });
                                }
                            });
                        });
                    ui.add_space(4.0);
                }
                if let Some(i) = remove {
                    clip.vfx.effects.remove(i);
                }
                if let Some((a, b)) = swap {
                    clip.vfx.effects.swap(a, b);
                }
                let mut add: Option<EffectKind> = None;
                egui::ComboBox::from_id_salt("fx-add-effect")
                    .width(ui.available_width())
                    .selected_text(RichText::new("+  Add Effect…").size(11.5).color(p.accent_hi))
                    .height(320.0)
                    .show_ui(ui, |ui| {
                        let mut category = "";
                        let mut kinds = EffectKind::ALL.to_vec();
                        kinds.sort_by_key(|k| k.category());
                        for kind in kinds {
                            if kind.category() != category {
                                category = kind.category();
                                ui.label(RichText::new(category).size(10.5).color(p.muted_dim));
                            }
                            if ui.selectable_label(false, kind.label()).clicked() {
                                add = Some(kind);
                            }
                        }
                    });
                if let Some(kind) = add {
                    clip.vfx.effects.push(Effect::new(kind));
                }
                ui.add_space(6.0);
            }

            // Transitions ---------------------------------------------------------
            let has_transition = clip.transition_in.is_some() || clip.transition_out.is_some();
            let (open, reset) = section(ui, "transitions", "Transitions", true, has_transition);
            if reset {
                clip.transition_in = None;
                clip.transition_out = None;
            }
            if open {
                let max = clip.len() as f32;
                transition_row(ui, "fx-tr-in", "At Start", &mut clip.transition_in, max);
                transition_row(ui, "fx-tr-out", "At End", &mut clip.transition_out, max);
                ui.label(
                    RichText::new("A transition at the start blends from the clip before it on the same track.")
                        .size(10.5)
                        .color(p.muted_dim),
                );
                ui.add_space(6.0);
            }

            }

            // Audio -------------------------------------------------------------
            if audio_view {
                let audio_locked = self.is_audio_track_locked(clip.a_track);
                let processed = !clip.afx.is_default() || (clip.volume - 1.0).abs() > 1e-3 || clip.muted;
                let (open, reset) = section(ui, "audio", "Audio", true, processed);
                if reset {
                    clip.afx = Default::default();
                    clip.volume = 1.0;
                    clip.muted = false;
                }
                if open {
                    ui.add_enabled_ui(!audio_locked, |ui| self.audio_controls(ui, &mut clip, local, &mut req));
                }
            }

        });

        self.commit_clip(index, clip, ui.ctx().input(|i| i.pointer.any_down()));
        if let Some(t) = req.seek {
            let base = self
                .clips
                .get(index)
                .map(|c| c.timeline_start)
                .unwrap_or(0.0);
            self.seek(base + t);
        }
        if req.split {
            self.split();
        } else if req.duplicate {
            self.duplicate_selected();
        } else if req.ripple_delete {
            self.ripple_delete_selected();
        } else if req.delete {
            self.delete_selected();
        }
    }

    /// Text and style of a title, or the color of a matte. Changes apply to
    /// every clip that uses the item.
    fn generated_controls(&mut self, ui: &mut egui::Ui, source: usize) {
        let p = pal();
        let Some(mut generated) = self.sources[source].generated.clone() else {
            return;
        };
        let before = generated.clone();
        match &mut generated {
            Generated::Title(spec) => {
                let (open, reset) = section(ui, "title-text", "Text", true, true);
                if reset {
                    spec.text = "Your Title".into();
                    spec.subtitle.clear();
                }
                if open {
                    ui.add(
                        egui::TextEdit::multiline(&mut spec.text)
                            .hint_text("Title text")
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut spec.subtitle)
                            .hint_text("Second line (optional)")
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(4.0);
                    slider_row(ui, "Size", &mut spec.size, 12.0..=300.0, 96.0, " px", 0);
                    ui.horizontal(|ui| {
                        field_label(ui, "Color");
                        color_button(ui, &mut spec.color);
                        if chip(ui, "Bold", spec.bold).clicked() {
                            spec.bold = !spec.bold;
                        }
                        if chip(ui, "Shadow", spec.shadow).clicked() {
                            spec.shadow = !spec.shadow;
                        }
                    });
                    ui.horizontal(|ui| {
                        field_label(ui, "Align");
                        for align in TitleAlign::ALL {
                            if chip(ui, align.label(), spec.align == align).clicked() {
                                spec.align = align;
                            }
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        field_label(ui, "Position");
                        for placement in Placement::ALL {
                            if chip(ui, placement.label(), spec.placement == placement).clicked() {
                                spec.placement = placement;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let boxed = spec.background.is_some();
                        if chip(ui, "Background Box", boxed).clicked() {
                            spec.background = (!boxed).then_some([16, 20, 28, 215]);
                        }
                        if let Some(bg) = &mut spec.background {
                            color_button(ui, bg);
                        }
                    });
                    ui.horizontal(|ui| {
                        let bar = spec.accent.is_some();
                        if chip(ui, "Accent Bar", bar).clicked() {
                            spec.accent = (!bar).then_some([112, 0, 211, 255]);
                        }
                        if let Some(accent) = &mut spec.accent {
                            color_button(ui, accent);
                        }
                    });
                    ui.label(
                        RichText::new(
                            "Animate titles with Motion, Opacity & Fades and Transitions below.",
                        )
                        .size(10.5)
                        .color(p.muted_dim),
                    );
                }
            }
            Generated::Color(rgb) => {
                let (open, _) = section(ui, "matte-color", "Matte Color", true, true);
                if open {
                    ui.horizontal(|ui| {
                        field_label(ui, "Color");
                        color_button_rgb(ui, rgb);
                    });
                }
            }
        }
        if generated != before {
            self.sources[source].generated = Some(generated);
            self.render_generated(source);
            self.dirty = true;
        }
    }

    fn audio_controls(
        &self,
        ui: &mut egui::Ui,
        clip: &mut Clip,
        local: Option<f32>,
        req: &mut Requests,
    ) {
        let p = pal();
        // Volume is a percentage of the clip's gain, keyframable.
        let mut volume = Anim {
            value: clip.volume * 100.0,
            keys: clip
                .afx
                .volume_keys
                .iter()
                .map(|k| super::fx::Key {
                    v: k.v * 100.0,
                    ..*k
                })
                .collect(),
        };
        let before = volume.clone();
        ui.add_enabled_ui(!clip.muted, |ui| {
            anim_row(ui, "Volume", &mut volume, local, 0.0..=400.0, 0.5, "%", req);
        });
        if volume != before {
            clip.volume = volume.value / 100.0;
            clip.afx.volume_keys = volume
                .keys
                .iter()
                .map(|k| super::fx::Key {
                    v: k.v / 100.0,
                    ..*k
                })
                .collect();
        }
        let level = volume.at(local.unwrap_or(0.0) as f64) / 100.0;
        let db = if clip.muted || level <= 0.001 {
            "-∞ dB".to_string()
        } else {
            format!("{:+.1} dB", 20.0 * level.log10())
        };
        prop_row(ui, "Mute", clip.muted, |ui| {
            kit::switch(ui, &mut clip.muted, "Silence this clip");
            ui.label(
                RichText::new(db)
                    .font(FontId::monospace(theme::TEXT_SMALL))
                    .color(p.muted),
            );
        });
        slider_row(ui, "Pan", &mut clip.afx.pan, -1.0..=1.0, 0.0, "", 2);
        let max = clip.len() as f32;
        pair_row(
            ui,
            "Fade in · out",
            ("In", &mut clip.afx.fade_in),
            ("Out", &mut clip.afx.fade_out),
            0.0..=max.max(0.0),
            0.0,
            " s",
            1,
        );
        ui.horizontal(|ui| {
            field_label(ui, "Channels");
            let options: Vec<(Channels, &str)> =
                Channels::ALL.iter().map(|c| (*c, c.label())).collect();
            select_enum(
                ui,
                "fx-channels",
                clip.afx.channels.label(),
                &options,
                &mut clip.afx.channels,
            );
        });
        ui.add_space(6.0);
        label(ui, "Repair & Enhance");
        if button_sized(
            ui,
            Some(Icon::Microphone),
            "Enhance Voice",
            ButtonKind::Secondary,
            ui.available_width(),
            26.0,
        )
        .on_hover_text(
            "Removes rumble and noise, evens out levels and normalizes loudness for speech",
        )
        .clicked()
        {
            clip.afx.enhance_voice();
        }
        slider_row(
            ui,
            "Noise Removal",
            &mut clip.afx.denoise,
            0.0..=100.0,
            0.0,
            "%",
            0,
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            if chip(ui, "Low Cut 80 Hz", clip.afx.high_pass).clicked() {
                clip.afx.high_pass = !clip.afx.high_pass;
            }
            if chip(ui, "Compressor", clip.afx.compressor).clicked() {
                clip.afx.compressor = !clip.afx.compressor;
            }
            if chip(ui, "Normalize −16 LUFS", clip.afx.normalize).clicked() {
                clip.afx.normalize = !clip.afx.normalize;
            }
        });
        ui.add_space(4.0);
        label(ui, "Equalizer");
        slider_row(ui, "Low", &mut clip.afx.eq_low, -12.0..=12.0, 0.0, " dB", 1);
        slider_row(ui, "Mid", &mut clip.afx.eq_mid, -12.0..=12.0, 0.0, " dB", 1);
        slider_row(
            ui,
            "High",
            &mut clip.afx.eq_high,
            -12.0..=12.0,
            0.0,
            " dB",
            1,
        );
        slider_row(
            ui,
            "Pitch",
            &mut clip.afx.pitch,
            -12.0..=12.0,
            0.0,
            " st",
            1,
        );
        ui.add_space(6.0);
    }

    /// The Screen controls of clip `index` on their own, as Simple mode
    /// shows them.
    pub(super) fn screen_controls_for(&mut self, ui: &mut egui::Ui, index: usize) {
        let mut clip = self.clips[index].clone();
        let locked = self.clip_locked(&clip);
        let seek = ui
            .add_enabled_ui(!locked, |ui| self.screen_controls(ui, &mut clip))
            .inner;
        self.commit_clip(index, clip, ui.ctx().input(|i| i.pointer.any_down()));
        if let Some(t) = seek {
            self.seek(t);
        }
    }

    /// Stores an edited copy of clip `index` with one undo step per gesture,
    /// moving later clips when the length changed.
    fn commit_clip(&mut self, index: usize, mut clip: Clip, pointer_down: bool) {
        if !pointer_down {
            self.inspector_undo_armed = true;
        }
        let Some(old) = self.clips.get(index) else {
            return;
        };
        if clip == *old {
            return;
        }
        if !pointer_down || self.inspector_undo_armed {
            self.undo.push(self.clips.clone());
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.inspector_undo_armed = false;
        }
        clip.vfx.fade_in = clip.vfx.fade_in.clamp(0.0, clip.len() as f32);
        clip.vfx.fade_out = clip.vfx.fade_out.clamp(0.0, clip.len() as f32);
        let delta = clip.len() - old.len();
        let old_end = old.timeline_end();
        let (v_track, a_track, id) = (clip.v_track, clip.a_track, clip.id);
        self.clips[index] = clip;
        if delta.abs() > 1e-6 {
            self.ripple_tracks(v_track, a_track, old_end - 1e-6, delta, Some(id));
        }
        self.after_edit();
        if self.playing.is_some() {
            self.stop();
        }
    }
}
