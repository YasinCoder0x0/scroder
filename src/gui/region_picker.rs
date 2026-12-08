//! The on-screen area selector, modelled on the desktop's own screenshot
//! tool: a frozen snapshot of the display with an adjustable selection.
//!
//! The last area comes back already selected. Drag inside it to move it,
//! drag a corner or an edge to resize it (past the opposite side flips it),
//! or drag anywhere else to draw a new one. Releasing the mouse only finishes
//! the drag: the toolbar at the bottom, Enter or Space capture the area, and
//! Esc closes the selector while keeping the area for next time.

use std::sync::Arc;

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke,
    StrokeKind, Vec2,
};
use parking_lot::Mutex;

use crate::icons::{self, Icon};
use crate::media::{AspectRatio, DisplaySource, PreviewFrame, Region};
use crate::theme;

/// What capturing the area does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickAction {
    Screenshot,
    Record,
}

/// How the selector was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickOutcome {
    /// Closed without capturing; the area is still kept.
    Closed,
    Capture(PickAction),
}

#[derive(Clone, Copy, Debug)]
enum Drag {
    /// Drawing a new area from `anchor`; `prev` comes back if it stays tiny.
    New {
        anchor: Pos2,
        prev: Option<Rect>,
    },
    Move {
        orig: Rect,
        from: Pos2,
    },
    /// `hx`/`hy` name the side that follows the pointer: -1 the left/top
    /// one, 1 the right/bottom one, 0 neither.
    Resize {
        orig: Rect,
        hx: i8,
        hy: i8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Outside,
    Inside,
    Handle(i8, i8),
}

enum Tool {
    Set(PickAction),
    Capture,
    Close,
}

/// Radius of the round corner handles.
const HANDLE_R: f32 = 8.0;
/// How far from a corner or an edge a press still grabs it.
const HANDLE_HIT: f32 = 14.0;
const EDGE_HIT: f32 = 7.0;
/// Smaller drags than this keep the previous area.
const MIN_SIDE: f32 = 8.0;
const PANEL_SIZE: Vec2 = vec2(560.0, 68.0);
const RECORD_RED: Color32 = Color32::from_rgb(229, 72, 77);

pub(super) struct RegionPicker {
    viewport_id: egui::ViewportId,
    monitor: DisplaySource,
    fullscreen: bool,
    aspect_ratio: AspectRatio,
    /// The area to start from, in monitor pixels.
    initial: Option<Region>,
    placed: bool,
    /// The selection, in the overlay's points.
    sel: Option<Rect>,
    drag: Option<Drag>,
    frame: Option<PreviewFrame>,
    texture: Option<egui::TextureHandle>,
    focused_once: bool,
    pub action: PickAction,
    pub done: bool,
    /// The area chosen, in monitor pixels, once done.
    pub region: Option<Region>,
    pub outcome: PickOutcome,
}

impl RegionPicker {
    pub(super) fn new(
        monitor: DisplaySource,
        fullscreen: bool,
        aspect_ratio: AspectRatio,
        initial: Option<Region>,
        action: PickAction,
        frame: PreviewFrame,
    ) -> Self {
        // An area that no longer fits (the display changed) starts afresh.
        let initial = initial.filter(|r| {
            r.is_valid()
                && r.x.saturating_add(r.width) <= monitor.width
                && r.y.saturating_add(r.height) <= monitor.height
        });
        Self {
            viewport_id: egui::ViewportId::from_hash_of("scroder-region-picker"),
            monitor,
            fullscreen,
            aspect_ratio,
            initial,
            placed: false,
            sel: None,
            drag: None,
            frame: Some(frame),
            texture: None,
            focused_once: false,
            action,
            done: false,
            region: None,
            outcome: PickOutcome::Closed,
        }
    }

    /// The frozen snapshot, for saving a screenshot of the area.
    pub(super) fn take_frame(&mut self) -> Option<PreviewFrame> {
        self.frame.take()
    }

    pub(super) fn monitor_size(&self) -> (u32, u32) {
        (self.monitor.width, self.monitor.height)
    }

    fn to_pixels(&self, rect: Rect, screen: Rect) -> Region {
        let sx = self.monitor.width as f32 / screen.width().max(1.0);
        let sy = self.monitor.height as f32 / screen.height().max(1.0);
        Region {
            x: ((rect.min.x - screen.min.x) * sx).round().max(0.0) as u32,
            y: ((rect.min.y - screen.min.y) * sy).round().max(0.0) as u32,
            width: (rect.width() * sx).round().max(2.0) as u32,
            height: (rect.height() * sy).round().max(2.0) as u32,
        }
    }

    fn to_points(&self, region: Region, screen: Rect) -> Rect {
        let sx = screen.width() / self.monitor.width.max(1) as f32;
        let sy = screen.height() / self.monitor.height.max(1) as f32;
        Rect::from_min_size(
            pos2(
                screen.min.x + region.x as f32 * sx,
                screen.min.y + region.y as f32 * sy,
            ),
            vec2(region.width as f32 * sx, region.height as f32 * sy),
        )
        .intersect(screen)
    }

    fn finish(&mut self, outcome: PickOutcome, screen: Rect) {
        self.region = self
            .sel
            .map(|s| self.to_pixels(s, screen))
            .and_then(|r| r.normalized(self.monitor.width, self.monitor.height));
        self.outcome = if self.region.is_some() {
            outcome
        } else {
            PickOutcome::Closed
        };
        self.drag = None;
        self.done = true;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();

        if self.texture.is_none() {
            if let Some(frame) = &self.frame {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [frame.width as usize, frame.height as usize],
                    &frame.rgba,
                );
                self.texture = Some(ctx.load_texture(
                    "region-picker-preview",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        if !self.placed && screen.width() > 1.0 && screen.height() > 1.0 {
            self.placed = true;
            self.sel = Some(
                self.initial
                    .map(|r| self.to_points(r, screen))
                    .filter(|r| r.width() >= MIN_SIDE && r.height() >= MIN_SIDE)
                    .unwrap_or_else(|| default_rect(screen, self.aspect_ratio)),
            );
        }

        let ratio = self.aspect_ratio;
        // With a fixed aspect ratio only the corners resize.
        let edges = ratio.ratio().is_none();
        let panel = toolbar_rect(screen);
        let (pointer, pressed, down, press_origin) = ctx.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.press_origin(),
            )
        });

        // Start a drag, unless the press is on the toolbar.
        if pressed && self.drag.is_none() {
            if let Some(p) = press_origin.or(pointer).filter(|p| !panel.contains(*p)) {
                self.drag = Some(match self.sel.map(|s| hit(s, p, edges)) {
                    Some(Hit::Handle(hx, hy)) => Drag::Resize {
                        orig: self.sel.unwrap_or(screen),
                        hx,
                        hy,
                    },
                    Some(Hit::Inside) => Drag::Move {
                        orig: self.sel.unwrap_or(screen),
                        from: p,
                    },
                    _ => Drag::New {
                        anchor: p,
                        prev: self.sel,
                    },
                });
            }
        }
        if let Some(drag) = self.drag {
            if let Some(p) = pointer {
                self.sel = Some(apply_drag(drag, p, screen, ratio));
            }
            if !down {
                // The drag is over: an area too small to use gives way to
                // the one before it.
                self.drag = None;
                let tiny = self
                    .sel
                    .is_none_or(|s| s.width() < MIN_SIDE || s.height() < MIN_SIDE);
                if tiny {
                    self.sel = match drag {
                        Drag::New { prev, .. } => prev,
                        Drag::Move { orig, .. } | Drag::Resize { orig, .. } => Some(orig),
                    };
                }
            }
        }

        // Keyboard: capture, close, and nudge the area with the arrow keys.
        let (enter, escape, cancel_click, nudge) = ctx.input(|i| {
            let step = if i.modifiers.shift { 10.0 } else { 1.0 };
            let mut nudge = Vec2::ZERO;
            for (key, d) in [
                (egui::Key::ArrowLeft, vec2(-step, 0.0)),
                (egui::Key::ArrowRight, vec2(step, 0.0)),
                (egui::Key::ArrowUp, vec2(0.0, -step)),
                (egui::Key::ArrowDown, vec2(0.0, step)),
            ] {
                if i.key_pressed(key) {
                    nudge += d;
                }
            }
            (
                i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::Escape) || i.viewport().close_requested(),
                i.pointer.secondary_clicked(),
                nudge,
            )
        });
        if nudge != Vec2::ZERO && self.drag.is_none() {
            if let Some(sel) = self.sel {
                self.sel = Some(apply_drag(
                    Drag::Move {
                        orig: sel,
                        from: sel.min,
                    },
                    sel.min + nudge,
                    screen,
                    AspectRatio::Auto,
                ));
            }
        }

        let dragging = self.drag.is_some();
        let painter = ui.painter().clone();

        // Snapshot, dimmed outside the area.
        if let Some(texture) = &self.texture {
            painter.image(
                texture.id(),
                screen,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let dim = Color32::from_black_alpha(110);
        let sel = self.sel.filter(|s| s.width() > 0.0 && s.height() > 0.0);
        match sel {
            Some(sel) => {
                for band in [
                    Rect::from_min_max(screen.min, pos2(screen.max.x, sel.min.y)),
                    Rect::from_min_max(pos2(screen.min.x, sel.max.y), screen.max),
                    Rect::from_min_max(pos2(screen.min.x, sel.min.y), pos2(sel.min.x, sel.max.y)),
                    Rect::from_min_max(pos2(sel.max.x, sel.min.y), pos2(screen.max.x, sel.max.y)),
                ] {
                    painter.rect_filled(band, 0.0, dim);
                }
                painter.rect_stroke(
                    sel,
                    CornerRadius::ZERO,
                    Stroke::new(1.0, Color32::from_black_alpha(90)),
                    StrokeKind::Outside,
                );
                painter.rect_stroke(
                    sel,
                    CornerRadius::ZERO,
                    Stroke::new(1.5, Color32::WHITE),
                    StrokeKind::Inside,
                );
                if !matches!(self.drag, Some(Drag::New { .. })) {
                    for c in [
                        sel.left_top(),
                        sel.right_top(),
                        sel.left_bottom(),
                        sel.right_bottom(),
                    ] {
                        painter.circle_filled(
                            c + vec2(0.0, 1.0),
                            HANDLE_R + 2.0,
                            Color32::from_black_alpha(70),
                        );
                        painter.circle_filled(c, HANDLE_R, Color32::WHITE);
                    }
                }
                self.size_tag(&painter, sel, screen);
            }
            None => {
                painter.rect_filled(screen, 0.0, dim);
            }
        }

        // Hint and toolbar fade while dragging, so they don't hide the area.
        let opacity = if dragging { 0.35 } else { 1.0 };
        let hint = if edges {
            "Drag to draw an area  ·  Drag inside to move  ·  Drag corners or edges to resize  ·  \
             Enter to capture  ·  Esc to close"
        } else {
            "Drag to draw an area  ·  Drag inside to move  ·  Drag corners to resize  ·  \
             Enter to capture  ·  Esc to close"
        };
        let mut faded = painter.clone();
        faded.set_opacity(opacity);
        let galley = faded.layout_no_wrap(hint.into(), FontId::proportional(13.0), Color32::WHITE);
        let pill = Rect::from_center_size(
            pos2(screen.center().x, screen.min.y + 36.0),
            galley.size() + vec2(28.0, 14.0),
        );
        faded.rect_filled(pill, CornerRadius::same(16), Color32::from_black_alpha(190));
        faded.galley(pill.center() - galley.size() / 2.0, galley, Color32::WHITE);

        let size_text = sel.map(|s| {
            let px = self.to_pixels(s, screen);
            format!("{} × {}", px.width, px.height)
        });
        let tool = self.toolbar(ui, panel, size_text, opacity, !dragging);

        // Cursor
        let cursor = match self.drag {
            Some(Drag::New { .. }) => CursorIcon::Crosshair,
            Some(Drag::Move { .. }) => CursorIcon::Grabbing,
            Some(Drag::Resize { hx, hy, .. }) => resize_cursor(hx, hy),
            None => match pointer {
                Some(p) if panel.contains(p) => CursorIcon::Default,
                Some(p) => match sel.map(|s| hit(s, p, edges)) {
                    Some(Hit::Handle(hx, hy)) => resize_cursor(hx, hy),
                    Some(Hit::Inside) => CursorIcon::Grab,
                    _ => CursorIcon::Crosshair,
                },
                None => CursorIcon::Crosshair,
            },
        };
        // Over the toolbar its buttons set the cursor themselves.
        if cursor != CursorIcon::Default {
            ctx.set_cursor_icon(cursor);
        }

        match tool {
            Some(Tool::Set(action)) => self.action = action,
            Some(Tool::Capture) => self.finish(PickOutcome::Capture(self.action), screen),
            Some(Tool::Close) => self.finish(PickOutcome::Closed, screen),
            None => {}
        }
        if self.done {
            return;
        }
        if escape || (cancel_click && !dragging) {
            self.finish(PickOutcome::Closed, screen);
        } else if enter && !dragging && sel.is_some() {
            self.finish(PickOutcome::Capture(self.action), screen);
        }
    }

    /// The area's size in pixels, next to its top-left corner.
    fn size_tag(&self, painter: &egui::Painter, sel: Rect, screen: Rect) {
        let px = self.to_pixels(sel, screen);
        let label = if self.aspect_ratio != AspectRatio::Auto {
            format!(
                "{} × {}  {}",
                px.width,
                px.height,
                self.aspect_ratio.short()
            )
        } else {
            format!("{} × {}", px.width, px.height)
        };
        let galley = painter.layout_no_wrap(label, FontId::monospace(12.0), Color32::WHITE);
        let size = galley.size() + vec2(14.0, 8.0);
        // Above the area when there is room, otherwise just inside it.
        let y = if sel.min.y - size.y - 8.0 >= screen.min.y {
            sel.min.y - size.y - 8.0
        } else {
            sel.min.y + HANDLE_R + 6.0
        };
        let x = (sel.min.x).clamp(screen.min.x + 4.0, (screen.max.x - size.x - 4.0).max(0.0));
        let tag = Rect::from_min_size(pos2(x, y), size);
        painter.rect_filled(tag, CornerRadius::same(6), Color32::from_black_alpha(200));
        painter.galley(tag.min + vec2(7.0, 4.0), galley, Color32::WHITE);
    }

    /// The floating toolbar: screenshot or record, the capture button, the
    /// area's size and a close button.
    fn toolbar(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        size_text: Option<String>,
        opacity: f32,
        interactive: bool,
    ) -> Option<Tool> {
        let mut painter = ui.painter().clone();
        painter.set_opacity(opacity);
        let mut out = None;

        painter.rect_filled(
            rect.translate(vec2(0.0, 3.0)).expand(2.0),
            CornerRadius::same(18),
            Color32::from_black_alpha(70),
        );
        painter.rect(
            rect,
            CornerRadius::same(16),
            Color32::from_rgb(32, 32, 35),
            Stroke::new(1.0, Color32::from_white_alpha(26)),
            StrokeKind::Inside,
        );

        // Screenshot | Record
        let seg = Rect::from_min_size(
            pos2(rect.left() + 14.0, rect.center().y - 21.0),
            vec2(220.0, 42.0),
        );
        painter.rect_filled(seg, CornerRadius::same(11), Color32::from_white_alpha(14));
        let options = [
            (
                PickAction::Screenshot,
                Icon::Screenshot,
                "Screenshot",
                "Take a screenshot of the area",
            ),
            (
                PickAction::Record,
                Icon::Record,
                "Record",
                "Record a video of the area",
            ),
        ];
        for (i, (action, icon, label, tip)) in options.into_iter().enumerate() {
            let r = Rect::from_min_size(
                seg.min + vec2(i as f32 * seg.width() / 2.0, 0.0),
                vec2(seg.width() / 2.0, seg.height()),
            )
            .shrink(3.0);
            let on = self.action == action;
            let resp = interactive
                .then(|| ui.interact(r, ui.scope_id().with(("pick-action", i)), Sense::click()));
            let hovered = resp.as_ref().is_some_and(|r| r.hovered());
            if on {
                painter.rect_filled(r, CornerRadius::same(8), Color32::from_white_alpha(44));
            } else if hovered {
                painter.rect_filled(r, CornerRadius::same(8), Color32::from_white_alpha(20));
            }
            let fg = if on {
                Color32::WHITE
            } else {
                Color32::from_white_alpha(170)
            };
            let font = FontId::new(12.5, theme::bold());
            let text_w = painter
                .layout_no_wrap(label.into(), font.clone(), fg)
                .size()
                .x;
            let start = r.center().x - (16.0 + 7.0 + text_w) / 2.0;
            let icon_rect =
                Rect::from_center_size(pos2(start + 8.0, r.center().y), Vec2::splat(16.0));
            let icon_color = if on && action == PickAction::Record {
                RECORD_RED
            } else {
                fg
            };
            icons::paint(&painter, icon_rect, icon, icon_color);
            painter.text(
                pos2(icon_rect.right() + 7.0, r.center().y),
                Align2::LEFT_CENTER,
                label,
                font,
                fg,
            );
            if let Some(resp) = resp {
                if hovered {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.on_hover_text(tip).clicked() {
                    out = Some(Tool::Set(action));
                }
            }
        }

        // Capture
        let c = rect.center();
        let enabled = size_text.is_some();
        let resp = interactive.then(|| {
            ui.interact(
                Rect::from_center_size(c, Vec2::splat(54.0)),
                ui.scope_id().with("pick-capture"),
                Sense::click(),
            )
        });
        let hovered = enabled && resp.as_ref().is_some_and(|r| r.hovered());
        let ring = Color32::from_white_alpha(if enabled { 235 } else { 70 });
        painter.circle_stroke(c, 24.0, Stroke::new(3.0, ring));
        let core = match self.action {
            PickAction::Screenshot => Color32::WHITE,
            PickAction::Record => RECORD_RED,
        };
        painter.circle_filled(
            c,
            if hovered { 19.0 } else { 17.5 },
            if enabled {
                core
            } else {
                core.gamma_multiply(0.3)
            },
        );
        if let Some(resp) = resp {
            if hovered {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let tip = match self.action {
                PickAction::Screenshot => "Take the screenshot (Enter)",
                PickAction::Record => "Start recording the area (Enter)",
            };
            if resp.on_hover_text(tip).clicked() && enabled {
                out = Some(Tool::Capture);
            }
        }

        // Close
        let close = Rect::from_center_size(pos2(rect.right() - 32.0, c.y), Vec2::splat(34.0));
        let resp = interactive
            .then(|| ui.interact(close, ui.scope_id().with("pick-close"), Sense::click()));
        let hovered = resp.as_ref().is_some_and(|r| r.hovered());
        painter.circle_filled(
            close.center(),
            17.0,
            Color32::from_white_alpha(if hovered { 40 } else { 16 }),
        );
        icons::paint(
            &painter,
            Rect::from_center_size(close.center(), Vec2::splat(13.0)),
            Icon::Close,
            Color32::WHITE,
        );
        if let Some(resp) = resp {
            if hovered {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.on_hover_text("Close (Esc)").clicked() {
                out = Some(Tool::Close);
            }
        }

        // Size of the area
        painter.text(
            pos2(close.left() - 14.0, c.y),
            Align2::RIGHT_CENTER,
            size_text.as_deref().unwrap_or("Draw an area"),
            FontId::monospace(13.0),
            Color32::from_white_alpha(200),
        );
        out
    }
}

/// Shows the selector's window while a picker is open.
pub(super) fn show(ctx: &egui::Context, shared: &Arc<Mutex<Option<RegionPicker>>>) {
    let (viewport_id, monitor, fullscreen) = {
        let guard = shared.lock();
        let Some(picker) = guard.as_ref().filter(|p| !p.done) else {
            return;
        };
        (
            picker.viewport_id,
            picker.monitor.clone(),
            picker.fullscreen,
        )
    };

    let (px, py) = monitor.logical_position();
    let (sw, sh) = monitor.logical_size();
    let mut builder = egui::ViewportBuilder::default()
        .with_title("Select an area")
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top()
        .with_icon(super::window_icon());
    builder = if fullscreen {
        builder.with_fullscreen(true)
    } else {
        builder
            .with_position(egui::pos2(px, py))
            .with_inner_size([sw, sh])
    };

    let shared = Arc::clone(shared);
    ctx.show_viewport_deferred(viewport_id, builder, move |rctx, _class| {
        let mut guard = shared.lock();
        let Some(picker) = guard.as_mut().filter(|p| !p.done) else {
            drop(guard);
            rctx.send_viewport_cmd(egui::ViewportCommand::Close);
            rctx.request_repaint_of(egui::ViewportId::ROOT);
            return;
        };
        if !picker.focused_once {
            picker.focused_once = true;
            rctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(rctx, |ui| picker.ui(ui));
        if picker.done {
            drop(guard);
            rctx.send_viewport_cmd(egui::ViewportCommand::Close);
            rctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    });
}

/// Cuts `region` (in pixels of a `monitor_w`×`monitor_h` display) out of a
/// snapshot of that display.
pub(super) fn crop_frame(
    frame: &PreviewFrame,
    region: Region,
    monitor_w: u32,
    monitor_h: u32,
) -> Option<PreviewFrame> {
    let sx = frame.width as f64 / monitor_w.max(1) as f64;
    let sy = frame.height as f64 / monitor_h.max(1) as f64;
    let x = ((region.x as f64 * sx).round() as u32).min(frame.width.saturating_sub(1));
    let y = ((region.y as f64 * sy).round() as u32).min(frame.height.saturating_sub(1));
    let width = ((region.width as f64 * sx).round() as u32).min(frame.width - x);
    let height = ((region.height as f64 * sy).round() as u32).min(frame.height - y);
    if width == 0 || height == 0 || frame.rgba.len() < (frame.width * frame.height * 4) as usize {
        return None;
    }
    let stride = frame.width as usize * 4;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for row in y..y + height {
        let start = row as usize * stride + x as usize * 4;
        rgba.extend_from_slice(&frame.rgba[start..start + width as usize * 4]);
    }
    Some(PreviewFrame {
        width,
        height,
        rgba,
    })
}

fn toolbar_rect(screen: Rect) -> Rect {
    let size = vec2(PANEL_SIZE.x.min(screen.width() - 16.0), PANEL_SIZE.y);
    Rect::from_center_size(
        pos2(screen.center().x, screen.max.y - 36.0 - size.y / 2.0),
        size,
    )
}

/// The first area on a display: half its size, centred, in the chosen
/// aspect ratio.
fn default_rect(screen: Rect, aspect_ratio: AspectRatio) -> Rect {
    let mut size = screen.size() / 2.0;
    if let Some((rw, rh)) = aspect_ratio.ratio() {
        let r = rw as f32 / rh as f32;
        if size.x / size.y > r {
            size.x = size.y * r;
        } else {
            size.y = size.x / r;
        }
    }
    Rect::from_center_size(screen.center(), size)
}

fn hit(sel: Rect, p: Pos2, edges: bool) -> Hit {
    for (hx, hy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
        let corner = pos2(
            if hx < 0 { sel.min.x } else { sel.max.x },
            if hy < 0 { sel.min.y } else { sel.max.y },
        );
        if p.distance(corner) <= HANDLE_HIT {
            return Hit::Handle(hx, hy);
        }
    }
    if edges {
        let in_x = p.x >= sel.min.x && p.x <= sel.max.x;
        let in_y = p.y >= sel.min.y && p.y <= sel.max.y;
        if in_y && (p.x - sel.min.x).abs() <= EDGE_HIT {
            return Hit::Handle(-1, 0);
        }
        if in_y && (p.x - sel.max.x).abs() <= EDGE_HIT {
            return Hit::Handle(1, 0);
        }
        if in_x && (p.y - sel.min.y).abs() <= EDGE_HIT {
            return Hit::Handle(0, -1);
        }
        if in_x && (p.y - sel.max.y).abs() <= EDGE_HIT {
            return Hit::Handle(0, 1);
        }
    }
    if sel.contains(p) {
        Hit::Inside
    } else {
        Hit::Outside
    }
}

fn resize_cursor(hx: i8, hy: i8) -> CursorIcon {
    match (hx, hy) {
        (0, _) => CursorIcon::ResizeVertical,
        (_, 0) => CursorIcon::ResizeHorizontal,
        (a, b) if a == b => CursorIcon::ResizeNwSe,
        _ => CursorIcon::ResizeNeSw,
    }
}

fn apply_drag(drag: Drag, p: Pos2, screen: Rect, aspect_ratio: AspectRatio) -> Rect {
    match drag {
        Drag::New { anchor, .. } => constrain_region_rect(anchor, p, screen, aspect_ratio),
        Drag::Move { orig, from } => {
            let d = p - from;
            // Keep the whole area on the display.
            let dx =
                d.x.max(screen.min.x - orig.min.x)
                    .min(screen.max.x - orig.max.x);
            let dy =
                d.y.max(screen.min.y - orig.min.y)
                    .min(screen.max.y - orig.max.y);
            orig.translate(vec2(dx, dy))
        }
        Drag::Resize { orig, hx, hy } => {
            if aspect_ratio.ratio().is_some() && hx != 0 && hy != 0 {
                let fixed = pos2(
                    if hx < 0 { orig.max.x } else { orig.min.x },
                    if hy < 0 { orig.max.y } else { orig.min.y },
                );
                return constrain_region_rect(fixed, p, screen, aspect_ratio);
            }
            let p = p.clamp(screen.min, screen.max);
            let (x0, x1) = match hx {
                -1 => (p.x, orig.max.x),
                1 => (orig.min.x, p.x),
                _ => (orig.min.x, orig.max.x),
            };
            let (y0, y1) = match hy {
                -1 => (p.y, orig.max.y),
                1 => (orig.min.y, p.y),
                _ => (orig.min.y, orig.max.y),
            };
            Rect::from_two_pos(pos2(x0, y0), pos2(x1, y1))
        }
    }
}

/// The area spanned from `a` to `b`, held to `aspect_ratio` and the display.
fn constrain_region_rect(a: Pos2, b: Pos2, screen: Rect, aspect_ratio: AspectRatio) -> Rect {
    let raw = Rect::from_two_pos(a, b);
    let constrained = if let Some((rw, rh)) = aspect_ratio.ratio() {
        let target_ratio = rw as f32 / rh as f32;
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let w = raw.width();
        let h = raw.height();
        let (cw, ch) = if w / h.max(1.0) >= target_ratio {
            (w, (w / target_ratio).max(2.0))
        } else {
            ((h * target_ratio).max(2.0), h)
        };
        Rect::from_two_pos(
            a,
            pos2(
                a.x + if dx >= 0.0 { cw } else { -cw },
                a.y + if dy >= 0.0 { ch } else { -ch },
            ),
        )
    } else {
        raw
    };
    constrained.intersect(screen)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        min: Pos2 { x: 0.0, y: 0.0 },
        max: Pos2 {
            x: 1000.0,
            y: 800.0,
        },
    };

    fn sel() -> Rect {
        Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 200.0))
    }

    #[test]
    fn presses_pick_handles_edges_inside_and_outside() {
        let s = sel();
        assert_eq!(hit(s, pos2(102.0, 98.0), true), Hit::Handle(-1, -1));
        assert_eq!(hit(s, pos2(299.0, 201.0), true), Hit::Handle(1, 1));
        assert_eq!(hit(s, pos2(300.0, 150.0), true), Hit::Handle(1, 0));
        assert_eq!(hit(s, pos2(200.0, 100.0), true), Hit::Handle(0, -1));
        assert_eq!(hit(s, pos2(300.0, 150.0), false), Hit::Inside);
        assert_eq!(hit(s, pos2(200.0, 150.0), true), Hit::Inside);
        assert_eq!(hit(s, pos2(500.0, 500.0), true), Hit::Outside);
    }

    #[test]
    fn resizing_past_the_opposite_side_flips_the_area() {
        let drag = Drag::Resize {
            orig: sel(),
            hx: -1,
            hy: 0,
        };
        let r = apply_drag(drag, pos2(400.0, 0.0), SCREEN, AspectRatio::Auto);
        assert_eq!(
            r,
            Rect::from_min_max(pos2(300.0, 100.0), pos2(400.0, 200.0))
        );
    }

    #[test]
    fn moving_keeps_the_area_on_the_display() {
        let drag = Drag::Move {
            orig: sel(),
            from: pos2(150.0, 150.0),
        };
        let r = apply_drag(drag, pos2(-500.0, 2000.0), SCREEN, AspectRatio::Auto);
        assert_eq!(r, Rect::from_min_max(pos2(0.0, 700.0), pos2(200.0, 800.0)));
    }

    #[test]
    fn corner_resize_keeps_the_aspect_ratio() {
        let drag = Drag::Resize {
            orig: Rect::from_min_max(pos2(100.0, 100.0), pos2(260.0, 190.0)),
            hx: 1,
            hy: 1,
        };
        let r = apply_drag(drag, pos2(420.0, 200.0), SCREEN, AspectRatio::Ratio16x9);
        assert_eq!(r.min, pos2(100.0, 100.0));
        assert!((r.width() / r.height() - 16.0 / 9.0).abs() < 0.01);
    }

    #[test]
    fn crop_takes_the_region_from_the_snapshot() {
        // A 4×2 frame whose pixels hold their own index.
        let rgba: Vec<u8> = (0..8u8).flat_map(|i| [i, i, i, 255]).collect();
        let frame = PreviewFrame {
            width: 4,
            height: 2,
            rgba,
        };
        let region = Region {
            x: 1,
            y: 0,
            width: 2,
            height: 2,
        };
        let out = crop_frame(&frame, region, 4, 2).unwrap();
        assert_eq!((out.width, out.height), (2, 2));
        let firsts: Vec<u8> = out.rgba.chunks(4).map(|p| p[0]).collect();
        assert_eq!(firsts, [1, 2, 5, 6]);
    }
}

/// Debug builds: `SCRODER_UI_SNAPSHOT_PICKER=1` draws the area selector over
/// the main window, on a made-up desktop, for interface snapshots.
pub(super) fn snapshot_preview(ctx: &egui::Context) {
    static PREVIEW: Mutex<Option<RegionPicker>> = Mutex::new(None);
    if !cfg!(debug_assertions) || std::env::var_os("SCRODER_UI_SNAPSHOT_PICKER").is_none() {
        return;
    }
    let screen = ctx.content_rect();
    let ppp = ctx.pixels_per_point();
    let (w, h) = (
        (screen.width() * ppp).round() as u32,
        (screen.height() * ppp).round() as u32,
    );
    let mut guard = PREVIEW.lock();
    let picker = guard.get_or_insert_with(|| {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let window = x > w / 8 && x < w * 5 / 8 && y > h / 6 && y < h * 3 / 4;
                let px = if window {
                    if y < h / 6 + 40 {
                        [52, 54, 60, 255]
                    } else {
                        [236, 238, 242, 255]
                    }
                } else {
                    [(40 + x * 60 / w) as u8, (60 + y * 80 / h) as u8, 120, 255]
                };
                rgba.extend_from_slice(&px);
            }
        }
        let monitor = DisplaySource {
            id: 0,
            index: 0,
            name: "Preview".into(),
            x: 0,
            y: 0,
            width: w,
            height: h,
            scale: ppp,
            refresh_hz: 60,
            primary: true,
        };
        let initial = Region {
            x: w / 5,
            y: h / 4,
            width: w * 2 / 5,
            height: h * 2 / 5,
        };
        RegionPicker::new(
            monitor,
            false,
            AspectRatio::Auto,
            Some(initial),
            PickAction::Record,
            PreviewFrame {
                width: w,
                height: h,
                rgba,
            },
        )
    });
    egui::Area::new(egui::Id::NULL.with("picker-preview"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            picker.ui(ui);
        });
}
