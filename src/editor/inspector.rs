//! Effect Controls: everything about the selected clip — motion, opacity,
//! crop, speed, color, effects, transitions and audio — with keyframes for
//! the animatable values.

use egui::{
    pos2, vec2, Align, Align2, CornerRadius, FontId, Rect, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

use super::fx::{Anim, Channels, Ease, Effect, EffectKind, Look, Transition, TransitionKind};
use super::title::{Generated, Placement, TitleAlign};
use super::{fmt_time, Clip, Editor, MIN_CLIP};
use crate::gui::{button_sized, select_enum, ButtonKind};
use crate::icons::{self, Icon};
use crate::theme::{self, pal};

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
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    let hovered = resp.hovered();
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(3),
        if hovered {
            p.surface_hover
        } else {
            p.panel_header
        },
    );
    let color = if highlight { p.accent_hi } else { p.text_soft };
    super::disclosure(
        ui.painter(),
        pos2(rect.left() + 12.0, rect.center().y),
        open,
        color,
    );
    ui.painter().text(
        pos2(rect.left() + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::new(11.5, theme::bold()),
        color,
    );
    if highlight {
        ui.painter()
            .circle_filled(pos2(rect.right() - 34.0, rect.center().y), 3.0, p.accent_hi);
    }
    let reset_rect = Rect::from_center_size(
        pos2(rect.right() - 14.0, rect.center().y),
        Vec2::splat(18.0),
    );
    let reset = ui.interact(reset_rect, key.with("reset"), Sense::click());
    icons::paint(
        ui.painter(),
        reset_rect.shrink(3.5),
        Icon::Refresh,
        if reset.hovered() { p.text } else { p.muted_dim },
    );
    let reset_clicked = reset.on_hover_text(format!("Reset {title}")).clicked();
    if resp.clicked() && !reset_clicked {
        open = !open;
        ui.data_mut(|d| d.insert_temp(key, open));
    }
    ui.add_space(3.0);
    (open, reset_clicked)
}

fn label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(pal().muted));
}

/// A left-aligned row label of the standard width.
fn field_label(ui: &mut egui::Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(92.0, 22.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(11.5),
        pal().muted,
    );
}

/// A labelled slider; double-click the label to reset it.
fn slider_row(
    ui: &mut egui::Ui,
    text: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    suffix: &str,
    decimals: usize,
) -> bool {
    let p = pal();
    let mut changed = false;
    ui.horizontal(|ui| {
        let label_w = 92.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(label_w, 22.0), Sense::click());
        ui.painter().text(
            pos2(rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(11.5),
            if (*value - default).abs() > 1e-4 {
                p.text_soft
            } else {
                p.muted
            },
        );
        if resp.on_hover_text("Double-click to reset").double_clicked() {
            *value = default;
            changed = true;
        }
        ui.spacing_mut().slider_width = (ui.available_width() - 66.0).max(40.0);
        changed |= ui
            .add(
                egui::Slider::new(value, range)
                    .suffix(suffix)
                    .fixed_decimals(decimals)
                    .clamping(egui::SliderClamping::Always),
            )
            .changed();
    });
    changed
}

/// One animatable parameter: stopwatch, value and keyframe navigation.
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
    let p = pal();
    let mut changed = false;
    let t = local.unwrap_or(0.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let animated = anim.animated();
        let (sw_rect, sw) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
        if animated {
            ui.painter()
                .rect_filled(sw_rect, CornerRadius::same(3), p.accent_soft);
        }
        icons::paint(
            ui.painter(),
            sw_rect.shrink(4.0),
            Icon::Stopwatch,
            if animated {
                p.accent_hi
            } else if sw.hovered() {
                p.text
            } else {
                p.muted_dim
            },
        );
        let sw = sw.on_hover_text(if animated {
            "Animation on: changes add keyframes. Click to remove all keyframes."
        } else {
            "Animate: adds a keyframe at the playhead"
        });
        if sw.clicked() {
            if animated {
                anim.value = anim.at(t as f64);
                anim.keys.clear();
            } else {
                anim.set_key(t, anim.value);
            }
            changed = true;
        }
        ui.add_sized(
            vec2(78.0, 22.0),
            egui::Label::new(RichText::new(text).size(11.5).color(p.muted)).truncate(),
        );

        let mut value = anim.at(t as f64);
        let before = value;
        let nav_w = if anim.animated() {
            3.0 * 20.0 + 3.0 * 4.0 + 2.0
        } else {
            0.0
        };
        ui.add_sized(
            vec2((ui.available_width() - nav_w).max(60.0), 22.0),
            egui::DragValue::new(&mut value)
                .range(range)
                .speed(speed)
                .fixed_decimals(1)
                .suffix(suffix),
        );
        if (value - before).abs() > 1e-6 {
            anim.set_at(t, value);
            changed = true;
        }

        if anim.animated() {
            let prev = anim.keys.iter().rev().find(|k| k.t < t - 1e-3).map(|k| k.t);
            let next = anim.keys.iter().find(|k| k.t > t + 1e-3).map(|k| k.t);
            let on_key = anim.key_near(t).is_some();
            ui.add_enabled_ui(prev.is_some(), |ui| {
                if small_button(ui, "◀", "Previous keyframe").clicked() {
                    requests.seek = prev.map(f64::from);
                }
            });
            let diamond = if on_key { "◆" } else { "◇" };
            let key_button = small_button(
                ui,
                diamond,
                if on_key {
                    "Remove keyframe · right-click for interpolation"
                } else {
                    "Add keyframe"
                },
            );
            if key_button.clicked() {
                if on_key {
                    anim.remove_key_near(t);
                } else {
                    anim.set_key(t, value);
                }
                changed = true;
            }
            if let Some(index) = anim.key_near(t) {
                key_button.context_menu(|ui| {
                    ui.label(
                        RichText::new("Interpolation to next keyframe")
                            .size(10.5)
                            .color(p.muted_dim),
                    );
                    for ease in Ease::ALL {
                        if ui
                            .selectable_label(anim.keys[index].ease == ease, ease.label())
                            .clicked()
                        {
                            anim.keys[index].ease = ease;
                            changed = true;
                            ui.close();
                        }
                    }
                });
            }
            ui.add_enabled_ui(next.is_some(), |ui| {
                if small_button(ui, "▶", "Next keyframe").clicked() {
                    requests.seek = next.map(f64::from);
                }
            });
        }
    });
    if local.is_none() && anim.animated() {
        ui.label(
            RichText::new("Move the playhead over the clip to set keyframes.")
                .size(10.5)
                .color(p.muted_dim),
        );
    }
    changed
}

fn small_button(ui: &mut egui::Ui, text: &str, tip: &str) -> egui::Response {
    let p = pal();
    ui.add(
        egui::Button::new(RichText::new(text).size(10.0).color(p.text_soft))
            .fill(p.surface_elevated)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(2))
            .min_size(vec2(20.0, 20.0)),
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

/// A variable-width chip button.
pub(super) fn chip(ui: &mut egui::Ui, text: &str, active: bool) -> egui::Response {
    let p = pal();
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(11.0), p.text);
    let size = vec2(galley.size().x + 16.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let fill = match (active, hovered) {
        (true, true) => p.accent_soft,
        (true, false) => p.accent_tint,
        (false, true) => p.surface_hover,
        (false, false) => p.surface_elevated,
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(crate::theme::RADIUS),
        fill,
        Stroke::new(
            1.0,
            if active {
                p.accent.gamma_multiply(0.6)
            } else {
                p.border
            },
        ),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.0),
        if active { p.accent_hi } else { p.text_soft },
    );
    resp
}

fn seconds_row(ui: &mut egui::Ui, text: &str, value: &mut f32, max: f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        field_label(ui, text);
        changed = ui
            .add_sized(
                vec2(ui.available_width(), 22.0),
                egui::DragValue::new(value)
                    .range(0.0..=max.max(0.0))
                    .speed(0.02)
                    .fixed_decimals(2)
                    .suffix(" s"),
            )
            .changed();
    });
    changed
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

        // Header
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(match (has_video, has_audio) {
                    (true, true) => format!("V{} · A{}", clip.v_track + 1, clip.a_track + 1),
                    (true, false) => format!("V{}", clip.v_track + 1),
                    _ => format!("A{}", clip.a_track + 1),
                })
                .size(10.5)
                .family(theme::bold())
                .color(p.accent_hi),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(fmt_time(clip.len(), true))
                        .font(FontId::monospace(11.0))
                        .color(p.timecode),
                );
            });
        });
        ui.add(
            egui::Label::new(
                RichText::new(&name)
                    .size(13.0)
                    .family(theme::bold())
                    .color(p.text),
            )
            .truncate(),
        );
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

        ui.add_enabled_ui(!locked, |ui| {
            if has_video {
                ui.horizontal(|ui| {
                    if chip(ui, "Picture", clip.video_on).on_hover_text("Show this clip's picture").clicked() {
                        clip.video_on = !clip.video_on;
                    }
                    if has_audio
                        && chip(ui, "Sound", clip.audio_on).on_hover_text("Play this clip's sound").clicked()
                    {
                        clip.audio_on = !clip.audio_on;
                    }
                });
                ui.add_space(8.0);
            }

            // Placement ------------------------------------------------------
            let (open, _) = section(ui, "placement", "Placement", false, false);
            if open {
                ui.horizontal(|ui| {
                    field_label(ui, "Start");
                    let mut ts = clip.timeline_start;
                    ui.add_sized(
                        vec2(ui.available_width(), 22.0),
                        egui::DragValue::new(&mut ts)
                            .range(0.0..=86_400.0)
                            .speed(0.05)
                            .fixed_decimals(2)
                            .suffix(" s"),
                    );
                    if (ts - clip.timeline_start).abs() > 1e-4 {
                        clip.timeline_start = ts.max(0.0);
                    }
                });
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
            if has_video {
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
                anim_row(ui, "Position X", &mut clip.vfx.pos_x, local, -(w as f32 * 2.0)..=w as f32 * 2.0, 1.0, " px", &mut req);
                anim_row(ui, "Position Y", &mut clip.vfx.pos_y, local, -(h as f32 * 2.0)..=h as f32 * 2.0, 1.0, " px", &mut req);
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
                seconds_row(ui, "Fade In", &mut clip.vfx.fade_in, max);
                seconds_row(ui, "Fade Out", &mut clip.vfx.fade_out, max);
                ui.add_space(6.0);
            }

            // Crop -------------------------------------------------------------
            let cropped = clip.vfx.crop.iter().any(|c| *c > 0.0);
            let (open, reset) = section(ui, "crop", "Crop", false, cropped);
            if reset {
                clip.vfx.crop = [0.0; 4];
            }
            if open {
                for (i, name) in ["Left", "Top", "Right", "Bottom"].iter().enumerate() {
                    slider_row(ui, name, &mut clip.vfx.crop[i], 0.0..=90.0, 0.0, "%", 1);
                }
                ui.add_space(6.0);
            }

            }

            // Speed --------------------------------------------------------------
            if !is_image {
                let changed_speed = (clip.speed - 1.0).abs() > 1e-6;
                let (open, reset) = section(ui, "speed", "Speed & Duration", false, changed_speed);
                if reset {
                    clip.speed = 1.0;
                }
                if open {
                    let mut percent = (clip.speed * 100.0) as f32;
                    ui.horizontal(|ui| {
                        field_label(ui, "Speed");
                        ui.add_sized(
                            vec2(ui.available_width(), 22.0),
                            egui::DragValue::new(&mut percent)
                                .range(5.0..=2000.0)
                                .speed(1.0)
                                .fixed_decimals(0)
                                .suffix("%"),
                        );
                    });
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
                    ui.horizontal(|ui| {
                        field_label(ui, "Duration");
                        ui.add_sized(
                            vec2(ui.available_width(), 22.0),
                            egui::DragValue::new(&mut dur)
                                .range(MIN_CLIP..=3600.0)
                                .speed(0.1)
                                .fixed_decimals(2)
                                .suffix(" s"),
                        );
                    });
                    if (dur - clip.len()).abs() > 1e-4 {
                        clip.start = 0.0;
                        clip.end = dur;
                    }
                    ui.add_space(6.0);
                }
            }
            if !is_image {
                let (open, _) = section(ui, "trim", "Source In / Out", false, false);
                if open {
                    let (start_max, end_min) = (clip.end - MIN_CLIP, clip.start + MIN_CLIP);
                    ui.columns(2, |columns| {
                        for (column, (text, value, range)) in columns.iter_mut().zip([
                            ("In Point", &mut clip.start, 0.0..=start_max),
                            ("Out Point", &mut clip.end, end_min..=source_len),
                        ]) {
                            column.label(RichText::new(text).size(11.0).color(p.muted_dim));
                            column.add_sized(
                                vec2(column.available_width(), 24.0),
                                egui::DragValue::new(value)
                                    .range(range)
                                    .speed(0.05)
                                    .fixed_decimals(2)
                                    .suffix(" s"),
                            );
                        }
                    });
                    ui.add_space(6.0);
                }
            }

            // Color ----------------------------------------------------------------
            if has_video {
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
            if has_audio {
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

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let third = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
                if button_sized(ui, Some(Icon::Scissors), "Split", ButtonKind::Secondary, third, 28.0)
                    .on_hover_text("Split at playhead (S)")
                    .clicked()
                {
                    req.split = true;
                }
                if button_sized(ui, Some(Icon::Duplicate), "Duplicate", ButtonKind::Secondary, third, 28.0)
                    .clicked()
                {
                    req.duplicate = true;
                }
                if button_sized(ui, Some(Icon::Trash), "Delete", ButtonKind::Danger, third, 28.0)
                    .on_hover_text("Delete (Del) · Ripple delete (Shift+Del)")
                    .clicked()
                {
                    if ui.input(|i| i.modifiers.shift) {
                        req.ripple_delete = true;
                    } else {
                        req.delete = true;
                    }
                }
            });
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
                            spec.accent = (!bar).then_some([66, 160, 70, 255]);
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
        ui.horizontal(|ui| {
            let db = if clip.muted || level <= 0.001 {
                "-∞ dB".to_string()
            } else {
                format!("{:+.1} dB", 20.0 * level.log10())
            };
            ui.add_sized(
                vec2(102.0, 18.0),
                egui::Label::new(
                    RichText::new(db)
                        .font(FontId::monospace(11.0))
                        .color(p.timecode),
                ),
            );
            if chip(ui, "Mute", clip.muted).clicked() {
                clip.muted = !clip.muted;
            }
        });
        slider_row(ui, "Pan", &mut clip.afx.pan, -1.0..=1.0, 0.0, "", 2);
        let max = clip.len() as f32;
        seconds_row(ui, "Fade In", &mut clip.afx.fade_in, max);
        seconds_row(ui, "Fade Out", &mut clip.afx.fade_out, max);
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
