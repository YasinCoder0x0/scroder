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

use super::region_picker::PickAction;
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

    pub(super) fn title(self) -> &'static str {
        match self {
            CaptureMode::Screen => "Full Screen",
            CaptureMode::Window => "Window",
            CaptureMode::Region => "Region",
        }
    }

    pub(super) fn icon(self) -> Icon {
        match self {
            CaptureMode::Screen => Icon::Monitor,
            CaptureMode::Window => Icon::Window,
            CaptureMode::Region => Icon::Region,
        }
    }
}

/// A change asked for on the floating card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CardRequest {
    Mode(CaptureMode),
    /// Record or take a screenshot once the area is confirmed (Region mode).
    Capture(PickAction),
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
    /// Whether recording or taking a screenshot first opens the area or
    /// window selector.
    pub picks: bool,
    /// How many displays there are to choose from in Screen mode.
    pub displays: usize,
}

impl Default for CardInfo {
    fn default() -> Self {
        Self {
            mode: CaptureMode::Screen,
            modes: [true, false, false],
            system_audio: None,
            microphone: false,
            camera: None,
            picks: false,
            displays: 1,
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

    pub(super) fn mode_available(&self, mode: CaptureMode) -> bool {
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
                self.start_region_picker(ctx, None);
            }
        }
    }

    /// Applies requests from the floating card and publishes what it shows.
    pub(super) fn sync_capture_card(&mut self, ctx: &egui::Context) {
        let requests = std::mem::take(&mut self.live.lock().card_requests);
        let had_requests = !requests.is_empty();
        for request in requests {
            match request {
                CardRequest::Mode(CaptureMode::Screen)
                    if self.capture_mode() == CaptureMode::Screen
                        && self.monitors.len() > 1
                        && !self.is_busy() =>
                {
                    // Choosing Screen again moves on to the next display.
                    self.selected_monitor = (self.selected_monitor + 1) % self.monitors.len();
                }
                CardRequest::Mode(mode) => self.set_capture_mode(mode, ctx),
                CardRequest::Capture(action) => self.pending_pick = Some(action),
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
            picks: self.capture_needs_picker(),
            displays: if self.caps.portal_source { 1 } else { self.monitors.len() },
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
pub(super) const CARD_SIZE: Vec2 = vec2(742.0, 144.0);
const HEADER_H: f32 = 34.0;
/// Side padding of the card's body.
const PAD: f32 = 16.0;
/// Height of the card's buttons and of the source control.
const BUTTON_H: f32 = 36.0;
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
    pub cancel_countdown: bool,
    pub minimize: bool,
    pub close: bool,
    pub edit: bool,
    pub reveal: bool,
    pub dismiss: bool,
    pub request: Option<CardRequest>,
}

/// The look of a card button.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// The main action: the accent.
    Primary,
    /// Record and Stop.
    Record,
    Secondary,
}

/// Lays out an icon and a label side by side, centred in `rect`, with an
/// optional key hint after the label.
fn icon_label(
    painter: &egui::Painter,
    rect: Rect,
    icon: Option<Icon>,
    label: &str,
    key: Option<&str>,
    fg: Color32,
    icon_color: Color32,
) {
    const ICON: f32 = 16.0;
    const GAP: f32 = 8.0;
    let font = FontId::new(13.0, theme::bold());
    let galley = painter.layout_no_wrap(label.to_string(), font, fg);
    let key = key.map(|k| {
        painter.layout_no_wrap(
            k.to_string(),
            FontId::new(theme::TEXT_SMALL, theme::bold()),
            fg.gamma_multiply(0.62),
        )
    });
    let mut total = galley.size().x;
    if icon.is_some() {
        total += ICON + if label.is_empty() { 0.0 } else { GAP };
    }
    if let Some(k) = &key {
        total += GAP + k.size().x;
    }
    let mut x = (rect.center().x - total / 2.0).round();
    let cy = rect.center().y;
    if let Some(icon) = icon {
        icons::paint(
            painter,
            Rect::from_min_size(pos2(x, cy - ICON / 2.0), Vec2::splat(ICON)),
            icon,
            icon_color,
        );
        x += ICON + GAP;
    }
    let text_y = (cy - galley.size().y / 2.0).round();
    let text_w = galley.size().x;
    painter.galley(pos2(x, text_y), galley, fg);
    x += text_w;
    if let Some(k) = key {
        let y = (cy - k.size().y / 2.0).round();
        painter.galley(pos2(x + GAP, y), k, fg);
    }
}

/// A card button: an icon and a label on a filled, slightly rounded box.
#[allow(clippy::too_many_arguments)]
fn button(
    ui: &mut egui::Ui,
    rect: Rect,
    id: &str,
    icon: Icon,
    label: &str,
    key: Option<&str>,
    kind: Kind,
    tip: &str,
) -> bool {
    let p = pal();
    let resp = ui.interact(rect, ui.scope_id().with(("card-button", id)), Sense::click());
    let hovered = resp.hovered();
    let (fill, stroke, fg, icon_color) = match (kind, hovered) {
        (Kind::Primary, false) => (p.accent, p.accent, p.on_accent, p.on_accent),
        (Kind::Primary, true) => (p.accent_hover, p.accent_hover, p.on_accent, p.on_accent),
        (Kind::Record, false) => (RECORD_RED, RECORD_RED, Color32::WHITE, Color32::WHITE),
        (Kind::Record, true) => (RECORD_RED_HI, RECORD_RED_HI, Color32::WHITE, Color32::WHITE),
        (Kind::Secondary, false) => (p.surface_elevated, p.border, p.text, p.text),
        (Kind::Secondary, true) => (p.surface_hover, p.border_hi, p.text, p.text),
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        fill,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    icon_label(ui.painter(), rect, Some(icon), label, key, fg, icon_color);
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tip).clicked()
}

/// The source choice: Screen, Window and Region as one segmented control.
/// Returns the mode clicked.
fn source_control(ui: &mut egui::Ui, rect: Rect, info: &CardInfo) -> Option<CaptureMode> {
    let p = pal();
    let mut picked = None;
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        p.input_bg,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    let w = rect.width() / 3.0;
    for (i, mode) in CaptureMode::ALL.iter().enumerate() {
        let seg = Rect::from_min_size(pos2(rect.left() + i as f32 * w, rect.top()), vec2(w, rect.height()));
        let enabled = info.modes[i];
        let active = info.mode == *mode && enabled;
        let resp = ui.interact(seg, ui.scope_id().with(("card-source", i)), Sense::click());
        let hovered = resp.hovered() && enabled;
        let inner = seg.shrink(3.0);
        if active {
            ui.painter().rect(
                inner,
                CornerRadius::same(theme::RADIUS.saturating_sub(1)),
                p.surface_active,
                Stroke::NONE,
                StrokeKind::Inside,
            );
        } else if hovered {
            ui.painter()
                .rect_filled(inner, CornerRadius::same(theme::RADIUS.saturating_sub(1)), p.surface_hover);
        }
        let (fg, icon_color) = if !enabled {
            (p.muted_dim, p.muted_dim)
        } else if active {
            (p.text, p.accent)
        } else if hovered {
            (p.text, p.text)
        } else {
            (p.muted, p.muted)
        };
        icon_label(ui.painter(), seg, Some(mode.icon()), mode.label(), None, fg, icon_color);
        let tip = match mode {
            _ if !enabled => "Not available on this system",
            CaptureMode::Screen if info.displays > 1 && active => {
                "Record a whole display: click again for the next display"
            }
            CaptureMode::Screen => "Record a whole display",
            CaptureMode::Window => "Record one window",
            CaptureMode::Region => "Draw an area to record",
        };
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.on_hover_text(tip).clicked() && enabled {
            picked = Some(*mode);
        }
    }
    picked
}

/// An input that is on or off: system audio, the microphone or the camera.
/// `state` is `None` when the input is not available.
#[allow(clippy::too_many_arguments)]
fn input_toggle(
    ui: &mut egui::Ui,
    rect: Rect,
    on_icon: Icon,
    off_icon: Icon,
    label: &str,
    state: Option<bool>,
    what: &str,
) -> bool {
    let p = pal();
    let resp = ui.interact(rect, ui.scope_id().with(("card-input", label)), Sense::click());
    let enabled = state.is_some();
    let on = state == Some(true);
    let hovered = resp.hovered() && enabled;
    let (fill, stroke) = match (on, hovered) {
        (true, false) => (p.accent_tint, p.accent_soft),
        (true, true) => (p.accent_soft, p.accent_soft),
        (false, false) => (Color32::TRANSPARENT, p.border),
        (false, true) => (p.surface_hover, p.border_hi),
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        fill,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    let (fg, icon_color) = if !enabled {
        (p.muted_dim, p.muted_dim)
    } else if on {
        (p.text, p.accent)
    } else {
        (p.muted, p.muted)
    };
    let icon = if on { on_icon } else { off_icon };
    icon_label(ui.painter(), rect, Some(icon), label, None, fg, icon_color);
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let tip = match state {
        None => format!("{what}: not available"),
        Some(true) => format!("{what} on: click to turn off"),
        Some(false) => format!("{what} off: click to turn on"),
    };
    resp.on_hover_text(tip).clicked() && enabled
}

/// A small caption over a group of controls.
fn caption(ui: &egui::Ui, pos: Pos2, text: &str) {
    ui.painter().text(
        pos,
        Align2::LEFT_BOTTOM,
        text,
        FontId::new(theme::TEXT_SMALL, theme::bold()),
        pal().muted,
    );
}

/// A line of secondary text, cut short to `width`.
fn note(ui: &egui::Ui, pos: Pos2, text: &str, width: f32, align: Align2) {
    let p = pal();
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_string(),
        FontId::proportional(theme::TEXT_SMALL + 0.5),
        p.muted,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(40.0));
    let galley = ui.painter().layout_job(job);
    let rect = align.anchor_size(pos, galley.size());
    ui.painter().galley(rect.min, galley, p.muted);
}

fn divider(ui: &egui::Ui, x: f32, top: f32, bottom: f32) {
    ui.painter().line_segment(
        [pos2(x.round() + 0.5, top), pos2(x.round() + 0.5, bottom)],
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

/// Lays out buttons of the given widths from the right edge of `body`,
/// vertically centred on `cy`, 8 px apart. Returns their rects, rightmost
/// first.
fn from_right(body: Rect, cy: f32, widths: &[f32]) -> Vec<Rect> {
    let mut right = body.right();
    widths
        .iter()
        .map(|w| {
            let r = Rect::from_min_size(pos2(right - w, (cy - BUTTON_H / 2.0).round()), vec2(*w, BUTTON_H));
            right -= w + 8.0;
            r
        })
        .collect()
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

    // The card and its title bar.
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::RADIUS_PANEL + 2),
        p.surface,
        Stroke::new(1.0, p.border_hi),
        StrokeKind::Inside,
    );
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_H));
    ui.painter().line_segment(
        [
            pos2(header.left() + 1.0, header.bottom() - 0.5),
            pos2(header.right() - 1.0, header.bottom() - 0.5),
        ],
        Stroke::new(1.0, p.border_soft),
    );

    // Drag the card by its title bar, except the window buttons.
    const WIN_W: f32 = 32.0;
    let drag_rect = Rect::from_min_max(header.min, pos2(header.right() - 2.0 * WIN_W - 8.0, header.bottom()));
    let drag = ui.interact(drag_rect, ui.scope_id().with("card-drag"), Sense::click_and_drag());
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    let logo_rect = Rect::from_center_size(pos2(header.left() + PAD + 8.0, header.center().y), Vec2::splat(16.0));
    ui.painter().image(
        logo.id(),
        logo_rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    let title = ui.painter().layout_no_wrap(
        "Scroder Recorder".into(),
        FontId::new(theme::TEXT_TITLE, theme::bold()),
        p.text,
    );
    let title_w = title.size().x;
    let title_pos = pos2(logo_rect.right() + 8.0, (header.center().y - title.size().y / 2.0).round());
    ui.painter().galley(title_pos, title, p.text);

    // The state, as a dot and a word after the title.
    let (state_text, state_color) = match view {
        CardView::Ready { .. } => ("Ready", p.success_text),
        CardView::Countdown(_) => ("Starting", p.caution),
        CardView::Busy { .. } => ("Working", p.muted),
        CardView::Recording { paused: true, .. } => ("Paused", p.caution),
        CardView::Recording { .. } => ("Recording", RECORD_RED_HI),
        CardView::Saved { .. } => ("Saved", p.success_text),
    };
    let dot = pos2(title_pos.x + title_w + 14.0, header.center().y);
    ui.painter().circle_filled(dot, 3.5, state_color);
    ui.painter().text(
        pos2(dot.x + 9.0, header.center().y),
        Align2::LEFT_CENTER,
        state_text,
        FontId::proportional(theme::TEXT_BODY),
        p.muted,
    );

    for (i, (icon, tip)) in [(Icon::Close, "Close"), (Icon::WinMinimize, "Minimize")].iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(header.right() - 6.0 - (i as f32 + 1.0) * WIN_W, header.top() + 5.0),
            vec2(WIN_W, HEADER_H - 10.0),
        );
        let resp = ui.interact(r, ui.scope_id().with(("card-win", i)), Sense::click());
        let hovered = resp.hovered();
        if hovered {
            ui.painter().rect_filled(
                r,
                CornerRadius::same(theme::RADIUS),
                if i == 0 { p.danger } else { p.surface_hover },
            );
        }
        icons::paint(
            ui.painter(),
            Rect::from_center_size(r.center(), Vec2::splat(14.0)),
            *icon,
            if hovered { Color32::WHITE } else { p.muted },
        );
        if resp.on_hover_text(*tip).clicked() {
            if i == 0 {
                acts.close = true;
            } else {
                acts.minimize = true;
            }
        }
    }

    let body = Rect::from_min_max(pos2(rect.left() + PAD, header.bottom()), pos2(rect.right() - PAD, rect.bottom()));
    match view {
        CardView::Ready { summary, fps } => {
            // Captions, the controls under them, and what will be recorded.
            let caption_y = body.top() + 26.0;
            let row = Rect::from_min_size(pos2(body.left(), caption_y + 8.0), vec2(body.width(), BUTTON_H));
            let cy = row.center().y;

            let source = Rect::from_min_size(row.min, vec2(264.0, BUTTON_H));
            caption(ui, pos2(source.left(), caption_y), "Source");
            if let Some(mode) = source_control(ui, source, info) {
                acts.request = Some(CardRequest::Mode(mode));
            }
            note(
                ui,
                pos2(source.left(), row.bottom() + 9.0),
                &format!("{summary} · {fps} fps"),
                380.0,
                Align2::LEFT_TOP,
            );

            let split = source.right() + 16.0;
            divider(ui, split, caption_y - 12.0, row.bottom());
            let inputs_left = split + 16.0;
            caption(ui, pos2(inputs_left, caption_y), "Audio and camera");
            let inputs = [
                (Icon::Speaker, Icon::SpeakerOff, "System", info.system_audio, CardRequest::SystemAudio, "System audio"),
                (Icon::Microphone, Icon::MicrophoneOff, "Mic", Some(info.microphone), CardRequest::Microphone, "Microphone"),
                (Icon::Video, Icon::VideoOff, "Camera", info.camera, CardRequest::Camera, "Webcam overlay"),
            ];
            const INPUT_W: f32 = 84.0;
            for (i, (on_icon, off_icon, label, state, request, what)) in inputs.into_iter().enumerate() {
                let r = Rect::from_min_size(
                    pos2(inputs_left + i as f32 * (INPUT_W + 6.0), row.top()),
                    vec2(INPUT_W, BUTTON_H),
                );
                if input_toggle(ui, r, on_icon, off_icon, label, state, what) {
                    acts.request = Some(request);
                }
            }

            let record = from_right(body, cy, &[118.0])[0];
            divider(ui, record.left() - 16.0, caption_y - 12.0, row.bottom());
            if button(ui, record, "record", Icon::Record, "Record", Some("F9"), Kind::Record, "Start recording (F9)") {
                acts.start = true;
            }
        }
        CardView::Recording { elapsed, paused, size, fps } => {
            let cy = body.center().y;
            // The time, with a light that pulses while recording.
            let pulse = ((ui.ctx().input(|i| i.time) * 2.4).sin() * 0.5 + 0.5) as f32;
            let light = pos2(body.left() + 6.0, cy - 9.0);
            let color = if *paused { p.caution } else { RECORD_RED.gamma_multiply(0.55 + 0.45 * pulse) };
            ui.painter().circle_filled(light, 6.0, color);
            ui.painter().text(
                pos2(light.x + 16.0, light.y),
                Align2::LEFT_CENTER,
                fmt_elapsed(*elapsed),
                FontId::new(28.0, egui::FontFamily::Monospace),
                if *paused { p.muted } else { p.text },
            );
            let mut line = if *fps >= 1.0 { format!("{fps:.0} fps · {size}") } else { size.clone() };
            if audio.0 {
                line.push_str(" · System audio");
            }
            if audio.1 {
                line.push_str(" · Mic");
            }
            if *paused {
                line = format!("Paused · {line}");
            }
            note(ui, pos2(body.left(), cy + 14.0), &line, 300.0, Align2::LEFT_CENTER);

            let rects = from_right(body, cy, &[104.0, 112.0, 108.0]);
            if button(ui, rects[0], "stop", Icon::Stop, "Stop", Some("F9"), Kind::Record, "Stop and open in the editor (F9)") {
                acts.stop = true;
            }
            let (icon, label, tip) = if *paused {
                (Icon::Play, "Resume", "Resume recording (F10)")
            } else {
                (Icon::Pause, "Pause", "Pause recording (F10)")
            };
            if button(ui, rects[1], "pause", icon, label, Some("F10"), Kind::Secondary, tip) {
                acts.pause = true;
            }
            if button(ui, rects[2], "restart", Icon::Restart, "Restart", None, Kind::Secondary, "Discard this take and start again") {
                acts.restart = true;
            }
        }
        CardView::Countdown(secs) => {
            let cy = body.center().y;
            let c = pos2(body.left() + 24.0, cy);
            ui.painter().circle_stroke(c, 22.0, Stroke::new(2.5, p.caution));
            ui.painter().text(
                c,
                Align2::CENTER_CENTER,
                secs.to_string(),
                FontId::new(22.0, theme::bold()),
                p.text,
            );
            ui.painter().text(
                pos2(c.x + 38.0, cy - 9.0),
                Align2::LEFT_CENTER,
                "Recording starts in a moment",
                FontId::new(15.0, theme::bold()),
                p.text,
            );
            note(ui, pos2(c.x + 38.0, cy + 12.0), "Press Esc to cancel", 300.0, Align2::LEFT_CENTER);
            let r = from_right(body, cy, &[104.0])[0];
            if button(ui, r, "cancel", Icon::Close, "Cancel", Some("Esc"), Kind::Secondary, "Cancel the countdown (Esc)") {
                acts.cancel_countdown = true;
            }
        }
        CardView::Busy { title, detail } => {
            let cy = body.center().y;
            let spin = Rect::from_center_size(pos2(body.left() + 14.0, cy), Vec2::splat(28.0));
            ui.put(spin, theme::spinner(26.0, p.accent_hi));
            ui.painter().text(
                pos2(spin.right() + 14.0, cy - 9.0),
                Align2::LEFT_CENTER,
                *title,
                FontId::new(15.0, theme::bold()),
                p.text,
            );
            note(ui, pos2(spin.right() + 14.0, cy + 12.0), detail, 400.0, Align2::LEFT_CENTER);
        }
        CardView::Saved { name } => {
            let cy = body.center().y;
            let c = pos2(body.left() + 14.0, cy);
            icons::paint(ui.painter(), Rect::from_center_size(c, Vec2::splat(28.0)), Icon::Done, p.success_text);
            ui.painter().text(
                pos2(c.x + 26.0, cy - 9.0),
                Align2::LEFT_CENTER,
                "Recording saved",
                FontId::new(15.0, theme::bold()),
                p.text,
            );
            let rects = from_right(body, cy, &[132.0, 92.0, 140.0]);
            note(ui, pos2(c.x + 26.0, cy + 12.0), name, rects[2].left() - c.x - 46.0, Align2::LEFT_CENTER);
            if button(ui, rects[0], "edit", Icon::Edit, "Open in Editor", None, Kind::Primary, "Open the recording in the editor") {
                acts.edit = true;
            }
            if button(ui, rects[1], "dismiss", Icon::Close, "Close", None, Kind::Secondary, "Close the card") {
                acts.dismiss = true;
            }
            if button(ui, rects[2], "reveal", Icon::FolderOpen, "Show in Folder", None, Kind::Secondary, "Show the file in its folder") {
                acts.reveal = true;
            }
        }
    }
    acts
}

/// Debug builds: `SCRODER_UI_SNAPSHOT_CARD=ready|countdown|busy|recording|saved` draws the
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
        "countdown" => CardView::Countdown(3),
        "busy" => CardView::Busy {
            title: "Finishing the recording",
            detail: "Writing the video file",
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
