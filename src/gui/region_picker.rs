//! The on-screen area selector.
//!
//! A see-through window covers the display and dims everything outside the
//! chosen area, which stays clear so the live desktop shows through it. The
//! last area comes back already selected. Drag inside it to move it, drag one
//! of the eight handles (or anywhere along an edge) to resize it, or drag
//! anywhere else to draw a new one. Releasing the mouse only ends the drag:
//! the toolbar's Capture / Start Recording button or Enter takes the shot or
//! starts the recording, and Esc closes the selector while keeping the area.

use std::sync::Arc;

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke,
    StrokeKind, Vec2,
};
use parking_lot::Mutex;

use crate::icons::{self, Icon};
use crate::media::{AspectRatio, DisplaySource, Region};
use crate::theme::{self, pal};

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

pub(super) enum Tool {
    Set(PickAction),
    Capture,
    Cancel,
}

/// Everything outside the area: black at 10 % opacity.
const DIM: Color32 = Color32::from_black_alpha(26);
/// Radius of the round corner handles.
const CORNER_R: f32 = 7.0;
/// Length and thickness of the handles in the middle of each side.
const SIDE_HANDLE: Vec2 = vec2(22.0, 7.0);
/// How far from a corner or an edge a press still grabs it.
const CORNER_HIT: f32 = 14.0;
const EDGE_HIT: f32 = 8.0;
/// Smaller drags than this keep the previous area.
const MIN_SIDE: f32 = 8.0;
const PANEL_SIZE: Vec2 = vec2(640.0, 68.0);
const RECORD_RED: Color32 = Color32::from_rgb(229, 72, 77);
const RECORD_RED_HI: Color32 = Color32::from_rgb(242, 94, 99);
/// Frames to wait for a fullscreen window to reach its final size.
const SETTLE_FRAMES: u32 = 30;

pub(super) struct RegionPicker {
    viewport_id: egui::ViewportId,
    /// The display, in pixels. In fullscreen mode its size is measured from
    /// the window once it has settled.
    monitor: DisplaySource,
    fullscreen: bool,
    /// The windowing library's index of the display to cover, when known.
    monitor_index: Option<usize>,
    aspect_ratio: AspectRatio,
    /// The area to start from, and the pixel size of the display it was
    /// chosen on.
    initial: Option<(Region, (u32, u32))>,
    placed: bool,
    frames: u32,
    /// The selection, in the window's points.
    sel: Option<Rect>,
    drag: Option<Drag>,
    focused_once: bool,
    pub action: PickAction,
    pub done: bool,
    /// The area chosen, in pixels of `monitor_size()`, once done.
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
    ) -> Self {
        let space = (monitor.width, monitor.height);
        Self {
            viewport_id: egui::ViewportId::from_hash_of("scroder-region-picker"),
            monitor,
            fullscreen,
            monitor_index: None,
            aspect_ratio,
            initial: initial.filter(Region::is_valid).map(|r| (r, space)),
            placed: false,
            frames: 0,
            sel: None,
            drag: None,
            focused_once: false,
            action,
            done: false,
            region: None,
            outcome: PickOutcome::Closed,
        }
    }

    /// Covers the display with this index in the windowing library's list as
    /// a fullscreen window.
    pub(super) fn fullscreen_on(mut self, index: Option<usize>) -> Self {
        if index.is_some() {
            self.fullscreen = true;
            self.monitor_index = index;
        }
        self
    }

    /// The pixel size `region` is measured in.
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

    /// Places the starting area once the window has its final size.
    /// Returns false while it is still settling.
    fn settle(&mut self, ctx: &egui::Context, screen: Rect) -> bool {
        if self.placed {
            if self.fullscreen {
                self.measure(ctx, screen);
            }
            return true;
        }
        self.frames += 1;
        if self.fullscreen {
            let full = ctx.input(|i| {
                i.viewport()
                    .monitor_size
                    .is_some_and(|m| (m - screen.size()).length() < 2.0)
            });
            if !full && self.frames < SETTLE_FRAMES {
                return false;
            }
            self.measure(ctx, screen);
        }
        if screen.width() < 2.0 * MIN_SIDE || screen.height() < 2.0 * MIN_SIDE {
            return false;
        }
        self.placed = true;
        self.sel = Some(
            self.initial
                .map(|(r, space)| region_to_points(r, space, screen))
                .filter(|r| r.width() >= MIN_SIDE && r.height() >= MIN_SIDE)
                .unwrap_or_else(|| default_rect(screen, self.aspect_ratio)),
        );
        true
    }

    /// A fullscreen window covers the whole display: its size is the
    /// display's size.
    fn measure(&mut self, ctx: &egui::Context, screen: Rect) {
        let ppp = ctx.pixels_per_point();
        self.monitor.width = (screen.width() * ppp).round().max(2.0) as u32;
        self.monitor.height = (screen.height() * ppp).round().max(2.0) as u32;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        if !self.settle(&ctx, screen) {
            ctx.request_repaint();
            return;
        }

        let ratio = self.aspect_ratio;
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
                self.drag = Some(match self.sel.map(|s| (s, hit(s, p))) {
                    Some((orig, Hit::Handle(hx, hy))) => Drag::Resize { orig, hx, hy },
                    Some((orig, Hit::Inside)) => Drag::Move { orig, from: p },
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

        // Keyboard: capture, cancel, and nudge the area with the arrow keys.
        let (enter, escape, right_click, nudge) = ctx.input(|i| {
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
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape) || i.viewport().close_requested(),
                i.pointer.secondary_clicked(),
                nudge,
            )
        });
        if nudge != Vec2::ZERO && self.drag.is_none() {
            if let Some(sel) = self.sel {
                let drag = Drag::Move {
                    orig: sel,
                    from: sel.min,
                };
                self.sel = Some(apply_drag(drag, sel.min + nudge, screen, ratio));
            }
        }

        let dragging = self.drag.is_some();
        let painter = ui.painter().clone();
        let sel = self.sel.filter(|s| s.width() > 0.0 && s.height() > 0.0);

        // The hint at the top of the screen; laid out first so the size tag
        // can keep clear of it.
        let finish = match self.action {
            PickAction::Screenshot => "Enter to capture",
            PickAction::Record => "Enter to start recording",
        };
        let hint = format!(
            "Drag to select an area  ·  Drag inside it to move it  ·  Drag the handles to resize  \
             ·  {finish}  ·  Esc to cancel"
        );
        let galley = painter.layout_no_wrap(hint, FontId::proportional(13.0), Color32::WHITE);
        let pill = Rect::from_center_size(
            pos2(screen.center().x, screen.min.y + 36.0),
            galley.size() + vec2(28.0, 14.0),
        );
        match sel {
            Some(sel) => {
                // Dim around the area; the area itself stays clear.
                for band in [
                    Rect::from_min_max(screen.min, pos2(screen.max.x, sel.min.y)),
                    Rect::from_min_max(pos2(screen.min.x, sel.max.y), screen.max),
                    Rect::from_min_max(pos2(screen.min.x, sel.min.y), pos2(sel.min.x, sel.max.y)),
                    Rect::from_min_max(pos2(sel.max.x, sel.min.y), pos2(screen.max.x, sel.max.y)),
                ] {
                    painter.rect_filled(band, 0.0, DIM);
                }
                paint_frame(&painter, sel, !matches!(self.drag, Some(Drag::New { .. })));
                self.size_tag(&painter, sel, screen, pill);
            }
            None => {
                painter.rect_filled(screen, 0.0, DIM);
            }
        }

        // The hint and the toolbar fade while dragging so the area stays
        // in view.
        let opacity = if dragging { 0.35 } else { 1.0 };
        let mut faded = painter.clone();
        faded.set_opacity(opacity);
        faded.rect_filled(pill, CornerRadius::same(crate::theme::RADIUS_PANEL), Color32::from_black_alpha(200));
        faded.galley(pill.center() - galley.size() / 2.0, galley, Color32::WHITE);

        let size_text = sel.map(|s| {
            let px = self.to_pixels(s, screen);
            format!("{} × {}", px.width, px.height)
        });
        let tool = capture_toolbar(ui, panel, self.action, "area", size_text, opacity, !dragging);

        let cursor = match self.drag {
            Some(Drag::New { .. }) => CursorIcon::Crosshair,
            Some(Drag::Move { .. }) => CursorIcon::Grabbing,
            Some(Drag::Resize { hx, hy, .. }) => resize_cursor(hx, hy),
            None => match pointer {
                Some(p) if panel.contains(p) => CursorIcon::Default,
                Some(p) => match sel.map(|s| hit(s, p)) {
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
            Some(Tool::Cancel) => self.finish(PickOutcome::Closed, screen),
            None => {}
        }
        if self.done {
            return;
        }
        if escape || (right_click && !dragging) {
            self.finish(PickOutcome::Closed, screen);
        } else if enter && !dragging && sel.is_some() {
            self.finish(PickOutcome::Capture(self.action), screen);
        }
    }

    /// The area's size in pixels, next to its top-left corner and clear of
    /// the `hint` at the top of the screen.
    fn size_tag(&self, painter: &egui::Painter, sel: Rect, screen: Rect, hint: Rect) {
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
        let x = sel
            .min
            .x
            .clamp(screen.min.x + 4.0, (screen.max.x - size.x - 4.0).max(0.0));
        let clear = |y: f32| !Rect::from_min_size(pos2(x, y), size).intersects(hint.expand(4.0));
        // Above the area when there is room, otherwise just inside it, and
        // below the hint when the hint is in the way.
        let above = sel.min.y - size.y - 10.0;
        let inside = sel.min.y + CORNER_R + 8.0;
        let y = if above >= screen.min.y && clear(above) {
            above
        } else if clear(inside) {
            inside
        } else {
            hint.max.y + 8.0
        };
        let tag = Rect::from_min_size(pos2(x, y), size);
        painter.rect_filled(tag, CornerRadius::same(6), Color32::from_black_alpha(210));
        painter.galley(tag.min + vec2(7.0, 4.0), galley, Color32::WHITE);
    }

}

/// The floating toolbar of the area and window selectors: screenshot or
/// record, a short description of what is selected (`None` while nothing
/// is), cancel, and the button that captures or starts recording. `noun`
/// names what is captured: "area" or "window".
pub(super) fn capture_toolbar(
    ui: &mut egui::Ui,
    rect: Rect,
    action_now: PickAction,
    noun: &str,
    size_text: Option<String>,
    opacity: f32,
    interactive: bool,
) -> Option<Tool> {
    let p = pal();
    let mut painter = ui.painter().clone();
    painter.set_opacity(opacity);
    let mut out = None;

    painter.rect_filled(
        rect.translate(vec2(0.0, 3.0)).expand(2.0),
        CornerRadius::same(crate::theme::RADIUS_PANEL + 2),
        Color32::from_black_alpha(80),
    );
    painter.rect(
        rect,
        CornerRadius::same(crate::theme::RADIUS_PANEL),
        Color32::from_rgb(30, 30, 34),
        Stroke::new(1.0, Color32::from_white_alpha(28)),
        StrokeKind::Inside,
    );
    let cy = rect.center().y;

    // Screenshot | Record
    let seg = Rect::from_min_size(pos2(rect.left() + 13.0, cy - 21.0), vec2(224.0, 42.0));
    painter.rect_filled(seg, CornerRadius::same(crate::theme::RADIUS), Color32::from_white_alpha(14));
    let options = [
        (
            PickAction::Screenshot,
            Icon::Screenshot,
            "Screenshot",
            &format!("Take a screenshot of the {noun}"),
        ),
        (
            PickAction::Record,
            Icon::Record,
            "Record",
            &format!("Record a video of the {noun}"),
        ),
    ];
    for (i, (action, icon, label, tip)) in options.into_iter().enumerate() {
        let r = Rect::from_min_size(
            seg.min + vec2(i as f32 * seg.width() / 2.0, 0.0),
            vec2(seg.width() / 2.0, seg.height()),
        )
        .shrink(3.0);
        let on = action_now == action;
        let resp = interactive
            .then(|| ui.interact(r, ui.scope_id().with(("pick-mode", i)), Sense::click()));
        let hovered = resp.as_ref().is_some_and(|r| r.hovered());
        if on {
            painter.rect_filled(r, CornerRadius::same(crate::theme::RADIUS), Color32::from_white_alpha(44));
        } else if hovered {
            painter.rect_filled(r, CornerRadius::same(crate::theme::RADIUS), Color32::from_white_alpha(20));
        }
        let fg = if on {
            Color32::WHITE
        } else {
            Color32::from_white_alpha(170)
        };
        let icon_color = if on && action == PickAction::Record {
            RECORD_RED
        } else {
            fg
        };
        icon_label(&painter, r, icon, icon_color, label, fg);
        if let Some(resp) = resp {
            if hovered {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.on_hover_text(tip).clicked() {
                out = Some(Tool::Set(action));
            }
        }
    }

    // Capture / Start Recording
    let enabled = size_text.is_some();
    let main = Rect::from_min_size(
        pos2(rect.right() - 13.0 - 176.0, cy - 21.0),
        vec2(176.0, 42.0),
    );
    let resp = interactive
        .then(|| ui.interact(main, ui.scope_id().with("pick-capture"), Sense::click()));
    let hovered = enabled && resp.as_ref().is_some_and(|r| r.hovered());
    let (fill, fill_hi, icon, label, tip) = match action_now {
        PickAction::Screenshot => (
            p.accent,
            p.accent_hover,
            Icon::Screenshot,
            "Capture",
            &format!("Save a screenshot of the {noun} (Enter)"),
        ),
        PickAction::Record => (
            RECORD_RED,
            RECORD_RED_HI,
            Icon::Record,
            "Start Recording",
            &format!("Start recording the {noun} (Enter)"),
        ),
    };
    let fill = if !enabled {
        fill.gamma_multiply(0.35)
    } else if hovered {
        fill_hi
    } else {
        fill
    };
    painter.rect_filled(main, CornerRadius::same(crate::theme::RADIUS), fill);
    let fg = Color32::from_white_alpha(if enabled { 255 } else { 120 });
    icon_label(&painter, main, icon, fg, label, fg);
    if let Some(resp) = resp {
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let resp = if enabled {
            resp.on_hover_text(tip)
        } else {
            resp.on_hover_text(format!("Select an {noun} first"))
        };
        if resp.clicked() && enabled {
            out = Some(Tool::Capture);
        }
    }

    // Cancel
    let cancel =
        Rect::from_min_size(pos2(main.left() - 10.0 - 42.0, cy - 21.0), vec2(42.0, 42.0));
    let resp = interactive
        .then(|| ui.interact(cancel, ui.scope_id().with("pick-cancel"), Sense::click()));
    let hovered = resp.as_ref().is_some_and(|r| r.hovered());
    painter.rect_filled(
        cancel,
        CornerRadius::same(crate::theme::RADIUS),
        Color32::from_white_alpha(if hovered { 40 } else { 16 }),
    );
    icons::paint(
        &painter,
        Rect::from_center_size(cancel.center(), Vec2::splat(14.0)),
        Icon::Close,
        Color32::WHITE,
    );
    if let Some(resp) = resp {
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.on_hover_text("Cancel (Esc)").clicked() {
            out = Some(Tool::Cancel);
        }
    }

    // Size of the area, between the mode switch and the buttons.
    let mut job = egui::text::LayoutJob::simple_singleline(
        size_text.unwrap_or_else(|| "Nothing selected".into()),
        FontId::monospace(13.0),
        Color32::from_white_alpha(200),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(
        (cancel.left() - seg.right() - 20.0).max(20.0),
    );
    let galley = painter.layout_job(job);
    painter.galley(
        pos2((seg.right() + cancel.left()) / 2.0, cy) - galley.size() / 2.0,
        galley,
        Color32::from_white_alpha(200),
    );
    out
}

/// An icon followed by a label, centred in `rect`.
fn icon_label(
    painter: &egui::Painter,
    rect: Rect,
    icon: Icon,
    icon_color: Color32,
    label: &str,
    color: Color32,
) {
    let font = FontId::new(12.5, theme::bold());
    let galley = painter.layout_no_wrap(label.into(), font, color);
    let start = rect.center().x - (16.0 + 7.0 + galley.size().x) / 2.0;
    let icon_rect = Rect::from_center_size(pos2(start + 8.0, rect.center().y), Vec2::splat(16.0));
    icons::paint(painter, icon_rect, icon, icon_color);
    painter.galley(
        pos2(
            icon_rect.right() + 7.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
}

/// The area's outline with handles at its corners and in the middle of each
/// side. A dark line around the white one keeps it visible on light content.
fn paint_frame(painter: &egui::Painter, sel: Rect, handles: bool) {
    let shadow = Color32::from_black_alpha(110);
    painter.rect_stroke(
        sel,
        CornerRadius::ZERO,
        Stroke::new(1.0, shadow),
        StrokeKind::Outside,
    );
    painter.rect_stroke(
        sel,
        CornerRadius::ZERO,
        Stroke::new(2.0, Color32::WHITE),
        StrokeKind::Inside,
    );
    if !handles {
        return;
    }
    let accent = pal().accent;
    for c in [
        sel.left_top(),
        sel.right_top(),
        sel.left_bottom(),
        sel.right_bottom(),
    ] {
        painter.circle_filled(c + vec2(0.0, 1.0), CORNER_R + 2.0, shadow);
        painter.circle(c, CORNER_R, Color32::WHITE, Stroke::new(2.0, accent));
    }
    let (w, t) = (SIDE_HANDLE.x, SIDE_HANDLE.y);
    for (center, size) in [
        (sel.center_top(), vec2(w, t)),
        (sel.center_bottom(), vec2(w, t)),
        (sel.left_center(), vec2(t, w)),
        (sel.right_center(), vec2(t, w)),
    ] {
        // Only when the side is long enough to hold it clear of the corners.
        let room = if size.x > size.y {
            sel.width()
        } else {
            sel.height()
        };
        if room < w + 4.0 * CORNER_R {
            continue;
        }
        let r = Rect::from_center_size(center, size);
        painter.rect_filled(
            r.expand(1.5).translate(vec2(0.0, 1.0)),
            CornerRadius::same(5),
            shadow,
        );
        painter.rect(
            r,
            CornerRadius::same(4),
            Color32::WHITE,
            Stroke::new(1.5, accent),
            StrokeKind::Outside,
        );
    }
}

/// Shows the selector's window while a picker is open.
pub(super) fn show(ctx: &egui::Context, shared: &Arc<Mutex<Option<RegionPicker>>>) {
    let (viewport_id, monitor, fullscreen, monitor_index) = {
        let guard = shared.lock();
        let Some(picker) = guard.as_ref() else {
            return;
        };
        (
            picker.viewport_id,
            picker.monitor.clone(),
            picker.fullscreen,
            picker.monitor_index,
        )
    };

    let (px, py) = monitor.logical_position();
    let (sw, sh) = monitor.logical_size();
    // Not marked unresizable: window managers refuse to make fixed-size
    // windows fullscreen.
    let builder = egui::ViewportBuilder::default()
        .with_title(crate::REGION_PICKER_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_icon(super::window_icon());
    let placed = builder
        .clone()
        .with_position(egui::pos2(px, py))
        .with_inner_size([sw, sh]);
    let builder = match (fullscreen, monitor_index) {
        (true, Some(index)) => placed.with_monitor(index),
        (true, None) => builder.with_fullscreen(true),
        (false, _) => placed,
    };

    let shared = Arc::clone(shared);
    ctx.show_viewport_deferred(viewport_id, builder, move |rctx, _class| {
        let mut guard = shared.lock();
        let open = match guard.as_mut() {
            Some(picker) if !picker.done => {
                if !picker.focused_once {
                    picker.focused_once = true;
                    rctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(rctx, |ui| picker.ui(ui));
                !picker.done
            }
            _ => false,
        };
        drop(guard);
        if !open {
            // The window goes away once the main window stops showing it.
            // Until then it paints nothing and lets every click through, so
            // it can never cover the screen.
            rctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(true));
            rctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            rctx.send_viewport_cmd(egui::ViewportCommand::Close);
            rctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    });
}

/// `region`, measured on a `space` pixel display, in the window's points.
fn region_to_points(region: Region, space: (u32, u32), screen: Rect) -> Rect {
    let sx = screen.width() / space.0.max(1) as f32;
    let sy = screen.height() / space.1.max(1) as f32;
    Rect::from_min_size(
        pos2(
            screen.min.x + region.x as f32 * sx,
            screen.min.y + region.y as f32 * sy,
        ),
        vec2(region.width as f32 * sx, region.height as f32 * sy),
    )
    .intersect(screen)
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

fn hit(sel: Rect, p: Pos2) -> Hit {
    for (hx, hy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
        let corner = pos2(
            if hx < 0 { sel.min.x } else { sel.max.x },
            if hy < 0 { sel.min.y } else { sel.max.y },
        );
        if p.distance(corner) <= CORNER_HIT {
            return Hit::Handle(hx, hy);
        }
    }
    let in_x = p.x >= sel.min.x - EDGE_HIT && p.x <= sel.max.x + EDGE_HIT;
    let in_y = p.y >= sel.min.y - EDGE_HIT && p.y <= sel.max.y + EDGE_HIT;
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
            let p = p.clamp(screen.min, screen.max);
            if let Some((rw, rh)) = aspect_ratio.ratio() {
                if hx != 0 && hy != 0 {
                    let fixed = pos2(
                        if hx < 0 { orig.max.x } else { orig.min.x },
                        if hy < 0 { orig.max.y } else { orig.min.y },
                    );
                    return constrain_region_rect(fixed, p, screen, aspect_ratio);
                }
                return resize_side_with_ratio(orig, hx, hy, p, screen, rw as f32 / rh as f32);
            }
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

/// Dragging one side with a fixed aspect ratio: the opposite side stays put
/// and the other dimension grows or shrinks about the area's centre line.
fn resize_side_with_ratio(orig: Rect, hx: i8, hy: i8, p: Pos2, screen: Rect, ratio: f32) -> Rect {
    if hx != 0 {
        let fixed = if hx < 0 { orig.max.x } else { orig.min.x };
        let left = p.x < fixed;
        let cy = orig.center().y;
        let max_h = 2.0 * (cy - screen.min.y).min(screen.max.y - cy);
        let max_w = if left {
            fixed - screen.min.x
        } else {
            screen.max.x - fixed
        };
        let w = (p.x - fixed).abs().min(max_w).min(max_h * ratio);
        let h = w / ratio;
        let x = if left { fixed - w } else { fixed };
        Rect::from_min_size(pos2(x, cy - h / 2.0), vec2(w, h))
    } else {
        let fixed = if hy < 0 { orig.max.y } else { orig.min.y };
        let up = p.y < fixed;
        let cx = orig.center().x;
        let max_w = 2.0 * (cx - screen.min.x).min(screen.max.x - cx);
        let max_h = if up {
            fixed - screen.min.y
        } else {
            screen.max.y - fixed
        };
        let h = (p.y - fixed).abs().min(max_h).min(max_w / ratio);
        let w = h * ratio;
        let y = if up { fixed - h } else { fixed };
        Rect::from_min_size(pos2(cx - w / 2.0, y), vec2(w, h))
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
        let action = match std::env::var("SCRODER_UI_SNAPSHOT_PICKER").as_deref() {
            Ok("screenshot") => PickAction::Screenshot,
            _ => PickAction::Record,
        };
        RegionPicker::new(monitor, false, AspectRatio::Auto, Some(initial), action)
    });
    egui::Area::new(egui::Id::NULL.with("picker-preview"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            picker.ui(ui);
        });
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
    fn presses_pick_handles_sides_inside_and_outside() {
        let s = sel();
        assert_eq!(hit(s, pos2(102.0, 98.0)), Hit::Handle(-1, -1));
        assert_eq!(hit(s, pos2(299.0, 201.0)), Hit::Handle(1, 1));
        assert_eq!(hit(s, pos2(300.0, 150.0)), Hit::Handle(1, 0));
        assert_eq!(hit(s, pos2(95.0, 150.0)), Hit::Handle(-1, 0));
        assert_eq!(hit(s, pos2(200.0, 100.0)), Hit::Handle(0, -1));
        assert_eq!(hit(s, pos2(200.0, 205.0)), Hit::Handle(0, 1));
        assert_eq!(hit(s, pos2(200.0, 150.0)), Hit::Inside);
        assert_eq!(hit(s, pos2(500.0, 500.0)), Hit::Outside);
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
    fn every_handle_keeps_the_aspect_ratio() {
        let orig = Rect::from_min_max(pos2(100.0, 100.0), pos2(260.0, 190.0));
        for (hx, hy, p) in [
            (1, 1, pos2(420.0, 200.0)),
            (1, 0, pos2(420.0, 150.0)),
            (0, 1, pos2(180.0, 400.0)),
            (-1, 0, pos2(20.0, 150.0)),
        ] {
            let drag = Drag::Resize { orig, hx, hy };
            let r = apply_drag(drag, p, SCREEN, AspectRatio::Ratio16x9);
            assert!(
                (r.width() / r.height() - 16.0 / 9.0).abs() < 0.01,
                "{hx},{hy}: {r:?}"
            );
            assert!(SCREEN.contains_rect(r), "{hx},{hy}: {r:?}");
        }
    }

    #[test]
    fn side_resize_with_a_ratio_keeps_the_opposite_side() {
        let orig = Rect::from_min_max(pos2(100.0, 100.0), pos2(260.0, 190.0));
        let drag = Drag::Resize { orig, hx: 1, hy: 0 };
        let r = apply_drag(drag, pos2(420.0, 150.0), SCREEN, AspectRatio::Ratio16x9);
        assert_eq!(r.min.x, 100.0);
        assert_eq!(r.max.x, 420.0);
        assert!((r.center().y - orig.center().y).abs() < 0.01);
    }

    #[test]
    fn saved_area_maps_onto_a_display_of_another_size() {
        let region = Region {
            x: 960,
            y: 540,
            width: 960,
            height: 540,
        };
        let r = region_to_points(
            region,
            (1920, 1080),
            Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0)),
        );
        assert_eq!(
            r,
            Rect::from_min_max(pos2(640.0, 360.0), pos2(1280.0, 720.0))
        );
    }
}
