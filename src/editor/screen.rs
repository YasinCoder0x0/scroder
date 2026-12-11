//! Screen recording effects: the cursor drawn by the editor, zooms that follow
//! what happens on screen, a styled background behind the picture, and the
//! shortcuts pressed.
//!
//! They come from the events Scroder records beside each video (see
//! `crate::track`). A clip of such a recording gets [`ScreenFx::auto`] until
//! it is edited: zooms where there was clicking and typing, and the cursor.
//!
//! Rendering works like the rest of the editor (see `render.rs`): pictures
//! are drawn here into cached PNGs, and what moves is driven by `sendcmd`
//! files, so the graph stays small however long the recording is.
//!
//! * The cursor is one overlay of a sprite sheet: every shape, click ripple
//!   and fade step is a cell, and commands pick the cell and move it.
//! * The camera scales the picture with an expression of time and moves it
//!   with commands that give the view's center as a share of the picture, so
//!   an edge can never come into view.
//! * The style is a background image under the picture and the same image
//!   with a rounded hole over it, which rounds the picture's corners.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use super::fx::num;
use crate::track::{CursorKind, EventLog};

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// The screen effects of one clip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenFx {
    pub cursor: CursorFx,
    /// Zooms, in source seconds, sorted and apart.
    pub zooms: Vec<Zoom>,
    pub style: StyleFx,
    /// Show the shortcuts pressed.
    pub keys: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CursorFx {
    /// Draw the recorded cursor (when it was left out of the video).
    pub show: bool,
    /// Times the recorded size.
    pub size: f32,
    /// 0 follows every movement, 1 glides.
    pub smooth: f32,
    /// Fade the cursor out when it rests.
    pub hide_idle: bool,
    /// A soft circle behind the cursor.
    pub highlight: bool,
    /// A ripple where it clicks.
    pub clicks: bool,
}

impl Default for CursorFx {
    fn default() -> Self {
        Self {
            show: true,
            size: 1.4,
            smooth: 0.5,
            hide_idle: true,
            highlight: false,
            clicks: true,
        }
    }
}

/// A zoom on part of the picture.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Zoom {
    /// Source seconds, zoomed in fully from `start` to `end`.
    pub start: f64,
    pub end: f64,
    /// Times the normal size.
    pub scale: f32,
    /// What to zoom on, as a share of the source frame.
    pub x: f32,
    pub y: f32,
    /// Follow the cursor instead of staying on (`x`, `y`).
    pub follow: bool,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            start: 0.0,
            end: 2.0,
            scale: 1.8,
            x: 0.5,
            y: 0.5,
            follow: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StyleFx {
    pub on: bool,
    pub background: Background,
    /// Space around the picture, percent of the frame's shorter side.
    pub padding: f32,
    /// Corner radius, pixels of a 1080p frame.
    pub radius: f32,
    /// 0 to 1.
    pub shadow: f32,
}

impl Default for StyleFx {
    fn default() -> Self {
        Self {
            on: false,
            background: Background::Gradient(0),
            padding: 7.0,
            radius: 14.0,
            shadow: 0.7,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Background {
    /// One of [`GRADIENTS`].
    Gradient(u8),
    Solid([u8; 3]),
}

/// Name, start color, end color.
pub const GRADIENTS: [(&str, [u8; 3], [u8; 3]); 8] = [
    ("Meadow", [0x34, 0xB8, 0x72], [0x0B, 0x4D, 0x3B]),
    ("Dusk", [0x56, 0x4A, 0xE8], [0xD9, 0x34, 0x83]),
    ("Ocean", [0x22, 0xA8, 0xE6], [0x1B, 0x2F, 0x86]),
    ("Ember", [0xF5, 0xA5, 0x24], [0xD4, 0x2E, 0x2E]),
    ("Lilac", [0xC7, 0x93, 0xFB], [0x5B, 0x5F, 0xEA]),
    ("Graphite", [0x4A, 0x4A, 0x52], [0x14, 0x14, 0x17]),
    ("Sand", [0xF3, 0xE4, 0xC6], [0xCF, 0xAE, 0x7E]),
    ("Mint", [0xB4, 0xF5, 0xD6], [0x3B, 0xC4, 0x8E]),
];

impl Background {
    /// The two colors of the background (the same twice for a solid one).
    pub fn colors(self) -> ([u8; 3], [u8; 3]) {
        match self {
            Background::Gradient(i) => {
                let (_, a, b) = GRADIENTS[i as usize % GRADIENTS.len()];
                (a, b)
            }
            Background::Solid(c) => (c, c),
        }
    }
}

impl ScreenFx {
    /// What a recording gets until its clip is edited: the cursor if it was
    /// left out of the video, and zooms where things happened.
    pub fn auto(log: &EventLog) -> ScreenFx {
        ScreenFx {
            cursor: CursorFx {
                show: log.draw_cursor,
                ..CursorFx::default()
            },
            zooms: auto_zooms(log),
            style: StyleFx::default(),
            keys: false,
        }
    }

    /// Whether anything is drawn for a clip with `log` (or none).
    pub fn active(&self, log: Option<&EventLog>) -> bool {
        self.style.on
            || !self.zooms.is_empty()
            || log.is_some_and(|l| {
                (self.cursor.show && l.draw_cursor)
                    || self.cursor.clicks
                    || self.cursor.highlight
                    || (self.keys && !l.keys.is_empty())
            })
    }

    /// Keeps the zooms sorted and apart.
    pub fn tidy(&mut self) {
        self.zooms.retain(|z| z.end - z.start > 0.05);
        self.zooms.sort_by(|a, b| a.start.total_cmp(&b.start));
        for i in 1..self.zooms.len() {
            let prev_end = self.zooms[i - 1].end;
            if self.zooms[i].start < prev_end {
                self.zooms[i].start = prev_end;
            }
        }
        self.zooms.retain(|z| z.end - z.start > 0.05);
    }
}

// ---------------------------------------------------------------------------
// Automatic zooms
// ---------------------------------------------------------------------------

/// Seconds a zoom takes to go in or out.
pub const RAMP: f64 = 0.7;

/// Zooms where the recording has clicks and typing close together.
pub fn auto_zooms(log: &EventLog) -> Vec<Zoom> {
    let (vw, vh) = (log.video[0].max(2) as f32, log.video[1].max(2) as f32);
    // Things that happened: time and where.
    let mut acts: Vec<(f64, f32, f32)> = log
        .clicks
        .iter()
        .filter(|c| c.button == 0)
        .map(|c| (c.t as f64, c.x, c.y))
        .collect();
    // Typing happens where the last click was, or where the cursor is.
    for &t in &log.typing {
        let spot = log
            .clicks
            .iter()
            .rev()
            .find(|c| c.t <= t && t - c.t < 20.0)
            .map(|c| (c.x, c.y))
            .or_else(|| log.cursor_at(t as f64));
        if let Some((x, y)) = spot {
            acts.push((t as f64, x, y));
        }
    }
    acts.retain(|a| a.1 >= 0.0 && a.2 >= 0.0 && a.1 <= vw && a.2 <= vh);
    acts.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Group what happened close in time and place.
    let reach = 0.33 * (vw * vw + vh * vh).sqrt();
    let mut groups: Vec<Vec<(f64, f32, f32)>> = Vec::new();
    for act in acts {
        if let Some(group) = groups.last_mut() {
            let last = group[group.len() - 1];
            let (cx, cy) = centroid(group);
            let near = ((act.1 - cx).powi(2) + (act.2 - cy).powi(2)).sqrt() < reach;
            if act.0 - last.0 < 3.0 && near {
                group.push(act);
                continue;
            }
        }
        groups.push(vec![act]);
    }

    let end_of_log = log
        .moves
        .last()
        .map(|m| m[0] as f64)
        .unwrap_or(0.0)
        .max(log.clicks.last().map(|c| c.up as f64).unwrap_or(0.0));
    let mut zooms: Vec<Zoom> = Vec::new();
    for group in groups {
        // A single click is a zoom only if something follows it soon.
        let first = group[0].0;
        let last = group[group.len() - 1].0;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(_, x, y) in &group {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let fit = (0.7 * vw / (x1 - x0).max(1.0)).min(0.7 * vh / (y1 - y0).max(1.0));
        let scale = fit.clamp(1.4, 2.0);
        let zoom = Zoom {
            start: (first - 0.4).max(0.0),
            end: (last + 1.6)
                .max(first + 2.0)
                .min(end_of_log.max(first + 0.5)),
            scale,
            x: ((x0 + x1) / 2.0 / vw).clamp(0.0, 1.0),
            y: ((y0 + y1) / 2.0 / vh).clamp(0.0, 1.0),
            follow: (x1 - x0) > vw * 0.25 || (y1 - y0) > vh * 0.25,
        };
        // Close to the last zoom: stay zoomed in, on one place or moving over.
        let next = match zooms.last_mut() {
            Some(prev) if zoom.start - prev.end < RAMP * 2.0 => {
                let near = (prev.x - zoom.x).abs() < 0.15 && (prev.y - zoom.y).abs() < 0.15;
                if zoom.start <= prev.end || near {
                    prev.end = prev.end.max(zoom.end);
                    prev.scale = prev.scale.min(zoom.scale);
                    prev.follow |= zoom.follow || !near;
                    None
                } else {
                    prev.end = zoom.start - 0.01;
                    Some(zoom)
                }
            }
            _ => Some(zoom),
        };
        zooms.extend(next);
    }
    zooms.retain(|z| z.end - z.start >= 0.8);
    zooms
}

fn centroid(points: &[(f64, f32, f32)]) -> (f32, f32) {
    let n = points.len().max(1) as f32;
    let (sx, sy) = points
        .iter()
        .fold((0.0, 0.0), |(sx, sy), p| (sx + p.1, sy + p.2));
    (sx / n, sy / n)
}

/// How far zoomed in `z` is at source time `t`, 0 (out) to 1 (in): it goes
/// in over [`RAMP`] before the zoom starts and out after it ends.
fn envelope(z: &Zoom, t: f64) -> f64 {
    let u = if t < z.start {
        1.0 - (z.start - t) / RAMP
    } else if t > z.end {
        1.0 - (t - z.end) / RAMP
    } else {
        1.0
    };
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// The zoom factor at source time `t`.
pub fn zoom_factor(zooms: &[Zoom], t: f64) -> f64 {
    zooms
        .iter()
        .map(|z| 1.0 + (z.scale as f64 - 1.0).max(0.0) * envelope(z, t))
        .fold(1.0, f64::max)
}

/// FFmpeg expression for [`zoom_factor`], where `time` gives source seconds.
fn zoom_expr(zooms: &[&Zoom], time: &str) -> String {
    let parts: Vec<String> = zooms
        .iter()
        .map(|z| {
            let u = format!(
                "clip(min(({time}-{})/{r},({}-{time})/{r})+1,0,1)",
                num(z.start),
                num(z.end),
                r = num(RAMP)
            );
            format!(
                "{}*({u})*({u})*(3-2*({u}))",
                num((z.scale as f64 - 1.0).max(0.0))
            )
        })
        .collect();
    // The ramps of zooms close together overlap: take the larger.
    match parts.split_last() {
        None => "1".into(),
        Some((last, rest)) => {
            let mut expr = last.clone();
            for part in rest.iter().rev() {
                expr = format!("max({part},{expr})");
            }
            format!("1+{expr}")
        }
    }
}

// ---------------------------------------------------------------------------
// The cursor's path
// ---------------------------------------------------------------------------

/// Samples per second of the smoothed path.
const PATH_RATE: f64 = 120.0;

struct Path {
    _log: Arc<EventLog>,
    points: Vec<(f32, f32)>,
}

/// Smoothed paths by event log (its address) and smoothing (percent).
type PathCache = Mutex<HashMap<(usize, u32), Arc<Path>>>;

/// The cursor's position over the whole recording, smoothed by `smooth`
/// (0 to 1), sampled at [`PATH_RATE`].
fn smoothed_path(log: &Arc<EventLog>, smooth: f32) -> Arc<Path> {
    static CACHE: OnceLock<PathCache> = OnceLock::new();
    let key = (Arc::as_ptr(log) as usize, (smooth * 100.0).round() as u32);
    let cache = CACHE.get_or_init(Default::default);
    if let Some(path) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return path.clone();
    }
    let end = log.moves.last().map(|m| m[0] as f64).unwrap_or(0.0) + 1.0;
    let count = (end * PATH_RATE).ceil() as usize + 1;
    let mut points = Vec::with_capacity(count);
    // A critically damped spring: no overshoot, a softer glide when higher.
    let tau = 0.015 + smooth.clamp(0.0, 1.0) as f64 * 0.16;
    let omega = 2.0 / tau;
    let substeps = 4;
    let dt = 1.0 / PATH_RATE / substeps as f64;
    let mut pos = log
        .cursor_at(0.0)
        .map(|p| (p.0 as f64, p.1 as f64))
        .unwrap_or((0.0, 0.0));
    let mut vel = (0.0, 0.0);
    for i in 0..count {
        let t = i as f64 / PATH_RATE;
        let target = log
            .cursor_at(t)
            .map(|p| (p.0 as f64, p.1 as f64))
            .unwrap_or(pos);
        if smooth <= 0.01 {
            pos = target;
        } else {
            for _ in 0..substeps {
                let ax = omega * omega * (target.0 - pos.0) - 2.0 * omega * vel.0;
                let ay = omega * omega * (target.1 - pos.1) - 2.0 * omega * vel.1;
                vel = (vel.0 + ax * dt, vel.1 + ay * dt);
                pos = (pos.0 + vel.0 * dt, pos.1 + vel.1 * dt);
            }
        }
        points.push((pos.0 as f32, pos.1 as f32));
    }
    let path = Arc::new(Path {
        _log: log.clone(),
        points,
    });
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() > 16 {
        cache.clear();
    }
    cache.insert(key, path.clone());
    path
}

impl Path {
    fn at(&self, t: f64) -> Option<(f32, f32)> {
        if self.points.is_empty() {
            return None;
        }
        let f = (t.max(0.0) * PATH_RATE).min((self.points.len() - 1) as f64);
        let i = f.floor() as usize;
        let u = (f - i as f64) as f32;
        let a = self.points[i];
        let b = self.points[(i + 1).min(self.points.len() - 1)];
        Some((a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u))
    }
}

/// Seconds since the cursor last moved, at `t`.
fn rest_time(log: &EventLog, t: f64) -> f64 {
    let tf = t as f32;
    let i = log.moves.partition_point(|m| m[0] <= tf);
    let moved = if i == 0 {
        0.0
    } else {
        log.moves[i - 1][0] as f64
    };
    // A click wakes it too.
    let clicked = log
        .clicks
        .iter()
        .rev()
        .find(|c| c.t <= tf)
        .map(|c| c.up as f64)
        .unwrap_or(0.0);
    (t - moved.max(clicked)).max(0.0)
}

// ---------------------------------------------------------------------------
// Pictures
// ---------------------------------------------------------------------------

/// Where cached pictures go.
fn cache_dir() -> PathBuf {
    crate::util::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("cache")
        .join("screen")
}

fn hashed(parts: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// A straight-alpha RGBA picture.
struct Picture {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

impl Picture {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            px: vec![[0.0; 4]; w * h],
        }
    }

    /// Paints `color` over the pixel at `alpha` coverage.
    fn over(&mut self, x: usize, y: usize, color: [f32; 3], alpha: f32) {
        if alpha <= 0.0 || x >= self.w || y >= self.h {
            return;
        }
        let a = alpha.min(1.0);
        let dst = &mut self.px[y * self.w + x];
        let out = a + dst[3] * (1.0 - a);
        if out <= 0.0 {
            return;
        }
        for c in 0..3 {
            dst[c] = (color[c] * a + dst[c] * dst[3] * (1.0 - a)) / out;
        }
        dst[3] = out;
    }

    fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        let rgba: Vec<u8> = self
            .px
            .iter()
            .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
            .collect();
        let part = path.with_extension("part");
        crate::util::write_png(&part, self.w as u32, self.h as u32, &rgba)?;
        std::fs::rename(&part, path)
    }
}

/// Signed distance to a rounded box (negative inside).
fn sd_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.min(hw).min(hh);
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

/// Signed distance to a polygon (negative inside).
fn sd_poly(px: f32, py: f32, pts: &[(f32, f32)]) -> f32 {
    let mut d = f32::MAX;
    let mut inside = false;
    let n = pts.len();
    for i in 0..n {
        let (ax, ay) = pts[i];
        let (bx, by) = pts[(i + 1) % n];
        let (ex, ey) = (bx - ax, by - ay);
        let (wx, wy) = (px - ax, py - ay);
        let u = ((wx * ex + wy * ey) / (ex * ex + ey * ey).max(1e-9)).clamp(0.0, 1.0);
        let (dx, dy) = (wx - ex * u, wy - ey * u);
        d = d.min(dx * dx + dy * dy);
        if (ay > py) != (by > py) && px < ax + (py - ay) * ex / ey {
            inside = !inside;
        }
    }
    if inside {
        -d.sqrt()
    } else {
        d.sqrt()
    }
}

/// Coverage of a shape at distance `d` (pixels) from its edge.
fn cover(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// The arrow, tip at the origin, about 1 tall.
const ARROW: [(f32, f32); 7] = [
    (0.0, 0.0),
    (0.0, 0.86),
    (0.2, 0.67),
    (0.335, 0.98),
    (0.46, 0.93),
    (0.33, 0.625),
    (0.6, 0.625),
];

/// Distance to a cursor shape, in units of its height, with the hot spot at
/// the origin, and whether it is drawn light on dark.
fn shape_distance(kind: CursorKind, x: f32, y: f32) -> f32 {
    match kind {
        CursorKind::Arrow | CursorKind::Hidden => sd_poly(x, y, &ARROW),
        CursorKind::Text => {
            let stem = sd_box(x, y, 0.0, 0.0, 0.035, 0.44, 0.0);
            let top = sd_box(x, y, 0.0, -0.44, 0.14, 0.035, 0.03);
            let bottom = sd_box(x, y, 0.0, 0.44, 0.14, 0.035, 0.03);
            stem.min(top).min(bottom)
        }
        CursorKind::Hand => {
            let finger = sd_box(x, y, 0.0, 0.24, 0.075, 0.24, 0.075);
            let palm = sd_box(x, y, 0.17, 0.68, 0.26, 0.24, 0.12);
            let knuckles = sd_box(x, y, 0.2, 0.47, 0.22, 0.09, 0.08);
            let thumb = sd_box(x, y, -0.13, 0.6, 0.08, 0.13, 0.08);
            finger.min(palm).min(knuckles).min(thumb)
        }
    }
}

/// The cells of a cursor sheet, left to right.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cell {
    /// A shape at full opacity, or faded to 2/3 or 1/3.
    Shape(CursorKind, u8),
    /// A shape with click ripple frame 0 ..= RIPPLE_FRAMES - 1.
    Ripple(CursorKind, u8),
}

const RIPPLE_FRAMES: u8 = 8;
const RIPPLE_TIME: f64 = 0.45;
const SHAPES: [CursorKind; 3] = [CursorKind::Arrow, CursorKind::Text, CursorKind::Hand];

fn cells() -> Vec<Cell> {
    let mut cells = Vec::new();
    for kind in SHAPES {
        for fade in 0..3 {
            cells.push(Cell::Shape(kind, fade));
        }
        for frame in 0..RIPPLE_FRAMES {
            cells.push(Cell::Ripple(kind, frame));
        }
    }
    cells
}

/// A sprite sheet of the cursor: one row of square cells, each with the
/// hot spot at its center.
pub struct Sheet {
    pub path: PathBuf,
    /// Cell side in pixels.
    pub cell: u32,
}

/// Draws (or finds) the sheet for a cursor `height` pixels tall.
fn cursor_sheet(height: f32, shapes: bool, fx: &CursorFx) -> std::io::Result<Sheet> {
    let h = height.max(8.0);
    let ring = h * 1.15;
    let cell = ((ring * 2.6).max(h * 2.3).ceil() as u32 + 3) & !1;
    let key = hashed((
        "sheet",
        3u32,
        cell,
        h.to_bits(),
        shapes,
        fx.highlight,
        fx.clicks,
    ));
    let dir = cache_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("cursor-{key:016x}.png"));
    if path.exists() {
        return Ok(Sheet { path, cell });
    }
    let cells = cells();
    let c = cell as usize;
    let mut pic = Picture::new(c * cells.len(), c);
    let half = c as f32 / 2.0;
    let ss = 3usize;
    for (index, &which) in cells.iter().enumerate() {
        let (kind, alpha, ripple) = match which {
            Cell::Shape(kind, fade) => (kind, 1.0 - fade as f32 / 3.0, None),
            Cell::Ripple(kind, frame) => {
                (kind, 1.0, Some(frame as f32 / (RIPPLE_FRAMES - 1) as f32))
            }
        };
        let x0 = index * c;
        // The shapes are drawn in units of their height.
        let unit = match kind {
            CursorKind::Text => h * 0.95,
            CursorKind::Hand => h * 0.95,
            _ => h,
        };
        let outline = (1.4 / unit).max(0.045);
        for y in 0..c {
            for x in 0..c {
                let (px, py) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
                if fx.highlight {
                    let d = (px * px + py * py).sqrt() - h * 0.62;
                    pic.over(x0 + x, y, [1.0, 0.84, 0.16], 0.38 * alpha * cover(d));
                }
                if let Some(u) = ripple.filter(|_| fx.clicks) {
                    // A soft disc that fills in, ringed in white over a dark
                    // edge, so it shows on light and dark screens alike.
                    let radius = ring * (0.25 + 0.75 * u);
                    let width = ring * (0.13 - 0.06 * u);
                    let fade = (1.0 - u).powf(1.1);
                    let r = (px * px + py * py).sqrt();
                    pic.over(x0 + x, y, [0.2, 0.2, 0.22], 0.22 * fade * cover(r - radius));
                    let d = (r - radius).abs();
                    pic.over(
                        x0 + x,
                        y,
                        [0.1, 0.1, 0.12],
                        0.55 * fade * cover(d - width * 0.5 - 1.5),
                    );
                    pic.over(
                        x0 + x,
                        y,
                        [1.0, 1.0, 1.0],
                        0.95 * fade * cover(d - width * 0.5),
                    );
                }
                if !shapes {
                    continue;
                }
                // Supersampled shape: shadow, outline and fill.
                let (mut shadow, mut edge, mut fill) = (0.0f32, 0.0f32, 0.0f32);
                for sy in 0..ss {
                    for sx in 0..ss {
                        let qx = (px - 0.5 + (sx as f32 + 0.5) / ss as f32) / unit;
                        let qy = (py - 0.5 + (sy as f32 + 0.5) / ss as f32) / unit;
                        let d = shape_distance(kind, qx, qy);
                        if d < 0.0 {
                            edge += 1.0;
                            if d < -outline {
                                fill += 1.0;
                            }
                        }
                        let ds = shape_distance(kind, qx - 0.03, qy - 0.06);
                        shadow += (1.0 - (ds / 0.09).clamp(0.0, 1.0)).powi(2);
                    }
                }
                let n = (ss * ss) as f32;
                let (shadow, edge, fill) = (shadow / n, edge / n, fill / n);
                let (outer, inner) = if kind == CursorKind::Text {
                    ([1.0, 1.0, 1.0], [0.05, 0.05, 0.05])
                } else {
                    ([0.05, 0.05, 0.05], [1.0, 1.0, 1.0])
                };
                pic.over(x0 + x, y, [0.0, 0.0, 0.0], 0.32 * shadow * alpha);
                pic.over(x0 + x, y, outer, edge * alpha);
                pic.over(x0 + x, y, inner, fill * alpha);
            }
        }
    }
    pic.save(&path)?;
    Ok(Sheet { path, cell })
}

/// The picture's place on a styled frame, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Hash)]
pub struct Frame {
    pub size: (u32, u32),
    /// Left, top, width, height of the picture.
    pub rect: (i64, i64, i64, i64),
    pub radius: u32,
}

/// Draws (or finds) the background and the frame over it: the background
/// with a rounded hole where the picture is.
fn style_pictures(style: &StyleFx, frame: Frame) -> std::io::Result<(PathBuf, PathBuf)> {
    let key = hashed((
        "style",
        3u32,
        frame,
        style.background,
        style.shadow.to_bits(),
    ));
    let dir = cache_dir();
    std::fs::create_dir_all(&dir)?;
    let back = dir.join(format!("back-{key:016x}.png"));
    let over = dir.join(format!("frame-{key:016x}.png"));
    if back.exists() && over.exists() {
        return Ok((back, over));
    }
    let (w, h) = (frame.size.0.max(2) as usize, frame.size.1.max(2) as usize);
    let (a, b) = style.background.colors();
    let (a, b) = (a.map(|v| v as f32 / 255.0), b.map(|v| v as f32 / 255.0));
    let (rx, ry, rw, rh) = frame.rect;
    let (cx, cy) = (rx as f32 + rw as f32 / 2.0, ry as f32 + rh as f32 / 2.0);
    let (hw, hh) = (rw as f32 / 2.0, rh as f32 / 2.0);
    let r = frame.radius as f32;
    let blur = (h.min(w) as f32 * 0.045).max(2.0);
    let drop = blur * 0.35;
    let mut back_pic = Picture::new(w, h);
    let mut over_pic = Picture::new(w, h);
    let diag = ((w * w + h * h) as f32).sqrt();
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // A diagonal gradient, top left to bottom right, dithered.
            let u = ((px + py) / (diag * std::f32::consts::SQRT_2)).clamp(0.0, 1.0);
            let noise = ((hashed((x, y)) & 0xff) as f32 / 255.0 - 0.5) / 255.0;
            let mut color = [0.0; 3];
            for c in 0..3 {
                color[c] = a[c] + (b[c] - a[c]) * u + noise;
            }
            // The shadow below the picture.
            let ds = sd_box(px, py - drop, cx, cy, hw, hh, r);
            let shade = style.shadow * 0.55 * (1.0 - (ds / blur).clamp(0.0, 1.0)).powi(2);
            for c in &mut color {
                *c *= 1.0 - shade;
            }
            back_pic.px[y * w + x] = [color[0], color[1], color[2], 1.0];
            // The hole is a pixel smaller than the picture, so no seam shows.
            let d = sd_box(px, py, cx, cy, hw - 1.0, hh - 1.0, (r - 1.0).max(0.0));
            over_pic.px[y * w + x] = [color[0], color[1], color[2], 1.0 - cover(d)];
        }
    }
    back_pic.save(&back)?;
    over_pic.save(&over)?;
    Ok((back, over))
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Writes a `sendcmd` file and returns it as a filter option value.
fn command_file(text: &str) -> std::io::Result<String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    static CLEANED: OnceLock<()> = OnceLock::new();
    let dir = std::env::temp_dir().join("scroder-commands");
    std::fs::create_dir_all(&dir)?;
    CLEANED.get_or_init(|| {
        // Files of earlier runs.
        let old = std::time::Duration::from_secs(6 * 3600);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let stale = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|m| m.elapsed().ok())
                    .is_some_and(|age| age > old);
                if stale {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    });
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{}-{n}.txt", std::process::id()));
    std::fs::write(&path, text)?;
    Ok(filter_path(&path))
}

/// When to send the commands for the frame at clip time `t`: half a frame
/// early, as times are rounded to the frame rate on the way. The first
/// commands go out a second early, before any frame.
fn cue_time(t: f64, fps: u32, first: bool) -> f64 {
    if first {
        // sendcmd skips negative times.
        if t >= 0.0 {
            (t - 1.0).max(0.0)
        } else {
            t - 1.0
        }
    } else {
        t - 0.5 / fps.max(1) as f64
    }
}

/// A path as a quoted filter option value.
pub fn filter_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    format!("'{}'", text.replace('\'', "'\\''").replace(':', "\\:"))
}

// ---------------------------------------------------------------------------
// Building the graph
// ---------------------------------------------------------------------------

/// A clip with screen effects, as the renderer gets it.
#[derive(Debug)]
pub struct ScreenClip {
    pub fx: ScreenFx,
    pub events: Option<Arc<EventLog>>,
}

/// The time of the part being rendered.
pub struct Span {
    /// Clip seconds at the first frame, and how many frames.
    pub from: f64,
    pub frames: usize,
    pub fps: u32,
    /// Source seconds = start + clip seconds × speed.
    pub start: f64,
    pub speed: f64,
}

impl Span {
    fn clip_time(&self, frame: usize) -> f64 {
        self.from + frame as f64 / self.fps as f64
    }

    fn source_time(&self, clip_time: f64) -> f64 {
        self.start + clip_time * self.speed
    }
}

/// The cursor layer: a sprite sheet input, the commands that move it and
/// the overlay's name.
pub struct CursorLayer {
    pub sheet: Sheet,
    pub commands: String,
    pub crop: String,
    pub overlay: String,
}

/// Builds the cursor layer for `span`, in source pixels. `name` makes the
/// filter names unique in the graph.
pub fn cursor_layer(clip: &ScreenClip, span: &Span, name: &str) -> Option<CursorLayer> {
    let log = clip.events.as_ref()?;
    let fx = &clip.fx.cursor;
    let shapes = fx.show && log.draw_cursor;
    if !shapes && !fx.clicks && !fx.highlight {
        return None;
    }
    if !shapes && !log.cursor_in_video && log.draw_cursor {
        // The cursor is hidden: nothing to put clicks on.
        return None;
    }
    let base = if log.cursor_size > 1.0 {
        log.cursor_size
    } else {
        32.0
    };
    let height = base * 0.72 * fx.size.clamp(0.5, 4.0);
    let sheet = cursor_sheet(height, shapes, fx).ok()?;
    let path = smoothed_path(log, if shapes { fx.smooth } else { 0.0 });
    let cells = cells();
    let index = |cell: Cell| cells.iter().position(|c| *c == cell).unwrap_or(0) as u32;
    let crop = format!("crop@{name}c");
    let overlay = format!("overlay@{name}o");
    let half = sheet.cell as f32 / 2.0;

    let mut text = String::new();
    let mut last: Option<(u32, i64, i64)> = None;
    for frame in 0..span.frames {
        let ct = span.clip_time(frame);
        let t = span.source_time(ct);
        let kind = log.shape_at(t);
        let shape = if kind == CursorKind::Hidden {
            CursorKind::Arrow
        } else {
            kind
        };
        let mut visible = kind != CursorKind::Hidden || !shapes;
        let mut fade = 0u8;
        if fx.hide_idle && shapes {
            let rest = rest_time(log, t);
            if rest > 3.0 {
                let steps = ((rest - 3.0) / 0.1).floor() as u8 + 1;
                if steps >= 3 {
                    visible = false;
                } else {
                    fade = steps;
                }
            }
        }
        let click =
            fx.clicks
                .then(|| {
                    log.clicks.iter().rev().find(|c| {
                        (c.t as f64) <= t && t - (c.t as f64) < RIPPLE_TIME && c.button < 2
                    })
                })
                .flatten();
        let cell = match click {
            Some(c) => {
                visible = true;
                let u = ((t - c.t as f64) / RIPPLE_TIME).clamp(0.0, 0.999);
                Cell::Ripple(shape, (u * RIPPLE_FRAMES as f64) as u8)
            }
            None if !shapes && !fx.highlight => {
                visible = false;
                Cell::Shape(shape, 0)
            }
            None => Cell::Shape(shape, fade),
        };
        let (x, y) = match path.at(t).filter(|_| visible) {
            Some((x, y)) => ((x - half).round() as i64, (y - half).round() as i64),
            None => (-100_000, -100_000),
        };
        let state = (index(cell) * sheet.cell, x, y);
        if last == Some(state) {
            continue;
        }
        let _ = write!(text, "{} ", num(cue_time(ct, span.fps, last.is_none())));
        let mut sep = "";
        if last.is_none_or(|l| l.0 != state.0) {
            let _ = write!(text, "{crop} x {}", state.0);
            sep = ", ";
        }
        if last.is_none_or(|l| l.1 != state.1) {
            let _ = write!(text, "{sep}{overlay} x {}", state.1);
            sep = ", ";
        }
        if last.is_none_or(|l| l.2 != state.2) {
            let _ = write!(text, "{sep}{overlay} y {}", state.2);
        }
        text.push_str(";\n");
        last = Some(state);
    }
    let commands = command_file(&text).ok()?;
    Some(CursorLayer {
        sheet,
        commands,
        crop,
        overlay,
    })
}

/// How the picture becomes the frame: styled, followed by a camera, or both.
pub struct Scene {
    /// The background and frame pictures of the style.
    pub style: Option<(PathBuf, PathBuf)>,
    /// The scene's size: the frame, or the picture when it is larger.
    pub size: (u32, u32),
    /// The scene is the picture itself (larger than the frame).
    pub picture_only: bool,
    /// The scale expression of the camera (of clip time `t`), if it zooms.
    pub zoom: Option<String>,
    /// The camera's commands and overlay name, if it moves.
    pub camera: Option<(String, String)>,
    /// The camera overlay's first position.
    pub x: String,
    pub y: String,
}

impl Scene {
    /// The picture on a transparent frame, nothing more.
    pub fn plain(canvas: (u32, u32)) -> Scene {
        Scene {
            style: None,
            size: canvas,
            picture_only: false,
            zoom: None,
            camera: None,
            x: "0".into(),
            y: "0".into(),
        }
    }
}

/// Where the picture is, for the camera.
pub struct Placement {
    /// The frame size.
    pub canvas: (u32, u32),
    /// The picture's size and top left corner in the frame.
    pub picture: (i64, i64, i64, i64),
    /// The source size and its crop (left, top, right, bottom, percent).
    pub source: (u32, u32),
    pub crop: [f32; 4],
}

impl Placement {
    /// A source position as a share of the scene.
    fn to_scene(&self, p: (f32, f32), scene: (u32, u32), picture_only: bool) -> (f64, f64) {
        let (sw, sh) = (self.source.0.max(2) as f64, self.source.1.max(2) as f64);
        let [cl, ct, cr, cb] = self.crop.map(|c| c as f64 / 100.0);
        let u = (p.0 as f64 / sw - cl) / (1.0 - cl - cr).max(0.02);
        let v = (p.1 as f64 / sh - ct) / (1.0 - ct - cb).max(0.02);
        let (x0, y0, w, h) = self.picture;
        let (x0, y0) = if picture_only { (0, 0) } else { (x0, y0) };
        (
            (x0 as f64 + u * w as f64) / scene.0.max(1) as f64,
            (y0 as f64 + v * h as f64) / scene.1.max(1) as f64,
        )
    }
}

/// Plans the style and camera for `span`, or `None` when the picture is
/// placed as usual.
pub fn scene(clip: &ScreenClip, span: &Span, place: &Placement, name: &str) -> Option<Scene> {
    let fx = &clip.fx;
    let (cw, ch) = place.canvas;
    let (_, _, pw, ph) = place.picture;
    let style = fx.style.on;
    // A picture larger than the frame (filled into another shape) is shown
    // where the cursor is.
    let overflow = !style && (pw > cw as i64 + 2 || ph > ch as i64 + 2);
    let follow_base = overflow && clip.events.is_some();
    let t0 = span.source_time(span.clip_time(0));
    let t1 = span.source_time(span.clip_time(span.frames.max(1)));
    let zooms: Vec<&Zoom> = fx
        .zooms
        .iter()
        .filter(|z| z.end + RAMP > t0 && z.start - RAMP < t1 && z.scale > 1.001)
        .collect();
    if !style && !overflow && zooms.is_empty() {
        return None;
    }
    let picture_only = overflow;
    let size = if picture_only {
        (pw.max(2) as u32, ph.max(2) as u32)
    } else {
        (cw, ch)
    };
    let style_pics = if style {
        let radius = (fx.style.radius.max(0.0) as f64 * ch.min(cw) as f64 / 1080.0).round() as u32;
        let frame = Frame {
            size: (cw, ch),
            rect: place.picture,
            radius,
        };
        style_pictures(&fx.style, frame).ok()
    } else {
        None
    };

    // Source time of clip time `t` in an expression.
    let time = format!("({}+t*{})", num(span.start), num(span.speed));
    let owned: Vec<Zoom> = zooms.iter().map(|z| **z).collect();
    let zoom = (!zooms.is_empty()).then(|| zoom_expr(&zooms, &time));
    let moving = follow_base || !zooms.is_empty();
    if !moving {
        return Some(Scene {
            style: style_pics,
            size,
            picture_only,
            zoom: None,
            camera: None,
            x: "0".into(),
            y: "0".into(),
        });
    }

    // The camera: the view's center as a share of the scene, eased toward
    // what it should show.
    let path = clip.events.as_ref().map(|log| smoothed_path(log, 0.6));
    let (vw, vh) = (cw as f64 / size.0 as f64, ch as f64 / size.1 as f64);
    let target = |t: f64| -> (f64, f64, bool) {
        let z = zoom_factor(&owned, t);
        let (half_w, half_h) = (vw / 2.0 / z, vh / 2.0 / z);
        let active = owned
            .iter()
            .filter(|zm| envelope(zm, t) > 0.0)
            .max_by(|a, b| envelope(a, t).total_cmp(&envelope(b, t)));
        let cursor = path
            .as_ref()
            .and_then(|p| p.at(t))
            .map(|p| place.to_scene(p, size, picture_only));
        let ((x, y), follows) = match active {
            Some(zm) if !zm.follow => {
                let src = (zm.x * place.source.0 as f32, zm.y * place.source.1 as f32);
                (place.to_scene(src, size, picture_only), false)
            }
            Some(_) => (cursor.unwrap_or((0.5, 0.5)), cursor.is_some()),
            None if follow_base => (cursor.unwrap_or((0.5, 0.5)), cursor.is_some()),
            None => ((0.5, 0.5), false),
        };
        (
            x.clamp(half_w.min(0.5), (1.0 - half_w).max(0.5)),
            y.clamp(half_h.min(0.5), (1.0 - half_h).max(0.5)),
            follows,
        )
    };

    // Ease from a little before the span so the start matches playback.
    let pre = 3.0;
    let step = 1.0 / span.fps as f64;
    let warm = (pre / step) as usize;
    let start = target(span.source_time(span.from - pre));
    let mut pos = (start.0, start.1);
    let mut vel = (0.0, 0.0);
    let tau = 0.28;
    let omega = 2.0 / tau;
    let mut text = String::new();
    let overlay = format!("overlay@{name}cam");
    let mut first = None;
    let mut last: Option<(i64, i64)> = None;
    for i in 0..warm + span.frames {
        let ct = span.from - pre + i as f64 * step;
        let t = span.source_time(ct);
        let (gx, gy, follows) = target(t);
        let goal = (gx, gy);
        // A view that follows the cursor moves only when it nears the edge.
        let z = zoom_factor(&owned, t);
        let zone = if follows { 0.45 } else { 0.0 };
        let (zone_w, zone_h) = (vw / 2.0 / z * zone, vh / 2.0 / z * zone);
        let goal = (
            if (goal.0 - pos.0).abs() > zone_w {
                goal.0 - zone_w * (goal.0 - pos.0).signum()
            } else {
                pos.0
            },
            if (goal.1 - pos.1).abs() > zone_h {
                goal.1 - zone_h * (goal.1 - pos.1).signum()
            } else {
                pos.1
            },
        );
        let sub = 4;
        let dt = step / sub as f64;
        for _ in 0..sub {
            let ax = omega * omega * (goal.0 - pos.0) - 2.0 * omega * vel.0;
            let ay = omega * omega * (goal.1 - pos.1) - 2.0 * omega * vel.1;
            vel = (vel.0 + ax * dt, vel.1 + ay * dt);
            pos = (pos.0 + vel.0 * dt, pos.1 + vel.1 * dt);
        }
        if i < warm {
            continue;
        }
        let key = (
            (pos.0 * 20000.0).round() as i64,
            (pos.1 * 20000.0).round() as i64,
        );
        let (x, y) = (
            format!("'max(W-w,min(0,W/2-{}*w))'", num(pos.0)),
            format!("'max(H-h,min(0,H/2-{}*h))'", num(pos.1)),
        );
        if first.is_none() {
            first = Some((x.clone(), y.clone()));
        }
        if last == Some(key) {
            continue;
        }
        let _ = writeln!(
            text,
            "{} {overlay} x {x}, {overlay} y {y};",
            num(cue_time(ct, span.fps, text.is_empty()))
        );
        last = Some(key);
    }
    let (x, y) = first.unwrap_or_else(|| ("'(W-w)/2'".into(), "'(H-h)/2'".into()));
    let commands = command_file(&text).ok()?;
    Some(Scene {
        style: style_pics,
        size,
        picture_only,
        zoom,
        camera: Some((commands, overlay)),
        x,
        y,
    })
}

/// The shortcuts of the clip as an `ffconcat` list of frame-size pictures,
/// in clip seconds from the clip's start.
pub fn keys_layer(
    clip: &ScreenClip,
    canvas: (u32, u32),
    start: f64,
    end: f64,
    speed: f64,
) -> Option<PathBuf> {
    if !clip.fx.keys {
        return None;
    }
    let log = clip.events.as_ref()?;
    let keys: Vec<(f64, &str)> = log
        .keys
        .iter()
        .filter(|k| (k.t as f64) >= start && (k.t as f64) < end)
        .map(|k| ((k.t as f64 - start) / speed.max(0.01), k.label.as_str()))
        .collect();
    if keys.is_empty() {
        return None;
    }
    let key = hashed((
        "keys",
        1u32,
        canvas,
        keys.iter()
            .map(|k| (k.0.to_bits(), k.1))
            .collect::<Vec<_>>(),
    ));
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let list = dir.join(format!("keys-{key:016x}.ffconcat"));
    if list.exists() {
        return Some(list);
    }
    let style = |text: &str| super::title::TitleSpec {
        text: text.to_string(),
        ..super::title::keycap_spec()
    };
    let blank = super::title::Generated::Title(style(""))
        .render_to_file(canvas)
        .ok()?
        .0;
    let mut text = String::from("ffconcat version 1.0\n");
    let entry = |text: &mut String, path: &std::path::Path, duration: f64| {
        let _ = writeln!(
            text,
            "file '{}'\nduration {:.3}",
            path.to_string_lossy().replace('\'', "'\\''"),
            duration.max(0.001)
        );
    };
    let mut cursor = 0.0;
    for (i, &(t, label)) in keys.iter().enumerate() {
        let until = keys
            .get(i + 1)
            .map(|k| k.0)
            .unwrap_or(f64::MAX)
            .min(t + 1.6 / speed.max(0.01));
        if t - cursor > 1e-3 {
            entry(&mut text, &blank, t - cursor);
        }
        let image = super::title::Generated::Title(style(label))
            .render_to_file(canvas)
            .ok()?
            .0;
        entry(&mut text, &image, until - t.max(cursor));
        cursor = until;
    }
    entry(&mut text, &blank, 86_400.0);
    let _ = writeln!(
        text,
        "file '{}'",
        blank.to_string_lossy().replace('\'', "'\\''")
    );
    std::fs::write(&list, text).ok()?;
    Some(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::Click;

    fn log_with_clicks(clicks: &[(f32, f32, f32)]) -> EventLog {
        EventLog {
            version: 1,
            video: [1920, 1080],
            moves: vec![[0.0, 100.0, 100.0], [30.0, 120.0, 100.0]],
            clicks: clicks
                .iter()
                .map(|&(t, x, y)| Click {
                    t,
                    x,
                    y,
                    button: 0,
                    up: t + 0.1,
                })
                .collect(),
            ..EventLog::default()
        }
    }

    #[test]
    fn clicks_close_together_make_one_zoom() {
        let log = log_with_clicks(&[
            (5.0, 400.0, 300.0),
            (6.0, 420.0, 320.0),
            (7.5, 410.0, 310.0),
        ]);
        let zooms = auto_zooms(&log);
        assert_eq!(zooms.len(), 1);
        let z = zooms[0];
        assert!(z.start < 5.0 && z.end > 7.5);
        assert!((z.x - 410.0 / 1920.0).abs() < 0.01);
        assert!(z.scale >= 1.4 && z.scale <= 2.0);
    }

    #[test]
    fn clicks_far_apart_in_time_make_separate_zooms() {
        let log = log_with_clicks(&[(2.0, 400.0, 300.0), (20.0, 1500.0, 800.0)]);
        assert_eq!(auto_zooms(&log).len(), 2);
    }

    #[test]
    fn zoom_eases_in_and_out() {
        let z = [Zoom {
            start: 2.0,
            end: 4.0,
            scale: 2.0,
            ..Zoom::default()
        }];
        assert_eq!(zoom_factor(&z, 0.0), 1.0);
        assert_eq!(zoom_factor(&z, 3.0), 2.0);
        let mid = zoom_factor(&z, 2.0 - RAMP / 2.0);
        assert!(mid > 1.0 && mid < 2.0);
        assert_eq!(zoom_factor(&z, 4.0 + RAMP + 0.01), 1.0);
    }

    #[test]
    fn filter_paths_escape_drive_colons() {
        let p = filter_path(std::path::Path::new("C:\\a b\\c.txt"));
        assert_eq!(p, "'C\\:/a b/c.txt'");
    }
}
