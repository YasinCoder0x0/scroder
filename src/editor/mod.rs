//! Scroder's editor: a non-destructive video editor that knows how a
//! screen recording was made.
//!
//! Docked 4-panel workspace: Project (media bin), Program Monitor (preview +
//! timecode + transport), Effect Controls (trim, volume, actions), and Timeline
//! (vertical tool dock with Selection/Razor tools, V1/A1 track headers,
//! filmstrip + waveform clips, and magnetic snapping).

mod browser;
mod captions;
pub mod export;
pub mod fx;
mod inspector;
mod interchange;
mod media;
mod player;
pub mod render;
mod scopes;
mod screen;
mod simple;
mod smart;
mod title;
mod workspace;

pub use self::workspace::cmd;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect, RichText,
    Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};

use self::export::{ExportFormat, ExportHandle, ExportJob, ExportQuality, ScaleMode};
use self::fx::{AudioFx, Transition, VideoFx};
use self::media::MediaInfo;
use self::player::{AudioPreview, FrameRequest, FrameWorker, VideoStream, PREVIEW_FPS};
use self::render::{RenderClip, Request};
use self::screen::{ScreenClip, ScreenFx};
use self::title::Generated;
use crate::gui::{
    button_sized, command_box, file_name, info_note, keycap, segmented,
    select_enum, wide_button, ButtonKind,
};
use crate::icons::{self, Icon};
use crate::media::AspectRatio;
use crate::theme::{self, pal};
use crate::track::EventLog;
use crate::kit;
use crate::util;

const MIN_CLIP: f64 = 0.1;
const PANEL_GAP: f32 = 4.0;
const TOOL_DOCK_W: f32 = 32.0;
/// Diameter of the round play button under the Program monitor.
const HEADER_W: f32 = 164.0;
const RULER_H: f32 = 52.0;
const VIDEO_H: f32 = 66.0;
const CLIP_HEAD_H: f32 = 17.0;
/// Height of the zoom blocks along a screen recording's clip.
const ZOOM_BAND_H: f32 = 15.0;
const LANE_GAP: f32 = 1.0;
const PREVIEW_BOX: (u32, u32) = (1280, 720);

pub const VIDEO_EXTENSIONS: [&str; 9] = [
    "mp4", "mov", "mkv", "webm", "avi", "m4v", "wmv", "flv", "ts",
];

pub const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"];

pub const AUDIO_EXTENSIONS: [&str; 10] = [
    "mp3", "wav", "m4a", "aac", "flac", "ogg", "opus", "wma", "aif", "aiff",
];

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| VIDEO_EXTENSIONS.contains(&e.as_str()))
}

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.as_str()))
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.as_str()))
}

pub fn is_media(path: &Path) -> bool {
    is_video(path) || is_image(path) || is_audio(path)
}

pub const PROJECT_EXTENSION: &str = "srproj";

pub fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(PROJECT_EXTENSION))
}

/// Current `.srproj` format. Version 1 had no timeline positions, version 2
/// added tracks; version 3 adds effects, transitions, speed, markers and
/// sequence settings. Older files open with defaults for the new fields.
const PROJECT_VERSION: u32 = 3;

#[derive(serde::Serialize, serde::Deserialize)]
struct ProjectFile {
    version: u32,
    sources: Vec<String>,
    clips: Vec<ProjectClip>,
    #[serde(default)]
    video_tracks: usize,
    #[serde(default)]
    audio_tracks: usize,
    #[serde(default)]
    tracks: Option<ProjectTracks>,
    #[serde(default)]
    markers: Vec<Marker>,
    #[serde(default)]
    sequence: Option<SequenceSettings>,
    /// Titles and color mattes, by source index.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    generated: Vec<Option<Generated>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    captions: Option<captions::CaptionTrack>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ProjectTracks {
    video: Vec<TrackState>,
    audio: Vec<TrackState>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct SequenceSettings {
    aspect_ratio: AspectRatio,
    resolution: Resolution,
    fps: u32,
    fill: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ProjectClip {
    source: usize,
    start: f64,
    end: f64,
    #[serde(default)]
    timeline_start: Option<f64>,
    #[serde(default)]
    v_track: usize,
    #[serde(default)]
    a_track: usize,
    #[serde(default = "one")]
    volume: f32,
    #[serde(default)]
    muted: bool,
    #[serde(default = "one_f64")]
    speed: f64,
    #[serde(default = "yes")]
    video_on: bool,
    #[serde(default = "yes")]
    audio_on: bool,
    #[serde(default, skip_serializing_if = "VideoFx::is_default")]
    vfx: VideoFx,
    #[serde(default, skip_serializing_if = "AudioFx::is_default")]
    afx: AudioFx,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transition_in: Option<Transition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transition_out: Option<Transition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    screen: Option<ScreenFx>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct TrackState {
    locked: bool,
    active: bool,
    #[serde(default)]
    solo: bool,
}

impl TrackState {
    fn new() -> Self {
        Self {
            locked: false,
            active: true,
            solo: false,
        }
    }
}

/// A named, colored point (or range) on the sequence ruler.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Marker {
    t: f64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    color: MarkerColor,
    /// Range markers span `duration` seconds.
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    notes: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum MarkerColor {
    #[default]
    Green,
    Red,
    Orange,
    Yellow,
    Blue,
    Purple,
}

impl MarkerColor {
    const ALL: [MarkerColor; 6] = [
        MarkerColor::Green,
        MarkerColor::Red,
        MarkerColor::Orange,
        MarkerColor::Yellow,
        MarkerColor::Blue,
        MarkerColor::Purple,
    ];

    fn color(self) -> Color32 {
        match self {
            MarkerColor::Green => Color32::from_rgb(74, 196, 112),
            MarkerColor::Red => Color32::from_rgb(232, 84, 84),
            MarkerColor::Orange => Color32::from_rgb(240, 150, 60),
            MarkerColor::Yellow => Color32::from_rgb(232, 204, 72),
            MarkerColor::Blue => Color32::from_rgb(70, 150, 240),
            MarkerColor::Purple => Color32::from_rgb(170, 110, 230),
        }
    }

    fn label(self) -> &'static str {
        match self {
            MarkerColor::Green => "Green",
            MarkerColor::Red => "Red",
            MarkerColor::Orange => "Orange",
            MarkerColor::Yellow => "Yellow",
            MarkerColor::Blue => "Blue",
            MarkerColor::Purple => "Purple",
        }
    }
}

fn one() -> f32 {
    1.0
}

fn one_f64() -> f64 {
    1.0
}

fn yes() -> bool {
    true
}

struct Source {
    path: PathBuf,
    name: String,
    info: Option<MediaInfo>,
    error: Option<String>,
    thumbs: Vec<(f64, TextureHandle)>,
    wave: Vec<f32>,
    add_when_ready: bool,
    /// Titles and color mattes, drawn by Scroder at the sequence size.
    generated: Option<Generated>,
    generated_size: (u32, u32),
    /// What happened on screen while it was recorded, and the effects a
    /// clip of it gets until they are edited.
    events: Option<Arc<EventLog>>,
    auto_screen: Option<ScreenFx>,
}

#[derive(Clone, Debug, PartialEq)]
struct Clip {
    id: u64,
    source: usize,
    /// Source in and out points, seconds.
    start: f64,
    end: f64,
    timeline_start: f64,
    v_track: usize,
    a_track: usize,
    volume: f32,
    muted: bool,
    /// Playback rate: 2.0 plays twice as fast and takes half the time.
    speed: f64,
    /// Picture and sound switch off separately once a clip is unlinked.
    video_on: bool,
    audio_on: bool,
    vfx: VideoFx,
    afx: AudioFx,
    transition_in: Option<Transition>,
    transition_out: Option<Transition>,
    /// Screen effects once edited; until then the source's automatic ones.
    screen: Option<ScreenFx>,
}

impl Clip {
    fn new(id: u64, source: usize, start: f64, end: f64, timeline_start: f64) -> Self {
        Self {
            id,
            source,
            start,
            end,
            timeline_start,
            v_track: 0,
            a_track: 0,
            volume: 1.0,
            muted: false,
            speed: 1.0,
            video_on: true,
            audio_on: true,
            vfx: VideoFx::default(),
            afx: AudioFx::default(),
            transition_in: None,
            transition_out: None,
            screen: None,
        }
    }

    /// Length on the timeline.
    fn len(&self) -> f64 {
        ((self.end - self.start) / self.speed.max(0.01)).max(0.0)
    }

    fn timeline_end(&self) -> f64 {
        self.timeline_start + self.len()
    }

    /// Source time shown at timeline time `t`.
    fn source_time(&self, t: f64) -> f64 {
        self.start + (t - self.timeline_start) * self.speed
    }
}

enum Loaded {
    Info(usize, Result<MediaInfo, String>),
    Thumbs(usize, Vec<(f64, egui::ColorImage)>),
    Wave(usize, Vec<f32>),
    Events(usize, Arc<EventLog>),
}

struct Playing {
    /// Set when the first frame arrives; the playback clock starts then.
    started: Option<Instant>,
    origin: f64,
    stream: Option<VideoStream>,
    /// The following window, started a little early so playback is seamless.
    next: Option<VideoStream>,
    audio: Option<AudioPreview>,
    audio_end: f64,
}

/// How often unsaved edits are written to the recovery file.
const AUTOSAVE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// Where the last unsaved state of the editor is kept, so a crash or power
/// cut never loses more than `AUTOSAVE_INTERVAL` of work.
fn recovery_paths() -> Option<(PathBuf, PathBuf)> {
    #[cfg(test)]
    let dir = tests::RECOVERY_DIR
        .with(|d| d.borrow().clone())
        .unwrap_or_else(|| std::env::temp_dir().join("scroder-test-autosave"));
    #[cfg(not(test))]
    let dir = util::config_dir()?.join("autosave");
    Some((dir.join("recovery.srproj"), dir.join("recovery.json")))
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct RecoveryInfo {
    /// The project file the edits belong to, if it was saved before.
    original: Option<PathBuf>,
    saved_at: i64,
}

/// Seconds of sequence each preview stream renders before the next one takes
/// over (keeps the number of open inputs small on long timelines).
const STREAM_WINDOW: f64 = 15.0;
const STREAM_PREFETCH: f64 = 3.0;
const AUDIO_WINDOW: f64 = 300.0;

/// Program monitor playback resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlaybackQuality {
    Full,
    Half,
    Quarter,
}

impl PlaybackQuality {
    const ALL: [PlaybackQuality; 3] = [
        PlaybackQuality::Full,
        PlaybackQuality::Half,
        PlaybackQuality::Quarter,
    ];

    fn factor(self) -> f64 {
        match self {
            PlaybackQuality::Full => 1.0,
            PlaybackQuality::Half => 0.5,
            PlaybackQuality::Quarter => 0.25,
        }
    }

    fn label(self) -> &'static str {
        match self {
            PlaybackQuality::Full => "Full quality",
            PlaybackQuality::Half => "Half quality",
            PlaybackQuality::Quarter => "Quarter quality",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimelineTool {
    Select,
    TrackSelect,
    Razor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectTab {
    Project,
    Effects,
    Markers,
    Captions,
    Shortcuts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    EffectControls,
    Scopes,
    Source,
    Sequence,
}

#[derive(Clone, Copy)]
enum Drag {
    Trim {
        id: u64,
        left: bool,
        orig_timeline_start: f64,
        start: f64,
        end: f64,
        /// Where the pointer took hold, in timeline seconds.
        grab_t: f64,
    },
    Move {
        id: u64,
        anchor_t: f64,
        orig_start: f64,
        orig_v: usize,
        orig_a: usize,
        is_audio_drag: bool,
    },
    Playhead,
    /// A zoom block of a screen recording: moved (part 0) or one of its
    /// ends (1 start, 2 end), in source seconds.
    Zoom {
        id: u64,
        index: usize,
        part: u8,
        anchor_t: f64,
        orig: (f64, f64),
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Resolution {
    Source,
    #[serde(rename = "P2160")]
    P2160,
    P1440,
    P1080,
    P720,
    P480,
}

impl Resolution {
    fn height(self) -> Option<u32> {
        match self {
            Resolution::Source => None,
            Resolution::P2160 => Some(2160),
            Resolution::P1440 => Some(1440),
            Resolution::P1080 => Some(1080),
            Resolution::P720 => Some(720),
            Resolution::P480 => Some(480),
        }
    }
}

enum ExportState {
    Closed,
    Settings,
    Running(ExportHandle),
    Done(Result<PathBuf, String>),
}

/// Things the editor tells the rest of the app.
pub enum EditorEvent {
    Exported(PathBuf, f64),
    /// Asked for from the editor's menus; the main window carries them out.
    ShowHome,
    NewProject,
    OpenProject,
    NewRecording,
    NewScreenshot,
}

pub struct Editor {
    sources: Vec<Source>,
    clips: Vec<Clip>,
    next_id: u64,
    selected: Option<u64>,
    /// The zoom chosen on the selected clip.
    selected_zoom: Option<usize>,
    playhead: f64,
    playing: Option<Playing>,
    undo: Vec<Vec<Clip>>,
    redo: Vec<Vec<Clip>>,
    inspector_undo_armed: bool,
    dirty: bool,
    project_path: Option<PathBuf>,
    /// Requests from the menus for the main window, handed over by `ui`.
    requests: Vec<EditorEvent>,

    tool: TimelineTool,
    snap_enabled: bool,
    linked_selection: bool,
    video_tracks: Vec<TrackState>,
    audio_tracks: Vec<TrackState>,
    target_v: usize,
    target_a: usize,
    project_tab: ProjectTab,
    inspector_tab: InspectorTab,
    preview_source: Option<usize>,
    /// The Media list's search text.
    media_search: String,
    clipboard: Option<Clip>,
    markers: Vec<Marker>,
    /// Sequence In and Out points (I / O), used for range export.
    in_point: Option<f64>,
    out_point: Option<f64>,
    ctx: egui::Context,

    pps: f32,
    scroll: f64,
    timeline_v_scroll: f32,
    fit_pending: bool,
    drag: Option<Drag>,

    frames: FrameWorker,
    preview: Option<TextureHandle>,
    frame_key: Option<i64>,
    frame_gen: u64,
    playback_quality: PlaybackQuality,

    loader_tx: Sender<Loaded>,
    loader_rx: Receiver<Loaded>,

    export: ExportState,
    aspect_ratio: AspectRatio,
    scale_mode: ScaleMode,
    resolution: Resolution,
    export_fps: u32,
    quality: ExportQuality,
    export_format: ExportFormat,
    export_formats: Vec<ExportFormat>,
    export_in_out: bool,

    audio_preview: bool,
    preview_muted: bool,
    tools_ok: bool,
    notice: Option<String>,

    // User-adjustable 4-quadrant split ratios (persisted cleanly without SidePanel feedback)
    layout: workspace::Layout,
    notice_since: Option<f64>,
    snapshot_setup_done: bool,
    last_autosave: Instant,
    /// A hash of the project last written to the recovery file.
    autosaved: Option<u64>,
    captions: captions::CaptionTrack,
    caption_list: Option<(u64, PathBuf)>,
    caption_job: Option<Receiver<(u64, std::io::Result<PathBuf>)>>,
    /// The Program frame shown in the Scopes tab.
    scope_frame: Option<egui::ColorImage>,
    scope_gen: u64,
    scope_textures: Option<(u64, [TextureHandle; 3])>,
    /// Unsaved work found from a previous session.
    recovery: Option<RecoveryInfo>,
}

impl Editor {
    pub fn new(ctx: &egui::Context) -> Self {
        let (loader_tx, loader_rx) = mpsc::channel();
        Self {
            sources: Vec::new(),
            clips: Vec::new(),
            next_id: 1,
            selected: None,
            selected_zoom: None,
            playhead: 0.0,
            playing: None,
            undo: Vec::new(),
            redo: Vec::new(),
            inspector_undo_armed: true,
            dirty: false,
            project_path: None,
            requests: Vec::new(),
            tool: TimelineTool::Select,
            snap_enabled: true,
            linked_selection: true,
            video_tracks: vec![TrackState::new(), TrackState::new()],
            audio_tracks: vec![TrackState::new(), TrackState::new()],
            target_v: 0,
            target_a: 0,
            project_tab: ProjectTab::Project,
            inspector_tab: InspectorTab::EffectControls,
            preview_source: None,
            media_search: String::new(),
            clipboard: None,
            markers: Vec::new(),
            in_point: None,
            out_point: None,
            ctx: ctx.clone(),
            pps: 40.0,
            scroll: 0.0,
            timeline_v_scroll: 0.0,
            fit_pending: true,
            drag: None,
            frames: FrameWorker::new(ctx.clone()),
            preview: None,
            frame_key: None,
            frame_gen: 0,
            playback_quality: PlaybackQuality::Half,
            loader_tx,
            loader_rx,
            export: ExportState::Closed,
            aspect_ratio: AspectRatio::Auto,
            scale_mode: ScaleMode::Fit,
            resolution: Resolution::Source,
            export_fps: 30,
            quality: ExportQuality::Balanced,
            export_format: ExportFormat::H264,
            export_formats: Vec::new(),
            export_in_out: false,
            audio_preview: AudioPreview::available(),
            preview_muted: false,
            tools_ok: crate::tools::ffmpeg().is_some() && crate::tools::ffprobe().is_some(),
            notice: None,
            layout: workspace::Layout::load(),
            notice_since: None,
            snapshot_setup_done: false,
            last_autosave: Instant::now(),
            autosaved: None,
            captions: captions::CaptionTrack::default(),
            caption_list: None,
            caption_job: None,
            scope_frame: None,
            scope_gen: 0,
            scope_textures: None,
            recovery: None,
        }
    }

    // -----------------------------------------------------------------
    // Project
    // -----------------------------------------------------------------

    pub fn project_name(&self) -> String {
        self.project_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled Sequence".into())
    }

    fn projects_dir() -> PathBuf {
        util::recordings_dir().join("Projects")
    }

    pub fn save_project(&mut self, save_as: bool) -> bool {
        let path = match (&self.project_path, save_as) {
            (Some(path), false) => path.clone(),
            _ => {
                let dir = Self::projects_dir();
                let _ = std::fs::create_dir_all(&dir);
                let Some(mut path) = rfd::FileDialog::new()
                    .set_title("Save project")
                    .add_filter("Scroder project", &[PROJECT_EXTENSION])
                    .set_directory(&dir)
                    .set_file_name(format!("{}.{PROJECT_EXTENSION}", self.project_name()))
                    .save_file()
                else {
                    return false;
                };
                if path.extension().is_none() {
                    path.set_extension(PROJECT_EXTENSION);
                }
                path
            }
        };
        let file = self.project_file();
        let result = serde_json::to_string_pretty(&file)
            .map_err(|e| e.to_string())
            .and_then(|text| write_atomically(&path, text.as_bytes()).map_err(|e| e.to_string()));
        match result {
            Ok(()) => {
                self.project_path = Some(path);
                self.dirty = false;
                self.notice = None;
                self.discard_autosave();
                true
            }
            Err(err) => {
                self.notice = Some(format!("Could not save the project: {err}"));
                false
            }
        }
    }

    fn project_file(&self) -> ProjectFile {
        ProjectFile {
            version: PROJECT_VERSION,
            sources: self
                .sources
                .iter()
                .map(|s| s.path.to_string_lossy().to_string())
                .collect(),
            video_tracks: self.video_tracks.len(),
            audio_tracks: self.audio_tracks.len(),
            tracks: Some(ProjectTracks {
                video: self.video_tracks.clone(),
                audio: self.audio_tracks.clone(),
            }),
            markers: self.markers.clone(),
            captions: (!self.captions.is_empty()).then(|| self.captions.clone()),
            generated: if self.sources.iter().any(|s| s.generated.is_some()) {
                self.sources.iter().map(|s| s.generated.clone()).collect()
            } else {
                Vec::new()
            },
            sequence: Some(SequenceSettings {
                aspect_ratio: self.aspect_ratio,
                resolution: self.resolution,
                fps: self.export_fps,
                fill: self.scale_mode == ScaleMode::Fill,
            }),
            clips: self
                .clips
                .iter()
                .map(|c| ProjectClip {
                    source: c.source,
                    start: c.start,
                    end: c.end,
                    timeline_start: Some(c.timeline_start),
                    v_track: c.v_track,
                    a_track: c.a_track,
                    volume: c.volume,
                    muted: c.muted,
                    speed: c.speed,
                    video_on: c.video_on,
                    audio_on: c.audio_on,
                    vfx: c.vfx.clone(),
                    afx: c.afx.clone(),
                    transition_in: c.transition_in,
                    transition_out: c.transition_out,
                    screen: c.screen.clone(),
                })
                .collect(),
        }
    }

    pub fn open_project_dialog(&mut self, ctx: &egui::Context) {
        let dir = Self::projects_dir();
        let mut dialog = rfd::FileDialog::new()
            .set_title("Open project")
            .add_filter("Scroder project", &[PROJECT_EXTENSION]);
        if dir.is_dir() {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.open_project(&path, ctx);
        }
    }

    pub fn open_project(&mut self, path: &Path, ctx: &egui::Context) {
        let file: ProjectFile = match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
        {
            Ok(file) => file,
            Err(err) => {
                self.notice = Some(format!("Could not open {}: {err}", file_name(path)));
                return;
            }
        };
        self.stop();
        *self = Editor::new(ctx);
        for (index, source) in file.sources.iter().enumerate() {
            match file.generated.get(index).cloned().flatten() {
                Some(generated) => {
                    self.push_generated(generated);
                }
                None => self.open(PathBuf::from(source), false, ctx),
            }
        }
        let mut seq_cursor = 0.0;
        self.clips = file
            .clips
            .into_iter()
            .filter(|c| c.source < self.sources.len() && c.end > c.start)
            .map(|c| {
                let ts = c.timeline_start.unwrap_or(seq_cursor).max(0.0);
                let speed = if c.speed.is_finite() {
                    c.speed.clamp(0.05, 20.0)
                } else {
                    1.0
                };
                seq_cursor = ts + (c.end - c.start) / speed;
                self.next_id += 1;
                Clip {
                    v_track: c.v_track,
                    a_track: c.a_track,
                    volume: c.volume,
                    muted: c.muted,
                    speed,
                    video_on: c.video_on,
                    audio_on: c.audio_on,
                    vfx: c.vfx,
                    afx: c.afx,
                    transition_in: c.transition_in,
                    transition_out: c.transition_out,
                    screen: c.screen,
                    ..Clip::new(self.next_id, c.source, c.start, c.end, ts)
                }
            })
            .collect();
        self.markers = file.markers;
        self.captions = file.captions.unwrap_or_default();
        if let Some(seq) = file.sequence {
            self.aspect_ratio = seq.aspect_ratio;
            self.resolution = seq.resolution;
            self.export_fps = seq.fps.clamp(1, 240);
            self.scale_mode = if seq.fill {
                ScaleMode::Fill
            } else {
                ScaleMode::Fit
            };
        }
        let min_v = file
            .video_tracks
            .max(self.clips.iter().map(|c| c.v_track + 1).max().unwrap_or(2))
            .max(2);
        let min_a = file
            .audio_tracks
            .max(self.clips.iter().map(|c| c.a_track + 1).max().unwrap_or(2))
            .max(2);
        self.video_tracks = (0..min_v).map(|_| TrackState::new()).collect();
        self.audio_tracks = (0..min_a).map(|_| TrackState::new()).collect();
        if let Some(tracks) = file.tracks {
            for (state, saved) in self.video_tracks.iter_mut().zip(tracks.video) {
                *state = saved;
            }
            for (state, saved) in self.audio_tracks.iter_mut().zip(tracks.audio) {
                *state = saved;
            }
        }
        self.project_path = Some(path.to_path_buf());
        self.fit_pending = true;
    }

    /// Writes unsaved edits to the recovery file every `AUTOSAVE_INTERVAL`.
    fn autosave(&mut self, ctx: &egui::Context) {
        if !self.has_unsaved_edits() {
            return;
        }
        let since = self.last_autosave.elapsed();
        if since < AUTOSAVE_INTERVAL {
            // A window left alone is not drawn again: come back for the save.
            ctx.request_repaint_after(AUTOSAVE_INTERVAL - since);
            return;
        }
        self.last_autosave = Instant::now();
        let Some((file, meta)) = recovery_paths() else {
            return;
        };
        let project = match serde_json::to_vec(&self.project_file()) {
            Ok(project) => project,
            Err(err) => {
                self.notice = Some(format!("Autosave failed: {err}"));
                return;
            }
        };
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            project.hash(&mut hasher);
            hasher.finish()
        };
        // Nothing changed since the last one.
        if self.autosaved == Some(hash) && file.is_file() {
            return;
        }
        let info = RecoveryInfo {
            original: self.project_path.clone(),
            saved_at: util::unix_now(),
        };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            write_atomically(&file, &project)?;
            let info = serde_json::to_vec(&info).map_err(std::io::Error::other)?;
            write_atomically(&meta, &info)
        };
        match write() {
            Ok(()) => self.autosaved = Some(hash),
            Err(err) => self.notice = Some(format!("Autosave failed: {err}")),
        }
    }

    /// Forgets the recovery file (after a save, or when the user discards
    /// their changes).
    pub fn discard_autosave(&mut self) {
        if let Some((file, meta)) = recovery_paths() {
            let _ = std::fs::remove_file(file);
            let _ = std::fs::remove_file(meta);
        }
        self.recovery = None;
    }

    /// Looks for work left unsaved by a previous session.
    pub fn check_recovery(&mut self) {
        let Some((file, meta)) = recovery_paths() else {
            return;
        };
        if !file.is_file() {
            return;
        }
        self.recovery = std::fs::read(&meta)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .or(Some(RecoveryInfo {
                original: None,
                saved_at: 0,
            }));
    }

    fn recover(&mut self, ctx: &egui::Context) {
        let Some(info) = self.recovery.take() else {
            return;
        };
        let Some((file, _)) = recovery_paths() else {
            return;
        };
        self.open_project(&file, ctx);
        self.project_path = info.original;
        self.dirty = true;
        self.notice = Some("Recovered your unsaved changes. Save the project to keep them.".into());
    }

    fn recovery_dialog(&mut self, ctx: &egui::Context) {
        let Some(info) = self.recovery.clone() else {
            return;
        };
        let p = pal();
        let mut choice = None;
        egui::Modal::new(egui::Id::NULL.with("recovery-dialog"))
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new("Recover unsaved changes?")
                        .size(15.0)
                        .family(theme::bold())
                        .color(p.text),
                );
                ui.add_space(6.0);
                let name = info
                    .original
                    .as_deref()
                    .map(file_name)
                    .unwrap_or_else(|| "an untitled project".into());
                let when = if info.saved_at > 0 {
                    format!(" from {}", util::time_ago(info.saved_at))
                } else {
                    String::new()
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Scroder closed before your edits to {name} were saved. \
                             An automatic backup{when} is available."
                        ))
                        .size(12.0)
                        .color(p.text_soft),
                    )
                    .wrap(),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    if button_sized(ui, None, "Discard", ButtonKind::Secondary, half, 30.0)
                        .clicked()
                    {
                        choice = Some(false);
                    }
                    if button_sized(
                        ui,
                        Some(Icon::Refresh),
                        "Recover",
                        ButtonKind::Primary,
                        half,
                        30.0,
                    )
                    .clicked()
                    {
                        choice = Some(true);
                    }
                });
            });
        match choice {
            Some(true) => self.recover(ctx),
            Some(false) => self.discard_autosave(),
            None => {}
        }
    }

    pub fn has_recovery(&self) -> bool {
        self.recovery.is_some()
    }

    /// The project file this timeline was last saved to or opened from.
    pub fn project_path(&self) -> Option<&Path> {
        self.project_path.as_deref()
    }

    /// Whether the timeline has anything on it.
    pub fn has_clips(&self) -> bool {
        !self.clips.is_empty()
    }

    pub fn has_unsaved_edits(&self) -> bool {
        self.dirty && !self.clips.is_empty()
    }

    /// Whether closing would lose work: the timeline changed since it was
    /// saved, or it was never saved as a project.
    pub fn needs_save_prompt(&self) -> bool {
        !self.clips.is_empty() && (self.dirty || self.project_path.is_none())
    }

    pub fn is_exporting(&self) -> bool {
        matches!(self.export, ExportState::Running(_))
    }

    pub fn open(&mut self, path: PathBuf, add: bool, ctx: &egui::Context) {
        if is_project(&path) {
            self.open_project(&path, ctx);
            return;
        }
        if let Some(index) = self.sources.iter().position(|s| s.path == path) {
            if add {
                if self.sources[index].info.is_some() {
                    self.append_clip(index);
                } else {
                    self.sources[index].add_when_ready = true;
                }
            }
            return;
        }
        let index = self.sources.len();
        self.sources.push(Source {
            name: file_name(&path),
            path: path.clone(),
            info: None,
            error: None,
            thumbs: Vec::new(),
            wave: Vec::new(),
            add_when_ready: add,
            generated: None,
            generated_size: (0, 0),
            events: None,
            auto_screen: None,
        });

        let tx = self.loader_tx.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("scroder-import".into())
            .spawn(move || {
                let info = media::probe(&path).map_err(|e| format!("{e:#}"));
                let ok = info.clone().ok();
                // Before the info, so a clip added then gets its effects.
                if let Some(log) = EventLog::load(&path) {
                    let _ = tx.send(Loaded::Events(index, Arc::new(log)));
                }
                let _ = tx.send(Loaded::Info(index, info));
                ctx.request_repaint();
                let Some(info) = ok else {
                    return;
                };
                if !info.has_video {
                    if let Ok(wave) = media::waveform(&path) {
                        let _ = tx.send(Loaded::Wave(index, wave));
                        ctx.request_repaint();
                    }
                    return;
                }
                if let Ok(thumbs) = media::thumbnails(&path, &info, (VIDEO_H - CLIP_HEAD_H) as u32)
                {
                    let _ = tx.send(Loaded::Thumbs(index, thumbs));
                    ctx.request_repaint();
                }
                if info.has_audio {
                    if let Ok(wave) = media::waveform(&path) {
                        let _ = tx.send(Loaded::Wave(index, wave));
                        ctx.request_repaint();
                    }
                }
            })
            .ok();
    }

    /// Adds a title or color matte to the project bin and returns its index.
    fn push_generated(&mut self, generated: Generated) -> usize {
        let index = self.sources.len();
        self.sources.push(Source {
            name: generated.name(),
            path: PathBuf::new(),
            info: None,
            error: None,
            thumbs: Vec::new(),
            wave: Vec::new(),
            add_when_ready: false,
            generated: Some(generated),
            generated_size: (0, 0),
            events: None,
            auto_screen: None,
        });
        self.render_generated(index);
        index
    }

    /// Draws a generated item at the sequence size.
    fn render_generated(&mut self, index: usize) {
        let size = self.project_size();
        let Some(generated) = self.sources[index].generated.clone() else {
            return;
        };
        match generated.render_to_file(size) {
            Ok((path, image)) => {
                let thumb = title::downscale(&image, (VIDEO_H - CLIP_HEAD_H) as usize * 2);
                let texture = self.ctx.load_texture(
                    format!("generated-{index}-{}", path.display()),
                    thumb,
                    TextureOptions::LINEAR,
                );
                let source = &mut self.sources[index];
                source.name = generated.name();
                source.path = path;
                source.thumbs = vec![(0.0, texture)];
                source.generated_size = size;
                source.error = None;
                source.info = Some(MediaInfo {
                    duration: 5.0,
                    width: size.0,
                    height: size.1,
                    fps: 30.0,
                    has_audio: false,
                    is_image: true,
                    has_video: true,
                });
            }
            Err(err) => {
                self.sources[index].error = Some(format!("Could not draw the title: {err}"))
            }
        }
        self.frame_key = None;
    }

    /// Redraws titles when the sequence size changed.
    fn refresh_generated(&mut self) {
        let size = self.project_size();
        for index in 0..self.sources.len() {
            if self.sources[index].generated.is_some() && self.sources[index].generated_size != size
            {
                self.render_generated(index);
            }
        }
    }

    /// Creates a title or color matte and places it at the playhead on the
    /// lowest video track that is free there (adding one if needed).
    fn add_generated(&mut self, generated: Generated) {
        let index = self.push_generated(generated);
        let at = self.playhead;
        let len = 5.0;
        let free = (0..self.video_tracks.len()).find(|&v| {
            !self.is_video_track_locked(v)
                && !self.clips.iter().any(|c| {
                    self.clip_has_video(c)
                        && c.v_track == v
                        && c.timeline_start < at + len
                        && c.timeline_end() > at
                })
        });
        let v_track = match free {
            Some(v) => v,
            None => {
                self.add_video_track();
                self.video_tracks.len() - 1
            }
        };
        self.push_undo();
        let id = self.new_id();
        self.clips.push(Clip {
            v_track,
            ..Clip::new(id, index, 0.0, len, at)
        });
        self.selected = Some(id);
        self.inspector_tab = InspectorTab::EffectControls;
        self.after_edit();
    }

    pub fn import_dialog(&mut self, ctx: &egui::Context) {
        let mut all_ext: Vec<String> = Vec::new();
        let mut video_ext: Vec<String> = Vec::new();
        let mut image_ext: Vec<String> = Vec::new();
        let mut audio_ext: Vec<String> = Vec::new();
        for ext in AUDIO_EXTENSIONS {
            audio_ext.push(ext.to_string());
            audio_ext.push(ext.to_ascii_uppercase());
            all_ext.push(ext.to_string());
            all_ext.push(ext.to_ascii_uppercase());
        }
        for ext in VIDEO_EXTENSIONS {
            video_ext.push(ext.to_string());
            video_ext.push(ext.to_ascii_uppercase());
            all_ext.push(ext.to_string());
            all_ext.push(ext.to_ascii_uppercase());
        }
        for ext in IMAGE_EXTENSIONS {
            image_ext.push(ext.to_string());
            image_ext.push(ext.to_ascii_uppercase());
            all_ext.push(ext.to_string());
            all_ext.push(ext.to_ascii_uppercase());
        }
        let all_refs: Vec<&str> = all_ext.iter().map(String::as_str).collect();
        let video_refs: Vec<&str> = video_ext.iter().map(String::as_str).collect();
        let image_refs: Vec<&str> = image_ext.iter().map(String::as_str).collect();
        let audio_refs: Vec<&str> = audio_ext.iter().map(String::as_str).collect();

        let mut dialog = rfd::FileDialog::new()
            .set_title("Import media")
            .add_filter("Media Files", &all_refs)
            .add_filter("Videos", &video_refs)
            .add_filter("Images", &image_refs)
            .add_filter("Audio", &audio_refs)
            .add_filter("All Files", &["*"]);
        let dir = util::recordings_dir();
        if dir.is_dir() {
            dialog = dialog.set_directory(dir);
        }
        if let Some(files) = dialog.pick_files() {
            let add = self.clips.is_empty();
            for file in files {
                self.open(file, add, ctx);
            }
        }
    }

    fn receive_loaded(&mut self, ctx: &egui::Context) {
        while let Ok(loaded) = self.loader_rx.try_recv() {
            match loaded {
                Loaded::Info(index, Ok(info)) => {
                    let source = &mut self.sources[index];
                    source.info = Some(info);
                    if std::mem::take(&mut source.add_when_ready) {
                        self.append_clip(index);
                    }
                    // Its clips were left out of the picture until now (an
                    // opened project draws before its media is read).
                    if self.clips.iter().any(|c| c.source == index) {
                        self.frame_key = None;
                    }
                }
                Loaded::Info(index, Err(err)) => self.sources[index].error = Some(err),
                Loaded::Thumbs(index, thumbs) => {
                    self.sources[index].thumbs = thumbs
                        .into_iter()
                        .enumerate()
                        .map(|(i, (t, image))| {
                            (
                                t,
                                ctx.load_texture(
                                    format!("thumb-{index}-{i}"),
                                    image,
                                    TextureOptions::LINEAR,
                                ),
                            )
                        })
                        .collect();
                }
                Loaded::Wave(index, wave) => self.sources[index].wave = wave,
                Loaded::Events(index, log) => {
                    let source = &mut self.sources[index];
                    source.auto_screen = Some(ScreenFx::auto(&log));
                    source.events = Some(log);
                }
            }
        }
    }

    /// Whether the clip's source has a picture (audio files do not).
    fn clip_has_video(&self, clip: &Clip) -> bool {
        self.sources
            .get(clip.source)
            .and_then(|s| s.info.as_ref())
            .is_none_or(|i| i.has_video)
    }

    fn clip_has_audio(&self, clip: &Clip) -> bool {
        self.sources
            .get(clip.source)
            .and_then(|s| s.info.as_ref())
            .is_some_and(|i| i.has_audio)
    }

    fn track_video_visible(&self, track: usize) -> bool {
        self.video_tracks.get(track).is_none_or(|t| t.active)
    }

    fn track_audio_audible(&self, track: usize) -> bool {
        self.audio_tracks.get(track).is_none_or(|t| t.active)
    }

    fn is_video_track_locked(&self, track: usize) -> bool {
        self.video_tracks.get(track).is_some_and(|t| t.locked)
    }

    fn is_audio_track_locked(&self, track: usize) -> bool {
        self.audio_tracks.get(track).is_some_and(|t| t.locked)
    }

    fn clip_locked(&self, clip: &Clip) -> bool {
        (self.clip_has_video(clip) && self.is_video_track_locked(clip.v_track))
            || (self.clip_has_audio(clip) && self.is_audio_track_locked(clip.a_track))
    }

    fn track_end_v(&self, track: usize) -> f64 {
        self.clips
            .iter()
            .filter(|c| self.clip_has_video(c) && c.v_track == track)
            .map(Clip::timeline_end)
            .fold(0.0, f64::max)
    }

    fn track_end_a(&self, track: usize) -> f64 {
        self.clips
            .iter()
            .filter(|c| self.clip_has_audio(c) && c.a_track == track)
            .map(Clip::timeline_end)
            .fold(0.0, f64::max)
    }

    fn add_video_track(&mut self) {
        self.video_tracks.push(TrackState::new());
        self.target_v = self.video_tracks.len() - 1;
    }

    fn add_audio_track(&mut self) {
        self.audio_tracks.push(TrackState::new());
        self.target_a = self.audio_tracks.len() - 1;
    }

    fn can_remove_video_track(&self) -> bool {
        let last = self.video_tracks.len().saturating_sub(1);
        last >= 1
            && !self
                .clips
                .iter()
                .any(|c| self.clip_has_video(c) && c.v_track == last)
    }

    fn can_remove_audio_track(&self) -> bool {
        let last = self.audio_tracks.len().saturating_sub(1);
        last >= 1
            && !self
                .clips
                .iter()
                .any(|c| self.clip_has_audio(c) && c.a_track == last)
    }

    fn remove_video_track(&mut self) {
        if self.can_remove_video_track() {
            self.video_tracks.pop();
            self.target_v = self.target_v.min(self.video_tracks.len() - 1);
        }
    }

    fn remove_audio_track(&mut self) {
        if self.can_remove_audio_track() {
            self.audio_tracks.pop();
            self.target_a = self.target_a.min(self.audio_tracks.len() - 1);
        }
    }

    fn ensure_track_bounds(&mut self) {
        let need_v = self
            .clips
            .iter()
            .map(|c| c.v_track + 1)
            .max()
            .unwrap_or(1)
            .max(1);
        while self.video_tracks.len() < need_v {
            self.video_tracks.push(TrackState::new());
        }
        let need_a = self
            .clips
            .iter()
            .map(|c| c.a_track + 1)
            .max()
            .unwrap_or(1)
            .max(1);
        while self.audio_tracks.len() < need_a {
            self.audio_tracks.push(TrackState::new());
        }
        self.target_v = self.target_v.min(self.video_tracks.len() - 1);
        self.target_a = self.target_a.min(self.audio_tracks.len() - 1);
    }

    #[allow(clippy::too_many_arguments)]
    fn non_overlapping_start(
        &self,
        v_track: usize,
        a_track: usize,
        has_video: bool,
        has_audio: bool,
        desired: f64,
        len: f64,
        ignore_id: u64,
    ) -> f64 {
        let mut t = desired.max(0.0);
        for _ in 0..self.clips.len().max(1) {
            let mut bumped = false;
            for other in &self.clips {
                if other.id == ignore_id {
                    continue;
                }
                let same_lane =
                    (has_video && self.clip_has_video(other) && other.v_track == v_track)
                        || (has_audio && self.clip_has_audio(other) && other.a_track == a_track);
                if !same_lane {
                    continue;
                }
                let os = other.timeline_start;
                let oe = other.timeline_end();
                if t < oe - 1e-4 && t + len > os + 1e-4 {
                    t = oe;
                    bumped = true;
                }
            }
            if !bumped {
                break;
            }
        }
        t
    }

    /// The free stretch of timeline around a clip on its own tracks: where
    /// the clip before it ends and where the clip after it starts.
    fn free_span(&self, index: usize) -> (f64, f64) {
        let clip = &self.clips[index];
        let (has_video, has_audio) = (self.clip_has_video(clip), self.clip_has_audio(clip));
        let (start, end) = (clip.timeline_start, clip.timeline_end());
        let (mut from, mut to) = (0.0f64, f64::INFINITY);
        for other in &self.clips {
            if other.id == clip.id {
                continue;
            }
            let same_lane = (has_video && self.clip_has_video(other) && other.v_track == clip.v_track)
                || (has_audio && self.clip_has_audio(other) && other.a_track == clip.a_track);
            if !same_lane {
                continue;
            }
            if other.timeline_end() <= start + 1e-4 {
                from = from.max(other.timeline_end());
            }
            if other.timeline_start >= end - 1e-4 {
                to = to.min(other.timeline_start);
            }
        }
        (from, to)
    }

    fn append_clip(&mut self, source: usize) {
        let Some(info) = self.sources[source].info.clone() else {
            return;
        };
        let dirty = self.dirty;
        self.push_undo();
        self.dirty = dirty;
        let id = self.new_id();
        let v_track = self.target_v.min(self.video_tracks.len().saturating_sub(1));
        let a_track = self.target_a.min(self.audio_tracks.len().saturating_sub(1));
        let video_end = if info.has_video {
            self.track_end_v(v_track)
        } else {
            0.0
        };
        let audio_end = if info.has_audio {
            self.track_end_a(a_track)
        } else {
            0.0
        };
        let start_at = video_end.max(audio_end);
        self.clips.push(Clip {
            v_track,
            a_track,
            ..Clip::new(id, source, 0.0, info.duration, start_at)
        });
        self.selected = Some(id);
        self.fit_pending = true;
        if self.resolution == Resolution::Source && self.clips.len() == 1 {
            self.export_fps = (info.fps.round() as u32).clamp(24, 60);
        }
    }

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn total(&self) -> f64 {
        self.clips
            .iter()
            .map(Clip::timeline_end)
            .fold(0.0, f64::max)
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }

    /// Topmost visible video clip at sequence time `t`.
    fn locate(&self, t: f64) -> Option<(usize, f64)> {
        let total = self.total();
        let mut best: Option<(usize, usize, f64)> = None;
        for (i, clip) in self.clips.iter().enumerate() {
            if !self.track_video_visible(clip.v_track)
                || !clip.video_on
                || !self.clip_has_video(clip)
            {
                continue;
            }
            let ce = clip.timeline_end();
            let hit = (t >= clip.timeline_start && t < ce)
                || (total > 0.0 && (t - ce).abs() <= 1e-4 && (ce - total).abs() <= 1e-4);
            if hit {
                let offset = (t - clip.timeline_start)
                    .max(0.0)
                    .min((clip.len() - 1.0 / PREVIEW_FPS).max(0.0));
                let replace = best.is_none_or(|(_, best_v, _)| clip.v_track >= best_v);
                if replace {
                    best = Some((i, clip.v_track, clip.start + offset * clip.speed));
                }
            }
        }
        best.map(|(i, _, st)| (i, st))
    }

    fn has_hidden_clip_at(&self, t: f64) -> bool {
        self.locate(t).is_none()
            && self.clips.iter().any(|c| {
                t >= c.timeline_start
                    && t < c.timeline_end()
                    && !self.track_video_visible(c.v_track)
            })
    }

    fn snap_boundaries(&self, ignore_id: Option<u64>) -> Vec<f64> {
        let mut boundaries = Vec::with_capacity(self.clips.len() * 2 + 2);
        boundaries.push(0.0);
        if ignore_id.is_some() {
            boundaries.push(self.playhead);
        }
        for clip in &self.clips {
            if Some(clip.id) == ignore_id {
                continue;
            }
            boundaries.push(clip.timeline_start);
            boundaries.push(clip.timeline_end());
        }
        boundaries
    }

    fn snap_time(&self, t: f64, pps: f32, ignore_id: Option<u64>) -> f64 {
        if !self.snap_enabled {
            return t.max(0.0);
        }
        let threshold = (8.0 / pps) as f64;
        let mut best = t.max(0.0);
        let mut best_dist = threshold;
        for b in self.snap_boundaries(ignore_id) {
            let d = (t - b).abs();
            if d < best_dist {
                best_dist = d;
                best = b;
            }
        }
        best.max(0.0)
    }

    fn snap_clip_start(&self, desired_start: f64, len: f64, pps: f32, ignore_id: u64) -> f64 {
        if !self.snap_enabled {
            return desired_start.max(0.0);
        }
        let threshold = (8.0 / pps) as f64;
        let mut best = desired_start.max(0.0);
        let mut best_dist = threshold;
        for b in self.snap_boundaries(Some(ignore_id)) {
            let ds = (desired_start - b).abs();
            if ds < best_dist {
                best_dist = ds;
                best = b;
            }
            let de = (desired_start + len - b).abs();
            if de < best_dist && b >= len {
                best_dist = de;
                best = b - len;
            }
        }
        best.max(0.0)
    }

    fn push_undo(&mut self) {
        self.stop();
        self.undo.push(self.clips.clone());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.stop();
            self.redo.push(std::mem::replace(&mut self.clips, previous));
            self.after_edit();
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.stop();
            self.undo.push(std::mem::replace(&mut self.clips, next));
            self.after_edit();
        }
    }

    fn after_edit(&mut self) {
        self.dirty = true;
        self.ensure_track_bounds();
        if self.selected.is_some_and(|id| self.index_of(id).is_none()) {
            self.selected = None;
        }
        self.playhead = self.playhead.min(self.total());
        self.frame_key = None;
    }

    fn tracks_locked(&self) -> bool {
        self.is_video_track_locked(self.target_v) || self.is_audio_track_locked(self.target_a)
    }

    fn split_target_at(&self, timeline_time: f64) -> Option<(usize, f64)> {
        if let Some(sel) = self.selected.and_then(|id| self.index_of(id)) {
            let c = &self.clips[sel];
            if timeline_time > c.timeline_start && timeline_time < c.timeline_end() {
                return Some((sel, c.source_time(timeline_time)));
            }
        }
        let mut best: Option<(usize, usize, f64)> = None;
        for (i, c) in self.clips.iter().enumerate() {
            if timeline_time > c.timeline_start && timeline_time < c.timeline_end() {
                if best.is_none_or(|(_, bv, _)| c.v_track >= bv) {
                    best = Some((i, c.v_track, c.source_time(timeline_time)));
                }
            }
        }
        best.map(|(i, _, st)| (i, st))
    }

    fn split_at(&mut self, timeline_time: f64) {
        let Some((index, source_time)) = self.split_target_at(timeline_time) else {
            return;
        };
        let clip = self.clips[index].clone();
        if self.clip_locked(&clip) {
            self.notice = Some(format!(
                "Unlock V{} / A{} to split this clip.",
                clip.v_track + 1,
                clip.a_track + 1
            ));
            return;
        }
        if source_time - clip.start < MIN_CLIP || clip.end - source_time < MIN_CLIP {
            self.notice = Some("Cut point is too close to the clip edge.".into());
            return;
        }
        self.notice = None;
        self.push_undo();
        let id = self.new_id();
        let (left, right) = split_clip(&clip, source_time, id);
        self.clips[index] = left;
        self.clips.insert(index + 1, right);
        self.selected = Some(id);
        self.after_edit();
    }

    fn split(&mut self) {
        self.split_at(self.playhead);
    }

    fn delete_selected(&mut self) {
        let Some(index) = self.selected.and_then(|id| self.index_of(id)) else {
            return;
        };
        if self.clip_locked(&self.clips[index]) {
            self.notice = Some(format!(
                "Unlock V{} / A{} to delete this clip.",
                self.clips[index].v_track + 1,
                self.clips[index].a_track + 1
            ));
            return;
        }
        self.push_undo();
        self.clips.remove(index);
        self.selected = self
            .clips
            .get(index)
            .or_else(|| self.clips.last())
            .map(|c| c.id);
        self.after_edit();
        if self.clips.is_empty() {
            self.preview = None;
        }
    }

    fn run_clip_menu(&mut self, action: ClipMenu) {
        let Some(index) = self.selected.and_then(|id| self.index_of(id)) else {
            return;
        };
        let edit = |ed: &mut Self, f: &dyn Fn(&mut Clip)| {
            if ed.clip_locked(&ed.clips[index]) {
                ed.notice = Some("Unlock the clip's tracks to change it.".into());
                return;
            }
            ed.push_undo();
            let old_len = ed.clips[index].len();
            let old_end = ed.clips[index].timeline_end();
            f(&mut ed.clips[index]);
            let delta = ed.clips[index].len() - old_len;
            if delta.abs() > 1e-6 {
                let changed = ed.clips[index].clone();
                ed.ripple_tracks(&changed, old_end - 1e-6, delta, Some(changed.id));
            }
            ed.after_edit();
        };
        match action {
            ClipMenu::Split => self.split(),
            ClipMenu::Copy => self.copy_selected(),
            ClipMenu::Duplicate => self.duplicate_selected(),
            ClipMenu::Delete => self.delete_selected(),
            ClipMenu::RippleDelete => self.ripple_delete_selected(),
            ClipMenu::Speed(speed) => edit(self, &|c| c.speed = speed),
            ClipMenu::Transition(kind, at_end) => {
                self.apply_browser_item(index, browser::BrowserItem::Transition(kind), at_end)
            }
            ClipMenu::ClearTransitions => edit(self, &|c| {
                c.transition_in = None;
                c.transition_out = None;
            }),
            ClipMenu::EnhanceVoice => edit(self, &|c| c.afx.enhance_voice()),
            ClipMenu::RemovePauses => self.remove_pauses(),
            ClipMenu::ToggleMute => edit(self, &|c| c.muted = !c.muted),
            ClipMenu::TogglePicture => edit(self, &|c| c.video_on = !c.video_on),
            ClipMenu::ResetEffects => edit(self, &|c| {
                c.vfx = VideoFx::default();
                c.afx = AudioFx::default();
                c.speed = 1.0;
                c.transition_in = None;
                c.transition_out = None;
            }),
        }
    }

    /// Moves clips that start at or after `from` on the tracks of `of` by
    /// `delta` seconds: its video track if it has a picture, its audio track
    /// if it has sound.
    fn ripple_tracks(&mut self, of: &Clip, from: f64, delta: f64, except: Option<u64>) {
        let v_track = self.clip_has_video(of).then_some(of.v_track);
        let a_track = self.clip_has_audio(of).then_some(of.a_track);
        let parts: Vec<(bool, bool)> = self
            .clips
            .iter()
            .map(|c| (self.clip_has_video(c), self.clip_has_audio(c)))
            .collect();
        for (clip, (video, audio)) in self.clips.iter_mut().zip(parts) {
            if Some(clip.id) == except || clip.timeline_start < from {
                continue;
            }
            if (video && Some(clip.v_track) == v_track) || (audio && Some(clip.a_track) == a_track)
            {
                clip.timeline_start = (clip.timeline_start + delta).max(0.0);
            }
        }
    }

    /// Deletes the selected clip and closes the gap it leaves.
    fn ripple_delete_selected(&mut self) {
        let Some(index) = self.selected.and_then(|id| self.index_of(id)) else {
            return;
        };
        let clip = self.clips[index].clone();
        if self.clip_locked(&clip) {
            self.notice = Some(format!(
                "Unlock V{} / A{} to delete this clip.",
                clip.v_track + 1,
                clip.a_track + 1
            ));
            return;
        }
        self.push_undo();
        self.clips.remove(index);
        self.ripple_tracks(&clip, clip.timeline_end() - 1e-6, -clip.len(), None);
        self.selected = self
            .clips
            .iter()
            .filter(|c| c.v_track == clip.v_track && c.timeline_start >= clip.timeline_start - 1e-6)
            .min_by(|a, b| a.timeline_start.total_cmp(&b.timeline_start))
            .map(|c| c.id);
        self.after_edit();
    }

    /// Removes empty space on every track: each track's clips move left until
    /// they touch the previous clip.
    fn close_gaps(&mut self) {
        if self.clips.is_empty() {
            return;
        }
        self.push_undo();
        let mut order: Vec<usize> = (0..self.clips.len()).collect();
        order.sort_by(|&a, &b| {
            self.clips[a]
                .timeline_start
                .total_cmp(&self.clips[b].timeline_start)
        });
        let mut v_end = vec![0.0f64; self.video_tracks.len().max(1)];
        let mut a_end = vec![0.0f64; self.audio_tracks.len().max(1)];
        for index in order {
            let audio = self.clip_has_audio(&self.clips[index]);
            let video = self.clip_has_video(&self.clips[index]);
            if self.clip_locked(&self.clips[index]) {
                continue;
            }
            let clip = &mut self.clips[index];
            let v = clip.v_track.min(v_end.len() - 1);
            let a = clip.a_track.min(a_end.len() - 1);
            let earliest = match (video, audio) {
                (true, true) => v_end[v].max(a_end[a]),
                (true, false) => v_end[v],
                (false, _) => a_end[a],
            };
            clip.timeline_start = clip.timeline_start.min(earliest);
            if video {
                v_end[v] = clip.timeline_end();
            }
            if audio {
                a_end[a] = clip.timeline_end();
            }
        }
        self.after_edit();
    }

    fn duplicate_selected(&mut self) {
        let Some(index) = self.selected.and_then(|id| self.index_of(id)) else {
            return;
        };
        let orig = self.clips[index].clone();
        if self.clip_locked(&orig) {
            self.notice = Some(format!(
                "Unlock V{} / A{} to duplicate this clip.",
                orig.v_track + 1,
                orig.a_track + 1
            ));
            return;
        }
        let has_audio = self.clip_has_audio(&orig);
        let placed_start = self.non_overlapping_start(
            orig.v_track,
            orig.a_track,
            self.clip_has_video(&orig),
            has_audio,
            orig.timeline_end(),
            orig.len(),
            0,
        );
        self.push_undo();
        let id = self.new_id();
        let copy = Clip {
            id,
            timeline_start: placed_start,
            ..orig
        };
        self.clips.insert(index + 1, copy);
        self.selected = Some(id);
        self.after_edit();
    }

    fn seek(&mut self, t: f64) {
        let was_playing = self.playing.is_some();
        self.stop();
        self.playhead = t.clamp(0.0, self.total());
        if was_playing {
            self.play();
        }
    }

    // -----------------------------------------------------------------
    // Playback
    // -----------------------------------------------------------------

    fn play(&mut self) {
        if self.clips.is_empty() {
            return;
        }
        if self.playhead >= self.total() - 0.05 {
            self.playhead = 0.0;
        }
        let origin = self.playhead;
        let canvas = self.preview_canvas();
        let stream = self.start_stream(origin, canvas);
        let (audio, audio_end) = self.start_audio(origin);
        self.playing = Some(Playing {
            started: None,
            origin,
            stream,
            next: None,
            audio,
            audio_end,
        });
    }

    pub fn stop(&mut self) {
        if self.playing.take().is_some() {
            self.frame_key = None;
        }
    }

    fn toggle_play(&mut self) {
        if self.playing.is_some() {
            self.stop();
        } else {
            self.play();
        }
    }

    /// The sequence as the renderer sees it, at `fps`.
    fn render_timeline(&self, fps: u32) -> render::Timeline {
        let any_solo = self.audio_tracks.iter().any(|t| t.solo);
        let clips = self
            .clips
            .iter()
            .filter_map(|c| {
                let source = self.sources.get(c.source)?;
                let info = source.info.as_ref()?;
                let video = c.video_on && info.has_video && self.track_video_visible(c.v_track);
                let audible = self
                    .audio_tracks
                    .get(c.a_track)
                    .is_none_or(|t| t.active && (!any_solo || t.solo));
                let audio = c.audio_on && info.has_audio && !c.muted && audible;
                if !video && !audio {
                    return None;
                }
                Some(RenderClip {
                    path: source.path.clone(),
                    is_image: info.is_image,
                    source_size: (info.width, info.height),
                    source_duration: if info.is_image { 0.0 } else { info.duration },
                    has_audio: info.has_audio,
                    start: c.start,
                    end: c.end,
                    speed: c.speed,
                    timeline_start: c.timeline_start,
                    v_track: c.v_track,
                    video,
                    audio,
                    volume: c.volume,
                    vfx: c.vfx.clone(),
                    afx: c.afx.clone(),
                    transition_in: c.transition_in,
                    transition_out: c.transition_out,
                    screen: self.clip_screen(c).map(|fx| {
                        Arc::new(ScreenClip {
                            fx,
                            events: source.events.clone(),
                        })
                    }),
                })
            })
            .collect();
        render::Timeline {
            clips,
            size: self.project_size(),
            fps,
            fill: self.scale_mode == ScaleMode::Fill,
            captions: self.caption_overlay(),
        }
    }

    /// The clip whose Screen controls are showing and its chosen zoom,
    /// when the zoom stays on one place.
    fn zoom_focus_target(&self, ctx: &egui::Context) -> Option<(usize, usize)> {
        let index = if self.layout.simple {
            self.simple_target()?
        } else {
            if !inspector::screen_tab_open(ctx) {
                return None;
            }
            self.index_of(self.selected?)?
        };
        let zi = self.selected_zoom?;
        let fx = self.clip_screen(&self.clips[index])?;
        fx.zooms.get(zi).filter(|z| !z.follow)?;
        Some((index, zi))
    }

    /// Moves zoom `zi` of clip `index` to what was clicked at `n` (a share
    /// of the Program monitor's picture).
    fn set_zoom_focus(&mut self, index: usize, zi: usize, n: (f64, f64)) {
        let clip = &self.clips[index];
        let Some(mut fx) = self.clip_screen(clip) else {
            return;
        };
        let t = clip.source_time(self.playhead);
        let Some(z) = fx.zooms.get_mut(zi) else {
            return;
        };
        // The picture may be zoomed in already: look through the camera.
        let factor = screen::zoom_factor(std::slice::from_ref(z), t);
        let (cx, cy) = if factor > 1.001 { (z.x as f64, z.y as f64) } else { (0.5, 0.5) };
        z.x = (cx + (n.0 - 0.5) / factor).clamp(0.0, 1.0) as f32;
        z.y = (cy + (n.1 - 0.5) / factor).clamp(0.0, 1.0) as f32;
        self.push_undo();
        self.clips[index].screen = Some(fx);
        self.after_edit();
    }

    /// The screen effects of `clip`: its own once edited, otherwise its
    /// source's automatic ones.
    fn clip_screen(&self, clip: &Clip) -> Option<ScreenFx> {
        clip.screen
            .clone()
            .or_else(|| self.sources.get(clip.source)?.auto_screen.clone())
    }

    /// Program monitor frame size for the current playback quality.
    fn preview_canvas(&self) -> (u32, u32) {
        let (w, h) = self.project_size();
        let (fw, fh) = media::fit(w, h, PREVIEW_BOX.0, PREVIEW_BOX.1);
        let k = self.playback_quality.factor();
        let even = |v: u32| (((v as f64 * k).round() as u32) / 2 * 2).max(2);
        (even(fw), even(fh))
    }

    fn start_stream(&self, from: f64, canvas: (u32, u32)) -> Option<VideoStream> {
        let total = self.total();
        if from >= total - 1e-3 {
            return None;
        }
        let tl = self.render_timeline(PREVIEW_FPS as u32);
        let graph = render::build(
            &tl,
            Request {
                start: from,
                end: (from + STREAM_WINDOW).min(total),
                canvas,
                video: true,
                audio: false,
            },
        );
        VideoStream::start(&graph, from, canvas, self.ctx.clone())
    }

    fn start_audio(&self, from: f64) -> (Option<AudioPreview>, f64) {
        let end = (from + AUDIO_WINDOW).min(self.total());
        if self.preview_muted || !self.audio_preview || end - from < 0.05 {
            return (None, end);
        }
        let tl = self.render_timeline(PREVIEW_FPS as u32);
        if !tl.clips.iter().any(|c| c.audio) {
            return (None, end);
        }
        let graph = render::build(
            &tl,
            Request {
                start: from,
                end,
                canvas: (2, 2),
                video: false,
                audio: true,
            },
        );
        (AudioPreview::start(&graph), end)
    }

    fn set_preview(&mut self, ctx: &egui::Context, image: egui::ColorImage) {
        if self.inspector_tab == InspectorTab::Scopes {
            self.scope_frame = Some(image.clone());
            self.scope_gen += 1;
        }
        match &mut self.preview {
            Some(texture) if texture.size() == image.size => {
                texture.set(image, TextureOptions::LINEAR)
            }
            _ => {
                self.preview =
                    Some(ctx.load_texture("editor-preview", image, TextureOptions::LINEAR))
            }
        }
    }

    fn drive_playback(&mut self, ctx: &egui::Context) {
        let total = self.total();
        let Some(mut playing) = self.playing.take() else {
            if self.clips.is_empty() {
                self.preview = None;
                self.frame_key = None;
                return;
            }
            let frame = (self.playhead * PREVIEW_FPS).round() as i64;
            if self.frame_key != Some(frame) {
                self.frame_key = Some(frame);
                self.frame_gen += 1;
                let canvas = self.preview_canvas();
                let tl = self.render_timeline(PREVIEW_FPS as u32);
                // The last frame of the sequence is one frame before its end.
                let t = self.playhead.min((total - 1.0 / PREVIEW_FPS).max(0.0));
                let graph = render::build(
                    &tl,
                    Request {
                        start: t,
                        end: t + 1.0 / PREVIEW_FPS,
                        canvas,
                        video: true,
                        audio: false,
                    },
                );
                self.frames.request(FrameRequest {
                    graph,
                    size: canvas,
                    generation: self.frame_gen,
                });
            }
            if let Some((generation, image)) = self.frames.poll() {
                if generation == self.frame_gen || self.preview.is_none() {
                    self.set_preview(ctx, image);
                }
            }
            return;
        };

        // The clock starts with the first rendered frame.
        let Some(started) = playing.started else {
            if let Some(frame) = playing.stream.as_mut().and_then(VideoStream::first_frame) {
                self.set_preview(ctx, frame);
                playing.started = Some(Instant::now());
            } else if playing.stream.as_ref().is_none_or(|s| s.ended) {
                // Nothing could be rendered; stop instead of hanging.
                self.frame_key = None;
                return;
            }
            self.playing = Some(playing);
            ctx.request_repaint();
            return;
        };

        let t = playing.origin + started.elapsed().as_secs_f64();
        if t >= total {
            self.playhead = total;
            self.frame_key = None;
            return;
        }
        self.playhead = t;

        // Prefetch and hand over to the next window.
        if let Some(stream) = &playing.stream {
            if playing.next.is_none()
                && t > stream.end - STREAM_PREFETCH
                && stream.end < total - 1e-3
            {
                playing.next = self.start_stream(stream.end, self.preview_canvas());
            }
            if t >= stream.end {
                playing.stream = playing.next.take();
            }
        }
        if t >= playing.audio_end && playing.audio_end < total {
            let (audio, end) = self.start_audio(t);
            playing.audio = audio;
            playing.audio_end = end;
        }
        if let Some(frame) = playing.stream.as_mut().and_then(|s| s.frame_for(t)) {
            self.set_preview(ctx, frame);
        }
        self.playing = Some(playing);
        ctx.request_repaint();
    }

    // -----------------------------------------------------------------
    // Keyboard
    // -----------------------------------------------------------------

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || !matches!(self.export, ExportState::Closed) {
            return;
        }
        enum Input {
            Key(egui::Key),
            Copy,
            Cut,
            Paste,
        }
        let frame = 1.0 / PREVIEW_FPS;
        let (mods, inputs) = ctx.input(|i| {
            let inputs: Vec<Input> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => Some(Input::Key(*key)),
                    egui::Event::Copy => Some(Input::Copy),
                    egui::Event::Cut => Some(Input::Cut),
                    // Ctrl+V comes as an image when the clipboard holds one.
                    egui::Event::Paste(_) | egui::Event::PasteImage(_) => Some(Input::Paste),
                    _ => None,
                })
                .collect();
            (i.modifiers, inputs)
        });
        use egui::Key;
        for input in inputs {
            let key = match input {
                Input::Copy => {
                    self.copy_selected();
                    continue;
                }
                Input::Cut => {
                    self.copy_selected();
                    self.delete_selected();
                    continue;
                }
                Input::Paste => {
                    self.paste();
                    continue;
                }
                Input::Key(key) => key,
            };
            match key {
                Key::Space => self.toggle_play(),
                Key::K if mods.command => self.split(),
                Key::K => self.stop(),
                Key::J => {
                    self.seek(self.playhead - if self.playing.is_some() { 1.0 } else { 0.25 })
                }
                Key::L => {
                    if self.playing.is_none() {
                        self.play();
                    } else {
                        self.seek(self.playhead + 1.0);
                    }
                }
                Key::V if !mods.command => self.tool = TimelineTool::Select,
                Key::A if !mods.command => self.tool = TimelineTool::TrackSelect,
                Key::C if !mods.command => self.tool = TimelineTool::Razor,
                Key::S if !mods.command => self.split(),
                Key::M if mods.shift && mods.command => self.jump_marker(false),
                Key::M if mods.shift => self.jump_marker(true),
                Key::M if mods.command => {
                    self.stop();
                    self.export = ExportState::Settings;
                }
                Key::M => self.add_marker(),
                Key::I if !mods.command => self.set_in_point(),
                Key::O if !mods.command => self.set_out_point(),
                Key::X if mods.command && mods.shift => {
                    self.in_point = None;
                    self.out_point = None;
                }
                Key::Q if !mods.command => self.ripple_trim_to_playhead(true),
                Key::W if !mods.command => self.ripple_trim_to_playhead(false),
                Key::E if mods.command && mods.shift => self.export_frame(),
                Key::Delete | Key::Backspace if mods.shift => self.ripple_delete_selected(),
                Key::Delete | Key::Backspace => self.delete_selected(),
                Key::Z if mods.command && mods.shift => self.redo(),
                Key::Z if mods.command => self.undo(),
                Key::Y if mods.command => self.redo(),
                Key::D if mods.command => self.duplicate_selected(),
                Key::S if mods.command => {
                    self.save_project(mods.shift);
                }
                Key::O if mods.command => self.requests.push(EditorEvent::OpenProject),
                Key::N if mods.command => self.requests.push(EditorEvent::NewProject),
                Key::ArrowLeft => {
                    let step = if mods.shift { 1.0 } else { frame };
                    self.seek(self.playhead - step);
                }
                Key::ArrowRight => {
                    let step = if mods.shift { 1.0 } else { frame };
                    self.seek(self.playhead + step);
                }
                Key::ArrowUp => self.jump_edit(false),
                Key::ArrowDown => self.jump_edit(true),
                Key::Home => self.seek(0.0),
                Key::End => self.seek(self.total()),
                Key::Plus | Key::Equals => self.zoom_by(1.25),
                Key::Minus => self.zoom_by(0.8),
                Key::Backslash => self.fit_pending = true,
                _ => {}
            }
        }
    }

    /// Edit points: clip starts and ends, plus markers.
    fn edit_points(&self) -> Vec<f64> {
        let mut points: Vec<f64> = self
            .clips
            .iter()
            .flat_map(|c| [c.timeline_start, c.timeline_end()])
            .collect();
        points.push(0.0);
        points.sort_by(|a, b| a.total_cmp(b));
        points.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        points
    }

    fn jump_edit(&mut self, forward: bool) {
        let t = self.playhead;
        let points = self.edit_points();
        let target = if forward {
            points.into_iter().find(|p| *p > t + 1e-3)
        } else {
            points.into_iter().rev().find(|p| *p < t - 1e-3)
        };
        if let Some(target) = target {
            self.seek(target);
        }
    }

    fn jump_marker(&mut self, forward: bool) {
        let t = self.playhead;
        let target = if forward {
            self.markers.iter().map(|m| m.t).find(|m| *m > t + 1e-3)
        } else {
            self.markers
                .iter()
                .rev()
                .map(|m| m.t)
                .find(|m| *m < t - 1e-3)
        };
        if let Some(target) = target {
            self.seek(target);
        }
    }

    fn copy_selected(&mut self) {
        if let Some(index) = self.selected.and_then(|id| self.index_of(id)) {
            self.clipboard = Some(self.clips[index].clone());
            // Ctrl+V reaches the editor only when the system clipboard holds
            // something, so the clip's name goes there too.
            let name = self.sources[self.clips[index].source].name.clone();
            self.ctx.copy_text(name);
        }
    }

    /// Pastes the copied clip at the playhead on the targeted tracks.
    fn paste(&mut self) {
        let Some(mut clip) = self.clipboard.clone() else {
            return;
        };
        if clip.source >= self.sources.len() {
            return;
        }
        clip.v_track = self.target_v.min(self.video_tracks.len().saturating_sub(1));
        clip.a_track = self.target_a.min(self.audio_tracks.len().saturating_sub(1));
        if self.clip_locked(&clip) {
            self.notice = Some("Unlock the target tracks to paste.".into());
            return;
        }
        let has_audio = self.clip_has_audio(&clip);
        clip.timeline_start = self.non_overlapping_start(
            clip.v_track,
            clip.a_track,
            self.clip_has_video(&clip),
            has_audio,
            self.playhead,
            clip.len(),
            0,
        );
        self.push_undo();
        clip.id = self.new_id();
        self.selected = Some(clip.id);
        self.playhead = clip.timeline_end();
        self.clips.push(clip);
        self.after_edit();
    }

    /// Q / W: trims the start (or end) of the clip under the playhead to the
    /// playhead and closes the gap.
    fn ripple_trim_to_playhead(&mut self, start: bool) {
        let t = self.playhead;
        let Some(index) = self
            .selected
            .and_then(|id| self.index_of(id))
            .filter(|&i| {
                let c = &self.clips[i];
                t > c.timeline_start + MIN_CLIP && t < c.timeline_end() - MIN_CLIP
            })
            .or_else(|| self.split_target_at(t).map(|(i, _)| i))
        else {
            return;
        };
        let clip = self.clips[index].clone();
        if self.clip_locked(&clip)
            || t <= clip.timeline_start + MIN_CLIP
            || t >= clip.timeline_end() - MIN_CLIP
        {
            return;
        }
        self.push_undo();
        let source_t = clip.source_time(t);
        if start {
            let removed = t - clip.timeline_start;
            self.clips[index].start = source_t;
            for anim in self.clips[index].vfx.anims_mut() {
                anim.shift_keys(removed as f32);
            }
            self.ripple_tracks(&clip, clip.timeline_start + 1e-6, -removed, None);
            self.clips[index].timeline_start = clip.timeline_start;
            self.playhead = clip.timeline_start;
        } else {
            let removed = clip.timeline_end() - t;
            self.clips[index].end = source_t;
            self.ripple_tracks(&clip, clip.timeline_end() - 1e-6, -removed, None);
            self.playhead = t;
        }
        self.after_edit();
    }

    fn set_in_point(&mut self) {
        let t = self.playhead.clamp(0.0, self.total());
        self.in_point = Some(t);
        if self.out_point.is_some_and(|o| o <= t) {
            self.out_point = None;
        }
    }

    fn set_out_point(&mut self) {
        let t = self.playhead.clamp(0.0, self.total());
        self.out_point = Some(t);
        if self.in_point.is_some_and(|i| i >= t) {
            self.in_point = None;
        }
    }

    fn add_marker(&mut self) {
        let t = self.playhead.clamp(0.0, self.total().max(0.0));
        if !self.markers.iter().any(|m| (m.t - t).abs() < 0.05) {
            self.markers.push(Marker {
                t,
                name: format!("Marker {}", self.markers.len() + 1),
                color: MarkerColor::Green,
                duration: 0.0,
                notes: String::new(),
            });
            self.markers.sort_by(|a, b| a.t.total_cmp(&b.t));
            self.dirty = true;
        }
    }

    fn zoom_by(&mut self, factor: f32) {
        self.pps = (self.pps * factor).clamp(2.0, 600.0);
    }

    // -----------------------------------------------------------------
    // The docked workspace: media, Program monitor, Inspector, timeline
    // -----------------------------------------------------------------

    /// Applies `SCRODER_UI_SNAPSHOT_EDITOR` once the media has loaded
    /// (debug builds, for interface snapshots).
    fn apply_snapshot_setup(&mut self) {
        if self.snapshot_setup_done
            || self
                .sources
                .iter()
                .any(|s| s.info.is_none() && s.error.is_none())
        {
            return;
        }
        self.snapshot_setup_done = true;
        let Some(setup) = crate::snapshot::editor_setup() else {
            return;
        };
        if let Some(n) = setup.select {
            self.selected = self.clips.get(n.saturating_sub(1)).map(|c| c.id);
        }
        if let Some(t) = setup.playhead {
            self.playhead = t.clamp(0.0, self.total());
            self.frame_key = None;
        }
        match setup.tab.as_deref() {
            Some("source") => self.inspector_tab = InspectorTab::Source,
            Some("scopes") => self.inspector_tab = InspectorTab::Scopes,
            Some("sequence") => self.inspector_tab = InspectorTab::Sequence,
            Some("export") => self.export = ExportState::Settings,
            Some("effects") => self.project_tab = ProjectTab::Effects,
            Some("markers") => self.project_tab = ProjectTab::Markers,
            Some("captions") => self.project_tab = ProjectTab::Captions,
            _ => {}
        }
        if setup.play {
            self.play();
        }
    }

    pub fn ui(&mut self, root: &mut egui::Ui) -> Vec<EditorEvent> {
        let ctx = root.ctx().clone();
        self.receive_loaded(&ctx);
        self.refresh_generated();
        self.update_captions();
        self.apply_snapshot_setup();
        let mut events = std::mem::take(&mut self.requests);
        self.poll_export(&mut events);
        let p = pal();

        if !self.tools_ok {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(40)))
                .show(root, |ui| self.setup_view(ui));
            return events;
        }

        let format = self.sequence_format();
        self.handle_keys(&ctx);
        self.drive_playback(&ctx);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(Margin::same(PANEL_GAP as i8)),
            )
            .show(root, |ui| {
                let area = ui.max_rect();
                self.workspace(ui, area);
            });

        self.export_dialog(&ctx);
        self.recovery_dialog(&ctx);
        if self.sequence_format() != format {
            self.sequence_format_changed();
            ctx.request_repaint();
        }
        self.autosave(&ctx);
        events
    }

    /// The sequence's shape, framing, size and frame rate, which the
    /// Program monitor, the Sequence tab, the export dialog and Simple mode
    /// all offer and the project keeps.
    fn sequence_format(&self) -> (AspectRatio, ScaleMode, Resolution, u32) {
        (
            self.aspect_ratio,
            self.scale_mode,
            self.resolution,
            self.export_fps,
        )
    }

    /// The picture is framed anew (playback goes on in the new frame), and
    /// the project has changed.
    fn sequence_format_changed(&mut self) {
        self.frame_key = None;
        self.dirty = true;
        if self.playing.is_some() {
            let t = self.playhead;
            self.seek(t);
        }
    }

    fn setup_view(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        ui.vertical_centered(|ui| {
            ui.set_max_width(480.0);
            ui.add_space(32.0);
            egui::Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(Align::Min), |ui| {
                        ui.label(
                            RichText::new("FFmpeg required for Editor")
                                .size(15.0)
                                .family(theme::bold())
                                .color(p.text),
                        );
                        ui.add_space(6.0);
                        let missing = crate::backend::ffmpeg_missing();
                        ui.add(
                            egui::Label::new(
                                RichText::new(&missing.detail).size(12.5).color(p.text_soft),
                            )
                            .halign(Align::Min)
                            .wrap(),
                        );
                        if let Some(command) = &missing.install_command {
                            ui.add_space(8.0);
                            command_box(ui, command);
                        }
                        ui.add_space(12.0);
                        if wide_button(
                            ui,
                            Some(Icon::Refresh),
                            "Check again",
                            ButtonKind::Primary,
                            34.0,
                        )
                        .clicked()
                        {
                            self.tools_ok = crate::tools::ffmpeg().is_some()
                                && crate::tools::ffprobe().is_some();
                            self.audio_preview = AudioPreview::available();
                            if !self.tools_ok {
                                self.notice = Some(
                                    "FFmpeg still wasn't found. You may need to restart Scroder."
                                        .into(),
                                );
                            }
                        }
                        if let Some(notice) = &self.notice {
                            ui.add_space(6.0);
                            info_note(ui, Icon::Info, notice, p.caution);
                        }
                    });
                });
        });
    }

    // -----------------------------------------------------------------
    // Panel 1: Project (Media Bin)
    // -----------------------------------------------------------------

    fn project_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let ctx = ui.ctx().clone();
        let mut new_item: Option<Generated> = None;
        const TABS: [(ProjectTab, &str); 4] = [
            (ProjectTab::Project, "Media"),
            (ProjectTab::Effects, "Effects"),
            (ProjectTab::Captions, "Captions"),
            (ProjectTab::Markers, "Markers"),
        ];
        egui::Frame::new()
            .inner_margin(Margin { left: 2, right: 6, top: 3, bottom: 0 })
            .show(ui, |ui| {
                ui.set_height(kit::PANEL_HEAD - 3.0);
                let mut current = TABS
                    .iter()
                    .position(|(tab, _)| *tab == self.project_tab)
                    .unwrap_or(usize::MAX);
                let labels = TABS.map(|(_, label)| label);
                if kit::tab_strip(ui, "media-tabs", &mut current, &labels) {
                    self.project_tab = TABS[current].0;
                }
            });
        if self.project_tab == ProjectTab::Effects {
            egui::Frame::new()
                .inner_margin(Margin::same(8))
                .show(ui, |ui| self.effects_browser(ui));
            return;
        }
        if self.project_tab == ProjectTab::Markers {
            egui::Frame::new()
                .inner_margin(Margin::same(8))
                .show(ui, |ui| self.markers_list(ui));
            return;
        }
        if self.project_tab == ProjectTab::Captions {
            egui::Frame::new()
                .inner_margin(Margin::same(8))
                .show(ui, |ui| self.captions_panel(ui));
            return;
        }
        if self.project_tab == ProjectTab::Shortcuts {
            egui::ScrollArea::vertical()
                .id_salt("project_shortcuts_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| self.shortcuts_table(ui));
                });
            return;
        }

        // The media list: the project and its count, a search field, columns, and a footer.
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let inner = full.shrink2(vec2(8.0, 0.0));
        const FOOTER_H: f32 = 30.0;
        let list_rect = Rect::from_min_max(inner.min, pos2(inner.right(), inner.bottom() - FOOTER_H));
        let footer = Rect::from_min_max(pos2(inner.left(), list_rect.bottom()), inner.max);
        let mut list_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(list_rect)
                .layout(egui::Layout::top_down(Align::Min)),
        );
        let ui = &mut list_ui;

        ui.horizontal(|ui| {
            ui.set_height(22.0);
            ui.label(RichText::new(self.project_name()).size(theme::TEXT_SMALL).color(p.text_soft));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let n = self.sources.len();
                ui.label(
                    RichText::new(if n == 1 { "1 item".to_string() } else { format!("{n} items") })
                        .size(theme::TEXT_SMALL)
                        .color(p.muted),
                );
            });
        });
        // Search.
        let (search_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        ui.painter().rect_filled(search_rect, CornerRadius::same(theme::RADIUS), p.input_bg);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(search_rect.left() + 12.0, search_rect.center().y), Vec2::splat(12.0)),
            Icon::Search,
            p.muted,
        );
        let edit_rect = Rect::from_min_max(pos2(search_rect.left() + 24.0, search_rect.top()), search_rect.max);
        ui.put(
            edit_rect,
            egui::TextEdit::singleline(&mut self.media_search)
                .hint_text("Search")
                .frame(egui::Frame::NONE)
                .font(FontId::proportional(theme::TEXT_BODY))
                .align(Align2::LEFT_CENTER),
        );
        ui.add_space(4.0);

        if self.sources.is_empty() {
            if drop_zone(ui) {
                self.import_dialog(&ctx);
            }
        } else {
            // Columns: the name takes what the others leave; they drop out
            // of a narrow panel, the frame rate first.
            let width = ui.available_width();
            let show_rate = width > 300.0;
            let show_len = width > 200.0;
            let len_w = 80.0;
            let rate_w = 62.0;
            let name_w = width - if show_len { len_w } else { 0.0 } - if show_rate { rate_w } else { 0.0 };
            let (head, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
            let col = |x: f32, text: &str| {
                ui.painter().text(
                    pos2(x, head.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(theme::TEXT_SMALL),
                    p.muted,
                );
            };
            col(head.left() + 22.0, "Name");
            if show_rate {
                col(head.left() + name_w + 4.0, "Frame Rate");
            }
            if show_len {
                col(head.right() - len_w + 4.0, "Duration");
            }
            ui.painter().line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0, p.border));

            let needle = self.media_search.trim().to_lowercase();
            let mut add = None;
            let mut select_src = None;
            egui::ScrollArea::vertical()
                .id_salt("media_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (index, source) in self.sources.iter().enumerate() {
                        if !needle.is_empty() && !source.name.to_lowercase().contains(&needle) {
                            continue;
                        }
                        let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                        let active = self.preview_source == Some(index);
                        if active {
                            ui.painter().rect_filled(row, CornerRadius::ZERO, Color32::from_gray(0x33));
                        } else if resp.hovered() {
                            ui.painter().rect_filled(row, CornerRadius::ZERO, p.surface_hover);
                        }
                        let (label, icon) = match &source.info {
                            Some(info) if !info.has_video => (p.clip_audio, Icon::Speaker),
                            Some(info) if info.is_image => (p.clip_image_head, Icon::Image),
                            _ => (p.clip_video, Icon::Film),
                        };
                        ui.painter().rect_filled(
                            Rect::from_center_size(pos2(row.left() + 5.0, row.center().y), vec2(4.0, 14.0)),
                            CornerRadius::same(1),
                            label,
                        );
                        icons::paint(
                            ui.painter(),
                            Rect::from_center_size(pos2(row.left() + 16.0, row.center().y), Vec2::splat(13.0)),
                            icon,
                            p.muted,
                        );
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            source.name.clone(),
                            FontId::proportional(theme::TEXT_BODY),
                            if source.error.is_some() { p.danger_text } else { p.text },
                        );
                        job.wrap = egui::text::TextWrapping::truncate_at_width((name_w - 28.0).max(20.0));
                        let galley = ui.painter().layout_job(job);
                        ui.painter()
                            .galley(pos2(row.left() + 26.0, row.center().y - galley.size().y / 2.0), galley, p.text);
                        let cell = |x: f32, text: String| {
                            ui.painter().text(
                                pos2(x, row.center().y),
                                Align2::LEFT_CENTER,
                                text,
                                FontId::new(theme::TEXT_SMALL, egui::FontFamily::Monospace),
                                p.text_soft,
                            );
                        };
                        match (&source.info, &source.error) {
                            (Some(info), _) => {
                                if show_rate && info.has_video && !info.is_image {
                                    cell(row.left() + name_w + 4.0, format!("{:.0} fps", info.fps));
                                }
                                if show_len {
                                    cell(row.right() - len_w + 4.0, fmt_timecode(info.duration));
                                }
                            }
                            (None, Some(_)) => {
                                if show_len {
                                    cell(row.right() - len_w + 4.0, "Unsupported".into());
                                }
                            }
                            _ => {
                                if show_len {
                                    cell(row.right() - len_w + 4.0, "Analyzing…".into());
                                }
                            }
                        }
                        if resp.clicked() {
                            select_src = Some(index);
                        }
                        if resp.double_clicked() && source.info.is_some() {
                            add = Some(index);
                        }
                        let ready = source.info.is_some();
                        resp.context_menu(|ui| {
                            if ui.add_enabled(ready, egui::Button::new("Append to Sequence")).clicked() {
                                add = Some(index);
                            }
                            if ui.button("Open in Source").clicked() {
                                select_src = Some(index);
                            }
                        });
                        if let Some(err) = &source.error {
                            resp.on_hover_text(err);
                        } else {
                            resp.on_hover_text(format!(
                                "{}\nClick to open in Source · Double-click to append to the sequence",
                                source.path.display()
                            ));
                        }
                    }
                });
            if let Some(index) = select_src {
                self.preview_source = Some(index);
                self.inspector_tab = InspectorTab::Source;
            }
            if let Some(index) = add {
                self.append_clip(index);
            }
        }

        // Footer: import and new items, at the right.
        ui.painter().line_segment([footer.left_top(), footer.right_top()], Stroke::new(1.0, p.border_soft));
        let mut foot = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(footer)
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        foot.spacing_mut().item_spacing.x = 2.0;
        let new = kit::icon_button(&mut foot, Icon::Plus, "New Item: a title or a color matte", false);
        egui::Popup::menu(&new).show(|ui| {
            ui.label(RichText::new("Titles").size(theme::TEXT_SMALL).color(p.muted_dim));
            for template in title::Template::ALL {
                if ui.button(template.label()).clicked() {
                    new_item = Some(Generated::Title(template.spec()));
                }
            }
            ui.separator();
            if ui.button("Color Matte").clicked() {
                new_item = Some(Generated::Color([20, 24, 32]));
            }
        });
        if kit::icon_button(&mut foot, Icon::Import, "Import Media", false).clicked() {
            self.import_dialog(&ctx);
        }
        if let Some(item) = new_item {
            self.add_generated(item);
        }
    }

    // -----------------------------------------------------------------
    // Panel 2: Program Monitor + Transport
    // -----------------------------------------------------------------

    /// The Program monitor: its title, the
    /// picture, a row with the time, the framing and quality and the length,
    /// a scrub bar with In, Out and the markers, and the transport.
    fn program_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let total = self.total();
        let full = ui.max_rect();
        ui.allocate_rect(full, Sense::hover());
        let head = Rect::from_min_size(full.min, vec2(full.width(), kit::PANEL_HEAD));
        let menu = kit::panel_heading(ui, head, "Program");
        egui::Popup::menu(&menu).show(|ui| {
            self.frame_menu(ui);
            ui.separator();
            self.quality_menu(ui);
        });

        let body = Rect::from_min_max(
            pos2(full.left() + 8.0, head.bottom()),
            pos2(full.right() - 8.0, full.bottom() - 4.0),
        );
        const INFO_H: f32 = 26.0;
        const SCRUB_H: f32 = 18.0;
        const TRANSPORT_H: f32 = 30.0;
        let stage_rect = Rect::from_min_max(
            body.min,
            pos2(
                body.right(),
                (body.bottom() - INFO_H - SCRUB_H - TRANSPORT_H).max(body.top() + 80.0),
            ),
        );
        let info_rect = Rect::from_min_size(stage_rect.left_bottom(), vec2(body.width(), INFO_H));
        let scrub_rect = Rect::from_min_size(info_rect.left_bottom(), vec2(body.width(), SCRUB_H));
        let transport_rect =
            Rect::from_min_max(scrub_rect.left_bottom(), pos2(body.right(), body.bottom()));

        let stage_resp = ui.interact(stage_rect, ui.scope_id().with("program-stage"), Sense::click());

        // Ratio-locked sequence canvas centered in the stage, so resizing the
        // panels scales the picture while keeping its exact shape.
        let (pw, ph) = self.project_size();
        let canvas_size = fit_size(vec2(pw as f32, ph as f32), stage_rect.size().max(vec2(32.0, 32.0)));
        let canvas_rect = Rect::from_center_size(stage_rect.center(), canvas_size);
        ui.painter().rect_filled(canvas_rect, CornerRadius::ZERO, Color32::BLACK);

        if self.clips.is_empty() {
            let mut import = false;
            let inner = Rect::from_center_size(stage_rect.center(), vec2(320.0, 120.0));
            let mut empty_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(egui::Layout::top_down(Align::Center)),
            );
            empty_ui.label(
                RichText::new("No sequence loaded")
                    .size(theme::TEXT_TITLE)
                    .family(theme::bold())
                    .color(p.text_soft),
            );
            empty_ui.add_space(4.0);
            empty_ui.label(
                RichText::new("Drop videos or images here, click the Project panel, or import media.")
                    .size(theme::TEXT_SMALL)
                    .color(p.muted),
            );
            empty_ui.add_space(10.0);
            if button_sized(&mut empty_ui, Some(Icon::Import), "Import Media", ButtonKind::Primary, 130.0, 28.0)
                .clicked()
            {
                import = true;
            }
            if import {
                self.import_dialog(ui.ctx());
            }
        } else if self.has_hidden_clip_at(self.playhead) {
            ui.painter().text(
                canvas_rect.center(),
                Align2::CENTER_CENTER,
                "Track Output Hidden (Toggle Eye in Timeline)",
                FontId::proportional(12.0),
                p.muted_dim,
            );
        } else if let Some(texture) = &self.preview {
            let tex_size = texture.size_vec2().max(vec2(1.0, 1.0));
            let draw_size = match self.scale_mode {
                ScaleMode::Fit => fit_size(tex_size, canvas_rect.size()),
                ScaleMode::Fill => {
                    let scale = (canvas_rect.width() / tex_size.x).max(canvas_rect.height() / tex_size.y);
                    tex_size * scale
                }
            };
            ui.painter().with_clip_rect(canvas_rect).image(
                texture.id(),
                Rect::from_center_size(canvas_rect.center(), draw_size),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else if self.locate(self.playhead).is_some() {
            let spin_rect = Rect::from_center_size(canvas_rect.center(), Vec2::splat(24.0));
            let mut spin_ui = ui.new_child(egui::UiBuilder::new().max_rect(spin_rect));
            spin_ui.add(crate::theme::spinner(24.0, p.accent_hi));
        }
        // With a zoom chosen in the Screen tab, a click on the picture puts
        // the zoom there; otherwise it plays and pauses.
        let focusing = self.zoom_focus_target(ui.ctx());
        if focusing.is_some() && stage_resp.hovered() && self.playing.is_none() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        if stage_resp.clicked() && !self.clips.is_empty() {
            match (focusing, stage_resp.interact_pointer_pos()) {
                (Some((index, zi)), Some(pos)) if self.playing.is_none() => {
                    let n = (pos - canvas_rect.min) / canvas_rect.size();
                    self.set_zoom_focus(index, zi, (n.x as f64, n.y as f64));
                }
                _ => self.toggle_play(),
            }
        }

        let enabled = !self.clips.is_empty();
        self.monitor_info(ui, info_rect, enabled, total);
        self.monitor_scrub(ui, scrub_rect, enabled, total);
        self.transport(ui, transport_rect, enabled, total);
    }

    fn quality_menu(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Playback quality").size(theme::TEXT_SMALL).color(pal().muted));
        for q in PlaybackQuality::ALL {
            if ui.radio(self.playback_quality == q, q.label()).clicked() && q != self.playback_quality {
                self.playback_quality = q;
                self.frame_key = None;
                if self.playing.is_some() {
                    let t = self.playhead;
                    self.seek(t);
                }
            }
        }
    }

    fn frame_menu(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        ui.label(RichText::new("Frame shape").size(theme::TEXT_SMALL).color(p.muted));
        for ratio in AspectRatio::ALL {
            if ui.radio(self.aspect_ratio == ratio, ratio.label()).clicked() {
                self.aspect_ratio = ratio;
            }
        }
        ui.separator();
        ui.label(RichText::new("Clips").size(theme::TEXT_SMALL).color(p.muted));
        for mode in ScaleMode::ALL {
            if ui.radio(self.scale_mode == mode, mode.label()).clicked() {
                self.scale_mode = mode;
            }
        }
    }

    /// The row under the picture: the time in blue and the framing on the
    /// left, the playback quality, the sound and the sequence's length on
    /// the right.
    fn monitor_info(&mut self, ui: &mut egui::Ui, row: Rect, enabled: bool, total: f64) {
        let p = pal();
        let time = ui.painter().layout_no_wrap(
            fmt_timecode(self.playhead),
            FontId::new(theme::TEXT_TITLE, egui::FontFamily::Monospace),
            if enabled { p.timecode } else { p.muted_dim },
        );
        let time_w = time.size().x;
        ui.painter()
            .galley(pos2(row.left() + 2.0, row.center().y - time.size().y / 2.0), time, p.timecode);

        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(pos2(row.left() + time_w + 16.0, row.top()), row.max))
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        left.add_enabled_ui(enabled, |ui| {
            let fit = if self.scale_mode == ScaleMode::Fit { "Fit" } else { "Fill" };
            let frame = kit::dropdown_button(
                ui,
                &format!("{fit} · {}", self.aspect_ratio.short()),
                "Frame shape, and whether clips fit inside it or fill it",
            );
            egui::Popup::menu(&frame).show(|ui| self.frame_menu(ui));
        });

        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        right.spacing_mut().item_spacing.x = theme::GAP;
        let length = right.painter().layout_no_wrap(
            fmt_timecode(total),
            FontId::new(theme::TEXT_TITLE, egui::FontFamily::Monospace),
            p.text,
        );
        let (rect, _) = right.allocate_exact_size(length.size() + vec2(2.0, 0.0), Sense::hover());
        right.painter().galley(rect.min, length, if enabled { p.text } else { p.muted_dim });
        if row.width() < 420.0 {
            return;
        }
        right.add_space(6.0);
        right.add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().item_spacing.x = theme::GAP;
            let (icon, tip) = if self.preview_muted {
                (Icon::Mute, "Unmute preview sound")
            } else {
                (Icon::Speaker, "Mute preview sound")
            };
            if self.audio_preview {
                if kit::icon_button(ui, icon, tip, false).clicked() {
                    self.preview_muted = !self.preview_muted;
                    if self.playing.is_some() {
                        let t = self.playhead;
                        self.seek(t);
                    }
                }
            } else {
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(theme::CONTROL_H), Sense::hover());
                icons::paint(ui.painter(), rect.shrink(5.0), Icon::Mute, p.muted_dim);
                resp.on_hover_text("Previewing sound needs ffplay. Exports still include sound.");
            }
            let quality = kit::dropdown_button(
                ui,
                self.playback_quality.label(),
                "Playback quality: lower is smoother on slow computers",
            );
            egui::Popup::menu(&quality).show(|ui| self.quality_menu(ui));
        });
    }

    /// The monitor's scrub bar: the sequence's length with its markers, the
    /// In to Out range shaded and the playhead; press or drag to move it.
    fn monitor_scrub(&mut self, ui: &mut egui::Ui, row: Rect, enabled: bool, total: f64) {
        let p = pal();
        let bar = Rect::from_min_max(pos2(row.left() + 6.0, row.top() + 2.0), pos2(row.right() - 6.0, row.bottom() - 2.0));
        let response = ui.interact(bar, ui.scope_id().with("monitor-scrub"), Sense::click_and_drag());
        if !enabled || total <= 0.0 {
            ui.painter().line_segment(
                [pos2(bar.left(), bar.bottom() - 3.0), pos2(bar.right(), bar.bottom() - 3.0)],
                Stroke::new(1.0, p.border),
            );
            return;
        }
        let x_of = |t: f64| bar.left() + (t / total).clamp(0.0, 1.0) as f32 * bar.width();
        if let Some(pos) = response.interact_pointer_pos() {
            let t = ((pos.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64 * total;
            if self.playing.is_some() && response.drag_started() {
                self.stop();
            }
            self.seek(t);
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let painter = ui.painter();
        let base = bar.bottom() - 3.0;
        // Ticks along the bottom edge.
        let ticks = ((bar.width() / 12.0) as usize).max(1);
        for i in 0..=ticks {
            let x = bar.left() + bar.width() * i as f32 / ticks as f32;
            let h = if i % 5 == 0 { 5.0 } else { 3.0 };
            painter.line_segment([pos2(x, base - h), pos2(x, base)], Stroke::new(1.0, p.border_hi));
        }
        painter.line_segment([pos2(bar.left(), base), pos2(bar.right(), base)], Stroke::new(1.0, p.border_hi));
        // The In to Out range.
        if self.in_point.is_some() || self.out_point.is_some() {
            let a = x_of(self.in_point.unwrap_or(0.0));
            let b = x_of(self.out_point.unwrap_or(total));
            painter.rect_filled(
                Rect::from_min_max(pos2(a, base - 6.0), pos2(b, base)),
                CornerRadius::ZERO,
                Color32::from_gray(0x5C),
            );
        }
        for m in &self.markers {
            let x = x_of(m.t);
            let top = bar.top() + 1.0;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    pos2(x - 3.5, top),
                    pos2(x + 3.5, top),
                    pos2(x + 3.5, top + 5.0),
                    pos2(x, top + 8.0),
                    pos2(x - 3.5, top + 5.0),
                ],
                m.color.color(),
                Stroke::NONE,
            ));
        }
        // The playhead: a blue tab over a line to the base.
        let x = x_of(self.playhead);
        painter.line_segment([pos2(x, bar.top() + 6.0), pos2(x, base)], Stroke::new(1.0, p.playhead));
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(x - 5.0, bar.top() + 2.0),
                pos2(x + 5.0, bar.top() + 2.0),
                pos2(x + 5.0, bar.top() + 7.0),
                pos2(x, bar.top() + 11.0),
                pos2(x - 5.0, bar.top() + 7.0),
            ],
            p.playhead,
            Stroke::NONE,
        ));
    }

    /// The transport under the scrub bar, centred: marker, In and Out, go to
    /// In, step, play, step, go to Out and export frame, all plain glyphs.
    fn transport(&mut self, ui: &mut egui::Ui, row: Rect, enabled: bool, total: f64) {
        let compact = row.width() < 420.0;
        let count = if compact { 5.0 } else { 9.0 };
        let w = count * theme::CONTROL_H + (count - 1.0) * 2.0;
        let controls = Rect::from_center_size(row.center(), vec2(w.min(row.width()), theme::CONTROL_H));
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(controls)
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_enabled_ui(enabled, |ui| {
            if !compact {
                if kit::icon_button(ui, Icon::Marker, "Add Marker (M)", false).clicked() {
                    self.add_marker();
                }
                if kit::icon_button(ui, Icon::MarkIn, "Mark In (I)", false).clicked() {
                    self.set_in_point();
                }
                if kit::icon_button(ui, Icon::MarkOut, "Mark Out (O)", false).clicked() {
                    self.set_out_point();
                }
            }
            if kit::icon_button(ui, Icon::SkipStart, "Go to In, or the start (Home)", false).clicked() {
                let t = self.in_point.filter(|&i| i < self.playhead).unwrap_or(0.0);
                self.seek(t);
            }
            if kit::icon_button(ui, Icon::StepBack, "Step Back 1 Frame (←)", false).clicked() {
                self.seek(self.playhead - 1.0 / PREVIEW_FPS);
            }
            let playing = self.playing.is_some();
            let tip = if playing { "Pause (Space / K)" } else { "Play (Space / L)" };
            if kit::icon_button(ui, if playing { Icon::Pause } else { Icon::Play }, tip, false).clicked() {
                self.toggle_play();
            }
            if kit::icon_button(ui, Icon::StepForward, "Step Forward 1 Frame (→)", false).clicked() {
                self.seek(self.playhead + 1.0 / PREVIEW_FPS);
            }
            if kit::icon_button(ui, Icon::SkipEnd, "Go to Out, or the end (End)", false).clicked() {
                let t = self.out_point.filter(|&o| o > self.playhead).unwrap_or(total);
                self.seek(t);
            }
            if !compact
                && kit::icon_button(ui, Icon::Screenshot, &kit::tip("Export Frame", Some(&cmd("Shift+E"))), false)
                    .clicked()
            {
                self.export_frame();
            }
        });
    }

    // -----------------------------------------------------------------
    // Panel 3: Effect Controls / Source Monitor / Sequence Settings
    // -----------------------------------------------------------------

    fn inspector_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        // The panel's pages.
        const TABS: [(InspectorTab, &str); 4] = [
            (InspectorTab::EffectControls, "Effect Controls"),
            (InspectorTab::Source, "Source"),
            (InspectorTab::Scopes, "Scopes"),
            (InspectorTab::Sequence, "Sequence"),
        ];
        egui::Frame::new()
            .inner_margin(Margin { left: 2, right: 6, top: 3, bottom: 0 })
            .show(ui, |ui| {
                ui.set_height(kit::PANEL_HEAD - 3.0);
                let mut current = TABS.iter().position(|(t, _)| *t == self.inspector_tab).unwrap_or(0);
                let labels: Vec<&str> = TABS.iter().map(|(_, l)| *l).collect();
                if kit::tab_strip(ui, "inspector-tabs", &mut current, &labels) {
                    self.show_in_inspector(TABS[current].0);
                }
            });

        let mut open_export = false;
        let avail_w = ui.available_width().max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("inspector_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(avail_w);
                egui::Frame::new()
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_max_width((avail_w - 20.0).max(100.0));
                        if self.inspector_tab == InspectorTab::Source {
                            self.source_monitor_ui(ui);
                            return;
                        }
                        if self.inspector_tab == InspectorTab::Scopes {
                            self.scopes_panel(ui);
                            return;
                        }
                        if self.inspector_tab == InspectorTab::Sequence {
                            open_export = self.sequence_settings_ui(ui);
                            return;
                        }

                        let selected = self.selected.and_then(|id| self.index_of(id));
                        let Some(index) = selected else {
                            let (pw, ph) = self.project_size();
                            nle_section(ui, "Sequence");
                            prop_row(ui, "Name", &self.project_name());
                            prop_row(
                                ui,
                                "Tracks",
                                &format!("{} Video · {} Audio", self.video_tracks.len(), self.audio_tracks.len()),
                            );
                            prop_row(ui, "Clips", &self.clips.len().to_string());
                            prop_row(ui, "Duration", &fmt_timecode(self.total()));
                            prop_row(ui, "Canvas", &format!("{pw} × {ph} ({})", self.aspect_ratio.short()));
                            prop_row(ui, "Framing", self.scale_mode.label());
                            prop_row(ui, "Frame rate", &format!("{} fps", self.export_fps));
                            ui.add_space(8.0);
                            if wide_button(
                                ui,
                                Some(Icon::Sliders),
                                "Edit Sequence Settings",
                                ButtonKind::Secondary,
                                28.0,
                            )
                            .clicked()
                            {
                                self.inspector_tab = InspectorTab::Sequence;
                            }
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("Select a clip on the timeline to inspect trim and audio controls.")
                                    .size(11.5)
                                    .color(p.muted_dim),
                            );
                            return;
                        };

                        self.effect_controls(ui, index);
                    });
            });
        if open_export {
            self.stop();
            self.export = ExportState::Settings;
        }
    }

    fn source_monitor_ui(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let src_idx = self
            .preview_source
            .filter(|&i| i < self.sources.len())
            .or_else(|| (!self.sources.is_empty()).then_some(0));

        let Some(index) = src_idx else {
            ui.vertical_centered(|ui| {
                ui.add_space(28.0);
                ui.label(
                    RichText::new("No source clip loaded")
                        .size(13.0)
                        .family(theme::bold())
                        .color(p.text_soft),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Click any media item in the Project bin to inspect it here.")
                        .size(11.5)
                        .color(p.muted_dim),
                );
            });
            return;
        };

        let source = &self.sources[index];
        let stage_w = ui.available_width().max(120.0);
        let stage_h = (stage_w * 9.0 / 16.0).clamp(110.0, 210.0);
        let (stage_rect, _) = ui.allocate_exact_size(vec2(stage_w, stage_h), Sense::hover());
        ui.painter().rect(
            stage_rect,
            CornerRadius::same(2),
            p.stage_bg,
            Stroke::new(1.0, p.border_soft),
            StrokeKind::Inside,
        );
        if let Some((_, tex)) = source.thumbs.get(source.thumbs.len() / 2) {
            let sz = fit_size(tex.size_vec2(), stage_rect.shrink(6.0).size());
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(stage_rect.center(), sz),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else if source.info.as_ref().is_some_and(|i| !i.has_video) && !source.wave.is_empty() {
            // Sound has no picture: its waveform stands in for one.
            const STEP: f32 = 3.0;
            let area = stage_rect.shrink2(vec2(12.0, 18.0));
            let bars = (area.width() / STEP).floor().max(1.0) as usize;
            let per_bar = source.wave.len() as f32 / bars as f32;
            for bar in 0..bars {
                let i0 = ((bar as f32 * per_bar) as usize).min(source.wave.len() - 1);
                let i1 = (((bar + 1) as f32 * per_bar) as usize).clamp(i0 + 1, source.wave.len());
                let peak = source.wave[i0..i1].iter().copied().fold(0.0f32, f32::max);
                let h = (peak.min(1.0).powf(0.8) * area.height() / 2.0).max(1.0);
                ui.painter().rect_filled(
                    Rect::from_center_size(
                        pos2(area.left() + bar as f32 * STEP + 1.0, area.center().y),
                        vec2(2.0, h * 2.0),
                    ),
                    CornerRadius::ZERO,
                    p.wave.gamma_multiply(0.85),
                );
            }
        } else {
            // Sound has no picture, and a file that could not be read has
            // none coming.
            let note = if source.error.is_some() {
                "No preview"
            } else if source.info.as_ref().is_some_and(|i| !i.has_video) {
                "Audio only"
            } else {
                "Loading preview…"
            };
            ui.painter().text(
                stage_rect.center(),
                Align2::CENTER_CENTER,
                note,
                FontId::proportional(11.5),
                p.muted_dim,
            );
        }

        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                RichText::new(&source.name)
                    .size(12.5)
                    .family(theme::bold())
                    .color(p.text),
            )
            .truncate(),
        );
        ui.add_space(4.0);
        if let Some(info) = &source.info {
            if info.has_video {
                prop_row(
                    ui,
                    "Dimensions",
                    &format!("{} × {}", info.width, info.height),
                );
            }
            prop_row(
                ui,
                "Media Type",
                if !info.has_video {
                    "Audio"
                } else if info.is_image {
                    "Still Image"
                } else {
                    "Video"
                },
            );
            if !info.is_image && info.has_video {
                prop_row(ui, "Frame Rate", &format!("{:.2} fps", info.fps));
            }
            prop_row(ui, "Duration", &fmt_timecode(info.duration));
            prop_row(
                ui,
                "Audio",
                if info.has_audio {
                    "Stereo / Mono"
                } else {
                    "None"
                },
            );
        }
        ui.add_space(8.0);
        let mut do_append = false;
        ui.add_enabled_ui(source.info.is_some() && !self.tracks_locked(), |ui| {
            if wide_button(
                ui,
                Some(Icon::Plus),
                "Insert / Append to Sequence",
                ButtonKind::Primary,
                28.0,
            )
            .clicked()
            {
                do_append = true;
            }
        });
        if do_append {
            self.append_clip(index);
        }
    }

    fn resolution_options(&self) -> Vec<(Resolution, Option<Icon>, &'static str)> {
        let source_h = self
            .clips
            .first()
            .and_then(|c| self.sources[c.source].info.as_ref())
            .map(|i| i.height)
            .unwrap_or(1080);
        let custom_ratio = self.aspect_ratio != AspectRatio::Auto;
        let mut options = vec![(Resolution::Source, None, "Original")];
        for (res, label) in [
            (Resolution::P2160, "4K (2160p)"),
            (Resolution::P1440, "1440p"),
            (Resolution::P1080, "1080p"),
            (Resolution::P720, "720p"),
            (Resolution::P480, "480p"),
        ] {
            if custom_ratio || res.height().is_some_and(|rh| rh < source_h) {
                options.push((res, None, label));
            }
        }
        options
    }

    fn sequence_settings_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let p = pal();
        let (pw, ph) = self.project_size();
        nle_section(ui, "Sequence Format");

        ui.label(RichText::new("Aspect Ratio").size(11.5).color(p.muted));
        let ratio_opts: Vec<(AspectRatio, &str)> =
            AspectRatio::ALL.iter().map(|r| (*r, r.label())).collect();
        select_enum(
            ui,
            "seq_aspect_ratio",
            self.aspect_ratio.label(),
            &ratio_opts,
            &mut self.aspect_ratio,
        );

        ui.add_space(8.0);
        ui.label(RichText::new("Resolution").size(11.5).color(p.muted));
        let res_opts = self.resolution_options();
        let res_pairs: Vec<(Resolution, &str)> =
            res_opts.iter().map(|(r, _, l)| (*r, *l)).collect();
        let res_label = res_pairs
            .iter()
            .find(|(r, _)| *r == self.resolution)
            .map(|(_, l)| *l)
            .unwrap_or("Original");
        select_enum(
            ui,
            "seq_resolution",
            res_label,
            &res_pairs,
            &mut self.resolution,
        );

        ui.add_space(8.0);
        ui.label(RichText::new("Frame Rate").size(11.5).color(p.muted));
        segmented(
            ui,
            "seq_fps",
            &mut self.export_fps,
            &[(24u32, None, "24"), (30, None, "30"), (60, None, "60")],
        );

        ui.add_space(10.0);
        nle_section(ui, "Framing & Quality");
        ui.label(RichText::new("Clip Scaling").size(11.5).color(p.muted));
        segmented(
            ui,
            "seq_scale_mode",
            &mut self.scale_mode,
            &ScaleMode::ALL.map(|m| (m, None, m.label())),
        );

        ui.add_space(8.0);
        ui.label(RichText::new("Export Quality").size(11.5).color(p.muted));
        let qual_pairs: Vec<(ExportQuality, &str)> =
            ExportQuality::ALL.iter().map(|q| (*q, q.label())).collect();
        select_enum(
            ui,
            "seq_quality",
            self.quality.label(),
            &qual_pairs,
            &mut self.quality,
        );

        ui.add_space(10.0);
        nle_section(ui, "Output");
        prop_row(ui, "Dimensions", &format!("{pw} × {ph}"));
        prop_row(ui, "Ratio", self.aspect_ratio.short());
        prop_row(ui, "Clips", &self.clips.len().to_string());
        prop_row(ui, "Duration", &fmt_timecode(self.total()));

        ui.add_space(10.0);
        let mut trigger_export = false;
        ui.add_enabled_ui(
            !self.clips.is_empty() && self.tools_ok && !self.is_exporting(),
            |ui| {
                if wide_button(
                    ui,
                    Some(Icon::Export),
                    "Export…",
                    ButtonKind::Primary,
                    30.0,
                )
                .clicked()
                {
                    trigger_export = true;
                }
                ui.add_space(4.0);
                if wide_button(
                    ui,
                    Some(Icon::Copy),
                    "Export EDL (CMX 3600)…",
                    ButtonKind::Secondary,
                    28.0,
                )
                .on_hover_text("Edit decision list for other editing and finishing tools")
                .clicked()
                {
                    self.export_edl();
                }
            },
        );
        trigger_export
    }

    /// Saves the cut as a CMX 3600 EDL: video events per video track (V,
    /// then V2…), audio events per audio track.
    fn export_edl(&mut self) {
        let mut events = Vec::new();
        for clip in &self.clips {
            let Some(source) = self.sources.get(clip.source) else {
                continue;
            };
            let base = interchange::EdlEvent {
                name: source.name.clone(),
                source_in: clip.start,
                source_out: clip.end,
                record_in: clip.timeline_start,
                record_out: clip.timeline_end(),
                track: String::new(),
                speed: clip.speed,
            };
            if self.clip_has_video(clip) && clip.video_on {
                let track = if clip.v_track == 0 {
                    "V".to_string()
                } else {
                    format!("V{}", clip.v_track + 1)
                };
                events.push(interchange::EdlEvent { track, ..base });
            } else if self.clip_has_audio(clip) && clip.audio_on {
                let track = if clip.a_track == 0 {
                    "A".to_string()
                } else {
                    format!("A{}", clip.a_track + 1)
                };
                events.push(interchange::EdlEvent { track, ..base });
            }
        }
        if events.is_empty() {
            return;
        }
        let Some(mut path) = rfd::FileDialog::new()
            .set_title("Export EDL")
            .add_filter("CMX 3600 EDL", &["edl"])
            .set_file_name(format!("{}.edl", self.project_name()))
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("edl");
        }
        let text = interchange::to_edl(&self.project_name(), &events, self.export_fps);
        self.notice = Some(match std::fs::write(&path, text) {
            Ok(()) => format!("EDL saved to {}", file_name(&path)),
            Err(err) => format!("Could not save the EDL: {err}"),
        });
    }

    fn shortcuts_table(&self, ui: &mut egui::Ui) {
        let p = pal();
        let mac = cfg!(target_os = "macos");
        let cmd = |key: &str| {
            if mac {
                format!("⌘{key}")
            } else {
                format!("Ctrl+{key}")
            }
        };
        let groups: [(&str, Vec<(String, &str)>); 4] = [
            (
                "Playback & Navigation",
                vec![
                    ("Space".into(), "Play / Pause"),
                    ("J / K / L".into(), "Shuttle back / Stop / Forward"),
                    ("← / →".into(), "Step 1 frame"),
                    ("Shift ← / →".into(), "Jump 1 second"),
                    ("↑ / ↓".into(), "Previous / Next edit point"),
                    ("Shift+M".into(), "Next marker"),
                    (cmd("Shift+M"), "Previous marker"),
                    ("Home / End".into(), "Sequence start / end"),
                    ("+ / − / \\".into(), "Zoom in / out / fit"),
                ],
            ),
            (
                "Tools",
                vec![
                    ("V".into(), "Selection tool"),
                    ("A".into(), "Track select forward tool"),
                    ("C".into(), "Razor tool"),
                ],
            ),
            (
                "Editing",
                vec![
                    (format!("S / {}", cmd("K")), "Split at playhead"),
                    ("Q / W".into(), "Ripple trim start / end to playhead"),
                    ("Del".into(), "Delete clip"),
                    ("Shift+Del".into(), "Ripple delete clip"),
                    (cmd("C"), "Copy clip"),
                    (cmd("X"), "Cut clip"),
                    (cmd("V"), "Paste at playhead"),
                    (cmd("D"), "Duplicate clip"),
                    (cmd("Z"), "Undo"),
                    (
                        if mac {
                            "⌘⇧Z".into()
                        } else {
                            "Ctrl+Y".into()
                        },
                        "Redo",
                    ),
                    ("M".into(), "Add marker"),
                    ("I / O".into(), "Mark In / Out"),
                    (cmd("Shift+X"), "Clear In and Out"),
                ],
            ),
            (
                "Project & Export",
                vec![
                    (cmd("S"), "Save project"),
                    (cmd("Shift+S"), "Save project as"),
                    (cmd("O"), "Open project"),
                    (cmd("M"), "Export media"),
                    (cmd("Shift+E"), "Export frame"),
                ],
            ),
        ];
        for (title, rows) in groups {
            nle_section(ui, title);
            for (key, what) in rows {
                ui.horizontal(|ui| {
                    ui.set_height(22.0);
                    ui.label(RichText::new(what).size(11.5).color(p.text_soft));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        keycap(ui, &key);
                    });
                });
            }
            ui.add_space(6.0);
        }
    }

    // -----------------------------------------------------------------
    // Panel 4: Timeline (Tools Dock + Track Headers + V1/A1 + Playhead)
    // -----------------------------------------------------------------

    /// The Timeline panel: its title and menu,
    /// the tools down the left, the tracks, and the zoom bar along the
    /// bottom.
    fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let full = ui.max_rect();
        ui.allocate_rect(full, Sense::hover());
        let head = Rect::from_min_size(full.min, vec2(full.width(), kit::PANEL_HEAD));
        let menu = kit::panel_heading(ui, head, "Timeline");
        egui::Popup::menu(&menu).show(|ui| self.timeline_menu(ui));
        // The sequence's name, after the title.
        let name = ui.painter().layout_no_wrap(
            self.project_name(),
            FontId::proportional(theme::TEXT_SMALL),
            p.muted,
        );
        ui.painter().galley(
            pos2(head.left() + 110.0, head.center().y - name.size().y / 2.0),
            name,
            p.muted,
        );

        let body = Rect::from_min_max(pos2(full.left(), head.bottom()), full.max);
        let tool_rect = Rect::from_min_size(body.min, vec2(TOOL_DOCK_W, body.height()));
        let mut tool_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(tool_rect.shrink2(vec2(3.0, 2.0)))
                .layout(egui::Layout::top_down(Align::Center)),
        );
        tool_ui.spacing_mut().item_spacing.y = 4.0;
        for (tool, icon, tip) in [
            (TimelineTool::Select, Icon::Cursor, "Selection Tool (V)"),
            (TimelineTool::TrackSelect, Icon::TrackSelect, "Track Select Forward Tool (A)"),
            (TimelineTool::Razor, Icon::Razor, "Razor Tool (C): click a clip to cut it"),
        ] {
            if kit::icon_button(&mut tool_ui, icon, tip, self.tool == tool).clicked() {
                self.tool = tool;
            }
        }

        const ZOOM_BAR_H: f32 = 16.0;
        let tl_rect = Rect::from_min_max(
            pos2(tool_rect.right() + 2.0, body.top()),
            pos2(body.right() - 6.0, body.bottom() - ZOOM_BAR_H - 2.0),
        );
        let mut tl_ui = ui.new_child(egui::UiBuilder::new().max_rect(tl_rect));
        self.timeline_canvas(&mut tl_ui);
        let bar = Rect::from_min_max(
            pos2(tl_rect.left() + HEADER_W, tl_rect.bottom() + 2.0),
            pos2(tl_rect.right() - 12.0, body.bottom() - 2.0),
        );
        self.timeline_zoom_bar(ui, bar);
    }

    /// The Timeline panel's menu: tracks, editing and zoom.
    fn timeline_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(220.0);
        if ui.button("Add Video Track").clicked() {
            self.add_video_track();
        }
        if ui.add_enabled(self.can_remove_video_track(), egui::Button::new("Remove Empty Video Track")).clicked() {
            self.remove_video_track();
        }
        if ui.button("Add Audio Track").clicked() {
            self.add_audio_track();
        }
        if ui.add_enabled(self.can_remove_audio_track(), egui::Button::new("Remove Empty Audio Track")).clicked() {
            self.remove_audio_track();
        }
        ui.separator();
        let has_clips = !self.clips.is_empty();
        if ui.add_enabled(has_clips, egui::Button::new("Split at Playhead").shortcut_text("S")).clicked() {
            self.split();
        }
        let selected = self.selected.is_some();
        if ui.add_enabled(selected, egui::Button::new("Duplicate Clip").shortcut_text(cmd("D"))).clicked() {
            self.duplicate_selected();
        }
        if ui.add_enabled(selected, egui::Button::new("Delete Clip").shortcut_text("Del")).clicked() {
            self.delete_selected();
        }
        ui.separator();
        if ui
            .add_enabled(selected, egui::Button::new("Remove Pauses in Clip"))
            .on_hover_text("Cut out the quiet moments longer than 0.7 s")
            .clicked()
        {
            self.remove_pauses();
        }
        if ui
            .add_enabled(has_clips, egui::Button::new("Chapters from Programs"))
            .on_hover_text("A marker wherever the recording moved to another program")
            .clicked()
        {
            self.markers_from_apps();
        }
        ui.separator();
        if ui.add(egui::Button::new("Zoom In").shortcut_text("+")).clicked() {
            self.zoom_by(1.25);
        }
        if ui.add(egui::Button::new("Zoom Out").shortcut_text("−")).clicked() {
            self.zoom_by(0.8);
        }
        if ui.add_enabled(has_clips, egui::Button::new("Zoom to Sequence")).clicked() {
            self.fit_pending = true;
        }
    }

    /// The zoom bar under the tracks: the thumb is the part
    /// of the sequence in view; drag it to scroll, or drag the round grip at
    /// either end to zoom.
    fn timeline_zoom_bar(&mut self, ui: &mut egui::Ui, bar: Rect) {
        let p = pal();
        if bar.width() < 40.0 {
            return;
        }
        let track = Rect::from_center_size(bar.center(), vec2(bar.width(), 8.0));
        ui.painter().rect_filled(track, CornerRadius::same(4), p.border);
        let total = self.total();
        if total <= 0.0 {
            return;
        }
        let view = (bar.width() / self.pps) as f64;
        let extent = (total * 1.05).max(self.scroll + view);
        let x_of = |t: f64| bar.left() + (t / extent).clamp(0.0, 1.0) as f32 * bar.width();
        let a = x_of(self.scroll);
        let b = x_of(self.scroll + view).max(a + 16.0).min(bar.right());
        let thumb = Rect::from_min_max(pos2(a, track.top()), pos2(b, track.bottom()));

        let id = ui.scope_id().with("timeline-zoom-bar");
        let grip_l = Rect::from_center_size(pos2(a + 4.0, bar.center().y), vec2(12.0, bar.height()));
        let grip_r = Rect::from_center_size(pos2(b - 4.0, bar.center().y), vec2(12.0, bar.height()));
        let middle = Rect::from_min_max(pos2(grip_l.right(), bar.top()), pos2(grip_r.left().max(grip_l.right()), bar.bottom()));
        let rl = ui.interact(grip_l, id.with("l"), Sense::drag());
        let rr = ui.interact(grip_r, id.with("r"), Sense::drag());
        let rm = ui.interact(middle, id.with("m"), Sense::drag());
        let secs_per_px = extent / bar.width() as f64;
        let min_view = (bar.width() / 600.0) as f64;
        let max_view = (bar.width() / 2.0) as f64;
        if rm.dragged() {
            self.scroll = (self.scroll + rm.drag_delta().x as f64 * secs_per_px).max(0.0);
        }
        if rl.dragged() {
            let end = self.scroll + view;
            let start = (self.scroll + rl.drag_delta().x as f64 * secs_per_px).clamp(0.0, end - min_view);
            let span = (end - start).clamp(min_view, max_view);
            self.pps = (bar.width() as f64 / span) as f32;
            self.scroll = end - span;
        }
        if rr.dragged() {
            let end = self.scroll + view + rr.drag_delta().x as f64 * secs_per_px;
            let span = (end - self.scroll).clamp(min_view, max_view);
            self.pps = (bar.width() as f64 / span) as f32;
        }
        for r in [&rl, &rr] {
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
        }
        let hot = rm.hovered() || rm.dragged() || rl.dragged() || rr.dragged();
        ui.painter().rect_filled(
            thumb,
            CornerRadius::same(4),
            if hot { p.border_hi.gamma_multiply(1.4) } else { p.border_hi },
        );
        for x in [a + 4.0, b - 4.0] {
            ui.painter().circle(
                pos2(x, bar.center().y),
                4.5,
                p.surface,
                Stroke::new(1.5, p.muted),
            );
        }
    }

    fn timeline_canvas(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let total = self.total();
        let x0 = rect.left() + HEADER_W;
        let area_w = (rect.right() - x0 - 12.0).max(50.0);

        if self.fit_pending && total > 0.0 {
            self.pps = (area_w / total as f32).clamp(2.0, 600.0);
            self.scroll = 0.0;
            self.fit_pending = false;
        }

        let v_count = self.video_tracks.len().max(1);
        let a_count = self.audio_tracks.len().max(1);
        let divider_gap = 6.0f32;
        let tracks_top = rect.top() + RULER_H + LANE_GAP;
        let lanes_avail = (rect.bottom() - tracks_top - 2.0).max(80.0);
        let fixed_gaps = (v_count + a_count).saturating_sub(2) as f32 * LANE_GAP + divider_gap;
        let min_content_h = v_count as f32 * 44.0 + a_count as f32 * 34.0 + fixed_gaps;

        let (v_h, a_h, content_h) = if min_content_h <= lanes_avail {
            let extra = lanes_avail - fixed_gaps;
            let weight = v_count as f32 * 1.3 + a_count as f32;
            let unit = extra / weight;
            (unit * 1.3, unit, lanes_avail)
        } else {
            (44.0f32, 34.0f32, min_content_h)
        };
        let max_v_scroll = (content_h - lanes_avail).max(0.0);

        if response.hovered() {
            let (scroll, zoom, mods, pointer) = ui.input(|i| {
                (
                    i.smooth_scroll_delta,
                    i.zoom_delta(),
                    i.modifiers,
                    i.pointer.hover_pos(),
                )
            });
            if zoom != 1.0 {
                let anchor = pointer.map(|pt| self.scroll + ((pt.x - x0) / self.pps) as f64);
                self.pps = (self.pps * zoom).clamp(2.0, 600.0);
                if let (Some(anchor), Some(pointer)) = (anchor, pointer) {
                    self.scroll = anchor - ((pointer.x - x0) / self.pps) as f64;
                }
            } else if scroll != Vec2::ZERO {
                let over_headers = pointer.is_some_and(|pt| pt.x < x0);
                if (over_headers || max_v_scroll > 0.0 && mods.alt) && scroll.y.abs() > 0.0 {
                    self.timeline_v_scroll -= scroll.y;
                } else {
                    let delta = if scroll.x.abs() > scroll.y.abs() {
                        scroll.x
                    } else {
                        scroll.y
                    };
                    self.scroll -= (delta / self.pps) as f64;
                }
            }
        }
        // Dragging the playhead, a clip or an edge past either end scrolls
        // the view along.
        if matches!(
            self.drag,
            Some(Drag::Playhead | Drag::Move { .. } | Drag::Trim { .. } | Drag::Zoom { .. })
        ) {
            if let Some(pt) = ui.input(|i| i.pointer.interact_pos()) {
                const EDGE: f32 = 24.0;
                let past = if pt.x > rect.right() - EDGE {
                    pt.x - (rect.right() - EDGE)
                } else if pt.x < x0 + EDGE {
                    pt.x - (x0 + EDGE)
                } else {
                    0.0
                };
                if past != 0.0 {
                    let dt = ui.input(|i| i.stable_dt).min(0.05);
                    self.scroll += (past.clamp(-80.0, 80.0) * 12.0 * dt / self.pps) as f64;
                    ui.ctx().request_repaint();
                }
            }
        }
        // While playing, the view turns the page when the playhead leaves it.
        if self.playing.is_some() && self.drag.is_none() {
            let view = (area_w / self.pps) as f64;
            if self.playhead > self.scroll + view || self.playhead < self.scroll {
                self.scroll = (self.playhead - view * 0.05).max(0.0);
            }
        }
        self.timeline_v_scroll = self.timeline_v_scroll.clamp(0.0, max_v_scroll);
        let max_scroll = (total - (area_w * 0.5 / self.pps) as f64).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);

        let pps = self.pps;
        let scroll = self.scroll;
        let to_x = |t: f64| x0 + ((t - scroll) as f32) * pps;
        let to_t = |x: f32| scroll + ((x - x0) / pps) as f64;

        let ruler = Rect::from_min_max(
            pos2(x0, rect.top()),
            pos2(rect.right(), rect.top() + RULER_H),
        );
        let lanes_viewport = Rect::from_min_max(pos2(rect.left(), tracks_top), rect.max);
        // Clips, grid lines and the playhead stay right of the track
        // headers, and ruler marks stay on the ruler.
        let clips_view = Rect::from_min_max(pos2(x0, tracks_top), rect.max);
        let ruler_view = Rect::from_min_max(pos2(x0, rect.top()), ruler.max);

        // Lanes from the top: Vn..V1 above the divider, A1..An below it.
        let mut y = tracks_top - self.timeline_v_scroll;
        let mut v_lanes = vec![Rect::NOTHING; v_count];
        for vi in (0..v_count).rev() {
            v_lanes[vi] = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), v_h));
            y += v_h;
            if vi > 0 {
                y += LANE_GAP;
            }
        }
        let divider_y = y + divider_gap * 0.5;
        y += divider_gap;
        let mut a_lanes = vec![Rect::NOTHING; a_count];
        for ai in 0..a_count {
            a_lanes[ai] = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), a_h));
            y += a_h + LANE_GAP;
        }

        // The corner above the track headers: the time in the accent, and under it
        // the timeline's switches.
        let corner_rect = Rect::from_min_max(rect.min, pos2(x0 - 4.0, ruler.bottom()));
        painter.text(
            pos2(corner_rect.left() + 6.0, corner_rect.top() + 4.0),
            Align2::LEFT_TOP,
            fmt_timecode(self.playhead),
            FontId::monospace(theme::TEXT_TITLE + 2.0),
            if self.clips.is_empty() { p.muted_dim } else { p.timecode },
        );
        let mut bar_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(corner_rect.left() + 4.0, corner_rect.bottom() - 24.0),
                    corner_rect.max,
                ))
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        bar_ui.spacing_mut().item_spacing.x = 3.0;
        if toggle_icon_button(&mut bar_ui, Icon::Snap, "Snap in Timeline (S)", self.snap_enabled, 22.0).clicked() {
            self.snap_enabled = !self.snap_enabled;
        }
        if toggle_icon_button(&mut bar_ui, Icon::Link, "Linked Selection", self.linked_selection, 22.0).clicked() {
            self.linked_selection = !self.linked_selection;
        }
        bar_ui.add_enabled_ui(!self.clips.is_empty(), |ui| {
            if toggle_icon_button(ui, Icon::Marker, "Add Marker (M)", false, 22.0).clicked() {
                self.add_marker();
            }
        });
        let settings = toggle_icon_button(&mut bar_ui, Icon::Settings, "Timeline settings", false, 22.0);
        egui::Popup::menu(&settings).show(|ui| self.timeline_menu(ui));

        let lane_painter = painter.with_clip_rect(lanes_viewport);

        // Center divider between Video tracks (V*) and Audio tracks (A*)
        if divider_y >= lanes_viewport.top() && divider_y <= lanes_viewport.bottom() {
            lane_painter.line_segment(
                [pos2(rect.left(), divider_y), pos2(rect.right(), divider_y)],
                Stroke::new(2.0, p.border),
            );
        }

        // Track headers: target, name, lock, and show or mute.
        let mut new_target_v = None;
        let mut new_target_a = None;
        let mut toggle_v_lock = None;
        let mut toggle_a_lock = None;
        let mut toggle_v_eye = None;
        let mut toggle_a_mute = None;
        let mut toggle_a_solo = None;

        for is_audio in [false, true] {
            let count = if is_audio { a_count } else { v_count };
            let indices: Vec<usize> = if is_audio {
                (0..count).collect()
            } else {
                (0..count).rev().collect()
            };
            for idx in indices {
                let lane = if is_audio { a_lanes[idx] } else { v_lanes[idx] };
                if lane.bottom() < lanes_viewport.top() || lane.top() > lanes_viewport.bottom() {
                    continue;
                }
                let state = if is_audio {
                    &self.audio_tracks[idx]
                } else {
                    &self.video_tracks[idx]
                };
                let is_target = if is_audio {
                    self.target_a == idx
                } else {
                    self.target_v == idx
                };
                let locked = state.locked;
                let active = state.active;
                let badge = if is_audio {
                    format!("A{}", idx + 1)
                } else {
                    format!("V{}", idx + 1)
                };
                let header = Rect::from_min_size(lane.min, vec2(HEADER_W - 4.0, lane.height()));
                let header_clip = header.intersect(lanes_viewport);
                // A hairline under each track, across its header and lane.
                lane_painter.line_segment(
                    [pos2(rect.left(), lane.bottom() + LANE_GAP / 2.0), pos2(rect.right(), lane.bottom() + LANE_GAP / 2.0)],
                    Stroke::new(1.0, p.border_soft),
                );
                let cy = if lane.height() > 40.0 { header.center().y - 7.0 } else { header.center().y };
                let key = ui.scope_id().with(("track-header", is_audio, idx));
                let switch = |name: &str, r: Rect| -> Option<egui::Response> {
                    header_clip.contains(r.center()).then(|| {
                        let resp = ui.interact(r, key.with(name), Sense::click());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            lane_painter.rect_filled(r, CornerRadius::same(theme::RADIUS), p.surface_hover);
                        }
                        resp
                    })
                };

                // Source patching: the blue label at the far left marks
                // the track new clips go to; press another track's to move it.
                let src_badge = Rect::from_center_size(pos2(header.left() + 13.0, cy), vec2(22.0, 18.0));
                if let Some(resp) = switch("patch", src_badge) {
                    if is_target {
                        lane_painter.rect_filled(src_badge, CornerRadius::same(theme::RADIUS), p.accent);
                        lane_painter.text(
                            src_badge.center(),
                            Align2::CENTER_CENTER,
                            &badge,
                            FontId::new(10.0, theme::bold()),
                            p.on_accent,
                        );
                    }
                    if resp.clicked() {
                        if is_audio {
                            new_target_a = Some(idx);
                        } else {
                            new_target_v = Some(idx);
                        }
                    }
                    resp.on_hover_text(format!("Patch new clips to {badge}"));
                }

                // Lock.
                let lock_rect = Rect::from_center_size(pos2(header.left() + 38.0, cy), vec2(20.0, 20.0));
                if let Some(resp) = switch("lock", lock_rect) {
                    icons::paint(
                        &lane_painter,
                        Rect::from_center_size(lock_rect.center(), Vec2::splat(14.0)),
                        if locked { Icon::Lock } else { Icon::Unlock },
                        if locked { p.caution } else { p.muted },
                    );
                    if resp.clicked() {
                        if is_audio {
                            toggle_a_lock = Some(idx);
                        } else {
                            toggle_v_lock = Some(idx);
                        }
                    }
                    resp.on_hover_text(if locked { format!("Unlock {badge}") } else { format!("Lock {badge}") });
                }

                // The track's label, blue while it is targeted.
                let label = Rect::from_center_size(pos2(header.left() + 63.0, cy), vec2(22.0, 18.0));
                if header_clip.contains(label.center()) {
                    lane_painter.rect_filled(
                        label,
                        CornerRadius::same(theme::RADIUS),
                        if is_target { p.accent } else { p.surface_hover },
                    );
                    lane_painter.text(
                        label.center(),
                        Align2::CENTER_CENTER,
                        &badge,
                        FontId::new(10.0, theme::bold()),
                        if is_target { p.on_accent } else { p.text_soft },
                    );
                }

                // Video: show or hide the picture. Audio: Mute, lit green,
                // and Solo, lit yellow.
                let s1 = Rect::from_center_size(pos2(header.left() + 90.0, cy), vec2(20.0, 20.0));
                let s2 = Rect::from_center_size(pos2(header.left() + 112.0, cy), vec2(20.0, 20.0));
                if !is_audio {
                    if let Some(resp) = switch("eye", s1) {
                        icons::paint(
                            &lane_painter,
                            Rect::from_center_size(s1.center(), Vec2::splat(15.0)),
                            if active { Icon::Eye } else { Icon::EyeOff },
                            if active { p.muted } else { p.muted_dim },
                        );
                        if resp.clicked() {
                            toggle_v_eye = Some(idx);
                        }
                        resp.on_hover_text(if active {
                            format!("Hide {badge}'s picture")
                        } else {
                            format!("Show {badge}'s picture")
                        });
                    }
                } else {
                    let muted = !active;
                    if let Some(resp) = switch("mute", s1) {
                        if muted {
                            lane_painter.rect_filled(s1.shrink(1.0), CornerRadius::same(theme::RADIUS), p.success);
                        }
                        lane_painter.text(
                            s1.center(),
                            Align2::CENTER_CENTER,
                            "M",
                            FontId::new(10.5, theme::bold()),
                            if muted { Color32::WHITE } else { p.muted },
                        );
                        if resp.clicked() {
                            toggle_a_mute = Some(idx);
                        }
                        resp.on_hover_text(if muted { format!("Unmute {badge}") } else { format!("Mute {badge}") });
                    }
                    let solo = state.solo;
                    if let Some(resp) = switch("solo", s2) {
                        if solo {
                            lane_painter.rect_filled(s2.shrink(1.0), CornerRadius::same(theme::RADIUS), p.caution);
                        }
                        lane_painter.text(
                            s2.center(),
                            Align2::CENTER_CENTER,
                            "S",
                            FontId::new(10.5, theme::bold()),
                            if solo { Color32::BLACK } else { p.muted },
                        );
                        if resp.clicked() {
                            toggle_a_solo = Some(idx);
                        }
                        resp.on_hover_text(if solo {
                            format!("Unsolo {badge}")
                        } else {
                            format!("Solo {badge}: hear only soloed tracks")
                        });
                    }
                }

                // The track's name under its switches.
                if lane.height() > 40.0 {
                    let name = if is_audio { format!("Audio {}", idx + 1) } else { format!("Video {}", idx + 1) };
                    let at = pos2(header.left() + 52.0, cy + 18.0);
                    if header_clip.contains(at) {
                        lane_painter.text(at, Align2::LEFT_CENTER, name, FontId::proportional(theme::TEXT_SMALL), p.muted);
                    }
                }
            }
        }

        if let Some(v) = new_target_v {
            self.target_v = v;
        }
        if let Some(a) = new_target_a {
            self.target_a = a;
        }
        if let Some(v) = toggle_v_lock {
            self.video_tracks[v].locked = !self.video_tracks[v].locked;
            self.notice = None;
        }
        if let Some(a) = toggle_a_lock {
            self.audio_tracks[a].locked = !self.audio_tracks[a].locked;
            self.notice = None;
        }
        if let Some(v) = toggle_v_eye {
            self.video_tracks[v].active = !self.video_tracks[v].active;
            self.frame_key = None;
        }
        if let Some(a) = toggle_a_solo {
            self.audio_tracks[a].solo = !self.audio_tracks[a].solo;
            if self.playing.is_some() {
                let t = self.playhead;
                self.seek(t);
            }
        }
        if let Some(a) = toggle_a_mute {
            self.audio_tracks[a].active = !self.audio_tracks[a].active;
            if self.playing.is_some() {
                let t = self.playhead;
                self.seek(t);
            }
        }

        let track_painter = painter.with_clip_rect(clips_view);
        let ruler_painter = painter.with_clip_rect(ruler_view);
        // Time ruler + subtle vertical gridlines across track lanes
        ruler_painter.line_segment(
            [ruler.left_bottom(), ruler.right_bottom()],
            Stroke::new(1.0, p.border),
        );
        let step = [
            0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0,
        ]
        .into_iter()
        .find(|s| (*s as f32) * pps >= 84.0)
        .unwrap_or(3600.0);
        let minor = step / 5.0;
        let first = (scroll / minor).floor() as i64;
        let last = (to_t(rect.right()) / minor).ceil() as i64;
        for k in first..=last {
            let t = k as f64 * minor;
            if t < 0.0 {
                continue;
            }
            let x = to_x(t);
            let major = (k % 5) == 0;
            ruler_painter.line_segment(
                [
                    pos2(x, ruler.bottom() - if major { 9.0 } else { 4.0 }),
                    pos2(x, ruler.bottom()),
                ],
                Stroke::new(1.0, if major { p.muted } else { p.border_hi }),
            );
            if major {
                track_painter.line_segment(
                    [
                        pos2(x, clips_view.top()),
                        pos2(x, clips_view.bottom()),
                    ],
                    Stroke::new(1.0, p.border_soft.gamma_multiply(0.45)),
                );
                ruler_painter.text(
                    pos2(x + 4.0, ruler.bottom() - 21.0),
                    Align2::LEFT_TOP,
                    fmt_time(t, step < 1.0),
                    FontId::monospace(theme::TEXT_SMALL),
                    p.muted,
                );
            }
        }

        // Clips
        let pointer = ui.input(|i| i.pointer.interact_pos());
        // A drag starts once the pointer has moved a little: it holds on
        // where the button went down, so the clip stays under the pointer.
        let grab = ui.input(|i| i.pointer.press_origin()).or(pointer);
        let hover_pos = ui.input(|i| i.pointer.hover_pos());
        let razor = self.tool == TimelineTool::Razor;
        let mut clicked_clip = None;
        let mut razor_cut_t = None;
        let mut new_drag = None;
        // A zoom block clicked on a clip: the clip and the zoom's index.
        let mut zoom_click: Option<(u64, usize)> = None;
        let mut menu_action: Option<(u64, ClipMenu)> = None;

        let forward_anchor = if self.tool == TimelineTool::TrackSelect {
            self.selected
                .and_then(|sid| self.index_of(sid))
                .map(|si| self.clips[si].timeline_start)
        } else {
            None
        };

        for clip in &self.clips {
            let x_a = to_x(clip.timeline_start);
            let x_b = to_x(clip.timeline_end());
            if x_b < x0 || x_a > rect.right() {
                continue;
            }
            let v_lane = v_lanes[clip.v_track.min(v_count - 1)];
            let video_rect = if self.clip_has_video(clip) {
                Rect::from_min_max(
                    pos2(x_a + 0.5, v_lane.top() + 1.0),
                    pos2(x_b - 0.5, v_lane.bottom() - 1.0),
                )
            } else {
                Rect::NOTHING
            };
            let has_audio = self.clip_has_audio(clip);
            let a_lane = a_lanes[clip.a_track.min(a_count - 1)];
            let audio_rect = has_audio.then(|| {
                Rect::from_min_max(
                    pos2(x_a + 0.5, a_lane.top() + 1.0),
                    pos2(x_b - 0.5, a_lane.bottom() - 1.0),
                )
            });

            let id = ui.scope_id().with(("clip", clip.id));
            let v_hit = video_rect.intersect(clips_view);
            let v_resp = (v_hit.width() > 0.5 && v_hit.height() > 0.5)
                .then(|| ui.interact(v_hit, id.with("v"), Sense::click_and_drag()));
            let a_resp = audio_rect.and_then(|ar| {
                let ah = ar.intersect(clips_view);
                (ah.width() > 0.5 && ah.height() > 0.5)
                    .then(|| ui.interact(ah, id.with("a"), Sense::click_and_drag()))
            });

            let clip_locked = self.clip_locked(clip);
            let v_hovered = v_resp.as_ref().is_some_and(|r| r.hovered());
            let a_hovered = a_resp.as_ref().is_some_and(|r| r.hovered());
            let any_hovered = v_hovered || a_hovered;
            let any_clicked = v_resp.as_ref().is_some_and(|r| r.clicked())
                || a_resp.as_ref().is_some_and(|r| r.clicked());
            let has_sound = self.clip_has_audio(clip);
            for resp in v_resp.iter().chain(a_resp.iter()) {
                resp.context_menu(|ui| clip_menu(ui, clip, has_sound, &mut menu_action));
            }

            if razor {
                if any_hovered {
                    ui.ctx().set_cursor_icon(if clip_locked {
                        CursorIcon::NotAllowed
                    } else {
                        CursorIcon::Crosshair
                    });
                }
                if any_clicked {
                    clicked_clip = Some(clip.id);
                    if let Some(pos) = pointer {
                        razor_cut_t = Some(to_t(pos.x));
                    }
                }
            } else if !clip_locked {
                let mut trim_handled = false;
                for (tag, part_rect) in
                    std::iter::once(("vl", video_rect)).chain(audio_rect.map(|ar| ("al", ar)))
                {
                    let part_vis = part_rect.intersect(clips_view);
                    if part_vis.width() < 8.0 || part_vis.height() < 4.0 {
                        continue;
                    }
                    let handle_w = 7.0f32.min(part_rect.width() / 3.0);
                    let l_rect =
                        Rect::from_min_size(part_rect.min, vec2(handle_w, part_rect.height()))
                            .intersect(clips_view);
                    let r_rect = Rect::from_min_size(
                        pos2(part_rect.right() - handle_w, part_rect.top()),
                        vec2(handle_w, part_rect.height()),
                    )
                    .intersect(clips_view);
                    let left_resp = ui.interact(l_rect, id.with((tag, 0)), Sense::drag());
                    let right_resp = ui.interact(r_rect, id.with((tag, 1)), Sense::drag());
                    if left_resp.hovered()
                        || right_resp.hovered()
                        || left_resp.dragged()
                        || right_resp.dragged()
                    {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                        trim_handled = true;
                    }
                    for (resp, left) in [(&left_resp, true), (&right_resp, false)] {
                        if resp.drag_started() {
                            new_drag = Some(Drag::Trim {
                                id: clip.id,
                                left,
                                orig_timeline_start: clip.timeline_start,
                                start: clip.start,
                                end: clip.end,
                                grab_t: grab.map(|pt| to_t(pt.x)).unwrap_or(0.0),
                            });
                        }
                    }
                }
                if !trim_handled && any_hovered {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }
                if new_drag.is_none() {
                    if v_resp.as_ref().is_some_and(|r| r.drag_started()) {
                        new_drag = Some(Drag::Move {
                            id: clip.id,
                            anchor_t: grab.map(|pt| to_t(pt.x)).unwrap_or(clip.timeline_start),
                            orig_start: clip.timeline_start,
                            orig_v: clip.v_track,
                            orig_a: clip.a_track,
                            is_audio_drag: false,
                        });
                    } else if a_resp.as_ref().is_some_and(|r| r.drag_started()) {
                        new_drag = Some(Drag::Move {
                            id: clip.id,
                            anchor_t: grab.map(|pt| to_t(pt.x)).unwrap_or(clip.timeline_start),
                            orig_start: clip.timeline_start,
                            orig_v: clip.v_track,
                            orig_a: clip.a_track,
                            is_audio_drag: true,
                        });
                    }
                }
                if any_clicked {
                    clicked_clip = Some(clip.id);
                }
            } else {
                if any_hovered {
                    ui.ctx().set_cursor_icon(CursorIcon::Default);
                }
                if any_clicked {
                    clicked_clip = Some(clip.id);
                }
            }

            let selected = self.selected == Some(clip.id);
            let forward_selected =
                forward_anchor.is_some_and(|ft| clip.timeline_start >= ft - 1e-4);
            let moving = matches!(self.drag, Some(Drag::Move { id, .. }) if id == clip.id);
            let source = &self.sources[clip.source];
            let is_image_clip = source.info.as_ref().is_some_and(|info| info.is_image);

            // Render Video clip block
            let v_clip_area = video_rect.intersect(clips_view);
            if v_clip_area.width() > 0.5 && v_clip_area.height() > 0.5 {
                let clip_painter = painter.with_clip_rect(v_clip_area);
                let head_h = CLIP_HEAD_H.min(video_rect.height() * 0.45).max(12.0);
                let head_rect =
                    Rect::from_min_size(video_rect.min, vec2(video_rect.width(), head_h));
                let strip_rect =
                    Rect::from_min_max(pos2(video_rect.left(), head_rect.bottom()), video_rect.max);
                clip_painter.rect_filled(video_rect, CornerRadius::same(2), p.clip_video);
                if let Some((_, first_tex)) = source.thumbs.first() {
                    if strip_rect.height() > 6.0 {
                        let tile =
                            first_tex.size_vec2() * (strip_rect.height() / first_tex.size_vec2().y);
                        let mut x = strip_rect.left();
                        while x < strip_rect.right() && tile.x > 4.0 {
                            if x + tile.x >= x0 && x <= rect.right() {
                                let t = clip.start
                                    + ((x - strip_rect.left() + tile.x / 2.0) / pps) as f64
                                        * clip.speed;
                                let texture = nearest_thumb(&source.thumbs, t);
                                clip_painter.image(
                                    texture.id(),
                                    Rect::from_min_size(pos2(x, strip_rect.top()), tile),
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::from_white_alpha(if moving { 140 } else { 245 }),
                                );
                            }
                            x += tile.x;
                        }
                    }
                }
                let base_head = if is_image_clip {
                    p.clip_image_head
                } else {
                    p.clip_video_head
                };
                // Selection brightens the clip's own color (with the outline
                // drawn later), so the clip type stays readable.
                let head_color = if selected || forward_selected {
                    base_head.lerp_to_gamma(Color32::WHITE, 0.7)
                } else {
                    base_head
                };
                clip_painter.rect_filled(head_rect, CornerRadius::ZERO, head_color);
                if video_rect.width() > 54.0 {
                    let fx_rect = Rect::from_min_size(
                        pos2(head_rect.left() + 4.0, head_rect.center().y - 5.5),
                        vec2(16.0, 11.0),
                    );
                    let has_fx = !clip.vfx.is_default()
                        || !clip.afx.is_default()
                        || (clip.speed - 1.0).abs() > 1e-6;
                    clip_painter.rect_filled(
                        fx_rect,
                        CornerRadius::same(2),
                        if has_fx {
                            Color32::from_rgb(214, 160, 40)
                        } else {
                            Color32::from_black_alpha(120)
                        },
                    );
                    clip_painter.text(
                        fx_rect.center(),
                        Align2::CENTER_CENTER,
                        "fx",
                        FontId::new(8.5, theme::bold()),
                        Color32::WHITE,
                    );
                    let label = format!("{} ({})", source.name, fmt_time(clip.len(), false));
                    clip_painter.text(
                        pos2(fx_rect.right() + 4.0, head_rect.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(theme::TEXT_SMALL),
                        clip_ink(selected || forward_selected),
                    );
                } else if video_rect.width() > 24.0 {
                    clip_painter.text(
                        pos2(head_rect.left() + 4.0, head_rect.center().y),
                        Align2::LEFT_CENTER,
                        &source.name,
                        FontId::proportional(10.0),
                        clip_ink(selected || forward_selected),
                    );
                }
            }

            // Zooms of a screen recording, as blocks along the clip's foot.
            let zooms = if is_image_clip {
                Vec::new()
            } else {
                self.clip_screen(clip).map(|s| s.zooms).unwrap_or_default()
            };
            if !zooms.is_empty() && v_clip_area.height() > 24.0 {
                let band_h = ZOOM_BAND_H.min(video_rect.height() * 0.35);
                let band = Rect::from_min_max(
                    pos2(video_rect.left(), video_rect.bottom() - band_h),
                    video_rect.max,
                );
                let zoom_painter = painter.with_clip_rect(band.intersect(clips_view));
                zoom_painter.rect_filled(band, CornerRadius::ZERO, Color32::from_black_alpha(110));
                let speed = clip.speed.max(0.01);
                for (zi, z) in zooms.iter().enumerate() {
                    let za = to_x(clip.timeline_start + (z.start - clip.start) / speed)
                        .max(video_rect.left());
                    let zb = to_x(clip.timeline_start + (z.end - clip.start) / speed)
                        .min(video_rect.right());
                    if zb - za < 2.0 {
                        continue;
                    }
                    let block = Rect::from_min_max(pos2(za, band.top() + 1.0), pos2(zb, band.bottom() - 1.0));
                    let chosen = selected && self.selected_zoom == Some(zi);
                    let fill = if chosen { p.smart_hi } else { p.smart };
                    zoom_painter.rect_filled(block, CornerRadius::same(3), fill);
                    if block.width() > 34.0 {
                        let follow = if z.follow { " · follow" } else { "" };
                        zoom_painter.text(
                            pos2(block.left() + 5.0, block.center().y),
                            Align2::LEFT_CENTER,
                            format!("{:.1}×{follow}", z.scale),
                            FontId::new(9.5, theme::bold()),
                            Color32::from_rgb(8, 30, 18),
                        );
                    }
                    if razor || clip_locked {
                        continue;
                    }
                    let hit = block.intersect(clips_view);
                    if hit.width() < 1.0 {
                        continue;
                    }
                    let edge = 5.0f32.min(block.width() / 3.0);
                    let parts = [
                        (1u8, Rect::from_min_max(hit.min, pos2(hit.left() + edge, hit.bottom()))),
                        (2u8, Rect::from_min_max(pos2(hit.right() - edge, hit.top()), hit.max)),
                        (0u8, hit.shrink2(vec2(edge, 0.0))),
                    ];
                    for (part, part_rect) in parts {
                        if part_rect.width() < 1.0 {
                            continue;
                        }
                        let resp = ui.interact(part_rect, id.with(("zoom", zi, part)), Sense::click_and_drag());
                        if resp.hovered() || resp.dragged() {
                            ui.ctx().set_cursor_icon(if part == 0 {
                                CursorIcon::Grab
                            } else {
                                CursorIcon::ResizeHorizontal
                            });
                        }
                        let resp = resp.on_hover_text(if part == 0 {
                            "Zoom: drag to move, click to edit"
                        } else {
                            "Drag to change when the zoom starts or ends"
                        });
                        if resp.clicked() {
                            zoom_click = Some((clip.id, zi));
                        }
                        if resp.drag_started() {
                            zoom_click = Some((clip.id, zi));
                            new_drag = Some(Drag::Zoom {
                                id: clip.id,
                                index: zi,
                                part,
                                anchor_t: grab.map(|pt| to_t(pt.x)).unwrap_or(0.0),
                                orig: (z.start, z.end),
                            });
                        }
                    }
                }
            }

            // Render Audio clip block when clip has audio
            if let Some(a_rect) = audio_rect {
                let a_clip_area = a_rect.intersect(clips_view);
                if a_clip_area.width() > 0.5 && a_clip_area.height() > 0.5 {
                    let audio_painter = painter.with_clip_rect(a_clip_area);
                    let track_muted = !self.track_audio_audible(clip.a_track);
                    let muted = clip.muted || track_muted;
                    // The sound of a video clip takes the video's color;
                    // only sound files are green.
                    let a_color = if source.info.as_ref().is_some_and(|i| i.has_video) {
                        p.clip_video
                    } else {
                        p.clip_audio
                    };
                    audio_painter.rect_filled(
                        a_rect,
                        CornerRadius::same(2),
                        if muted { p.surface_elevated } else { a_color },
                    );
                    let a_head_h = 13.0f32.min(a_rect.height() * 0.45).max(10.0);
                    let a_head_rect =
                        Rect::from_min_size(a_rect.min, vec2(a_rect.width(), a_head_h));
                    audio_painter.rect_filled(
                        a_head_rect,
                        CornerRadius::ZERO,
                        if muted {
                            p.surface_elevated
                        } else if selected || forward_selected {
                            a_color.lerp_to_gamma(Color32::WHITE, 0.7)
                        } else {
                            a_color
                        },
                    );
                    if a_rect.width() > 48.0 {
                        audio_painter.text(
                            pos2(a_head_rect.left() + 5.0, a_head_rect.center().y),
                            Align2::LEFT_CENTER,
                            &source.name,
                            FontId::proportional(10.0),
                            clip_ink((selected || forward_selected) && !muted),
                        );
                    }
                    let wave_area =
                        Rect::from_min_max(pos2(a_rect.left(), a_head_rect.bottom()), a_rect.max);
                    let silent = source.wave.iter().all(|&peak| peak < 0.02);
                    if !source.wave.is_empty() && !muted && silent {
                        let mid = wave_area.center().y;
                        audio_painter.line_segment(
                            [
                                pos2(a_rect.left().max(x0), mid),
                                pos2(a_rect.right().min(rect.right()), mid),
                            ],
                            Stroke::new(1.0, p.wave.gamma_multiply(0.35)),
                        );
                        if a_rect.width() > 80.0 {
                            let label_x = a_rect.left().max(x0) + 8.0;
                            let galley = audio_painter.layout_no_wrap(
                                "No sound".to_string(),
                                FontId::proportional(10.5),
                                p.text_soft,
                            );
                            let chip = Rect::from_min_size(
                                pos2(label_x, mid - galley.size().y / 2.0 - 2.0),
                                galley.size() + vec2(10.0, 4.0),
                            );
                            audio_painter.rect_filled(
                                chip,
                                CornerRadius::same(theme::RADIUS),
                                a_color,
                            );
                            audio_painter.galley(chip.min + vec2(5.0, 2.0), galley, p.text_soft);
                        }
                    } else if !source.wave.is_empty() && !muted {
                        // Rounded bars, each as tall as the loudest moment
                        // in the stretch of time it covers.
                        const BAR: f32 = 1.0;
                        const STEP: f32 = 2.0;
                        let mid = wave_area.center().y;
                        let half = (wave_area.height() / 2.0 - 3.0).max(2.0);
                        let wave_color = p.wave.gamma_multiply(0.85);
                        let quiet_color = p.wave.gamma_multiply(0.4);
                        let end = a_rect.right().min(rect.right());
                        // Keep bars on a fixed grid so they don't shimmer
                        // while scrolling.
                        let first = ((a_rect.left().max(x0) - a_rect.left()) / STEP).floor();
                        let mut x = a_rect.left() + first * STEP;
                        let span = (STEP / pps) as f64 * clip.speed;
                        while x < end {
                            let t0 = clip.start + ((x - a_rect.left()) / pps) as f64 * clip.speed;
                            let i0 = (t0 * media::WAVE_RATE) as usize;
                            let i1 = (((t0 + span) * media::WAVE_RATE) as usize).max(i0 + 1);
                            let peak = source
                                .wave
                                .get(i0.min(source.wave.len())..i1.min(source.wave.len()))
                                .map(|s| s.iter().copied().fold(0.0f32, f32::max))
                                .unwrap_or(0.0);
                            let level = (peak * clip.volume).min(1.0);
                            let h = (level.powf(0.8) * half).max(1.0);
                            audio_painter.rect_filled(
                                Rect::from_center_size(
                                    pos2(x + BAR / 2.0, mid),
                                    vec2(BAR, h * 2.0),
                                ),
                                CornerRadius::ZERO,
                                if level < 0.06 { quiet_color } else { wave_color },
                            );
                            x += STEP;
                        }
                        if (clip.volume - 1.0).abs() > 0.02 && a_rect.width() > 54.0 {
                            audio_painter.text(
                                pos2(wave_area.left() + 5.0, wave_area.top() + 2.0),
                                Align2::LEFT_TOP,
                                format!("{:.0}%", clip.volume * 100.0),
                                FontId::monospace(9.5),
                                p.text_soft,
                            );
                        }
                    } else if muted {
                        audio_painter.text(
                            wave_area.left_center() + vec2(6.0, 0.0),
                            Align2::LEFT_CENTER,
                            "Muted",
                            FontId::proportional(10.0),
                            p.muted_dim,
                        );
                    }
                }
            }

            // Transitions, fades, speed and keyframes on the clip body.
            let v_area = video_rect.intersect(clips_view);
            if clip.video_on && v_area.width() > 1.0 && v_area.height() > 4.0 {
                let overlay = track_painter.with_clip_rect(v_area);
                let body = Rect::from_min_max(
                    pos2(
                        video_rect.left(),
                        video_rect.top() + CLIP_HEAD_H.min(video_rect.height() * 0.45),
                    ),
                    video_rect.max,
                );
                let mark_transition = |t: Option<Transition>, at_end: bool| {
                    let Some(t) = t else { return };
                    let w = (t.duration as f32 * pps).clamp(6.0, body.width() * 0.5);
                    let r = if at_end {
                        Rect::from_min_max(pos2(body.right() - w, body.top()), body.max)
                    } else {
                        Rect::from_min_max(body.min, pos2(body.left() + w, body.bottom()))
                    };
                    overlay.rect_filled(
                        r,
                        CornerRadius::same(2),
                        Color32::from_rgba_unmultiplied(120, 80, 220, 150),
                    );
                    let (a, b) = if at_end {
                        (r.left_bottom(), r.right_top())
                    } else {
                        (r.left_top(), r.right_bottom())
                    };
                    overlay.line_segment([a, b], Stroke::new(1.0, Color32::from_white_alpha(170)));
                    overlay.rect_stroke(
                        r,
                        CornerRadius::same(2),
                        Stroke::new(1.0, Color32::from_white_alpha(120)),
                        StrokeKind::Inside,
                    );
                };
                mark_transition(clip.transition_in, false);
                mark_transition(clip.transition_out, true);
                let fade_line = |seconds: f32, at_end: bool| {
                    if seconds <= 0.0 {
                        return;
                    }
                    let w = (seconds * pps).min(body.width());
                    let (a, b) = if at_end {
                        (
                            pos2(body.right() - w, body.top() + 1.0),
                            pos2(body.right(), body.bottom()),
                        )
                    } else {
                        (
                            pos2(body.left(), body.bottom()),
                            pos2(body.left() + w, body.top() + 1.0),
                        )
                    };
                    overlay.line_segment([a, b], Stroke::new(1.5, Color32::from_white_alpha(220)));
                };
                fade_line(clip.vfx.fade_in, false);
                fade_line(clip.vfx.fade_out, true);
                if (clip.speed - 1.0).abs() > 1e-6 && video_rect.width() > 70.0 {
                    let text = format!("{:.0}%", clip.speed * 100.0);
                    let badge = Rect::from_min_size(
                        pos2(body.right() - 36.0, body.top() + 3.0),
                        vec2(32.0, 12.0),
                    );
                    overlay.rect_filled(
                        badge,
                        CornerRadius::same(2),
                        Color32::from_black_alpha(160),
                    );
                    overlay.text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        text,
                        FontId::monospace(8.5),
                        Color32::WHITE,
                    );
                }
                let mut key_times: Vec<f32> = [
                    &clip.vfx.scale,
                    &clip.vfx.pos_x,
                    &clip.vfx.pos_y,
                    &clip.vfx.rotation,
                    &clip.vfx.opacity,
                ]
                .iter()
                .flat_map(|a| a.keys.iter().map(|k| k.t))
                .collect();
                key_times.sort_by(|a, b| a.total_cmp(b));
                key_times.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
                for kt in key_times {
                    if kt as f64 > clip.len() + 1e-3 {
                        continue;
                    }
                    let c = pos2(video_rect.left() + kt * pps, body.bottom() - 6.0);
                    overlay.add(egui::Shape::convex_polygon(
                        vec![
                            c + vec2(0.0, -4.0),
                            c + vec2(4.0, 0.0),
                            c + vec2(0.0, 4.0),
                            c + vec2(-4.0, 0.0),
                        ],
                        Color32::from_rgb(250, 210, 80),
                        Stroke::new(1.0, Color32::from_black_alpha(160)),
                    ));
                }
                if !clip.video_on {
                    overlay.rect_filled(
                        v_area,
                        CornerRadius::same(2),
                        Color32::from_black_alpha(140),
                    );
                }
            } else if !clip.video_on && v_area.width() > 1.0 && v_area.height() > 1.0 {
                track_painter.rect_filled(
                    v_area,
                    CornerRadius::same(2),
                    Color32::from_black_alpha(150),
                );
            }

            // Border, bright when the clip is selected.
            let border = if selected || forward_selected {
                Stroke::new(1.5, Color32::WHITE)
            } else {
                Stroke::new(1.0, Color32::from_black_alpha(120))
            };
            for r in std::iter::once(video_rect).chain(audio_rect) {
                let cr = r.intersect(clips_view);
                if cr.width() > 0.5 && cr.height() > 0.5 {
                    track_painter.rect_stroke(cr, CornerRadius::same(2), border, StrokeKind::Inside);
                }
            }
            if !razor
                && !clip_locked
                && (selected || v_hovered)
                && video_rect.width() > 24.0
                && video_rect.height() > CLIP_HEAD_H + 10.0
            {
                let h_top = video_rect.top() + CLIP_HEAD_H + 4.0;
                let h_h = (video_rect.bottom() - 4.0 - h_top).max(4.0);
                for r in [
                    Rect::from_min_size(pos2(video_rect.left() + 2.0, h_top), vec2(2.5, h_h)),
                    Rect::from_min_size(pos2(video_rect.right() - 4.5, h_top), vec2(2.5, h_h)),
                ] {
                    track_painter.rect_filled(
                        r,
                        CornerRadius::same(1),
                        Color32::from_white_alpha(200),
                    );
                }
            }
        }

        // Effects and transitions dragged from the Effects browser.
        if let Some(item) = egui::DragAndDrop::payload::<browser::BrowserItem>(ui.ctx()) {
            if let Some(pos) = hover_pos {
                let target = self.clips.iter().enumerate().find_map(|(i, clip)| {
                    let x_a = to_x(clip.timeline_start);
                    let x_b = to_x(clip.timeline_end());
                    let lane = v_lanes[clip.v_track.min(v_count - 1)];
                    let a_lane = a_lanes[clip.a_track.min(a_count - 1)];
                    let in_x = pos.x >= x_a && pos.x <= x_b;
                    let in_y = (self.clip_has_video(clip)
                        && pos.y >= lane.top()
                        && pos.y <= lane.bottom())
                        || (self.clip_has_audio(clip)
                            && pos.y >= a_lane.top()
                            && pos.y <= a_lane.bottom());
                    (in_x && in_y).then(|| {
                        let at_end = pos.x > (x_a + x_b) / 2.0;
                        let lane = if pos.y >= a_lane.top() && pos.y <= a_lane.bottom() {
                            a_lane
                        } else {
                            lane
                        };
                        (
                            i,
                            at_end,
                            Rect::from_min_max(pos2(x_a, lane.top()), pos2(x_b, lane.bottom())),
                        )
                    })
                });
                if let Some((index, at_end, area)) = target {
                    let area = area.intersect(clips_view);
                    track_painter.rect_stroke(
                        area,
                        CornerRadius::same(3),
                        Stroke::new(2.0, p.accent_hi),
                        StrokeKind::Inside,
                    );
                    if matches!(*item, browser::BrowserItem::Transition(_)) {
                        let w = (area.width() * 0.25).clamp(8.0, 60.0);
                        let edge = if at_end {
                            Rect::from_min_max(pos2(area.right() - w, area.top()), area.max)
                        } else {
                            Rect::from_min_max(area.min, pos2(area.left() + w, area.bottom()))
                        };
                        track_painter.rect_filled(
                            edge,
                            CornerRadius::same(3),
                            p.accent.gamma_multiply(0.45),
                        );
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        if let Some(item) =
                            egui::DragAndDrop::take_payload::<browser::BrowserItem>(ui.ctx())
                        {
                            self.apply_browser_item(index, *item, at_end);
                        }
                    }
                }
            }
        }

        // Visual lock indicator on locked track lanes
        for is_audio in [false, true] {
            let count = if is_audio { a_count } else { v_count };
            for idx in 0..count {
                let locked = if is_audio {
                    self.audio_tracks[idx].locked
                } else {
                    self.video_tracks[idx].locked
                };
                if !locked {
                    continue;
                }
                let lane = if is_audio { a_lanes[idx] } else { v_lanes[idx] };
                let lane_area =
                    Rect::from_min_max(pos2(x0, lane.top()), lane.max).intersect(clips_view);
                if lane_area.height() < 4.0 {
                    continue;
                }
                let label = if is_audio {
                    format!("A{} LOCKED", idx + 1)
                } else {
                    format!("V{} LOCKED", idx + 1)
                };
                track_painter.rect_filled(
                    lane_area,
                    CornerRadius::same(2),
                    Color32::from_black_alpha(65),
                );
                track_painter.rect_stroke(
                    lane_area,
                    CornerRadius::same(2),
                    Stroke::new(1.0, p.caution.gamma_multiply(0.45)),
                    StrokeKind::Inside,
                );
                track_painter.text(
                    pos2(lane_area.right() - 10.0, lane_area.top() + 6.0),
                    Align2::RIGHT_TOP,
                    label,
                    FontId::new(10.0, theme::bold()),
                    p.caution,
                );
            }
        }

        // Razor cut guide line under pointer
        if razor {
            if let Some(pos) = hover_pos {
                if pos.x >= x0 && clips_view.contains(pos) {
                    track_painter.line_segment(
                        [
                            pos2(pos.x, clips_view.top()),
                            pos2(pos.x, clips_view.bottom()),
                        ],
                        Stroke::new(1.5, p.danger),
                    );
                }
            }
        }

        if let Some(t) = razor_cut_t {
            self.split_at(t);
        }
        if clicked_clip.is_none() {
            let mut paste = false;
            let mut close = false;
            let mut marker = false;
            response.context_menu(|ui| {
                if ui
                    .add_enabled(
                        self.clipboard.is_some(),
                        egui::Button::new("Paste at Playhead"),
                    )
                    .clicked()
                {
                    paste = true;
                }
                if ui.button("Close All Gaps").clicked() {
                    close = true;
                }
                if ui.button("Add Marker at Playhead").clicked() {
                    marker = true;
                }
            });
            if paste {
                self.paste();
            }
            if close {
                self.close_gaps();
            }
            if marker {
                self.add_marker();
            }
        }
        if let Some((id, action)) = menu_action {
            self.selected = Some(id);
            self.run_clip_menu(action);
        }

        if let Some(drag) = new_drag {
            self.push_undo();
            if let Drag::Trim { id, .. } | Drag::Move { id, .. } = drag {
                self.selected = Some(id);
            }
            if let Drag::Zoom { id, .. } = drag {
                // The clip keeps its own effects from now on.
                if let Some(index) = self.index_of(id) {
                    let fx = self.clip_screen(&self.clips[index]);
                    self.clips[index].screen = fx;
                }
            }
            self.drag = Some(drag);
        }
        if let Some((id, zi)) = zoom_click {
            self.selected = Some(id);
            self.selected_zoom = Some(zi);
            self.inspector_tab = InspectorTab::EffectControls;
            inspector::show_screen_tab(ui.ctx());
        }

        // Only the ruler moves the playhead (or grabbing the playhead line
        // itself); a click on the tracks selects or deselects clips.
        let playhead_x = to_x(self.playhead);
        let on_ruler = |pos: egui::Pos2| pos.y <= ruler.bottom() && pos.x >= x0;
        let on_playhead = |pos: egui::Pos2| pos.x >= x0 && (pos.x - playhead_x).abs() <= 4.0;
        if self.drag.is_none()
            && response.drag_started()
            && pointer.is_some_and(|pos| on_ruler(pos) || on_playhead(pos))
        {
            self.drag = Some(Drag::Playhead);
            self.stop();
        }
        if response.clicked() && clicked_clip.is_none() && razor_cut_t.is_none() {
            if let Some(pos) = pointer {
                if on_ruler(pos) {
                    let t = self.snap_time(to_t(pos.x), pps, None);
                    self.seek(t);
                } else if pos.y > ruler.bottom() {
                    self.selected = None;
                }
            }
        }
        if let Some(id) = clicked_clip {
            if self.selected != Some(id) {
                self.selected_zoom = None;
            }
            self.selected = Some(id);
        }

        // Apply drags (Playhead, Trim, Free Multi-Track Move)
        let released = ui.input(|i| i.pointer.any_released());
        match self.drag {
            Some(Drag::Playhead) => {
                if let Some(pos) = pointer {
                    let t = self.snap_time(to_t(pos.x), pps, None);
                    self.playhead = t.clamp(0.0, total);
                }
            }
            Some(Drag::Trim {
                id,
                left,
                orig_timeline_start,
                start,
                end,
                grab_t,
            }) => {
                if let (Some(index), Some(pos)) = (self.index_of(id), pointer) {
                    let duration = self.sources[self.clips[index].source]
                        .info
                        .as_ref()
                        .map(|i| i.duration)
                        .unwrap_or(end);
                    let speed = self.clips[index].speed;
                    let is_image = self.sources[self.clips[index].source]
                        .info
                        .as_ref()
                        .is_some_and(|i| i.is_image);
                    // Pointer movement is timeline time; source points move
                    // `speed` times as far.
                    let dt = (to_t(pos.x) - grab_t) * speed;
                    // A trim stops at the clips before and after it on its tracks.
                    let (free_from, free_to) = self.free_span(index);
                    if left {
                        let lowest = if is_image { f64::MIN } else { 0.0 };
                        let new_start = (start + dt)
                            .clamp(lowest, end - MIN_CLIP)
                            .max(start - (orig_timeline_start - free_from).max(0.0) * speed);
                        let delta = (new_start - start) / speed;
                        self.clips[index].start = new_start;
                        self.clips[index].timeline_start = (orig_timeline_start + delta).max(0.0);
                        if is_image && new_start < 0.0 {
                            // Stills have no source time; keep `start` at zero.
                            self.clips[index].end = end - new_start;
                            self.clips[index].start = 0.0;
                        }
                    } else {
                        let mut longest = if is_image { f64::MAX } else { duration };
                        if free_to.is_finite() {
                            longest = longest.min(start + (free_to - orig_timeline_start) * speed);
                        }
                        self.clips[index].end = (end + dt).clamp(start + MIN_CLIP, longest.max(start + MIN_CLIP));
                    }
                    self.frame_key = None;
                }
            }
            Some(Drag::Zoom {
                id,
                index,
                part,
                anchor_t,
                orig,
            }) => {
                if let (Some(ci), Some(pos)) = (self.index_of(id), pointer) {
                    let clip = &mut self.clips[ci];
                    let speed = clip.speed.max(0.01);
                    let (lo, hi) = (clip.start, clip.end);
                    if let Some(fx) = clip.screen.as_mut() {
                        if index < fx.zooms.len() {
                            // Neighbours bound the zoom.
                            let before = if index > 0 { fx.zooms[index - 1].end } else { lo };
                            let after = fx.zooms.get(index + 1).map(|z| z.start).unwrap_or(hi);
                            let dt = (to_t(pos.x) - anchor_t) * speed;
                            let z = &mut fx.zooms[index];
                            match part {
                                0 => {
                                    let len = orig.1 - orig.0;
                                    let start = (orig.0 + dt).clamp(before, (after - len).max(before));
                                    z.start = start;
                                    z.end = start + len;
                                }
                                1 => z.start = (orig.0 + dt).clamp(before, z.end - 0.3),
                                _ => z.end = (orig.1 + dt).clamp(z.start + 0.3, after),
                            }
                        }
                    }
                    self.frame_key = None;
                }
            }
            Some(Drag::Move {
                id,
                anchor_t,
                orig_start,
                orig_v,
                orig_a,
                is_audio_drag,
            }) => {
                if let (Some(index), Some(pos)) = (self.index_of(id), pointer) {
                    let clip_len = self.clips[index].len();
                    let raw_start = (orig_start + (to_t(pos.x) - anchor_t)).max(0.0);
                    let snapped = self.snap_clip_start(raw_start, clip_len, pps, id);
                    self.clips[index].timeline_start = snapped;

                    if !is_audio_drag {
                        if let Some((vi, _)) = v_lanes
                            .iter()
                            .enumerate()
                            .find(|(_, lr)| pos.y >= lr.top() && pos.y <= lr.bottom())
                        {
                            if !self.is_video_track_locked(vi) {
                                self.clips[index].v_track = vi;
                            }
                        }
                    } else if let Some((ai, _)) = a_lanes
                        .iter()
                        .enumerate()
                        .find(|(_, lr)| pos.y >= lr.top() && pos.y <= lr.bottom())
                    {
                        if !self.is_audio_track_locked(ai) {
                            self.clips[index].a_track = ai;
                        }
                    }

                    if released {
                        let c = self.clips[index].clone();
                        let has_audio = self.clip_has_audio(&c);
                        let placed = self.non_overlapping_start(
                            c.v_track,
                            c.a_track,
                            self.clip_has_video(&c),
                            has_audio,
                            c.timeline_start,
                            c.len(),
                            c.id,
                        );
                        self.clips[index].timeline_start = placed;
                        self.after_edit();
                    }
                    let _ = (orig_v, orig_a);
                }
            }
            None => {}
        }
        if released && self.drag.is_some() {
            if matches!(self.drag, Some(Drag::Trim { .. } | Drag::Zoom { .. })) {
                self.after_edit();
            }
            self.drag = None;
        }

        // Timeline markers (colored flags on the ruler, ranges as bars)
        for marker in &self.markers {
            let mx = to_x(marker.t);
            let color = marker.color.color();
            if marker.duration > 0.0 {
                let mx2 = to_x(marker.t + marker.duration);
                if mx2 >= x0 && mx <= rect.right() {
                    ruler_painter.rect_filled(
                        Rect::from_min_max(
                            pos2(mx.max(x0), ruler.top() + 1.0),
                            pos2(mx2.min(rect.right()), ruler.top() + 7.0),
                        ),
                        CornerRadius::same(1),
                        color.gamma_multiply(0.55),
                    );
                }
            }
            if mx >= x0 && mx <= rect.right() {
                ruler_painter.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(mx - 4.0, ruler.top() + 1.0),
                        pos2(mx + 4.0, ruler.top() + 1.0),
                        pos2(mx + 4.0, ruler.top() + 7.0),
                        pos2(mx, ruler.top() + 11.0),
                        pos2(mx - 4.0, ruler.top() + 7.0),
                    ],
                    color,
                    Stroke::NONE,
                ));
                if !marker.name.is_empty() && self.pps > 20.0 {
                    ruler_painter.text(
                        pos2(mx + 6.0, ruler.top() + 1.0),
                        Align2::LEFT_TOP,
                        &marker.name,
                        FontId::proportional(9.5),
                        color,
                    );
                }
            }
        }
        // In / Out range
        if self.in_point.is_some() || self.out_point.is_some() {
            let a = self.in_point.unwrap_or(0.0);
            let b = self.out_point.unwrap_or(total);
            let (xa, xb) = (to_x(a).max(x0), to_x(b).min(rect.right()));
            if xb > xa {
                ruler_painter.rect_filled(
                    Rect::from_min_max(pos2(xa, ruler.bottom() - 5.0), pos2(xb, ruler.bottom())),
                    CornerRadius::ZERO,
                    p.muted.gamma_multiply(0.6),
                );
                track_painter.rect_filled(
                    Rect::from_min_max(
                        pos2(xa, clips_view.top()),
                        pos2(xb, clips_view.bottom()),
                    ),
                    CornerRadius::ZERO,
                    Color32::from_white_alpha(8),
                );
            }
        }

        // The playhead, across the ruler and every track.
        let x = to_x(self.playhead);
        if x >= x0 - 1.0 && x <= rect.right() {
            track_painter.line_segment(
                [
                    pos2(x, clips_view.top()),
                    pos2(x, clips_view.bottom()),
                ],
                Stroke::new(1.5, p.playhead),
            );
            ruler_painter.line_segment(
                [pos2(x, ruler.top() + 5.0), pos2(x, ruler.bottom())],
                Stroke::new(1.5, p.playhead),
            );
            painter
                .with_clip_rect(ruler_view.expand2(vec2(6.0, 0.0)))
                .add(egui::Shape::convex_polygon(
                vec![
                    pos2(x - 5.5, ruler.top()),
                    pos2(x + 5.5, ruler.top()),
                    pos2(x + 5.5, ruler.top() + 7.0),
                    pos2(x, ruler.top() + 13.0),
                    pos2(x - 5.5, ruler.top() + 7.0),
                ],
                p.playhead,
                Stroke::NONE,
            ));
        }

        if self.clips.is_empty() {
            track_painter.text(
                pos2(x0 + 14.0, v_lanes[0].center().y),
                Align2::LEFT_CENTER,
                "Drop media or click + in the Project panel · Use +V / +A to add tracks",
                FontId::proportional(12.0),
                p.muted_dim,
            );
        }
    }

    // -----------------------------------------------------------------
    // Export
    // -----------------------------------------------------------------

    fn poll_export(&mut self, events: &mut Vec<EditorEvent>) {
        if let ExportState::Running(handle) = &self.export {
            if let Ok(result) = handle.done.try_recv() {
                if let Ok(path) = &result {
                    events.push(EditorEvent::Exported(path.clone(), self.total()));
                }
                self.export = ExportState::Done(result);
            }
        }
    }

    /// Whether a clip comes from a recording with its pointer and keys
    /// recorded, so the camera can follow the cursor.
    fn has_tracked_clips(&self) -> bool {
        self.clips.iter().any(|c| {
            self.sources
                .get(c.source)
                .is_some_and(|s| s.events.as_ref().is_some_and(|e| !e.is_empty()))
        })
    }

    fn project_size(&self) -> (u32, u32) {
        let (sw, sh) = self
            .clips
            .first()
            .and_then(|c| self.sources[c.source].info.as_ref())
            .map(|i| (i.width.max(2), i.height.max(2)))
            .unwrap_or((1920, 1080));
        match self.aspect_ratio.ratio() {
            None => match self.resolution.height() {
                Some(target) if target < sh => {
                    let width = (sw as f64 * target as f64 / sh as f64).round() as u32;
                    ((width / 2 * 2).max(2), (target / 2 * 2).max(2))
                }
                _ => ((sw / 2 * 2).max(2), (sh / 2 * 2).max(2)),
            },
            Some((rw, rh)) => {
                let short_base = match self.resolution {
                    Resolution::Source => sw.min(sh).max(480).min(1080),
                    Resolution::P2160 => 2160,
                    Resolution::P1440 => 1440,
                    Resolution::P1080 => 1080,
                    Resolution::P720 => 720,
                    Resolution::P480 => 480,
                };
                if rw >= rh {
                    let h = (short_base / 2 * 2).max(2);
                    let w = (h as f64 * rw as f64 / rh as f64).round() as u32;
                    ((w / 2 * 2).max(2), h)
                } else {
                    let w = (short_base / 2 * 2).max(2);
                    let h = (w as f64 * rh as f64 / rw as f64).round() as u32;
                    (w, (h / 2 * 2).max(2))
                }
            }
        }
    }

    /// Timeline range the export covers.
    fn export_range(&self) -> (f64, f64) {
        let total = self.total();
        if self.export_in_out {
            let a = self.in_point.unwrap_or(0.0).clamp(0.0, total);
            let b = self.out_point.unwrap_or(total).clamp(a, total);
            if b - a > 0.05 {
                return (a, b);
            }
        }
        (0.0, total)
    }

    fn start_export(&mut self, ctx: &egui::Context) {
        let Some(first) = self
            .clips
            .first()
            .map(|c| self.sources[c.source].path.clone())
        else {
            return;
        };
        let format = self.export_format;
        let suggested = export::default_output(&first, format);
        let mut dialog = rfd::FileDialog::new()
            .set_title("Export")
            .add_filter(format.label(), &[format.extension()])
            .set_file_name(file_name(&suggested));
        if let Some(dir) = suggested.parent().filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(mut output) = dialog.save_file() else {
            return;
        };
        if !output
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(format.extension()))
        {
            output.set_extension(format.extension());
        }
        if self.sources.iter().any(|s| s.path == output) {
            self.export = ExportState::Done(Err(
                "Choose a different file name; this one is used by a clip in the project.".into(),
            ));
            return;
        }

        let (width, height) = self.project_size();
        let captions = self.captions_for_export();
        let mut timeline = self.render_timeline(self.export_fps);
        timeline.captions = captions;
        let job = ExportJob {
            timeline,
            range: self.export_range(),
            width,
            height,
            format,
            quality: self.quality,
            output,
        };
        self.export = match export::start(job, ctx.clone()) {
            Ok(handle) => ExportState::Running(handle),
            Err(err) => ExportState::Done(Err(format!("{err:#}"))),
        };
    }

    /// Saves the Program monitor frame at the playhead as a PNG.
    fn export_frame(&mut self) {
        if self.clips.is_empty() {
            return;
        }
        let suggested = util::timestamped_path(&util::screenshots_dir(), "png");
        let mut dialog = rfd::FileDialog::new()
            .set_title("Export frame")
            .add_filter("PNG image", &["png"])
            .set_file_name(file_name(&suggested));
        if let Some(dir) = suggested.parent().filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(mut output) = dialog.save_file() else {
            return;
        };
        if output.extension().is_none() {
            output.set_extension("png");
        }
        let t = self
            .playhead
            .min((self.total() - 1.0 / self.export_fps as f64).max(0.0));
        let captions = self.captions_for_export();
        let mut tl = self.render_timeline(self.export_fps);
        tl.captions = captions;
        self.notice = Some(
            match export::export_frame(&tl, t, self.project_size(), &output) {
                Ok(()) => format!("Frame saved to {}", file_name(&output)),
                Err(err) => format!("Could not export the frame: {err:#}"),
            },
        );
    }

    fn export_dialog(&mut self, ctx: &egui::Context) {
        if matches!(self.export, ExportState::Closed) {
            return;
        }
        let p = pal();
        let mut close = false;
        let mut start = false;
        let mut export_frame = false;
        let mut open: Option<(PathBuf, bool)> = None;
        let (w, h) = self.project_size();

        let modal = egui::Modal::new(egui::Id::NULL.with("export-dialog"))
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                ui.set_width(390.0);
                match &self.export {
                    ExportState::Settings => {
                        if self.export_formats.is_empty() {
                            self.export_formats = ExportFormat::available();
                            if !self.export_formats.contains(&self.export_format) {
                                if let Some(first) = self.export_formats.first() {
                                    self.export_format = *first;
                                }
                            }
                        }
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Export")
                                    .size(15.0)
                                    .family(theme::bold())
                                    .color(p.text),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(self.export_format.short())
                                        .font(FontId::monospace(11.0))
                                        .color(p.muted),
                                );
                            });
                        });
                        ui.add_space(10.0);
                        ui.label(RichText::new("Preset").size(11.5).color(p.muted));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                            for (label, ratio, res) in [
                                ("YouTube 1080p", AspectRatio::Ratio16x9, Resolution::P1080),
                                ("YouTube 4K", AspectRatio::Ratio16x9, Resolution::P2160),
                                (
                                    "Shorts · Reels · TikTok",
                                    AspectRatio::Ratio9x16,
                                    Resolution::P1080,
                                ),
                                ("Square 1080", AspectRatio::Ratio1x1, Resolution::P1080),
                                ("Original", AspectRatio::Auto, Resolution::Source),
                            ] {
                                let active = self.aspect_ratio == ratio && self.resolution == res;
                                if inspector::chip(ui, label, active).clicked() {
                                    self.aspect_ratio = ratio;
                                    self.resolution = res;
                                    // In another shape a screen recording is
                                    // cropped and the camera follows the cursor.
                                    if ratio != AspectRatio::Auto && self.has_tracked_clips() {
                                        self.scale_mode = ScaleMode::Fill;
                                    }
                                    if ratio != AspectRatio::Auto
                                        && matches!(
                                            self.export_format,
                                            ExportFormat::Mp3
                                                | ExportFormat::Wav
                                                | ExportFormat::M4a
                                        )
                                    {
                                        self.export_format = ExportFormat::H264;
                                    }
                                    self.frame_key = None;
                                }
                            }
                        });
                        ui.add_space(10.0);
                        ui.label(RichText::new("Format").size(11.5).color(p.muted));
                        let formats: Vec<(ExportFormat, &str)> = self
                            .export_formats
                            .iter()
                            .map(|f| (*f, f.label()))
                            .collect();
                        select_enum(
                            ui,
                            "export_format",
                            self.export_format.label(),
                            &formats,
                            &mut self.export_format,
                        );
                        if self.export_format.has_video() {
                            ui.add_space(10.0);
                            ui.columns(2, |cols| {
                                cols[0]
                                    .label(RichText::new("Aspect Ratio").size(11.5).color(p.muted));
                                let ratio_opts: Vec<(AspectRatio, &str)> =
                                    AspectRatio::ALL.iter().map(|r| (*r, r.label())).collect();
                                select_enum(
                                    &mut cols[0],
                                    "export_aspect_ratio",
                                    self.aspect_ratio.label(),
                                    &ratio_opts,
                                    &mut self.aspect_ratio,
                                );
                                cols[1]
                                    .label(RichText::new("Resolution").size(11.5).color(p.muted));
                                let res_opts = self.resolution_options();
                                let res_pairs: Vec<(Resolution, &str)> =
                                    res_opts.iter().map(|(r, _, l)| (*r, *l)).collect();
                                let res_label = res_pairs
                                    .iter()
                                    .find(|(r, _)| *r == self.resolution)
                                    .map(|(_, l)| *l)
                                    .unwrap_or("Original");
                                select_enum(
                                    &mut cols[1],
                                    "export_resolution",
                                    res_label,
                                    &res_pairs,
                                    &mut self.resolution,
                                );
                            });
                            ui.add_space(10.0);
                            ui.label(RichText::new("Clip Scaling").size(11.5).color(p.muted));
                            segmented(
                                ui,
                                "export_scale_mode",
                                &mut self.scale_mode,
                                &ScaleMode::ALL.map(|m| (m, None, m.label())),
                            );
                            if self.scale_mode == ScaleMode::Fill && self.has_tracked_clips() {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(
                                        "Screen recordings are framed around the cursor.",
                                    )
                                    .size(11.0)
                                    .color(p.muted),
                                );
                            }
                            ui.add_space(10.0);
                            ui.label(RichText::new("Frame rate").size(11.5).color(p.muted));
                            segmented(
                                ui,
                                "export_fps",
                                &mut self.export_fps,
                                &[
                                    (24u32, None, "24"),
                                    (25, None, "25"),
                                    (30, None, "30"),
                                    (50, None, "50"),
                                    (60, None, "60"),
                                ],
                            );
                        }
                        if !matches!(self.export_format, ExportFormat::Wav | ExportFormat::Gif) {
                            ui.add_space(10.0);
                            ui.label(RichText::new("Quality").size(11.5).color(p.muted));
                            segmented(
                                ui,
                                "export_quality",
                                &mut self.quality,
                                &ExportQuality::ALL.map(|q| (q, None, q.label())),
                            );
                        }
                        ui.add_space(10.0);
                        ui.label(RichText::new("Range").size(11.5).color(p.muted));
                        let has_range = self.in_point.is_some() || self.out_point.is_some();
                        if !has_range {
                            self.export_in_out = false;
                        }
                        ui.add_enabled_ui(has_range, |ui| {
                            segmented(
                                ui,
                                "export_range",
                                &mut self.export_in_out,
                                &[(false, None, "Entire Sequence"), (true, None, "In to Out")],
                            );
                        })
                        .response
                        .on_disabled_hover_text(
                            "Set In (I) and Out (O) points on the timeline to export a range.",
                        );
                        ui.add_space(10.0);
                        let (a, b) = self.export_range();
                        let detail = if self.export_format.has_video() {
                            format!(
                                "{w}×{h} · {} fps · {}",
                                self.export_fps,
                                fmt_time(b - a, false)
                            )
                        } else {
                            format!("48 kHz stereo · {}", fmt_time(b - a, false))
                        };
                        prop_row(ui, "Output", &detail);
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let third =
                                (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
                            if button_sized(ui, None, "Cancel", ButtonKind::Secondary, third, 32.0)
                                .clicked()
                            {
                                close = true;
                            }
                            if button_sized(
                                ui,
                                Some(Icon::Image),
                                "Frame",
                                ButtonKind::Secondary,
                                third,
                                32.0,
                            )
                            .on_hover_text("Save the frame at the playhead as a PNG")
                            .clicked()
                            {
                                export_frame = true;
                            }
                            if button_sized(
                                ui,
                                Some(Icon::Export),
                                "Export…",
                                ButtonKind::Primary,
                                third,
                                32.0,
                            )
                            .clicked()
                            {
                                start = true;
                            }
                        });
                    }
                    ExportState::Running(handle) => {
                        ui.label(
                            RichText::new("Rendering Sequence…")
                                .size(15.0)
                                .family(theme::bold())
                                .color(p.text),
                        );
                        ui.label(
                            RichText::new(file_name(&handle.output))
                                .size(12.0)
                                .color(p.muted),
                        );
                        ui.add_space(14.0);
                        let fraction = handle.fraction();
                        ui.add(
                            egui::ProgressBar::new(fraction)
                                .fill(p.accent)
                                .desired_height(8.0)
                                .corner_radius(CornerRadius::same(2)),
                        );
                        ui.add_space(6.0);
                        let eta = handle
                            .remaining()
                            .map(|secs| format!(" · about {} left", fmt_time(secs.ceil(), false)))
                            .unwrap_or_default();
                        ui.label(
                            RichText::new(format!("{:.0}% complete{eta}", fraction * 100.0))
                                .font(FontId::monospace(11.5))
                                .color(p.timecode),
                        );
                        ui.add_space(12.0);
                        if wide_button(
                            ui,
                            Some(Icon::Close),
                            "Cancel export",
                            ButtonKind::Secondary,
                            30.0,
                        )
                        .clicked()
                        {
                            handle.cancel();
                        }
                    }
                    ExportState::Done(Ok(path)) => {
                        ui.label(
                            RichText::new("Export Complete")
                                .size(15.0)
                                .family(theme::bold())
                                .color(p.success_text),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "{} · {}",
                                    file_name(path),
                                    util::human_size(
                                        std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
                                    )
                                ))
                                .size(12.0)
                                .color(p.muted),
                            )
                            .truncate(),
                        );
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let third =
                                (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
                            if button_sized(
                                ui,
                                Some(Icon::Play),
                                "Play",
                                ButtonKind::Primary,
                                third,
                                30.0,
                            )
                            .clicked()
                            {
                                open = Some((path.clone(), false));
                            }
                            if button_sized(
                                ui,
                                Some(Icon::Folder),
                                "Show",
                                ButtonKind::Secondary,
                                third,
                                30.0,
                            )
                            .clicked()
                            {
                                open = Some((path.clone(), true));
                            }
                            if button_sized(ui, None, "Done", ButtonKind::Secondary, third, 30.0)
                                .clicked()
                            {
                                close = true;
                            }
                        });
                    }
                    ExportState::Done(Err(err)) => {
                        ui.label(
                            RichText::new("Export Failed")
                                .size(15.0)
                                .family(theme::bold())
                                .color(p.danger_text),
                        );
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(RichText::new(err).size(12.0).color(p.text_soft))
                                .selectable(true)
                                .wrap(),
                        );
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                            if button_sized(ui, None, "Close", ButtonKind::Secondary, half, 30.0)
                                .clicked()
                            {
                                close = true;
                            }
                            if button_sized(
                                ui,
                                Some(Icon::Refresh),
                                "Try again",
                                ButtonKind::Primary,
                                half,
                                30.0,
                            )
                            .clicked()
                            {
                                self.export = ExportState::Settings;
                            }
                        });
                    }
                    ExportState::Closed => {}
                }
            });

        if modal.should_close() && !self.is_exporting() {
            close = true;
        }
        if start {
            self.start_export(ctx);
        } else if export_frame {
            self.export = ExportState::Closed;
            self.export_frame();
        } else if close {
            self.export = ExportState::Closed;
        }
        if let Some((path, reveal)) = open {
            let result = if reveal {
                crate::shell::reveal_path(&path)
            } else {
                crate::shell::open_path(&path)
            };
            if let Err(err) = result {
                self.notice = Some(format!("{err:#}"));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Panel primitives and helpers
// ---------------------------------------------------------------------------

/// Actions from a clip's right-click menu.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ClipMenu {
    Split,
    Copy,
    Duplicate,
    Delete,
    RippleDelete,
    Speed(f64),
    Transition(fx::TransitionKind, bool),
    ClearTransitions,
    EnhanceVoice,
    ToggleMute,
    TogglePicture,
    ResetEffects,
    RemovePauses,
}

fn clip_menu(
    ui: &mut egui::Ui,
    clip: &Clip,
    has_sound: bool,
    action: &mut Option<(u64, ClipMenu)>,
) {
    let mut pick = |a: ClipMenu| *action = Some((clip.id, a));
    if ui.button("Split at Playhead").clicked() {
        pick(ClipMenu::Split);
    }
    if ui.button("Copy").clicked() {
        pick(ClipMenu::Copy);
    }
    if ui.button("Duplicate").clicked() {
        pick(ClipMenu::Duplicate);
    }
    ui.separator();
    ui.menu_button("Speed", |ui| {
        for (label, speed) in [
            ("25%", 0.25),
            ("50%", 0.5),
            ("100%", 1.0),
            ("150%", 1.5),
            ("200%", 2.0),
            ("400%", 4.0),
        ] {
            if ui
                .selectable_label((clip.speed - speed).abs() < 1e-6, label)
                .clicked()
            {
                pick(ClipMenu::Speed(speed));
            }
        }
    });
    ui.menu_button("Add Transition", |ui| {
        for kind in [
            fx::TransitionKind::CrossDissolve,
            fx::TransitionKind::DipToBlack,
            fx::TransitionKind::DipToWhite,
            fx::TransitionKind::SlideLeft,
            fx::TransitionKind::WipeLeft,
            fx::TransitionKind::ZoomIn,
        ] {
            ui.menu_button(kind.label(), |ui| {
                if ui.button("At Start").clicked() {
                    pick(ClipMenu::Transition(kind, false));
                }
                if ui.button("At End").clicked() {
                    pick(ClipMenu::Transition(kind, true));
                }
            });
        }
        ui.label(RichText::new("More in the Effects tab").size(10.5));
    });
    if (clip.transition_in.is_some() || clip.transition_out.is_some())
        && ui.button("Remove Transitions").clicked()
    {
        pick(ClipMenu::ClearTransitions);
    }
    if has_sound {
        if ui
            .button("Remove Pauses")
            .on_hover_text("Cut out the quiet moments longer than 0.7 s")
            .clicked()
        {
            pick(ClipMenu::RemovePauses);
        }
        if ui.button("Enhance Voice").clicked() {
            pick(ClipMenu::EnhanceVoice);
        }
        if ui
            .button(if clip.muted { "Unmute" } else { "Mute" })
            .clicked()
        {
            pick(ClipMenu::ToggleMute);
        }
    }
    if ui
        .button(if clip.video_on {
            "Hide Picture"
        } else {
            "Show Picture"
        })
        .clicked()
    {
        pick(ClipMenu::TogglePicture);
    }
    if ui.button("Reset All Effects").clicked() {
        pick(ClipMenu::ResetEffects);
    }
    ui.separator();
    if ui.button("Delete").clicked() {
        pick(ClipMenu::Delete);
    }
    if ui.button("Ripple Delete").clicked() {
        pick(ClipMenu::RippleDelete);
    }
}

/// Splits `clip` at `source_time` into two clips; the right half gets `id`.
/// Keyframes move with the picture, and fades and transitions stay on the
/// edge they belong to.
fn split_clip(clip: &Clip, source_time: f64, id: u64) -> (Clip, Clip) {
    let mut left = clip.clone();
    let mut right = clip.clone();
    let cut = ((source_time - clip.start) / clip.speed.max(0.01)) as f32;
    left.end = source_time;
    left.transition_out = None;
    left.vfx.fade_out = 0.0;
    left.afx.fade_out = 0.0;
    // Keyframes past the new end are kept: they shape the animation up to
    // the cut and return if the clip is extended again.

    right.id = id;
    right.start = source_time;
    right.timeline_start = clip.timeline_start + cut as f64;
    right.transition_in = None;
    right.vfx.fade_in = 0.0;
    right.afx.fade_in = 0.0;
    for anim in right.vfx.anims_mut() {
        if anim.animated() {
            // Keep the value at the cut so the right half starts where the
            // left half ends.
            let at_cut = anim.at(cut as f64);
            anim.shift_keys(cut);
            if anim.keys.first().is_none_or(|k| k.t > 1e-3) {
                anim.set_key(0.0, at_cut);
            }
        }
    }
    let mut volume = fx::Anim {
        value: clip.volume,
        keys: std::mem::take(&mut right.afx.volume_keys),
    };
    if volume.animated() {
        let at_cut = volume.at(cut as f64);
        volume.shift_keys(cut);
        if volume.keys.first().is_none_or(|k| k.t > 1e-3) {
            volume.set_key(0.0, at_cut);
        }
    }
    right.afx.volume_keys = volume.keys;
    (left, right)
}

/// Writes `bytes` to a temporary file next to `path`, then renames it into
/// place, so a crash never leaves a half-written project.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("save")
    ));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).or_else(|_| {
        // Windows cannot rename over an open file; fall back to a copy.
        std::fs::copy(&tmp, path)?;
        std::fs::remove_file(&tmp)
    })
}

fn nle_section(ui: &mut egui::Ui, title: &str) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), p.panel_header);
    disclosure(
        ui.painter(),
        pos2(rect.left() + 11.0, rect.center().y),
        true,
        p.text_soft,
    );
    ui.painter().text(
        pos2(rect.left() + 20.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::new(11.5, theme::bold()),
        p.text_soft,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            pos2(rect.right() - 12.0, rect.center().y),
            Vec2::splat(14.0),
        ),
        Icon::Stopwatch,
        p.muted_dim,
    );
    ui.add_space(4.0);
}

/// A small open (▾) or closed (▸) triangle centred on `center`.
fn disclosure(painter: &egui::Painter, center: egui::Pos2, open: bool, color: Color32) {
    let points = if open {
        vec![
            center + vec2(-4.0, -2.5),
            center + vec2(4.0, -2.5),
            center + vec2(0.0, 3.0),
        ]
    } else {
        vec![
            center + vec2(-2.5, -4.0),
            center + vec2(3.0, 0.0),
            center + vec2(-2.5, 4.0),
        ]
    };
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

fn prop_row(ui: &mut egui::Ui, label: &str, value: &str) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.set_height(20.0);
        ui.label(RichText::new(label).size(11.5).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .font(FontId::monospace(11.5))
                    .color(p.text_soft),
            );
        });
    });
}

fn toggle_icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    active: bool,
    size: f32,
) -> egui::Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hovered = resp.hovered() && ui.is_enabled();
    // A switch that is on shows the pressed fill, its glyph in the text
    // color.
    if active {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(theme::RADIUS),
            if hovered { p.border_hi.gamma_multiply(1.2) } else { p.surface_active },
        );
    } else if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme::RADIUS), p.surface_hover);
    }
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat((size * 0.66).round())),
        icon,
        if !ui.is_enabled() {
            p.muted_dim
        } else if active || hovered {
            p.text
        } else {
            p.muted
        },
    );
    resp.on_hover_text(tooltip)
}

fn drop_zone(ui: &mut egui::Ui) -> bool {
    let p = pal();
    let avail = ui.available_size();
    let (rect, resp) = ui.allocate_exact_size(vec2(avail.x, avail.y.max(120.0)), Sense::click());
    let hovered = resp.hovered();
    let r = rect.shrink(6.0);
    if hovered {
        ui.painter()
            .rect_filled(r, CornerRadius::same(theme::RADIUS), p.panel_header);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let shapes = egui::Shape::dashed_line(
        &[
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.left_top(),
        ],
        Stroke::new(1.0, if hovered { p.accent } else { p.border_hi }),
        5.0,
        4.0,
    );
    ui.painter().extend(shapes);
    let center = rect.center();
    icons::paint(
        ui.painter(),
        Rect::from_center_size(center - vec2(0.0, 22.0), Vec2::splat(22.0)),
        Icon::Import,
        if hovered { p.accent_hi } else { p.muted },
    );
    ui.painter().text(
        center + vec2(0.0, 4.0),
        Align2::CENTER_CENTER,
        "Click or drop media to import",
        FontId::proportional(12.5),
        if hovered { p.text } else { p.text_soft },
    );
    ui.painter().text(
        center + vec2(0.0, 22.0),
        Align2::CENTER_CENTER,
        "MP4, MOV, MKV, PNG, JPG",
        FontId::proportional(11.0),
        p.muted_dim,
    );
    resp.clicked()
}

/// The ink of a clip's name: light on the clip's label color, dark on the
/// lighter fill of a selected clip.
fn clip_ink(selected: bool) -> Color32 {
    if selected {
        Color32::from_rgb(0x12, 0x16, 0x1C)
    } else {
        Color32::from_gray(0xE4)
    }
}

fn fit_size(image: Vec2, area: Vec2) -> Vec2 {
    let scale = (area.x / image.x.max(1.0)).min(area.y / image.y.max(1.0));
    image * scale
}

fn nearest_thumb(thumbs: &[(f64, TextureHandle)], t: f64) -> &TextureHandle {
    let index = thumbs
        .partition_point(|(time, _)| *time <= t)
        .saturating_sub(1);
    &thumbs[index.min(thumbs.len() - 1)].1
}

fn pill_choice(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    active_color: Color32,
) -> egui::Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 20.0), Sense::click());
    let hovered = resp.hovered();
    let fill = if active {
        active_color
    } else if hovered {
        p.surface_hover
    } else {
        p.surface_elevated
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(2),
        fill,
        Stroke::new(1.0, if active { active_color } else { p.border }),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(10.0, theme::bold()),
        if active { theme::ink_on(active_color) } else { p.muted },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// "00:01:05.40": hours, minutes, seconds and hundredths.
pub fn fmt_timecode(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    let whole = seconds.floor() as u64;
    let (h, m, s) = (whole / 3600, (whole % 3600) / 60, whole % 60);
    let cs = ((seconds - whole as f64) * 100.0).floor() as u64;
    format!("{h:02}:{m:02}:{s:02}.{cs:02}")
}

/// "1:05.40" (with fraction) or "1:05".
pub fn fmt_time(seconds: f64, fraction: bool) -> String {
    let seconds = seconds.max(0.0);
    let whole = seconds.floor() as u64;
    let (h, m, s) = (whole / 3600, (whole % 3600) / 60, whole % 60);
    let base = if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    };
    if fraction {
        format!(
            "{base}.{:02}",
            ((seconds - whole as f64) * 100.0).floor() as u64
        )
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_times() {
        assert_eq!(fmt_time(65.4, true), "1:05.40");
        assert_eq!(fmt_time(3725.0, false), "1:02:05");
        assert_eq!(fmt_timecode(65.4), "00:01:05.40");
    }

    #[test]
    fn multitrack_overlay_respects_v_track_priority_and_visibility() {
        let mut ed = Editor::new(&egui::Context::default());
        ed.clips = vec![
            Clip::new(1, 0, 0.0, 5.0, 0.0),
            Clip {
                v_track: 1,
                a_track: 1,
                ..Clip::new(2, 1, 0.0, 2.0, 1.0)
            },
        ];
        // At t=1.5 both V1 and V2 cover playhead; V2 wins
        assert_eq!(ed.locate(1.5).map(|(i, _)| ed.clips[i].id), Some(2));
        // Hiding V2 eye falls back cleanly to V1
        ed.video_tracks[1].active = false;
        assert_eq!(ed.locate(1.5).map(|(i, _)| ed.clips[i].id), Some(1));
        assert!((ed.total() - 5.0).abs() < 1e-9);
    }

    /// A clip that starts before the part of the timeline in view is cut at
    /// the track headers and never drawn over them.
    #[test]
    fn clips_stay_clear_of_the_track_headers() {
        // The editor and a whole egui pass need more than a test thread's stack.
        std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn(draw_a_clip_scrolled_past_its_start)
            .unwrap()
            .join()
            .unwrap();
    }

    fn draw_a_clip_scrolled_past_its_start() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut ed = Editor::new(&ctx);
        ed.sources.push(Source {
            name: "clip.mp4".into(),
            path: PathBuf::from("clip.mp4"),
            info: Some(MediaInfo {
                duration: 20.0,
                width: 1280,
                height: 720,
                fps: 30.0,
                has_audio: true,
                is_image: false,
                has_video: true,
            }),
            error: None,
            thumbs: Vec::new(),
            wave: vec![0.5; 400],
            add_when_ready: false,
            generated: None,
            generated_size: (0, 0),
            events: None,
            auto_screen: None,
        });
        ed.clips = vec![Clip::new(1, 0, 0.0, 20.0, 0.0)];
        ed.selected = Some(1);
        ed.fit_pending = false;
        ed.pps = 50.0;
        ed.scroll = 5.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 320.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| ed.timeline_canvas(ui));
        output.textures_delta.clear();
        let p = pal();
        let clip_colors = [p.clip_video, p.clip_video_head, p.clip_audio];
        let mut clip_shapes = 0;
        for clipped in &output.shapes {
            if let egui::Shape::Rect(shape) = &clipped.shape {
                if !clip_colors.contains(&shape.fill) {
                    continue;
                }
                let visible = shape.rect.intersect(clipped.clip_rect);
                if visible.width() <= 0.0 || visible.height() <= 0.0 {
                    continue;
                }
                clip_shapes += 1;
                assert!(
                    visible.left() >= HEADER_W - 0.5,
                    "clip paint at x {} reaches into the headers",
                    visible.left()
                );
            }
        }
        assert!(clip_shapes > 0, "the clip was drawn");
        assert!((ed.scroll - 5.0).abs() < 1e-9, "the view stayed where it was");
    }

    #[test]
    fn trims_stop_at_the_neighbouring_clips() {
        let mut ed = Editor::new(&egui::Context::default());
        ed.clips = vec![
            Clip::new(1, 0, 0.0, 2.0, 0.0),
            Clip::new(2, 0, 0.0, 2.0, 3.0),
            Clip::new(3, 0, 0.0, 2.0, 7.0),
        ];
        assert_eq!(ed.free_span(1), (2.0, 7.0));
        assert_eq!(ed.free_span(0), (0.0, 3.0));
        let (from, to) = ed.free_span(2);
        assert_eq!(from, 5.0);
        assert!(to.is_infinite());
        // A clip on another track does not bound it.
        ed.clips[2].v_track = 1;
        ed.clips[2].a_track = 1;
        assert!(ed.free_span(1).1.is_infinite());
    }

    fn media(name: &str, has_video: bool, has_audio: bool) -> Source {
        Source {
            name: name.into(),
            path: PathBuf::from(name),
            info: Some(MediaInfo {
                duration: 20.0,
                width: 1280,
                height: 720,
                fps: 30.0,
                has_audio,
                is_image: false,
                has_video,
            }),
            error: None,
            thumbs: Vec::new(),
            wave: Vec::new(),
            add_when_ready: false,
            generated: None,
            generated_size: (0, 0),
            events: None,
            auto_screen: None,
        }
    }

    /// A ripple closes the gap on the tracks the clip is on: taking out a
    /// title (a picture on V2) moves nothing on V1 or A1.
    #[test]
    fn ripples_stay_on_the_tracks_of_the_clip() {
        let mut ed = Editor::new(&egui::Context::default());
        ed.sources = vec![
            media("talk.mp4", true, true),
            media("title.png", true, false),
        ];
        ed.clips = vec![
            Clip::new(1, 0, 0.0, 5.0, 0.0),
            Clip::new(2, 0, 0.0, 5.0, 5.0),
            Clip {
                v_track: 1,
                ..Clip::new(3, 1, 0.0, 2.0, 1.0)
            },
        ];
        ed.selected = Some(3);
        ed.ripple_delete_selected();
        let starts: Vec<f64> = ed.clips.iter().map(|c| c.timeline_start).collect();
        assert_eq!(starts, [0.0, 5.0]);
        // Taking out the first talk closes its gap.
        ed.selected = Some(1);
        ed.ripple_delete_selected();
        assert_eq!(ed.clips[0].timeline_start, 0.0);
    }

    #[test]
    fn non_overlapping_start_pushes_past_same_track_clip() {
        let mut ed = Editor::new(&egui::Context::default());
        ed.clips = vec![Clip::new(1, 0, 0.0, 4.0, 2.0)];
        let t = ed.non_overlapping_start(0, 0, true, false, 3.0, 2.0, 2);
        assert!((t - 6.0).abs() < 1e-9);
        // On V2 (v_track=1), 3.0 does not overlap V1 and stays at 3.0
        let t_v2 = ed.non_overlapping_start(1, 1, true, false, 3.0, 2.0, 2);
        assert!((t_v2 - 3.0).abs() < 1e-9);
    }

    #[test]
    fn speed_changes_timeline_length_and_source_mapping() {
        let mut clip = Clip::new(1, 0, 2.0, 6.0, 10.0);
        clip.speed = 2.0;
        assert!((clip.len() - 2.0).abs() < 1e-9);
        assert!((clip.timeline_end() - 12.0).abs() < 1e-9);
        assert!((clip.source_time(11.0) - 4.0).abs() < 1e-9);
    }

    #[test]
    fn split_keeps_effects_on_the_right_halves() {
        let mut clip = Clip::new(1, 0, 0.0, 4.0, 0.0);
        clip.vfx.fade_in = 0.5;
        clip.vfx.fade_out = 0.5;
        clip.transition_in = Some(Transition::new(fx::TransitionKind::CrossDissolve));
        clip.vfx.scale.set_key(0.0, 100.0);
        clip.vfx.scale.set_key(4.0, 200.0);
        let (left, right) = split_clip(&clip, 1.0, 2);
        assert_eq!(
            (left.start, left.end, right.start, right.end),
            (0.0, 1.0, 1.0, 4.0)
        );
        assert!((right.timeline_start - 1.0).abs() < 1e-9);
        assert_eq!(left.vfx.fade_out, 0.0);
        assert_eq!(right.vfx.fade_in, 0.0);
        assert!(left.transition_in.is_some() && right.transition_in.is_none());
        // The animation continues seamlessly across the cut.
        assert!((left.vfx.scale.at(1.0) - 125.0).abs() < 1e-3);
        assert!((right.vfx.scale.at(0.0) - 125.0).abs() < 1e-3);
        assert!((right.vfx.scale.at(3.0) - 200.0).abs() < 1e-3);
    }

    #[test]
    fn project_files_round_trip_and_old_versions_load() {
        let v2 = r#"{"version":2,"sources":["a.mp4"],"clips":[{"source":0,"start":1.0,"end":3.0,"timeline_start":0.5,"v_track":1,"a_track":0,"volume":0.5,"muted":false}],"video_tracks":2,"audio_tracks":2}"#;
        let file: ProjectFile = serde_json::from_str(v2).unwrap();
        let clip = &file.clips[0];
        assert_eq!(
            (clip.speed, clip.video_on, clip.audio_on),
            (1.0, true, true)
        );
        assert!(clip.vfx.is_default() && clip.transition_in.is_none());
        assert!(file.markers.is_empty() && file.sequence.is_none());

        let mut ed = Editor::new(&egui::Context::default());
        let mut c = Clip::new(1, 0, 0.0, 2.0, 0.0);
        c.speed = 1.5;
        c.vfx.color.exposure = 0.7;
        c.transition_out = Some(Transition::new(fx::TransitionKind::DipToBlack));
        ed.clips = vec![c];
        ed.add_marker();
        let text = serde_json::to_string(&ed.project_file()).unwrap();
        let back: ProjectFile = serde_json::from_str(&text).unwrap();
        assert_eq!(back.version, PROJECT_VERSION);
        assert_eq!(back.clips[0].speed, 1.5);
        assert_eq!(back.clips[0].vfx.color.exposure, 0.7);
        assert!(back.clips[0].transition_out.is_some());
        assert_eq!(back.markers.len(), 1);
    }

    #[test]
    fn titles_round_trip_through_project_files() {
        let ctx = egui::Context::default();
        let mut ed = Editor::new(&ctx);
        ed.add_generated(Generated::Title(title::Template::LowerThird.spec()));
        ed.add_generated(Generated::Color([1, 2, 3]));
        assert_eq!(ed.clips.len(), 2);
        // The matte overlaps the title, so it goes on the next track up.
        assert_eq!((ed.clips[0].v_track, ed.clips[1].v_track), (0, 1));
        let source = &ed.sources[0];
        assert!(source.path.is_file(), "title rendered to {:?}", source.path);
        assert_eq!(
            source.info.as_ref().map(|i| (i.width, i.height)),
            Some((1920, 1080))
        );

        let file = ed.project_file();
        assert!(matches!(
            file.generated.first(),
            Some(Some(Generated::Title(_)))
        ));
        let text = serde_json::to_string(&file).unwrap();
        let back: ProjectFile = serde_json::from_str(&text).unwrap();
        assert_eq!(back.generated.len(), 2);
        assert!(matches!(
            back.generated[1],
            Some(Generated::Color([1, 2, 3]))
        ));
    }

    thread_local! {
        /// Per-test recovery location, so tests never touch real backups.
        pub(super) static RECOVERY_DIR: std::cell::RefCell<Option<PathBuf>> =
            const { std::cell::RefCell::new(None) };
    }

    #[test]
    fn autosave_recovers_unsaved_work() {
        let dir = std::env::temp_dir().join(format!("scroder-recovery-{}", std::process::id()));
        RECOVERY_DIR.with(|d| *d.borrow_mut() = Some(dir.clone()));
        let ctx = egui::Context::default();
        let mut ed = Editor::new(&ctx);
        ed.add_generated(Generated::Color([9, 9, 9]));
        ed.project_path = Some(PathBuf::from("/projects/demo.srproj"));
        ed.last_autosave = Instant::now() - AUTOSAVE_INTERVAL * 2;
        ed.autosave(&ctx);
        let (file, meta) = recovery_paths().unwrap();
        assert!(file.is_file() && meta.is_file());

        let mut next = Editor::new(&ctx);
        next.check_recovery();
        assert!(next.has_recovery());
        next.recover(&ctx);
        assert_eq!(next.clips.len(), 1);
        assert_eq!(
            next.project_path.as_deref(),
            Some(Path::new("/projects/demo.srproj"))
        );
        assert!(next.has_unsaved_edits());

        next.discard_autosave();
        assert!(!file.exists() && !meta.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

}
