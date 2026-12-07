use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use eframe::egui;
use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};

use crate::backend::{self, ActiveRecording};
use crate::editor::{self, Editor, EditorEvent};
use crate::history::{self, HistoryEntry};
use crate::hotkey::{HotkeyAction, HotkeyListener};
use crate::icons::{self, Icon};
use crate::media::{
    truncate, AspectRatio, Capabilities, CaptureTarget, Codec, Corner, DisplaySource,
    PreviewFrame, RecordingOptions, Region, WebcamOptions, WindowSource,
};
use crate::shell;
use crate::theme::{self, pal};
use crate::util;

const HISTORY_PREVIEW: usize = 6;
const RECORDING_BAR_TITLE: &str = "Scroder recording controls";
const PANEL_GAP: f32 = 4.0;
const PANEL_TAB_H: f32 = 28.0;
/// Height shared by buttons, inputs and dropdowns that sit side by side.
pub(crate) const CONTROL_H: f32 = 28.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetMode {
    Monitor,
    Window,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quality {
    Low,
    Balanced,
    High,
    Ultra,
    Maximum,
}

impl Quality {
    const ALL: [Quality; 5] = [
        Quality::Low,
        Quality::Balanced,
        Quality::High,
        Quality::Ultra,
        Quality::Maximum,
    ];

    fn label(self) -> &'static str {
        match self {
            Quality::Low => "Low · smallest",
            Quality::Balanced => "Balanced",
            Quality::High => "High",
            Quality::Ultra => "Ultra",
            Quality::Maximum => "Maximum · highest",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Quality::Low => "Low",
            Quality::Balanced => "Balanced",
            Quality::High => "High",
            Quality::Ultra => "Ultra",
            Quality::Maximum => "Maximum",
        }
    }

    fn bpp(self) -> f32 {
        match self {
            Quality::Low => 0.08,
            Quality::Balanced => 0.16,
            Quality::High => 0.28,
            Quality::Ultra => 0.44,
            Quality::Maximum => 0.68,
        }
    }

    fn crf(self) -> Option<u8> {
        Some(match self {
            Quality::Low => 26,
            Quality::Balanced => 21,
            Quality::High => 17,
            Quality::Ultra => 15,
            Quality::Maximum => 12,
        })
    }

    fn audio_bitrate(self) -> u32 {
        match self {
            Quality::Low => 128_000,
            Quality::Balanced => 192_000,
            Quality::High => 256_000,
            Quality::Ultra | Quality::Maximum => 320_000,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Record,
    Edit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FolderKind {
    Recordings,
    Screenshots,
}

enum Task {
    Idle,
    PickingFolder(Receiver<Option<PathBuf>>, FolderKind),
    PickingPortalSource {
        window: bool,
        rx: Receiver<Result<(u32, u32), String>>,
    },
    GrabbingRegion {
        monitor: DisplaySource,
        fullscreen: bool,
        rx: Receiver<Result<PreviewFrame, String>>,
    },
}

struct ShotSpec {
    target: CaptureTarget,
    region: Option<Region>,
    dir: PathBuf,
}

#[derive(Clone)]
struct ReadyCard {
    source: String,
    fps: u32,
    countdown_secs: u8,
    output_dir: PathBuf,
    options: RecordingOptions,
}

enum LiveOutcome {
    VideoSaved {
        path: PathBuf,
        duration: f64,
        quit: bool,
        restore_root: bool,
    },
    VideoError {
        err: String,
        quit: bool,
        restore_root: bool,
    },
    ScreenshotSaved(PathBuf),
    ScreenshotError(String),
    Notice(String),
    OpenEditor,
}

struct LiveCapture {
    ready: Option<ReadyCard>,
    active_ready: Option<ReadyCard>,
    recording: Option<ActiveRecording>,
    countdown: Option<(u8, Instant, RecordingOptions)>,
    starting_rx: Option<Receiver<Result<ActiveRecording, String>>>,
    stopping_rx: Option<Receiver<Result<PathBuf, String>>>,
    restarting_rx: Option<Receiver<()>>,
    screenshot_rx: Option<Receiver<Result<PathBuf, String>>>,
    shot_spec: Option<ShotSpec>,
    pending_duration: Option<f64>,
    fps_mark: Instant,
    fps_frames: u64,
    display_fps: f32,
    max_duration_secs: u64,
    audio_sys: bool,
    audio_mic: bool,
    portal_mode: bool,
    minimize_on_record: bool,
    root_minimized: bool,
    bar_excluded: bool,
    minimize_pending: Option<Instant>,
    bar_saved: Option<(PathBuf, f64)>,
    quit_after_stop: bool,
    outcomes: Vec<LiveOutcome>,
}

impl Default for LiveCapture {
    fn default() -> Self {
        Self {
            ready: None,
            active_ready: None,
            recording: None,
            countdown: None,
            starting_rx: None,
            stopping_rx: None,
            restarting_rx: None,
            screenshot_rx: None,
            shot_spec: None,
            pending_duration: None,
            fps_mark: Instant::now(),
            fps_frames: 0,
            display_fps: 0.0,
            max_duration_secs: 0,
            audio_sys: false,
            audio_mic: false,
            portal_mode: false,
            minimize_on_record: true,
            root_minimized: false,
            bar_excluded: false,
            minimize_pending: None,
            bar_saved: None,
            quit_after_stop: false,
            outcomes: Vec::new(),
        }
    }
}

impl LiveCapture {
    fn is_busy(&self) -> bool {
        self.recording.is_some()
            || self.starting_rx.is_some()
            || self.stopping_rx.is_some()
            || self.restarting_rx.is_some()
            || self.screenshot_rx.is_some()
    }

    fn is_active_session(&self) -> bool {
        self.recording.is_some()
            || self.countdown.is_some()
            || self.starting_rx.is_some()
            || self.stopping_rx.is_some()
            || self.restarting_rx.is_some()
    }

    fn bar_should_show(&self) -> bool {
        self.ready.is_some() || self.is_active_session() || self.bar_saved.is_some()
    }
}

fn live_begin_from_ready(live: &Arc<Mutex<LiveCapture>>) {
    let start_opts = {
        let mut l = live.lock();
        if l.is_busy() || l.countdown.is_some() {
            return;
        }
        let Some(ready) = l.ready.take() else {
            return;
        };
        l.active_ready = Some(ready.clone());
        let mut options = ready.options;
        options.output = util::timestamped_path(&ready.output_dir, "mp4");
        l.bar_saved = None;
        l.quit_after_stop = false;
        if ready.countdown_secs > 0 {
            l.countdown = Some((
                ready.countdown_secs,
                Instant::now() + Duration::from_secs(1),
                options,
            ));
            None
        } else {
            Some(options)
        }
    };
    if let Some(options) = start_opts {
        live_start_options(live, options);
    }
}

fn live_restart(live: &Arc<Mutex<LiveCapture>>) {
    let recording = {
        let mut l = live.lock();
        if l.starting_rx.is_some() || l.stopping_rx.is_some() || l.restarting_rx.is_some() {
            return;
        }
        let Some(recording) = l.recording.take() else {
            return;
        };
        l.pending_duration = None;
        l.bar_saved = None;
        recording
    };
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("scroder-restart".to_string())
        .spawn(move || {
            recording.abort();
            let _ = tx.send(());
        })
        .ok();
    live.lock().restarting_rx = Some(rx);
}

fn live_start_options(live: &Arc<Mutex<LiveCapture>>, options: RecordingOptions) {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("scroder-start".to_string())
        .spawn(move || {
            let result = backend::start(options).map_err(|e| format!("{e:#}"));
            let _ = tx.send(result);
        })
        .ok();
    live.lock().starting_rx = Some(rx);
}

fn live_stop(live: &Arc<Mutex<LiveCapture>>) {
    let recording = {
        let mut l = live.lock();
        let Some(recording) = l.recording.take() else {
            return;
        };
        l.pending_duration = Some(recording.elapsed().as_secs_f64());
        recording
    };
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("scroder-stop".to_string())
        .spawn(move || {
            let result = recording.stop().map_err(|e| format!("{e:#}"));
            let _ = tx.send(result);
        })
        .ok();
    live.lock().stopping_rx = Some(rx);
}

fn live_toggle_pause(live: &Arc<Mutex<LiveCapture>>) {
    let l = live.lock();
    if let Some(recording) = &l.recording {
        if recording.is_paused() {
            recording.resume();
        } else {
            recording.pause();
        }
    }
}

fn live_screenshot(live: &Arc<Mutex<LiveCapture>>, fallback_dir: Option<&str>) {
    let (target, region, dir) = {
        let l = live.lock();
        if l.screenshot_rx.is_some() || l.starting_rx.is_some() || l.stopping_rx.is_some() {
            return;
        }
        let Some(spec) = &l.shot_spec else {
            return;
        };
        let dir = if spec.dir.as_os_str().is_empty() {
            fallback_dir
                .map(|s| folder_or(s, util::screenshots_dir))
                .unwrap_or_else(util::screenshots_dir)
        } else {
            spec.dir.clone()
        };
        (spec.target.clone(), spec.region, dir)
    };

    if let Err(err) = std::fs::create_dir_all(&dir) {
        live.lock().outcomes.push(LiveOutcome::ScreenshotError(format!(
            "Cannot create the screenshots folder: {err}"
        )));
        return;
    }
    let path = util::timestamped_path(&dir, "png");
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("scroder-screenshot".to_string())
        .spawn(move || {
            let result =
                backend::screenshot(&target, region, path).map_err(|err| format!("{err:#}"));
            let _ = tx.send(result);
        })
        .ok();
    live.lock().screenshot_rx = Some(rx);
}

fn live_tick(live: &Arc<Mutex<LiveCapture>>, ctx: &egui::Context) {
    let mut start_opts: Option<RecordingOptions> = None;
    let mut stop_reason: Option<Option<String>> = None;
    let mut saved_for_history: Option<(PathBuf, String, f64)> = None;
    let mut restore_root = false;

    {
        let mut l = live.lock();

        if let Some((secs_left, deadline, _)) = l.countdown.as_ref() {
            if Instant::now() >= *deadline {
                let next = secs_left.saturating_sub(1);
                if next == 0 {
                    if let Some((_, _, opts)) = l.countdown.take() {
                        start_opts = Some(opts);
                    }
                } else if let Some((secs, dl, _)) = l.countdown.as_mut() {
                    *secs = next;
                    *dl += Duration::from_secs(1);
                }
            }
        }

        if let Some(rx) = l.starting_rx.take() {
            match rx.try_recv() {
                Ok(Ok(recording)) => {
                    l.recording = Some(recording);
                    l.fps_mark = Instant::now();
                    l.fps_frames = 0;
                    l.display_fps = 0.0;
                    l.bar_saved = None;
                    if l.minimize_on_record && !l.portal_mode {
                        l.minimize_pending = Some(Instant::now());
                    }
                }
                Ok(Err(err)) => {
                    let quit = l.quit_after_stop;
                    let restore_root = l.minimize_on_record;
                    l.outcomes.push(LiveOutcome::VideoError {
                        err,
                        quit,
                        restore_root,
                    });
                }
                Err(TryRecvError::Empty) => l.starting_rx = Some(rx),
                Err(TryRecvError::Disconnected) => {
                    let quit = l.quit_after_stop;
                    let restore_root = l.minimize_on_record;
                    l.outcomes.push(LiveOutcome::VideoError {
                        err: "Recording failed to start.".to_string(),
                        quit,
                        restore_root,
                    });
                }
            }
        }

        let rec_check = l.recording.as_ref().map(|r| {
            (
                r.frames(),
                r.is_paused(),
                r.elapsed(),
                r.is_capture_alive(),
                r.error(),
            )
        });
        if let Some((frames, paused, elapsed, alive, rec_err)) = rec_check {
            let now = Instant::now();
            let dt = now.duration_since(l.fps_mark).as_secs_f32();
            if dt >= 0.5 {
                let measured = frames.saturating_sub(l.fps_frames) as f32 / dt;
                l.display_fps = if paused {
                    0.0
                } else if l.display_fps <= 0.1 {
                    measured
                } else {
                    l.display_fps * 0.55 + measured * 0.45
                };
                l.fps_frames = frames;
                l.fps_mark = now;
            }

            let reached =
                l.max_duration_secs > 0 && elapsed >= Duration::from_secs(l.max_duration_secs);
            if !alive {
                let msg = rec_err.unwrap_or_else(|| "The capture stopped unexpectedly.".into());
                stop_reason = Some(Some(msg));
            } else if reached {
                stop_reason = Some(None);
            }
        }

        if let Some(rx) = l.restarting_rx.take() {
            match rx.try_recv() {
                Ok(()) | Err(TryRecvError::Disconnected) => {
                    l.fps_mark = Instant::now();
                    l.fps_frames = 0;
                    l.display_fps = 0.0;
                    if let Some(ready) = l.active_ready.clone() {
                        let mut options = ready.options;
                        options.output = util::timestamped_path(&ready.output_dir, "mp4");
                        start_opts = Some(options);
                    }
                }
                Err(TryRecvError::Empty) => l.restarting_rx = Some(rx),
            }
        }

        if let Some(rx) = l.stopping_rx.take() {
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    let duration = l.pending_duration.take().unwrap_or(0.0);
                    let quit = l.quit_after_stop;
                    let should_restore = l.minimize_on_record && !quit && !l.portal_mode;
                    restore_root = !quit;
                    l.bar_saved = None;
                    saved_for_history = Some((path.clone(), "video".to_string(), duration));
                    l.outcomes.push(LiveOutcome::VideoSaved {
                        path,
                        duration,
                        quit,
                        restore_root: should_restore,
                    });
                    l.minimize_pending = None;
                }
                Ok(Err(err)) => {
                    l.pending_duration = None;
                    let quit = l.quit_after_stop;
                    let should_restore = l.minimize_on_record && !quit;
                    restore_root = should_restore;
                    l.outcomes.push(LiveOutcome::VideoError {
                        err,
                        quit,
                        restore_root: should_restore,
                    });
                    l.minimize_pending = None;
                }
                Err(TryRecvError::Empty) => l.stopping_rx = Some(rx),
                Err(TryRecvError::Disconnected) => {
                    l.pending_duration = None;
                    let quit = l.quit_after_stop;
                    let should_restore = l.minimize_on_record && !quit;
                    restore_root = should_restore;
                    l.outcomes.push(LiveOutcome::VideoError {
                        err: "Failed to finalize the recording.".to_string(),
                        quit,
                        restore_root: should_restore,
                    });
                    l.minimize_pending = None;
                }
            }
        }

        if let Some(rx) = l.screenshot_rx.take() {
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    saved_for_history = Some((path.clone(), "screenshot".to_string(), 0.0));
                    l.outcomes.push(LiveOutcome::ScreenshotSaved(path));
                }
                Ok(Err(err)) => l.outcomes.push(LiveOutcome::ScreenshotError(err)),
                Err(TryRecvError::Empty) => l.screenshot_rx = Some(rx),
                Err(TryRecvError::Disconnected) => l
                    .outcomes
                    .push(LiveOutcome::ScreenshotError("Screenshot failed.".to_string())),
            }
        }
    }

    if let Some(opts) = start_opts {
        live_start_options(live, opts);
    }
    if let Some(reason) = stop_reason {
        if let Some(msg) = reason {
            live.lock().outcomes.push(LiveOutcome::Notice(msg));
        }
        live_stop(live);
    }
    if let Some((path, kind, duration)) = saved_for_history {
        let mut hist = history::load();
        if !hist.iter().any(|h| h.path == path.to_string_lossy()) {
            hist = history::add(hist, HistoryEntry::new(&path, &kind, duration));
            history::save(&hist);
        }
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
    if restore_root {
        ctx.send_viewport_cmd_to(
            egui::ViewportId::ROOT,
            egui::ViewportCommand::Minimized(false),
        );
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

struct RegionPicker {
    viewport_id: egui::ViewportId,
    monitor: DisplaySource,
    fullscreen: bool,
    aspect_ratio: AspectRatio,
    start: Option<egui::Pos2>,
    current: Option<egui::Pos2>,
    result: Option<Region>,
    done: bool,
    focused_once: bool,
    preview_frame: Option<PreviewFrame>,
    preview_texture: Option<egui::TextureHandle>,
}

fn constrain_region_rect(
    a: egui::Pos2,
    b: egui::Pos2,
    screen: Rect,
    aspect_ratio: AspectRatio,
) -> Rect {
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

fn legacy_prefs_version() -> u8 {
    0
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Prefs {
    #[serde(default = "legacy_prefs_version")]
    prefs_version: u8,
    fps: u32,
    quality: u8,
    codec: u8,
    aspect_ratio: u8,
    aspect_crop: bool,
    system_audio: bool,
    microphone: bool,
    capture_cursor: bool,
    countdown_secs: u8,
    minimize_on_record: bool,
    hotkeys_enabled: bool,
    output_dir: String,
    screenshot_dir: String,
    target_mode: u8,
    monitor_index: usize,
    region_enabled: bool,
    region_x: u32,
    region_y: u32,
    region_width: u32,
    region_height: u32,
    max_duration_secs: u64,
    webcam_enabled: bool,
    webcam_device: usize,
    webcam_size: u8,
    webcam_corner: u8,
    webcam_mirror: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            prefs_version: 2,
            fps: 60,
            quality: 4,
            codec: 0,
            aspect_ratio: 0,
            aspect_crop: true,
            system_audio: true,
            microphone: false,
            capture_cursor: true,
            countdown_secs: 3,
            minimize_on_record: true,
            hotkeys_enabled: true,
            output_dir: util::recordings_dir().to_string_lossy().to_string(),
            screenshot_dir: util::screenshots_dir().to_string_lossy().to_string(),
            target_mode: 0,
            monitor_index: 0,
            region_enabled: false,
            region_x: 0,
            region_y: 0,
            region_width: 0,
            region_height: 0,
            max_duration_secs: 0,
            webcam_enabled: false,
            webcam_device: 0,
            webcam_size: 22,
            webcam_corner: 3,
            webcam_mirror: true,
        }
    }
}

pub struct App {
    caps: Capabilities,
    page: Page,
    editor: Editor,

    monitors: Vec<DisplaySource>,
    windows: Vec<WindowSource>,
    mode: TargetMode,
    selected_monitor: usize,
    selected_window: usize,
    fps: u32,
    quality: Quality,
    codec: Codec,
    aspect_ratio: AspectRatio,
    aspect_crop: bool,
    system_audio: bool,
    microphone: bool,
    capture_cursor: bool,
    countdown_secs: u8,
    minimize_on_record: bool,
    hotkeys_enabled: bool,
    output_dir: String,
    screenshot_dir: String,

    region_enabled: bool,
    region_x: u32,
    region_y: u32,
    region_width: u32,
    region_height: u32,
    region_picker: Arc<Mutex<Option<RegionPicker>>>,

    max_duration_secs: u64,

    webcam_enabled: bool,
    webcam_devices: Vec<String>,
    webcam_device: usize,
    webcam_size: u8,
    webcam_corner: Corner,
    webcam_mirror: bool,

    history: Vec<HistoryEntry>,
    show_all_history: bool,
    pending_delete: Option<String>,

    live: Arc<Mutex<LiveCapture>>,
    task: Task,
    error: Option<String>,
    saved: Option<PathBuf>,

    confirm_quit: bool,
    allow_close: bool,

    saved_prefs: Option<Prefs>,
    window_title: String,

    logo_texture: egui::TextureHandle,
    preview_tex: Option<egui::TextureHandle>,
    preview_rx: Option<Receiver<Result<PreviewFrame, String>>>,
    preview_due: Instant,
    preview_key: String,
    titlebar_themed: bool,
    hotkeys: Option<HotkeyListener>,
    hotkey_error: Option<String>,
    recorder_preview_h: f32,
    portal_screen: Option<(u32, u32)>,
    portal_scale: f32,
    snapshot: Option<crate::snapshot::Snapshot>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);

        let prefs = load_prefs();
        let caps = backend::capabilities();
        let logo_texture = load_logo_texture(&cc.egui_ctx);

        let mut app = Self {
            snapshot: crate::snapshot::Snapshot::from_env(),
            page: Page::Record,
            editor: Editor::new(&cc.egui_ctx),
            monitors: Vec::new(),
            windows: Vec::new(),
            mode: if prefs.target_mode == 1 && caps.window_capture {
                TargetMode::Window
            } else {
                TargetMode::Monitor
            },
            selected_monitor: prefs.monitor_index,
            selected_window: 0,
            fps: match prefs.fps {
                24 | 30 | 60 | 120 => prefs.fps,
                _ => 60,
            },
            quality: match prefs.quality {
                0 => Quality::Low,
                1 => Quality::Balanced,
                2 => Quality::High,
                3 => Quality::Ultra,
                _ => Quality::Maximum,
            },
            codec: if prefs.codec == 1 && caps.hevc {
                Codec::Hevc
            } else {
                Codec::H264
            },
            aspect_ratio: AspectRatio::from_index(prefs.aspect_ratio),
            aspect_crop: prefs.aspect_crop,
            system_audio: prefs.system_audio,
            microphone: prefs.microphone,
            capture_cursor: prefs.capture_cursor,
            countdown_secs: prefs.countdown_secs.min(10),
            minimize_on_record: prefs.minimize_on_record,
            hotkeys_enabled: prefs.hotkeys_enabled,
            output_dir: non_empty_or(prefs.output_dir, util::recordings_dir),
            screenshot_dir: non_empty_or(prefs.screenshot_dir, util::screenshots_dir),
            region_enabled: prefs.region_enabled && caps.region_capture,
            region_x: prefs.region_x,
            region_y: prefs.region_y,
            region_width: prefs.region_width,
            region_height: prefs.region_height,
            region_picker: Arc::new(Mutex::new(None)),
            max_duration_secs: prefs.max_duration_secs,
            webcam_enabled: prefs.webcam_enabled,
            webcam_devices: Vec::new(),
            webcam_device: prefs.webcam_device,
            webcam_size: prefs.webcam_size.clamp(8, 60),
            webcam_corner: Corner::from_index(prefs.webcam_corner),
            webcam_mirror: prefs.webcam_mirror,
            history: history::load(),
            show_all_history: false,
            pending_delete: None,
            live: Arc::new(Mutex::new(LiveCapture::default())),
            task: Task::Idle,
            error: None,
            saved: None,
            confirm_quit: false,
            allow_close: false,
            saved_prefs: None,
            window_title: crate::APP_NAME.to_string(),
            logo_texture,
            preview_tex: None,
            preview_rx: None,
            preview_due: Instant::now(),
            preview_key: String::new(),
            titlebar_themed: false,
            hotkeys: None,
            hotkey_error: None,
            recorder_preview_h: 280.0,
            portal_screen: None,
            portal_scale: 1.0,
            caps,
        };

        app.refresh_sources();
        app.refresh_webcams();
        app.sync_hotkeys(&cc.egui_ctx);
        app.saved_prefs = Some(app.prefs());
        app
    }

    // -----------------------------------------------------------------
    // State helpers
    // -----------------------------------------------------------------

    fn is_busy(&self) -> bool {
        self.live.lock().is_busy()
    }

    fn setup_needed(&self) -> bool {
        !self.caps.missing.is_empty()
    }

    fn hotkeys_active(&self) -> bool {
        self.hotkeys.is_some()
    }

    fn recheck_setup(&mut self, ctx: &egui::Context) {
        self.caps = backend::capabilities();
        if !self.caps.hevc {
            self.codec = Codec::H264;
        }
        if !self.caps.region_capture {
            self.region_enabled = false;
        }
        self.refresh_sources();
        self.refresh_webcams();
        self.sync_hotkeys(ctx);
    }

    fn sync_hotkeys(&mut self, ctx: &egui::Context) {
        let wanted = self.hotkeys_enabled && self.caps.global_hotkeys;
        if wanted && self.hotkeys.is_none() && self.hotkey_error.is_none() {
            match HotkeyListener::new(ctx.clone()) {
                Ok(listener) => self.hotkeys = Some(listener),
                Err(err) => self.hotkey_error = Some(err),
            }
        } else if !wanted {
            self.hotkeys = None;
            self.hotkey_error = None;
        }
    }

    fn refresh_sources(&mut self) {
        self.monitors = backend::list_displays();
        self.refresh_windows();
        if self.selected_monitor >= self.monitors.len() {
            self.selected_monitor = self.monitors.iter().position(|m| m.primary).unwrap_or(0);
        }
    }

    fn refresh_windows(&mut self) {
        let previous = self.windows.get(self.selected_window).map(|w| w.id);
        self.windows = backend::list_windows();
        self.selected_window = previous
            .and_then(|id| self.windows.iter().position(|w| w.id == id))
            .unwrap_or(0);
    }

    fn refresh_webcams(&mut self) {
        self.webcam_devices = backend::list_cameras();
        if self.webcam_device >= self.webcam_devices.len() {
            self.webcam_device = 0;
        }
    }

    fn current_target(&self) -> Option<CaptureTarget> {
        if self.caps.portal_source {
            return Some(CaptureTarget::Portal {
                window: self.mode == TargetMode::Window,
            });
        }
        match self.mode {
            TargetMode::Monitor => self
                .monitors
                .get(self.selected_monitor)
                .cloned()
                .map(CaptureTarget::Display),
            TargetMode::Window => self
                .windows
                .get(self.selected_window)
                .cloned()
                .map(CaptureTarget::Window),
        }
    }

    fn region_active(&self) -> bool {
        self.caps.region_capture && self.mode == TargetMode::Monitor && self.region_enabled
    }

    fn current_region(&self) -> Region {
        Region {
            x: self.region_x,
            y: self.region_y,
            width: self.region_width,
            height: self.region_height,
        }
    }

    fn target_bounds(&self, target: &CaptureTarget) -> Option<(u32, u32)> {
        let (w, h) = (target.width(), target.height());
        if w > 0 && h > 0 {
            Some((w, h))
        } else {
            self.portal_screen
        }
    }

    fn output_dimensions(&self) -> Option<(u32, u32)> {
        let target = self.current_target()?;
        let (w, h) = self.target_bounds(&target)?;
        if self.region_active() {
            if let Some(region) = self.current_region().normalized(w, h) {
                return Some((region.width, region.height));
            }
        }
        if let Some((rw, rh)) = self.aspect_ratio.ratio() {
            if self.aspect_crop {
                if let Some(r) = Region::centered_aspect(w, h, rw, rh) {
                    return Some((r.width, r.height));
                }
            } else if w > 0 && h > 0 {
                let (w_f, h_f, r_f) = (w as f64, h as f64, rw as f64 / rh as f64);
                let (ow, oh) = if w_f / h_f >= r_f {
                    (w & !1, ((w_f / r_f).round() as u32).max(2) & !1)
                } else {
                    (((h_f * r_f).round() as u32).max(2) & !1, h & !1)
                };
                return Some((ow, oh));
            }
        }
        if self.caps.portal_source {
            return None;
        }
        (w > 0 && h > 0).then_some((w & !1, h & !1))
    }

    fn estimated_bitrate(&self) -> u32 {
        let (w, h) = self.output_dimensions().unwrap_or((1920, 1080));
        let raw = w.max(2) as f32 * h.max(2) as f32 * self.fps as f32 * self.quality.bpp();
        (raw as u64).clamp(4_000_000, 250_000_000) as u32
    }

    fn apply_ratio_to_region(&mut self) {
        let Some((rw, rh)) = self.aspect_ratio.ratio() else {
            return;
        };
        let (bw, bh) = if self.caps.portal_source {
            self.portal_screen.unwrap_or((1920, 1080))
        } else {
            self.monitors
                .get(self.selected_monitor)
                .map(|m| (m.width, m.height))
                .unwrap_or((1920, 1080))
        };
        if let Some(reg) = Region::centered_aspect(bw, bh, rw, rh) {
            self.region_x = reg.x;
            self.region_y = reg.y;
            self.region_width = reg.width;
            self.region_height = reg.height;
        }
    }

    fn build_options(&self) -> Result<RecordingOptions, String> {
        let target = self
            .current_target()
            .ok_or_else(|| "Select a display or window to record.".to_string())?;

        let region = if self.region_active() {
            let (bw, bh) = self.target_bounds(&target).unwrap_or((1920, 1080));
            Some(
                self.current_region()
                    .normalized(bw, bh)
                    .ok_or_else(|| {
                        "The selected region is invalid. Select a region on screen or turn off \
                         \"Region\"."
                            .to_string()
                    })?,
            )
        } else {
            None
        };

        let webcam = if self.webcam_enabled && !self.webcam_devices.is_empty() {
            Some(WebcamOptions {
                device_index: self.webcam_device.min(self.webcam_devices.len() - 1),
                size_pct: self.webcam_size,
                corner: self.webcam_corner,
                mirror: self.webcam_mirror,
            })
        } else {
            None
        };

        let dir = folder_or(&self.output_dir, util::recordings_dir);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Cannot create the recordings folder {}: {e}", dir.display()))?;

        Ok(RecordingOptions {
            target,
            output: util::timestamped_path(&dir, "mp4"),
            fps: self.fps,
            bitrate: self.estimated_bitrate(),
            crf: self.quality.crf(),
            audio_bitrate: self.quality.audio_bitrate(),
            codec: self.codec,
            system_audio: self.system_audio && self.caps.system_audio,
            microphone: self.microphone,
            capture_cursor: self.capture_cursor,
            region,
            aspect_ratio: self.aspect_ratio,
            aspect_crop: self.aspect_crop,
            webcam,
        })
    }

    // -----------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------

    fn prepare_live_card(&mut self, options: RecordingOptions) {
        self.error = None;
        self.saved = None;
        self.sync_shot_spec();
        let mut l = self.live.lock();
        l.max_duration_secs = self.max_duration_secs;
        l.audio_sys = self.system_audio && self.caps.system_audio;
        l.audio_mic = self.microphone;
        l.portal_mode = self.caps.portal_source;
        l.minimize_on_record = self.minimize_on_record;
        l.bar_saved = None;
        l.root_minimized = false;
        l.quit_after_stop = false;
        let ready = ReadyCard {
            source: self.source_summary(),
            fps: self.fps,
            countdown_secs: self.countdown_secs,
            output_dir: folder_or(&self.output_dir, util::recordings_dir),
            options,
        };
        l.active_ready = Some(ready.clone());
        l.ready = Some(ready);
    }

    fn open_recorder_card(&mut self, ctx: &egui::Context) {
        if self.page == Page::Edit {
            self.editor.stop();
            self.page = Page::Record;
        }
        if self.setup_needed() {
            self.error = Some("Resolve the missing dependency before recording.".into());
            return;
        }
        let options = match self.build_options() {
            Ok(options) => options,
            Err(err) => {
                self.error = Some(err);
                return;
            }
        };
        self.prepare_live_card(options);
        ctx.send_viewport_cmd_to(
            egui::ViewportId::from_hash_of("scroder-recording-bar"),
            egui::ViewportCommand::Minimized(false),
        );
        ctx.send_viewport_cmd_to(
            egui::ViewportId::from_hash_of("scroder-recording-bar"),
            egui::ViewportCommand::Focus,
        );
    }

    fn request_start(&mut self) {
        if self.page == Page::Edit {
            self.editor.stop();
            self.page = Page::Record;
        }
        if self.setup_needed() {
            self.error = Some("Resolve the missing dependency before recording.".into());
            return;
        }
        let options = match self.build_options() {
            Ok(options) => options,
            Err(err) => {
                self.error = Some(err);
                return;
            }
        };
        self.prepare_live_card(options);
        live_begin_from_ready(&self.live);
    }

    fn sync_shot_spec(&self) {
        if let Some(target) = self.current_target() {
            let region = if self.region_active() {
                let (bw, bh) = self.target_bounds(&target).unwrap_or((1920, 1080));
                self.current_region().normalized(bw, bh)
            } else {
                None
            };
            let dir = folder_or(&self.screenshot_dir, util::screenshots_dir);
            self.live.lock().shot_spec = Some(ShotSpec { target, region, dir });
        }
    }

    fn begin_stop(&mut self) {
        live_stop(&self.live);
    }

    fn toggle_pause(&mut self) {
        live_toggle_pause(&self.live);
    }

    fn take_screenshot(&mut self) {
        if self.live.lock().is_busy() && self.live.lock().recording.is_none() {
            return;
        }
        if !matches!(self.task, Task::Idle) {
            return;
        }
        if self.setup_needed() {
            self.error = Some("Resolve the missing dependency before taking screenshots.".into());
            return;
        }
        if self.current_target().is_none() {
            self.error = Some("Select a display or window first.".to_string());
            return;
        }
        self.sync_shot_spec();
        self.error = None;
        live_screenshot(&self.live, Some(&self.screenshot_dir));
    }

    fn browse_folder(&mut self, kind: FolderKind) {
        let current = PathBuf::from(match kind {
            FolderKind::Recordings => self.output_dir.trim().to_string(),
            FolderKind::Screenshots => self.screenshot_dir.trim().to_string(),
        });
        let title = match kind {
            FolderKind::Recordings => "Choose recordings folder",
            FolderKind::Screenshots => "Choose screenshots folder",
        };

        if shell::PICKER_ON_MAIN_THREAD {
            if let Some(path) = shell::pick_folder(&current, title) {
                self.set_folder(kind, path);
            }
            return;
        }

        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("scroder-browse".to_string())
            .spawn(move || {
                let _ = tx.send(shell::pick_folder(&current, title));
            })
            .ok();
        self.task = Task::PickingFolder(rx, kind);
    }

    fn set_folder(&mut self, kind: FolderKind, path: PathBuf) {
        let text = path.to_string_lossy().to_string();
        match kind {
            FolderKind::Recordings => self.output_dir = text,
            FolderKind::Screenshots => self.screenshot_dir = text,
        }
    }

    fn open_folder(&mut self, folder: &str, fallback: fn() -> PathBuf) {
        let dir = folder_or(folder, fallback);
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.error = Some(format!("Cannot create {}: {err}", dir.display()));
            return;
        }
        if let Err(err) = shell::open_path(&dir) {
            self.error = Some(format!("{err:#}"));
        }
    }

    fn open_capture(&mut self, path: &Path, reveal: bool) {
        if !path.exists() {
            let key = path.to_string_lossy().to_string();
            self.history.retain(|entry| entry.path != key);
            history::save(&self.history);
            if self.saved.as_deref() == Some(path) {
                self.saved = None;
            }
            self.error = Some(format!(
                "{} was moved or deleted and removed from Recordings.",
                file_name(path)
            ));
            return;
        }
        let result = if reveal {
            shell::reveal_path(path)
        } else {
            shell::open_path(path)
        };
        if let Err(err) = result {
            self.error = Some(format!("{err:#}"));
        }
    }

    fn edit_capture(&mut self, path: &Path, ctx: &egui::Context) {
        if !path.exists() {
            self.open_capture(path, false);
            return;
        }
        self.editor.open(path.to_path_buf(), true, ctx);
        self.page = Page::Edit;
    }

    fn start_pick_portal_source(&mut self, window: bool, ctx: &egui::Context) {
        if !matches!(self.task, Task::Idle) || self.is_busy() {
            return;
        }
        self.error = None;
        let cursor = self.capture_cursor;
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::Builder::new()
            .name("scroder-pick-portal".to_string())
            .spawn(move || {
                let res = backend::pick_portal_source(window, cursor).map_err(|e| format!("{e:#}"));
                let _ = tx.send(res);
                wake.request_repaint();
            })
            .ok();
        self.task = Task::PickingPortalSource { window, rx };
    }

    fn start_region_picker(&mut self, ctx: &egui::Context) {
        if matches!(self.task, Task::GrabbingRegion { .. }) || self.region_picker.lock().is_some() {
            return;
        }
        let (monitor, target, fullscreen) = if self.caps.portal_source {
            let (pw, ph) = self.portal_screen.unwrap_or((1920, 1080));
            let scale = self.portal_scale.max(0.1);
            let synth = DisplaySource {
                id: 0,
                index: 0,
                name: "Wayland Display".into(),
                x: 0,
                y: 0,
                width: pw,
                height: ph,
                scale,
                refresh_hz: 0,
                primary: true,
            };
            (synth, CaptureTarget::Portal { window: false }, true)
        } else {
            let Some(monitor) = self.monitors.get(self.selected_monitor).cloned() else {
                self.error = Some("Select a display first.".to_string());
                return;
            };
            (monitor.clone(), CaptureTarget::Display(monitor), false)
        };
        self.error = None;

        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let result = backend::grab(&target).map_err(|err| err.to_string());
            let _ = tx.send(result);
            wake.request_repaint();
        });

        self.task = Task::GrabbingRegion {
            monitor,
            fullscreen,
            rx,
        };
    }

    fn drive_region_picker(&mut self, ctx: &egui::Context) {
        let (viewport_id, monitor, fullscreen, has_preview) = {
            let mut guard = self.region_picker.lock();
            let Some(picker) = guard.as_mut() else {
                return;
            };
            if picker.done {
                if let Some(region) = picker.result.take() {
                    self.region_enabled = true;
                    self.region_x = region.x;
                    self.region_y = region.y;
                    self.region_width = region.width;
                    self.region_height = region.height;
                }
                *guard = None;
                return;
            }
            (
                picker.viewport_id,
                picker.monitor.clone(),
                picker.fullscreen,
                picker.preview_frame.is_some(),
            )
        };

        let (px, py) = monitor.logical_position();
        let (sw, sh) = monitor.logical_size();
        let mut builder = egui::ViewportBuilder::default()
            .with_title("Select recording region")
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top()
            .with_transparent(!has_preview)
            .with_icon(window_icon());
        builder = if fullscreen {
            builder.with_fullscreen(true)
        } else {
            builder
                .with_position(egui::pos2(px, py))
                .with_inner_size([sw, sh])
        };

        let shared = Arc::clone(&self.region_picker);
        ctx.show_viewport_deferred(viewport_id, builder, move |rctx, _class| {
            let close_now = {
                let mut guard = shared.lock();
                match guard.as_mut() {
                    Some(picker) if !picker.done => {
                        if !picker.focused_once {
                            picker.focused_once = true;
                            rctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        }
                        false
                    }
                    _ => true,
                }
            };
            if close_now {
                rctx.send_viewport_cmd(egui::ViewportCommand::Close);
                rctx.request_repaint_of(egui::ViewportId::ROOT);
                return;
            }

            if rctx.input(|i| i.viewport().close_requested())
                || rctx.input(|i| i.key_pressed(egui::Key::Escape))
                || rctx.input(|i| i.pointer.secondary_clicked())
            {
                if let Some(picker) = shared.lock().as_mut() {
                    picker.result = None;
                    picker.done = true;
                }
                rctx.send_viewport_cmd(egui::ViewportCommand::Close);
                rctx.request_repaint_of(egui::ViewportId::ROOT);
                return;
            }

            let mut finish_with = None;
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(rctx, |ui| {
                    let screen = ui.ctx().content_rect();
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair);

                    let pointer = ui.input(|i| i.pointer.interact_pos());
                    let primary_down = ui.input(|i| i.pointer.primary_down());
                    let primary_released = ui.input(|i| i.pointer.primary_released());

                    let mut guard = shared.lock();
                    let Some(picker) = guard.as_mut() else {
                        return;
                    };

                    if picker.preview_texture.is_none() {
                        if let Some(frame) = picker.preview_frame.take() {
                            let image = egui::ColorImage::from_rgba_unmultiplied(
                                [frame.width as usize, frame.height as usize],
                                &frame.rgba,
                            );
                            picker.preview_texture = Some(ui.ctx().load_texture(
                                "region-picker-preview",
                                image,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                    }

                    if primary_down {
                        if picker.start.is_none() {
                            picker.start = pointer;
                        }
                        if let Some(pos) = pointer {
                            picker.current = Some(pos);
                        }
                    }

                    let to_pixels = |rect: Rect| -> Region {
                        let sx = picker.monitor.width as f32 / screen.width().max(1.0);
                        let sy = picker.monitor.height as f32 / screen.height().max(1.0);
                        Region {
                            x: ((rect.min.x - screen.min.x) * sx).round().max(0.0) as u32,
                            y: ((rect.min.y - screen.min.y) * sy).round().max(0.0) as u32,
                            width: (rect.width() * sx).round().max(2.0) as u32,
                            height: (rect.height() * sy).round().max(2.0) as u32,
                        }
                    };

                    let selection = match (picker.start, picker.current) {
                        (Some(a), Some(b)) => Some(constrain_region_rect(a, b, screen, picker.aspect_ratio)),
                        _ => None,
                    };

                    if primary_released && picker.start.is_some() {
                        if let Some(rect) = selection.filter(|r| r.width() > 8.0 && r.height() > 8.0) {
                            let region = to_pixels(rect);
                            let norm = region
                                .normalized(picker.monitor.width, picker.monitor.height)
                                .unwrap_or(region);
                            finish_with = Some(Some(norm));
                        } else {
                            picker.start = None;
                            picker.current = None;
                        }
                    }

                    let painter = ui.painter();
                    if let Some(texture) = &picker.preview_texture {
                        painter.image(
                            texture.id(),
                            screen,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    let dim = Color32::from_black_alpha(135);
                    let accent = theme::DARK.accent_hi;

                    if let Some(sel) = selection.filter(|s| s.width() > 0.0 && s.height() > 0.0) {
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
                            CornerRadius::same(2),
                            Stroke::new(2.0, accent),
                            StrokeKind::Inside,
                        );
                        let pixels = to_pixels(sel);
                        let label = if picker.aspect_ratio != AspectRatio::Auto {
                            format!(
                                "{} × {} ({})",
                                pixels.width,
                                pixels.height,
                                picker.aspect_ratio.short()
                            )
                        } else {
                            format!("{} × {}", pixels.width, pixels.height)
                        };
                        let galley = painter.layout_no_wrap(label, FontId::monospace(13.0), Color32::WHITE);
                        let tag = Rect::from_min_size(
                            pos2(
                                sel.min.x,
                                (sel.min.y - galley.size().y - 10.0).max(screen.min.y),
                            ),
                            galley.size() + vec2(12.0, 6.0),
                        );
                        painter.rect_filled(tag, CornerRadius::same(2), accent);
                        painter.galley(tag.min + vec2(6.0, 3.0), galley, Color32::WHITE);
                    } else {
                        painter.rect_filled(screen, 0.0, dim);
                    }

                    let hint = "Drag to select recording region   ·   Esc or right-click to cancel";
                    let galley = painter.layout_no_wrap(
                        hint.to_string(),
                        FontId::proportional(14.5),
                        Color32::WHITE,
                    );
                    let pill_rect = Rect::from_center_size(
                        pos2(screen.center().x, screen.min.y + 40.0),
                        galley.size() + vec2(26.0, 14.0),
                    );
                    painter.rect_filled(
                        pill_rect,
                        CornerRadius::same(4),
                        Color32::from_black_alpha(195),
                    );
                    painter.galley(
                        pill_rect.center() - galley.size() / 2.0,
                        galley,
                        Color32::WHITE,
                    );
                });

            if let Some(outcome) = finish_with {
                if let Some(picker) = shared.lock().as_mut() {
                    picker.result = outcome;
                    picker.done = true;
                }
                rctx.send_viewport_cmd(egui::ViewportCommand::Close);
                rctx.request_repaint_of(egui::ViewportId::ROOT);
            } else {
                rctx.request_repaint_after(Duration::from_millis(16));
            }
        });
    }

    fn handle_hotkey(&mut self, action: HotkeyAction) {
        match action {
            HotkeyAction::ToggleRecord => {
                let (has_rec, has_cd, has_ready, busy) = {
                    let l = self.live.lock();
                    (
                        l.recording.is_some(),
                        l.countdown.is_some(),
                        l.ready.is_some(),
                        l.is_busy(),
                    )
                };
                if has_rec {
                    self.begin_stop();
                } else if has_cd {
                    self.live.lock().countdown = None;
                } else if has_ready {
                    live_begin_from_ready(&self.live);
                } else if !busy && matches!(self.task, Task::Idle) {
                    self.request_start();
                }
            }
            HotkeyAction::TogglePause => self.toggle_pause(),
            HotkeyAction::Screenshot => self.take_screenshot(),
        }
    }

    fn poll_tasks(&mut self, ctx: &egui::Context) {
        self.sync_hotkeys(ctx);

        let mut actions: Vec<HotkeyAction> = self
            .hotkeys
            .as_ref()
            .map(HotkeyListener::poll)
            .unwrap_or_default();

        if !self.hotkeys_active() && self.region_picker.lock().is_none() && !self.confirm_quit {
            ctx.input(|i| {
                for (key, action) in [
                    (egui::Key::F9, HotkeyAction::ToggleRecord),
                    (egui::Key::F10, HotkeyAction::TogglePause),
                    (egui::Key::F11, HotkeyAction::Screenshot),
                ] {
                    if i.key_pressed(key) {
                        actions.push(action);
                    }
                }
            });
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            let mut l = self.live.lock();
            if l.countdown.is_some() {
                l.countdown = None;
            }
        }

        for action in actions {
            self.handle_hotkey(action);
        }

        if self.live.lock().ready.is_some() && !self.setup_needed() {
            if let Ok(options) = self.build_options() {
                self.sync_shot_spec();
                let source = self.source_summary();
                let mut l = self.live.lock();
                l.max_duration_secs = self.max_duration_secs;
                l.audio_sys = self.system_audio && self.caps.system_audio;
                l.audio_mic = self.microphone;
                l.portal_mode = self.caps.portal_source;
                l.minimize_on_record = self.minimize_on_record;
                let ready = ReadyCard {
                    source,
                    fps: self.fps,
                    countdown_secs: self.countdown_secs,
                    output_dir: folder_or(&self.output_dir, util::recordings_dir),
                    options,
                };
                l.active_ready = Some(ready.clone());
                l.ready = Some(ready);
            }
        }

        live_tick(&self.live, ctx);

        let outcomes = std::mem::take(&mut self.live.lock().outcomes);
        for outcome in outcomes {
            match outcome {
                LiveOutcome::VideoSaved {
                    path,
                    duration,
                    quit,
                    restore_root,
                } => {
                    if !self.history.iter().any(|h| h.path == path.to_string_lossy()) {
                        self.history = history::add(
                            self.history.clone(),
                            HistoryEntry::new(&path, "video", duration),
                        );
                    }
                    self.saved = Some(path.clone());
                    {
                        let mut l = self.live.lock();
                        l.root_minimized = false;
                        l.bar_saved = None;
                    }
                    if quit {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        if restore_root {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        }
                        self.edit_capture(&path, ctx);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                            egui::UserAttentionType::Informational,
                        ));
                    }
                }
                LiveOutcome::VideoError {
                    err,
                    quit,
                    restore_root,
                } => {
                    self.error = Some(err);
                    self.live.lock().root_minimized = false;
                    if quit {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else if restore_root {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                }
                LiveOutcome::ScreenshotSaved(path) => {
                    if !self.history.iter().any(|h| h.path == path.to_string_lossy()) {
                        self.history = history::add(
                            self.history.clone(),
                            HistoryEntry::new(&path, "screenshot", 0.0),
                        );
                    }
                    self.saved = Some(path);
                }
                LiveOutcome::ScreenshotError(err) => {
                    self.error = Some(format!("Screenshot failed: {err}"));
                }
                LiveOutcome::Notice(msg) => {
                    self.error = Some(msg);
                }
                LiveOutcome::OpenEditor => {
                    self.page = Page::Edit;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
        }

        let current = std::mem::replace(&mut self.task, Task::Idle);
        match current {
            Task::PickingFolder(rx, kind) => match rx.try_recv() {
                Ok(Some(path)) => self.set_folder(kind, path),
                Ok(None) | Err(TryRecvError::Disconnected) => {}
                Err(TryRecvError::Empty) => self.task = Task::PickingFolder(rx, kind),
            },
            Task::PickingPortalSource { window, rx } => match rx.try_recv() {
                Ok(Ok((w, h))) => {
                    if !window {
                        self.portal_screen = Some((w, h));
                    }
                    self.error = None;
                }
                Ok(Err(err)) => {
                    if !err.contains("cancelled") {
                        self.error = Some(err);
                    }
                }
                Err(TryRecvError::Disconnected) => {}
                Err(TryRecvError::Empty) => {
                    self.task = Task::PickingPortalSource { window, rx };
                }
            },
            Task::GrabbingRegion {
                mut monitor,
                fullscreen,
                rx,
            } => match rx.try_recv() {
                Ok(Ok(frame)) => {
                    if self.caps.portal_source {
                        self.portal_screen = Some((frame.width, frame.height));
                        monitor.width = frame.width;
                        monitor.height = frame.height;
                    }
                    *self.region_picker.lock() = Some(RegionPicker {
                        viewport_id: egui::ViewportId::from_hash_of("scroder-region-picker"),
                        monitor,
                        fullscreen,
                        aspect_ratio: self.aspect_ratio,
                        start: None,
                        current: None,
                        result: None,
                        done: false,
                        focused_once: false,
                        preview_frame: Some(frame),
                        preview_texture: None,
                    });
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                    *self.region_picker.lock() = Some(RegionPicker {
                        viewport_id: egui::ViewportId::from_hash_of("scroder-region-picker"),
                        monitor,
                        fullscreen,
                        aspect_ratio: self.aspect_ratio,
                        start: None,
                        current: None,
                        result: None,
                        done: false,
                        focused_once: false,
                        preview_frame: None,
                        preview_texture: None,
                    });
                }
                Err(TryRecvError::Empty) => {
                    self.task = Task::GrabbingRegion {
                        monitor,
                        fullscreen,
                        rx,
                    };
                }
            },
            Task::Idle => {}
        }
    }

    fn prefs(&self) -> Prefs {
        Prefs {
            prefs_version: 2,
            fps: self.fps,
            quality: match self.quality {
                Quality::Low => 0,
                Quality::Balanced => 1,
                Quality::High => 2,
                Quality::Ultra => 3,
                Quality::Maximum => 4,
            },
            codec: if self.codec == Codec::Hevc { 1 } else { 0 },
            aspect_ratio: self.aspect_ratio.index(),
            aspect_crop: self.aspect_crop,
            system_audio: self.system_audio,
            microphone: self.microphone,
            capture_cursor: self.capture_cursor,
            countdown_secs: self.countdown_secs,
            minimize_on_record: self.minimize_on_record,
            hotkeys_enabled: self.hotkeys_enabled,
            output_dir: self.output_dir.clone(),
            screenshot_dir: self.screenshot_dir.clone(),
            target_mode: if self.mode == TargetMode::Window {
                1
            } else {
                0
            },
            monitor_index: self.selected_monitor,
            region_enabled: self.region_enabled,
            region_x: self.region_x,
            region_y: self.region_y,
            region_width: self.region_width,
            region_height: self.region_height,
            max_duration_secs: self.max_duration_secs,
            webcam_enabled: self.webcam_enabled,
            webcam_device: self.webcam_device,
            webcam_size: self.webcam_size,
            webcam_corner: self.webcam_corner.index(),
            webcam_mirror: self.webcam_mirror,
        }
    }

    fn autosave_prefs(&mut self) {
        let prefs = self.prefs();
        if self.saved_prefs.as_ref() == Some(&prefs) {
            return;
        }
        if let (Ok(text), Some(dir)) = (serde_json::to_string_pretty(&prefs), util::config_dir()) {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("config.json"), text);
        }
        self.saved_prefs = Some(prefs);
    }

    fn update_window_title(&mut self, ctx: &egui::Context) {
        let title = {
            let l = self.live.lock();
            match &l.recording {
                Some(recording) if recording.is_paused() => format!(
                    "Paused {} — {}",
                    fmt_duration(recording.elapsed()),
                    crate::APP_NAME
                ),
                Some(recording) => format!(
                    "● REC {} — {}",
                    fmt_duration(recording.elapsed()),
                    crate::APP_NAME
                ),
                None => crate::APP_NAME.to_string(),
            }
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.allow_close {
            return;
        }
        let active = self.live.lock().is_busy()
            || self.editor.has_unsaved_edits()
            || self.editor.is_exporting();
        if active {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_quit = true;
        }
    }

    fn source_summary(&self) -> String {
        match self.current_target() {
            Some(target) => target.label(),
            None => match self.mode {
                TargetMode::Monitor => "No display".into(),
                TargetMode::Window => "No window".into(),
            },
        }
    }

    // -----------------------------------------------------------------
    // Studio Top Bar & Footer
    // -----------------------------------------------------------------

    fn header(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let ctx = ui.ctx().clone();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let custom_chrome = cfg!(not(target_os = "macos"));

        if custom_chrome {
            let title_frame = egui::Frame::new()
                .fill(p.bg)
                .inner_margin(Margin::ZERO)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_height(30.0);
                    let bar_rect = ui.available_rect_before_wrap();
                    let ctrls_w = 3.0 * 38.0;
                    let drag_rect = Rect::from_min_max(
                        bar_rect.min,
                        pos2((bar_rect.max.x - ctrls_w).max(bar_rect.min.x + 80.0), bar_rect.max.y),
                    );
                    let drag_resp = ui.interact(
                        drag_rect,
                        ui.scope_id().with("window-title-drag"),
                        Sense::click_and_drag(),
                    );
                    if drag_resp.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if drag_resp.double_clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                    }

                    ui.horizontal_centered(|ui| {
                        ui.add_space(10.0);
                        ui.add(
                            egui::Image::new(&self.logo_texture)
                                .fit_to_exact_size(Vec2::splat(16.0))
                                .corner_radius(CornerRadius::same(2)),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(&self.window_title)
                                .size(12.0)
                                .family(theme::bold())
                                .color(p.text_soft),
                        );

                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            if window_ctrl_button(ui, Icon::Close, "Close", true).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if window_ctrl_button(
                                ui,
                                if maximized {
                                    Icon::WinRestore
                                } else {
                                    Icon::WinMaximize
                                },
                                if maximized { "Restore" } else { "Maximize" },
                                false,
                            )
                            .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                            }
                            if window_ctrl_button(ui, Icon::WinMinimize, "Minimize", false)
                                .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                            }
                        });
                    });
                });
            let r = title_frame.response.rect;
            ui.painter().line_segment(
                [r.left_bottom(), r.right_bottom()],
                Stroke::new(1.0, p.border_soft),
            );
        }

        let nav_frame = egui::Frame::new()
            .fill(p.panel_header)
            .inner_margin(Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_height(28.0);
                ui.horizontal_centered(|ui| {
                    if !custom_chrome {
                        ui.add(
                            egui::Image::new(&self.logo_texture)
                                .fit_to_exact_size(Vec2::splat(20.0))
                                .corner_radius(CornerRadius::same(3)),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(crate::APP_NAME)
                                .size(13.5)
                                .family(theme::bold())
                                .color(p.text),
                        );
                        ui.add_space(12.0);
                    }

                    let before = self.page;
                    segmented_sized(
                        ui,
                        "page",
                        &mut self.page,
                        &[
                            (Page::Record, Some(Icon::Record), "Recorder"),
                            (Page::Edit, Some(Icon::Edit), "Editor"),
                        ],
                        vec2(196.0, 26.0),
                    );
                    if before == Page::Edit && self.page != Page::Edit {
                        self.editor.stop();
                    }

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", crate::VERSION))
                                .font(FontId::monospace(11.0))
                                .color(p.muted_dim),
                        );
                        ui.label(RichText::new("·").size(11.0).color(p.border_hi));
                        ui.label(
                            RichText::new(&self.caps.encoder_label)
                                .size(11.5)
                                .color(p.muted),
                        );
                        ui.label(RichText::new("·").size(11.0).color(p.border_hi));
                        ui.label(
                            RichText::new(self.caps.platform)
                                .size(11.5)
                                .color(p.text_soft),
                        );
                    });
                });
            });

        let rect = nav_frame.response.rect;
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1.0, p.border_soft),
        );
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        let p = pal();
        let frame = egui::Frame::new()
            .fill(p.panel_header)
            .inner_margin(Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (has_rec, paused, working) = {
                        let l = self.live.lock();
                        (
                            l.recording.is_some(),
                            l.recording.as_ref().is_some_and(|r| r.is_paused()),
                            l.is_busy() || l.countdown.is_some(),
                        )
                    };
                    let (label, color) = if self.setup_needed() {
                        ("Setup required", p.caution)
                    } else if has_rec && paused {
                        ("Paused", p.caution)
                    } else if has_rec {
                        ("Recording", p.danger)
                    } else if self.error.is_some() {
                        ("Attention", p.danger)
                    } else if working || !matches!(self.task, Task::Idle) {
                        ("Working", p.accent_hi)
                    } else {
                        ("Standby", p.success)
                    };

                    status_dot(ui, color);
                    ui.label(RichText::new(label).size(11.5).color(p.text_soft));

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let hint = if self.page == Page::Edit {
                            "Space Play/Pause  ·  V Select  ·  C Razor  ·  S Split  ·  J/K/L Shuttle"
                        } else if self.hotkeys_active() {
                            "F9 Record/Stop  ·  F10 Pause  ·  F11 Screenshot"
                        } else {
                            "F9 Record/Stop  ·  F10 Pause  ·  F11 Screenshot  (window focused)"
                        };
                        ui.label(RichText::new(hint).size(11.0).color(p.muted_dim));
                    });
                });
            });

        let rect = frame.response.rect;
        ui.painter().line_segment(
            [rect.left_top(), rect.right_top()],
            Stroke::new(1.0, p.border_soft),
        );
    }

    // -----------------------------------------------------------------
    // Preview & Studio Stage (Left Column)
    // -----------------------------------------------------------------

    fn drive_preview(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.preview_rx {
            match rx.try_recv() {
                Ok(Ok(frame)) => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [frame.width as usize, frame.height as usize],
                        &frame.rgba,
                    );
                    match &mut self.preview_tex {
                        Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                        None => {
                            self.preview_tex = Some(ctx.load_texture(
                                "source-preview",
                                image,
                                egui::TextureOptions::LINEAR,
                            ))
                        }
                    }
                    self.preview_rx = None;
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => self.preview_rx = None,
                Err(TryRecvError::Empty) => {}
            }
            return;
        }
        if self.live.lock().is_busy()
            || !matches!(self.task, Task::Idle)
            || self.caps.portal_source
            || self.setup_needed()
            || self.region_picker.lock().is_some()
            || !ctx.input(|i| i.focused)
        {
            return;
        }
        let Some(target) = self.current_target() else {
            self.preview_tex = None;
            return;
        };
        let key = target.label();
        let now = Instant::now();
        if key == self.preview_key && now < self.preview_due {
            ctx.request_repaint_after(self.preview_due - now);
            return;
        }
        if key != self.preview_key {
            self.preview_tex = None;
        }
        self.preview_key = key;
        self.preview_due = now + Duration::from_secs(3);
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::Builder::new()
            .name("scroder-thumbnail".into())
            .spawn(move || {
                let result = backend::grab(&target)
                    .map(|frame| downscale(&frame, 640))
                    .map_err(|err| format!("{err:#}"));
                let _ = tx.send(result);
                wake.request_repaint();
            })
            .ok();
        self.preview_rx = Some(rx);
    }

    fn studio_stage_panel(&mut self, ui: &mut egui::Ui, monitor_h: f32) {
        let p = pal();
        let dims = self.output_dimensions();
        let quality_tag = match self.quality.crf() {
            Some(crf) => format!("{} (CRF {crf})", self.quality.short()),
            None => format!("~{}", util::human_bitrate(self.estimated_bitrate() as u64)),
        };
        let ratio_tag = if self.aspect_ratio == AspectRatio::Auto {
            String::new()
        } else {
            format!(" · {}", self.aspect_ratio.short())
        };
        let meta = match dims {
            Some((w, h)) => format!(
                "{w}×{h}{ratio_tag} · {} fps · {} · {quality_tag}",
                self.fps,
                self.codec.label()
            ),
            None => format!(
                "{} fps{} · {} · {quality_tag}",
                self.fps,
                ratio_tag,
                self.codec.label()
            ),
        };

        studio_panel(ui, |ui| {
            studio_tab_bar(ui, "Preview", Some(&meta));
            egui::Frame::new()
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    // Monitor canvas
                    let (stage, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), monitor_h),
                        Sense::hover(),
                    );
                    let painter = ui.painter_at(stage);
                    painter.rect(
                        stage,
                        CornerRadius::same(2),
                        p.stage_bg,
                        Stroke::new(1.0, p.border_soft),
                        StrokeKind::Inside,
                    );

                    let area = stage.shrink(6.0);
                    match (&self.preview_tex, self.caps.portal_source) {
                        (Some(texture), false) => {
                            let image = texture.size_vec2();
                            let scale = (area.width() / image.x).min(area.height() / image.y);
                            let shown = Rect::from_center_size(area.center(), image * scale);
                            painter.image(
                                texture.id(),
                                shown,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            if self.region_active() {
                                if let Some(target) = self.current_target() {
                                    if let Some(r) = self
                                        .current_region()
                                        .normalized(target.width(), target.height())
                                    {
                                        let sx = shown.width() / target.width().max(1) as f32;
                                        let sy = shown.height() / target.height().max(1) as f32;
                                        let region = Rect::from_min_size(
                                            shown.min + vec2(r.x as f32 * sx, r.y as f32 * sy),
                                            vec2(r.width as f32 * sx, r.height as f32 * sy),
                                        );
                                        painter.rect_filled(
                                            shown,
                                            0.0,
                                            Color32::from_black_alpha(110),
                                        );
                                        painter.image(
                                            texture.id(),
                                            region,
                                            Rect::from_min_max(
                                                pos2(
                                                    (region.min.x - shown.min.x) / shown.width(),
                                                    (region.min.y - shown.min.y) / shown.height(),
                                                ),
                                                pos2(
                                                    (region.max.x - shown.min.x) / shown.width(),
                                                    (region.max.y - shown.min.y) / shown.height(),
                                                ),
                                            ),
                                            Color32::WHITE,
                                        );
                                        painter.rect_stroke(
                                            region,
                                            CornerRadius::ZERO,
                                            Stroke::new(1.5, p.accent_hi),
                                            StrokeKind::Outside,
                                        );
                                    }
                                }
                            } else if let Some((rw, rh)) = self.aspect_ratio.ratio() {
                                if self.aspect_crop {
                                    if let Some(r) = Region::centered_aspect(
                                        image.x as u32,
                                        image.y as u32,
                                        rw,
                                        rh,
                                    ) {
                                        let sx = shown.width() / image.x.max(1.0);
                                        let sy = shown.height() / image.y.max(1.0);
                                        let frame = Rect::from_min_size(
                                            shown.min + vec2(r.x as f32 * sx, r.y as f32 * sy),
                                            vec2(r.width as f32 * sx, r.height as f32 * sy),
                                        );
                                        painter.rect_filled(
                                            shown,
                                            0.0,
                                            Color32::from_black_alpha(125),
                                        );
                                        painter.image(
                                            texture.id(),
                                            frame,
                                            Rect::from_min_max(
                                                pos2(
                                                    (frame.min.x - shown.min.x) / shown.width(),
                                                    (frame.min.y - shown.min.y) / shown.height(),
                                                ),
                                                pos2(
                                                    (frame.max.x - shown.min.x) / shown.width(),
                                                    (frame.max.y - shown.min.y) / shown.height(),
                                                ),
                                            ),
                                            Color32::WHITE,
                                        );
                                        painter.rect_stroke(
                                            frame,
                                            CornerRadius::ZERO,
                                            Stroke::new(1.5, p.accent_hi),
                                            StrokeKind::Outside,
                                        );
                                    }
                                } else {
                                    let target_ar = rw as f32 / rh as f32;
                                    let frame_size = if area.width() / area.height().max(1.0) >= target_ar {
                                        vec2(area.height() * target_ar, area.height())
                                    } else {
                                        vec2(area.width(), area.width() / target_ar)
                                    };
                                    let frame = Rect::from_center_size(area.center(), frame_size);
                                    painter.rect_stroke(
                                        frame,
                                        CornerRadius::ZERO,
                                        Stroke::new(1.2, p.accent_hi),
                                        StrokeKind::Outside,
                                    );
                                }
                            }
                        }
                        (_, true) => {
                            let is_win = self.mode == TargetMode::Window;
                            let saved = backend::has_saved_portal_source(is_win);
                            let portal_dims = self.portal_screen;
                            let (rw, rh) = dims
                                .or(portal_dims)
                                .map(|(w, h)| (w.max(1) as f32, h.max(1) as f32))
                                .unwrap_or_else(|| {
                                    self.aspect_ratio
                                        .ratio()
                                        .map(|(rw, rh)| (rw as f32, rh as f32))
                                        .unwrap_or((16.0, 9.0))
                                });
                            let scale = (area.width() / rw).min(area.height() / rh);
                            let frame_rect =
                                Rect::from_center_size(area.center(), vec2(rw * scale, rh * scale));
                            painter.rect(
                                frame_rect,
                                CornerRadius::same(3),
                                p.panel_header,
                                Stroke::new(1.0, p.border),
                                StrokeKind::Inside,
                            );
                            if !is_win && self.region_active() {
                                if let Some((bw, bh)) = portal_dims {
                                    if let Some(r) = self.current_region().normalized(bw, bh) {
                                        let sx = frame_rect.width() / bw.max(1) as f32;
                                        let sy = frame_rect.height() / bh.max(1) as f32;
                                        let reg = Rect::from_min_size(
                                            frame_rect.min + vec2(r.x as f32 * sx, r.y as f32 * sy),
                                            vec2(r.width as f32 * sx, r.height as f32 * sy),
                                        );
                                        painter.rect_filled(
                                            reg,
                                            CornerRadius::ZERO,
                                            p.accent_soft.gamma_multiply(0.5),
                                        );
                                        painter.rect_stroke(
                                            reg,
                                            CornerRadius::ZERO,
                                            Stroke::new(1.5, p.accent_hi),
                                            StrokeKind::Outside,
                                        );
                                    }
                                }
                            }
                            icons::paint(
                                &painter,
                                Rect::from_center_size(
                                    frame_rect.center() - vec2(0.0, 14.0),
                                    Vec2::splat(28.0),
                                ),
                                if is_win { Icon::Window } else { Icon::Monitor },
                                p.accent_hi,
                            );
                            painter.text(
                                frame_rect.center() + vec2(0.0, 14.0),
                                Align2::CENTER_CENTER,
                                if is_win {
                                    "Wayland Window Capture"
                                } else {
                                    "Wayland Display Capture"
                                },
                                FontId::new(12.5, theme::bold()),
                                p.text,
                            );
                            painter.text(
                                frame_rect.center() + vec2(0.0, 32.0),
                                Align2::CENTER_CENTER,
                                if saved {
                                    "Previous portal selection active"
                                } else {
                                    "System picker opens on start"
                                },
                                FontId::proportional(11.0),
                                if saved { p.timecode } else { p.muted },
                            );
                        }
                        _ => {
                            icons::paint(
                                &painter,
                                Rect::from_center_size(area.center(), Vec2::splat(36.0)),
                                if self.mode == TargetMode::Window {
                                    Icon::Window
                                } else {
                                    Icon::Monitor
                                },
                                p.muted_dim,
                            );
                        }
                    }

                    if let Some((w, h)) = dims {
                        let text = if self.aspect_ratio != AspectRatio::Auto {
                            format!("{w} × {h} · {}", self.aspect_ratio.short())
                        } else {
                            format!("{w} × {h}")
                        };
                        let galley = painter.layout_no_wrap(
                            text,
                            FontId::monospace(11.0),
                            p.text_soft,
                        );
                        let chip = Rect::from_min_size(
                            pos2(area.left() + 6.0, area.bottom() - galley.size().y - 10.0),
                            galley.size() + vec2(10.0, 4.0),
                        );
                        painter.rect_filled(
                            chip,
                            CornerRadius::same(2),
                            Color32::from_black_alpha(190),
                        );
                        painter.galley(chip.min + vec2(5.0, 2.0), galley, p.text_soft);
                    }

                    // Source toolbar directly below preview
                    ui.add_space(8.0);
                    self.source_toolbar(ui);
                });
        });
    }

    fn source_toolbar(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        ui.horizontal(|ui| {
            if self.caps.window_capture {
                let before = self.mode;
                segmented_sized(
                    ui,
                    "target_mode",
                    &mut self.mode,
                    &[
                        (TargetMode::Monitor, Some(Icon::Monitor), "Display"),
                        (TargetMode::Window, Some(Icon::Window), "Window"),
                    ],
                    vec2(176.0, CONTROL_H),
                );
                if before != self.mode
                    && self.mode == TargetMode::Window
                    && !self.caps.portal_source
                {
                    self.refresh_windows();
                }
            }

            let mut open_picker = false;
            let mut pick_portal: Option<bool> = None;
            if self.caps.portal_source {
                let is_window = self.mode == TargetMode::Window;
                let has_saved = backend::has_saved_portal_source(is_window);
                let what = if is_window { "Window" } else { "Screen" };
                ui.add_space(4.0);
                ui.label(
                    RichText::new(if has_saved {
                        format!("Selected {what} ready")
                    } else {
                        format!("Choose {what} or pick on start")
                    })
                    .size(12.0)
                    .color(p.muted),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if !is_window && self.caps.region_capture {
                        let kind = if self.region_enabled {
                            ButtonKind::Primary
                        } else {
                            ButtonKind::Secondary
                        };
                        if button_sized(ui, Some(Icon::Crop), "Region", kind, 86.0, CONTROL_H)
                            .on_hover_text(if self.region_enabled {
                                "Turn off Region and use full screen"
                            } else {
                                "Select a screen region to capture"
                            })
                            .clicked()
                        {
                            self.region_enabled = !self.region_enabled;
                            if self.region_enabled {
                                open_picker = true;
                            }
                        }
                    }
                    let btn_label = if has_saved {
                        format!("Change {what}…")
                    } else {
                        format!("Select {what}…")
                    };
                    if button_sized(
                        ui,
                        Some(if is_window { Icon::Window } else { Icon::Refresh }),
                        &btn_label,
                        if has_saved { ButtonKind::Secondary } else { ButtonKind::Primary },
                        136.0,
                        CONTROL_H,
                    )
                    .on_hover_text(format!("Open desktop {what} selector"))
                    .clicked()
                    {
                        pick_portal = Some(is_window);
                    }
                });
                if let Some(win) = pick_portal {
                    self.start_pick_portal_source(win, ui.ctx());
                }
                if open_picker {
                    self.start_region_picker(ui.ctx());
                }
            } else {
                match self.mode {
                    TargetMode::Monitor => {
                        let labels: Vec<String> = self.monitors.iter().map(|m| m.label()).collect();
                        let current = labels
                            .get(self.selected_monitor)
                            .cloned()
                            .unwrap_or_else(|| "No displays detected".to_string());
                        let region_reserved = if self.caps.region_capture { 96.0 } else { 0.0 };
                        let picker_w = (ui.available_width() - 34.0 - region_reserved).max(120.0);
                        ui.allocate_ui_with_layout(
                            vec2(picker_w, CONTROL_H),
                            egui::Layout::left_to_right(Align::Center),
                            |ui| {
                                select_index(ui, "monitor", &current, &labels, &mut self.selected_monitor);
                            },
                        );
                        if icon_button_sized(ui, Icon::Refresh, "Refresh displays", CONTROL_H)
                            .clicked()
                        {
                            self.refresh_sources();
                        }
                        if self.caps.region_capture {
                            let kind = if self.region_enabled {
                                ButtonKind::Primary
                            } else {
                                ButtonKind::Secondary
                            };
                            if button_sized(ui, Some(Icon::Crop), "Region", kind, 86.0, CONTROL_H)
                                .clicked()
                            {
                                self.region_enabled = !self.region_enabled;
                                if self.region_enabled {
                                    open_picker = true;
                                }
                            }
                        }
                    }
                    TargetMode::Window => {
                        let labels: Vec<String> = self.windows.iter().map(|w| w.label()).collect();
                        let current = labels
                            .get(self.selected_window)
                            .cloned()
                            .unwrap_or_else(|| "No windows detected".to_string());
                        let picker_w = (ui.available_width() - 34.0).max(120.0);
                        ui.allocate_ui_with_layout(
                            vec2(picker_w, CONTROL_H),
                            egui::Layout::left_to_right(Align::Center),
                            |ui| {
                                select_index(ui, "window", &current, &labels, &mut self.selected_window);
                            },
                        );
                        if icon_button_sized(ui, Icon::Refresh, "Refresh windows", CONTROL_H)
                            .clicked()
                        {
                            self.refresh_windows();
                        }
                    }
                }
                if open_picker {
                    self.start_region_picker(ui.ctx());
                }
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Aspect Ratio").size(11.5).color(p.muted));
            let before_ratio = self.aspect_ratio;
            let opts: Vec<(AspectRatio, &str)> =
                AspectRatio::ALL.iter().map(|r| (*r, r.label())).collect();
            select_enum(
                ui,
                "recorder_aspect_ratio",
                self.aspect_ratio.short(),
                &opts,
                &mut self.aspect_ratio,
            );
            if before_ratio != self.aspect_ratio && self.region_enabled {
                self.apply_ratio_to_region();
            }
            if self.aspect_ratio != AspectRatio::Auto && !self.region_active() {
                segmented_sized(
                    ui,
                    "recorder_aspect_crop",
                    &mut self.aspect_crop,
                    &[(true, None, "Crop"), (false, None, "Fit")],
                    vec2(124.0, CONTROL_H),
                );
            }
        });

        if self.region_active() {
            ui.add_space(6.0);
            self.region_toolbar(ui);
        }
    }

    fn region_toolbar(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let (max_w, max_h) = if self.caps.portal_source {
            self.portal_screen.unwrap_or((3840, 2160))
        } else {
            self.monitors
                .get(self.selected_monitor)
                .map(|m| (m.width, m.height))
                .unwrap_or((0, 0))
        };

        egui::Frame::new()
            .fill(p.input_bg)
            .stroke(Stroke::new(1.0, p.border_soft))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    number_field(ui, "X", &mut self.region_x, 0..=max_w);
                    number_field(ui, "Y", &mut self.region_y, 0..=max_h);
                    number_field(ui, "W", &mut self.region_width, 2..=max_w.max(2));
                    number_field(ui, "H", &mut self.region_height, 2..=max_h.max(2));
                    ui.add_space(4.0);
                    if button_sized(
                        ui,
                        Some(Icon::Crop),
                        "Select on screen",
                        ButtonKind::Secondary,
                        138.0,
                        26.0,
                    )
                    .clicked()
                    {
                        self.start_region_picker(ui.ctx());
                    }
                    if button_sized(
                        ui,
                        Some(Icon::Monitor),
                        "Full Screen",
                        ButtonKind::Secondary,
                        108.0,
                        26.0,
                    )
                    .on_hover_text("Turn off region and capture the full screen")
                    .clicked()
                    {
                        self.region_enabled = false;
                    }
                });
                if self.current_region().normalized(max_w, max_h).is_none() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Select an area on screen or enter valid dimensions.")
                            .size(11.0)
                            .color(p.caution),
                    );
                }
            });
    }

    fn mixer_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        studio_panel(ui, |ui| {
            studio_tab_bar(ui, "Audio & Camera Mixer", None);
            egui::Frame::new()
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.columns(3, |cols| {
                        // Channel 1: System Audio
                        let sys_avail = self.caps.system_audio;
                        let mut sys_on = self.system_audio && sys_avail;
                        let sys_note = self
                            .caps
                            .system_audio_note
                            .as_deref()
                            .unwrap_or("Desktop output");
                        mixer_channel(
                            &mut cols[0],
                            "mixer_sys",
                            Icon::Speaker,
                            "System Audio",
                            if sys_avail { "Active desktop sink" } else { "Unavailable" },
                            &mut sys_on,
                            sys_avail,
                            sys_note,
                        );
                        if sys_avail {
                            self.system_audio = sys_on;
                        }

                        // Channel 2: Microphone
                        mixer_channel(
                            &mut cols[1],
                            "mixer_mic",
                            Icon::Microphone,
                            "Microphone",
                            "Default input",
                            &mut self.microphone,
                            true,
                            "Record microphone input",
                        );

                        // Channel 3: Webcam
                        let cam_avail = !self.webcam_devices.is_empty();
                        let cam_sub = if cam_avail {
                            self.webcam_devices
                                .get(self.webcam_device)
                                .map(|s| truncate(s, 22))
                                .unwrap_or_else(|| "Camera".into())
                        } else {
                            "No camera".into()
                        };
                        mixer_channel(
                            &mut cols[2],
                            "mixer_cam",
                            Icon::Camera,
                            "Webcam Overlay",
                            &cam_sub,
                            &mut self.webcam_enabled,
                            cam_avail,
                            "Composite webcam bubble into recording",
                        );
                    });

                    if self.webcam_enabled && !self.webcam_devices.is_empty() {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(p.input_bg)
                            .stroke(Stroke::new(1.0, p.border_soft))
                            .corner_radius(CornerRadius::same(theme::RADIUS))
                            .inner_margin(Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let labels: Vec<String> = self
                                        .webcam_devices
                                        .iter()
                                        .map(|n| truncate(n, 32))
                                        .collect();
                                    let current = labels
                                        .get(self.webcam_device)
                                        .cloned()
                                        .unwrap_or_else(|| "Camera".into());
                                    ui.allocate_ui_with_layout(
                                        vec2(170.0, 26.0),
                                        egui::Layout::left_to_right(Align::Center),
                                        |ui| {
                                            select_index(
                                                ui,
                                                "webcam_device",
                                                &current,
                                                &labels,
                                                &mut self.webcam_device,
                                            );
                                        },
                                    );
                                    if icon_button_sized(
                                        ui,
                                        Icon::Refresh,
                                        "Refresh cameras",
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        self.refresh_webcams();
                                    }
                                    ui.add_space(4.0);
                                    ui.spacing_mut().slider_width = 76.0;
                                    ui.add(
                                        egui::Slider::new(&mut self.webcam_size, 8..=60)
                                            .suffix("%")
                                            .show_value(true),
                                    )
                                    .on_hover_text("Overlay size (% of video height)");
                                    ui.allocate_ui_with_layout(
                                        vec2(110.0, 26.0),
                                        egui::Layout::left_to_right(Align::Center),
                                        |ui| {
                                            select_enum(
                                                ui,
                                                "webcam_corner",
                                                self.webcam_corner.label(),
                                                &Corner::ALL
                                                    .map(|c| (c, c.label())),
                                                &mut self.webcam_corner,
                                            );
                                        },
                                    );
                                    let mirror_kind = if self.webcam_mirror {
                                        ButtonKind::Primary
                                    } else {
                                        ButtonKind::Secondary
                                    };
                                    if button_sized(
                                        ui,
                                        Some(Icon::Mirror),
                                        "Mirror",
                                        mirror_kind,
                                        72.0,
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        self.webcam_mirror = !self.webcam_mirror;
                                    }
                                });
                            });
                    }
                });
        });
    }

    fn settings_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        studio_panel(ui, |ui| {
            studio_tab_bar(ui, "Capture Settings", None);
            egui::Frame::new()
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.columns(2, |cols| {
                        // Left column: Video Encoding
                        cols[0].vertical(|ui| {
                            ui.label(RichText::new("Frame Rate").size(11.5).color(p.muted));
                            segmented_sized(
                                ui,
                                "fps",
                                &mut self.fps,
                                &[
                                    (24u32, None, "24"),
                                    (30, None, "30"),
                                    (60, None, "60"),
                                    (120, None, "120"),
                                ],
                                vec2(ui.available_width(), 26.0),
                            );
                            ui.add_space(6.0);
                            ui.columns(2, |sub| {
                                sub[0].vertical(|ui| {
                                    ui.label(RichText::new("Quality").size(11.5).color(p.muted));
                                    select_enum(
                                        ui,
                                        "quality",
                                        self.quality.short(),
                                        &Quality::ALL.map(|q| (q, q.label())),
                                        &mut self.quality,
                                    );
                                });
                                sub[1].vertical(|ui| {
                                    ui.label(RichText::new("Codec").size(11.5).color(p.muted));
                                    if self.caps.hevc {
                                        select_enum(
                                            ui,
                                            "codec",
                                            self.codec.label(),
                                            &[
                                                (Codec::H264, "H.264"),
                                                (Codec::Hevc, "HEVC"),
                                            ],
                                            &mut self.codec,
                                        );
                                    } else {
                                        ui.add_enabled_ui(false, |ui| {
                                            select_enum(
                                                ui,
                                                "codec",
                                                "H.264",
                                                &[(Codec::H264, "H.264")],
                                                &mut self.codec,
                                            );
                                        })
                                        .response
                                        .on_disabled_hover_text(
                                            "HEVC is not available with this encoder",
                                        );
                                    }
                                });
                            });
                        });

                        // Right column: Timing & Behavior
                        cols[1].vertical(|ui| {
                            ui.label(RichText::new("Countdown").size(11.5).color(p.muted));
                            segmented_sized(
                                ui,
                                "countdown",
                                &mut self.countdown_secs,
                                &[
                                    (0u8, None, "Off"),
                                    (3, None, "3s"),
                                    (5, None, "5s"),
                                    (10, None, "10s"),
                                ],
                                vec2(ui.available_width(), 26.0),
                            );
                            ui.add_space(6.0);
                            ui.label(RichText::new("Auto-Stop").size(11.5).color(p.muted));
                            segmented_sized(
                                ui,
                                "max_duration",
                                &mut self.max_duration_secs,
                                &[
                                    (0u64, None, "Off"),
                                    (60, None, "1m"),
                                    (300, None, "5m"),
                                    (600, None, "10m"),
                                    (1800, None, "30m"),
                                    (3600, None, "1h"),
                                ],
                                vec2(ui.available_width(), 26.0),
                            );
                        });
                    });

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut self.capture_cursor, "Show cursor");
                        ui.add_space(8.0);
                        ui.checkbox(&mut self.minimize_on_record, "Minimize while recording");
                        if self.caps.global_hotkeys {
                            ui.add_space(8.0);
                            ui.checkbox(&mut self.hotkeys_enabled, "Global hotkeys (F9–F11)");
                        }
                    });
                    if let Some(err) = &self.hotkey_error {
                        ui.add_space(4.0);
                        info_note(
                            ui,
                            Icon::Alert,
                            &format!("Global hotkeys unavailable: {err}"),
                            p.caution,
                        );
                    } else if let Some(note) = &self.caps.hotkey_note {
                        ui.add_space(4.0);
                        info_note(ui, Icon::Keyboard, note, p.muted_dim);
                    }
                });
        });
    }

    // -----------------------------------------------------------------
    // Right Control & Library Dock
    // -----------------------------------------------------------------

    fn controls_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let shortcuts = self.hotkeys_active() || !self.caps.global_hotkeys;
        let (has_rec, countdown, starting, stopping, shooting) = {
            let l = self.live.lock();
            (
                l.recording.is_some(),
                l.countdown.as_ref().map(|(s, _, _)| *s),
                l.starting_rx.is_some(),
                l.stopping_rx.is_some(),
                l.screenshot_rx.is_some(),
            )
        };

        studio_panel(ui, |ui| {
            studio_tab_bar(ui, "Controls", None);
            egui::Frame::new()
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    if !self.caps.missing.is_empty() {
                        let mut recheck = false;
                        egui::Frame::new()
                            .fill(p.caution_soft)
                            .corner_radius(CornerRadius::same(theme::RADIUS))
                            .stroke(Stroke::new(1.0, p.caution.gamma_multiply(0.45)))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                for (i, missing) in self.caps.missing.iter().enumerate() {
                                    if i > 0 {
                                        ui.add_space(8.0);
                                    }
                                    ui.label(
                                        RichText::new(&missing.title)
                                            .size(12.5)
                                            .family(theme::bold())
                                            .color(p.caution),
                                    );
                                    ui.label(
                                        RichText::new(&missing.detail)
                                            .size(11.5)
                                            .color(p.text_soft),
                                    );
                                    if let Some(command) = &missing.install_command {
                                        ui.add_space(4.0);
                                        command_box(ui, command);
                                    }
                                }
                                ui.add_space(8.0);
                                if wide_button(
                                    ui,
                                    Some(Icon::Refresh),
                                    "Check dependencies",
                                    ButtonKind::Secondary,
                                    28.0,
                                )
                                .clicked()
                                {
                                    recheck = true;
                                }
                            });
                        if recheck {
                            self.recheck_setup(ui.ctx());
                        }
                        ui.add_space(8.0);
                    }

                    if has_rec {
                        self.recording_view(ui, shortcuts);
                    } else if let Some(secs_left) = countdown {
                        ui.vertical_centered(|ui| {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("STARTING IN")
                                    .size(10.5)
                                    .family(theme::bold())
                                    .color(p.caution),
                            );
                            ui.label(
                                RichText::new(secs_left.to_string())
                                    .font(FontId::monospace(42.0))
                                    .family(theme::bold())
                                    .color(p.text),
                            );
                            ui.add_space(6.0);
                        });
                        if wide_button(
                            ui,
                            Some(Icon::Close),
                            "Cancel (Esc)",
                            ButtonKind::Secondary,
                            32.0,
                        )
                        .clicked()
                        {
                            self.live.lock().countdown = None;
                        }
                    } else if starting || stopping || shooting || !matches!(self.task, Task::Idle) {
                        let (label, detail) = if starting && self.caps.portal_source {
                            (
                                "Waiting for Screen Share",
                                "Confirm target in the system portal dialog",
                            )
                        } else if starting {
                            ("Starting Capture", "Initializing encoder and audio")
                        } else if stopping {
                            ("Finalizing MP4", "Muxing streams to disk")
                        } else if shooting {
                            ("Capturing Frame", "Writing PNG screenshot")
                        } else if matches!(self.task, Task::PickingFolder(..)) {
                            ("Select Folder", "Waiting for folder dialog")
                        } else if matches!(self.task, Task::PickingPortalSource { window: true, .. }) {
                            ("Select Window", "Choose window in system dialog")
                        } else if matches!(self.task, Task::PickingPortalSource { window: false, .. }) {
                            ("Select Screen", "Choose screen in system dialog")
                        } else if matches!(self.task, Task::GrabbingRegion { .. }) {
                            ("Preparing Region", "Capturing screen preview for selection")
                        } else {
                            ("Working", "Please wait")
                        };
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(20.0).color(p.accent_hi));
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(label)
                                        .size(12.5)
                                        .family(theme::bold())
                                        .color(p.text),
                                );
                                ui.label(RichText::new(detail).size(11.5).color(p.muted));
                            });
                        });
                    } else {
                        self.idle_view(ui, shortcuts);
                    }

                    if self.saved.is_some() || self.error.is_some() {
                        ui.add_space(8.0);
                        self.notifications(ui);
                    }
                });
        });
    }

    fn idle_view(&mut self, ui: &mut egui::Ui, shortcuts: bool) {
        let p = pal();
        let blocked = self.setup_needed();

        let source = self.source_summary();
        let ratio_str = if self.aspect_ratio == AspectRatio::Auto {
            String::new()
        } else {
            format!(" ({})", self.aspect_ratio.short())
        };
        let output = match self.output_dimensions() {
            Some((w, h)) => format!("{w}×{h}{ratio_str} · {}fps · {}", self.fps, self.quality.short()),
            None => format!("{}fps{ratio_str} · {} · {}", self.fps, self.codec.label(), self.quality.short()),
        };
        let mut audio = Vec::new();
        if self.system_audio && self.caps.system_audio {
            audio.push("System");
        }
        if self.microphone {
            audio.push("Mic");
        }
        let audio_text = if audio.is_empty() {
            "Muted".to_string()
        } else {
            audio.join(" + ")
        };

        egui::Frame::new()
            .fill(p.input_bg)
            .stroke(Stroke::new(1.0, p.border_soft))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                detail_row(ui, "Source", &source);
                detail_row(ui, "Format", &output);
                detail_row(ui, "Audio", &audio_text);
                if self.webcam_enabled && !self.webcam_devices.is_empty() {
                    detail_row(
                        ui,
                        "Webcam",
                        &format!("{}% · {}", self.webcam_size, self.webcam_corner.label()),
                    );
                }
            });

        ui.add_space(10.0);
        let mut open_card = false;
        let mut shot = false;
        let card_ready = self.live.lock().ready.is_some();
        ui.add_enabled_ui(!blocked, |ui| {
            let rec_label = if card_ready {
                "Show Recorder Card"
            } else {
                "Recorder"
            };
            if studio_record_action(ui, rec_label, 36.0)
                .on_hover_text("Open the floating recorder card to start capture")
                .clicked()
            {
                open_card = true;
            }
            ui.add_space(6.0);
            let shot_label = if shortcuts {
                "Take Screenshot   [F11]"
            } else {
                "Take Screenshot"
            };
            if wide_button(
                ui,
                Some(Icon::Screenshot),
                shot_label,
                ButtonKind::Secondary,
                30.0,
            )
            .clicked()
            {
                shot = true;
            }
        });
        if open_card {
            self.open_recorder_card(ui.ctx());
        } else if shot {
            self.take_screenshot();
        }
    }

    fn recording_view(&mut self, ui: &mut egui::Ui, shortcuts: bool) {
        let p = pal();
        let (elapsed, size, paused, level, warning, display_fps) = {
            let l = self.live.lock();
            let Some(recording) = &l.recording else {
                return;
            };
            (
                recording.elapsed(),
                util::human_size(recording.file_size()),
                recording.is_paused(),
                recording.audio_level(),
                recording.error(),
                l.display_fps,
            )
        };
        let audio_on = (self.system_audio && self.caps.system_audio) || self.microphone;

        ui.horizontal(|ui| {
            status_dot(ui, if paused { p.caution } else { p.danger });
            ui.label(
                RichText::new(if paused { "PAUSED" } else { "RECORDING" })
                    .size(11.0)
                    .family(theme::bold())
                    .color(if paused { p.caution } else { p.danger }),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(fmt_duration(elapsed))
                        .font(FontId::monospace(20.0))
                        .family(theme::bold())
                        .color(if paused { p.muted } else { p.timecode }),
                );
            });
        });

        ui.add_space(6.0);
        egui::Frame::new()
            .fill(p.input_bg)
            .stroke(Stroke::new(1.0, p.border_soft))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.columns(if self.max_duration_secs > 0 { 3 } else { 2 }, |columns| {
                    stat(&mut columns[0], "FPS", &format!("{:.0}", display_fps));
                    stat(&mut columns[1], "SIZE", &size);
                    if self.max_duration_secs > 0 {
                        let left = self.max_duration_secs.saturating_sub(elapsed.as_secs());
                        stat(
                            &mut columns[2],
                            "LEFT",
                            &fmt_duration(Duration::from_secs(left)),
                        );
                    }
                });

                if let (Some(level), true) = (level, audio_on) {
                    ui.add_space(6.0);
                    let level = (level as f32 / 100.0).clamp(0.0, 1.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Audio").size(11.0).color(p.muted));
                        let meter_w = (ui.available_width() - 40.0).max(60.0);
                        level_meter(ui, level, meter_w);
                        ui.label(
                            RichText::new(format!("{:.0}%", level * 100.0))
                                .font(FontId::monospace(10.5))
                                .color(p.muted_dim),
                        );
                    });
                }
            });

        if let Some(message) = warning {
            ui.add_space(6.0);
            info_note(ui, Icon::Alert, &message, p.caution);
        }

        ui.add_space(8.0);
        let mut pause_clicked = false;
        let mut stop_clicked = false;
        let mut screenshot_clicked = false;

        ui.horizontal(|ui| {
            let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            let pause_kind = if paused {
                ButtonKind::Success
            } else {
                ButtonKind::Secondary
            };
            if button_sized(
                ui,
                Some(if paused { Icon::Play } else { Icon::Pause }),
                if paused { "Resume" } else { "Pause" },
                pause_kind,
                half,
                34.0,
            )
            .on_hover_text_if(shortcuts, "F10")
            .clicked()
            {
                pause_clicked = true;
            }
            if button_sized(
                ui,
                Some(Icon::Stop),
                "Stop & Save",
                ButtonKind::Danger,
                half,
                34.0,
            )
            .on_hover_text_if(shortcuts, "F9")
            .clicked()
            {
                stop_clicked = true;
            }
        });

        ui.add_space(6.0);
        if wide_button(
            ui,
            Some(Icon::Screenshot),
            "Take Screenshot",
            ButtonKind::Secondary,
            28.0,
        )
        .on_hover_text_if(shortcuts, "F11")
        .clicked()
        {
            screenshot_clicked = true;
        }

        if pause_clicked {
            self.toggle_pause();
        }
        if stop_clicked {
            self.begin_stop();
        } else if screenshot_clicked {
            self.take_screenshot();
        }
    }

    fn recent_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let mut open_recordings = false;
        studio_panel(ui, |ui| {
            panel_header_with_action(ui, "Recordings", |ui| {
                if icon_button_sized(ui, Icon::Open, "Open recordings folder", 22.0).clicked() {
                    open_recordings = true;
                }
            });
            if open_recordings {
                let dir = self.output_dir.clone();
                self.open_folder(&dir, util::recordings_dir);
            }

            egui::Frame::new()
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    if self.history.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new("No captures recorded yet")
                                    .size(12.0)
                                    .color(p.muted_dim),
                            );
                            ui.add_space(16.0);
                        });
                        return;
                    }

                    let limit = if self.show_all_history {
                        self.history.len()
                    } else {
                        HISTORY_PREVIEW
                    };
                    let entries: Vec<HistoryEntry> =
                        self.history.iter().take(limit).cloned().collect();

                    let mut request_delete: Option<String> = None;
                    let mut confirm_delete: Option<String> = None;
                    let mut cancel_delete = false;
                    let mut open: Option<(PathBuf, bool)> = None;
                    let mut edit: Option<PathBuf> = None;

                    egui::ScrollArea::vertical()
                        .id_salt("history_scroll")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            for entry in &entries {
                                let path = entry.path_buf();
                                let is_pending =
                                    self.pending_delete.as_deref() == Some(entry.path.as_str());
                                let screenshot = entry.kind == "screenshot";

                                let row = egui::Frame::new()
                                    .fill(if is_pending { p.danger_soft } else { p.input_bg })
                                    .corner_radius(CornerRadius::same(theme::RADIUS))
                                    .stroke(Stroke::new(
                                        1.0,
                                        if is_pending {
                                            p.danger_border
                                        } else {
                                            p.border_soft
                                        },
                                    ))
                                    .inner_margin(Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        if is_pending {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new("Delete from disk?")
                                                        .size(12.0)
                                                        .color(p.danger_text),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        if button_sized(
                                                            ui,
                                                            None,
                                                            "Delete",
                                                            ButtonKind::Danger,
                                                            64.0,
                                                            24.0,
                                                        )
                                                        .clicked()
                                                        {
                                                            confirm_delete =
                                                                Some(entry.path.clone());
                                                        }
                                                        if button_sized(
                                                            ui,
                                                            None,
                                                            "Cancel",
                                                            ButtonKind::Secondary,
                                                            60.0,
                                                            24.0,
                                                        )
                                                        .clicked()
                                                        {
                                                            cancel_delete = true;
                                                        }
                                                    },
                                                );
                                            });
                                            return;
                                        }

                                        ui.horizontal(|ui| {
                                            let (rect, _) = ui.allocate_exact_size(
                                                Vec2::splat(16.0),
                                                Sense::hover(),
                                            );
                                            icons::paint(
                                                ui.painter(),
                                                rect,
                                                if screenshot {
                                                    Icon::Image
                                                } else {
                                                    Icon::Film
                                                },
                                                if screenshot {
                                                    p.success_text
                                                } else {
                                                    p.accent_hi
                                                },
                                            );
                                            ui.add_space(4.0);

                                            let actions = if screenshot { 3.0 } else { 4.0 };
                                            let actions_w = actions * 24.0 + (actions - 1.0) * 2.0;
                                            let text_w =
                                                (ui.available_width() - actions_w - 6.0).max(50.0);
                                            ui.allocate_ui_with_layout(
                                                vec2(text_w, 28.0),
                                                egui::Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.y = 0.0;
                                                    let title = if screenshot {
                                                        "Screenshot".to_string()
                                                    } else {
                                                        format!(
                                                            "Recording · {}",
                                                            util::human_duration(
                                                                entry.duration_secs.round() as u64
                                                            )
                                                        )
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(title)
                                                                .size(12.0)
                                                                .color(p.text),
                                                        )
                                                        .truncate(),
                                                    );
                                                    let detail = format!(
                                                        "{} · {}",
                                                        util::time_ago(entry.created),
                                                        util::human_size(entry.size)
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(detail)
                                                                .size(11.0)
                                                                .color(p.muted_dim),
                                                        )
                                                        .truncate(),
                                                    );
                                                },
                                            );

                                            ui.with_layout(
                                                egui::Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 2.0;
                                                    if icon_button_sized(
                                                        ui,
                                                        Icon::Trash,
                                                        "Delete",
                                                        24.0,
                                                    )
                                                    .clicked()
                                                    {
                                                        request_delete = Some(entry.path.clone());
                                                    }
                                                    if icon_button_sized(
                                                        ui,
                                                        Icon::Folder,
                                                        "Show in folder",
                                                        24.0,
                                                    )
                                                    .clicked()
                                                    {
                                                        open = Some((path.clone(), true));
                                                    }
                                                    if !screenshot
                                                        && icon_button_sized(
                                                            ui,
                                                            Icon::Edit,
                                                            "Open in Editor",
                                                            24.0,
                                                        )
                                                        .clicked()
                                                    {
                                                        edit = Some(path.clone());
                                                    }
                                                    let (icon, tip) = if screenshot {
                                                        (Icon::Open, "Open")
                                                    } else {
                                                        (Icon::Play, "Play")
                                                    };
                                                    if icon_button_sized(ui, icon, tip, 24.0)
                                                        .clicked()
                                                    {
                                                        open = Some((path.clone(), false));
                                                    }
                                                },
                                            );
                                        });
                                    });
                                if !is_pending {
                                    row.response.on_hover_text(entry.file_name());
                                }
                            }
                        });

                    if self.history.len() > HISTORY_PREVIEW {
                        ui.add_space(4.0);
                        let text = if self.show_all_history {
                            "Show fewer".to_string()
                        } else {
                            format!("Show all ({})", self.history.len())
                        };
                        ui.vertical_centered(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(text).size(11.5).color(p.accent_hi),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.show_all_history = !self.show_all_history;
                            }
                        });
                    }

                    if let Some(path) = request_delete {
                        self.pending_delete = Some(path);
                    }
                    if cancel_delete {
                        self.pending_delete = None;
                    }
                    if let Some(path) = confirm_delete {
                        self.pending_delete = None;
                        match std::fs::remove_file(&path) {
                            Ok(()) => {}
                            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                            Err(err) => {
                                self.error = Some(format!(
                                    "Could not delete {}: {err}",
                                    file_name(Path::new(&path))
                                ));
                                return;
                            }
                        }
                        if self.saved.as_deref() == Some(Path::new(&path)) {
                            self.saved = None;
                        }
                        self.history.retain(|entry| entry.path != path);
                        history::save(&self.history);
                    }
                    if let Some((path, reveal)) = open {
                        self.open_capture(&path, reveal);
                    }
                    if let Some(path) = edit {
                        self.edit_capture(&path, ui.ctx());
                    }
                });
        });
    }

    fn destination_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        studio_panel(ui, |ui| {
            studio_tab_bar(ui, "Output Paths", None);
            egui::Frame::new()
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    let mut browse = None;
                    let mut open = None;
                    for (kind, label) in [
                        (FolderKind::Recordings, "Videos"),
                        (FolderKind::Screenshots, "Shots"),
                    ] {
                        let value = match kind {
                            FolderKind::Recordings => &mut self.output_dir,
                            FolderKind::Screenshots => &mut self.screenshot_dir,
                        };
                        ui.horizontal(|ui| {
                            ui.allocate_ui_with_layout(
                                vec2(44.0, 26.0),
                                egui::Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.label(RichText::new(label).size(11.5).color(p.muted));
                                },
                            );
                            let btn_space = 2.0 * 26.0 + 2.0 * ui.spacing().item_spacing.x + 2.0;
                            let input_w = (ui.available_width() - btn_space).max(60.0);
                            let input = egui::TextEdit::singleline(value)
                                .desired_width(input_w)
                                .font(FontId::monospace(11.0))
                                .text_color(p.text_soft)
                                .hint_text("Folder path")
                                .frame(
                                    egui::Frame::new()
                                        .fill(p.input_bg)
                                        .corner_radius(CornerRadius::same(theme::RADIUS))
                                        .stroke(Stroke::new(1.0, p.border))
                                        .inner_margin(Margin::symmetric(6, 5)),
                                );
                            ui.add_sized(vec2(input_w, 26.0), input)
                                .on_hover_text(value.as_str());
                            if icon_button_sized(ui, Icon::Folder, "Browse…", 26.0).clicked() {
                                browse = Some(kind);
                            }
                            if icon_button_sized(ui, Icon::Open, "Open folder", 26.0).clicked() {
                                open = Some(kind);
                            }
                        });
                    }

                    if let Some(kind) = browse {
                        self.browse_folder(kind);
                    }
                    match open {
                        Some(FolderKind::Recordings) => {
                            let dir = self.output_dir.clone();
                            self.open_folder(&dir, util::recordings_dir);
                        }
                        Some(FolderKind::Screenshots) => {
                            let dir = self.screenshot_dir.clone();
                            self.open_folder(&dir, util::screenshots_dir);
                        }
                        None => {}
                    }
                });
        });
    }

    fn notifications(&mut self, ui: &mut egui::Ui) {
        if self.saved.is_some() {
            self.saved_toast(ui);
        }
        if self.error.is_some() {
            if self.saved.is_some() {
                ui.add_space(6.0);
            }
            self.error_banner(ui);
        }
    }

    fn saved_toast(&mut self, ui: &mut egui::Ui) {
        let Some(path) = self.saved.clone() else {
            return;
        };
        let p = pal();
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let is_video = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"));

        let mut dismiss = false;
        let mut edit = false;
        let mut action: Option<bool> = None;
        egui::Frame::new()
            .fill(p.success_soft)
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .stroke(Stroke::new(1.0, p.success.gamma_multiply(0.45)))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 28.0).max(80.0);
                    ui.allocate_ui_with_layout(
                        vec2(text_w, 28.0),
                        egui::Layout::top_down(Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(
                                RichText::new(if is_video {
                                    "Recording saved"
                                } else {
                                    "Screenshot saved"
                                })
                                .size(12.0)
                                .family(theme::bold())
                                .color(p.success_text),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{} · {}",
                                        file_name(&path),
                                        util::human_size(size)
                                    ))
                                    .size(11.0)
                                    .color(p.text_soft),
                                )
                                .truncate(),
                            );
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if icon_button_sized(ui, Icon::Close, "Dismiss", 22.0).clicked() {
                            dismiss = true;
                        }
                    });
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let count = if is_video { 3.0 } else { 2.0 };
                    let w = (ui.available_width() - (count - 1.0) * ui.spacing().item_spacing.x)
                        / count;
                    if is_video
                        && button_sized(
                            ui,
                            Some(Icon::Edit),
                            "Edit",
                            ButtonKind::Primary,
                            w,
                            26.0,
                        )
                        .clicked()
                    {
                        edit = true;
                    }
                    if button_sized(
                        ui,
                        Some(if is_video { Icon::Play } else { Icon::Open }),
                        if is_video { "Play" } else { "Open" },
                        ButtonKind::Secondary,
                        w,
                        26.0,
                    )
                    .clicked()
                    {
                        action = Some(false);
                    }
                    if button_sized(
                        ui,
                        Some(Icon::Folder),
                        "Show",
                        ButtonKind::Secondary,
                        w,
                        26.0,
                    )
                    .clicked()
                    {
                        action = Some(true);
                    }
                });
            });

        if dismiss {
            self.saved = None;
        }
        if let Some(reveal) = action {
            self.open_capture(&path, reveal);
        }
        if edit {
            self.edit_capture(&path, ui.ctx());
        }
    }

    fn error_banner(&mut self, ui: &mut egui::Ui) {
        let Some(message) = self.error.clone() else {
            return;
        };
        let p = pal();

        egui::Frame::new()
            .fill(p.danger_soft)
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .stroke(Stroke::new(1.0, p.danger_border))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 28.0).max(80.0);
                    ui.allocate_ui_with_layout(
                        vec2(text_w, 0.0),
                        egui::Layout::top_down(Align::Min),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&message).size(11.5).color(p.danger_text),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                        },
                    );

                    ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                        if icon_button_sized(ui, Icon::Close, "Dismiss", 22.0).clicked() {
                            self.error = None;
                        }
                    });
                });
            });
    }

    fn quit_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_quit {
            return;
        }
        let p = pal();
        let (has_rec, recording_active, stopping_now, quit_after_stop) = {
            let l = self.live.lock();
            (
                l.recording.is_some(),
                l.is_busy(),
                l.stopping_rx.is_some(),
                l.quit_after_stop,
            )
        };
        if !recording_active && !quit_after_stop {
            self.quit_edits_dialog(ctx);
            return;
        }
        let stopping = stopping_now || quit_after_stop;
        let modal = egui::Modal::new(egui::Id::NULL.with("confirm-quit"))
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(
                    RichText::new(if stopping {
                        "Saving recording…"
                    } else {
                        "Recording in progress"
                    })
                    .size(14.5)
                    .family(theme::bold())
                    .color(p.text),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(if stopping {
                        "Scroder will close once the file finishes writing."
                    } else {
                        "Stop and save the recording before quitting?"
                    })
                    .size(12.0)
                    .color(p.muted),
                );
                ui.add_space(14.0);
                if stopping {
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Spinner::new().size(20.0).color(p.accent_hi));
                    });
                    return;
                }
                ui.horizontal(|ui| {
                    let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    if button_sized(
                        ui,
                        None,
                        "Keep recording",
                        ButtonKind::Secondary,
                        half,
                        32.0,
                    )
                    .clicked()
                    {
                        self.confirm_quit = false;
                    }
                    if button_sized(
                        ui,
                        Some(Icon::Stop),
                        "Stop & quit",
                        ButtonKind::Danger,
                        half,
                        32.0,
                    )
                    .clicked()
                    {
                        self.live.lock().quit_after_stop = true;
                        if has_rec {
                            self.begin_stop();
                        }
                    }
                });
            });
        if modal.should_close() && !stopping {
            self.confirm_quit = false;
        }
        if self.live.lock().quit_after_stop && has_rec {
            self.begin_stop();
        }
        if self.live.lock().quit_after_stop && !recording_active {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn recording_bar(&mut self, ctx: &egui::Context) {
        let should_show = {
            let mut l = self.live.lock();
            let show = l.bar_should_show();
            if !show {
                l.bar_excluded = false;
                l.minimize_pending = None;
            }
            show
        };
        if !should_show {
            return;
        }

        let primary = self
            .monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| self.monitors.first());
        let size = vec2(604.0, 112.0);
        let position = primary
            .map(|m| {
                let (x, y) = m.logical_position();
                let (w, _) = m.logical_size();
                pos2(x + (w - size.x) / 2.0, y + 20.0)
            })
            .unwrap_or(pos2(200.0, 20.0));
        let builder = egui::ViewportBuilder::default()
            .with_title(RECORDING_BAR_TITLE)
            .with_decorations(false)
            .with_resizable(true)
            .with_min_inner_size(size)
            .with_always_on_top()
            .with_taskbar(true)
            .with_icon(window_icon())
            .with_position(position)
            .with_inner_size(size);

        let bar_id = egui::ViewportId::from_hash_of("scroder-recording-bar");
        let live = Arc::clone(&self.live);

        ctx.show_viewport_deferred(bar_id, builder, move |bctx, _class| {
            live_tick(&live, bctx);

            let close_now = {
                let mut l = live.lock();
                if !l.bar_excluded {
                    l.bar_excluded = backend::exclude_from_capture(RECORDING_BAR_TITLE);
                }
                if let Some(since) = l.minimize_pending {
                    let ready_to_min = if cfg!(windows) {
                        l.bar_excluded && since.elapsed() > Duration::from_millis(60)
                    } else {
                        since.elapsed() > Duration::from_millis(120)
                    };
                    if ready_to_min || since.elapsed() > Duration::from_millis(1200) {
                        l.minimize_pending = None;
                        l.root_minimized = true;
                        bctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::Minimized(true),
                        );
                    }
                }
                !l.bar_should_show()
            };

            if close_now {
                bctx.send_viewport_cmd(egui::ViewportCommand::Close);
                bctx.request_repaint_of(egui::ViewportId::ROOT);
                return;
            }

            if bctx.input(|i| i.viewport().close_requested()) {
                let mut l = live.lock();
                if l.is_active_session() {
                    bctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    l.bar_saved = None;
                    l.root_minimized = false;
                    drop(l);
                    bctx.send_viewport_cmd_to(
                        egui::ViewportId::ROOT,
                        egui::ViewportCommand::Minimized(false),
                    );
                    bctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
                } else {
                    l.ready = None;
                    l.bar_saved = None;
                }
            }

            // Keyboard shortcuts work directly on the floating card too.
            let mut key_f9 = false;
            let mut key_f10 = false;
            let mut key_f11 = false;
            let mut key_esc = false;
            bctx.input(|i| {
                if i.key_pressed(egui::Key::F9) {
                    key_f9 = true;
                }
                if i.key_pressed(egui::Key::F10) {
                    key_f10 = true;
                }
                if i.key_pressed(egui::Key::F11) {
                    key_f11 = true;
                }
                if i.key_pressed(egui::Key::Escape) {
                    key_esc = true;
                }
            });
            if key_f9 {
                let (has_rec, has_ready) = {
                    let l = live.lock();
                    (l.recording.is_some(), l.ready.is_some())
                };
                if has_rec {
                    live_stop(&live);
                } else if has_ready {
                    live_begin_from_ready(&live);
                }
            }
            if key_f10 {
                live_toggle_pause(&live);
            }
            if key_f11 {
                live_screenshot(&live, None);
            }
            if key_esc {
                let mut l = live.lock();
                if l.countdown.is_some() {
                    l.countdown = None;
                }
            }

            // Snapshot current phase without holding the lock across UI painting.
            let (
                rec_snap,
                ready_snap,
                countdown_secs,
                restarting,
                stopping,
                starting,
                portal_mode,
                audio_sys,
                audio_mic,
                saved_snap,
            ) = {
                let l = live.lock();
                (
                    l.recording.as_ref().map(|r| {
                        (
                            r.elapsed(),
                            r.is_paused(),
                            util::human_size(r.file_size()),
                            l.display_fps,
                        )
                    }),
                    l.ready.as_ref().map(|r| (r.source.clone(), r.fps)),
                    l.countdown.as_ref().map(|(s, _, _)| *s),
                    l.restarting_rx.is_some(),
                    l.stopping_rx.is_some(),
                    l.starting_rx.is_some(),
                    l.portal_mode,
                    l.audio_sys,
                    l.audio_mic,
                    l.bar_saved.clone(),
                )
            };

            let maximized = bctx.input(|i| i.viewport().maximized.unwrap_or(false));
            let mut do_start_rec = false;
            let mut do_restart = false;
            let mut do_pause = false;
            let mut do_stop = false;
            let mut do_shot = false;
            let mut do_open_editor = false;
            let mut do_minimize_bar = false;
            let mut do_maximize_bar = false;
            let mut do_close_bar = false;
            let mut do_show_root = false;
            let mut do_cancel_cd = false;
            let mut open_saved: Option<(PathBuf, bool)> = None;
            let mut dismiss_saved = false;

            const BAR_HEADER_H: f32 = 26.0;
            const BAR_TILE_SIZE: Vec2 = vec2(80.0, 62.0);

            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(bctx, |ui| {
                    let p = pal();
                    let rect = ui.ctx().content_rect();

                    // Camtasia-inspired dark charcoal floating card
                    ui.painter().rect(
                        rect,
                        CornerRadius::same(if maximized { 0 } else { 6 }),
                        p.panel_top,
                        Stroke::new(1.0, p.border_hi),
                        StrokeKind::Inside,
                    );

                    // Small draggable header bar with Exit, Minimize, and Maximize/Restore icons
                    let header_rect =
                        Rect::from_min_size(rect.min, vec2(rect.width(), BAR_HEADER_H));
                    ui.painter().rect_filled(
                        header_rect,
                        CornerRadius {
                            nw: if maximized { 0 } else { 6 },
                            ne: if maximized { 0 } else { 6 },
                            sw: 0,
                            se: 0,
                        },
                        p.panel_header,
                    );
                    ui.painter().line_segment(
                        [header_rect.left_bottom(), header_rect.right_bottom()],
                        Stroke::new(1.0, p.border_soft),
                    );

                    let ctrls_w = 3.0 * 30.0 + 4.0;
                    let header_drag_rect = Rect::from_min_max(
                        header_rect.min,
                        pos2((header_rect.right() - ctrls_w).max(header_rect.left() + 80.0), header_rect.bottom()),
                    );
                    let header_drag = ui.interact(
                        header_drag_rect,
                        ui.scope_id().with("bar-header-drag"),
                        Sense::click_and_drag(),
                    );
                    if header_drag.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::Grab);
                    }
                    if header_drag.drag_started() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if header_drag.double_clicked() {
                        do_maximize_bar = true;
                    }

                    ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.add_space(10.0);
                            let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter().circle_filled(
                                dot.center(),
                                3.5,
                                if rec_snap.is_some() {
                                    Color32::from_rgb(239, 68, 68)
                                } else {
                                    p.accent
                                },
                            );
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(RECORDING_BAR_TITLE)
                                    .size(11.0)
                                    .family(theme::bold())
                                    .color(p.text_soft),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                if bar_ctrl_button(
                                    ui,
                                    Icon::Close,
                                    if rec_snap.is_some() {
                                        "Stop and close recorder"
                                    } else {
                                        "Close recorder card"
                                    },
                                    true,
                                )
                                .clicked()
                                {
                                    do_close_bar = true;
                                }
                                if bar_ctrl_button(
                                    ui,
                                    if maximized {
                                        Icon::WinRestore
                                    } else {
                                        Icon::WinMaximize
                                    },
                                    if maximized { "Restore" } else { "Maximize" },
                                    false,
                                )
                                .clicked()
                                {
                                    do_maximize_bar = true;
                                }
                                if bar_ctrl_button(
                                    ui,
                                    Icon::WinMinimize,
                                    "Minimize floating card",
                                    false,
                                )
                                .clicked()
                                {
                                    do_minimize_bar = true;
                                }
                            });
                        });
                    });

                    // Body region below the small header
                    let body_rect = Rect::from_min_max(
                        pos2(rect.left(), header_rect.bottom()),
                        rect.max,
                    );
                    let right_cluster_w = if rec_snap.is_some() {
                        4.0 * BAR_TILE_SIZE.x + 3.0 * 6.0 + 24.0
                    } else if ready_snap.is_some() || saved_snap.is_some() {
                        3.0 * BAR_TILE_SIZE.x + 2.0 * 6.0 + 24.0
                    } else {
                        BAR_TILE_SIZE.x + 24.0
                    };
                    let divider_x =
                        (body_rect.right() - right_cluster_w).max(body_rect.left() + 140.0);
                    let drag_rect =
                        Rect::from_min_max(body_rect.min, pos2(divider_x, body_rect.max.y));
                    let drag = ui.interact(
                        drag_rect,
                        ui.scope_id().with("bar-drag"),
                        Sense::click_and_drag(),
                    );
                    if drag.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::Grab);
                    }
                    if drag.drag_started() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }

                    let inner = body_rect.shrink2(vec2(12.0, 10.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                        if let Some((elapsed, paused, file_size, fps)) = rec_snap {
                            ui.horizontal_centered(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;

                                // Left zone: 6-dot drag grip + large timer & telemetry
                                let left_w = (divider_x - inner.left() - 8.0).max(160.0);
                                ui.allocate_ui_with_layout(
                                    vec2(left_w, inner.height()),
                                    egui::Layout::left_to_right(Align::Center),
                                    |ui| {
                                        paint_drag_grip(ui);
                                        ui.add_space(6.0);

                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 3.0;
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0;
                                                let pulse = (ui.ctx().input(|i| i.time) * 2.2)
                                                    .sin()
                                                    * 0.5
                                                    + 0.5;
                                                let (dot, _) = ui.allocate_exact_size(
                                                    Vec2::splat(13.0),
                                                    Sense::hover(),
                                                );
                                                let dot_color = if paused {
                                                    p.caution
                                                } else {
                                                    Color32::from_rgb(239, 68, 68)
                                                        .gamma_multiply(0.55 + 0.45 * pulse as f32)
                                                };
                                                ui.painter().circle_filled(
                                                    dot.center(),
                                                    5.5,
                                                    dot_color,
                                                );
                                                ui.label(
                                                    RichText::new(fmt_duration(elapsed))
                                                        .font(FontId::monospace(24.0))
                                                        .family(theme::bold())
                                                        .color(if paused {
                                                            Color32::from_rgb(175, 178, 188)
                                                        } else {
                                                            Color32::WHITE
                                                        }),
                                                );
                                                ui.label(
                                                    RichText::new(if paused {
                                                        "PAUSED"
                                                    } else {
                                                        "REC"
                                                    })
                                                    .size(11.5)
                                                    .family(theme::bold())
                                                    .color(if paused {
                                                        p.caution
                                                    } else {
                                                        Color32::from_rgb(239, 68, 68)
                                                    }),
                                                );
                                            });
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0;
                                                let meta = if fps >= 1.0 {
                                                    format!("{fps:.0} fps · {file_size}")
                                                } else {
                                                    format!("Live · {file_size}")
                                                };
                                                ui.label(
                                                    RichText::new(meta)
                                                        .font(FontId::monospace(12.0))
                                                        .color(Color32::from_rgb(168, 172, 184)),
                                                );
                                                paint_audio_badges(ui, audio_sys, audio_mic);
                                            });
                                        });
                                    },
                                );

                                // Vertical divider
                                ui.painter().line_segment(
                                    [
                                        pos2(divider_x, body_rect.top() + 12.0),
                                        pos2(divider_x, body_rect.bottom() - 12.0),
                                    ],
                                    Stroke::new(1.0, Color32::from_rgb(52, 54, 62)),
                                );

                                // Right zone: uniform-size tool tiles
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;

                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Stop,
                                        "Stop",
                                        Color32::from_rgb(239, 68, 68),
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .on_hover_text("Stop capture and open Video Editor (F9)")
                                    .clicked()
                                    {
                                        do_stop = true;
                                    }

                                    let (p_icon, p_label, p_tip, p_icon_color, p_bg, p_border) =
                                        if paused {
                                            (
                                                Icon::Play,
                                                "Resume",
                                                "Resume recording (F10)",
                                                Color32::from_rgb(74, 222, 128),
                                                Some(Color32::from_rgb(24, 52, 36)),
                                                Some(Color32::from_rgb(34, 197, 94)),
                                            )
                                        } else {
                                            (
                                                Icon::Pause,
                                                "Pause",
                                                "Pause recording (F10)",
                                                Color32::WHITE,
                                                None,
                                                None,
                                            )
                                        };
                                    if camtasia_tile_button(
                                        ui,
                                        p_icon,
                                        p_label,
                                        p_icon_color,
                                        p_border,
                                        p_bg,
                                        BAR_TILE_SIZE,
                                    )
                                    .on_hover_text(p_tip)
                                    .clicked()
                                    {
                                        do_pause = true;
                                    }

                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Refresh,
                                        "Re-rec",
                                        p.caution,
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .on_hover_text("Discard current take and restart recording")
                                    .clicked()
                                    {
                                        do_restart = true;
                                    }

                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Screenshot,
                                        "Shot",
                                        Color32::from_rgb(228, 228, 234),
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .on_hover_text("Take Screenshot (F11)")
                                    .clicked()
                                    {
                                        do_shot = true;
                                    }
                                });
                            });
                        } else if let Some(secs) = countdown_secs {
                            ui.horizontal_centered(|ui| {
                                let (dot, _) =
                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                ui.painter().circle_filled(dot.center(), 6.0, p.caution);
                                ui.label(
                                    RichText::new("Starting recording in")
                                        .size(15.0)
                                        .family(theme::bold())
                                        .color(Color32::WHITE),
                                );
                                ui.label(
                                    RichText::new(format!("{secs}"))
                                        .font(FontId::monospace(28.0))
                                        .family(theme::bold())
                                        .color(p.caution),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Close,
                                        "Cancel",
                                        Color32::WHITE,
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .on_hover_text("Cancel countdown (Esc)")
                                    .clicked()
                                    {
                                        do_cancel_cd = true;
                                    }
                                });
                            });
                        } else if restarting {
                            ui.horizontal_centered(|ui| {
                                ui.add(egui::Spinner::new().size(24.0).color(p.caution));
                                ui.add_space(10.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Restarting Recording…")
                                            .size(15.0)
                                            .family(theme::bold())
                                            .color(Color32::WHITE),
                                    );
                                    ui.label(
                                        RichText::new("Discarding previous take and starting fresh")
                                            .size(12.5)
                                            .color(Color32::from_rgb(168, 172, 184)),
                                    );
                                });
                            });
                        } else if stopping {
                            ui.horizontal_centered(|ui| {
                                ui.add(egui::Spinner::new().size(24.0).color(p.accent_hi));
                                ui.add_space(10.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Saving Recording…")
                                            .size(15.0)
                                            .family(theme::bold())
                                            .color(Color32::WHITE),
                                    );
                                    ui.label(
                                        RichText::new("Finalizing MP4 and opening Video Editor")
                                            .size(12.5)
                                            .color(Color32::from_rgb(168, 172, 184)),
                                    );
                                });
                            });
                        } else if starting {
                            ui.horizontal_centered(|ui| {
                                ui.add(egui::Spinner::new().size(24.0).color(p.accent_hi));
                                ui.add_space(10.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(if portal_mode {
                                            "Waiting for Screen Share…"
                                        } else {
                                            "Starting Capture…"
                                        })
                                        .size(15.0)
                                        .family(theme::bold())
                                        .color(Color32::WHITE),
                                    );
                                    ui.label(
                                        RichText::new(if portal_mode {
                                            "Select a display or window in the system dialog"
                                        } else {
                                            "Initializing video encoder and audio capture"
                                        })
                                        .size(12.5)
                                        .color(Color32::from_rgb(168, 172, 184)),
                                    );
                                });
                            });
                        } else if let Some((source_name, target_fps)) = ready_snap {
                            ui.horizontal_centered(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let left_w = (divider_x - inner.left() - 8.0).max(160.0);
                                ui.allocate_ui_with_layout(
                                    vec2(left_w, inner.height()),
                                    egui::Layout::left_to_right(Align::Center),
                                    |ui| {
                                        paint_drag_grip(ui);
                                        ui.add_space(6.0);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 3.0;
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0;
                                                let (dot, _) = ui.allocate_exact_size(
                                                    Vec2::splat(13.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().circle_filled(
                                                    dot.center(),
                                                    5.0,
                                                    p.success,
                                                );
                                                ui.label(
                                                    RichText::new("00:00")
                                                        .font(FontId::monospace(24.0))
                                                        .family(theme::bold())
                                                        .color(Color32::from_rgb(205, 208, 218)),
                                                );
                                                ui.label(
                                                    RichText::new("READY")
                                                        .size(11.5)
                                                        .family(theme::bold())
                                                        .color(p.success_text),
                                                );
                                            });
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0;
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(format!(
                                                            "{target_fps} fps · {source_name}"
                                                        ))
                                                        .size(12.0)
                                                        .color(Color32::from_rgb(168, 172, 184)),
                                                    )
                                                    .truncate(),
                                                );
                                                paint_audio_badges(ui, audio_sys, audio_mic);
                                            });
                                        });
                                    },
                                );

                                ui.painter().line_segment(
                                    [
                                        pos2(divider_x, body_rect.top() + 12.0),
                                        pos2(divider_x, body_rect.bottom() - 12.0),
                                    ],
                                    Stroke::new(1.0, Color32::from_rgb(52, 54, 62)),
                                );

                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;

                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Edit,
                                        "Editor",
                                        p.accent_hi,
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .on_hover_text("Open Video Editor")
                                    .clicked()
                                    {
                                        do_open_editor = true;
                                    }

                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Record,
                                        "Record",
                                        Color32::from_rgb(239, 68, 68),
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .on_hover_text("Start recording (F9)")
                                    .clicked()
                                    {
                                        do_start_rec = true;
                                    }

                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Screenshot,
                                        "Shot",
                                        Color32::from_rgb(228, 228, 234),
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .on_hover_text("Take Screenshot (F11)")
                                    .clicked()
                                    {
                                        do_shot = true;
                                    }
                                });
                            });
                        } else if let Some((path, _dur)) = saved_snap {
                            ui.horizontal_centered(|ui| {
                                let (ic, _) =
                                    ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                                icons::paint(ui.painter(), ic, Icon::Check, p.success_text);
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("Recording Saved · Ready in Editor")
                                            .size(14.0)
                                            .family(theme::bold())
                                            .color(p.success_text),
                                    );
                                    ui.label(
                                        RichText::new(file_name(&path))
                                            .size(12.0)
                                            .color(Color32::from_rgb(175, 178, 188)),
                                    );
                                });
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Close,
                                        "Close",
                                        Color32::WHITE,
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .clicked()
                                    {
                                        dismiss_saved = true;
                                    }
                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Folder,
                                        "Folder",
                                        Color32::WHITE,
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .clicked()
                                    {
                                        open_saved = Some((path.clone(), true));
                                    }
                                    if camtasia_tile_button(
                                        ui,
                                        Icon::Edit,
                                        "Edit",
                                        p.accent_hi,
                                        None,
                                        None,
                                        BAR_TILE_SIZE,
                                    )
                                    .clicked()
                                    {
                                        do_show_root = true;
                                        dismiss_saved = true;
                                    }
                                });
                            });
                        }
                    });
                });

            if do_start_rec {
                live_begin_from_ready(&live);
            }
            if do_restart {
                live_restart(&live);
            }
            if do_pause {
                live_toggle_pause(&live);
            }
            if do_stop {
                live_stop(&live);
            }
            if do_shot {
                live_screenshot(&live, None);
            }
            if do_cancel_cd {
                live.lock().countdown = None;
            }
            if do_open_editor {
                {
                    let mut l = live.lock();
                    l.ready = None;
                    l.bar_saved = None;
                    l.outcomes.push(LiveOutcome::OpenEditor);
                }
                bctx.send_viewport_cmd(egui::ViewportCommand::Close);
                bctx.request_repaint_of(egui::ViewportId::ROOT);
                return;
            }
            if do_minimize_bar {
                bctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            if do_maximize_bar {
                bctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            if do_close_bar {
                let active_rec = {
                    let mut l = live.lock();
                    if l.recording.is_some() {
                        true
                    } else {
                        l.ready = None;
                        l.bar_saved = None;
                        l.countdown = None;
                        false
                    }
                };
                if active_rec {
                    live_stop(&live);
                } else {
                    bctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    bctx.request_repaint_of(egui::ViewportId::ROOT);
                    return;
                }
            }
            if do_show_root {
                live.lock().root_minimized = false;
                bctx.send_viewport_cmd_to(
                    egui::ViewportId::ROOT,
                    egui::ViewportCommand::Minimized(false),
                );
                bctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
                bctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            if let Some((path, reveal)) = open_saved {
                if reveal {
                    let _ = shell::reveal_path(&path);
                } else {
                    let _ = shell::open_path(&path);
                }
                dismiss_saved = true;
            }
            if dismiss_saved {
                live.lock().bar_saved = None;
                bctx.send_viewport_cmd(egui::ViewportCommand::Close);
                bctx.request_repaint_of(egui::ViewportId::ROOT);
                return;
            }

            bctx.request_repaint_after(Duration::from_millis(120));
        });
    }

    fn quit_edits_dialog(&mut self, ctx: &egui::Context) {
        let p = pal();
        let exporting = self.editor.is_exporting();
        let name = self.editor.project_name();
        let mut choice: Option<u8> = None;
        let modal = egui::Modal::new(egui::Id::NULL.with("confirm-quit-edits"))
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                ui.set_width(370.0);
                ui.label(
                    RichText::new(crate::APP_NAME)
                        .size(14.5)
                        .family(theme::bold())
                        .color(p.text),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(if exporting {
                        "An export is still running. Quitting now cancels it.".to_string()
                    } else {
                        format!("Save changes to \"{name}\" before closing?")
                    })
                    .size(12.5)
                    .color(p.text_soft),
                );
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if exporting {
                        if button_sized(
                            ui,
                            None,
                            "Keep exporting",
                            ButtonKind::Primary,
                            120.0,
                            30.0,
                        )
                        .clicked()
                        {
                            choice = Some(2);
                        }
                        if button_sized(ui, None, "Quit", ButtonKind::Secondary, 76.0, 30.0)
                            .clicked()
                        {
                            choice = Some(1);
                        }
                        return;
                    }
                    if button_sized(ui, None, "Cancel", ButtonKind::Secondary, 80.0, 30.0).clicked()
                    {
                        choice = Some(2);
                    }
                    if button_sized(ui, None, "Don't Save", ButtonKind::Secondary, 96.0, 30.0)
                        .clicked()
                    {
                        choice = Some(1);
                    }
                    if button_sized(ui, None, "Save", ButtonKind::Primary, 80.0, 30.0).clicked() {
                        choice = Some(0);
                    }
                });
            });
        if modal.should_close() && choice.is_none() {
            choice = Some(2);
        }
        match choice {
            Some(0) => {
                if self.editor.save_project(false) {
                    self.allow_close = true;
                    self.confirm_quit = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Some(1) => {
                self.editor.discard_autosave();
                self.allow_close = true;
                self.confirm_quit = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(_) => self.confirm_quit = false,
            None => {}
        }
    }

    fn handle_editor_events(&mut self, events: Vec<EditorEvent>) {
        for event in events {
            match event {
                EditorEvent::Exported(path, duration) => {
                    self.history = history::add(
                        self.history.clone(),
                        HistoryEntry::new(&path, "video", duration),
                    );
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .filter(|path| !path.as_os_str().is_empty())
                .collect()
        });
        let mut imported = false;
        for path in dropped {
            if editor::is_media(&path) || editor::is_project(&path) {
                self.editor.open(path, true, ctx);
                imported = true;
            } else {
                self.error = Some(format!(
                    "{} is not a supported media file.",
                    file_name(&path)
                ));
            }
        }
        if imported {
            self.page = Page::Edit;
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.tick(ctx);
        }
        if !self.titlebar_themed {
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
            let c = pal().panel_header;
            backend::style_title_bar(&self.window_title, [c.r(), c.g(), c.b()]);
            self.titlebar_themed = true;
        }
        self.handle_close(ctx);
        if self.caps.portal_source {
            let ppp = ctx.pixels_per_point();
            if let Some(ms) = ctx.input(|i| i.viewport().monitor_size) {
                self.portal_scale = ppp;
                if self.portal_screen.is_none() {
                    self.portal_screen = Some((
                        (ms.x * ppp).round().max(2.0) as u32,
                        (ms.y * ppp).round().max(2.0) as u32,
                    ));
                }
            }
        }
        self.poll_tasks(ctx);
        self.update_window_title(ctx);
        self.autosave_prefs();

        if self.live.lock().is_active_session()
            || !matches!(self.task, Task::Idle)
            || self.region_picker.lock().is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drive_region_picker(&ctx);
        self.recording_bar(&ctx);
        if cfg!(not(target_os = "macos")) {
            handle_window_resize(&ctx);
        }

        let p = pal();

        let header_h = if cfg!(target_os = "macos") { 36.0 } else { 66.0 };
        egui::Panel::top("app_header")
            .exact_size(header_h)
            .frame(egui::Frame::NONE)
            .show_separator_line(false)
            .show(ui, |ui| {
                self.header(ui);
            });

        egui::Panel::bottom("app_status")
            .exact_size(24.0)
            .frame(egui::Frame::NONE)
            .show_separator_line(false)
            .show(ui, |ui| {
                self.status_bar(ui);
            });

        self.handle_dropped_files(&ctx);

        if self.page == Page::Edit {
            let events = self.editor.ui(ui);
            self.handle_editor_events(events);
            self.quit_dialog(&ctx);
            return;
        }

        self.drive_preview(&ctx);

        let gap = PANEL_GAP as i8;
        let side_w = if ctx.content_rect().width() < 1100.0 {
            336.0
        } else {
            364.0
        };

        egui::Panel::right("control_panel")
            .resizable(true)
            .default_size(side_w)
            .min_size(290.0)
            .max_size(520.0)
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(gap)))
            .show_separator_line(true)
            .show(ui, |ui| {
                let locked = self.is_busy();
                egui::ScrollArea::vertical()
                    .id_salt("control_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = PANEL_GAP;
                        self.controls_panel(ui);
                        self.recent_panel(ui);
                        ui.add_enabled_ui(!locked, |ui| self.destination_panel(ui));
                    });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(gap)))
            .show(ui, |ui| {
                let locked = self.is_busy();
                let avail_h = ui.available_height();
                let max_preview = (avail_h - 240.0).max(160.0);
                let monitor_h = self.recorder_preview_h.clamp(140.0, max_preview);
                egui::ScrollArea::vertical()
                    .id_salt("studio_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_enabled_ui(!locked, |ui| {
                            self.studio_stage_panel(ui, monitor_h);
                            let (split_rect, split_resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 6.0),
                                Sense::drag(),
                            );
                            if split_resp.hovered() || split_resp.dragged() {
                                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
                                ui.painter().line_segment(
                                    [split_rect.left_center(), split_rect.right_center()],
                                    Stroke::new(1.5, p.accent),
                                );
                            }
                            if split_resp.dragged() {
                                self.recorder_preview_h = (self.recorder_preview_h
                                    + split_resp.drag_delta().y)
                                    .clamp(140.0, max_preview);
                            }
                            self.mixer_panel(ui);
                            ui.add_space(PANEL_GAP);
                            self.settings_panel(ui);
                        });
                    });
            });

        self.quit_dialog(&ctx);
    }
}

// ---------------------------------------------------------------------------
// Studio Panel & Shared Widgets
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Primary,
    Secondary,
    Danger,
    Success,
}

fn studio_panel<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = pal();
    egui::Frame::new()
        .fill(p.surface)
        .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
        .stroke(Stroke::new(1.0, p.border))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn studio_tab_bar(ui: &mut egui::Ui, title: &str, right_meta: Option<&str>) {
    let p = pal();
    let frame = egui::Frame::new()
        .fill(p.panel_header)
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_height(PANEL_TAB_H - 8.0);
            ui.horizontal_centered(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(12.0)
                        .family(theme::bold())
                        .color(p.text),
                );
                if let Some(meta) = right_meta {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(meta)
                                .font(FontId::monospace(11.0))
                                .color(p.muted),
                        );
                    });
                }
            });
        });
    let rect = frame.response.rect;
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, p.border_soft),
    );
}

fn panel_header_with_action(
    ui: &mut egui::Ui,
    title: &str,
    right: impl FnOnce(&mut egui::Ui),
) {
    let p = pal();
    let frame = egui::Frame::new()
        .fill(p.panel_header)
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_height(PANEL_TAB_H - 6.0);
            ui.horizontal_centered(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(12.0)
                        .family(theme::bold())
                        .color(p.text),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), right);
            });
        });
    let rect = frame.response.rect;
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, p.border_soft),
    );
}

#[allow(clippy::too_many_arguments)]
fn mixer_channel(
    ui: &mut egui::Ui,
    id: &str,
    icon: Icon,
    name: &str,
    sub: &str,
    value: &mut bool,
    available: bool,
    tooltip: &str,
) {
    let p = pal();
    let enabled = ui.is_enabled() && available;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    let resp = ui.interact(rect, ui.scope_id().with(id), sense);
    if resp.clicked() {
        *value = !*value;
    }
    let on = *value && available;
    let hovered = resp.hovered() && enabled;
    let fill = match (on, hovered) {
        (true, true) => p.surface_elevated,
        (true, false) => p.accent_tint,
        (false, true) => p.surface_elevated,
        (false, false) => p.input_bg,
    };
    let border = match (on, hovered) {
        (true, _) => p.accent_border.gamma_multiply(0.7),
        (false, true) => p.border_hi,
        (false, false) => p.border_soft,
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let painter = ui.painter_at(rect);
    icons::paint(
        &painter,
        Rect::from_center_size(pos2(rect.left() + 16.0, rect.top() + 18.0), Vec2::splat(16.0)),
        icon,
        if on { p.accent_hi } else { p.muted_dim },
    );
    painter.text(
        pos2(rect.left() + 30.0, rect.top() + 18.0),
        Align2::LEFT_CENTER,
        name,
        FontId::new(12.0, theme::bold()),
        if available { p.text } else { p.muted_dim },
    );

    let pill_rect = Rect::from_min_size(
        pos2(rect.right() - 42.0, rect.top() + 9.0),
        vec2(34.0, 18.0),
    );
    painter.rect(
        pill_rect,
        CornerRadius::same(2),
        if on { p.accent } else { p.surface_elevated },
        Stroke::new(1.0, if on { p.accent_hi } else { p.border }),
        StrokeKind::Inside,
    );
    painter.text(
        pill_rect.center(),
        Align2::CENTER_CENTER,
        if !available {
            "N/A"
        } else if on {
            "ON"
        } else {
            "OFF"
        },
        FontId::new(10.0, theme::bold()),
        if on { Color32::WHITE } else { p.muted },
    );

    let mut job = egui::text::LayoutJob::simple_singleline(
        sub.to_string(),
        FontId::proportional(11.0),
        if on { p.text_soft } else { p.muted_dim },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 16.0);
    let galley = painter.layout_job(job);
    painter.galley(pos2(rect.left() + 10.0, rect.bottom() - 19.0), galley, p.muted);

    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip);
}

fn studio_record_action(ui: &mut egui::Ui, label: &str, height: f32) -> egui::Response {
    let p = pal();
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let enabled = ui.is_enabled();
    let hovered = response.hovered() && enabled;
    let (fill, stroke, fg) = if !enabled {
        (p.surface_elevated, p.border_soft, p.muted_dim)
    } else if hovered {
        (p.danger_hi, p.danger_hi, Color32::WHITE)
    } else {
        (p.danger, p.danger, Color32::WHITE)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        fill,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::new(13.0, theme::bold()), fg);
    let total_w = 14.0 + galley.size().x;
    let start_x = rect.center().x - total_w / 2.0;
    ui.painter().circle_filled(
        pos2(start_x + 4.0, rect.center().y),
        4.5,
        if enabled { Color32::WHITE } else { p.muted_dim },
    );
    ui.painter().galley(
        pos2(start_x + 14.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub(crate) fn info_note(ui: &mut egui::Ui, icon: Icon, text: &str, color: Color32) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        icons::paint(ui.painter(), rect.translate(vec2(0.0, 1.0)), icon, color);
        ui.add(egui::Label::new(RichText::new(text).size(11.5).color(color)).wrap());
    });
}

pub(crate) fn command_box(ui: &mut egui::Ui, command: &str) {
    let p = pal();
    egui::Frame::new()
        .fill(p.input_bg)
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .stroke(Stroke::new(1.0, p.border))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let text_w = (ui.available_width() - 28.0).max(60.0);
                ui.allocate_ui_with_layout(
                    vec2(text_w, 20.0),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(command)
                                    .font(FontId::monospace(11.0))
                                    .color(p.text),
                            )
                            .selectable(true)
                            .wrap(),
                        );
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if icon_button_sized(ui, Icon::Copy, "Copy command", 24.0).clicked() {
                        ui.ctx().copy_text(command.to_string());
                    }
                });
            });
        });
}

fn focus_ring(ui: &egui::Ui, response: &egui::Response, rect: Rect, radius: u8) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(radius.saturating_add(2)),
            Stroke::new(2.0, pal().focus),
            StrokeKind::Outside,
        );
    }
}

pub(crate) fn icon_button_sized(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    size: f32,
) -> egui::Response {
    let p = pal();
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tooltip));
    let hovered = response.hovered() && ui.is_enabled();
    if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme::RADIUS), p.surface_hover);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let color = if !ui.is_enabled() {
        p.muted_dim
    } else if hovered {
        p.text
    } else {
        p.text_soft
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(size * 0.58)),
        icon,
        color,
    );
    focus_ring(ui, &response, rect, theme::RADIUS);
    response.on_hover_text(tooltip)
}

fn window_ctrl_button_sized(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    close: bool,
    size: Vec2,
    icon_size: f32,
) -> egui::Response {
    let p = pal();
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    if hovered {
        let fill = if close { p.danger } else { p.surface_hover };
        ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fg = if hovered && close {
        Color32::WHITE
    } else if hovered {
        p.text
    } else {
        p.muted
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(icon_size)),
        icon,
        fg,
    );
    response.on_hover_text(tooltip)
}

fn bar_ctrl_button(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    close: bool,
) -> egui::Response {
    window_ctrl_button_sized(ui, icon, tooltip, close, vec2(30.0, 26.0), 10.5)
}

fn window_ctrl_button(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    close: bool,
) -> egui::Response {
    window_ctrl_button_sized(ui, icon, tooltip, close, vec2(38.0, 30.0), 12.0)
}

fn handle_window_resize(ctx: &egui::Context) {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if maximized {
        return;
    }
    let screen = ctx.content_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let margin = 5.0;
    let left = pos.x <= screen.left() + margin;
    let right = pos.x >= screen.right() - margin;
    let top = pos.y <= screen.top() + margin;
    let bottom = pos.y >= screen.bottom() - margin;

    let dir = match (left, right, top, bottom) {
        (true, _, true, _) => Some((egui::ResizeDirection::NorthWest, CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((egui::ResizeDirection::NorthEast, CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((egui::ResizeDirection::SouthWest, CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((egui::ResizeDirection::SouthEast, CursorIcon::ResizeNwSe)),
        (true, _, _, _) => Some((egui::ResizeDirection::West, CursorIcon::ResizeHorizontal)),
        (_, true, _, _) => Some((egui::ResizeDirection::East, CursorIcon::ResizeHorizontal)),
        (_, _, true, _) => Some((egui::ResizeDirection::North, CursorIcon::ResizeVertical)),
        (_, _, _, true) => Some((egui::ResizeDirection::South, CursorIcon::ResizeVertical)),
        _ => None,
    };
    if let Some((resize_dir, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(resize_dir));
        }
    }
}

pub(crate) fn keycap(ui: &mut egui::Ui, key: &str) {
    let p = pal();
    let galley = ui
        .painter()
        .layout_no_wrap(key.to_string(), FontId::monospace(10.0), p.text_soft);
    let width = galley.size().x + 10.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(2),
        p.surface_elevated,
        Stroke::new(1.0, p.border_hi),
        StrokeKind::Middle,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.text_soft);
}

fn status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.2, color);
}

fn select_index(
    ui: &mut egui::Ui,
    id: &str,
    current: &str,
    labels: &[String],
    selected: &mut usize,
) -> bool {
    let p = pal();
    let before = *selected;
    combo_metrics(ui);
    egui::ComboBox::from_id_salt(id)
        .selected_text(RichText::new(current).size(12.0).color(p.text))
        .width(ui.available_width())
        .height(300.0)
        .truncate()
        .show_ui(ui, |ui| {
            if labels.is_empty() {
                ui.label(RichText::new("Nothing found").size(11.5).color(p.muted));
            }
            for (index, label) in labels.iter().enumerate() {
                ui.selectable_value(selected, index, label.as_str());
            }
        });
    *selected != before
}

pub(crate) fn select_enum<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    id: &str,
    current: &str,
    options: &[(T, &str)],
    value: &mut T,
) -> bool {
    let p = pal();
    let before = *value;
    combo_metrics(ui);
    egui::ComboBox::from_id_salt(id)
        .selected_text(RichText::new(current).size(12.0).color(p.text))
        .width(ui.available_width())
        .truncate()
        .show_ui(ui, |ui| {
            for (option, label) in options {
                ui.selectable_value(value, *option, *label);
            }
        });
    *value != before
}

fn combo_metrics(ui: &mut egui::Ui) {
    let text_h = ui.text_style_height(&egui::TextStyle::Button);
    let spacing = ui.spacing_mut();
    spacing.interact_size.y = CONTROL_H;
    spacing.button_padding.y = ((CONTROL_H - text_h) / 2.0).max(3.0);
}

pub(crate) fn segmented<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut T,
    options: &[(T, Option<Icon>, &str)],
) -> egui::Response {
    let size = vec2(ui.available_width(), 28.0);
    segmented_sized(ui, id, value, options, size)
}

pub(crate) fn segmented_sized<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut T,
    options: &[(T, Option<Icon>, &str)],
    size: Vec2,
) -> egui::Response {
    let p = pal();
    let (rect, mut outer) = ui.allocate_exact_size(size, Sense::hover());
    if options.is_empty() {
        return outer;
    }
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        p.input_bg,
        Stroke::new(1.0, p.border_soft),
        StrokeKind::Inside,
    );

    let inner = rect.shrink(2.0);
    let seg_w = inner.width() / options.len() as f32;
    let enabled = ui.is_enabled();
    let font = FontId::proportional(if size.y < 28.0 { 11.5 } else { 12.0 });

    for (i, (option, icon, label)) in options.iter().enumerate() {
        let seg = Rect::from_min_size(
            pos2(inner.left() + seg_w * i as f32, inner.top()),
            vec2(seg_w, inner.height()),
        );
        let response = ui.interact(seg, ui.scope_id().with((id, i)), Sense::click());
        let selected = *value == *option;
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, selected, *label)
        });

        if response.clicked() && !selected {
            *value = *option;
            outer.mark_changed();
        }

        let selected = *value == *option;
        let hovered = response.hovered() && enabled;
        if selected {
            ui.painter().rect(
                seg.shrink(0.5),
                CornerRadius::same(2),
                p.surface_active,
                Stroke::new(1.0, p.border_hi),
                StrokeKind::Inside,
            );
        } else if hovered {
            ui.painter()
                .rect_filled(seg.shrink(0.5), CornerRadius::same(2), p.surface_hover);
        }
        focus_ring(ui, &response, seg.shrink(0.5), 2);

        let fg = if selected {
            p.text
        } else if hovered {
            p.text_soft
        } else {
            p.muted
        };
        let galley = ui
            .painter()
            .layout_no_wrap((*label).to_string(), font.clone(), fg);
        let icon_w = if icon.is_some() { 13.0 + 5.0 } else { 0.0 };
        let total = icon_w + galley.size().x;
        let start_x = seg.center().x - total / 2.0;

        if let Some(icon) = icon {
            icons::paint(
                ui.painter(),
                Rect::from_center_size(pos2(start_x + 6.5, seg.center().y), Vec2::splat(13.0)),
                *icon,
                if selected { p.accent_hi } else { p.muted_dim },
            );
        }
        ui.painter().galley(
            pos2(start_x + icon_w, seg.center().y - galley.size().y / 2.0),
            galley,
            fg,
        );

        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    outer
}

pub(crate) fn toggle_row(
    ui: &mut egui::Ui,
    icon: Icon,
    title: &str,
    subtitle: &str,
    value: &mut bool,
) -> bool {
    let p = pal();
    let height = if subtitle.is_empty() { 32.0 } else { 44.0 };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let enabled = ui.is_enabled();
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, *value, title));

    let clicked = response.clicked();
    if clicked {
        *value = !*value;
    }

    let hovered = response.hovered() && enabled;
    let highlight = rect.expand2(vec2(4.0, 0.0));
    if hovered {
        ui.painter().rect_filled(
            highlight,
            CornerRadius::same(theme::RADIUS),
            p.surface_hover,
        );
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    focus_ring(ui, &response, highlight, theme::RADIUS);

    let painter = ui.painter();
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.left() + 8.0, rect.center().y), Vec2::splat(15.0)),
        icon,
        if *value { p.accent_hi } else { p.muted },
    );

    let text_x = rect.left() + 24.0;
    let max_text = (rect.width() - 24.0 - 46.0).max(40.0);
    let title_galley = painter.layout(
        title.to_string(),
        FontId::proportional(12.0),
        p.text,
        max_text,
    );
    if subtitle.is_empty() {
        painter.galley(
            pos2(text_x, rect.center().y - title_galley.size().y / 2.0),
            title_galley,
            p.text,
        );
    } else {
        let sub_galley =
            painter.layout_no_wrap(subtitle.to_string(), FontId::proportional(11.0), p.muted);
        painter.galley(
            pos2(text_x, rect.center().y - title_galley.size().y - 1.0),
            title_galley,
            p.text,
        );
        painter.galley(pos2(text_x, rect.center().y + 1.0), sub_galley, p.muted);
    }

    let switch =
        Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(34.0, 18.0));
    paint_toggle(ui.ctx(), ui.painter(), response.id, switch, *value, hovered);

    if !subtitle.is_empty() {
        response.on_hover_text(subtitle);
    }
    clicked
}

fn paint_toggle(
    ctx: &egui::Context,
    painter: &egui::Painter,
    id: egui::Id,
    rect: Rect,
    on: bool,
    hovered: bool,
) {
    let p = pal();
    let t = ctx.animate_bool_with_time(id, on, 0.14);
    let track = if on {
        if hovered {
            p.accent_hi
        } else {
            p.accent
        }
    } else if hovered {
        p.toggle_off_hover
    } else {
        p.toggle_off
    };

    painter.rect_filled(rect, CornerRadius::same((rect.height() / 2.0) as u8), track);

    let padding = 2.5;
    let radius = rect.height() / 2.0 - padding;
    let left = rect.left() + padding + radius;
    let right = rect.right() - padding - radius;
    let knob_x = left + (right - left) * t;

    painter.circle_filled(
        pos2(knob_x, rect.center().y),
        radius,
        if on { Color32::WHITE } else { p.knob_off },
    );
}

fn number_field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new(label).size(11.0).color(p.muted_dim));
        ui.add_sized(
            vec2(64.0, 24.0),
            egui::DragValue::new(value)
                .range(range)
                .speed(1.0)
                .suffix(" px"),
        );
    });
}

pub(crate) fn button_sized(
    ui: &mut egui::Ui,
    icon: Option<Icon>,
    label: &str,
    kind: ButtonKind,
    width: f32,
    height: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let hovered = response.hovered() && enabled;
    paint_button(ui.painter(), rect, icon, label, kind, enabled, hovered);
    focus_ring(ui, &response, rect, theme::RADIUS);
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub(crate) fn wide_button(
    ui: &mut egui::Ui,
    icon: Option<Icon>,
    label: &str,
    kind: ButtonKind,
    height: f32,
) -> egui::Response {
    button_sized(ui, icon, label, kind, ui.available_width(), height)
}

fn paint_drag_grip(ui: &mut egui::Ui) {
    let (grip, _) = ui.allocate_exact_size(vec2(12.0, 32.0), Sense::hover());
    for row in 0..3 {
        for col in 0..2 {
            let pt = pos2(
                grip.left() + 3.0 + col as f32 * 5.0,
                grip.center().y - 6.0 + row as f32 * 6.0,
            );
            ui.painter()
                .circle_filled(pt, 1.3, Color32::from_rgb(92, 95, 108));
        }
    }
}

fn paint_audio_badges(ui: &mut egui::Ui, audio_sys: bool, audio_mic: bool) {
    let p = pal();
    let (sr, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    icons::paint(
        ui.painter(),
        sr,
        Icon::Speaker,
        if audio_sys { p.accent_hi } else { p.muted_dim },
    );
    let (mr, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    icons::paint(
        ui.painter(),
        mr,
        Icon::Microphone,
        if audio_mic { p.accent_hi } else { p.muted_dim },
    );
}

fn camtasia_tile_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    icon_color: Color32,
    border_hover: Option<Color32>,
    bg_override: Option<Color32>,
    size: Vec2,
) -> egui::Response {
    let p = pal();
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let hovered = response.hovered() && enabled;
    let down = response.is_pointer_button_down_on() && enabled;

    let fill = if !enabled {
        p.surface
    } else if down {
        p.input_bg
    } else if let Some(bg) = bg_override {
        if hovered {
            bg.gamma_multiply(1.18)
        } else {
            bg
        }
    } else if hovered {
        Color32::from_rgb(52, 54, 64)
    } else {
        Color32::from_rgb(38, 40, 48)
    };
    let stroke_color = if !enabled {
        p.border_soft
    } else if hovered {
        border_hover.unwrap_or(p.border_hi)
    } else {
        Color32::from_rgb(62, 65, 76)
    };

    ui.painter().rect(
        rect,
        CornerRadius::same(5),
        fill,
        Stroke::new(1.0, stroke_color),
        StrokeKind::Inside,
    );
    focus_ring(ui, &response, rect, 5);
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let shift = if down { 1.0 } else { 0.0 };
    if label.is_empty() {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center() + vec2(0.0, shift), Vec2::splat(20.0)),
            icon,
            if enabled { icon_color } else { p.muted_dim },
        );
    } else {
        let icon_center = pos2(rect.center().x, rect.top() + rect.height() * 0.36 + shift);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(icon_center, Vec2::splat(22.0)),
            icon,
            if enabled { icon_color } else { p.muted_dim },
        );
        let text_color = if enabled {
            Color32::WHITE
        } else {
            p.muted_dim
        };
        let galley = ui.painter().layout_no_wrap(
            label.to_string(),
            FontId::new(13.0, theme::bold()),
            text_color,
        );
        ui.painter().galley(
            pos2(
                rect.center().x - galley.size().x / 2.0,
                rect.bottom() - 13.0 - galley.size().y / 2.0 + shift,
            ),
            galley,
            text_color,
        );
    }
    response
}

fn paint_button(
    painter: &egui::Painter,
    rect: Rect,
    icon: Option<Icon>,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
    hovered: bool,
) {
    let p = pal();
    let (fill, stroke_color, fg) = match (kind, enabled, hovered) {
        (_, false, _) => (p.surface_elevated, p.border_soft, p.muted_dim),
        (ButtonKind::Primary, true, false) => (p.accent, p.accent, Color32::WHITE),
        (ButtonKind::Primary, true, true) => (p.accent_hi, p.accent_hi, Color32::WHITE),
        (ButtonKind::Danger, true, false) => (p.surface_elevated, p.border, p.danger_text),
        (ButtonKind::Danger, true, true) => (p.danger_soft, p.danger_border, p.danger_text),
        (ButtonKind::Success, true, false) => (p.success, p.success, p.on_success),
        (ButtonKind::Success, true, true) => (p.success_hi, p.success_hi, p.on_success),
        (ButtonKind::Secondary, true, false) => (p.surface_elevated, p.border, p.text),
        (ButtonKind::Secondary, true, true) => (p.surface_hover, p.border_hi, p.text),
    };

    painter.rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        fill,
        Stroke::new(1.0, stroke_color),
        StrokeKind::Inside,
    );

    let galley = painter.layout_no_wrap(label.to_string(), FontId::proportional(12.0), fg);
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let total = icon_w + galley.size().x;
    let start_x = rect.center().x - total / 2.0;

    if let Some(icon) = icon {
        icons::paint(
            painter,
            Rect::from_center_size(pos2(start_x + 7.0, rect.center().y), Vec2::splat(14.0)),
            icon,
            fg,
        );
    }

    painter.galley(
        pos2(start_x + icon_w, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
}

fn downscale(frame: &PreviewFrame, max_width: u32) -> PreviewFrame {
    if frame.width <= max_width || frame.width == 0 {
        return PreviewFrame {
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba.clone(),
        };
    }
    let factor = frame.width.div_ceil(max_width);
    let width = frame.width / factor;
    let height = (frame.height / factor).max(1);
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let stride = frame.width as usize * 4;
    for y in 0..height as usize {
        for x in 0..width as usize {
            let mut sum = [0u32; 4];
            for dy in 0..factor as usize {
                let row = (y * factor as usize + dy) * stride;
                for dx in 0..factor as usize {
                    let i = row + (x * factor as usize + dx) * 4;
                    if let Some(px) = frame.rgba.get(i..i + 4) {
                        for (total, value) in sum.iter_mut().zip(px) {
                            *total += *value as u32;
                        }
                    }
                }
            }
            let n = factor * factor;
            let o = (y * width as usize + x) * 4;
            for c in 0..4 {
                rgba[o + c] = (sum[c] / n) as u8;
            }
        }
    }
    PreviewFrame {
        width,
        height,
        rgba,
    }
}

fn level_meter(ui: &mut egui::Ui, level: f32, width: f32) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    let radius = CornerRadius::same(2);
    ui.painter().rect_filled(rect, radius, p.border_soft);

    let fill = rect.width() * level.clamp(0.0, 1.0);
    if fill > 0.5 {
        let color = if level > 0.85 {
            p.danger
        } else if level > 0.6 {
            p.caution
        } else {
            p.success
        };
        ui.painter().rect_filled(
            Rect::from_min_size(rect.min, vec2(fill, rect.height())),
            radius,
            color,
        );
    }
}

fn stat(ui: &mut egui::Ui, label: &str, value: &str) {
    let p = pal();
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(label).size(10.5).color(p.muted_dim));
        ui.label(
            RichText::new(value)
                .font(FontId::monospace(13.0))
                .family(theme::bold())
                .color(p.text),
        );
    });
}

fn detail_row(ui: &mut egui::Ui, label: &str, value: &str) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.set_height(18.0);
        ui.label(RichText::new(label).size(11.5).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(value).size(11.5).color(p.text_soft)).truncate())
                .on_hover_text(value);
        });
    });
}

// ---------------------------------------------------------------------------
// Misc
// ---------------------------------------------------------------------------

pub(crate) trait HoverIf {
    fn on_hover_text_if(self, show: bool, text: &str) -> Self;
}

impl HoverIf for egui::Response {
    fn on_hover_text_if(self, show: bool, text: &str) -> Self {
        if show {
            self.on_hover_text(text)
        } else {
            self
        }
    }
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

fn non_empty_or(value: String, fallback: fn() -> PathBuf) -> String {
    if value.trim().is_empty() {
        fallback().to_string_lossy().to_string()
    } else {
        value
    }
}

fn folder_or(value: &str, fallback: fn() -> PathBuf) -> PathBuf {
    let path = PathBuf::from(value.trim());
    if path.as_os_str().is_empty() {
        fallback()
    } else {
        path
    }
}

fn migrate_prefs_json(text: &str) -> Prefs {
    let mut prefs: Prefs = serde_json::from_str(text).unwrap_or_default();
    if prefs.prefs_version < 2 {
        if prefs.quality == 1 {
            prefs.quality = 4;
        }
        prefs.prefs_version = 2;
    }
    prefs
}

fn load_prefs() -> Prefs {
    let Some(dir) = util::config_dir() else {
        return Prefs::default();
    };
    match std::fs::read_to_string(dir.join("config.json")) {
        Ok(text) => migrate_prefs_json(&text),
        Err(_) => Prefs::default(),
    }
}

fn load_logo_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied([256, 256], logo_rgba());
    ctx.load_texture("scroder_logo", image, egui::TextureOptions::LINEAR)
}

pub(crate) fn fmt_duration(duration: Duration) -> String {
    let secs = duration.as_secs();
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

const WINDOW_ICON: &[u8] = include_bytes!("../resources/icon_256.rgba");

/// Returns the 256×256 RGBA logo buffer tinted to the centralized button sky blue
/// (`theme::BRAND_SKY_BLUE`) while preserving anti-aliased white foreground and dot.
fn logo_rgba() -> &'static [u8] {
    use std::sync::OnceLock;
    static CACHE: OnceLock<Vec<u8>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut rgba = WINDOW_ICON.to_vec();
        let brand = theme::BRAND_SKY_BLUE;
        let (tr, tg, tb) = (brand.r() as f32, brand.g() as f32, brand.b() as f32);
        // Pixel (128, 30) sits in the pure top squircle background above the brackets.
        let sample_off = (30 * 256 + 128) * 4;
        let base_chroma = rgba[sample_off + 2]
            .saturating_sub(rgba[sample_off])
            .max(1) as f32;

        for px in rgba.chunks_exact_mut(4) {
            let (r, b, a) = (px[0], px[2], px[3]);
            if a == 0 || r > b.saturating_add(4) {
                continue;
            }
            // Blue squircle background blended smoothly into white foreground ring/brackets.
            let chroma = b.saturating_sub(r) as f32;
            if chroma > 0.0 {
                let white_w = (1.0 - chroma / base_chroma).clamp(0.0, 1.0);
                px[0] = (tr * (1.0 - white_w) + 255.0 * white_w).round() as u8;
                px[1] = (tg * (1.0 - white_w) + 255.0 * white_w).round() as u8;
                px[2] = (tb * (1.0 - white_w) + 255.0 * white_w).round() as u8;
            }
        }
        rgba
    })
}

fn window_icon() -> egui::IconData {
    egui::IconData {
        rgba: logo_rgba().to_vec(),
        width: 256,
        height: 256,
    }
}

pub fn run(open: Vec<PathBuf>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(crate::APP_NAME)
            .with_app_id("scroder")
            .with_decorations(cfg!(target_os = "macos"))
            .with_icon(window_icon())
            .with_inner_size([1180.0, 780.0])
            .with_min_inner_size([980.0, 640.0])
            .with_resizable(true),
        ..Default::default()
    };

    eframe::run_native(
        crate::APP_NAME,
        options,
        Box::new(move |cc| {
            let mut app = App::new(cc);
            if open.is_empty() {
                app.editor.check_recovery();
                if app.editor.has_recovery() {
                    app.page = Page::Edit;
                }
            }
            for path in open {
                app.editor.open(path, true, &cc.egui_ctx);
                app.page = Page::Edit;
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|err| anyhow::anyhow!("{err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_rgba_uses_centralized_brand_sky_blue() {
        let rgba = logo_rgba();
        assert_eq!(rgba.len(), 256 * 256 * 4);
        let brand = theme::BRAND_SKY_BLUE;
        // Sample squircle background pixel at (128, 30) — should match BRAND_SKY_BLUE exactly.
        let off = (30 * 256 + 128) * 4;
        assert_eq!(
            &rgba[off..off + 4],
            &[brand.r(), brand.g(), brand.b(), 255]
        );
    }

    #[test]
    fn legacy_prefs_upgrade_default_quality_to_maximum() {
        let migrated = migrate_prefs_json(r#"{"fps":60,"quality":1}"#);
        assert_eq!(migrated.prefs_version, 2);
        assert_eq!(migrated.quality, 4);
        // Explicit user choice after migration is preserved
        let kept = migrate_prefs_json(r#"{"prefs_version":2,"quality":1}"#);
        assert_eq!(kept.quality, 1);
    }
}
