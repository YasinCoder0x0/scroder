//! Turns the timeline into an FFmpeg filter graph.
//!
//! One builder drives export, preview frames, preview playback and the audio
//! preview, so the Program monitor shows exactly what will be exported.
//!
//! * Every clip is its own input, opened with `-ss`/`-t` so only the used part
//!   of a file is decoded, then speed, effects, motion and fades are applied
//!   in clip time.
//! * Video tracks are composited bottom (V1) to top with `overlay`.
//! * Transitions render both sides onto full-frame transparent canvases and
//!   mix them with `xfade`; clips borrow source frames beyond their edges
//!   ("handles") or hold their first/last frame when the source has none.
//! * Audio clips are shifted to their timeline position and mixed.
//!
//! The graph covers a time window of the sequence; times inside the graph are
//! relative to the window start.

use std::fmt::Write as _;
use std::path::PathBuf;

use std::sync::Arc;

use super::fx::{self, atempo, num, AudioFx, ClipGeometry, Transition, VideoFx};
use super::screen::{self, ScreenClip};

/// One timeline clip, resolved for rendering.
#[derive(Clone, Debug)]
pub struct RenderClip {
    pub path: PathBuf,
    pub is_image: bool,
    pub source_size: (u32, u32),
    /// Source length in seconds (ignored for stills).
    pub source_duration: f64,
    pub has_audio: bool,
    /// Source in and out points, seconds.
    pub start: f64,
    pub end: f64,
    pub speed: f64,
    pub timeline_start: f64,
    pub v_track: usize,
    /// Render the picture (clip has video and its track is visible).
    pub video: bool,
    /// Render the sound (clip has audio, is not muted, track is audible).
    pub audio: bool,
    pub volume: f32,
    pub vfx: VideoFx,
    pub afx: AudioFx,
    pub transition_in: Option<Transition>,
    pub transition_out: Option<Transition>,
    /// Cursor, zooms, style and shortcuts of a screen recording.
    pub screen: Option<Arc<ScreenClip>>,
}

impl RenderClip {
    pub fn len(&self) -> f64 {
        ((self.end - self.start) / self.speed.max(0.01)).max(0.0)
    }

    pub fn timeline_end(&self) -> f64 {
        self.timeline_start + self.len()
    }
}

/// The sequence to render.
#[derive(Clone, Debug)]
pub struct Timeline {
    pub clips: Vec<RenderClip>,
    /// Sequence frame size; positions and pixel sizes are in this space.
    pub size: (u32, u32),
    pub fps: u32,
    /// Fill (crop) instead of fit (letterbox) clips to the frame.
    pub fill: bool,
    /// Burned-in captions: an `ffconcat` list of full-frame images.
    pub captions: Option<PathBuf>,
}

impl Timeline {
    #[cfg(test)]
    pub fn duration(&self) -> f64 {
        self.clips
            .iter()
            .map(RenderClip::timeline_end)
            .fold(0.0, f64::max)
    }
}

/// What to render.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub start: f64,
    pub end: f64,
    /// Output frame size (the sequence size, or smaller for previews).
    pub canvas: (u32, u32),
    pub video: bool,
    pub audio: bool,
}

/// A ready-to-run FFmpeg input list and filter graph.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    /// Arguments for all inputs (`-ss … -i …` per input).
    pub inputs: Vec<String>,
    pub filter: String,
    /// Output pad of the picture (`yuv420p`), if requested.
    pub video: Option<String>,
    /// Output pad of the sound (48 kHz stereo float), if requested.
    pub audio: Option<String>,
    pub duration: f64,
}

impl Graph {
    /// `-filter_complex` and `-map` arguments.
    pub fn args(&self) -> Vec<String> {
        let mut args = self.inputs.clone();
        args.push("-filter_complex".into());
        args.push(self.filter.clone());
        for pad in self.video.iter().chain(self.audio.iter()) {
            args.push("-map".into());
            args.push(format!("[{pad}]"));
        }
        args
    }
}

const EPS: f64 = 1e-4;

/// A transition between two clips on a track (or a clip and nothing).
#[derive(Clone, Debug)]
struct Cross {
    /// Timeline window covered by the transition.
    from: f64,
    to: f64,
    left: Option<usize>,
    right: Option<usize>,
    xfade: &'static str,
}

/// Transitions per clip: how far the clip extends before its start and
/// after its end.
#[derive(Clone, Copy, Debug, Default)]
struct Handles {
    before: f64,
    after: f64,
}

fn resolve_transitions(tl: &Timeline) -> (Vec<Cross>, Vec<Handles>) {
    let clips = &tl.clips;
    let frame = 1.0 / tl.fps.max(1) as f64;
    let mut crosses = Vec::new();
    let mut handles = vec![Handles::default(); clips.len()];
    let neighbour = |index: usize, at_start: bool| {
        let clip = &clips[index];
        clips.iter().position(|other| {
            other.video
                && other.v_track == clip.v_track
                && if at_start {
                    (other.timeline_end() - clip.timeline_start).abs() < 1e-3
                } else {
                    (other.timeline_start - clip.timeline_end()).abs() < 1e-3
                }
                && !std::ptr::eq(other, clip)
        })
    };
    for (index, clip) in clips.iter().enumerate() {
        if !clip.video {
            continue;
        }
        if let Some(t) = clip.transition_in {
            match neighbour(index, true) {
                Some(left) => {
                    let d = (t.duration as f64)
                        .min(clip.len())
                        .min(clips[left].len())
                        .max(frame * 2.0);
                    let cut = clip.timeline_start;
                    handles[index].before = d / 2.0;
                    handles[left].after = d / 2.0;
                    crosses.push(Cross {
                        from: cut - d / 2.0,
                        to: cut + d / 2.0,
                        left: Some(left),
                        right: Some(index),
                        xfade: t.kind.xfade(),
                    });
                }
                None => {
                    let d = (t.duration as f64).min(clip.len()).max(frame * 2.0);
                    crosses.push(Cross {
                        from: clip.timeline_start,
                        to: clip.timeline_start + d,
                        left: None,
                        right: Some(index),
                        xfade: t.kind.xfade(),
                    });
                }
            }
        }
        if let Some(t) = clip.transition_out {
            // Only at a free end: a cut is blended by the next clip's
            // transition in.
            if neighbour(index, false).is_none() {
                let d = (t.duration as f64).min(clip.len()).max(frame * 2.0);
                crosses.push(Cross {
                    from: clip.timeline_end() - d,
                    to: clip.timeline_end(),
                    left: Some(index),
                    right: None,
                    xfade: t.kind.xfade(),
                });
            }
        }
    }
    (crosses, handles)
}

/// An opened input: index, front and back padding, timeline range.
#[derive(Clone, Copy)]
struct Opened {
    input: usize,
    pad_front: f64,
    pad_back: f64,
    from: f64,
    to: f64,
}

struct Builder<'a> {
    tl: &'a Timeline,
    /// Window actually rendered (grown so no transition is cut in half).
    w0: f64,
    w1: f64,
    canvas: (u32, u32),
    scale: f64,
    inputs: Vec<String>,
    input_count: usize,
    filters: Vec<String>,
    label: usize,
    /// Inputs already opened per clip, reused for the clip's sound.
    opened: Vec<Option<Opened>>,
}

impl Builder<'_> {
    fn label(&mut self, prefix: &str) -> String {
        self.label += 1;
        format!("{prefix}{}", self.label)
    }

    fn rel(&self, t: f64) -> f64 {
        t - self.w0
    }

    /// Opens the part of clip `index` covering timeline `[a, b]` as an
    /// input, with how much (timeline seconds) has to be padded at the front
    /// and back because the source has no frames there.
    fn open(&mut self, index: usize, a: f64, b: f64) -> Opened {
        if let Some(opened) = self.opened[index] {
            if (opened.from - a).abs() < EPS && (opened.to - b).abs() < EPS {
                return opened;
            }
        }
        let opened = self.open_new(index, a, b);
        self.opened[index] = Some(opened);
        opened
    }

    fn open_new(&mut self, clip_index: usize, a: f64, b: f64) -> Opened {
        let clip = &self.tl.clips[clip_index];
        let speed = clip.speed.max(0.01);
        let index = self.input_count;
        self.input_count += 1;
        if self.tl.clips.len() > 12 {
            self.inputs.extend(["-threads".into(), "2".into()]);
        }
        if clip.is_image {
            self.inputs.extend([
                "-loop".into(),
                "1".into(),
                "-framerate".into(),
                self.tl.fps.to_string(),
                "-t".into(),
                num((b - a).max(0.05)),
                "-i".into(),
                clip.path.to_string_lossy().into_owned(),
            ]);
            return Opened {
                input: index,
                pad_front: 0.0,
                pad_back: 0.0,
                from: a,
                to: b,
            };
        }
        let want_from = clip.start + (a - clip.timeline_start) * speed;
        let want_to = clip.start + (b - clip.timeline_start) * speed;
        let from = want_from.max(0.0);
        let to = if clip.source_duration > 0.0 {
            want_to.min(clip.source_duration)
        } else {
            want_to
        }
        .max(from + 0.01);
        let pad_front = ((from - want_from) / speed).max(0.0);
        let pad_back = ((want_to - to) / speed).max(0.0);
        self.inputs.extend([
            "-ss".into(),
            num(from),
            "-t".into(),
            num(to - from),
            "-i".into(),
            clip.path.to_string_lossy().into_owned(),
        ]);
        Opened {
            input: index,
            pad_front,
            pad_back,
            from: a,
            to: b,
        }
    }

    /// The picture of clip `index` over timeline `[a, b]`, positioned in
    /// window time. In canvas mode the result is a full transparent frame;
    /// otherwise it is the transformed clip plus its overlay position.
    fn clip_video(
        &mut self,
        index: usize,
        a: f64,
        b: f64,
        opened: Opened,
        canvas_mode: bool,
    ) -> (String, String, String) {
        let tl = self.tl;
        let clip = &tl.clips[index];
        let fps = tl.fps.max(1);
        let Opened {
            input,
            pad_front,
            pad_back,
            ..
        } = opened;
        let mut chain = vec![format!("[{input}:v]setpts=PTS-STARTPTS")];
        if !clip.is_image && (clip.speed - 1.0).abs() > 1e-3 {
            chain.push(format!("setpts=PTS/{}", num(clip.speed)));
        }
        chain.push(format!("fps={fps}"));
        if pad_front > 0.0 || pad_back > 0.0 {
            chain.push(format!(
                "tpad=start_mode=clone:start_duration={}:stop_mode=clone:stop_duration={}",
                num(pad_front),
                num(pad_back)
            ));
        }
        // Clip time from here on.
        chain.push(format!(
            "setpts=PTS-STARTPTS+{}/TB",
            num(a - clip.timeline_start)
        ));
        let screen = clip
            .screen
            .clone()
            .filter(|s| !clip.is_image && s.fx.active(s.events.as_deref()));
        let (cw, ch) = self.canvas;
        // A styled picture fits inside the padding.
        let inner = match &screen {
            Some(s) if s.fx.style.on => {
                let pad = (s.fx.style.padding.clamp(0.0, 40.0) as f64 / 100.0
                    * cw.min(ch) as f64)
                    .round() as u32;
                (cw.saturating_sub(pad * 2).max(2), ch.saturating_sub(pad * 2).max(2))
            }
            _ => self.canvas,
        };
        let geo = ClipGeometry {
            canvas: inner,
            scale: self.scale,
            fill: tl.fill && inner == self.canvas,
            source: clip.source_size,
            len: clip.len(),
        };
        let local = format!("(t+{})", num(self.w0 - clip.timeline_start));
        let (fx_chain, x, y) = fx::video_chain(&clip.vfx, &geo, &local);
        let span = screen::Span {
            from: a - clip.timeline_start,
            frames: ((b - a) * fps as f64).ceil() as usize + 1,
            fps,
            start: clip.start,
            speed: clip.speed.max(0.01),
        };
        let name = self.label("s");
        let mut text = chain.join(",");
        if let Some(layer) = screen.as_ref().and_then(|s| screen::cursor_layer(s, &span, &name)) {
            let sheet = self.still(&layer.sheet.path, b - a);
            let base = self.label("sb");
            let _ = write!(text, "[{base}]");
            self.filters.push(text);
            let sprite = self.label("sp");
            let cell = layer.sheet.cell;
            // The commands travel with the sprite's frames, so each reaches
            // the crop and the overlay with the frame it is for.
            self.filters.push(format!(
                "[{sheet}:v]format=rgba,setpts=PTS-STARTPTS+{}/TB,sendcmd=f={},{}=w={cell}:h={cell}:x=0:y=0[{sprite}]",
                num(span.from),
                layer.commands,
                layer.crop
            ));
            text = format!(
                "[{base}][{sprite}]{}=x=-100000:y=-100000:eval=frame:format=auto",
                layer.overlay
            );
        }
        for filter in fx_chain {
            if filter.contains('[') {
                // A filter with its own split/blend pads: wrap it.
                let inner = self.label("fx");
                let _ = write!(text, "[{inner}];[{inner}]{filter}");
            } else {
                let _ = write!(text, ",{filter}");
            }
        }
        let (x, y) = match &screen {
            Some(s) => self.screen_scene(clip, s, &span, &mut text, (x, y), &name, b - a),
            None => (x, y),
        };
        // Window time.
        let _ = write!(
            text,
            ",setpts=PTS+{}/TB",
            num(clip.timeline_start - self.w0)
        );
        let out = self.label("v");
        if canvas_mode {
            let (w, h) = self.canvas;
            let body = self.label("c");
            let _ = write!(text, "[{body}]");
            self.filters.push(text);
            let canvas = self.label("cv");
            self.filters.push(format!(
                "color=c=black@0:s={w}x{h}:r={fps}:d={},format=yuva420p,setpts=PTS+{}/TB[{canvas}]",
                num((b - a).max(1.0 / fps as f64)),
                num(self.rel(a))
            ));
            self.filters.push(format!(
                "[{canvas}][{body}]overlay=x='{x}':y='{y}':eval=frame:format=auto:eof_action=pass,format=yuva420p,settb=AVTB[{out}]"
            ));
            (out, "0".into(), "0".into())
        } else {
            let _ = write!(text, "[{out}]");
            self.filters.push(text);
            (out, x, y)
        }
    }

    /// Opens a picture as an input lasting `duration` seconds.
    fn still(&mut self, path: &std::path::Path, duration: f64) -> usize {
        let input = self.input_count;
        self.input_count += 1;
        self.inputs.extend([
            "-loop".into(),
            "1".into(),
            "-framerate".into(),
            self.tl.fps.max(1).to_string(),
            "-t".into(),
            num(duration.max(0.05) + 0.1),
            "-i".into(),
            path.to_string_lossy().into_owned(),
        ]);
        input
    }

    /// A transparent frame-size picture in clip time, for `span`.
    fn clear_frame(&mut self, span: &screen::Span, duration: f64) -> String {
        let (w, h) = self.canvas;
        let out = self.label("cf");
        self.filters.push(format!(
            "color=c=black@0:s={w}x{h}:r={}:d={},format=yuva420p,setpts=PTS-STARTPTS+{}/TB[{out}]",
            span.fps,
            num(duration.max(1.0 / span.fps as f64)),
            num(span.from)
        ));
        out
    }

    /// Puts a screen recording's picture on its styled background, moves
    /// the camera over it and adds the shortcuts. `text` is the picture's
    /// chain so far, in clip time; afterwards it continues from the frame.
    /// Returns where the result goes.
    #[allow(clippy::too_many_arguments)]
    fn screen_scene(
        &mut self,
        clip: &RenderClip,
        sc: &ScreenClip,
        span: &screen::Span,
        text: &mut String,
        (x, y): (String, String),
        name: &str,
        duration: f64,
    ) -> (String, String) {
        let (cw, ch) = self.canvas;
        let vfx = &clip.vfx;
        // Where the picture lands (as `video_chain` places it, before any
        // keyframed motion).
        let inner = if sc.fx.style.on {
            let pad = (sc.fx.style.padding.clamp(0.0, 40.0) as f64 / 100.0 * cw.min(ch) as f64)
                .round() as u32;
            (cw.saturating_sub(pad * 2).max(2), ch.saturating_sub(pad * 2).max(2))
        } else {
            self.canvas
        };
        let geo = ClipGeometry {
            canvas: inner,
            scale: self.scale,
            fill: self.tl.fill && !sc.fx.style.on,
            source: clip.source_size,
            len: clip.len(),
        };
        let (fw, fh) = geo.fitted_size(vfx.crop);
        let s = (vfx.scale.at(0.0) as f64 / 100.0).max(0.001);
        let even = |v: f64| ((v * s / 2.0).round() as i64 * 2).max(2);
        let (pw, ph) = (even(fw), even(fh));
        let px = ((cw as f64 - pw as f64) / 2.0 + vfx.pos_x.at(0.0) as f64 * self.scale) as i64 & !1;
        let py = ((ch as f64 - ph as f64) / 2.0 + vfx.pos_y.at(0.0) as f64 * self.scale) as i64 & !1;
        let place = screen::Placement {
            canvas: self.canvas,
            picture: (px, py, pw, ph),
            source: clip.source_size,
            crop: vfx.crop,
        };
        let keys = screen::keys_layer(sc, self.canvas, clip.start, clip.end, clip.speed);
        let plan = match screen::scene(sc, span, &place, name) {
            Some(plan) => plan,
            None if keys.is_some() => screen::Scene::plain(self.canvas),
            None => return (x, y),
        };

        let picture = self.label("pic");
        let _ = write!(text, "[{picture}]");
        self.filters.push(std::mem::take(text));
        let mut current = if plan.picture_only {
            picture
        } else {
            let bottom = match &plan.style {
                Some((back, _)) => {
                    let input = self.still(back, duration);
                    let out = self.label("bg");
                    self.filters.push(format!(
                        "[{input}:v]format=yuva420p,setpts=PTS-STARTPTS+{}/TB[{out}]",
                        num(span.from)
                    ));
                    out
                }
                None => self.clear_frame(span, duration),
            };
            let mut out = self.label("sc");
            self.filters.push(format!(
                "[{bottom}][{picture}]overlay=x='{x}':y='{y}':eval=frame:format=auto:eof_action=pass[{out}]"
            ));
            if let Some((_, over)) = &plan.style {
                let input = self.still(over, duration);
                let frame = self.label("fr");
                self.filters.push(format!(
                    "[{input}:v]format=yuva420p,setpts=PTS-STARTPTS+{}/TB[{frame}]",
                    num(span.from)
                ));
                let styled = self.label("st");
                self.filters.push(format!(
                    "[{out}][{frame}]overlay=0:0:format=auto:eof_action=pass[{styled}]"
                ));
                out = styled;
            }
            out
        };
        if let Some((commands, overlay)) = &plan.camera {
            if let Some(zoom) = &plan.zoom {
                let (sw, sh) = plan.size;
                let scaled = self.label("zs");
                self.filters.push(format!(
                    "[{current}]scale=w='max(2,2*trunc({sw}*({zoom})/2))':h='max(2,2*trunc({sh}*({zoom})/2))':eval=frame[{scaled}]"
                ));
                current = scaled;
            }
            let view = self.clear_frame(span, duration);
            let cued = self.label("cv");
            self.filters.push(format!("[{view}]sendcmd=f={commands}[{cued}]"));
            let out = self.label("cam");
            self.filters.push(format!(
                "[{cued}][{current}]{overlay}=x={}:y={}:eval=frame:format=auto:eof_action=pass[{out}]",
                plan.x, plan.y
            ));
            current = out;
        }
        if let Some(list) = keys {
            let input = self.input_count;
            self.input_count += 1;
            self.inputs.extend([
                "-f".into(),
                "concat".into(),
                "-safe".into(),
                "0".into(),
                "-i".into(),
                list.to_string_lossy().into_owned(),
            ]);
            let caps = self.label("kc");
            self.filters.push(format!(
                "[{input}:v]fps={},trim=start={}:end={},scale={cw}:{ch},format=yuva420p[{caps}]",
                span.fps,
                num((span.from - 1.0 / span.fps as f64).max(0.0)),
                num(span.from + duration + 1.0 / span.fps as f64)
            ));
            let out = self.label("ks");
            self.filters.push(format!(
                "[{current}][{caps}]overlay=0:0:format=auto:eof_action=pass[{out}]"
            ));
            current = out;
        }
        *text = format!("[{current}]format=yuva420p");
        ("0".into(), "0".into())
    }

    /// A transparent frame sequence starting at time 0, for transitions
    /// from or to nothing.
    fn transparent(&mut self, duration: f64) -> String {
        let (w, h) = self.canvas;
        let fps = self.tl.fps.max(1);
        let out = self.label("tr");
        self.filters.push(format!(
            "color=c=black@0:s={w}x{h}:r={fps}:d={},format=yuva420p,settb=AVTB[{out}]",
            num(duration)
        ));
        out
    }

    fn video(&mut self, crosses: &[Cross], handles: &[Handles]) -> String {
        let tl = self.tl;
        let (w, h) = self.canvas;
        let fps = tl.fps.max(1);
        let base = self.label("base");
        self.filters.push(format!(
            "color=c=black:s={w}x{h}:r={fps}:d={},format=yuva420p[{base}]",
            num(self.w1 - self.w0)
        ));
        let mut current = base;

        let tracks = tl
            .clips
            .iter()
            .filter(|c| c.video)
            .map(|c| c.v_track)
            .max()
            .map(|m| m + 1)
            .unwrap_or(0);
        for track in 0..tracks {
            // Pieces to overlay on this track: (from, to, label, x, y).
            let mut pieces: Vec<(f64, f64, String, String, String)> = Vec::new();
            let mut canvas_pieces: Vec<(usize, Vec<(f64, f64, String)>)> = Vec::new();
            let track_crosses: Vec<&Cross> = crosses
                .iter()
                .filter(|c| {
                    c.left
                        .or(c.right)
                        .is_some_and(|i| tl.clips[i].v_track == track)
                        && c.to > self.w0 + EPS
                        && c.from < self.w1 - EPS
                })
                .collect();

            let mut order: Vec<usize> = (0..tl.clips.len())
                .filter(|&i| tl.clips[i].video && tl.clips[i].v_track == track)
                .collect();
            order.sort_by(|&a, &b| {
                tl.clips[a]
                    .timeline_start
                    .total_cmp(&tl.clips[b].timeline_start)
            });

            for index in order {
                let clip = &tl.clips[index];
                let hd = handles[index];
                let a = (clip.timeline_start - hd.before).max(self.w0);
                let b = (clip.timeline_end() + hd.after).min(self.w1);
                if b - a < EPS {
                    continue;
                }
                let mine: Vec<&&Cross> = track_crosses
                    .iter()
                    .filter(|c| c.left == Some(index) || c.right == Some(index))
                    .collect();
                let input = self.open(index, a, b);
                if mine.is_empty() {
                    let (label, x, y) = self.clip_video(index, a, b, input, false);
                    pieces.push((a, b, label, x, y));
                    continue;
                }
                // Split the canvas into the parts outside and inside its
                // transitions.
                let (label, _, _) = self.clip_video(index, a, b, input, true);
                let mut cuts: Vec<(f64, f64, bool)> = Vec::new();
                let mut cursor = a;
                let mut sorted = mine.clone();
                sorted.sort_by(|x, y| x.from.total_cmp(&y.from));
                for cross in sorted {
                    let from = cross.from.max(a);
                    let to = cross.to.min(b);
                    if from - cursor > EPS {
                        cuts.push((cursor, from, false));
                    }
                    if to - from > EPS {
                        cuts.push((from, to, true));
                    }
                    cursor = cursor.max(to);
                }
                if b - cursor > EPS {
                    cuts.push((cursor, b, false));
                }
                let outs: Vec<String> = cuts.iter().map(|_| self.label("p")).collect();
                let mut split = format!("[{label}]split={}", cuts.len().max(1));
                for out in &outs {
                    let _ = write!(split, "[{out}]");
                }
                self.filters.push(split);
                let mut parts = Vec::new();
                for ((from, to, in_cross), out) in cuts.into_iter().zip(outs) {
                    let trimmed = self.label("t");
                    let reset = if in_cross { ",setpts=PTS-STARTPTS" } else { "" };
                    self.filters.push(format!(
                        "[{out}]trim=start={}:end={}{reset}[{trimmed}]",
                        num(self.rel(from)),
                        num(self.rel(to))
                    ));
                    if in_cross {
                        parts.push((from, to, trimmed));
                    } else {
                        pieces.push((from, to, trimmed, "0".into(), "0".into()));
                    }
                }
                canvas_pieces.push((index, parts));
            }

            // Mix each transition from the clip parts that cover it.
            for cross in &track_crosses {
                let from = cross.from.max(self.w0);
                let find = |slot: Option<usize>| -> Option<String> {
                    let index = slot?;
                    canvas_pieces
                        .iter()
                        .find(|(i, _)| *i == index)
                        .and_then(|(_, parts)| {
                            parts
                                .iter()
                                .find(|(f, t, _)| (f - from).abs() < 1e-3 && *t > *f)
                                .map(|(_, _, l)| l.clone())
                        })
                };
                let left_part = find(cross.left);
                let right_part = find(cross.right);
                let to = cross.to.min(self.w1);
                let d = to - from;
                if d < EPS {
                    continue;
                }
                let left = match left_part {
                    Some(l) => l,
                    None if cross.left.is_none() => self.transparent(d),
                    None => continue,
                };
                let right = match right_part {
                    Some(r) => r,
                    None if cross.right.is_none() => self.transparent(d),
                    None => continue,
                };
                let out = self.label("x");
                self.filters.push(format!(
                    "[{left}][{right}]xfade=transition={}:duration={}:offset=0,setpts=PTS+{}/TB[{out}]",
                    cross.xfade,
                    num(d),
                    num(self.rel(from))
                ));
                pieces.push((from, to, out, "0".into(), "0".into()));
            }

            pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (from, to, label, x, y) in pieces {
                let out = self.label("o");
                self.filters.push(format!(
                    "[{current}][{label}]overlay=x='{x}':y='{y}':eval=frame:format=auto:eof_action=pass:\
                     enable='between(t,{},{})'[{out}]",
                    num(self.rel(from) - 0.5 / fps as f64),
                    num(self.rel(to))
                ));
                current = out;
            }
        }
        if let Some(list) = &tl.captions {
            let input = self.input_count;
            self.input_count += 1;
            // No input seek: the list holds one frame per caption, so
            // expand it to the frame rate first and then cut the window.
            self.inputs.extend([
                "-f".into(),
                "concat".into(),
                "-safe".into(),
                "0".into(),
                "-i".into(),
                list.to_string_lossy().into_owned(),
            ]);
            let caps = self.label("cap");
            self.filters.push(format!(
                "[{input}:v]fps={fps},trim=start={}:end={},setpts=PTS-STARTPTS,\
                 scale={w}:{h},format=yuva420p[{caps}]",
                num(self.w0),
                num(self.w1)
            ));
            let out = self.label("o");
            self.filters.push(format!(
                "[{current}][{caps}]overlay=0:0:format=auto:eof_action=pass[{out}]"
            ));
            current = out;
        }
        current
    }

    fn audio(&mut self, inputs: &[(usize, Opened)], handles: &[Handles]) -> String {
        let tl = self.tl;
        let base = self.label("abase");
        self.filters.push(format!(
            "anullsrc=r=48000:cl=stereo,atrim=duration={},aformat=sample_fmts=fltp:channel_layouts=stereo[{base}]",
            num(self.w1 - self.w0)
        ));
        let mut mix = vec![base];
        for &(index, opened) in inputs {
            let clip = &tl.clips[index];
            let hd = handles[index];
            let Opened {
                input,
                pad_front,
                pad_back,
                from: a,
                to: b,
            } = opened;
            let mut chain = vec![format!(
                "[{input}:a]asetpts=PTS-STARTPTS,aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo"
            )];
            if (clip.speed - 1.0).abs() > 1e-3 {
                chain.push(atempo(clip.speed));
            }
            if pad_front > 0.0 {
                let ms = (pad_front * 1000.0).round() as u64;
                chain.push(format!("adelay={ms}:all=1"));
            }
            if pad_back > 0.0 {
                chain.push(format!("apad=pad_dur={}", num(pad_back)));
            }
            // Clip time.
            chain.push(format!(
                "asetpts=N/SR/TB+{}/TB",
                num(a - clip.timeline_start)
            ));
            chain.extend(fx::audio_chain(&clip.afx, clip.volume, clip.len()));
            // Window time from here on.
            chain.push(format!(
                "atrim=end={},asetpts=PTS-STARTPTS+{}/TB",
                num(b - a),
                num(self.rel(a))
            ));
            // Crossfade the sound under video transitions.
            let (start, end) = (self.rel(clip.timeline_start), self.rel(clip.timeline_end()));
            if hd.before > 0.0 {
                chain.push(format!(
                    "afade=t=in:st={}:d={}:curve=qsin",
                    num((start - hd.before).max(0.0)),
                    num(hd.before * 2.0)
                ));
            } else if let Some(t) = clip.transition_in {
                chain.push(format!(
                    "afade=t=in:st={}:d={}",
                    num(start.max(0.0)),
                    num((t.duration as f64).min(clip.len()))
                ));
            }
            if hd.after > 0.0 {
                chain.push(format!(
                    "afade=t=out:st={}:d={}:curve=qsin",
                    num((end - hd.after).max(0.0)),
                    num(hd.after * 2.0)
                ));
            } else if let Some(t) = clip.transition_out {
                let d = (t.duration as f64).min(clip.len());
                chain.push(format!(
                    "afade=t=out:st={}:d={}",
                    num((end - d).max(0.0)),
                    num(d)
                ));
            }
            chain.push("aresample=48000:async=1:first_pts=0".into());
            let out = self.label("a");
            self.filters.push(format!("{}[{out}]", chain.join(",")));
            mix.push(out);
        }
        let out = self.label("amix");
        if mix.len() == 1 {
            self.filters.push(format!("[{}]anull[{out}]", mix[0]));
        } else {
            let mut text = String::new();
            for label in &mix {
                let _ = write!(text, "[{label}]");
            }
            let _ = write!(
                text,
                "amix=inputs={}:duration=first:dropout_transition=0:normalize=0[{out}]",
                mix.len()
            );
            self.filters.push(text);
        }
        out
    }
}

/// Builds the graph for `req`.
pub fn build(tl: &Timeline, req: Request) -> Graph {
    let (crosses, handles) = resolve_transitions(tl);
    // Never start or end a window in the middle of a transition.
    let mut w0 = req.start.max(0.0);
    let mut w1 = req.end.max(w0 + 0.01);
    for cross in &crosses {
        if cross.from < w0 && cross.to > w0 {
            w0 = cross.from.max(0.0);
        }
        if cross.from < w1 && cross.to > w1 {
            w1 = cross.to;
        }
    }
    let canvas = (req.canvas.0.max(2) / 2 * 2, req.canvas.1.max(2) / 2 * 2);
    let mut b = Builder {
        tl,
        w0,
        w1,
        canvas,
        scale: canvas.0 as f64 / tl.size.0.max(2) as f64,
        inputs: Vec::new(),
        input_count: 0,
        filters: Vec::new(),
        label: 0,
        opened: vec![None; tl.clips.len()],
    };

    let mut graph = Graph {
        duration: req.end.max(req.start) - req.start.max(0.0),
        ..Graph::default()
    };
    let trim_start = req.start.max(0.0) - w0;
    let trim_len = graph.duration.max(0.01);

    if req.video {
        let out = b.video(&crosses, &handles);
        let pad = "vout".to_string();
        b.filters.push(format!(
            "[{out}]trim=start={}:duration={},setpts=PTS-STARTPTS,format=yuv420p[{pad}]",
            num(trim_start),
            num(trim_len)
        ));
        graph.video = Some(pad);
    }
    if req.audio {
        // Sound reuses the clip's picture input when it covers the same range.
        let mut inputs = Vec::new();
        for (index, clip) in tl.clips.iter().enumerate() {
            if !clip.audio || clip.is_image || !clip.has_audio {
                continue;
            }
            let hd = handles[index];
            let a = (clip.timeline_start - hd.before).max(b.w0);
            let end = (clip.timeline_end() + hd.after).min(b.w1);
            if end - a < EPS {
                continue;
            }
            inputs.push((index, b.open(index, a, end)));
        }
        let out = b.audio(&inputs, &handles);
        let pad = "aout".to_string();
        b.filters.push(format!(
            "[{out}]atrim=start={}:duration={},asetpts=PTS-STARTPTS[{pad}]",
            num(trim_start),
            num(trim_len)
        ));
        graph.audio = Some(pad);
    }
    graph.inputs = b.inputs;
    graph.filter = b.filters.join(";");
    graph
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::fx::TransitionKind;

    fn clip(path: &str, start: f64, end: f64, at: f64, track: usize) -> RenderClip {
        RenderClip {
            path: path.into(),
            is_image: false,
            source_size: (1280, 720),
            source_duration: 10.0,
            has_audio: true,
            start,
            end,
            speed: 1.0,
            timeline_start: at,
            v_track: track,
            video: true,
            audio: true,
            volume: 1.0,
            vfx: VideoFx::default(),
            afx: AudioFx::default(),
            transition_in: None,
            transition_out: None,
            screen: None,
        }
    }

    fn timeline(clips: Vec<RenderClip>) -> Timeline {
        Timeline {
            clips,
            size: (1280, 720),
            fps: 30,
            fill: false,
            captions: None,
        }
    }

    fn request(tl: &Timeline) -> Request {
        Request {
            start: 0.0,
            end: tl.duration(),
            canvas: tl.size,
            video: true,
            audio: true,
        }
    }

    #[test]
    fn each_clip_seeks_its_own_input() {
        let tl = timeline(vec![
            clip("a.mp4", 1.0, 3.5, 0.0, 0),
            clip("b.mp4", 0.0, 2.0, 2.5, 1),
        ]);
        let g = build(&tl, request(&tl));
        let inputs = g.inputs.join(" ");
        assert!(inputs.contains("-ss 1 -t 2.5 -i a.mp4"), "{inputs}");
        assert!(inputs.contains("-ss 0 -t 2 -i b.mp4"), "{inputs}");
        assert!(g.filter.contains("enable='between(t,"));
        assert!(g.filter.contains("amix=inputs=3"), "{}", g.filter);
        // Picture and sound share one input per clip.
        assert_eq!(g.inputs.iter().filter(|a| *a == "-i").count(), 2);
        assert_eq!(g.video.as_deref(), Some("vout"));
        assert!((g.duration - 4.5).abs() < 1e-9);
    }

    #[test]
    fn a_transition_borrows_handles_and_uses_xfade() {
        let a = clip("a.mp4", 1.0, 4.0, 0.0, 0);
        let mut b = clip("b.mp4", 2.0, 5.0, 3.0, 0);
        b.transition_in = Some(Transition::new(TransitionKind::WipeLeft));
        let tl = timeline(vec![a, b]);
        let g = build(&tl, request(&tl));
        let inputs = g.inputs.join(" ");
        // A runs half a second past its out point, B starts half a second early.
        assert!(inputs.contains("-ss 1 -t 3.5 -i a.mp4"), "{inputs}");
        assert!(inputs.contains("-ss 1.5 -t 3.5 -i b.mp4"), "{inputs}");
        assert!(g
            .filter
            .contains("xfade=transition=wipeleft:duration=1:offset=0"));
        assert!(
            g.filter.contains("afade=t=in:st=2.5:d=1:curve=qsin"),
            "{}",
            g.filter
        );
    }

    #[test]
    fn missing_handles_hold_the_edge_frame() {
        let a = clip("a.mp4", 9.0, 10.0, 0.0, 0);
        let mut b = clip("b.mp4", 0.0, 2.0, 1.0, 0);
        b.transition_in = Some(Transition::new(TransitionKind::CrossDissolve));
        let tl = timeline(vec![a, b]);
        let g = build(&tl, request(&tl));
        assert!(
            g.filter.contains("stop_mode=clone:stop_duration=0.5"),
            "{}",
            g.filter
        );
        assert!(
            g.filter.contains("start_mode=clone:start_duration=0.5"),
            "{}",
            g.filter
        );
    }

    #[test]
    fn preview_window_grows_to_whole_transition() {
        let a = clip("a.mp4", 0.0, 4.0, 0.0, 0);
        let mut b = clip("b.mp4", 2.0, 5.0, 4.0, 0);
        b.transition_in = Some(Transition {
            kind: TransitionKind::DipToBlack,
            duration: 2.0,
        });
        let tl = timeline(vec![a, b]);
        let g = build(
            &tl,
            Request {
                start: 4.2,
                end: 4.3,
                canvas: (640, 360),
                video: true,
                audio: false,
            },
        );
        // Rendering starts at the transition start (3.0) and trims 1.2 s.
        assert!(
            g.filter.contains("trim=start=1.2:duration=0.1"),
            "{}",
            g.filter
        );
        assert!(g.filter.contains("fadeblack"));
        assert!(g.audio.is_none());
    }

    #[test]
    fn speed_changes_video_and_audio() {
        let mut c = clip("a.mp4", 0.0, 4.0, 0.0, 0);
        c.speed = 2.0;
        let tl = timeline(vec![c]);
        assert!((tl.duration() - 2.0).abs() < 1e-9);
        let g = build(&tl, request(&tl));
        assert!(g.filter.contains("setpts=PTS/2"));
        assert!(g.filter.contains("atempo=2"));
        assert!(g.inputs.join(" ").contains("-ss 0 -t 4 -i a.mp4"));
    }

    /// Renders frames of a screen recording with its effects to PNGs, to
    /// look at: `SCRODER_SCREEN_TEST=video.mp4` (with `video.events.json`
    /// beside it), optionally `SCRODER_SCREEN_STYLE=1` and
    /// `SCRODER_SCREEN_SIZE=1080x1920`. Writes `video-<time>.png`.
    #[test]
    #[ignore = "needs ffmpeg and a recording"]
    fn renders_screen_effects_to_pictures() {
        use std::process::Command;
        let Some(video) = std::env::var_os("SCRODER_SCREEN_TEST").map(PathBuf::from) else {
            return;
        };
        let ffmpeg = crate::tools::ffmpeg().expect("ffmpeg");
        let log = Arc::new(crate::track::EventLog::load(&video).expect("events"));
        let mut fx = screen::ScreenFx::auto(&log);
        fx.keys = true;
        fx.cursor.highlight = std::env::var_os("SCRODER_SCREEN_HIGHLIGHT").is_some();
        fx.style.on = std::env::var_os("SCRODER_SCREEN_STYLE").is_some();
        let size = std::env::var("SCRODER_SCREEN_SIZE")
            .ok()
            .and_then(|s| {
                let (w, h) = s.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            })
            .unwrap_or((log.video[0], log.video[1]));
        let mut c = clip("", 0.0, 7.0, 0.0, 0);
        c.path = video.clone();
        c.source_size = (log.video[0], log.video[1]);
        c.source_duration = 7.0;
        c.screen = Some(Arc::new(ScreenClip { fx, events: Some(log.clone()) }));
        let tl = Timeline { clips: vec![c], size, fps: 30, fill: true, captions: None };
        let times: Vec<f64> = std::env::var("SCRODER_SCREEN_TIMES")
            .ok()
            .map(|s| s.split(',').filter_map(|t| t.parse().ok()).collect())
            .unwrap_or_else(|| vec![1.0, 3.0, 3.62, 3.7, 4.1, 4.5, 6.5]);
        for t in times {
            let g = build(&tl, Request { start: t, end: t + 1.0 / 30.0, canvas: size, video: true, audio: false });
            if std::env::var_os("SCRODER_SCREEN_PRINT").is_some() {
                eprintln!("{}", g.args().join(" "));
            }
            let out = video.with_file_name(format!(
                "{}-{t}.png",
                video.file_stem().unwrap().to_string_lossy()
            ));
            let res = Command::new(&ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(g.args())
                .args(["-frames:v", "1"])
                .arg(&out)
                .output()
                .unwrap();
            assert!(res.status.success(), "{}
{}", String::from_utf8_lossy(&res.stderr), g.filter);
        }
    }

    /// Renders real frames through FFmpeg and checks the composite.
    /// Needs FFmpeg on PATH (or SCRODER_FFMPEG).
    #[test]
    #[ignore = "needs ffmpeg"]
    fn renders_transitions_and_motion_with_ffmpeg() {
        use std::process::Command;
        let ffmpeg = crate::tools::ffmpeg().expect("ffmpeg");
        let dir = std::env::temp_dir().join(format!("scroder-render-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, color: &str| {
            let path = dir.join(name);
            let ok = Command::new(&ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                ])
                .arg(format!("color=c={color}:s=320x180:r=30:d=4"))
                .args([
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=f=440:d=4",
                    "-shortest",
                    "-pix_fmt",
                    "yuv420p",
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success();
            assert!(ok);
            path
        };
        let red = make("red.mp4", "red");
        let blue = make("blue.mp4", "blue");
        let mut a = clip("", 0.0, 3.0, 0.0, 0);
        a.path = red;
        a.source_size = (320, 180);
        a.source_duration = 4.0;
        let mut b = clip("", 0.0, 3.0, 3.0, 0);
        b.path = blue;
        b.source_size = (320, 180);
        b.source_duration = 4.0;
        b.transition_in = Some(Transition::new(TransitionKind::WipeLeft));
        let mut pip = b.clone();
        pip.v_track = 1;
        pip.timeline_start = 0.5;
        pip.end = 1.0;
        pip.transition_in = None;
        pip.vfx.scale.value = 25.0;
        pip.vfx.pos_x.value = 100.0;
        let tl = Timeline {
            clips: vec![a, b, pip],
            size: (320, 180),
            fps: 30,
            fill: false,
            captions: None,
        };
        let pixel = |t: f64, x: u32, y: u32| -> [u8; 3] {
            let g = build(
                &tl,
                Request {
                    start: t,
                    end: t + 1.0 / 30.0,
                    canvas: (320, 180),
                    video: true,
                    audio: false,
                },
            );
            let out = Command::new(&ffmpeg)
                .args(["-hide_banner", "-loglevel", "error"])
                .args(g.args())
                .args([
                    "-frames:v",
                    "1",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgb24",
                    "pipe:1",
                ])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let i = ((y * 320 + x) * 3) as usize;
            [out.stdout[i], out.stdout[i + 1], out.stdout[i + 2]]
        };
        let is = |c: [u8; 3], r: bool, b: bool| (c[0] > 180) == r && (c[2] > 180) == b;
        assert!(is(pixel(0.2, 160, 90), true, false), "red at start");
        // Picture-in-picture: quarter size, 100 px right of center.
        assert!(is(pixel(1.0, 260, 90), false, true), "blue PiP");
        assert!(is(pixel(1.0, 160, 90), true, false), "red under PiP");
        // The wipe (2.5..3.5) reveals the incoming clip from the right edge.
        assert!(
            is(pixel(2.75, 300, 90), false, true),
            "wipe 25%: right edge"
        );
        assert!(is(pixel(2.75, 160, 90), true, false), "wipe 25%: center");
        assert!(is(pixel(3.25, 120, 90), false, true), "wipe 75%: center");
        assert!(is(pixel(3.25, 20, 90), true, false), "wipe 75%: left edge");
        assert!(is(pixel(4.5, 160, 90), false, true), "blue after");

        let g = build(
            &tl,
            Request {
                start: 0.0,
                end: tl.duration(),
                canvas: (320, 180),
                video: true,
                audio: true,
            },
        );
        let out = dir.join("out.mp4");
        let status = Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(g.args())
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac"])
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
