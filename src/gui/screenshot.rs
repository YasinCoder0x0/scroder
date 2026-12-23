//! The screenshot window: a small window of its own (with its own taskbar
//! button) holding everything about screenshots — what to capture, a delay,
//! copying to the clipboard, where they are saved — and the last one taken.
//!
//! Capturing hides Scroder's windows first: the main window is minimized and
//! this window leaves the picture (on Windows it is excluded from capture and
//! stays on screen to count down; elsewhere it hides). They come back with the
//! result.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{vec2, Align, CornerRadius, Margin, RichText, Sense, Stroke, StrokeKind, Vec2};

use super::capture_ui::CaptureMode;
use super::region_picker::PickAction;
use super::{
    button_sized, file_name, folder_or, icon_button_sized, screenshot_icon, segmented_sized,
    select_index, App, ButtonKind, FolderKind, TargetMode, CONTROL_H,
};
use crate::backend;
use crate::icons::Icon;
use crate::theme::{self, pal};
use crate::util;
use crate::{SCREENSHOT_APP_ID, SCREENSHOT_WINDOW_TITLE};

const WINDOW_SIZE: Vec2 = vec2(420.0, 560.0);
/// Time for the minimized main window to leave the screen.
const HIDE_DELAY: Duration = Duration::from_millis(400);
/// Time for the main window to come back after a capture before this window
/// is raised above it.
const RAISE_DELAY: Duration = Duration::from_millis(250);

pub(super) fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("scroder-screenshot")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShotPhase {
    Idle,
    /// Waiting for the area or window selector.
    Picking,
    /// Counting down to the capture.
    Waiting(Instant),
    Capturing,
}

pub(super) struct ShotWindow {
    pub open: bool,
    /// Seconds to wait before capturing.
    pub delay: u8,
    /// Copy each screenshot to the clipboard too.
    pub copy: bool,
    pub phase: ShotPhase,
    /// Bring the main window back after the capture.
    restore_root: bool,
    /// This window was hidden for the capture.
    hidden: bool,
    /// Where the window was before it hid: shown again, the window manager
    /// would place it anew.
    hidden_at: Option<egui::Pos2>,
    /// The last screenshot and its picture.
    last: Option<PathBuf>,
    thumb: Option<(PathBuf, egui::TextureHandle, [usize; 2])>,
    copy_pending: bool,
    notice: Option<String>,
    excluded: bool,
    grouped: bool,
    styled: bool,
    /// Bring the window to the front at this time.
    focus: Option<Instant>,
}

impl ShotWindow {
    pub fn new(delay: u8, copy: bool) -> Self {
        Self {
            open: false,
            delay: if [0, 3, 5, 10].contains(&delay) { delay } else { 0 },
            copy,
            phase: ShotPhase::Idle,
            restore_root: false,
            hidden: false,
            hidden_at: None,
            last: None,
            thumb: None,
            copy_pending: false,
            notice: None,
            excluded: false,
            grouped: false,
            styled: false,
            focus: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.phase != ShotPhase::Idle
    }
}

impl App {
    pub(super) fn open_screenshot_window(&mut self) {
        let shot = &mut self.shot;
        if !shot.open {
            shot.excluded = false;
            shot.grouped = false;
            shot.styled = false;
        }
        shot.open = true;
        shot.focus = Some(Instant::now());
    }

    /// Starts a screenshot from the screenshot window (or F11): hides
    /// Scroder's windows, lets the user choose the area or window when the
    /// mode asks for it, waits the delay, then captures.
    pub(super) fn begin_screenshot(&mut self, ctx: &egui::Context) {
        if self.shot.busy() || self.is_busy() || !matches!(self.task, super::Task::Idle) {
            return;
        }
        if self.setup_needed() {
            self.shot.notice =
                Some("Resolve the missing dependency before taking screenshots.".into());
            self.open_screenshot_window();
            return;
        }
        self.shot.notice = None;
        let root_minimized = ctx.input_for(egui::ViewportId::ROOT, |i| {
            i.viewport().minimized.unwrap_or(false)
        });
        // "Hide while capturing" off leaves Scroder in the picture.
        self.shot.restore_root = !root_minimized && self.minimize_on_record;
        if self.shot.restore_root {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::Minimized(true),
            );
        }
        // On Windows the window is left out of captures and stays to count
        // down; elsewhere it would show in the picture.
        if self.shot.open && !cfg!(windows) {
            self.shot.hidden_at =
                ctx.input_for(viewport_id(), |i| i.viewport().outer_rect.map(|r| r.min));
            ctx.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Visible(false));
            self.shot.hidden = true;
        }
        if self.capture_needs_picker() {
            self.shot.phase = ShotPhase::Picking;
            self.pending_pick = Some(PickAction::Screenshot);
        } else {
            let delay = HIDE_DELAY + Duration::from_secs(self.shot.delay as u64);
            self.shot.phase = ShotPhase::Waiting(Instant::now() + delay);
        }
        ctx.request_repaint();
    }

    /// The area or window selector confirmed a screenshot: count down from
    /// now. Returns false when the screenshot window did not ask for it.
    pub(super) fn picked_for_screenshot(&mut self, ctx: &egui::Context) -> bool {
        if self.shot.phase != ShotPhase::Picking {
            return false;
        }
        // A screenshot of Scroder's own window brings it back first.
        let own_window = matches!(self.current_target(),
            Some(crate::media::CaptureTarget::Window(w)) if super::is_scroder_window(&w));
        let mut settle = Duration::from_millis(300);
        if own_window && self.shot.restore_root {
            self.shot.restore_root = false;
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::Minimized(false),
            );
            // Long enough for the window to finish opening.
            settle = Duration::from_millis(600);
        }
        // Give the selector time to leave the screen first.
        let delay = settle + Duration::from_secs(self.shot.delay as u64);
        self.shot.phase = ShotPhase::Waiting(Instant::now() + delay);
        true
    }

    /// The selector closed without capturing.
    pub(super) fn screenshot_pick_cancelled(&mut self, ctx: &egui::Context) {
        if self.shot.phase == ShotPhase::Picking {
            self.finish_screenshot(ctx, None);
        }
    }

    /// Runs the countdown; called every pass, also while every window is
    /// hidden.
    pub(super) fn drive_screenshot(&mut self, ctx: &egui::Context) {
        if let ShotPhase::Waiting(at) = self.shot.phase {
            let now = Instant::now();
            if now < at {
                ctx.request_repaint_after((at - now).min(Duration::from_millis(100)));
                return;
            }
            self.shot.phase = ShotPhase::Capturing;
            self.error = None;
            self.take_screenshot_now();
            if self.live.lock().screenshot_rx.is_none() {
                // It could not start; say why.
                let why = self.error.take();
                self.screenshot_failed(
                    ctx,
                    why.unwrap_or_else(|| "Could not take the screenshot.".into()),
                );
            }
        }
    }

    /// Whether a screenshot result belongs to the screenshot window.
    pub(super) fn screenshot_window_capturing(&self) -> bool {
        self.shot.phase == ShotPhase::Capturing
    }

    /// Brings the windows back after a capture, with its result.
    pub(super) fn finish_screenshot(&mut self, ctx: &egui::Context, saved: Option<PathBuf>) {
        self.shot.phase = ShotPhase::Idle;
        let root_back = self.shot.restore_root;
        if self.shot.restore_root {
            self.shot.restore_root = false;
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::Minimized(false),
            );
        }
        if let Some(path) = saved {
            self.shot.last = Some(path);
            self.shot.copy_pending = self.shot.copy;
            self.open_screenshot_window();
        }
        if self.shot.open {
            let hidden = std::mem::take(&mut self.shot.hidden);
            if hidden {
                ctx.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Visible(true));
                if let Some(pos) = self.shot.hidden_at.take() {
                    ctx.send_viewport_cmd_to(
                        viewport_id(),
                        egui::ViewportCommand::OuterPosition(pos),
                    );
                }
            }
            // The main window coming back is raised by the window manager, so
            // this window, with the result, waits for it; a window still on
            // its way back to the screen cannot take the focus either.
            let wait = if root_back || hidden {
                RAISE_DELAY
            } else {
                Duration::ZERO
            };
            self.shot.focus = Some(Instant::now() + wait);
        }
        ctx.request_repaint();
    }

    /// The capture failed.
    pub(super) fn screenshot_failed(&mut self, ctx: &egui::Context, err: String) {
        self.shot.notice = Some(err);
        self.open_screenshot_window();
        self.finish_screenshot(ctx, None);
    }

    /// Shows the screenshot window while it is open.
    pub(super) fn screenshot_window(&mut self, ctx: &egui::Context) {
        if !self.shot.open {
            return;
        }
        let builder = egui::ViewportBuilder::default()
            .with_title(SCREENSHOT_WINDOW_TITLE)
            .with_app_id("scroder-screenshot")
            .with_icon(screenshot_icon())
            .with_inner_size(WINDOW_SIZE)
            .with_min_inner_size(WINDOW_SIZE)
            .with_resizable(false)
            .with_maximize_button(false)
            .with_taskbar(true);

        ctx.show_viewport_immediate(viewport_id(), builder, |sctx, _class| {
            if !self.shot.excluded {
                self.shot.excluded = backend::exclude_from_capture(SCREENSHOT_WINDOW_TITLE);
            }
            if !self.shot.grouped {
                self.shot.grouped =
                    backend::set_taskbar_identity(SCREENSHOT_WINDOW_TITLE, SCREENSHOT_APP_ID);
            }
            if !self.shot.styled {
                let c = pal().panel_header;
                backend::style_title_bar(SCREENSHOT_WINDOW_TITLE, [c.r(), c.g(), c.b()]);
                self.shot.styled = true;
            }
            if let Some(at) = self.shot.focus {
                let now = Instant::now();
                if now >= at {
                    self.shot.focus = None;
                    sctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    sctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                } else {
                    sctx.request_repaint_after(at - now);
                }
            }
            if sctx.input(|i| i.viewport().close_requested()) {
                self.shot.open = false;
                if self.shot.phase != ShotPhase::Capturing {
                    self.shot.phase = ShotPhase::Idle;
                }
                return;
            }
            if sctx.input(|i| i.key_pressed(egui::Key::F11)) && !self.hotkeys_active() {
                self.begin_screenshot(sctx);
            }
            if sctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if let ShotPhase::Waiting(_) = self.shot.phase {
                    let ctx = sctx.clone();
                    self.finish_screenshot(&ctx, None);
                }
            }
            if std::mem::take(&mut self.shot.copy_pending) {
                if let Some(path) = self.shot.last.clone() {
                    match load_png(&path) {
                        Ok(image) => sctx.copy_image(image),
                        Err(err) => self.shot.notice = Some(format!("Could not copy it: {err}")),
                    }
                }
            }

            let p = pal();
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(p.surface).inner_margin(Margin::same(14)))
                .show(sctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    self.screenshot_body(ui);
                });
            if self.shot.busy() {
                sctx.request_repaint_after(Duration::from_millis(100));
            }
        });
    }

    fn screenshot_body(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let busy = self.shot.busy();
        let ctx = ui.ctx().clone();

        ui.add_enabled_ui(!busy, |ui| {
            section_label(ui, "Capture");
            let mut mode = self.capture_mode();
            let options: Vec<(CaptureMode, Option<Icon>, &str)> = CaptureMode::ALL
                .iter()
                .filter(|m| self.mode_available(**m))
                .map(|m| (*m, Some(m.icon()), m.title()))
                .collect();
            let size = vec2(ui.available_width(), 34.0);
            if segmented_sized(ui, "shot-mode", &mut mode, &options, size).changed() {
                self.set_shot_mode(mode);
            }
            let detail = match mode {
                CaptureMode::Screen if self.caps.portal_source => {
                    "You choose the screen in the system dialog".to_string()
                }
                CaptureMode::Screen => String::new(),
                CaptureMode::Window if self.caps.portal_source => {
                    "You choose the window in the system dialog".into()
                }
                CaptureMode::Window => "You click the window to capture".into(),
                CaptureMode::Region => "You draw the area to capture".into(),
            };
            if self.caps.portal_source && mode != CaptureMode::Region {
                // Wayland: the system's sharing dialog chooses; it can be
                // chosen ahead, and is then remembered.
                let window = mode == CaptureMode::Window;
                let what = if window { "window" } else { "screen" };
                let saved = backend::has_saved_portal_source(window);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if saved {
                            format!("The {what} you chose before")
                        } else {
                            format!("You choose the {what} in the system dialog")
                        })
                        .size(theme::TEXT_SMALL)
                        .color(p.muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let label = if saved { "Change…" } else { "Choose…" };
                        if button_sized(ui, None, label, ButtonKind::Secondary, 84.0, CONTROL_H)
                            .clicked()
                        {
                            self.start_pick_portal_source(window, &ctx);
                        }
                    });
                });
            } else if mode == CaptureMode::Screen && self.monitors.len() > 1 {
                let labels: Vec<String> = self.monitors.iter().map(|m| m.label()).collect();
                let current = labels
                    .get(self.selected_monitor)
                    .cloned()
                    .unwrap_or_else(|| "No displays found".into());
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), CONTROL_H),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        select_index(ui, "shot-monitor", &current, &labels, &mut self.selected_monitor);
                    },
                );
            } else if !detail.is_empty() {
                ui.label(RichText::new(detail).size(theme::TEXT_SMALL).color(p.muted));
            }

            ui.add_space(4.0);
            section_label(ui, "Delay");
            let mut delay = self.shot.delay;
            let options = [
                (0u8, None, "None"),
                (3, None, "3 s"),
                (5, None, "5 s"),
                (10, None, "10 s"),
            ];
            let size = vec2(ui.available_width(), CONTROL_H);
            if segmented_sized(ui, "shot-delay", &mut delay, &options, size).changed() {
                self.shot.delay = delay;
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Copy to clipboard")
                        .size(theme::TEXT_BODY)
                        .color(p.text_soft),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    crate::kit::switch(
                        ui,
                        &mut self.shot.copy,
                        "Also copy each screenshot, ready to paste",
                    );
                });
            });

            ui.add_space(4.0);
            section_label(ui, "Save to");
            let folder = folder_or(&self.screenshot_dir, util::screenshots_dir);
            let mut browse = false;
            let mut open_folder = false;
            ui.horizontal(|ui| {
                ui.set_height(CONTROL_H);
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if icon_button_sized(ui, Icon::FolderOpen, "Open the folder", CONTROL_H)
                        .clicked()
                    {
                        open_folder = true;
                    }
                    if button_sized(ui, None, "Change…", ButtonKind::Secondary, 84.0, CONTROL_H)
                        .clicked()
                    {
                        browse = true;
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(folder.display().to_string())
                                .size(theme::TEXT_SMALL)
                                .color(p.muted),
                        )
                        .truncate(),
                    )
                    .on_hover_text(folder.display().to_string());
                });
            });
            if browse {
                self.browse_folder(FolderKind::Screenshots);
            }
            if open_folder {
                let dir = self.screenshot_dir.clone();
                self.open_folder(&dir, util::screenshots_dir);
            }
        });

        ui.add_space(6.0);
        let label = match self.shot.phase {
            ShotPhase::Waiting(at) => {
                let left = at.saturating_duration_since(Instant::now()).as_secs_f32().ceil();
                format!("Capturing in {left:.0}…")
            }
            ShotPhase::Picking => "Choose what to capture…".into(),
            ShotPhase::Capturing => "Capturing…".into(),
            ShotPhase::Idle => "Capture".into(),
        };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let mut capture = false;
        let mut cancel = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            if busy {
                ui.horizontal(|ui| {
                    let w = ui.available_width() - 96.0 - ui.spacing().item_spacing.x;
                    ui.add_enabled_ui(false, |ui| {
                        button_sized(ui, Some(Icon::Screenshot), &label, ButtonKind::Primary, w, 40.0);
                    });
                    if button_sized(ui, None, "Cancel", ButtonKind::Secondary, 96.0, 40.0)
                        .on_hover_text("Stop the countdown (Esc)")
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            } else if button_sized(
                ui,
                Some(Icon::Screenshot),
                &label,
                ButtonKind::Primary,
                ui.available_width(),
                40.0,
            )
            .on_hover_text("Take the screenshot (F11)")
            .clicked()
            {
                capture = true;
            }
        });
        if capture {
            self.begin_screenshot(&ctx);
        }
        if cancel && matches!(self.shot.phase, ShotPhase::Waiting(_) | ShotPhase::Picking) {
            self.finish_screenshot(&ctx, None);
        }

        if let Some(notice) = self.shot.notice.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(notice).size(theme::TEXT_SMALL).color(p.caution));
            });
        }

        ui.add_space(4.0);
        self.last_screenshot(ui);
    }

    /// The last screenshot: its picture, name and what to do with it.
    fn last_screenshot(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let area = ui.available_rect_before_wrap();
        let (rect, _) = ui.allocate_exact_size(area.size(), Sense::hover());
        ui.painter().rect(
            rect,
            CornerRadius::same(theme::RADIUS_PANEL),
            p.surface,
            Stroke::new(1.0, p.border_soft),
            StrokeKind::Inside,
        );
        let inner = rect.shrink(10.0);
        let Some(path) = self.shot.last.clone().filter(|path| path.exists()) else {
            ui.painter().text(
                inner.center(),
                egui::Align2::CENTER_CENTER,
                "Your screenshot appears here",
                egui::FontId::proportional(theme::TEXT_SMALL),
                p.muted_dim,
            );
            return;
        };
        if self.shot.thumb.as_ref().map(|(p, _, _)| p) != Some(&path) {
            self.shot.thumb = load_png(&path).ok().map(|image| {
                let size = image.size;
                let texture = ui.ctx().load_texture(
                    "last-screenshot",
                    image,
                    egui::TextureOptions::LINEAR,
                );
                (path.clone(), texture, size)
            });
        }

        let buttons_h = CONTROL_H;
        let name_h = 18.0;
        let picture = egui::Rect::from_min_max(
            inner.min,
            egui::pos2(inner.right(), inner.bottom() - buttons_h - name_h - 14.0),
        );
        if let Some((_, texture, [w, h])) = &self.shot.thumb {
            let scale = (picture.width() / *w as f32).min(picture.height() / *h as f32);
            let shown = egui::Rect::from_center_size(
                picture.center(),
                vec2(*w as f32 * scale, *h as f32 * scale),
            );
            ui.painter().image(
                texture.id(),
                shown,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let name_rect = egui::Rect::from_min_size(
            egui::pos2(inner.left(), picture.bottom() + 6.0),
            vec2(inner.width(), name_h),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(name_rect), |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(format!("{} · {}", file_name(&path), util::human_size(size)))
                        .size(theme::TEXT_SMALL)
                        .color(p.text_soft),
                )
                .truncate(),
            );
        });
        let row = egui::Rect::from_min_size(
            egui::pos2(inner.left(), inner.bottom() - buttons_h),
            vec2(inner.width(), buttons_h),
        );
        let mut open = false;
        let mut reveal = false;
        let mut copy = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::left_to_right(Align::Center)),
            |ui| {
                let gap = ui.spacing().item_spacing.x;
                let w = (ui.available_width() - 2.0 * gap) / 3.0;
                open = button_sized(ui, Some(Icon::Open), "Open", ButtonKind::Secondary, w, buttons_h)
                    .clicked();
                copy = button_sized(ui, Some(Icon::Copy), "Copy", ButtonKind::Secondary, w, buttons_h)
                    .clicked();
                reveal =
                    button_sized(ui, Some(Icon::Folder), "Show", ButtonKind::Secondary, w, buttons_h)
                        .on_hover_text("Show the file in its folder")
                        .clicked();
            },
        );
        if open {
            self.open_capture(&path, false);
        }
        if reveal {
            self.open_capture(&path, true);
        }
        if copy {
            self.shot.copy_pending = true;
        }
    }

    /// Chooses what screenshots capture, without opening the area selector
    /// yet: it opens when the screenshot is taken.
    fn set_shot_mode(&mut self, mode: CaptureMode) {
        if !self.mode_available(mode) || self.is_busy() {
            return;
        }
        match mode {
            CaptureMode::Screen => {
                self.mode = TargetMode::Monitor;
                self.region_enabled = false;
            }
            CaptureMode::Window => {
                self.mode = TargetMode::Window;
                self.region_enabled = false;
                if !self.caps.portal_source {
                    self.refresh_windows();
                }
            }
            CaptureMode::Region => {
                self.mode = TargetMode::Monitor;
                self.region_enabled = true;
            }
        }
    }
}

fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(theme::TEXT_SMALL - 1.0)
            .family(theme::bold())
            .color(pal().muted),
    );
}

/// Reads a PNG as an image egui can show or copy.
fn load_png(path: &Path) -> Result<egui::ColorImage, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("The image is too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let pixels = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => pixels
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => pixels
            .chunks_exact(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        png::ColorType::Indexed => return Err("Unsupported PNG colors".into()),
    };
    Ok(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}
