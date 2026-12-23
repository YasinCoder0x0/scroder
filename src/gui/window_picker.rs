//! The window chooser.
//!
//! A full-screen view shows every open window as a tile with a live picture
//! of it, minimized windows and Scroder's own window included. The window
//! captured last (or the frontmost one) starts out selected. Click a tile to
//! select it, double-click it or press Enter to capture it, use the arrow
//! keys to move the selection, and Esc to close the chooser. The toolbar at
//! the bottom switches between a screenshot and a recording.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Rect, Sense, Stroke,
    StrokeKind, TextureHandle, Vec2,
};
use parking_lot::Mutex;

use super::region_picker::{capture_toolbar, PickAction, Tool};
use crate::backend;
use crate::icons::{self, Icon};
use crate::media::{CaptureTarget, DisplaySource, PreviewFrame, WindowSource};
use crate::theme::{self, pal};

/// Width of the pictures sent back for the tiles.
const THUMB_PIXELS: u32 = 560;
const TILE_W: f32 = 300.0;
const THUMB_H: f32 = 176.0;
const LABEL_H: f32 = 52.0;
const GAP: f32 = 22.0;
/// How many window pictures are taken at the same time.
const PARALLEL_GRABS: usize = 6;
/// Room around the grid for the frame drawn just outside each tile.
const TILE_PAD: f32 = 10.0;
const TOOLBAR_SIZE: Vec2 = vec2(640.0, 68.0);
const BACKDROP: Color32 = Color32::from_rgba_premultiplied(9, 10, 12, 236);

enum Thumb {
    Loading,
    Ready(TextureHandle, Vec2),
    /// Minimized, or the picture could not be taken.
    None,
}

/// What the background thread sends back: each window's icon first, then
/// the pictures.
enum Loaded {
    Icon(usize, PreviewFrame),
    Thumb(usize, Option<PreviewFrame>),
}

pub(super) struct WindowPicker {
    viewport_id: egui::ViewportId,
    monitor: DisplaySource,
    windows: Vec<WindowSource>,
    thumbs: Vec<Thumb>,
    /// Pictures taken before the chooser opened (see
    /// `backend::window_previews`), used for the tiles in place of grabs.
    previews: Vec<Option<PreviewFrame>>,
    icons: Vec<Option<TextureHandle>>,
    rx: Option<Receiver<Loaded>>,
    started: bool,
    selected: usize,
    focused_once: bool,
    scroll_to_selected: bool,
    pub action: PickAction,
    pub done: bool,
    /// The window to capture, once done; `None` when the chooser was closed.
    pub chosen: Option<WindowSource>,
}

impl WindowPicker {
    /// `windows` front to back; `preferred` is selected when it is open.
    pub(super) fn new(
        monitor: DisplaySource,
        windows: Vec<WindowSource>,
        preferred: Option<u64>,
        action: PickAction,
    ) -> Self {
        let selected = preferred
            .and_then(|id| windows.iter().position(|w| w.id == id))
            .unwrap_or(0);
        let thumbs = windows
            .iter()
            .map(|w| if w.minimized { Thumb::None } else { Thumb::Loading })
            .collect();
        let icons = windows.iter().map(|_| None).collect();
        // Before the chooser covers the screen, which is where a window's
        // picture comes from on X11.
        let previews = backend::window_previews(&windows);
        Self {
            viewport_id: egui::ViewportId::from_hash_of("scroder-window-picker"),
            monitor,
            windows,
            thumbs,
            previews,
            icons,
            rx: None,
            started: false,
            selected,
            focused_once: false,
            scroll_to_selected: true,
            action,
            done: false,
            chosen: None,
        }
    }

    /// Takes the pictures for the tiles one after another, off the UI thread.
    fn start_thumbnails(&mut self, ctx: &egui::Context) {
        self.started = true;
        let mut previews = std::mem::take(&mut self.previews).into_iter();
        let jobs: Vec<(usize, WindowSource, Option<PreviewFrame>)> = self
            .windows
            .iter()
            .enumerate()
            .map(|(i, w)| (i, w.clone(), previews.next().flatten()))
            .collect();
        if jobs.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        let viewport = self.viewport_id;
        std::thread::Builder::new()
            .name("scroder-window-thumbs".into())
            .spawn(move || {
                for (i, window, _) in &jobs {
                    if let Some(icon) = backend::window_icon(window.id) {
                        if tx.send(Loaded::Icon(*i, icon)).is_err() {
                            return;
                        }
                    }
                }
                wake.request_repaint_of(viewport);
                // Each picture takes a second or two to arrive, so several
                // are taken at once rather than leaving the last tiles empty.
                let open: Vec<(usize, WindowSource, Option<PreviewFrame>)> =
                    jobs.into_iter().filter(|(_, w, _)| !w.minimized).collect();
                for batch in open.chunks(PARALLEL_GRABS) {
                    std::thread::scope(|scope| {
                        for (i, window, preview) in batch {
                            let tx = tx.clone();
                            let wake = &wake;
                            scope.spawn(move || {
                                let frame = match preview {
                                    Some(frame) => Some(super::downscale(frame, THUMB_PIXELS)),
                                    None => backend::grab(&CaptureTarget::Window(window.clone()))
                                        .ok()
                                        .filter(|f| f.width > 0 && f.height > 0)
                                        .map(|f| super::downscale(&f, THUMB_PIXELS)),
                                };
                                if tx.send(Loaded::Thumb(*i, frame)).is_ok() {
                                    wake.request_repaint_of(viewport);
                                }
                            });
                        }
                    });
                }
            })
            .ok();
        self.rx = Some(rx);
    }

    fn receive_thumbnails(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else {
            return;
        };
        loop {
            match rx.try_recv() {
                Ok(Loaded::Icon(i, icon)) => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [icon.width as usize, icon.height as usize],
                        &icon.rgba,
                    );
                    self.icons[i] = Some(ctx.load_texture(
                        format!("window-icon-{i}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                Ok(Loaded::Thumb(i, frame)) => {
                    self.thumbs[i] = match frame {
                        Some(frame) => {
                            let size = vec2(frame.width as f32, frame.height as f32);
                            let image = egui::ColorImage::from_rgba_unmultiplied(
                                [frame.width as usize, frame.height as usize],
                                &frame.rgba,
                            );
                            let texture = ctx.load_texture(
                                format!("window-thumb-{i}"),
                                image,
                                egui::TextureOptions::LINEAR,
                            );
                            Thumb::Ready(texture, size)
                        }
                        None => Thumb::None,
                    };
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.rx = None;
                    break;
                }
            }
        }
    }

    fn finish(&mut self, capture: bool) {
        self.chosen = capture
            .then(|| self.windows.get(self.selected).cloned())
            .flatten();
        self.done = true;
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if !self.started {
            self.start_thumbnails(&ctx);
        }
        self.receive_thumbnails(&ctx);

        let screen = ctx.content_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(screen, 0.0, BACKDROP);

        // Heading.
        let verb = match self.action {
            PickAction::Screenshot => "capture",
            PickAction::Record => "record",
        };
        painter.text(
            pos2(screen.center().x, screen.top() + 58.0),
            Align2::CENTER_CENTER,
            format!("Choose the window to {verb}"),
            FontId::new(24.0, theme::bold()),
            Color32::WHITE,
        );
        painter.text(
            pos2(screen.center().x, screen.top() + 90.0),
            Align2::CENTER_CENTER,
            "Click a window to select it, then press the button below. Double-click a window \
             to start right away. Minimized windows are restored first.",
            FontId::proportional(14.0),
            Color32::from_gray(170),
        );

        let toolbar = Rect::from_center_size(
            pos2(
                screen.center().x,
                screen.bottom() - 40.0 - TOOLBAR_SIZE.y / 2.0,
            ),
            vec2(TOOLBAR_SIZE.x.min(screen.width() - 16.0), TOOLBAR_SIZE.y),
        );
        let grid_area = Rect::from_min_max(
            pos2(screen.left() + 40.0, screen.top() + 130.0),
            pos2(screen.right() - 40.0, toolbar.top() - 28.0),
        );

        let n = self.windows.len();
        let cols = (((grid_area.width() + GAP) / (TILE_W + GAP)).floor() as usize).clamp(1, 6);
        let cols_used = cols.min(n.max(1));
        let tile = vec2(TILE_W, THUMB_H + LABEL_H);

        let mut activate = false;
        if n == 0 {
            painter.text(
                grid_area.center(),
                Align2::CENTER_CENTER,
                "No windows are open. Open the window you want, or choose Screen or Region.",
                FontId::proportional(15.0),
                Color32::from_gray(190),
            );
        } else {
            let rows = n.div_ceil(cols);
            let content_h = rows as f32 * tile.y + (rows.saturating_sub(1)) as f32 * GAP;
            let grid_w = cols_used as f32 * tile.x + (cols_used - 1) as f32 * GAP;
            // Centred when everything fits, scrolling from the top when not.
            let top = if content_h + 2.0 * TILE_PAD < grid_area.height() {
                grid_area.center().y - content_h / 2.0 - TILE_PAD
            } else {
                grid_area.top()
            };
            let viewport_rect = Rect::from_min_max(pos2(grid_area.left(), top), grid_area.max);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(viewport_rect)
                    .layout(egui::Layout::top_down(egui::Align::Center)),
            );
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(viewport_rect.height())
                .show(&mut child, |ui| {
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), content_h + 2.0 * TILE_PAD),
                        Sense::hover(),
                    );
                    let left = rect.center().x - grid_w / 2.0;
                    for i in 0..n {
                        let (row, col) = (i / cols, i % cols);
                        let tile_rect = Rect::from_min_size(
                            pos2(
                                left + col as f32 * (tile.x + GAP),
                                rect.top() + TILE_PAD + row as f32 * (tile.y + GAP),
                            ),
                            tile,
                        );
                        let resp = ui.interact(
                            tile_rect,
                            ui.scope_id().with(("window-tile", self.windows[i].id)),
                            Sense::click(),
                        );
                        if resp.clicked() {
                            self.selected = i;
                        }
                        if resp.double_clicked() {
                            self.selected = i;
                            activate = true;
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if i == self.selected && self.scroll_to_selected {
                            ui.scroll_to_rect(tile_rect.expand(TILE_PAD), None);
                        }
                        self.paint_tile(ui, tile_rect, i, resp.hovered());
                    }
                });
            self.scroll_to_selected = false;
        }

        // Keyboard.
        let (left, right, up, down, enter, escape) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape) || i.viewport().close_requested(),
            )
        });
        if n > 0 {
            let before = self.selected;
            if left {
                self.selected = self.selected.saturating_sub(1);
            }
            if right {
                self.selected = (self.selected + 1).min(n - 1);
            }
            if up && self.selected >= cols {
                self.selected -= cols;
            }
            if down && self.selected + cols < n {
                self.selected += cols;
            }
            if self.selected != before {
                self.scroll_to_selected = true;
            }
        }

        let info = self
            .windows
            .get(self.selected)
            .map(|w| format!("{} × {}", w.width, w.height));
        let tool = capture_toolbar(ui, toolbar, self.action, "window", info, 1.0, true);
        match tool {
            Some(Tool::Set(action)) => self.action = action,
            Some(Tool::Capture) => activate = true,
            Some(Tool::Cancel) => {
                self.finish(false);
                return;
            }
            None => {}
        }
        if escape {
            self.finish(false);
        } else if (activate || enter) && n > 0 {
            self.finish(true);
        }
    }

    fn paint_tile(&self, ui: &mut egui::Ui, rect: Rect, i: usize, hovered: bool) {
        let p = pal();
        let window = &self.windows[i];
        let selected = i == self.selected;
        let painter = &ui.painter().clone();

        let (fill, stroke) = if selected {
            (p.accent.gamma_multiply(0.22), Stroke::new(2.5, p.accent_hi))
        } else if hovered {
            (Color32::from_white_alpha(16), Stroke::new(1.0, Color32::from_white_alpha(70)))
        } else {
            (Color32::from_white_alpha(8), Stroke::new(1.0, Color32::from_white_alpha(26)))
        };
        painter.rect(
            rect.expand(6.0),
            CornerRadius::same(12),
            fill,
            stroke,
            StrokeKind::Inside,
        );

        // Picture of the window, fitted and centred.
        let thumb_area = Rect::from_min_size(rect.min, vec2(rect.width(), THUMB_H)).shrink(4.0);
        painter.rect_filled(thumb_area, CornerRadius::same(7), Color32::from_black_alpha(120));
        match &self.thumbs[i] {
            Thumb::Ready(texture, size) => {
                let scale = (thumb_area.width() / size.x).min(thumb_area.height() / size.y);
                let image = Rect::from_center_size(thumb_area.center(), *size * scale);
                painter.image(
                    texture.id(),
                    image,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                painter.rect_stroke(
                    image,
                    CornerRadius::same(2),
                    Stroke::new(1.0, Color32::from_white_alpha(20)),
                    StrokeKind::Outside,
                );
            }
            Thumb::Loading => {
                let spinner = Rect::from_center_size(thumb_area.center(), Vec2::splat(26.0));
                ui.put(
                    spinner,
                    crate::theme::spinner(24.0, Color32::from_gray(150)),
                );
            }
            Thumb::None => {
                let icon_rect =
                    Rect::from_center_size(thumb_area.center() - vec2(0.0, 14.0), Vec2::splat(56.0));
                match &self.icons[i] {
                    Some(texture) => {
                        painter.image(
                            texture.id(),
                            icon_rect,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    None => icons::paint(painter, icon_rect.shrink(8.0), Icon::Window, Color32::from_gray(140)),
                }
                painter.text(
                    thumb_area.center() + vec2(0.0, 34.0),
                    Align2::CENTER_CENTER,
                    if window.minimized {
                        "Restored when you start"
                    } else {
                        "No preview"
                    },
                    FontId::proportional(12.5),
                    Color32::from_gray(160),
                );
            }
        }
        if window.minimized {
            let galley = painter.layout_no_wrap(
                "Minimized".into(),
                FontId::new(11.0, theme::bold()),
                Color32::WHITE,
            );
            let pill = Rect::from_min_size(
                thumb_area.min + vec2(8.0, 8.0),
                galley.size() + vec2(14.0, 6.0),
            );
            painter.rect_filled(pill, CornerRadius::same(crate::theme::RADIUS), Color32::from_black_alpha(190));
            painter.galley(pill.min + vec2(7.0, 3.0), galley, Color32::WHITE);
        }
        if selected {
            let badge = thumb_area.right_top() + vec2(-16.0, 16.0);
            painter.circle(badge, 12.0, p.accent, Stroke::new(2.0, Color32::WHITE));
            icons::paint(
                painter,
                Rect::from_center_size(badge, Vec2::splat(14.0)),
                Icon::Check,
                p.on_accent,
            );
        }

        // Application and title, after the app's icon.
        let icon_size = 20.0;
        let has_icon = self.icons[i].is_some();
        if let Some(texture) = &self.icons[i] {
            painter.image(
                texture.id(),
                Rect::from_min_size(pos2(rect.left() + 6.0, rect.top() + THUMB_H + 7.0), Vec2::splat(icon_size)),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let text_left = rect.left() + 6.0 + if has_icon { icon_size + 8.0 } else { 0.0 };
        let width = rect.right() - 6.0 - text_left;
        // Scroder's own windows carry its app id ("scroder") as their class.
        let app = if super::is_scroder_window(window) {
            crate::APP_NAME.to_string()
        } else if window.app.is_empty() {
            window.title.clone()
        } else {
            window.app.clone()
        };
        let app_galley = layout_line(
            painter,
            app,
            FontId::new(14.5, theme::bold()),
            Color32::WHITE,
            width,
        );
        painter.galley(
            pos2(text_left, rect.top() + THUMB_H + 6.0),
            app_galley,
            Color32::WHITE,
        );
        let title_galley = layout_line(
            painter,
            window.title.clone(),
            FontId::proportional(12.5),
            Color32::from_gray(165),
            width,
        );
        painter.galley(
            pos2(text_left, rect.top() + THUMB_H + 28.0),
            title_galley,
            Color32::from_gray(165),
        );
    }
}

fn layout_line(
    painter: &egui::Painter,
    text: String,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

/// Shows the chooser's window while it is open.
pub(super) fn show(ctx: &egui::Context, shared: &Arc<Mutex<Option<WindowPicker>>>) {
    let (viewport_id, monitor) = {
        let guard = shared.lock();
        let Some(picker) = guard.as_ref() else {
            return;
        };
        (picker.viewport_id, picker.monitor.clone())
    };
    let (px, py) = monitor.logical_position();
    let (sw, sh) = monitor.logical_size();
    let builder = egui::ViewportBuilder::default()
        .with_title(crate::WINDOW_PICKER_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_icon(super::window_icon())
        .with_position(pos2(px, py))
        .with_inner_size([sw, sh]);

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
            rctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(true));
            rctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            rctx.send_viewport_cmd(egui::ViewportCommand::Close);
            rctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    });
}

/// Debug builds: `SCRODER_UI_SNAPSHOT_WINDOWS=record|screenshot` draws the
/// chooser over the main window with the windows that are open, for
/// interface snapshots.
pub(super) fn snapshot_preview(ctx: &egui::Context) {
    static PREVIEW: Mutex<Option<WindowPicker>> = Mutex::new(None);
    if !cfg!(debug_assertions) {
        return;
    }
    let Ok(which) = std::env::var("SCRODER_UI_SNAPSHOT_WINDOWS") else {
        return;
    };
    let screen = ctx.content_rect();
    let mut guard = PREVIEW.lock();
    let picker = guard.get_or_insert_with(|| {
        let monitor = DisplaySource {
            id: 0,
            index: 0,
            name: "Preview".into(),
            x: 0,
            y: 0,
            width: screen.width() as u32,
            height: screen.height() as u32,
            scale: 1.0,
            refresh_hz: 60,
            primary: true,
        };
        let action = if which == "screenshot" {
            PickAction::Screenshot
        } else {
            PickAction::Record
        };
        WindowPicker::new(monitor, backend::list_windows(), None, action)
    });
    egui::Area::new(egui::Id::NULL.with("window-picker-preview"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            picker.ui(ui);
        });
    ctx.request_repaint();
}
