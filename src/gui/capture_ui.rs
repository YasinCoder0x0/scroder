//! Capture modes (whole screen, a window or a region) and the floating
//! capture card.
//!
//! The card lives in its own always-on-top window and shares only
//! `LiveCapture` with the main window. Changes made on the card (capture mode,
//! audio and camera inputs) travel back as `CardRequest`s, and the main window
//! publishes what the card shows as `CardInfo`.

use std::time::Duration;

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke,
    StrokeKind, Vec2,
};

use super::{App, TargetMode};
use crate::icons::{self, Icon};
use crate::theme::{self, pal};

/// What the next recording or screenshot captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptureMode {
    Screen,
    Window,
    Region,
}

impl CaptureMode {
    pub(super) const ALL: [CaptureMode; 3] = [
        CaptureMode::Screen,
        CaptureMode::Window,
        CaptureMode::Region,
    ];

    fn label(self) -> &'static str {
        match self {
            CaptureMode::Screen => "Screen",
            CaptureMode::Window => "Window",
            CaptureMode::Region => "Region",
        }
    }

    fn title(self) -> &'static str {
        match self {
            CaptureMode::Screen => "Full Screen",
            CaptureMode::Window => "Window",
            CaptureMode::Region => "Region",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            CaptureMode::Screen => "An entire display",
            CaptureMode::Window => "One application window",
            CaptureMode::Region => "A custom area you draw",
        }
    }

    fn icon(self) -> Icon {
        match self {
            CaptureMode::Screen => Icon::Monitor,
            CaptureMode::Window => Icon::Window,
            CaptureMode::Region => Icon::Crop,
        }
    }
}

/// A change asked for on the floating card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CardRequest {
    Mode(CaptureMode),
    SystemAudio,
    Microphone,
    Camera,
}

/// What the floating card shows about the capture setup.
#[derive(Clone, Debug)]
pub(super) struct CardInfo {
    pub mode: CaptureMode,
    pub modes: [bool; 3],
    pub system_audio: Option<bool>,
    pub microphone: bool,
    pub camera: Option<bool>,
}

impl Default for CardInfo {
    fn default() -> Self {
        Self {
            mode: CaptureMode::Screen,
            modes: [true, false, false],
            system_audio: None,
            microphone: false,
            camera: None,
        }
    }
}

impl App {
    pub(super) fn capture_mode(&self) -> CaptureMode {
        match self.mode {
            TargetMode::Window => CaptureMode::Window,
            TargetMode::Monitor if self.region_active() => CaptureMode::Region,
            TargetMode::Monitor => CaptureMode::Screen,
        }
    }

    fn mode_available(&self, mode: CaptureMode) -> bool {
        match mode {
            CaptureMode::Screen => true,
            CaptureMode::Window => self.caps.window_capture,
            CaptureMode::Region => self.caps.region_capture,
        }
    }

    pub(super) fn set_capture_mode(&mut self, mode: CaptureMode, ctx: &egui::Context) {
        if !self.mode_available(mode) || self.is_busy() {
            return;
        }
        let before = self.capture_mode();
        match mode {
            CaptureMode::Screen => {
                self.mode = TargetMode::Monitor;
                self.region_enabled = false;
            }
            CaptureMode::Window => {
                self.mode = TargetMode::Window;
                self.region_enabled = false;
                if !self.caps.portal_source && before != CaptureMode::Window {
                    self.refresh_windows();
                }
            }
            CaptureMode::Region => {
                self.mode = TargetMode::Monitor;
                self.region_enabled = true;
                // Choose the area right away; choosing Region again adjusts it.
                self.start_region_picker(ctx);
            }
        }
    }

    /// Three large tiles choosing what to capture, shared by recording and
    /// screenshots.
    pub(super) fn capture_mode_tiles(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let current = self.capture_mode();
        let gap = 8.0;
        let width = ((ui.available_width() - gap * 2.0) / 3.0).max(90.0);
        let height = 64.0;
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for mode in CaptureMode::ALL {
                let available = self.mode_available(mode);
                let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
                let active = current == mode;
                let hovered = resp.hovered() && available;
                let (fill, stroke) = if active {
                    (p.accent_tint, Stroke::new(1.5, p.accent))
                } else if hovered {
                    (p.surface_hover, Stroke::new(1.0, p.border_hi))
                } else {
                    (p.surface_elevated, Stroke::new(1.0, p.border))
                };
                ui.painter().rect(
                    rect,
                    CornerRadius::same(8),
                    fill,
                    stroke,
                    StrokeKind::Inside,
                );
                let badge = Rect::from_center_size(
                    pos2(rect.left() + 26.0, rect.center().y),
                    Vec2::splat(34.0),
                );
                ui.painter().rect_filled(
                    badge,
                    CornerRadius::same(8),
                    if active { p.accent } else { p.surface_active },
                );
                let fg = if !available {
                    p.muted_dim
                } else if active {
                    Color32::WHITE
                } else {
                    p.text_soft
                };
                icons::paint(ui.painter(), badge.shrink(8.5), mode.icon(), fg);
                let text_x = badge.right() + 10.0;
                ui.painter().text(
                    pos2(text_x, rect.center().y - 8.0),
                    Align2::LEFT_CENTER,
                    mode.title(),
                    FontId::new(13.0, theme::bold()),
                    if available { p.text } else { p.muted_dim },
                );
                let hint = if available {
                    mode.hint()
                } else {
                    "Not available here"
                };
                let mut job = egui::text::LayoutJob::simple_singleline(
                    hint.to_string(),
                    FontId::proportional(11.0),
                    p.muted,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(
                    (rect.right() - text_x - 8.0).max(20.0),
                );
                let galley = ui.painter().layout_job(job);
                ui.painter()
                    .galley(pos2(text_x, rect.center().y + 2.0), galley, p.muted);
                if active {
                    ui.painter().circle_filled(
                        pos2(rect.right() - 12.0, rect.top() + 12.0),
                        3.5,
                        p.accent_hi,
                    );
                }
                if hovered {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                let tip = match mode {
                    CaptureMode::Screen => "Capture a whole display",
                    CaptureMode::Window => "Capture a single application window",
                    CaptureMode::Region => {
                        "Choose the area to capture on screen (click again to adjust it)"
                    }
                };
                if resp.on_hover_text(tip).clicked() && available {
                    picked = Some(mode);
                }
            }
        });
        if let Some(mode) = picked {
            self.set_capture_mode(mode, ui.ctx());
        }
    }

    /// Applies requests from the floating card and publishes what it shows.
    pub(super) fn sync_capture_card(&mut self, ctx: &egui::Context) {
        let requests = std::mem::take(&mut self.live.lock().card_requests);
        let had_requests = !requests.is_empty();
        for request in requests {
            match request {
                CardRequest::Mode(mode) => self.set_capture_mode(mode, ctx),
                CardRequest::SystemAudio if self.caps.system_audio => {
                    self.system_audio = !self.system_audio
                }
                CardRequest::Microphone => self.microphone = !self.microphone,
                CardRequest::Camera if !self.webcam_devices.is_empty() => {
                    self.webcam_enabled = !self.webcam_enabled
                }
                _ => {}
            }
        }

        let info = CardInfo {
            mode: self.capture_mode(),
            modes: CaptureMode::ALL.map(|m| self.mode_available(m)),
            system_audio: self.caps.system_audio.then_some(self.system_audio),
            microphone: self.microphone,
            camera: (!self.webcam_devices.is_empty()).then_some(self.webcam_enabled),
        };

        // Keep the waiting card's recording options in step with the setup.
        let refresh = {
            let l = self.live.lock();
            l.ready.is_some() && !l.is_active_session()
        };
        if refresh && (had_requests || self.card_refresh.elapsed() > Duration::from_millis(400)) {
            self.card_refresh = std::time::Instant::now();
            if let Ok(options) = self.build_options() {
                self.prepare_live_card(options);
            }
        }
        let mut l = self.live.lock();
        l.card = info;
        if had_requests {
            ctx.request_repaint_of(egui::ViewportId::from_hash_of("scroder-recording-bar"));
        }
    }
}

// ---------------------------------------------------------------------------
// Floating card
// ---------------------------------------------------------------------------

/// The card's size in each state.
pub(super) const CARD_SIZE: Vec2 = vec2(664.0, 136.0);
const HEADER_H: f32 = 32.0;
const RECORD_RED: Color32 = Color32::from_rgb(229, 72, 77);
const RECORD_RED_HI: Color32 = Color32::from_rgb(242, 94, 99);

/// What the card shows this frame.
pub(super) enum CardView {
    Ready {
        summary: String,
        fps: u32,
    },
    Countdown(u8),
    Busy {
        title: &'static str,
        detail: &'static str,
    },
    Recording {
        elapsed: Duration,
        paused: bool,
        size: String,
        fps: f32,
    },
    Saved {
        name: String,
    },
}

/// Buttons clicked on the card this frame.
#[derive(Default)]
pub(super) struct CardActions {
    pub start: bool,
    pub restart: bool,
    pub pause: bool,
    pub stop: bool,
    pub shot: bool,
    pub cancel_countdown: bool,
    pub minimize: bool,
    pub close: bool,
    pub edit: bool,
    pub reveal: bool,
    pub dismiss: bool,
    pub request: Option<CardRequest>,
}

/// A tile with an icon over a short label (capture modes and inputs).
fn card_tile(
    ui: &mut egui::Ui,
    rect: Rect,
    icon: Icon,
    label: &str,
    active: bool,
    enabled: bool,
    crossed: bool,
    tip: &str,
) -> bool {
    let p = pal();
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("card-tile", label)),
        Sense::click(),
    );
    let hovered = resp.hovered() && enabled;
    let (fill, stroke) = if active && enabled {
        (p.accent_tint, Stroke::new(1.5, p.accent))
    } else if hovered {
        (p.surface_hover, Stroke::new(1.0, p.border_hi))
    } else {
        (p.surface_elevated, Stroke::new(1.0, p.border_soft))
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        fill,
        stroke,
        StrokeKind::Inside,
    );
    let fg = if !enabled {
        p.muted_dim
    } else if active {
        p.accent_hi
    } else {
        p.muted
    };
    let icon_rect =
        Rect::from_center_size(pos2(rect.center().x, rect.top() + 22.0), Vec2::splat(20.0));
    icons::paint(ui.painter(), icon_rect, icon, fg);
    if crossed {
        ui.painter().line_segment(
            [
                icon_rect.left_bottom() + vec2(1.0, -1.0),
                icon_rect.right_top() + vec2(-1.0, 1.0),
            ],
            Stroke::new(1.6, fg),
        );
    }
    ui.painter().text(
        pos2(rect.center().x, rect.bottom() - 13.0),
        Align2::CENTER_CENTER,
        label,
        FontId::new(11.0, theme::bold()),
        if active && enabled { p.text } else { fg },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tip).clicked() && enabled
}

/// A round button with an icon and a caption underneath.
fn round_button(
    ui: &mut egui::Ui,
    center: Pos2,
    radius: f32,
    fill: Color32,
    fill_hover: Color32,
    icon: Icon,
    icon_color: Color32,
    caption: &str,
    tip: &str,
) -> bool {
    let p = pal();
    let hit = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let resp = ui.interact(
        hit,
        ui.scope_id().with(("card-round", caption)),
        Sense::click(),
    );
    let hovered = resp.hovered();
    ui.painter().circle(
        center,
        radius,
        if hovered { fill_hover } else { fill },
        Stroke::new(
            1.0,
            Color32::from_white_alpha(if hovered { 40 } else { 22 }),
        ),
    );
    let s = (radius * 0.75).max(14.0);
    icons::paint(
        ui.painter(),
        Rect::from_center_size(center, Vec2::splat(s)),
        icon,
        icon_color,
    );
    ui.painter().text(
        pos2(center.x, center.y + radius + 11.0),
        Align2::CENTER_CENTER,
        caption,
        FontId::new(10.5, theme::bold()),
        if hovered { p.text } else { p.muted },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tip).clicked()
}

/// The big record button: a red disc with a white core.
fn record_button(ui: &mut egui::Ui, center: Pos2, radius: f32) -> bool {
    let p = pal();
    let hit = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let resp = ui.interact(hit, ui.scope_id().with("card-record"), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter()
            .circle_filled(center, radius + 4.0, RECORD_RED.gamma_multiply(0.22));
    }
    ui.painter().circle(
        center,
        radius,
        if hovered { RECORD_RED_HI } else { RECORD_RED },
        Stroke::new(2.0, Color32::from_white_alpha(60)),
    );
    ui.painter()
        .circle_filled(center, radius * 0.34, Color32::WHITE);
    ui.painter().text(
        pos2(center.x, center.y + radius + 11.0),
        Align2::CENTER_CENTER,
        "Record · F9",
        FontId::new(10.5, theme::bold()),
        if hovered { p.text } else { p.muted },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text("Start recording (F9)").clicked()
}

fn group_label(ui: &egui::Ui, pos: Pos2, text: &str) {
    ui.painter().text(
        pos,
        Align2::LEFT_BOTTOM,
        text,
        FontId::new(9.5, theme::bold()),
        pal().muted_dim,
    );
}

fn divider(ui: &egui::Ui, x: f32, body: Rect) {
    ui.painter().line_segment(
        [pos2(x, body.top() + 14.0), pos2(x, body.bottom() - 14.0)],
        Stroke::new(1.0, pal().border),
    );
}

fn fmt_elapsed(elapsed: Duration) -> String {
    let s = elapsed.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Paints the whole card and returns what was clicked.
pub(super) fn card(
    ui: &mut egui::Ui,
    rect: Rect,
    view: &CardView,
    info: &CardInfo,
    audio: (bool, bool),
    logo: &egui::TextureHandle,
) -> CardActions {
    let p = pal();
    let mut acts = CardActions::default();

    // Card body with a soft top highlight.
    ui.painter().rect(
        rect,
        CornerRadius::same(12),
        p.surface,
        Stroke::new(1.0, p.border_hi),
        StrokeKind::Inside,
    );
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_H));
    ui.painter().rect_filled(
        header.shrink(1.0),
        CornerRadius {
            nw: 11,
            ne: 11,
            sw: 0,
            se: 0,
        },
        p.panel_top,
    );
    ui.painter().line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, p.border_soft),
    );

    // Header: drag anywhere except the window buttons.
    let buttons_w = 2.0 * 30.0 + 8.0;
    let drag_rect = Rect::from_min_max(
        header.min,
        pos2(header.right() - buttons_w, header.bottom()),
    );
    let drag = ui.interact(
        drag_rect,
        ui.scope_id().with("card-drag"),
        Sense::click_and_drag(),
    );
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if drag.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    let logo_rect = Rect::from_center_size(
        pos2(header.left() + 20.0, header.center().y),
        Vec2::splat(18.0),
    );
    ui.painter().image(
        logo.id(),
        logo_rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    ui.painter().text(
        pos2(logo_rect.right() + 8.0, header.center().y),
        Align2::LEFT_CENTER,
        "Scroder Capture",
        FontId::new(12.0, theme::bold()),
        p.text,
    );
    let (state_text, state_color) = match view {
        CardView::Ready { .. } => ("Ready", p.success_text),
        CardView::Countdown(_) => ("Starting", p.caution),
        CardView::Busy { .. } => ("Working", p.muted),
        CardView::Recording { paused: true, .. } => ("Paused", p.caution),
        CardView::Recording { .. } => ("Recording", RECORD_RED_HI),
        CardView::Saved { .. } => ("Saved", p.success_text),
    };
    let title_w = ui
        .painter()
        .layout_no_wrap(
            "Scroder Capture".into(),
            FontId::new(12.0, theme::bold()),
            p.text,
        )
        .size()
        .x;
    let pill_x = logo_rect.right() + 8.0 + title_w + 10.0;
    let galley = ui.painter().layout_no_wrap(
        state_text.into(),
        FontId::new(10.0, theme::bold()),
        state_color,
    );
    let pill = Rect::from_min_size(
        pos2(pill_x, header.center().y - 9.0),
        vec2(galley.size().x + 16.0, 18.0),
    );
    ui.painter().rect_filled(
        pill,
        CornerRadius::same(9),
        state_color.gamma_multiply(0.16),
    );
    ui.painter().galley(
        pos2(pill.left() + 8.0, pill.center().y - galley.size().y / 2.0),
        galley,
        state_color,
    );
    if let CardView::Ready { summary, fps } = view {
        let text = format!("{summary} · {fps} fps");
        let mut job =
            egui::text::LayoutJob::simple_singleline(text, FontId::proportional(11.0), p.muted);
        job.wrap = egui::text::TextWrapping::truncate_at_width(
            (header.right() - buttons_w - pill.right() - 20.0).max(40.0),
        );
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            pos2(
                pill.right() + 10.0,
                header.center().y - galley.size().y / 2.0,
            ),
            galley,
            p.muted,
        );
    }
    for (i, (icon, tip)) in [(Icon::Close, "Close"), (Icon::WinMinimize, "Minimize")]
        .iter()
        .enumerate()
    {
        let r = Rect::from_center_size(
            pos2(header.right() - 18.0 - i as f32 * 30.0, header.center().y),
            vec2(26.0, 22.0),
        );
        let resp = ui.interact(r, ui.scope_id().with(("card-win", i)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(
                r,
                CornerRadius::same(5),
                if i == 0 {
                    p.danger.gamma_multiply(0.85)
                } else {
                    p.surface_hover
                },
            );
        }
        icons::paint(
            ui.painter(),
            r.shrink2(vec2(8.0, 6.0)),
            *icon,
            if resp.hovered() {
                Color32::WHITE
            } else {
                p.muted
            },
        );
        if resp.on_hover_text(*tip).clicked() {
            if i == 0 {
                acts.close = true;
            } else {
                acts.minimize = true;
            }
        }
    }

    let body =
        Rect::from_min_max(pos2(rect.left(), header.bottom()), rect.max).shrink2(vec2(16.0, 0.0));
    match view {
        CardView::Ready { .. } => {
            // Capture mode
            let tile = vec2(66.0, 62.0);
            let top = body.center().y - tile.y / 2.0 + 6.0;
            group_label(ui, pos2(body.left(), top - 5.0), "CAPTURE");
            for (i, mode) in CaptureMode::ALL.iter().enumerate() {
                let r =
                    Rect::from_min_size(pos2(body.left() + i as f32 * (tile.x + 6.0), top), tile);
                let tip = match mode {
                    CaptureMode::Screen => "Capture a whole display",
                    CaptureMode::Window => "Capture one window",
                    CaptureMode::Region => "Draw an area to capture",
                };
                if card_tile(
                    ui,
                    r,
                    mode.icon(),
                    mode.label(),
                    info.mode == *mode,
                    info.modes[i],
                    false,
                    tip,
                ) {
                    acts.request = Some(CardRequest::Mode(*mode));
                }
            }
            let x = body.left() + 3.0 * (tile.x + 6.0) + 8.0;
            divider(ui, x, body);

            // Inputs
            let left = x + 14.0;
            group_label(ui, pos2(left, top - 5.0), "INPUTS");
            let inputs = [
                (
                    Icon::Speaker,
                    "System",
                    info.system_audio,
                    CardRequest::SystemAudio,
                    "System audio",
                ),
                (
                    Icon::Microphone,
                    "Mic",
                    Some(info.microphone),
                    CardRequest::Microphone,
                    "Microphone",
                ),
                (
                    Icon::Camera,
                    "Camera",
                    info.camera,
                    CardRequest::Camera,
                    "Webcam overlay",
                ),
            ];
            for (i, (icon, label, state, request, what)) in inputs.into_iter().enumerate() {
                let r = Rect::from_min_size(pos2(left + i as f32 * (tile.x + 6.0), top), tile);
                let on = state.unwrap_or(false);
                let tip = match state {
                    None => format!("{what} is not available"),
                    Some(true) => format!("{what} on: click to turn off"),
                    Some(false) => format!("{what} off: click to turn on"),
                };
                if card_tile(ui, r, icon, label, on, state.is_some(), !on, &tip) {
                    acts.request = Some(request);
                }
            }

            // Actions
            let rec = pos2(body.right() - 36.0, body.center().y - 6.0);
            if record_button(ui, rec, 28.0) {
                acts.start = true;
            }
            let shot = pos2(rec.x - 74.0, rec.y);
            if round_button(
                ui,
                shot,
                22.0,
                p.surface_elevated,
                p.surface_hover,
                Icon::Screenshot,
                p.text,
                "Screenshot",
                "Take a screenshot of the selected area (F11)",
            ) {
                acts.shot = true;
            }
            divider(ui, shot.x - 40.0, body);
        }
        CardView::Recording {
            elapsed,
            paused,
            size,
            fps,
        } => {
            let pulse = ((ui.ctx().input(|i| i.time) * 2.4).sin() * 0.5 + 0.5) as f32;
            let dot = pos2(body.left() + 8.0, body.center().y - 10.0);
            let color = if *paused {
                p.caution
            } else {
                RECORD_RED.gamma_multiply(0.55 + 0.45 * pulse)
            };
            ui.painter().circle_filled(dot, 7.0, color);
            ui.painter().text(
                pos2(dot.x + 18.0, dot.y),
                Align2::LEFT_CENTER,
                fmt_elapsed(*elapsed),
                FontId::new(30.0, egui::FontFamily::Monospace),
                if *paused { p.muted } else { Color32::WHITE },
            );
            let meta = if *fps >= 1.0 {
                format!("{fps:.0} fps · {size}")
            } else {
                size.clone()
            };
            let mut line = meta;
            if audio.0 {
                line.push_str(" · System audio");
            }
            if audio.1 {
                line.push_str(" · Mic");
            }
            ui.painter().text(
                pos2(body.left(), body.center().y + 22.0),
                Align2::LEFT_CENTER,
                if *paused {
                    format!("Paused · {line}")
                } else {
                    line
                },
                FontId::proportional(11.5),
                p.muted,
            );

            let stop = pos2(body.right() - 34.0, body.center().y - 6.0);
            let hit = Rect::from_center_size(stop, Vec2::splat(56.0));
            let resp = ui.interact(hit, ui.scope_id().with("card-stop"), Sense::click());
            let hovered = resp.hovered();
            ui.painter().circle(
                stop,
                28.0,
                if hovered { RECORD_RED_HI } else { RECORD_RED },
                Stroke::new(2.0, Color32::from_white_alpha(60)),
            );
            ui.painter().rect_filled(
                Rect::from_center_size(stop, Vec2::splat(18.0)),
                CornerRadius::same(3),
                Color32::WHITE,
            );
            ui.painter().text(
                pos2(stop.x, stop.y + 39.0),
                Align2::CENTER_CENTER,
                "Stop · F9",
                FontId::new(10.5, theme::bold()),
                if hovered { p.text } else { p.muted },
            );
            if hovered {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp
                .on_hover_text("Stop and open in the editor (F9)")
                .clicked()
            {
                acts.stop = true;
            }
            let mut x = stop.x - 74.0;
            let (icon, caption, tip) = if *paused {
                (Icon::Play, "Resume", "Resume recording (F10)")
            } else {
                (Icon::Pause, "Pause", "Pause recording (F10)")
            };
            if round_button(
                ui,
                pos2(x, stop.y),
                22.0,
                p.surface_elevated,
                p.surface_hover,
                icon,
                p.text,
                caption,
                tip,
            ) {
                acts.pause = true;
            }
            x -= 62.0;
            if round_button(
                ui,
                pos2(x, stop.y),
                22.0,
                p.surface_elevated,
                p.surface_hover,
                Icon::Refresh,
                p.caution,
                "Restart",
                "Discard this take and start again",
            ) {
                acts.restart = true;
            }
            x -= 62.0;
            if round_button(
                ui,
                pos2(x, stop.y),
                22.0,
                p.surface_elevated,
                p.surface_hover,
                Icon::Screenshot,
                p.text,
                "Screenshot",
                "Take a screenshot (F11)",
            ) {
                acts.shot = true;
            }
            divider(ui, x - 40.0, body);
        }
        CardView::Countdown(secs) => {
            let c = pos2(body.left() + 30.0, body.center().y);
            ui.painter()
                .circle_stroke(c, 26.0, Stroke::new(3.0, p.caution));
            ui.painter().text(
                c,
                Align2::CENTER_CENTER,
                secs.to_string(),
                FontId::new(26.0, theme::bold()),
                Color32::WHITE,
            );
            ui.painter().text(
                pos2(c.x + 44.0, c.y - 9.0),
                Align2::LEFT_CENTER,
                "Recording starts in a moment",
                FontId::new(15.0, theme::bold()),
                p.text,
            );
            ui.painter().text(
                pos2(c.x + 44.0, c.y + 12.0),
                Align2::LEFT_CENTER,
                "Press Esc to cancel",
                FontId::proportional(11.5),
                p.muted,
            );
            if round_button(
                ui,
                pos2(body.right() - 30.0, body.center().y - 6.0),
                22.0,
                p.surface_elevated,
                p.surface_hover,
                Icon::Close,
                p.text,
                "Cancel",
                "Cancel the countdown (Esc)",
            ) {
                acts.cancel_countdown = true;
            }
        }
        CardView::Busy { title, detail } => {
            let spin = Rect::from_center_size(
                pos2(body.left() + 16.0, body.center().y),
                Vec2::splat(28.0),
            );
            ui.put(spin, egui::Spinner::new().size(26.0).color(p.accent_hi));
            ui.painter().text(
                pos2(spin.right() + 16.0, body.center().y - 9.0),
                Align2::LEFT_CENTER,
                *title,
                FontId::new(15.0, theme::bold()),
                p.text,
            );
            ui.painter().text(
                pos2(spin.right() + 16.0, body.center().y + 12.0),
                Align2::LEFT_CENTER,
                *detail,
                FontId::proportional(11.5),
                p.muted,
            );
        }
        CardView::Saved { name } => {
            let c = pos2(body.left() + 18.0, body.center().y);
            ui.painter()
                .circle_filled(c, 16.0, p.success.gamma_multiply(0.2));
            icons::paint(
                ui.painter(),
                Rect::from_center_size(c, Vec2::splat(16.0)),
                Icon::Check,
                p.success_text,
            );
            ui.painter().text(
                pos2(c.x + 28.0, c.y - 9.0),
                Align2::LEFT_CENTER,
                "Recording saved",
                FontId::new(15.0, theme::bold()),
                p.text,
            );
            let mut job = egui::text::LayoutJob::simple_singleline(
                name.clone(),
                FontId::proportional(11.5),
                p.muted,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(260.0);
            let galley = ui.painter().layout_job(job);
            ui.painter()
                .galley(pos2(c.x + 28.0, c.y + 4.0), galley, p.muted);
            let y = body.center().y - 6.0;
            let x = body.right() - 30.0;
            if round_button(
                ui,
                pos2(x, y),
                22.0,
                p.surface_elevated,
                p.surface_hover,
                Icon::Close,
                p.text,
                "Close",
                "Close the card",
            ) {
                acts.dismiss = true;
            }
            if round_button(
                ui,
                pos2(x - 62.0, y),
                22.0,
                p.surface_elevated,
                p.surface_hover,
                Icon::Folder,
                p.text,
                "Folder",
                "Show the file in its folder",
            ) {
                acts.reveal = true;
            }
            if round_button(
                ui,
                pos2(x - 124.0, y),
                22.0,
                p.accent,
                p.accent_hi,
                Icon::Edit,
                Color32::WHITE,
                "Edit",
                "Open the recording in the editor",
            ) {
                acts.edit = true;
            }
        }
    }
    acts
}

/// Debug builds: `SCRODER_UI_SNAPSHOT_CARD=ready|recording|saved` draws the
/// floating card in the main window, for interface snapshots.
pub(super) fn snapshot_preview(ui: &mut egui::Ui, info: &CardInfo) {
    if !cfg!(debug_assertions) {
        return;
    }
    let Ok(which) = std::env::var("SCRODER_UI_SNAPSHOT_CARD") else {
        return;
    };
    let view = match which.as_str() {
        "recording" => CardView::Recording {
            elapsed: Duration::from_secs(83),
            paused: false,
            size: "48.2 MB".into(),
            fps: 60.0,
        },
        "saved" => CardView::Saved {
            name: "Recording 2026-12-07 18-42-10.mp4".into(),
        },
        _ => CardView::Ready {
            summary: "Display 1 · 1920×1080".into(),
            fps: 60,
        },
    };
    let logo = super::load_logo_texture(ui.ctx());
    let area = ui.ctx().content_rect();
    let rect = Rect::from_center_size(area.center(), CARD_SIZE);
    egui::Area::new(egui::Id::NULL.with("card-preview"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ui.ctx(), |ui| {
            card(ui, rect, &view, info, (true, true), &logo);
        });
}
