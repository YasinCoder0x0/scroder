//! The Screen tab of Effect Controls: the zooms, cursor, background and
//! shortcuts of a screen recording (see `editor/screen.rs`).

use egui::{pos2, vec2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke};

use super::{field_label, label, pair_row, prop_row, section, slider_row, small_button, FIELD_W};
use crate::editor::screen::{self, Background, Zoom, GRADIENTS};
use crate::editor::{fmt_time, Clip, Editor};
use crate::kit;
use crate::theme::{self, pal};

impl Editor {
    /// Edits `clip`'s screen effects. Returns a time to move the playhead to.
    pub(super) fn screen_controls(&mut self, ui: &mut egui::Ui, clip: &mut Clip) -> Option<f64> {
        let p = pal();
        let source = &self.sources[clip.source];
        let events = source.events.clone();
        let automatic = source.auto_screen.clone();
        let mut fx = clip
            .screen
            .clone()
            .or_else(|| automatic.clone())
            .unwrap_or_default();
        let before = fx.clone();
        let speed = clip.speed.max(0.01);
        let at_playhead = {
            let t = clip.source_time(self.playhead);
            (t >= clip.start - 1e-6 && t <= clip.end + 1e-6).then_some(t)
        };
        let mut seek = None;

        // What Scroder knows about this recording.
        let note = match &events {
            Some(log) => format!(
                "Recorded with Scroder: {}, {} and {}.",
                count(log.clicks.len(), "click"),
                count(log.keys.len(), "shortcut"),
                count(
                    log.apps
                        .iter()
                        .map(|a| a.1.as_str())
                        .collect::<std::collections::BTreeSet<_>>()
                        .len(),
                    "app"
                )
            ),
            None => "This video has no record of the cursor and keys, so zooms are placed by \
                     hand. Recordings made with Scroder get them automatically."
                .into(),
        };
        ui.label(RichText::new(note).size(theme::TEXT_SMALL).color(p.muted));
        if clip.screen.is_some() && automatic.is_some() {
            ui.add_space(2.0);
            if small_button(
                ui,
                "Back to Automatic",
                "Drop your changes and use the zooms and cursor Scroder worked out",
            )
            .clicked()
            {
                clip.screen = None;
                self.selected_zoom = None;
                return None;
            }
        }
        ui.add_space(4.0);

        // Zooms ----------------------------------------------------------------
        let (open, _) = section(ui, "screen-zoom", "Zoom", true, !fx.zooms.is_empty());
        if open {
            if fx.zooms.is_empty() {
                ui.label(
                    RichText::new("No zooms. Add one at the playhead, or let Scroder place them where you clicked and typed.")
                        .size(theme::TEXT_SMALL)
                        .color(p.muted),
                );
            }
            for (i, z) in fx.zooms.iter().enumerate() {
                let chosen = self.selected_zoom == Some(i);
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                if chosen || resp.hovered() {
                    ui.painter().rect_filled(
                        rect,
                        CornerRadius::same(theme::RADIUS),
                        if chosen {
                            p.surface_active
                        } else {
                            p.surface_hover
                        },
                    );
                }
                let mark = Rect::from_center_size(
                    pos2(rect.left() + 9.0, rect.center().y),
                    vec2(6.0, 12.0),
                );
                ui.painter().rect_filled(
                    mark,
                    CornerRadius::same(2),
                    if chosen { p.smart_hi } else { p.smart },
                );
                let from = (z.start - clip.start) / speed;
                let to = (z.end - clip.start) / speed;
                ui.painter().text(
                    pos2(rect.left() + 20.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!(
                        "{} – {}",
                        fmt_time(from.max(0.0), true),
                        fmt_time(to.max(0.0), true)
                    ),
                    FontId::monospace(theme::TEXT_SMALL),
                    p.text,
                );
                ui.painter().text(
                    pos2(rect.right() - 6.0, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    format!(
                        "{:.1}×{}",
                        z.scale,
                        if z.follow { " · follows" } else { "" }
                    ),
                    FontId::proportional(theme::TEXT_SMALL),
                    p.text_soft,
                );
                if resp.clicked() {
                    self.selected_zoom = Some(i);
                    seek = Some(clip.timeline_start + from.max(0.0));
                }
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if small_button(
                    ui,
                    "Add at Playhead",
                    "A zoom from the playhead, on the cursor",
                )
                .clicked()
                {
                    let t = at_playhead
                        .unwrap_or(clip.start)
                        .min(clip.end - 0.5)
                        .max(clip.start);
                    let (x, y) = events
                        .as_ref()
                        .and_then(|log| {
                            let (x, y) = log.cursor_at(t)?;
                            Some((
                                x / log.video[0].max(1) as f32,
                                y / log.video[1].max(1) as f32,
                            ))
                        })
                        .unwrap_or((0.5, 0.5));
                    let zoom = Zoom {
                        start: t,
                        end: (t + 3.0).min(clip.end),
                        x: x.clamp(0.0, 1.0),
                        y: y.clamp(0.0, 1.0),
                        ..Zoom::default()
                    };
                    fx.zooms.push(zoom);
                    fx.tidy();
                    self.selected_zoom = fx.zooms.iter().position(|z| z.start >= t - 1e-6);
                }
                if let Some(i) = self.selected_zoom.filter(|&i| i < fx.zooms.len()) {
                    if small_button(ui, "Remove", "Remove the chosen zoom").clicked() {
                        fx.zooms.remove(i);
                        self.selected_zoom = None;
                    }
                }
                if let Some(log) = &events {
                    if small_button(
                        ui,
                        "Place Automatically",
                        "Zoom wherever you clicked and typed",
                    )
                    .clicked()
                    {
                        fx.zooms = screen::auto_zooms(log);
                        self.selected_zoom = None;
                    }
                }
                if !fx.zooms.is_empty()
                    && small_button(ui, "Remove All", "No zooms in this clip").clicked()
                {
                    fx.zooms.clear();
                    self.selected_zoom = None;
                }
            });

            if let Some(i) = self.selected_zoom.filter(|&i| i < fx.zooms.len()) {
                label(ui, "CHOSEN ZOOM");
                let (lo, hi) = (
                    if i > 0 {
                        fx.zooms[i - 1].end
                    } else {
                        clip.start
                    },
                    fx.zooms.get(i + 1).map(|z| z.start).unwrap_or(clip.end),
                );
                let z = &mut fx.zooms[i];
                slider_row(ui, "Scale", &mut z.scale, 1.1..=4.0, 1.8, "×", 2);
                if events.is_some() {
                    let (_, _) = prop_row(ui, "Follow cursor", z.follow, |ui| {
                        kit::switch(
                            ui,
                            &mut z.follow,
                            "Keep the cursor in view instead of one place",
                        )
                    });
                }
                if !z.follow {
                    let (mut x, mut y) = (z.x * 100.0, z.y * 100.0);
                    if pair_row(
                        ui,
                        "Focus",
                        ("X", &mut x),
                        ("Y", &mut y),
                        0.0..=100.0,
                        50.0,
                        "%",
                        0,
                    ) {
                        z.x = x / 100.0;
                        z.y = y / 100.0;
                    }
                    ui.label(
                        RichText::new("Or click the Program monitor where it should zoom.")
                            .size(theme::TEXT_SMALL)
                            .color(p.muted),
                    );
                }
                let mut from = ((z.start - clip.start) / speed) as f32;
                let mut to = ((z.end - clip.start) / speed) as f32;
                let max = ((clip.end - clip.start) / speed) as f32;
                let (changed, _) = prop_row(ui, "Time", false, |ui| {
                    let b =
                        kit::value_field(ui, "", &mut to, 0.05, 0.0..=max, " s", 2, FIELD_W * 0.7);
                    let a = kit::value_field(
                        ui,
                        "",
                        &mut from,
                        0.05,
                        0.0..=max,
                        " s",
                        2,
                        FIELD_W * 0.7,
                    );
                    a.changed() || b.changed()
                });
                if changed {
                    let start = (clip.start + from as f64 * speed).clamp(lo, hi - 0.3);
                    z.start = start;
                    z.end = (clip.start + to as f64 * speed).clamp(start + 0.3, hi);
                }
            }
            ui.add_space(6.0);
        }

        // Cursor -----------------------------------------------------------------
        if let Some(log) = &events {
            let modified = fx.cursor
                != screen::CursorFx {
                    show: log.draw_cursor,
                    ..Default::default()
                };
            let (open, reset) = section(ui, "screen-cursor", "Cursor", true, modified);
            if reset {
                fx.cursor = screen::CursorFx {
                    show: log.draw_cursor,
                    ..Default::default()
                };
            }
            if open {
                let c = &mut fx.cursor;
                if log.draw_cursor {
                    let (_, _) = prop_row(ui, "Show cursor", !c.show, |ui| {
                        kit::switch(ui, &mut c.show, "Draw the recorded cursor")
                    });
                    if c.show {
                        slider_row(ui, "Size", &mut c.size, 0.5..=4.0, 1.4, "×", 1);
                        let mut smooth = c.smooth * 100.0;
                        if slider_row(ui, "Smoothing", &mut smooth, 0.0..=100.0, 50.0, "%", 0) {
                            c.smooth = smooth / 100.0;
                        }
                        let (_, _) = prop_row(ui, "Hide when still", !c.hide_idle, |ui| {
                            kit::switch(
                                ui,
                                &mut c.hide_idle,
                                "Fade the cursor out after three seconds without moving",
                            )
                        });
                    }
                } else {
                    ui.label(
                        RichText::new("The cursor is part of this video. Clicks and the highlight are drawn over it.")
                            .size(theme::TEXT_SMALL)
                            .color(p.muted),
                    );
                }
                let (_, _) = prop_row(ui, "Highlight", c.highlight, |ui| {
                    kit::switch(
                        ui,
                        &mut c.highlight,
                        "A soft yellow circle behind the cursor",
                    )
                });
                let (_, _) = prop_row(ui, "Click ripples", !c.clicks, |ui| {
                    kit::switch(ui, &mut c.clicks, "A ripple wherever you clicked")
                });
                ui.add_space(6.0);
            }
        }

        // Background ---------------------------------------------------------------
        let style_modified = fx.style.on;
        let (open, reset) = section(ui, "screen-style", "Background", true, style_modified);
        if reset {
            fx.style = screen::StyleFx::default();
        }
        if open {
            let s = &mut fx.style;
            let (_, _) = prop_row(ui, "Background", s.on, |ui| {
                kit::switch(
                    ui,
                    &mut s.on,
                    "Put the picture on a background, with rounded corners and a shadow",
                )
            });
            ui.add_enabled_ui(s.on, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (i, (name, a, b)) in GRADIENTS.iter().enumerate() {
                        let chosen = s.background == Background::Gradient(i as u8);
                        if swatch(ui, *a, *b, chosen).on_hover_text(*name).clicked() {
                            s.background = Background::Gradient(i as u8);
                        }
                    }
                    let mut color = match s.background {
                        Background::Solid(c) => c,
                        Background::Gradient(_) => [0x1E, 0x1E, 0x22],
                    };
                    let solid = matches!(s.background, Background::Solid(_));
                    let resp = ui
                        .color_edit_button_srgb(&mut color)
                        .on_hover_text("A color of your own");
                    if resp.changed() || (resp.clicked() && !solid) {
                        s.background = Background::Solid(color);
                    }
                    if solid {
                        ui.painter().rect_stroke(
                            resp.rect.expand(2.0),
                            CornerRadius::same(4),
                            Stroke::new(1.5, p.text),
                            egui::StrokeKind::Outside,
                        );
                    }
                });
                ui.add_space(4.0);
                slider_row(ui, "Padding", &mut s.padding, 0.0..=25.0, 7.0, "%", 1);
                slider_row(ui, "Corners", &mut s.radius, 0.0..=60.0, 14.0, " px", 0);
                let mut shadow = s.shadow * 100.0;
                if slider_row(ui, "Shadow", &mut shadow, 0.0..=100.0, 70.0, "%", 0) {
                    s.shadow = shadow / 100.0;
                }
            });
            ui.add_space(6.0);
        }

        // Shortcuts ------------------------------------------------------------------
        if let Some(log) = events.as_ref().filter(|l| !l.keys.is_empty()) {
            let (open, _) = section(ui, "screen-keys", "Shortcuts", true, fx.keys);
            if open {
                let (_, _) = prop_row(ui, "Show shortcuts", fx.keys, |ui| {
                    kit::switch(
                        ui,
                        &mut fx.keys,
                        "Show the shortcuts you pressed at the bottom of the picture",
                    )
                });
                ui.horizontal(|ui| {
                    field_label(ui, "Pressed");
                    let sample: Vec<&str> =
                        log.keys.iter().take(4).map(|k| k.label.as_str()).collect();
                    ui.label(
                        RichText::new(sample.join("  "))
                            .size(theme::TEXT_SMALL)
                            .color(p.text_soft),
                    );
                });
                ui.label(
                    RichText::new(
                        "Only shortcuts and keys such as Enter are recorded; what you type is not.",
                    )
                    .size(theme::TEXT_SMALL)
                    .color(p.muted),
                );
            }
        }

        if fx != before {
            fx.tidy();
            clip.screen = Some(fx);
        }
        seek
    }
}

/// A gradient sample to pick a background.
fn swatch(ui: &mut egui::Ui, a: [u8; 3], b: [u8; 3], chosen: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 22.0), Sense::click());
    let painter = ui.painter();
    let ca = Color32::from_rgb(a[0], a[1], a[2]);
    let cb = Color32::from_rgb(b[0], b[1], b[2]);
    let mut mesh = egui::Mesh::default();
    let mid = ca.lerp_to_gamma(cb, 0.5);
    mesh.colored_vertex(rect.left_top(), ca);
    mesh.colored_vertex(rect.right_top(), mid);
    mesh.colored_vertex(rect.right_bottom(), cb);
    mesh.colored_vertex(rect.left_bottom(), mid);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
    let p = pal();
    if chosen {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(4),
            Stroke::new(1.5, p.text),
            egui::StrokeKind::Outside,
        );
    } else if resp.hovered() {
        painter.rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(4),
            Stroke::new(1.0, p.muted),
            egui::StrokeKind::Outside,
        );
    }
    resp
}

/// "1 click", "3 clicks".
fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}
