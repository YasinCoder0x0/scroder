//! A lightweight, non-destructive NLE video editor modeled after Adobe Premiere Pro.
//!
//! Docked 4-panel workspace: Project (media bin), Program Monitor (preview +
//! timecode + transport), Effect Controls (trim, volume, actions), and Timeline
//! (vertical tool dock with Selection/Razor tools, V1/A1 track headers,
//! filmstrip + waveform clips, and magnetic snapping).

pub mod export;
mod media;
mod player;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect, RichText,
    Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};

use self::export::{ExportClip, ExportHandle, ExportJob, ExportQuality, ScaleMode};
use self::media::MediaInfo;
use self::player::{AudioPreview, FrameRequest, FrameWorker, VideoStream, PREVIEW_FPS};
use crate::gui::{
    button_sized, command_box, file_name, icon_button_sized, info_note, keycap, segmented,
    select_enum, toggle_row, wide_button, ButtonKind, HoverIf,
};
use crate::icons::{self, Icon};
use crate::media::AspectRatio;
use crate::theme::{self, pal};
use crate::util;

const MIN_CLIP: f64 = 0.1;
const PANEL_GAP: f32 = 4.0;
const SPLITTER_GAP: f32 = 6.0;
const PANEL_TAB_H: f32 = 28.0;
const DEFAULT_BOTTOM_FRAC: f32 = 0.42;
const DEFAULT_INSPECTOR_FRAC: f32 = 0.28;
const DEFAULT_PROJECT_FRAC: f32 = 0.24;
const MIN_TOP_H: f32 = 180.0;
const MIN_BOTTOM_H: f32 = 160.0;
const MIN_INSPECTOR_W: f32 = 200.0;
const MIN_PROGRAM_W: f32 = 240.0;
const MIN_PROJECT_W: f32 = 190.0;
const MIN_TIMELINE_W: f32 = 280.0;
const TOOL_DOCK_W: f32 = 38.0;
const HEADER_W: f32 = 148.0;
const RULER_H: f32 = 26.0;
const VIDEO_H: f32 = 66.0;
const CLIP_HEAD_H: f32 = 17.0;
const LANE_GAP: f32 = 4.0;
const PREVIEW_BOX: (u32, u32) = (1280, 720);

pub const VIDEO_EXTENSIONS: [&str; 9] = [
    "mp4", "mov", "mkv", "webm", "avi", "m4v", "wmv", "flv", "ts",
];

pub const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"];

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

pub fn is_media(path: &Path) -> bool {
    is_video(path) || is_image(path)
}

pub const PROJECT_EXTENSION: &str = "srproj";

pub fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(PROJECT_EXTENSION))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ProjectFile {
    version: u32,
    sources: Vec<String>,
    clips: Vec<ProjectClip>,
    #[serde(default)]
    video_tracks: usize,
    #[serde(default)]
    audio_tracks: usize,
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TrackState {
    locked: bool,
    active: bool,
}

impl TrackState {
    fn new() -> Self {
        Self {
            locked: false,
            active: true,
        }
    }
}

fn one() -> f32 {
    1.0
}

struct Source {
    path: PathBuf,
    name: String,
    info: Option<MediaInfo>,
    error: Option<String>,
    thumbs: Vec<(f64, TextureHandle)>,
    wave: Vec<f32>,
    add_when_ready: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Clip {
    id: u64,
    source: usize,
    start: f64,
    end: f64,
    timeline_start: f64,
    v_track: usize,
    a_track: usize,
    volume: f32,
    muted: bool,
}

impl Clip {
    fn len(&self) -> f64 {
        (self.end - self.start).max(0.0)
    }

    fn timeline_end(&self) -> f64 {
        self.timeline_start + self.len()
    }
}

enum Loaded {
    Info(usize, Result<MediaInfo, String>),
    Thumbs(usize, Vec<(f64, egui::ColorImage)>),
    Wave(usize, Vec<f32>),
}

struct Playing {
    started: Instant,
    origin: f64,
    clip_id: Option<u64>,
    stream: Option<VideoStream>,
    _audio: Option<AudioPreview>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimelineTool {
    Select,
    TrackSelect,
    Razor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActivePanel {
    SourceEffects,
    Program,
    Project,
    Timeline,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectTab {
    Project,
    Shortcuts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    EffectControls,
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
        grab_x: f32,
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Resolution {
    Source,
    P1080,
    P720,
    P480,
}

impl Resolution {
    fn height(self) -> Option<u32> {
        match self {
            Resolution::Source => None,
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
}

pub struct Editor {
    sources: Vec<Source>,
    clips: Vec<Clip>,
    next_id: u64,
    selected: Option<u64>,
    playhead: f64,
    playing: Option<Playing>,
    undo: Vec<Vec<Clip>>,
    redo: Vec<Vec<Clip>>,
    inspector_undo_armed: bool,
    dirty: bool,
    project_path: Option<PathBuf>,

    tool: TimelineTool,
    snap_enabled: bool,
    linked_selection: bool,
    video_tracks: Vec<TrackState>,
    audio_tracks: Vec<TrackState>,
    target_v: usize,
    target_a: usize,
    active_panel: ActivePanel,
    project_tab: ProjectTab,
    inspector_tab: InspectorTab,
    preview_source: Option<usize>,
    markers: Vec<f64>,

    pps: f32,
    scroll: f64,
    timeline_v_scroll: f32,
    fit_pending: bool,
    drag: Option<Drag>,

    frames: FrameWorker,
    preview: Option<TextureHandle>,
    frame_key: Option<(usize, i64)>,
    frame_gen: u64,

    loader_tx: Sender<Loaded>,
    loader_rx: Receiver<Loaded>,

    export: ExportState,
    aspect_ratio: AspectRatio,
    scale_mode: ScaleMode,
    resolution: Resolution,
    export_fps: u32,
    quality: ExportQuality,

    audio_preview: bool,
    preview_muted: bool,
    tools_ok: bool,
    notice: Option<String>,

    // User-adjustable 4-quadrant split ratios (persisted cleanly without SidePanel feedback)
    split_bottom_frac: f32,
    split_inspector_frac: f32,
    split_project_frac: f32,
}

impl Editor {
    pub fn new(ctx: &egui::Context) -> Self {
        let (loader_tx, loader_rx) = mpsc::channel();
        Self {
            sources: Vec::new(),
            clips: Vec::new(),
            next_id: 1,
            selected: None,
            playhead: 0.0,
            playing: None,
            undo: Vec::new(),
            redo: Vec::new(),
            inspector_undo_armed: true,
            dirty: false,
            project_path: None,
            tool: TimelineTool::Select,
            snap_enabled: true,
            linked_selection: true,
            video_tracks: vec![TrackState::new(), TrackState::new()],
            audio_tracks: vec![TrackState::new(), TrackState::new()],
            target_v: 0,
            target_a: 0,
            active_panel: ActivePanel::Timeline,
            project_tab: ProjectTab::Project,
            inspector_tab: InspectorTab::EffectControls,
            preview_source: None,
            markers: Vec::new(),
            pps: 40.0,
            scroll: 0.0,
            timeline_v_scroll: 0.0,
            fit_pending: true,
            drag: None,
            frames: FrameWorker::new(ctx.clone()),
            preview: None,
            frame_key: None,
            frame_gen: 0,
            loader_tx,
            loader_rx,
            export: ExportState::Closed,
            aspect_ratio: AspectRatio::Auto,
            scale_mode: ScaleMode::Fit,
            resolution: Resolution::Source,
            export_fps: 30,
            quality: ExportQuality::Balanced,
            audio_preview: AudioPreview::available(),
            preview_muted: false,
            tools_ok: crate::tools::ffmpeg().is_some() && crate::tools::ffprobe().is_some(),
            notice: None,
            split_bottom_frac: DEFAULT_BOTTOM_FRAC,
            split_inspector_frac: DEFAULT_INSPECTOR_FRAC,
            split_project_frac: DEFAULT_PROJECT_FRAC,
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
        let file = ProjectFile {
            version: 2,
            sources: self
                .sources
                .iter()
                .map(|s| s.path.to_string_lossy().to_string())
                .collect(),
            video_tracks: self.video_tracks.len(),
            audio_tracks: self.audio_tracks.len(),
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
                })
                .collect(),
        };
        let result = serde_json::to_string_pretty(&file)
            .map_err(|e| e.to_string())
            .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()));
        match result {
            Ok(()) => {
                self.project_path = Some(path);
                self.dirty = false;
                self.notice = None;
                true
            }
            Err(err) => {
                self.notice = Some(format!("Could not save the project: {err}"));
                false
            }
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
        for source in &file.sources {
            self.open(PathBuf::from(source), false, ctx);
        }
        let mut seq_cursor = 0.0;
        self.clips = file
            .clips
            .iter()
            .filter(|c| c.source < self.sources.len() && c.end > c.start)
            .map(|c| {
                let ts = c.timeline_start.unwrap_or(seq_cursor).max(0.0);
                seq_cursor = ts + (c.end - c.start);
                Clip {
                    id: {
                        self.next_id += 1;
                        self.next_id
                    },
                    source: c.source,
                    start: c.start,
                    end: c.end,
                    timeline_start: ts,
                    v_track: c.v_track,
                    a_track: c.a_track,
                    volume: c.volume,
                    muted: c.muted,
                }
            })
            .collect();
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
        self.project_path = Some(path.to_path_buf());
        self.fit_pending = true;
    }

    pub fn has_unsaved_edits(&self) -> bool {
        self.dirty && !self.clips.is_empty()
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
        });

        let tx = self.loader_tx.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("scroder-import".into())
            .spawn(move || {
                let info = media::probe(&path).map_err(|e| format!("{e:#}"));
                let ok = info.clone().ok();
                let _ = tx.send(Loaded::Info(index, info));
                ctx.request_repaint();
                let Some(info) = ok else {
                    return;
                };
                if let Ok(thumbs) =
                    media::thumbnails(&path, &info, (VIDEO_H - CLIP_HEAD_H) as u32)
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

    pub fn import_dialog(&mut self, ctx: &egui::Context) {
        let mut all_ext: Vec<String> = Vec::new();
        let mut video_ext: Vec<String> = Vec::new();
        let mut image_ext: Vec<String> = Vec::new();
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

        let mut dialog = rfd::FileDialog::new()
            .set_title("Import media")
            .add_filter("Media Files", &all_refs)
            .add_filter("Videos", &video_refs)
            .add_filter("Images", &image_refs)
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
            }
        }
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
        self.is_video_track_locked(clip.v_track)
            || (self.clip_has_audio(clip) && self.is_audio_track_locked(clip.a_track))
    }

    fn track_end_v(&self, track: usize) -> f64 {
        self.clips
            .iter()
            .filter(|c| c.v_track == track)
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
        last >= 1 && !self.clips.iter().any(|c| c.v_track == last)
    }

    fn can_remove_audio_track(&self) -> bool {
        let last = self.audio_tracks.len().saturating_sub(1);
        last >= 1 && !self.clips.iter().any(|c| self.clip_has_audio(c) && c.a_track == last)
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

    fn non_overlapping_start(
        &self,
        v_track: usize,
        a_track: usize,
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
                    other.v_track == v_track || (has_audio && self.clip_has_audio(other) && other.a_track == a_track);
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
        let start_at = self.track_end_v(v_track).max(if info.has_audio {
            self.track_end_a(a_track)
        } else {
            0.0
        });
        self.clips.push(Clip {
            id,
            source,
            start: 0.0,
            end: info.duration,
            timeline_start: start_at,
            v_track,
            a_track,
            volume: 1.0,
            muted: false,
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
            if !self.track_video_visible(clip.v_track) {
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
                    best = Some((i, clip.v_track, clip.start + offset));
                }
            }
        }
        best.map(|(i, _, st)| (i, st))
    }

    fn locate_audio(&self, t: f64) -> Option<(usize, f64)> {
        let mut best: Option<(usize, usize, f64)> = None;
        for (i, clip) in self.clips.iter().enumerate() {
            if clip.muted
                || clip.volume <= 0.0
                || !self.clip_has_audio(clip)
                || !self.track_audio_audible(clip.a_track)
            {
                continue;
            }
            if t >= clip.timeline_start && t < clip.timeline_end() {
                let offset = (t - clip.timeline_start).max(0.0);
                // Prefer lowest track index (A1 primary) on ties
                let replace = best.is_none_or(|(_, best_a, _)| clip.a_track <= best_a);
                if replace {
                    best = Some((i, clip.a_track, clip.start + offset));
                }
            }
        }
        best.map(|(i, _, st)| (i, st))
    }

    fn has_hidden_clip_at(&self, t: f64) -> bool {
        self.locate(t).is_none()
            && self
                .clips
                .iter()
                .any(|c| t >= c.timeline_start && t < c.timeline_end() && !self.track_video_visible(c.v_track))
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
                return Some((sel, c.start + (timeline_time - c.timeline_start)));
            }
        }
        let mut best: Option<(usize, usize, f64)> = None;
        for (i, c) in self.clips.iter().enumerate() {
            if timeline_time > c.timeline_start && timeline_time < c.timeline_end() {
                if best.is_none_or(|(_, bv, _)| c.v_track >= bv) {
                    best = Some((i, c.v_track, c.start + (timeline_time - c.timeline_start)));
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
        self.clips[index].end = source_time;
        self.clips.insert(
            index + 1,
            Clip {
                id,
                start: source_time,
                timeline_start: clip.timeline_start + (source_time - clip.start),
                ..clip
            },
        );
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
        self.playing = Some(Playing {
            started: Instant::now(),
            origin: self.playhead,
            clip_id: None,
            stream: None,
            _audio: None,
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

    fn preview_size(&self, source: usize) -> (u32, u32) {
        self.sources[source]
            .info
            .as_ref()
            .map(|i| media::fit(i.width, i.height, PREVIEW_BOX.0, PREVIEW_BOX.1))
            .unwrap_or((1280, 720))
    }

    fn set_preview(&mut self, ctx: &egui::Context, image: egui::ColorImage) {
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
            if let Some((index, source_time)) = self.locate(self.playhead) {
                let clip = &self.clips[index];
                let key = (clip.source, (source_time * PREVIEW_FPS).round() as i64);
                if self.frame_key != Some(key) {
                    self.frame_key = Some(key);
                    self.frame_gen += 1;
                    self.frames.request(FrameRequest {
                        path: self.sources[clip.source].path.clone(),
                        time: source_time,
                        size: self.preview_size(clip.source),
                        generation: self.frame_gen,
                    });
                }
            } else {
                self.frame_key = None;
                self.preview = None;
            }
            if let Some((_, image)) = self.frames.poll() {
                if self.locate(self.playhead).is_some() {
                    self.set_preview(ctx, image);
                }
            }
            return;
        };

        let t = playing.origin + playing.started.elapsed().as_secs_f64();
        if t >= total {
            self.playhead = total;
            self.frame_key = None;
            return;
        }
        self.playhead = t;
        if let Some((index, source_time)) = self.locate(t) {
            let clip = self.clips[index].clone();
            if playing.clip_id != Some(clip.id) {
                let source = &self.sources[clip.source];
                let remaining = clip.end - source_time;
                let size = self.preview_size(clip.source);
                playing.stream =
                    VideoStream::start(&source.path, source_time, remaining, size, ctx.clone());
                let audio_clip = self.locate_audio(t);
                playing._audio = audio_clip.and_then(|(ai, ast)| {
                    let ac = &self.clips[ai];
                    let asrc = &self.sources[ac.source];
                    (!self.preview_muted && ac.volume > 0.0)
                        .then(|| AudioPreview::start(&asrc.path, ast, ac.end - ast, ac.volume))
                        .flatten()
                });
                playing.clip_id = Some(clip.id);
            }
            if let Some(frame) = playing
                .stream
                .as_mut()
                .and_then(|s| s.frame_for(source_time))
            {
                self.set_preview(ctx, frame);
            }
        } else {
            playing.clip_id = None;
            playing.stream = None;
            playing._audio = None;
            self.preview = None;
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
        let frame = 1.0 / PREVIEW_FPS;
        let (mods, keys) = ctx.input(|i| {
            let keys: Vec<egui::Key> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => Some(*key),
                    _ => None,
                })
                .collect();
            (i.modifiers, keys)
        });
        for key in keys {
            match key {
                egui::Key::Space => self.toggle_play(),
                egui::Key::K => self.stop(),
                egui::Key::J => self.seek(self.playhead - if self.playing.is_some() { 1.0 } else { 0.25 }),
                egui::Key::L => {
                    if self.playing.is_none() {
                        self.play();
                    } else {
                        self.seek(self.playhead + 1.0);
                    }
                }
                egui::Key::V if !mods.command => self.tool = TimelineTool::Select,
                egui::Key::A if !mods.command => self.tool = TimelineTool::TrackSelect,
                egui::Key::C if !mods.command => self.tool = TimelineTool::Razor,
                egui::Key::S if !mods.command => self.split(),
                egui::Key::M if !mods.command => self.add_marker(),
                egui::Key::Delete | egui::Key::Backspace => self.delete_selected(),
                egui::Key::Z if mods.command && mods.shift => self.redo(),
                egui::Key::Z if mods.command => self.undo(),
                egui::Key::Y if mods.command => self.redo(),
                egui::Key::D if mods.command => self.duplicate_selected(),
                egui::Key::S if mods.command => {
                    self.save_project(mods.shift);
                }
                egui::Key::O if mods.command => self.open_project_dialog(ctx),
                egui::Key::ArrowLeft => {
                    let step = if mods.shift { 1.0 } else { frame };
                    self.seek(self.playhead - step);
                }
                egui::Key::ArrowRight => {
                    let step = if mods.shift { 1.0 } else { frame };
                    self.seek(self.playhead + step);
                }
                egui::Key::Home => self.seek(0.0),
                egui::Key::End => self.seek(self.total()),
                egui::Key::Plus | egui::Key::Equals => self.zoom_by(1.25),
                egui::Key::Minus => self.zoom_by(0.8),
                _ => {}
            }
        }
    }

    fn add_marker(&mut self) {
        let t = self.playhead.clamp(0.0, self.total().max(0.0));
        if !self.markers.iter().any(|&m| (m - t).abs() < 0.05) {
            self.markers.push(t);
            self.markers.sort_by(|a, b| a.total_cmp(b));
        }
    }

    fn zoom_by(&mut self, factor: f32) {
        self.pps = (self.pps * factor).clamp(2.0, 600.0);
    }

    // -----------------------------------------------------------------
    // Docked Premiere Pro 4-Quadrant Editing Workspace
    // -----------------------------------------------------------------

    pub fn ui(&mut self, root: &mut egui::Ui) -> Vec<EditorEvent> {
        let ctx = root.ctx().clone();
        self.receive_loaded(&ctx);
        let mut events = Vec::new();
        self.poll_export(&mut events);
        let p = pal();

        if !self.tools_ok {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(40)))
                .show(root, |ui| self.setup_view(ui));
            return events;
        }

        self.handle_keys(&ctx);
        self.drive_playback(&ctx);

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(PANEL_GAP as i8)))
            .show(root, |ui| {
                let workspace = ui.max_rect();
                let layout = compute_workspace_rects(
                    workspace,
                    self.split_bottom_frac,
                    self.split_inspector_frac,
                    self.split_project_frac,
                );

                // Render all 4 Premiere-style quadrants strictly within their assigned rects
                // so inner ScrollArea / control widgets never push dividers back.
                self.render_quadrant(ui, layout.inspector, ActivePanel::SourceEffects, |ed, ui| {
                    ed.inspector_panel(ui);
                });
                self.render_quadrant(ui, layout.program, ActivePanel::Program, |ed, ui| {
                    ed.program_panel(ui);
                });
                self.render_quadrant(ui, layout.project, ActivePanel::Project, |ed, ui| {
                    ed.project_panel(ui);
                });
                self.render_quadrant(ui, layout.timeline, ActivePanel::Timeline, |ed, ui| {
                    ed.timeline_panel(ui);
                });

                // Interactive splitters updating persistent user split ratios
                let top_v_resp = drag_splitter(ui, "editor_top_v_split", layout.top_v_split, true);
                if top_v_resp.dragged() {
                    if let Some(pos) = top_v_resp.interact_pointer_pos() {
                        let avail_w = (workspace.width() - SPLITTER_GAP).max(160.0);
                        let (min_w, max_w) = split_bounds(avail_w, MIN_INSPECTOR_W, MIN_PROGRAM_W);
                        let target_w = (pos.x - workspace.left() - SPLITTER_GAP * 0.5).clamp(min_w, max_w);
                        self.split_inspector_frac = (target_w / avail_w).clamp(0.10, 0.85);
                    }
                }

                let bot_v_resp = drag_splitter(ui, "editor_bot_v_split", layout.bottom_v_split, true);
                if bot_v_resp.dragged() {
                    if let Some(pos) = bot_v_resp.interact_pointer_pos() {
                        let avail_w = (workspace.width() - SPLITTER_GAP).max(160.0);
                        let (min_w, max_w) = split_bounds(avail_w, MIN_PROJECT_W, MIN_TIMELINE_W);
                        let target_w = (pos.x - workspace.left() - SPLITTER_GAP * 0.5).clamp(min_w, max_w);
                        self.split_project_frac = (target_w / avail_w).clamp(0.10, 0.75);
                    }
                }

                let h_resp = drag_splitter(ui, "editor_h_split", layout.h_split, false);
                if h_resp.dragged() {
                    if let Some(pos) = h_resp.interact_pointer_pos() {
                        let avail_h = (workspace.height() - SPLITTER_GAP).max(120.0);
                        let (min_h, max_h) = split_bounds(avail_h, MIN_BOTTOM_H, MIN_TOP_H);
                        let target_bottom_h =
                            (workspace.bottom() - pos.y - SPLITTER_GAP * 0.5).clamp(min_h, max_h);
                        self.split_bottom_frac = (target_bottom_h / avail_h).clamp(0.15, 0.78);
                    }
                }
            });

        self.export_dialog(&ctx);
        events
    }

    fn render_quadrant(
        &mut self,
        parent: &mut egui::Ui,
        rect: Rect,
        panel: ActivePanel,
        draw: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        let mut child = parent.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(Align::Min)),
        );
        child.shrink_clip_rect(rect);
        let focused = self.active_panel == panel;
        if dock_panel(&mut child, focused, |ui| draw(self, ui)) {
            self.active_panel = panel;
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
        let mut do_import = false;
        panel_tab_bar(ui, |ui| {
            if panel_tab(ui, "Project", self.project_tab == ProjectTab::Project).clicked() {
                self.project_tab = ProjectTab::Project;
            }
            if panel_tab(ui, "Shortcuts", self.project_tab == ProjectTab::Shortcuts).clicked() {
                self.project_tab = ProjectTab::Shortcuts;
            }
            if self.project_tab == ProjectTab::Project && !self.sources.is_empty() {
                ui.label(
                    RichText::new(format!("{} items", self.sources.len()))
                        .size(11.0)
                        .color(p.muted_dim),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if button_sized(
                    ui,
                    Some(Icon::Import),
                    "Import",
                    ButtonKind::Secondary,
                    78.0,
                    22.0,
                )
                .on_hover_text("Import media files")
                .clicked()
                {
                    do_import = true;
                }
            });
        });
        if do_import {
            self.import_dialog(&ctx);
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

        egui::Frame::new()
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                if self.sources.is_empty() {
                    if drop_zone(ui) {
                        self.import_dialog(&ctx);
                    }
                    return;
                }

                let mut add = None;
                let mut select_src = None;
                let mut import_more = false;
                egui::ScrollArea::vertical()
                    .id_salt("media_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for (index, source) in self.sources.iter().enumerate() {
                            let used = self.clips.iter().any(|c| c.source == index);
                            let is_active = self.preview_source == Some(index);
                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 48.0),
                                Sense::click(),
                            );
                            let hovered = row_resp.hovered();
                            let fill = if is_active {
                                p.accent_tint
                            } else if hovered {
                                p.surface_elevated
                            } else {
                                p.input_bg
                            };
                            let stroke = if is_active {
                                p.accent
                            } else if used {
                                p.accent.gamma_multiply(0.55)
                            } else if hovered {
                                p.border_hi
                            } else {
                                p.border_soft
                            };
                            ui.painter().rect(
                                row_rect,
                                CornerRadius::same(theme::RADIUS),
                                fill,
                                Stroke::new(1.0, stroke),
                                StrokeKind::Inside,
                            );
                            if used {
                                ui.painter().rect_filled(
                                    Rect::from_min_size(
                                        row_rect.min + vec2(1.0, 1.0),
                                        vec2(3.0, row_rect.height() - 2.0),
                                    ),
                                    CornerRadius::ZERO,
                                    p.accent,
                                );
                            }

                            // 16:9 mini thumbnail
                            let thumb_rect = Rect::from_min_size(
                                row_rect.min + vec2(7.0, 6.0),
                                vec2(64.0, 36.0),
                            );
                            ui.painter().rect_filled(
                                thumb_rect,
                                CornerRadius::same(2),
                                p.stage_bg,
                            );
                            if let Some((_, texture)) = source.thumbs.get(source.thumbs.len() / 3) {
                                let size = fit_size(texture.size_vec2(), thumb_rect.size());
                                ui.painter().image(
                                    texture.id(),
                                    Rect::from_center_size(thumb_rect.center(), size),
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else if source.error.is_none() {
                                ui.put(
                                    Rect::from_center_size(
                                        thumb_rect.center(),
                                        Vec2::splat(16.0),
                                    ),
                                    egui::Spinner::new().color(p.accent_hi),
                                );
                            }

                            let text_x = thumb_rect.right() + 8.0;
                            let text_w = (row_rect.right() - text_x - 32.0).max(40.0);
                            let name_rect = Rect::from_min_size(
                                pos2(text_x, row_rect.top() + 7.0),
                                vec2(text_w, 16.0),
                            );
                            let mut job = egui::text::LayoutJob::simple_singleline(
                                source.name.clone(),
                                FontId::proportional(12.0),
                                p.text,
                            );
                            job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
                            let galley = ui.painter().layout_job(job);
                            ui.painter().galley(name_rect.min, galley, p.text);

                            let (detail, detail_color) = match (&source.info, &source.error) {
                                (Some(info), _) if info.is_image => (
                                    format!(
                                        "{}×{} · Image · {}",
                                        info.width,
                                        info.height,
                                        fmt_time(info.duration, false)
                                    ),
                                    p.muted,
                                ),
                                (Some(info), _) => (
                                    format!(
                                        "{}×{} · {:.0}fps · {}",
                                        info.width,
                                        info.height,
                                        info.fps,
                                        fmt_time(info.duration, false)
                                    ),
                                    p.muted,
                                ),
                                (None, Some(_)) => ("Unsupported media".into(), p.danger_text),
                                _ => ("Analyzing…".into(), p.muted_dim),
                            };
                            ui.painter().text(
                                pos2(text_x, row_rect.top() + 26.0),
                                Align2::LEFT_TOP,
                                detail,
                                FontId::proportional(11.0),
                                detail_color,
                            );

                            if source.info.is_some() {
                                let btn_rect = Rect::from_center_size(
                                    pos2(row_rect.right() - 18.0, row_rect.center().y),
                                    Vec2::splat(24.0),
                                );
                                let mut btn_ui =
                                    ui.new_child(egui::UiBuilder::new().max_rect(btn_rect));
                                if icon_button_sized(&mut btn_ui, Icon::Plus, "Append to sequence", 24.0)
                                    .clicked()
                                    || row_resp.double_clicked()
                                {
                                    add = Some(index);
                                }
                            }
                            if row_resp.clicked() {
                                select_src = Some(index);
                            }

                            if let Some(err) = &source.error {
                                row_resp.on_hover_text(err);
                            } else {
                                row_resp.on_hover_text(format!(
                                    "{}\nClick to inspect in Source Monitor · Double-click or + to add to Timeline",
                                    source.path.display()
                                ));
                            }
                        }
                        ui.add_space(4.0);
                        let (more_rect, more_resp) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 34.0),
                            Sense::click(),
                        );
                        let hovered = more_resp.hovered();
                        ui.painter().rect(
                            more_rect,
                            CornerRadius::same(theme::RADIUS),
                            if hovered { p.surface_elevated } else { p.panel_header },
                            Stroke::new(1.0, if hovered { p.accent } else { p.border_soft }),
                            StrokeKind::Inside,
                        );
                        ui.painter().text(
                            more_rect.center(),
                            Align2::CENTER_CENTER,
                            "+ Click or drop to import media",
                            FontId::proportional(11.5),
                            if hovered { p.text } else { p.muted },
                        );
                        if hovered {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if more_resp.clicked() {
                            import_more = true;
                        }
                    });
                if let Some(index) = select_src {
                    self.preview_source = Some(index);
                    self.inspector_tab = InspectorTab::Source;
                }
                if let Some(index) = add {
                    self.append_clip(index);
                }
                if import_more {
                    self.import_dialog(&ctx);
                }
            });
    }

    // -----------------------------------------------------------------
    // Panel 2: Program Monitor + Transport
    // -----------------------------------------------------------------

    fn program_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let total = self.total();
        let ctx = ui.ctx().clone();

        let title = if self.dirty && !self.clips.is_empty() {
            "Program*"
        } else {
            "Program"
        };

        let mut open_proj = false;
        let mut save_proj = false;
        let mut open_export = false;
        panel_tab_bar(ui, |ui| {
            panel_tab(ui, title, true);
            let show_dims = ui.available_width() > 360.0;
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let enabled = !self.clips.is_empty() && !self.is_exporting();
                ui.add_enabled_ui(enabled, |ui| {
                    if button_sized(
                        ui,
                        Some(Icon::Export),
                        "Export Media",
                        ButtonKind::Primary,
                        104.0,
                        22.0,
                    )
                    .on_hover_text("Render sequence to MP4")
                    .clicked()
                    {
                        open_export = true;
                    }
                });
                let save_tip = if cfg!(target_os = "macos") {
                    "Save project (⌘S)"
                } else {
                    "Save project (Ctrl+S)"
                };
                ui.add_enabled_ui(!self.clips.is_empty(), |ui| {
                    if icon_button_sized(ui, Icon::Save, save_tip, 22.0).clicked() {
                        save_proj = true;
                    }
                });
                let open_tip = if cfg!(target_os = "macos") {
                    "Open project (⌘O)"
                } else {
                    "Open project (Ctrl+O)"
                };
                if icon_button_sized(ui, Icon::Folder, open_tip, 22.0).clicked() {
                    open_proj = true;
                }
                if show_dims {
                    let (pw, ph) = self.project_size();
                    ui.label(
                        RichText::new(format!("{pw}×{ph} · {}fps", self.export_fps))
                            .font(FontId::monospace(11.0))
                            .color(p.muted_dim),
                    );
                }
                let scale_label = if self.scale_mode == ScaleMode::Fit {
                    "Fit"
                } else {
                    "Fill"
                };
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(scale_label)
                                .size(11.0)
                                .color(p.text_soft),
                        )
                        .fill(p.surface_elevated)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(2))
                        .min_size(vec2(38.0, 22.0)),
                    )
                    .on_hover_text("Toggle Fit (Letterbox) / Fill (Crop) within selected ratio")
                    .clicked()
                {
                    self.scale_mode = if self.scale_mode == ScaleMode::Fit {
                        ScaleMode::Fill
                    } else {
                        ScaleMode::Fit
                    };
                }
                let ratio_opts: Vec<(AspectRatio, &str)> =
                    AspectRatio::ALL.iter().map(|r| (*r, r.short())).collect();
                egui::ComboBox::from_id_salt("program_ratio")
                    .width(68.0)
                    .selected_text(
                        RichText::new(self.aspect_ratio.short())
                            .size(11.0)
                            .family(theme::bold())
                            .color(if self.aspect_ratio == AspectRatio::Auto {
                                p.text_soft
                            } else {
                                p.timecode
                            }),
                    )
                    .show_ui(ui, |ui| {
                        for (val, label) in ratio_opts {
                            ui.selectable_value(&mut self.aspect_ratio, val, label);
                        }
                    })
                    .response
                    .on_hover_text("Change sequence aspect ratio");
            });
        });

        if open_proj {
            self.open_project_dialog(&ctx);
        }
        if save_proj {
            self.save_project(false);
        }
        if open_export {
            self.stop();
            self.export = ExportState::Settings;
        }

        // Program Monitor stage + bottom-pinned transport bar
        egui::Frame::new()
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                let transport_h = 36.0;
                let gap = 6.0;
                let avail = ui.available_size();
                let (body_rect, _) = ui.allocate_exact_size(avail, Sense::hover());
                let stage_rect = Rect::from_min_max(
                    body_rect.min,
                    pos2(
                        body_rect.max.x,
                        (body_rect.max.y - transport_h - gap).max(body_rect.min.y + 80.0),
                    ),
                );
                let transport_rect = Rect::from_min_max(
                    pos2(body_rect.left(), stage_rect.bottom() + gap),
                    body_rect.max,
                );

                let stage_resp =
                    ui.interact(stage_rect, ui.scope_id().with("program-stage"), Sense::click());
                ui.painter().rect(
                    stage_rect,
                    CornerRadius::same(2),
                    p.stage_bg,
                    Stroke::new(1.0, p.border_soft),
                    StrokeKind::Inside,
                );

                // Ratio-locked sequence canvas centered inside the stage well so expanding
                // surrounding panels smoothly scales the viewport while preserving exact ratio.
                let (pw, ph) = self.project_size();
                let canvas_size = fit_size(
                    vec2(pw as f32, ph as f32),
                    stage_rect.shrink(10.0).size().max(vec2(32.0, 32.0)),
                );
                let canvas_rect = Rect::from_center_size(stage_rect.center(), canvas_size);
                ui.painter().rect(
                    canvas_rect,
                    CornerRadius::ZERO,
                    Color32::BLACK,
                    Stroke::new(1.0, p.border),
                    StrokeKind::Outside,
                );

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
                            .size(14.0)
                            .family(theme::bold())
                            .color(p.text_soft),
                    );
                    empty_ui.add_space(4.0);
                    empty_ui.label(
                        RichText::new(
                            "Drop videos or images here, click the Project panel, or import media.",
                        )
                        .size(11.5)
                        .color(p.muted),
                    );
                    empty_ui.add_space(10.0);
                    if button_sized(
                        &mut empty_ui,
                        Some(Icon::Import),
                        "Import Media",
                        ButtonKind::Primary,
                        130.0,
                        28.0,
                    )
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
                            let scale = (canvas_rect.width() / tex_size.x)
                                .max(canvas_rect.height() / tex_size.y);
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
                    spin_ui.add(egui::Spinner::new().color(p.accent_hi));
                }
                if stage_resp.clicked() && !self.clips.is_empty() {
                    self.toggle_play();
                }

                // Bottom-pinned Transport Bar
                ui.painter().rect(
                    transport_rect,
                    CornerRadius::same(2),
                    p.panel_header,
                    Stroke::new(1.0, p.border_soft),
                    StrokeKind::Inside,
                );
                let row = transport_rect.shrink2(vec2(8.0, 2.0));
                let enabled = !self.clips.is_empty();

                // Premiere signature blue monospace timecode
                let cur_tc = fmt_timecode(self.playhead);
                let tot_tc = fmt_timecode(total);
                let tc_font = FontId::new(13.0, egui::FontFamily::Monospace);
                let cur_galley = ui.painter().layout_no_wrap(
                    cur_tc,
                    tc_font,
                    if enabled { p.timecode } else { p.muted_dim },
                );
                let tot_galley = ui.painter().layout_no_wrap(
                    format!(" / {tot_tc}"),
                    FontId::monospace(11.5),
                    p.muted_dim,
                );
                let tc_x = row.left() + 2.0;
                let show_tot = row.width() >= 420.0;
                ui.painter().galley(
                    pos2(tc_x, row.center().y - cur_galley.size().y / 2.0),
                    cur_galley.clone(),
                    p.timecode,
                );
                if show_tot {
                    ui.painter().galley(
                        pos2(
                            tc_x + cur_galley.size().x,
                            row.center().y - tot_galley.size().y / 2.0 + 0.5,
                        ),
                        tot_galley.clone(),
                        p.muted_dim,
                    );
                }
                let time_w = cur_galley.size().x
                    + if show_tot { tot_galley.size().x } else { 0.0 }
                    + 8.0;

                // Centered transport buttons (adaptive width so controls never clip on narrow Program Monitor)
                let btn_gap = 2.0f32;
                let show_edits = row.width() >= 460.0;
                let btn_count: f32 = if show_edits { 7.0 } else { 5.0 };
                let controls_w: f32 = (btn_count * 28.0
                    + (btn_count - 1.0) * btn_gap
                    + if show_edits { 10.0 } else { 0.0 })
                .min((row.width() - time_w - 38.0).max(120.0));
                let centered = row.center().x - controls_w / 2.0;
                let left = centered
                    .max(row.left() + time_w + 6.0)
                    .min((row.right() - 36.0 - controls_w).max(row.left() + time_w + 4.0));
                let controls =
                    Rect::from_min_size(pos2(left, row.top()), vec2(controls_w, row.height()));
                let mut transport = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(controls)
                        .layout(egui::Layout::left_to_right(Align::Center)),
                );
                transport.spacing_mut().item_spacing.x = btn_gap;
                transport.add_enabled_ui(enabled, |ui| {
                    if icon_button_sized(ui, Icon::SkipStart, "Go to start (Home)", 28.0).clicked()
                    {
                        self.seek(0.0);
                    }
                    if icon_button_sized(ui, Icon::StepBack, "Step back 1 frame (←)", 28.0)
                        .clicked()
                    {
                        self.seek(self.playhead - 1.0 / PREVIEW_FPS);
                    }
                    let playing = self.playing.is_some();
                    if play_button(ui, playing).clicked() {
                        self.toggle_play();
                    }
                    if icon_button_sized(ui, Icon::StepForward, "Step forward 1 frame (→)", 28.0)
                        .clicked()
                    {
                        self.seek(self.playhead + 1.0 / PREVIEW_FPS);
                    }
                    if icon_button_sized(ui, Icon::SkipEnd, "Go to end (End)", 28.0).clicked() {
                        self.seek(total);
                    }
                    if show_edits {
                        separator(ui);
                        if icon_button_sized(ui, Icon::Marker, "Add marker (M)", 28.0).clicked() {
                            self.add_marker();
                        }
                        if icon_button_sized(ui, Icon::Scissors, "Split at playhead (S)", 28.0)
                            .clicked()
                        {
                            self.split();
                        }
                    }
                });

                // Audio preview mute on right
                let mute_rect = Rect::from_min_max(pos2(row.right() - 30.0, row.top()), row.max);
                let mut right = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(mute_rect)
                        .layout(egui::Layout::right_to_left(Align::Center)),
                );
                right.add_enabled_ui(enabled, |ui| {
                    let (icon, tip) = if self.preview_muted {
                        (Icon::Mute, "Unmute audio preview")
                    } else {
                        (Icon::Speaker, "Mute audio preview")
                    };
                    if self.audio_preview {
                        if icon_button_sized(ui, icon, tip, 28.0).clicked() {
                            self.preview_muted = !self.preview_muted;
                            if self.playing.is_some() {
                                let t = self.playhead;
                                self.seek(t);
                            }
                        }
                    } else {
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                        icons::paint(ui.painter(), rect.shrink(7.0), Icon::Mute, p.muted_dim);
                        resp.on_hover_text(
                            "Audio preview requires ffplay. Exports still include audio.",
                        );
                    }
                });
            });
    }

    // -----------------------------------------------------------------
    // Panel 3: Effect Controls / Source Monitor / Sequence Settings
    // -----------------------------------------------------------------

    fn inspector_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        panel_tab_bar(ui, |ui| {
            if panel_tab(
                ui,
                "Effect Controls",
                self.inspector_tab == InspectorTab::EffectControls,
            )
            .clicked()
            {
                self.inspector_tab = InspectorTab::EffectControls;
            }
            if panel_tab(
                ui,
                "Source",
                self.inspector_tab == InspectorTab::Source,
            )
            .clicked()
            {
                self.inspector_tab = InspectorTab::Source;
            }
            if panel_tab(
                ui,
                "Sequence",
                self.inspector_tab == InspectorTab::Sequence,
            )
            .clicked()
            {
                self.inspector_tab = InspectorTab::Sequence;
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

                        let mut clip = self.clips[index].clone();
                        let source = &self.sources[clip.source];
                        let is_image = source.info.as_ref().is_some_and(|i| i.is_image);
                        let has_audio = source.info.as_ref().is_some_and(|i| i.has_audio);
                        let duration = source.info.as_ref().map(|i| i.duration).unwrap_or(clip.end);
                        let name = source.name.clone();
                        let mut action = None;

                        let clip_locked = self.clip_locked(&clip);
                        let audio_locked = self.is_audio_track_locked(clip.a_track);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Clip {} · V{}{}",
                                    index + 1,
                                    clip.v_track + 1,
                                    if has_audio {
                                        format!(" / A{}", clip.a_track + 1)
                                    } else {
                                        String::new()
                                    }
                                ))
                                .size(11.0)
                                .family(theme::bold())
                                .color(p.accent_hi),
                            );
                        });
                        ui.add(
                            egui::Label::new(RichText::new(&name).size(12.5).color(p.text))
                                .truncate(),
                        );
                        ui.add_space(8.0);

                        nle_section(ui, "Sequence Placement & Track");
                        ui.add_enabled_ui(!clip_locked, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Start").size(11.5).color(p.muted));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    let mut ts = clip.timeline_start;
                                    ui.add_sized(
                                        vec2(110.0, 26.0),
                                        egui::DragValue::new(&mut ts)
                                            .range(0.0..=36000.0)
                                            .speed(0.05)
                                            .fixed_decimals(2)
                                            .suffix(" s"),
                                    );
                                    if (ts - clip.timeline_start).abs() > 1e-4 {
                                        clip.timeline_start = ts.max(0.0);
                                    }
                                });
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Video Track").size(11.0).color(p.muted_dim));
                                for v in 0..self.video_tracks.len() {
                                    let active = clip.v_track == v;
                                    if pill_choice(ui, &format!("V{}", v + 1), active, p.accent)
                                        .clicked()
                                        && !self.is_video_track_locked(v)
                                    {
                                        clip.v_track = v;
                                    }
                                }
                            });
                            if has_audio {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new("Audio Track")
                                            .size(11.0)
                                            .color(p.muted_dim),
                                    );
                                    for a in 0..self.audio_tracks.len() {
                                        let active = clip.a_track == a;
                                        if pill_choice(
                                            ui,
                                            &format!("A{}", a + 1),
                                            active,
                                            p.clip_audio_head,
                                        )
                                        .clicked()
                                            && !self.is_audio_track_locked(a)
                                        {
                                            clip.a_track = a;
                                        }
                                    }
                                });
                            }
                        });
                        ui.add_space(8.0);

                        nle_section(ui, if is_image { "Timing" } else { "Source & Trim" });
                        let (start_max, end_min) = (clip.end - MIN_CLIP, clip.start + MIN_CLIP);
                        ui.add_enabled_ui(!clip_locked, |ui| {
                            if is_image {
                                let mut dur = clip.len();
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Duration").size(11.5).color(p.muted));
                                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                        ui.add_sized(
                                            vec2(110.0, 26.0),
                                            egui::DragValue::new(&mut dur)
                                                .range(MIN_CLIP..=300.0)
                                                .speed(0.1)
                                                .fixed_decimals(2)
                                                .suffix(" s"),
                                        );
                                    });
                                });
                                if (dur - clip.len()).abs() > 1e-4 {
                                    clip.start = 0.0;
                                    clip.end = dur;
                                }
                            } else {
                                ui.columns(2, |columns| {
                                    for (column, (label, value, range)) in columns.iter_mut().zip([
                                        ("In Point", &mut clip.start, 0.0..=start_max),
                                        ("Out Point", &mut clip.end, end_min..=duration),
                                    ]) {
                                        column.spacing_mut().item_spacing.y = 3.0;
                                        column.label(
                                            RichText::new(label).size(11.0).color(p.muted_dim),
                                        );
                                        column.add_sized(
                                            vec2(column.available_width(), 26.0),
                                            egui::DragValue::new(value)
                                                .range(range)
                                                .speed(0.05)
                                                .fixed_decimals(2)
                                                .suffix(" s"),
                                        );
                                    }
                                });
                            }
                        });
                        ui.add_space(4.0);
                        prop_row(ui, "Clip Duration", &fmt_time(clip.len(), true));
                        ui.add_space(10.0);

                        nle_section(ui, "Audio");
                        if !has_audio {
                            ui.label(
                                RichText::new("No audio track on this clip.")
                                    .size(11.5)
                                    .color(p.muted_dim),
                            );
                        } else {
                            ui.add_enabled_ui(!audio_locked, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Level").size(11.5).color(p.muted));
                                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                        let db_str = if clip.muted || clip.volume <= 0.001 {
                                            "-∞ dB".to_string()
                                        } else {
                                            let db = 20.0 * clip.volume.log10();
                                            format!("{db:+.1} dB ({:.0}%)", clip.volume * 100.0)
                                        };
                                        ui.label(
                                            RichText::new(db_str)
                                                .font(FontId::monospace(11.0))
                                                .color(p.timecode),
                                        );
                                    });
                                });
                                let mut percent = clip.volume * 100.0;
                                ui.spacing_mut().slider_width = (ui.available_width() - 54.0).max(60.0);
                                ui.add_enabled(
                                    !clip.muted,
                                    egui::Slider::new(&mut percent, 0.0..=200.0)
                                        .suffix("%")
                                        .fixed_decimals(0),
                                );
                                clip.volume = percent / 100.0;
                                toggle_row(ui, Icon::Mute, "Mute Clip", "", &mut clip.muted);
                            });
                        }
                        ui.add_space(8.0);

                        nle_section(ui, "Actions");
                        ui.add_enabled_ui(!clip_locked, |ui| {
                            ui.horizontal(|ui| {
                                let half =
                                    (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                                if button_sized(
                                    ui,
                                    Some(Icon::Scissors),
                                    "Split",
                                    ButtonKind::Secondary,
                                    half,
                                    28.0,
                                )
                                .on_hover_text("Split at playhead (S)")
                                .clicked()
                                {
                                    action = Some(0);
                                }
                                let dup_tip = if cfg!(target_os = "macos") {
                                    "Duplicate clip (⌘D)"
                                } else {
                                    "Duplicate clip (Ctrl+D)"
                                };
                                if button_sized(
                                    ui,
                                    Some(Icon::Duplicate),
                                    "Duplicate",
                                    ButtonKind::Secondary,
                                    half,
                                    28.0,
                                )
                                .on_hover_text(dup_tip)
                                .clicked()
                                {
                                    action = Some(1);
                                }
                            });
                            ui.add_space(4.0);
                            if wide_button(
                                ui,
                                Some(Icon::Trash),
                                "Delete Clip",
                                ButtonKind::Danger,
                                28.0,
                            )
                            .on_hover_text("Ripple delete (Del)")
                            .clicked()
                            {
                                action = Some(2);
                            }
                        });

                        let pointer_down = ui.ctx().input(|i| i.pointer.any_down());
                        if !pointer_down {
                            self.inspector_undo_armed = true;
                        }
                        if clip != self.clips[index] {
                            if !pointer_down || self.inspector_undo_armed {
                                self.undo.push(self.clips.clone());
                                if self.undo.len() > 200 {
                                    self.undo.remove(0);
                                }
                                self.redo.clear();
                                self.inspector_undo_armed = false;
                            }
                            self.clips[index] = clip;
                            self.after_edit();
                            if self.playing.is_some() {
                                self.stop();
                            }
                        }
                        match action {
                            Some(0) => self.split(),
                            Some(1) => self.duplicate_selected(),
                            Some(2) => self.delete_selected(),
                            _ => {}
                        }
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
        } else {
            ui.painter().text(
                stage_rect.center(),
                Align2::CENTER_CENTER,
                "Loading preview…",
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
            prop_row(ui, "Dimensions", &format!("{} × {}", info.width, info.height));
            prop_row(
                ui,
                "Media Type",
                if info.is_image { "Still Image" } else { "Video" },
            );
            if !info.is_image {
                prop_row(ui, "Frame Rate", &format!("{:.2} fps", info.fps));
            }
            prop_row(ui, "Duration", &fmt_timecode(info.duration));
            prop_row(
                ui,
                "Audio",
                if info.has_audio { "Stereo / Mono" } else { "None" },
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
        let res_pairs: Vec<(Resolution, &str)> = res_opts.iter().map(|(r, _, l)| (*r, *l)).collect();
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
        ui.add_enabled_ui(!self.clips.is_empty() && self.tools_ok && !self.is_exporting(), |ui| {
            if wide_button(
                ui,
                Some(Icon::Export),
                "Export Media…",
                ButtonKind::Primary,
                30.0,
            )
            .clicked()
            {
                trigger_export = true;
            }
        });
        trigger_export
    }

    fn shortcuts_table(&self, ui: &mut egui::Ui) {
        let p = pal();
        let mac = cfg!(target_os = "macos");
        nle_section(ui, "Editing & Playback");
        for (key, what) in [
            ("V", "Selection Tool"),
            ("A", "Track Select Forward Tool"),
            ("C", "Razor Tool"),
            ("M", "Add Timeline Marker"),
            ("Space / K", "Play / Pause"),
            ("J / L", "Shuttle Back / Forward"),
            ("S", "Split at Playhead"),
            ("Del", "Ripple Delete Clip"),
            ("← / →", "Step 1 Frame"),
            ("Shift ← / →", "Jump 1 Second"),
            (if mac { "⌘Z" } else { "Ctrl+Z" }, "Undo"),
            (if mac { "⌘⇧Z" } else { "Ctrl+Y" }, "Redo"),
            (if mac { "⌘D" } else { "Ctrl+D" }, "Duplicate Clip"),
            (if mac { "⌘S" } else { "Ctrl+S" }, "Save Project"),
            ("+ / −", "Zoom Timeline"),
        ] {
            ui.horizontal(|ui| {
                ui.set_height(22.0);
                ui.label(RichText::new(what).size(11.5).color(p.text_soft));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    keycap(ui, key);
                });
            });
        }
    }

    // -----------------------------------------------------------------
    // Panel 4: Timeline (Tools Dock + Track Headers + V1/A1 + Playhead)
    // -----------------------------------------------------------------

    fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let (undo_tip, redo_tip, dup_tip) = if cfg!(target_os = "macos") {
            ("Undo (⌘Z)", "Redo (⌘⇧Z)", "Duplicate clip (⌘D)")
        } else {
            ("Undo (Ctrl+Z)", "Redo (Ctrl+Y)", "Duplicate clip (Ctrl+D)")
        };

        let mut do_undo = false;
        let mut do_redo = false;
        let mut do_marker = false;
        let mut do_split = false;
        let mut do_dup = false;
        let mut do_del = false;
        let mut do_fit = false;

        panel_tab_bar(ui, |ui| {
            panel_tab(ui, &format!("Timeline: {}", self.project_name()), true);
            ui.add_space(6.0);
            ui.add_enabled_ui(!self.undo.is_empty(), |ui| {
                if icon_button_sized(ui, Icon::Undo, undo_tip, 22.0).clicked() {
                    do_undo = true;
                }
            });
            ui.add_enabled_ui(!self.redo.is_empty(), |ui| {
                if icon_button_sized(ui, Icon::Redo, redo_tip, 22.0).clicked() {
                    do_redo = true;
                }
            });
            separator(ui);
            if toggle_icon_button(
                ui,
                Icon::Snap,
                "Snap in Timeline (S)",
                self.snap_enabled,
                22.0,
            )
            .clicked()
            {
                self.snap_enabled = !self.snap_enabled;
            }
            if toggle_icon_button(
                ui,
                Icon::Link,
                "Linked Selection",
                self.linked_selection,
                22.0,
            )
            .clicked()
            {
                self.linked_selection = !self.linked_selection;
            }
            ui.add_enabled_ui(!self.clips.is_empty(), |ui| {
                if icon_button_sized(ui, Icon::Marker, "Add Marker (M)", 22.0).clicked() {
                    do_marker = true;
                }
                if icon_button_sized(ui, Icon::Scissors, "Split at playhead (S)", 22.0).clicked() {
                    do_split = true;
                }
            });
            ui.add_enabled_ui(self.selected.is_some(), |ui| {
                if icon_button_sized(ui, Icon::Duplicate, dup_tip, 22.0).clicked() {
                    do_dup = true;
                }
                if icon_button_sized(ui, Icon::Trash, "Delete clip (Del)", 22.0).clicked() {
                    do_del = true;
                }
            });
            separator(ui);
            if track_chip_btn(ui, "+V", "Add Video Track", true).clicked() {
                self.add_video_track();
            }
            if self.can_remove_video_track()
                && track_chip_btn(ui, "−V", "Remove empty top Video track", false).clicked()
            {
                self.remove_video_track();
            }
            if track_chip_btn(ui, "+A", "Add Audio Track", true).clicked() {
                self.add_audio_track();
            }
            if self.can_remove_audio_track()
                && track_chip_btn(ui, "−A", "Remove empty bottom Audio track", false).clicked()
            {
                self.remove_audio_track();
            }
            if let Some(notice) = &self.notice {
                ui.add_space(8.0);
                ui.label(RichText::new(notice).size(11.5).color(p.caution));
            }

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button_sized(ui, Icon::Fit, "Fit sequence", 22.0).clicked() {
                    do_fit = true;
                }
                if icon_button_sized(ui, Icon::Plus, "Zoom in (+)", 22.0).clicked() {
                    self.zoom_by(1.25);
                }
                ui.spacing_mut().slider_width = 100.0;
                let mut zoom = self.pps.ln();
                if ui
                    .add(egui::Slider::new(&mut zoom, 2f32.ln()..=600f32.ln()).show_value(false))
                    .on_hover_text("Timeline zoom")
                    .changed()
                {
                    self.pps = zoom.exp();
                }
                if icon_button_sized(ui, Icon::Minus, "Zoom out (−)", 22.0).clicked() {
                    self.zoom_by(0.8);
                }
            });
        });

        if do_undo {
            self.undo();
        }
        if do_redo {
            self.redo();
        }
        if do_marker {
            self.add_marker();
        }
        if do_split {
            self.split();
        }
        if do_dup {
            self.duplicate_selected();
        }
        if do_del {
            self.delete_selected();
        }
        if do_fit {
            self.fit_pending = true;
        }

        // Body: Left vertical Premiere tool dock + right timeline canvas
        let full = ui.available_rect_before_wrap();
        let (body_rect, _) = ui.allocate_exact_size(full.size(), Sense::hover());
        let tool_rect = Rect::from_min_size(body_rect.min, vec2(TOOL_DOCK_W, body_rect.height()));
        let tl_rect = Rect::from_min_max(
            pos2(tool_rect.right(), body_rect.top()),
            body_rect.max,
        );

        // Vertical Tool Dock (Selection, Track Select Forward, Razor)
        ui.painter().rect_filled(tool_rect, CornerRadius::ZERO, p.panel_header);
        ui.painter().line_segment(
            [tool_rect.right_top(), tool_rect.right_bottom()],
            Stroke::new(1.0, p.border_soft),
        );
        let mut tool_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(tool_rect.shrink(4.0))
                .layout(egui::Layout::top_down(Align::Center)),
        );
        tool_ui.spacing_mut().item_spacing.y = 4.0;
        if toggle_icon_button(
            &mut tool_ui,
            Icon::Cursor,
            "Selection Tool (V)",
            self.tool == TimelineTool::Select,
            28.0,
        )
        .clicked()
        {
            self.tool = TimelineTool::Select;
        }
        if toggle_icon_button(
            &mut tool_ui,
            Icon::TrackSelect,
            "Track Select Forward Tool (A)",
            self.tool == TimelineTool::TrackSelect,
            28.0,
        )
        .clicked()
        {
            self.tool = TimelineTool::TrackSelect;
        }
        if toggle_icon_button(
            &mut tool_ui,
            Icon::Scissors,
            "Razor Tool (C) — click a clip to slice",
            self.tool == TimelineTool::Razor,
            28.0,
        )
        .clicked()
        {
            self.tool = TimelineTool::Razor;
        }

        // Timeline Canvas
        let mut tl_ui = ui.new_child(egui::UiBuilder::new().max_rect(tl_rect.shrink2(vec2(6.0, 4.0))));
        self.timeline_canvas(&mut tl_ui);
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
        self.timeline_v_scroll = self.timeline_v_scroll.clamp(0.0, max_v_scroll);
        let max_scroll = (total - (area_w * 0.5 / self.pps) as f64).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);

        let pps = self.pps;
        let scroll = self.scroll;
        let to_x = |t: f64| x0 + ((t - scroll) as f32) * pps;
        let to_t = |x: f32| scroll + ((x - x0) / pps) as f64;

        let ruler = Rect::from_min_max(pos2(x0, rect.top()), pos2(rect.right(), rect.top() + RULER_H));
        let lanes_viewport = Rect::from_min_max(pos2(rect.left(), tracks_top), rect.max);

        // Compute Premiere vertical geometry: Vn..V1 top-to-bottom above divider, A1..An below divider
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

        // Top-left Premiere sequence timecode corner above track headers
        let corner_rect = Rect::from_min_max(rect.min, pos2(x0 - 4.0, ruler.bottom()));
        painter.rect(
            corner_rect,
            CornerRadius::same(2),
            p.panel_header,
            Stroke::new(1.0, p.border_soft),
            StrokeKind::Inside,
        );
        painter.text(
            corner_rect.center(),
            Align2::CENTER_CENTER,
            fmt_timecode(self.playhead),
            FontId::monospace(11.0),
            if self.clips.is_empty() { p.muted_dim } else { p.timecode },
        );

        let lane_painter = painter.with_clip_rect(lanes_viewport);

        // Center divider between Video tracks (V*) and Audio tracks (A*)
        if divider_y >= lanes_viewport.top() && divider_y <= lanes_viewport.bottom() {
            lane_painter.line_segment(
                [pos2(rect.left(), divider_y), pos2(rect.right(), divider_y)],
                Stroke::new(1.5, p.border_hi),
            );
        }

        // Premiere Pro Track Headers (Target Patching + Track Badge + Lock + Eye/Mute)
        let mut new_target_v = None;
        let mut new_target_a = None;
        let mut toggle_v_lock = None;
        let mut toggle_a_lock = None;
        let mut toggle_v_eye = None;
        let mut toggle_a_mute = None;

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
                let base_color = if is_audio { p.clip_audio_head } else { p.accent };
                let icon = if is_audio { Icon::Speaker } else { Icon::Film };

                let header = Rect::from_min_size(lane.min, vec2(HEADER_W - 4.0, lane.height()));
                let header_clip = header.intersect(lanes_viewport);
                lane_painter.rect(
                    header,
                    CornerRadius::same(2),
                    p.panel_header,
                    Stroke::new(
                        1.0,
                        if locked {
                            p.caution.gamma_multiply(0.55)
                        } else {
                            p.border_soft
                        },
                    ),
                    StrokeKind::Inside,
                );

                // Source Patching left column (28 px) - clickable to set target track!
                let patch_w = 28.0;
                let patch_col = Rect::from_min_size(header.min, vec2(patch_w, header.height()));
                lane_painter.line_segment(
                    [patch_col.right_top(), patch_col.right_bottom()],
                    Stroke::new(1.0, p.border_soft),
                );
                let src_badge = Rect::from_center_size(patch_col.center(), vec2(22.0, 18.0));
                if header_clip.contains(src_badge.center()) {
                    let patch_resp = ui
                        .new_child(egui::UiBuilder::new().max_rect(src_badge))
                        .allocate_exact_size(src_badge.size(), Sense::click())
                        .1;
                    lane_painter.rect(
                        src_badge,
                        CornerRadius::same(2),
                        if is_target {
                            base_color
                        } else if patch_resp.hovered() {
                            p.surface_hover
                        } else {
                            p.surface_elevated
                        },
                        Stroke::new(
                            1.0,
                            if is_target { base_color } else { p.border },
                        ),
                        StrokeKind::Inside,
                    );
                    lane_painter.text(
                        src_badge.center(),
                        Align2::CENTER_CENTER,
                        &badge,
                        FontId::new(10.0, theme::bold()),
                        if is_target { Color32::WHITE } else { p.muted },
                    );
                    if patch_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if patch_resp.clicked() {
                        if is_audio {
                            new_target_a = Some(idx);
                        } else {
                            new_target_v = Some(idx);
                        }
                    }
                    patch_resp.on_hover_text(format!("Patch new inserts to {badge}"));
                }

                // Track badge + icon
                let right_area_x = patch_col.right() + 6.0;
                let target_badge = Rect::from_min_size(
                    pos2(right_area_x, header.center().y - 9.0),
                    vec2(22.0, 18.0),
                );
                lane_painter.rect(
                    target_badge,
                    CornerRadius::same(2),
                    base_color.gamma_multiply(0.22),
                    Stroke::new(1.0, base_color.gamma_multiply(0.65)),
                    StrokeKind::Inside,
                );
                lane_painter.text(
                    target_badge.center(),
                    Align2::CENTER_CENTER,
                    &badge,
                    FontId::new(10.0, theme::bold()),
                    p.text,
                );
                icons::paint(
                    &lane_painter,
                    Rect::from_center_size(
                        pos2(target_badge.right() + 11.0, header.center().y),
                        Vec2::splat(13.0),
                    ),
                    icon,
                    p.muted,
                );

                // Lock/Unlock button
                let lock_x = header.right() - 42.0;
                let lock_rect = Rect::from_min_size(
                    pos2(lock_x, header.center().y - 9.0),
                    vec2(18.0, 18.0),
                );
                if header_clip.contains(lock_rect.center()) {
                    let mut lock_ui = ui.new_child(egui::UiBuilder::new().max_rect(lock_rect));
                    let lock_resp = lock_ui.allocate_exact_size(lock_rect.size(), Sense::click()).1;
                    let lock_bg = if locked {
                        p.caution_soft
                    } else if lock_resp.hovered() {
                        p.surface_hover
                    } else {
                        p.surface_elevated
                    };
                    let lock_fg = if locked { p.caution } else { p.muted };
                    lane_painter.rect(
                        lock_rect,
                        CornerRadius::same(2),
                        lock_bg,
                        Stroke::new(
                            1.0,
                            if locked {
                                p.caution.gamma_multiply(0.6)
                            } else {
                                p.border
                            },
                        ),
                        StrokeKind::Inside,
                    );
                    icons::paint(
                        &lane_painter,
                        Rect::from_center_size(lock_rect.center(), Vec2::splat(11.5)),
                        if locked { Icon::Lock } else { Icon::Unlock },
                        lock_fg,
                    );
                    if lock_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if lock_resp.clicked() {
                        if is_audio {
                            toggle_a_lock = Some(idx);
                        } else {
                            toggle_v_lock = Some(idx);
                        }
                    }
                    lock_resp.on_hover_text(if locked {
                        format!("Unlock {badge} track")
                    } else {
                        format!("Lock {badge} track")
                    });
                }

                // Eye toggle on V* / Mute toggle on A*
                let sec_rect = Rect::from_min_size(
                    pos2(header.right() - 22.0, header.center().y - 9.0),
                    vec2(18.0, 18.0),
                );
                if header_clip.contains(sec_rect.center()) {
                    let mut sec_ui = ui.new_child(egui::UiBuilder::new().max_rect(sec_rect));
                    let resp = sec_ui.allocate_exact_size(sec_rect.size(), Sense::click()).1;
                    if !is_audio {
                        let bg = if active { p.surface_elevated } else { p.surface };
                        lane_painter.rect(
                            sec_rect,
                            CornerRadius::same(2),
                            if resp.hovered() { p.surface_hover } else { bg },
                            Stroke::new(1.0, p.border),
                            StrokeKind::Inside,
                        );
                        icons::paint(
                            &lane_painter,
                            Rect::from_center_size(sec_rect.center(), Vec2::splat(12.0)),
                            Icon::Eye,
                            if active { p.text_soft } else { p.muted_dim },
                        );
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            toggle_v_eye = Some(idx);
                        }
                        resp.on_hover_text(if active {
                            format!("Hide {badge} track output")
                        } else {
                            format!("Show {badge} track output")
                        });
                    } else {
                        let muted = !active;
                        let bg = if muted {
                            p.danger_soft
                        } else if resp.hovered() {
                            p.surface_hover
                        } else {
                            p.surface_elevated
                        };
                        let fg = if muted { p.danger_text } else { p.muted };
                        lane_painter.rect(
                            sec_rect,
                            CornerRadius::same(2),
                            bg,
                            Stroke::new(
                                1.0,
                                if muted { p.danger_border } else { p.border },
                            ),
                            StrokeKind::Inside,
                        );
                        lane_painter.text(
                            sec_rect.center(),
                            Align2::CENTER_CENTER,
                            "M",
                            FontId::new(10.0, theme::bold()),
                            fg,
                        );
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            toggle_a_mute = Some(idx);
                        }
                        resp.on_hover_text(if muted {
                            format!("Unmute {badge} track")
                        } else {
                            format!("Mute {badge} track")
                        });
                    }
                }

                // Lane background
                lane_painter.rect(
                    Rect::from_min_max(pos2(x0, lane.top()), lane.max),
                    CornerRadius::same(2),
                    p.input_bg,
                    Stroke::new(1.0, p.border_soft),
                    StrokeKind::Inside,
                );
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
        if let Some(a) = toggle_a_mute {
            self.audio_tracks[a].active = !self.audio_tracks[a].active;
            if self.playing.is_some() {
                let t = self.playhead;
                self.seek(t);
            }
        }

        // Time ruler + subtle vertical gridlines across track lanes
        painter.rect_filled(ruler, CornerRadius::ZERO, p.panel_header);
        painter.line_segment(
            [ruler.left_bottom(), ruler.right_bottom()],
            Stroke::new(1.0, p.border_soft),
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
            painter.line_segment(
                [
                    pos2(x, ruler.bottom() - if major { 9.0 } else { 4.0 }),
                    pos2(x, ruler.bottom()),
                ],
                Stroke::new(1.0, if major { p.muted } else { p.border_hi }),
            );
            if major {
                lane_painter.line_segment(
                    [pos2(x, lanes_viewport.top()), pos2(x, lanes_viewport.bottom())],
                    Stroke::new(1.0, p.border_soft.gamma_multiply(0.45)),
                );
                painter.text(
                    pos2(x + 5.0, ruler.top() + 3.0),
                    Align2::LEFT_TOP,
                    fmt_time(t, step < 1.0),
                    FontId::monospace(10.5),
                    p.muted,
                );
            }
        }

        // Clips
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let hover_pos = ui.input(|i| i.pointer.hover_pos());
        let razor = self.tool == TimelineTool::Razor;
        let mut clicked_clip = None;
        let mut razor_cut_t = None;
        let mut new_drag = None;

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
            let video_rect = Rect::from_min_max(
                pos2(x_a + 0.5, v_lane.top() + 1.0),
                pos2(x_b - 0.5, v_lane.bottom() - 1.0),
            );
            let has_audio = self.clip_has_audio(clip);
            let a_lane = a_lanes[clip.a_track.min(a_count - 1)];
            let audio_rect = has_audio.then(|| {
                Rect::from_min_max(
                    pos2(x_a + 0.5, a_lane.top() + 1.0),
                    pos2(x_b - 0.5, a_lane.bottom() - 1.0),
                )
            });

            let id = ui.scope_id().with(("clip", clip.id));
            let v_hit = video_rect.intersect(lanes_viewport);
            let v_resp = (v_hit.width() > 0.5 && v_hit.height() > 0.5)
                .then(|| ui.interact(v_hit, id.with("v"), Sense::click_and_drag()));
            let a_resp = audio_rect.and_then(|ar| {
                let ah = ar.intersect(lanes_viewport);
                (ah.width() > 0.5 && ah.height() > 0.5)
                    .then(|| ui.interact(ah, id.with("a"), Sense::click_and_drag()))
            });

            let clip_locked = self.clip_locked(clip);
            let v_hovered = v_resp.as_ref().is_some_and(|r| r.hovered());
            let a_hovered = a_resp.as_ref().is_some_and(|r| r.hovered());
            let any_hovered = v_hovered || a_hovered;
            let any_clicked =
                v_resp.as_ref().is_some_and(|r| r.clicked()) || a_resp.as_ref().is_some_and(|r| r.clicked());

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
                for (tag, part_rect) in std::iter::once(("vl", video_rect)).chain(audio_rect.map(|ar| ("al", ar))) {
                    let part_vis = part_rect.intersect(lanes_viewport);
                    if part_vis.width() < 8.0 || part_vis.height() < 4.0 {
                        continue;
                    }
                    let handle_w = 7.0f32.min(part_rect.width() / 3.0);
                    let l_rect = Rect::from_min_size(part_rect.min, vec2(handle_w, part_rect.height()))
                        .intersect(lanes_viewport);
                    let r_rect = Rect::from_min_size(
                        pos2(part_rect.right() - handle_w, part_rect.top()),
                        vec2(handle_w, part_rect.height()),
                    )
                    .intersect(lanes_viewport);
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
                                grab_x: pointer.map(|pt| pt.x).unwrap_or(0.0),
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
                            anchor_t: pointer.map(|pt| to_t(pt.x)).unwrap_or(clip.timeline_start),
                            orig_start: clip.timeline_start,
                            orig_v: clip.v_track,
                            orig_a: clip.a_track,
                            is_audio_drag: false,
                        });
                    } else if a_resp.as_ref().is_some_and(|r| r.drag_started()) {
                        new_drag = Some(Drag::Move {
                            id: clip.id,
                            anchor_t: pointer.map(|pt| to_t(pt.x)).unwrap_or(clip.timeline_start),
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
            let forward_selected = forward_anchor.is_some_and(|ft| clip.timeline_start >= ft - 1e-4);
            let moving = matches!(self.drag, Some(Drag::Move { id, .. }) if id == clip.id);
            let source = &self.sources[clip.source];
            let is_image_clip = source.info.as_ref().is_some_and(|info| info.is_image);

            // Render Video clip block
            let v_clip_area = video_rect.intersect(lanes_viewport);
            if v_clip_area.width() > 0.5 && v_clip_area.height() > 0.5 {
                let clip_painter = painter.with_clip_rect(v_clip_area);
                let head_h = CLIP_HEAD_H.min(video_rect.height() * 0.45).max(12.0);
                let head_rect = Rect::from_min_size(video_rect.min, vec2(video_rect.width(), head_h));
                let strip_rect = Rect::from_min_max(
                    pos2(video_rect.left(), head_rect.bottom()),
                    video_rect.max,
                );
                clip_painter.rect_filled(video_rect, CornerRadius::same(2), p.clip_video);
                if let Some((_, first_tex)) = source.thumbs.first() {
                    if strip_rect.height() > 6.0 {
                        let tile =
                            first_tex.size_vec2() * (strip_rect.height() / first_tex.size_vec2().y);
                        let mut x = strip_rect.left();
                        while x < strip_rect.right() && tile.x > 4.0 {
                            if x + tile.x >= x0 && x <= rect.right() {
                                let t = clip.start
                                    + ((x - strip_rect.left() + tile.x / 2.0) / pps) as f64;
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
                let head_color = if selected || forward_selected {
                    p.accent
                } else if is_image_clip {
                    p.clip_image_head
                } else {
                    p.clip_video_head
                };
                clip_painter.rect_filled(head_rect, CornerRadius::ZERO, head_color);
                if video_rect.width() > 54.0 {
                    let fx_rect = Rect::from_min_size(
                        pos2(head_rect.left() + 4.0, head_rect.center().y - 5.5),
                        vec2(16.0, 11.0),
                    );
                    clip_painter.rect_filled(
                        fx_rect,
                        CornerRadius::same(2),
                        Color32::from_black_alpha(120),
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
                        FontId::proportional(10.5),
                        if selected || forward_selected {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(18, 22, 28)
                        },
                    );
                } else if video_rect.width() > 24.0 {
                    clip_painter.text(
                        pos2(head_rect.left() + 4.0, head_rect.center().y),
                        Align2::LEFT_CENTER,
                        &source.name,
                        FontId::proportional(10.0),
                        Color32::WHITE,
                    );
                }
            }

            // Render Audio clip block when clip has audio
            if let Some(a_rect) = audio_rect {
                let a_clip_area = a_rect.intersect(lanes_viewport);
                if a_clip_area.width() > 0.5 && a_clip_area.height() > 0.5 {
                    let audio_painter = painter.with_clip_rect(a_clip_area);
                    let track_muted = !self.track_audio_audible(clip.a_track);
                    let muted = clip.muted || track_muted;
                    audio_painter.rect_filled(
                        a_rect,
                        CornerRadius::same(2),
                        if muted { p.surface } else { p.clip_audio },
                    );
                    let a_head_h = 13.0f32.min(a_rect.height() * 0.45).max(10.0);
                    let a_head_rect = Rect::from_min_size(a_rect.min, vec2(a_rect.width(), a_head_h));
                    audio_painter.rect_filled(
                        a_head_rect,
                        CornerRadius::ZERO,
                        if selected || forward_selected {
                            p.accent
                        } else if muted {
                            p.surface_elevated
                        } else {
                            p.clip_audio_head
                        },
                    );
                    if a_rect.width() > 48.0 {
                        audio_painter.text(
                            pos2(a_head_rect.left() + 5.0, a_head_rect.center().y),
                            Align2::LEFT_CENTER,
                            &source.name,
                            FontId::proportional(10.0),
                            if selected || forward_selected {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(235, 244, 238)
                            },
                        );
                    }
                    let wave_area =
                        Rect::from_min_max(pos2(a_rect.left(), a_head_rect.bottom()), a_rect.max);
                    if !source.wave.is_empty() && !muted {
                        let mid = wave_area.center().y;
                        audio_painter.line_segment(
                            [
                                pos2(a_rect.left().max(x0), mid),
                                pos2(a_rect.right().min(rect.right()), mid),
                            ],
                            Stroke::new(1.0, p.wave.gamma_multiply(0.24)),
                        );
                        let half = (wave_area.height() / 2.0 - 2.0).max(2.0);
                        let wave_color = p.wave.gamma_multiply(0.95);
                        let mut x = a_rect.left().max(x0);
                        let end = a_rect.right().min(rect.right());
                        while x < end {
                            let t = clip.start + ((x - a_rect.left()) / pps) as f64;
                            let idx = (t * media::WAVE_RATE) as usize;
                            let peak = (source.wave.get(idx).copied().unwrap_or(0.0) * clip.volume)
                                .min(1.0);
                            let h = (peak * half).max(0.5);
                            audio_painter.line_segment(
                                [pos2(x, mid - h), pos2(x, mid + h)],
                                Stroke::new(1.0, wave_color),
                            );
                            x += 2.0;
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

            // Borders / selection highlight (Premiere Pro crisp bright selection stroke)
            let border = if selected || forward_selected {
                Stroke::new(1.5, Color32::WHITE)
            } else {
                Stroke::new(1.0, Color32::from_black_alpha(120))
            };
            for r in std::iter::once(video_rect).chain(audio_rect) {
                let cr = r.intersect(lanes_viewport);
                if cr.width() > 0.5 && cr.height() > 0.5 {
                    lane_painter.rect_stroke(cr, CornerRadius::same(2), border, StrokeKind::Inside);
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
                    lane_painter.rect_filled(
                        r,
                        CornerRadius::same(1),
                        Color32::from_white_alpha(200),
                    );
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
                let lane_area = Rect::from_min_max(pos2(x0, lane.top()), lane.max).intersect(lanes_viewport);
                if lane_area.height() < 4.0 {
                    continue;
                }
                let label = if is_audio {
                    format!("A{} LOCKED", idx + 1)
                } else {
                    format!("V{} LOCKED", idx + 1)
                };
                lane_painter.rect_filled(
                    lane_area,
                    CornerRadius::same(2),
                    Color32::from_black_alpha(65),
                );
                lane_painter.rect_stroke(
                    lane_area,
                    CornerRadius::same(2),
                    Stroke::new(1.0, p.caution.gamma_multiply(0.45)),
                    StrokeKind::Inside,
                );
                lane_painter.text(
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
                if pos.x >= x0 && lanes_viewport.contains(pos) {
                    lane_painter.line_segment(
                        [
                            pos2(pos.x, lanes_viewport.top()),
                            pos2(pos.x, lanes_viewport.bottom()),
                        ],
                        Stroke::new(1.5, p.danger),
                    );
                }
            }
        }

        if let Some(t) = razor_cut_t {
            self.split_at(t);
        }

        if let Some(drag) = new_drag {
            self.push_undo();
            if let Drag::Trim { id, .. } | Drag::Move { id, .. } = drag {
                self.selected = Some(id);
            }
            self.drag = Some(drag);
        }

        if self.drag.is_none() && response.drag_started() {
            self.drag = Some(Drag::Playhead);
            self.stop();
        }
        if response.clicked() && clicked_clip.is_none() && razor_cut_t.is_none() {
            if let Some(pos) = pointer {
                if pos.x >= x0 {
                    let t = self.snap_time(to_t(pos.x), pps, None);
                    self.seek(t);
                }
                if pos.y > ruler.bottom() && to_t(pos.x) > total {
                    self.selected = None;
                }
            }
        }
        if let Some(id) = clicked_clip {
            self.selected = Some(id);
            if let Some(pos) = pointer {
                self.seek(to_t(pos.x));
            }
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
                grab_x,
            }) => {
                if let (Some(index), Some(pos)) = (self.index_of(id), pointer) {
                    let duration = self.sources[self.clips[index].source]
                        .info
                        .as_ref()
                        .map(|i| i.duration)
                        .unwrap_or(end);
                    let dt = ((pos.x - grab_x) / pps) as f64;
                    if left {
                        let new_start = (start + dt)
                            .clamp(0.0, end - MIN_CLIP)
                            .max(start - orig_timeline_start);
                        let delta = new_start - start;
                        self.clips[index].start = new_start;
                        self.clips[index].timeline_start = (orig_timeline_start + delta).max(0.0);
                        self.playhead = self.clips[index].timeline_start;
                    } else {
                        self.clips[index].end = (end + dt).clamp(start + MIN_CLIP, duration);
                        self.playhead =
                            self.clips[index].timeline_end() - 1.0 / PREVIEW_FPS;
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
                            has_audio,
                            c.timeline_start,
                            c.len(),
                            c.id,
                        );
                        self.clips[index].timeline_start = placed;
                        self.playhead = placed;
                        self.after_edit();
                    }
                    let _ = (orig_v, orig_a);
                }
            }
            None => {}
        }
        if released && self.drag.is_some() {
            if matches!(self.drag, Some(Drag::Trim { .. })) {
                self.after_edit();
            }
            self.drag = None;
        }

        // Timeline markers (green flags on ruler)
        for &mt in &self.markers {
            let mx = to_x(mt);
            if mx >= x0 && mx <= rect.right() {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(mx - 4.0, ruler.top() + 1.0),
                        pos2(mx + 4.0, ruler.top() + 1.0),
                        pos2(mx + 4.0, ruler.top() + 7.0),
                        pos2(mx, ruler.top() + 11.0),
                        pos2(mx - 4.0, ruler.top() + 7.0),
                    ],
                    p.success,
                    Stroke::NONE,
                ));
            }
        }

        // Premiere Blue Playhead across ruler and all tracks
        let x = to_x(self.playhead);
        if x >= x0 - 1.0 && x <= rect.right() {
            lane_painter.line_segment(
                [
                    pos2(x, lanes_viewport.top()),
                    pos2(x, lanes_viewport.bottom()),
                ],
                Stroke::new(1.5, p.accent_hi),
            );
            painter.line_segment(
                [pos2(x, ruler.top() + 5.0), pos2(x, ruler.bottom())],
                Stroke::new(1.5, p.accent_hi),
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    pos2(x - 5.5, ruler.top()),
                    pos2(x + 5.5, ruler.top()),
                    pos2(x + 5.5, ruler.top() + 7.0),
                    pos2(x, ruler.top() + 13.0),
                    pos2(x - 5.5, ruler.top() + 7.0),
                ],
                p.accent,
                Stroke::NONE,
            ));
        }

        if self.clips.is_empty() {
            lane_painter.text(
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

    fn start_export(&mut self, ctx: &egui::Context) {
        let Some(first) = self
            .clips
            .first()
            .map(|c| self.sources[c.source].path.clone())
        else {
            return;
        };
        let suggested = export::default_output(&first);
        let mut dialog = rfd::FileDialog::new()
            .set_title("Export video")
            .add_filter("MP4 video", &["mp4"])
            .set_file_name(file_name(&suggested));
        if let Some(dir) = suggested.parent().filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(mut output) = dialog.save_file() else {
            return;
        };
        if output.extension().is_none() {
            output.set_extension("mp4");
        }
        if self.sources.iter().any(|s| s.path == output) {
            self.export = ExportState::Done(Err(
                "Choose a different file name; this one is used by a clip in the project.".into(),
            ));
            return;
        }

        let (width, height) = self.project_size();
        let mut active_sources = Vec::new();
        let mut remap = std::collections::HashMap::new();
        let mut export_clips = Vec::with_capacity(self.clips.len());
        for c in &self.clips {
            let has_audio = self.clip_has_audio(c);
            let video_visible = self.track_video_visible(c.v_track);
            let audio_audible = has_audio && !c.muted && self.track_audio_audible(c.a_track) && c.volume > 0.0;
            if !video_visible && !audio_audible {
                continue;
            }
            let new_src = *remap.entry(c.source).or_insert_with(|| {
                let idx = active_sources.len();
                active_sources.push(self.sources[c.source].path.clone());
                idx
            });
            export_clips.push(ExportClip {
                source: new_src,
                start: c.start,
                end: c.end,
                timeline_start: c.timeline_start,
                v_track: c.v_track,
                a_track: c.a_track,
                volume: if c.muted { 0.0 } else { c.volume },
                has_audio,
                video_visible,
                audio_audible,
            });
        }
        let job = ExportJob {
            sources: active_sources,
            clips: export_clips,
            width,
            height,
            fps: self.export_fps,
            quality: self.quality,
            scale_mode: self.scale_mode,
            output,
        };
        self.export = match export::start(job, ctx.clone()) {
            Ok(handle) => ExportState::Running(handle),
            Err(err) => ExportState::Done(Err(format!("{err:#}"))),
        };
    }

    fn export_dialog(&mut self, ctx: &egui::Context) {
        if matches!(self.export, ExportState::Closed) {
            return;
        }
        let p = pal();
        let mut close = false;
        let mut start = false;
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
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Export Settings")
                                    .size(15.0)
                                    .family(theme::bold())
                                    .color(p.text),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new("H.264 · MP4 · AAC")
                                        .font(FontId::monospace(11.0))
                                        .color(p.muted),
                                );
                            });
                        });
                        ui.add_space(12.0);
                        ui.label(RichText::new("Aspect Ratio").size(11.5).color(p.muted));
                        let ratio_opts: Vec<(AspectRatio, &str)> =
                            AspectRatio::ALL.iter().map(|r| (*r, r.label())).collect();
                        select_enum(
                            ui,
                            "export_aspect_ratio",
                            self.aspect_ratio.label(),
                            &ratio_opts,
                            &mut self.aspect_ratio,
                        );
                        ui.add_space(10.0);
                        ui.label(RichText::new("Resolution").size(11.5).color(p.muted));
                        let options = self.resolution_options();
                        segmented(ui, "export_res", &mut self.resolution, &options);
                        ui.add_space(10.0);
                        ui.label(RichText::new("Clip Scaling").size(11.5).color(p.muted));
                        segmented(
                            ui,
                            "export_scale_mode",
                            &mut self.scale_mode,
                            &ScaleMode::ALL.map(|m| (m, None, m.label())),
                        );
                        ui.add_space(10.0);
                        ui.label(RichText::new("Frame rate").size(11.5).color(p.muted));
                        segmented(
                            ui,
                            "export_fps",
                            &mut self.export_fps,
                            &[
                                (24u32, None, "24 fps"),
                                (30, None, "30 fps"),
                                (60, None, "60 fps"),
                            ],
                        );
                        ui.add_space(10.0);
                        ui.label(RichText::new("Quality").size(11.5).color(p.muted));
                        segmented(
                            ui,
                            "export_quality",
                            &mut self.quality,
                            &ExportQuality::ALL.map(|q| (q, None, q.label())),
                        );
                        ui.add_space(10.0);
                        prop_row(
                            ui,
                            "Estimated output",
                            &format!(
                                "{w}×{h} · {} · {} clips",
                                fmt_time(self.total(), false),
                                self.clips.len()
                            ),
                        );
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                            if button_sized(ui, None, "Cancel", ButtonKind::Secondary, half, 32.0)
                                .clicked()
                            {
                                close = true;
                            }
                            if button_sized(
                                ui,
                                Some(Icon::Export),
                                "Export…",
                                ButtonKind::Primary,
                                half,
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
                        ui.label(
                            RichText::new(format!("{:.0}% complete", fraction * 100.0))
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
// Premiere-style Panel Primitives & Helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct WorkspaceLayout {
    inspector: Rect,
    program: Rect,
    project: Rect,
    timeline: Rect,
    h_split: Rect,
    top_v_split: Rect,
    bottom_v_split: Rect,
}

/// Clamps the primary pane extent so neither pane shrinks below its usable minimum.
fn split_bounds(avail: f32, min_primary: f32, min_secondary: f32) -> (f32, f32) {
    let min_p = min_primary.min(avail * 0.45);
    let max_p = (avail - min_secondary.min(avail * 0.45)).max(min_p);
    (min_p, max_p)
}

/// Computes the 4-quadrant rects and splitter handles deterministically from user fractions.
fn compute_workspace_rects(
    workspace: Rect,
    bottom_frac: f32,
    inspector_frac: f32,
    project_frac: f32,
) -> WorkspaceLayout {
    let avail_h = (workspace.height() - SPLITTER_GAP).max(120.0);
    let (min_bh, max_bh) = split_bounds(avail_h, MIN_BOTTOM_H, MIN_TOP_H);
    let bottom_h = (avail_h * bottom_frac).clamp(min_bh, max_bh);
    let top_h = (avail_h - bottom_h).max(60.0);

    let split_y = workspace.top() + top_h;
    let top_row = Rect::from_min_max(workspace.min, pos2(workspace.right(), split_y));
    let h_split = Rect::from_min_max(
        pos2(workspace.left(), split_y),
        pos2(workspace.right(), split_y + SPLITTER_GAP),
    );
    let bottom_row = Rect::from_min_max(
        pos2(workspace.left(), split_y + SPLITTER_GAP),
        workspace.max,
    );

    let top_avail_w = (top_row.width() - SPLITTER_GAP).max(160.0);
    let (min_iw, max_iw) = split_bounds(top_avail_w, MIN_INSPECTOR_W, MIN_PROGRAM_W);
    let insp_w = (top_avail_w * inspector_frac).clamp(min_iw, max_iw);
    let top_split_x = top_row.left() + insp_w;
    let inspector = Rect::from_min_max(top_row.min, pos2(top_split_x, top_row.bottom()));
    let top_v_split = Rect::from_min_max(
        pos2(top_split_x, top_row.top()),
        pos2(top_split_x + SPLITTER_GAP, top_row.bottom()),
    );
    let program = Rect::from_min_max(pos2(top_split_x + SPLITTER_GAP, top_row.top()), top_row.max);

    let bot_avail_w = (bottom_row.width() - SPLITTER_GAP).max(160.0);
    let (min_pw, max_pw) = split_bounds(bot_avail_w, MIN_PROJECT_W, MIN_TIMELINE_W);
    let proj_w = (bot_avail_w * project_frac).clamp(min_pw, max_pw);
    let bot_split_x = bottom_row.left() + proj_w;
    let project = Rect::from_min_max(bottom_row.min, pos2(bot_split_x, bottom_row.bottom()));
    let bottom_v_split = Rect::from_min_max(
        pos2(bot_split_x, bottom_row.top()),
        pos2(bot_split_x + SPLITTER_GAP, bottom_row.bottom()),
    );
    let timeline = Rect::from_min_max(
        pos2(bot_split_x + SPLITTER_GAP, bottom_row.top()),
        bottom_row.max,
    );

    WorkspaceLayout {
        inspector,
        program,
        project,
        timeline,
        h_split,
        top_v_split,
        bottom_v_split,
    }
}

/// Interactive resize divider with cursor feedback and subtle highlight on hover/drag.
fn drag_splitter(ui: &mut egui::Ui, id: &str, rect: Rect, vertical_bar: bool) -> egui::Response {
    let p = pal();
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(if vertical_bar {
            CursorIcon::ResizeHorizontal
        } else {
            CursorIcon::ResizeVertical
        });
    }
    let (color, width) = if resp.dragged() {
        (p.accent, 2.0)
    } else if resp.hovered() {
        (p.border_hi, 2.0)
    } else {
        (p.border_soft.gamma_multiply(0.45), 1.0)
    };
    let line = if vertical_bar {
        let x = rect.center().x;
        [pos2(x, rect.top() + 4.0), pos2(x, rect.bottom() - 4.0)]
    } else {
        let y = rect.center().y;
        [pos2(rect.left() + 4.0, y), pos2(rect.right() - 4.0, y)]
    };
    ui.painter().line_segment(line, Stroke::new(width, color));
    resp
}

fn dock_panel<R>(ui: &mut egui::Ui, focused: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> bool {
    let p = pal();
    let max_w = ui.available_width();
    let min_h = ui.available_height();
    let frame = egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, if focused { p.accent } else { p.border }))
        .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
        .show(ui, |ui| {
            // Lock panel frame strictly to its allocated split rect so child widgets never resize it
            ui.set_min_size(vec2(max_w, min_h));
            ui.set_max_width(max_w);
            add(ui)
        });
    let panel_rect = frame.response.rect;
    ui.ctx()
        .input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|pt| panel_rect.contains(pt)))
}

fn panel_tab_bar<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = pal();
    let frame = egui::Frame::new()
        .fill(p.panel_header)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_height(PANEL_TAB_H - 6.0);
            ui.horizontal_centered(add).inner
        });
    let rect = frame.response.rect;
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, p.border_soft),
    );
    frame.inner
}

fn panel_tab(ui: &mut egui::Ui, title: &str, active: bool) -> egui::Response {
    let p = pal();
    let font = FontId::new(12.0, theme::bold());
    let fg = if active { p.text } else { p.muted };
    let galley = ui.painter().layout_no_wrap(title.to_string(), font, fg);
    let w = (galley.size().x + 14.0).min(240.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, PANEL_TAB_H - 6.0), Sense::click());
    if resp.hovered() && !active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(2), p.surface_hover);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().galley(
        pos2(rect.left() + 7.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    if active {
        ui.painter().line_segment(
            [
                pos2(rect.left() + 2.0, rect.bottom() + 2.0),
                pos2(rect.right() - 2.0, rect.bottom() + 2.0),
            ],
            Stroke::new(2.0, p.accent),
        );
    }
    resp
}

fn nle_section(ui: &mut egui::Ui, title: &str) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), p.panel_header);
    ui.painter().text(
        pos2(rect.left() + 6.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("▾  {title}"),
        FontId::new(11.5, theme::bold()),
        p.text_soft,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), Vec2::splat(11.5)),
        Icon::Stopwatch,
        p.muted_dim,
    );
    ui.add_space(4.0);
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
    if active {
        ui.painter().rect(
            rect,
            CornerRadius::same(3),
            p.accent_soft,
            Stroke::new(1.0, p.accent),
            StrokeKind::Inside,
        );
    } else if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(3), p.surface_hover);
    }
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(size * 0.58)),
        icon,
        if active { p.accent_hi } else { p.text_soft },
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

fn separator(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 18.0), Sense::hover());
    ui.painter().line_segment(
        [rect.center_top(), rect.center_bottom()],
        Stroke::new(1.0, pal().border),
    );
}

fn play_button(ui: &mut egui::Ui, playing: bool) -> egui::Response {
    let p = pal();
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let enabled = ui.is_enabled();
    let hovered = response.hovered() && enabled;
    let fill = if !enabled {
        p.surface_elevated
    } else if playing {
        p.accent
    } else if hovered {
        p.surface_hover
    } else {
        p.surface_elevated
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(3),
        fill,
        Stroke::new(1.0, if playing { p.accent_hi } else { p.border_hi }),
        StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            rect.center() + vec2(if playing { 0.0 } else { 1.0 }, 0.0),
            Vec2::splat(14.0),
        ),
        if playing { Icon::Pause } else { Icon::Play },
        if enabled { Color32::WHITE } else { p.muted_dim },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.on_hover_text_if(
        true,
        if playing {
            "Pause (Space / K)"
        } else {
            "Play (Space / L)"
        },
    )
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

fn track_chip_btn(ui: &mut egui::Ui, label: &str, tooltip: &str, accent: bool) -> egui::Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 20.0), Sense::click());
    let hovered = resp.hovered();
    let fill = if hovered {
        p.surface_hover
    } else if accent {
        p.surface_elevated
    } else {
        p.surface
    };
    let border = if hovered && accent { p.accent } else { p.border };
    ui.painter()
        .rect(rect, CornerRadius::same(2), fill, Stroke::new(1.0, border), StrokeKind::Inside);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(10.0, theme::bold()),
        if accent { p.text } else { p.muted },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

fn pill_choice(ui: &mut egui::Ui, label: &str, active: bool, active_color: Color32) -> egui::Response {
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
        if active { Color32::WHITE } else { p.muted },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// "00:01:05.40" Premiere-style sequence timecode.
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
            Clip {
                id: 1,
                source: 0,
                start: 0.0,
                end: 5.0,
                timeline_start: 0.0,
                v_track: 0,
                a_track: 0,
                volume: 1.0,
                muted: false,
            },
            Clip {
                id: 2,
                source: 1,
                start: 0.0,
                end: 2.0,
                timeline_start: 1.0,
                v_track: 1,
                a_track: 1,
                volume: 1.0,
                muted: false,
            },
        ];
        // At t=1.5 both V1 and V2 cover playhead; V2 wins
        assert_eq!(ed.locate(1.5).map(|(i, _)| ed.clips[i].id), Some(2));
        // Hiding V2 eye falls back cleanly to V1
        ed.video_tracks[1].active = false;
        assert_eq!(ed.locate(1.5).map(|(i, _)| ed.clips[i].id), Some(1));
        assert!((ed.total() - 5.0).abs() < 1e-9);
    }

    #[test]
    fn non_overlapping_start_pushes_past_same_track_clip() {
        let mut ed = Editor::new(&egui::Context::default());
        ed.clips = vec![Clip {
            id: 1,
            source: 0,
            start: 0.0,
            end: 4.0,
            timeline_start: 2.0,
            v_track: 0,
            a_track: 0,
            volume: 1.0,
            muted: false,
        }];
        let t = ed.non_overlapping_start(0, 0, false, 3.0, 2.0, 2);
        assert!((t - 6.0).abs() < 1e-9);
        // On V2 (v_track=1), 3.0 does not overlap V1 and stays at 3.0
        let t_v2 = ed.non_overlapping_start(1, 1, false, 3.0, 2.0, 2);
        assert!((t_v2 - 3.0).abs() < 1e-9);
    }

    #[test]
    fn workspace_layout_preserves_user_split_ratios() {
        let workspace = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0 + SPLITTER_GAP, 720.0 + SPLITTER_GAP));
        let layout = compute_workspace_rects(workspace, 0.40, 0.25, 0.20);
        assert!((layout.inspector.width() - 320.0).abs() < 1e-3);
        assert!((layout.program.width() - 960.0).abs() < 1e-3);
        assert!((layout.project.width() - 256.0).abs() < 1e-3);
        assert!((layout.timeline.width() - 1024.0).abs() < 1e-3);
        assert!((layout.timeline.height() - 288.0).abs() < 1e-3);
        assert!((layout.program.height() - 432.0).abs() < 1e-3);

        // User drags Effect Controls wider and Timeline shorter; exact ratios hold
        let custom = compute_workspace_rects(workspace, 0.30, 0.45, 0.30);
        assert!((custom.inspector.width() - 576.0).abs() < 1e-3);
        assert!((custom.program.width() - 704.0).abs() < 1e-3);
        assert!((custom.timeline.height() - 216.0).abs() < 1e-3);
    }
}
