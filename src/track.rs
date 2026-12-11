//! What happened on the screen while recording: where the cursor was and
//! what shape it had, the clicks, the shortcuts, when there was typing, and
//! which program was in front.
//!
//! A [`Tracker`] polls the platform's input state (see the backends'
//! `InputPoller`) on a thread of its own while a recording runs, and saves an
//! [`EventLog`] next to the video (`name.events.json`). The editor reads it to
//! draw an editable cursor, place zooms, show shortcuts and mark chapters.
//!
//! Typing stays private: plain keys are saved as moments of typing, without
//! which key it was. Only shortcuts (a key with Ctrl, Alt or the Windows or
//! Command key) and keys such as Enter, Tab, Esc and the arrows are named.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::backend::InputPoller;
use crate::media::{CaptureTarget, RecordingOptions};

/// The format version written by this build.
pub const VERSION: u32 = 1;

/// How often the input state is read.
const POLL: Duration = Duration::from_millis(8);
/// How often the program in front and a recorded window's position are read.
const SLOW_POLL: Duration = Duration::from_millis(250);

// ---------------------------------------------------------------------------
// Input samples (filled in by the backends)
// ---------------------------------------------------------------------------

/// The shape of the cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorKind {
    #[default]
    Arrow,
    /// The text cursor (I-beam).
    Text,
    /// The pointing hand over links and buttons.
    Hand,
    /// The program hid the cursor.
    Hidden,
}

/// A key, as the backends report it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyId {
    Ctrl,
    Alt,
    Shift,
    /// The Windows key, Command on a Mac, Super on Linux.
    Meta,
    /// A character key: letters (upper case), digits and punctuation.
    Char(char),
    /// F1 to F24.
    Function(u8),
    /// Enter, Tab, Esc, the arrows and the like, by their label.
    Named(&'static str),
}

impl KeyId {
    fn is_modifier(self) -> bool {
        matches!(self, KeyId::Ctrl | KeyId::Alt | KeyId::Shift | KeyId::Meta)
    }

    fn label(self) -> String {
        match self {
            KeyId::Ctrl => if cfg!(target_os = "macos") {
                "⌃"
            } else {
                "Ctrl"
            }
            .into(),
            KeyId::Alt => if cfg!(target_os = "macos") {
                "⌥"
            } else {
                "Alt"
            }
            .into(),
            KeyId::Shift => if cfg!(target_os = "macos") {
                "⇧"
            } else {
                "Shift"
            }
            .into(),
            KeyId::Meta => if cfg!(target_os = "macos") {
                "⌘"
            } else if cfg!(windows) {
                "Win"
            } else {
                "Super"
            }
            .into(),
            KeyId::Char(c) => c.to_uppercase().to_string(),
            KeyId::Function(n) => format!("F{n}"),
            KeyId::Named(name) => name.into(),
        }
    }
}

/// The input state at one moment.
#[derive(Clone, Debug, Default)]
pub struct InputSample {
    /// Screen position in physical pixels.
    pub cursor: Option<(i32, i32)>,
    pub visible: bool,
    pub kind: CursorKind,
    /// Bit 0 left, bit 1 right, bit 2 middle.
    pub buttons: u8,
    /// Keys held down.
    pub keys: Vec<KeyId>,
}

// ---------------------------------------------------------------------------
// The saved log
// ---------------------------------------------------------------------------

/// A mouse click, in video pixels and seconds of the recording.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Click {
    pub t: f32,
    pub x: f32,
    pub y: f32,
    /// 0 left, 1 right, 2 middle.
    pub button: u8,
    /// When the button was let go.
    pub up: f32,
}

/// A shortcut or a named key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyPress {
    pub t: f32,
    /// "Ctrl+S", "Enter", "⌘⇧4".
    pub label: String,
}

/// Everything recorded alongside one video. Times are seconds of the video
/// (pauses left out) and positions are video pixels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventLog {
    pub version: u32,
    /// The video's frame size.
    pub video: [u32; 2],
    /// The recorder drew the system cursor into the video.
    pub cursor_in_video: bool,
    /// The cursor was left out of the video for the editor to draw.
    pub draw_cursor: bool,
    /// The height of a normal cursor, in video pixels.
    pub cursor_size: f32,
    /// Cursor positions: time, x, y. A new entry when it moves.
    pub moves: Vec<[f32; 3]>,
    /// Cursor shape changes: time and shape.
    pub shapes: Vec<(f32, CursorKind)>,
    pub clicks: Vec<Click>,
    pub keys: Vec<KeyPress>,
    /// Moments of typing, without the keys.
    pub typing: Vec<f32>,
    /// The program in front, from each time it changed.
    pub apps: Vec<(f32, String)>,
}

impl EventLog {
    /// Where the log of `video` is kept: `name.events.json` beside it.
    pub fn path_for(video: &Path) -> PathBuf {
        video.with_extension("events.json")
    }

    /// The log saved beside `video`, if there is one this build can read.
    pub fn load(video: &Path) -> Option<EventLog> {
        let text = std::fs::read_to_string(Self::path_for(video)).ok()?;
        let log: EventLog = serde_json::from_str(&text).ok()?;
        (log.version >= 1 && log.version <= VERSION && log.video[0] > 0).then_some(log)
    }

    fn save(&self, video: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string(self).map_err(std::io::Error::other)?;
        let path = Self::path_for(video);
        let part = path.with_extension("json.part");
        std::fs::write(&part, text)?;
        std::fs::rename(&part, &path)
    }

    pub fn is_empty(&self) -> bool {
        self.moves.is_empty() && self.clicks.is_empty()
    }

    /// The cursor position at `t`, between the samples around it.
    pub fn cursor_at(&self, t: f64) -> Option<(f32, f32)> {
        let t = t as f32;
        let i = self.moves.partition_point(|m| m[0] <= t);
        if i == 0 {
            return self.moves.first().map(|m| (m[1], m[2]));
        }
        let a = self.moves[i - 1];
        match self.moves.get(i) {
            Some(b) if b[0] > a[0] => {
                // The cursor stays put between samples, then moves within
                // the poll interval: hold, except over the last 16 ms.
                let span = (b[0] - a[0]).min(0.016);
                let u = ((t - (b[0] - span)) / span).clamp(0.0, 1.0);
                Some((a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u))
            }
            _ => Some((a[1], a[2])),
        }
    }

    /// The cursor's shape at `t`.
    pub fn shape_at(&self, t: f64) -> CursorKind {
        let t = t as f32;
        let i = self.shapes.partition_point(|s| s.0 <= t);
        if i == 0 {
            CursorKind::Arrow
        } else {
            self.shapes[i - 1].1
        }
    }
}

// ---------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------

/// What the video shows, to turn screen positions into video pixels.
#[derive(Clone, Debug)]
pub struct TrackSpec {
    /// The recorded display's area, or `None` for a window, which is read
    /// while recording because it can move.
    pub display: Option<(i32, i32, u32, u32)>,
    pub window: Option<u64>,
    /// The part of the display or window recorded, in its pixels, or
    /// `None` for all of it (a window can change size).
    pub region: Option<(u32, u32, u32, u32)>,
    pub video: (u32, u32),
    /// Where the recorded part sits in the video, and its size there.
    pub content: (u32, u32, u32, u32),
    pub cursor_in_video: bool,
    /// The editor draws the cursor.
    pub draw_cursor: bool,
    /// Physical pixels per point of the recorded display.
    pub screen_scale: f32,
}

impl TrackSpec {
    /// The spec for a recording started with `options`, or `None` when its
    /// area is chosen in a system dialog and not known to Scroder.
    pub fn for_options(options: &RecordingOptions) -> Option<TrackSpec> {
        let (display, window, scale, tw, th) = match &options.target {
            CaptureTarget::Display(d) => (
                Some((d.x, d.y, d.width, d.height)),
                None,
                d.scale,
                d.width,
                d.height,
            ),
            CaptureTarget::Window(w) => (None, Some(w.id), 1.0, w.width, w.height),
            CaptureTarget::Portal { .. } => return None,
        };
        let layout = options.video_layout(tw, th);
        let s = layout.source;
        let whole = s.x == 0 && s.y == 0 && s.width == tw & !1 && s.height == th & !1;
        Some(TrackSpec {
            display,
            window,
            region: (!whole).then_some((s.x, s.y, s.width, s.height)),
            video: layout.video,
            content: (layout.offset.0, layout.offset.1, s.width, s.height),
            cursor_in_video: options.capture_cursor,
            draw_cursor: options.cursor_editable,
            screen_scale: scale.max(0.5),
        })
    }
}

/// Records the input while a recording runs.
pub struct Tracker {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    handle: Option<JoinHandle<EventLog>>,
}

impl Tracker {
    /// Starts tracking `elapsed` into the recording, or `None` where the
    /// input can't be read (Wayland).
    pub fn start(spec: TrackSpec, elapsed: Duration) -> Option<Tracker> {
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let (stop_flag, pause_flag) = (stop.clone(), paused.clone());
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("scroder-track".into())
            .spawn(move || {
                // The poller holds handles that stay on this thread.
                let poller = InputPoller::new();
                let _ = ready_tx.send(poller.is_some());
                match poller {
                    Some(poller) => run(poller, spec, elapsed, &stop_flag, &pause_flag),
                    None => EventLog::default(),
                }
            })
            .ok()?;
        if !ready_rx.recv().unwrap_or(false) {
            let _ = handle.join();
            return None;
        }
        Some(Tracker {
            stop,
            paused,
            handle: Some(handle),
        })
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    /// Stops tracking, when the recording stops. Call `finish` once the
    /// video is saved.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Stops tracking and saves the log beside `video`.
    pub fn finish(mut self, video: &Path) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(log) = self.handle.take().and_then(|h| h.join().ok()) {
            if !log.is_empty() {
                if let Err(err) = log.save(video) {
                    eprintln!("could not save the recording's events: {err}");
                }
            }
        }
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn run(
    mut poller: InputPoller,
    spec: TrackSpec,
    elapsed: Duration,
    stop: &AtomicBool,
    paused: &AtomicBool,
) -> EventLog {
    let (vw, vh) = spec.video;
    let mut log = EventLog {
        version: VERSION,
        video: [vw, vh],
        cursor_in_video: spec.cursor_in_video,
        draw_cursor: spec.draw_cursor,
        ..EventLog::default()
    };
    let mut area = spec.display;
    let mut recorded = elapsed;
    let mut last_tick = Instant::now();
    let mut last_slow: Option<Instant> = None;
    let mut last_pos: Option<(f32, f32)> = None;
    let mut last_kind: Option<CursorKind> = None;
    let mut last_buttons = 0u8;
    let mut open_clicks: [Option<usize>; 3] = [None; 3];
    let mut held: Vec<KeyId> = Vec::new();
    let mut app: Option<String> = None;

    // The screen position of the recorded part's top left corner, video
    // pixels per screen pixel, and where the recorded part sits in the video.
    let (cx, cy, cw, ch) = spec.content;
    let mapping = |area: (i32, i32, u32, u32)| {
        let (rx, ry, rw, rh) = spec.region.unwrap_or((0, 0, area.2, area.3));
        let sx = cw as f32 / rw.max(1) as f32;
        let sy = ch as f32 / rh.max(1) as f32;
        (area.0 + rx as i32, area.1 + ry as i32, sx, sy)
    };
    if let Some(a) = area {
        log.cursor_size = 32.0 * spec.screen_scale * mapping(a).2;
    }

    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(POLL);
        let now = Instant::now();
        if paused.load(Ordering::SeqCst) {
            last_tick = now;
            continue;
        }
        recorded += now - last_tick;
        last_tick = now;
        let t = recorded.as_secs_f32();

        if last_slow.is_none_or(|s| now - s >= SLOW_POLL) {
            last_slow = Some(now);
            if let Some(id) = spec.window {
                if let Some(a) = poller.window_area(id) {
                    if area.is_none() {
                        log.cursor_size = 32.0 * spec.screen_scale * mapping(a).2;
                    }
                    area = Some(a);
                }
            }
            if let Some(name) = poller.foreground_app() {
                if app.as_deref() != Some(name.as_str()) {
                    log.apps.push((t, name.clone()));
                    app = Some(name);
                }
            }
        }
        let Some(current_area) = area else {
            continue;
        };
        let (ox, oy, sx, sy) = mapping(current_area);
        let sample = poller.sample();

        if let Some((x, y)) = sample.cursor {
            let pos = (
                cx as f32 + (x - ox) as f32 * sx,
                cy as f32 + (y - oy) as f32 * sy,
            );
            if last_pos.is_none_or(|p| (p.0 - pos.0).abs() >= 0.5 || (p.1 - pos.1).abs() >= 0.5) {
                log.moves.push([t, pos.0, pos.1]);
                last_pos = Some(pos);
            }
            let kind = if sample.visible {
                sample.kind
            } else {
                CursorKind::Hidden
            };
            if last_kind != Some(kind) {
                log.shapes.push((t, kind));
                last_kind = Some(kind);
            }
        }

        // Clicks.
        for button in 0..3u8 {
            let bit = 1 << button;
            let was = last_buttons & bit != 0;
            let is = sample.buttons & bit != 0;
            if is && !was {
                let (x, y) = last_pos.unwrap_or((vw as f32 / 2.0, vh as f32 / 2.0));
                open_clicks[button as usize] = Some(log.clicks.len());
                log.clicks.push(Click {
                    t,
                    x,
                    y,
                    button,
                    up: t,
                });
            } else if was && !is {
                if let Some(i) = open_clicks[button as usize].take() {
                    log.clicks[i].up = t;
                }
            }
        }
        last_buttons = sample.buttons;

        // Keys: a key that went down now.
        for &key in &sample.keys {
            if held.contains(&key) || key.is_modifier() {
                continue;
            }
            let mods: Vec<KeyId> = [KeyId::Ctrl, KeyId::Alt, KeyId::Shift, KeyId::Meta]
                .into_iter()
                .filter(|m| sample.keys.contains(m))
                .collect();
            let command = mods
                .iter()
                .any(|m| matches!(m, KeyId::Ctrl | KeyId::Alt | KeyId::Meta));
            let plain = match key {
                KeyId::Char(_) => true,
                KeyId::Named(name) => matches!(name, "Space" | "Backspace"),
                _ => false,
            };
            if plain && !command {
                log.typing.push(t);
                continue;
            }
            let join = if cfg!(target_os = "macos") { "" } else { "+" };
            let mut label: Vec<String> = mods.iter().map(|m| m.label()).collect();
            label.push(key.label());
            log.keys.push(KeyPress {
                t,
                label: label.join(join),
            });
        }
        held = sample.keys;
    }
    for i in open_clicks.into_iter().flatten() {
        log.clicks[i].up = recorded.as_secs_f32();
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_positions_hold_between_samples_then_move() {
        let log = EventLog {
            moves: vec![[0.0, 0.0, 0.0], [1.0, 100.0, 50.0]],
            ..EventLog::default()
        };
        assert_eq!(log.cursor_at(0.5), Some((0.0, 0.0)));
        assert_eq!(log.cursor_at(1.0), Some((100.0, 50.0)));
        assert_eq!(log.cursor_at(2.0), Some((100.0, 50.0)));
        let (x, _) = log.cursor_at(0.992).unwrap();
        assert!(x > 0.0 && x < 100.0);
    }

    #[test]
    fn logs_round_trip_through_json() {
        let log = EventLog {
            version: VERSION,
            video: [1920, 1080],
            moves: vec![[0.5, 10.0, 20.0]],
            clicks: vec![Click {
                t: 1.0,
                x: 3.0,
                y: 4.0,
                button: 0,
                up: 1.1,
            }],
            keys: vec![KeyPress {
                t: 2.0,
                label: "Ctrl+S".into(),
            }],
            apps: vec![(0.0, "Code".into())],
            ..EventLog::default()
        };
        let text = serde_json::to_string(&log).unwrap();
        assert_eq!(serde_json::from_str::<EventLog>(&text).unwrap(), log);
    }
}
