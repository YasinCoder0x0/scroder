//! Captions: a subtitle track that is imported from and exported to SRT and
//! WebVTT, edited in the Captions tab and burned into the picture.
//!
//! Each caption is drawn like a title, and all of them are joined into one
//! image sequence (an `ffconcat` list of PNGs with durations), so even a long
//! video with hundreds of captions adds a single input to the render graph.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use egui::{vec2, Align, CornerRadius, FontId, RichText, Stroke};
use serde::{Deserialize, Serialize};

use super::title::{Generated, Placement, TitleSpec};
use super::{fmt_timecode, Editor};
use crate::theme::pal;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Caption {
    /// Sequence seconds.
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// The caption track of a sequence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptionTrack {
    pub cues: Vec<Caption>,
    /// Burn the captions into the picture (preview and export).
    pub visible: bool,
    pub style: TitleSpec,
}

impl Default for CaptionTrack {
    fn default() -> Self {
        Self {
            cues: Vec::new(),
            visible: true,
            style: super::title::Template::Subtitle.spec(),
        }
    }
}

impl CaptionTrack {
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    fn sort(&mut self) {
        self.cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    }

    /// Identifies the rendered result for `size`: the captions as they are
    /// shown.
    pub fn key(&self, size: (u32, u32)) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        size.hash(&mut hasher);
        self.style.hash(&mut hasher);
        for (cue, start, end) in self.shown() {
            start.to_bits().hash(&mut hasher);
            end.to_bits().hash(&mut hasher);
            cue.text.hash(&mut hasher);
        }
        hasher.finish()
    }

    /// The captions as they are shown, one at a time: a cue that starts
    /// before the one before it ends waits for it, and one hidden behind it
    /// is left out. Returns each cue with the times it is shown between.
    fn shown(&self) -> Vec<(&Caption, f64, f64)> {
        let mut shown = Vec::new();
        let mut cursor = 0.0f64;
        for cue in &self.cues {
            let start = cue.start.max(cursor);
            if cue.end - start < 1e-3 || cue.text.trim().is_empty() {
                continue;
            }
            shown.push((cue, start, cue.end));
            cursor = cue.end;
        }
        shown
    }

    /// Draws every caption at `size` and writes the `ffconcat` list that
    /// shows them at their times. Returns the list's path.
    pub fn render(&self, size: (u32, u32)) -> std::io::Result<PathBuf> {
        let dir = crate::util::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("cache")
            .join("captions");
        std::fs::create_dir_all(&dir)?;
        let list = dir.join(format!("{:016x}.ffconcat", self.key(size)));
        if list.exists() {
            return Ok(list);
        }

        let blank = Generated::Title(TitleSpec {
            text: String::new(),
            subtitle: String::new(),
            ..self.style.clone()
        })
        .render_to_file(size)?
        .0;
        let mut text = String::from("ffconcat version 1.0\n");
        let mut cursor = 0.0f64;
        let entry = |text: &mut String, path: &Path, duration: f64| {
            let _ = writeln!(
                text,
                "file '{}'\nduration {:.3}",
                path.to_string_lossy().replace('\'', "'\\''"),
                duration.max(0.001)
            );
        };
        for (cue, start, end) in self.shown() {
            if start - cursor > 1e-3 {
                entry(&mut text, &blank, start - cursor);
            }
            let image = Generated::Title(TitleSpec {
                text: cue.text.clone(),
                ..self.style.clone()
            })
            .render_to_file(size)?
            .0;
            entry(&mut text, &image, end - start);
            cursor = end;
        }
        // A long blank tail keeps the stream alive to the end of any sequence.
        entry(&mut text, &blank, 86_400.0);
        let _ = writeln!(
            text,
            "file '{}'",
            blank.to_string_lossy().replace('\'', "'\\''")
        );
        std::fs::write(&list, text)?;
        Ok(list)
    }
}

fn parse_time(text: &str) -> Option<f64> {
    // 00:01:02,500 (SRT) · 00:01:02.500 or 01:02.500 (WebVTT)
    let text = text.trim().replace(',', ".");
    let parts: Vec<&str> = text.split(':').collect();
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<f64>().ok()?,
            m.parse::<f64>().ok()?,
            s.parse::<f64>().ok()?,
        ),
        [m, s] => (0.0, m.parse::<f64>().ok()?, s.parse::<f64>().ok()?),
        _ => return None,
    };
    Some(h * 3600.0 + m * 60.0 + s)
}

/// Parses SRT or WebVTT text.
pub fn parse(text: &str) -> Vec<Caption> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut cues = Vec::new();
    for block in text.split("\n\n") {
        let mut lines = block.lines().filter(|l| !l.trim().is_empty()).peekable();
        // Skip cue numbers / identifiers and the WEBVTT header.
        while let Some(line) = lines.peek() {
            if line.contains("-->") {
                break;
            }
            lines.next();
        }
        let Some(timing) = lines.next() else {
            continue;
        };
        let Some((a, b)) = timing.split_once("-->") else {
            continue;
        };
        // WebVTT may add cue settings after the end time.
        let b = b.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (parse_time(a), parse_time(b)) else {
            continue;
        };
        let body: Vec<String> = lines.map(strip_tags).collect();
        if !body.is_empty() && end > start {
            cues.push(Caption {
                start,
                end,
                text: body.join("\n"),
            });
        }
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}

/// Removes simple markup such as `<i>` or `{\an8}`.
fn strip_tags(line: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in line.chars() {
        match c {
            '<' | '{' => depth += 1,
            '>' | '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

fn stamp(t: f64, separator: char) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{separator}{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}

pub fn to_srt(cues: &[Caption]) -> String {
    let mut out = String::new();
    for (i, cue) in cues.iter().enumerate() {
        let _ = write!(
            out,
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            stamp(cue.start, ','),
            stamp(cue.end, ','),
            cue.text.trim()
        );
    }
    out
}

pub fn to_vtt(cues: &[Caption]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        let _ = write!(
            out,
            "{} --> {}\n{}\n\n",
            stamp(cue.start, '.'),
            stamp(cue.end, '.'),
            cue.text.trim()
        );
    }
    out
}

impl Editor {
    /// The folder the caption dialogs open in: the project's, or else the
    /// projects or recordings folder.
    fn captions_dir(&self) -> Option<PathBuf> {
        let project = self
            .project_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        project
            .into_iter()
            .chain([Self::projects_dir(), crate::util::recordings_dir()])
            .find(|dir| dir.is_dir())
    }

    pub(super) fn import_captions(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Import captions")
            .add_filter("Captions", &["srt", "vtt"]);
        if let Some(dir) = self.captions_dir() {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        match std::fs::read(&path) {
            Ok(bytes) => {
                let cues = parse(&String::from_utf8_lossy(&bytes));
                if cues.is_empty() {
                    self.notice = Some("No captions were found in that file.".into());
                    return;
                }
                self.notice = Some(format!("Imported {} captions.", cues.len()));
                self.captions.cues = cues;
                self.captions.visible = true;
                self.dirty = true;
                self.frame_key = None;
            }
            Err(err) => self.notice = Some(format!("Could not read the captions: {err}")),
        }
    }

    fn export_captions(&mut self, vtt: bool) {
        let ext = if vtt { "vtt" } else { "srt" };
        let mut dialog = rfd::FileDialog::new()
            .set_title("Export captions")
            .add_filter(if vtt { "WebVTT" } else { "SubRip" }, &[ext])
            .set_file_name(format!("{}.{ext}", self.project_name()));
        if let Some(dir) = self.captions_dir() {
            dialog = dialog.set_directory(dir);
        }
        let Some(mut path) = dialog.save_file() else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(ext);
        }
        let text = if vtt {
            to_vtt(&self.captions.cues)
        } else {
            to_srt(&self.captions.cues)
        };
        self.notice = Some(match std::fs::write(&path, text) {
            Ok(()) => format!("Captions saved to {}", crate::gui::file_name(&path)),
            Err(err) => format!("Could not save the captions: {err}"),
        });
    }

    /// The `ffconcat` list to burn in, if it is up to date.
    pub(super) fn caption_overlay(&self) -> Option<PathBuf> {
        if !self.captions.visible || self.captions.is_empty() {
            return None;
        }
        let key = self.captions.key(self.project_size());
        self.caption_list
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, path)| path.clone())
    }

    /// Redraws the captions in the background when they changed.
    pub(super) fn update_captions(&mut self) {
        if let Some(rx) = &self.caption_job {
            match rx.try_recv() {
                Ok((key, Ok(path))) => {
                    self.caption_list = Some((key, path));
                    self.caption_job = None;
                    self.frame_key = None;
                }
                Ok((_, Err(err))) => {
                    self.notice = Some(format!("Could not draw the captions: {err}"));
                    self.caption_job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.caption_job = None,
            }
        }
        if !self.captions.visible || self.captions.is_empty() {
            return;
        }
        let size = self.project_size();
        let key = self.captions.key(size);
        if self.caption_list.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let track = self.captions.clone();
        let ctx = self.ctx.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.caption_job = Some(rx);
        let _ = std::thread::Builder::new()
            .name("scroder-captions".into())
            .spawn(move || {
                let _ = tx.send((key, track.render(size)));
                ctx.request_repaint();
            });
    }

    /// Renders the captions now (for exports), returning the list to burn in.
    pub(super) fn captions_for_export(&mut self) -> Option<PathBuf> {
        if !self.captions.visible || self.captions.is_empty() {
            return None;
        }
        let size = self.project_size();
        match self.captions.render(size) {
            Ok(path) => {
                self.caption_list = Some((self.captions.key(size), path.clone()));
                Some(path)
            }
            Err(err) => {
                self.notice = Some(format!("Could not draw the captions: {err}"));
                None
            }
        }
    }

    pub(super) fn captions_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let chip = super::inspector::chip;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            if chip(ui, "Import SRT / VTT…", false).clicked() {
                self.import_captions();
            }
            if chip(ui, "+ At Playhead", false).clicked() {
                let start = self.playhead;
                self.captions.cues.push(Caption {
                    start,
                    end: start + 3.0,
                    text: "New caption".into(),
                });
                self.captions.sort();
                self.dirty = true;
                self.frame_key = None;
            }
            if !self.captions.is_empty() {
                if chip(ui, "Export SRT", false).clicked() {
                    self.export_captions(false);
                }
                if chip(ui, "Export VTT", false).clicked() {
                    self.export_captions(true);
                }
                let visible = self.captions.visible;
                if chip(ui, "Burn In", visible)
                    .on_hover_text("Show the captions in the picture and the export")
                    .clicked()
                {
                    self.captions.visible = !visible;
                    self.dirty = true;
                    self.frame_key = None;
                }
            }
        });
        ui.add_space(6.0);
        if self.captions.is_empty() {
            ui.label(
                RichText::new(
                    "Import subtitles from an SRT or WebVTT file, or add captions at the playhead.",
                )
                .size(11.5)
                .color(p.muted_dim),
            );
            return;
        }

        // Style
        let mut style = self.captions.style.clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Size").size(11.0).color(p.muted));
            ui.add(
                egui::DragValue::new(&mut style.size)
                    .range(16.0..=160.0)
                    .suffix(" px"),
            );
            let boxed = style.background.is_some();
            if chip(ui, "Box", boxed).clicked() {
                style.background = (!boxed).then_some([0, 0, 0, 160]);
            }
            let top = style.placement == Placement::Top;
            if chip(ui, if top { "Top" } else { "Bottom" }, true)
                .on_hover_text("Switch caption position")
                .clicked()
            {
                style.placement = if top {
                    Placement::Bottom
                } else {
                    Placement::Top
                };
            }
        });
        if style != self.captions.style {
            self.captions.style = style;
            self.dirty = true;
            self.frame_key = None;
        }
        ui.add_space(6.0);

        let mut seek = None;
        let mut remove = None;
        let mut changed = false;
        let current = self
            .captions
            .cues
            .iter()
            .position(|c| self.playhead >= c.start && self.playhead < c.end);
        egui::ScrollArea::vertical()
            .id_salt("captions_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, cue) in self.captions.cues.iter_mut().enumerate() {
                    let active = current == Some(i);
                    egui::Frame::new()
                        .fill(if active { p.accent_tint } else { p.input_bg })
                        .stroke(Stroke::new(
                            1.0,
                            if active { p.accent } else { p.border_soft },
                        ))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(fmt_timecode(cue.start))
                                                .font(FontId::monospace(10.5))
                                                .color(p.timecode),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Go to caption")
                                    .clicked()
                                {
                                    seek = Some(cue.start);
                                }
                                let mut len = cue.end - cue.start;
                                changed |= ui
                                    .add(
                                        egui::DragValue::new(&mut len)
                                            .range(0.1..=60.0)
                                            .speed(0.02)
                                            .fixed_decimals(2)
                                            .suffix(" s"),
                                    )
                                    .on_hover_text("Duration")
                                    .changed();
                                cue.end = cue.start + len;
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(RichText::new("×").size(10.0))
                                                .frame(false),
                                        )
                                        .on_hover_text("Delete caption")
                                        .clicked()
                                    {
                                        remove = Some(i);
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(RichText::new("Now").size(10.5))
                                                .frame(false),
                                        )
                                        .on_hover_text("Start at the playhead")
                                        .clicked()
                                    {
                                        seek = None;
                                        let len = cue.end - cue.start;
                                        cue.start = f64::NAN;
                                        cue.end = len;
                                    }
                                });
                            });
                            changed |= ui
                                .add(
                                    egui::TextEdit::multiline(&mut cue.text)
                                        .desired_rows(1)
                                        .desired_width(f32::INFINITY),
                                )
                                .changed();
                        });
                    ui.add_space(3.0);
                }
            });
        // "Start at playhead" marks the cue with NaN to avoid borrowing self.
        let playhead = self.playhead;
        for cue in &mut self.captions.cues {
            if cue.start.is_nan() {
                let len = cue.end;
                cue.start = playhead;
                cue.end = playhead + len;
                changed = true;
            }
        }
        if let Some(t) = seek {
            self.seek(t);
        }
        if let Some(i) = remove {
            self.captions.cues.remove(i);
            changed = true;
        }
        if changed {
            self.captions.sort();
            self.dirty = true;
            self.frame_key = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "1\r\n00:00:01,000 --> 00:00:02,500\r\nHello <i>world</i>\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nSecond line\r\nwraps here\r\n";

    #[test]
    fn parses_srt_and_strips_markup() {
        let cues = parse(SRT);
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].start, cues[0].end), (1.0, 2.5));
        assert_eq!(cues[0].text, "Hello world");
        assert_eq!(cues[1].text, "Second line\nwraps here");
    }

    #[test]
    fn parses_webvtt_with_settings_and_short_times() {
        let vtt = "WEBVTT\n\nintro\n00:01.000 --> 00:02.000 align:start\n{\\an8}Hi\n\n00:00:05.250 --> 00:00:06.000\nBye\n";
        let cues = parse(vtt);
        assert_eq!(cues.len(), 2);
        assert_eq!(
            (cues[0].start, cues[0].end, cues[0].text.as_str()),
            (1.0, 2.0, "Hi")
        );
        assert_eq!(cues[1].start, 5.25);
    }

    #[test]
    fn srt_and_vtt_round_trip() {
        let cues = parse(SRT);
        assert_eq!(parse(&to_srt(&cues)), cues);
        assert_eq!(parse(&to_vtt(&cues)), cues);
        assert!(to_srt(&cues).starts_with("1\n00:00:01,000 --> 00:00:02,500\nHello world\n"));
        assert!(to_vtt(&cues).starts_with("WEBVTT\n\n00:00:01.000 --> 00:00:02.500\n"));
    }

    #[test]
    fn a_cue_hidden_behind_another_does_not_delay_the_rest() {
        let cue = |start, end, text: &str| Caption {
            start,
            end,
            text: text.into(),
        };
        let track = CaptionTrack {
            cues: vec![
                cue(1.0, 2.5, "First"),
                cue(1.25, 4.25, "Overlaps it"),
                cue(3.0, 4.0, "Hidden"),
                cue(5.0, 5.0, "Empty"),
                cue(8.0, 9.0, "Later"),
            ],
            ..Default::default()
        };
        let shown: Vec<(&str, f64, f64)> = track
            .shown()
            .into_iter()
            .map(|(cue, start, end)| (cue.text.as_str(), start, end))
            .collect();
        assert_eq!(
            shown,
            [
                ("First", 1.0, 2.5),
                ("Overlaps it", 2.5, 4.25),
                ("Later", 8.0, 9.0)
            ]
        );
    }

    /// Burns captions into frames with FFmpeg and checks where they show.
    #[test]
    #[ignore = "needs ffmpeg"]
    fn burns_in_captions_with_ffmpeg() {
        use crate::editor::fx::{AudioFx, VideoFx};
        use crate::editor::render::{build, RenderClip, Request, Timeline};
        use std::process::Command;
        let ffmpeg = crate::tools::ffmpeg().expect("ffmpeg");
        let dir = std::env::temp_dir().join(format!("scroder-captions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let blue = dir.join("blue.mp4");
        assert!(Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=320x180:r=30:d=4",
                "-pix_fmt",
                "yuv420p"
            ])
            .arg(&blue)
            .status()
            .unwrap()
            .success());
        let track = CaptionTrack {
            cues: vec![Caption {
                start: 1.0,
                end: 2.0,
                text: "HELLO".into(),
            }],
            visible: true,
            style: TitleSpec {
                background: Some([255, 255, 255, 255]),
                color: [255, 255, 255, 255],
                placement: Placement::Bottom,
                shadow: false,
                ..TitleSpec::default()
            },
        };
        let list = track.render((320, 180)).unwrap();
        let tl = Timeline {
            clips: vec![RenderClip {
                path: blue,
                is_image: false,
                source_size: (320, 180),
                source_duration: 4.0,
                has_audio: false,
                start: 0.0,
                end: 4.0,
                speed: 1.0,
                timeline_start: 0.0,
                v_track: 0,
                video: true,
                audio: false,
                volume: 1.0,
                vfx: VideoFx::default(),
                afx: AudioFx::default(),
                transition_in: None,
                transition_out: None,
                screen: None,
            }],
            size: (320, 180),
            fps: 30,
            fill: false,
            captions: Some(list),
        };
        let pixel = |t: f64| -> [u8; 3] {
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
            // Inside the caption box, near the bottom center.
            let (x, y) = (160usize, 150usize);
            let i = (y * 320 + x) * 3;
            [out.stdout[i], out.stdout[i + 1], out.stdout[i + 2]]
        };
        let white = |c: [u8; 3]| c.iter().all(|v| *v > 200);
        assert!(!white(pixel(0.5)), "no caption before its start");
        assert!(white(pixel(1.5)), "caption box during the cue");
        assert!(!white(pixel(2.5)), "no caption after its end");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renders_one_concat_list_with_gaps() {
        let track = CaptionTrack {
            cues: parse(SRT),
            ..CaptionTrack::default()
        };
        let list = track.render((320, 180)).unwrap();
        let text = std::fs::read_to_string(&list).unwrap();
        let durations: Vec<&str> = text.lines().filter(|l| l.starts_with("duration")).collect();
        // gap 1.0, cue 1.5, gap 0.5, cue 1.0, tail
        assert_eq!(
            &durations[..4],
            [
                "duration 1.000",
                "duration 1.500",
                "duration 0.500",
                "duration 1.000"
            ]
        );
        assert!(text
            .lines()
            .filter(|l| l.starts_with("file"))
            .all(|l| l.ends_with(".png'")));
    }
}
