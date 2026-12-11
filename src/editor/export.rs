//! Rendering the timeline to a file with FFmpeg.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context as _, Result};

use super::render::{self, Request, Timeline};
use crate::media::Codec;
use crate::tools;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportQuality {
    Master,
    High,
    Balanced,
    Small,
}

impl ExportQuality {
    pub const ALL: [ExportQuality; 4] = [
        ExportQuality::Master,
        ExportQuality::High,
        ExportQuality::Balanced,
        ExportQuality::Small,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ExportQuality::Master => "Master (Max)",
            ExportQuality::High => "High",
            ExportQuality::Balanced => "Balanced",
            ExportQuality::Small => "Small file",
        }
    }

    fn crf(self) -> u8 {
        match self {
            ExportQuality::Master => 14,
            ExportQuality::High => 17,
            ExportQuality::Balanced => 21,
            ExportQuality::Small => 26,
        }
    }

    fn bpp(self) -> f64 {
        match self {
            ExportQuality::Master => 0.45,
            ExportQuality::High => 0.28,
            ExportQuality::Balanced => 0.15,
            ExportQuality::Small => 0.08,
        }
    }

    fn audio_kbps(self) -> &'static str {
        match self {
            ExportQuality::Master | ExportQuality::High => "320k",
            ExportQuality::Balanced | ExportQuality::Small => "192k",
        }
    }

    fn vp9_crf(self) -> u8 {
        match self {
            ExportQuality::Master => 18,
            ExportQuality::High => 24,
            ExportQuality::Balanced => 31,
            ExportQuality::Small => 38,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleMode {
    Fit,
    Fill,
}

impl ScaleMode {
    pub const ALL: [ScaleMode; 2] = [ScaleMode::Fit, ScaleMode::Fill];

    pub fn label(self) -> &'static str {
        match self {
            ScaleMode::Fit => "Fit (Letterbox)",
            ScaleMode::Fill => "Fill (Crop)",
        }
    }
}

/// Output file formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    /// H.264 + AAC in MP4: plays everywhere.
    H264,
    /// HEVC + AAC in MP4: smaller files.
    Hevc,
    /// Apple ProRes 422 HQ + PCM in MOV: for further editing.
    ProRes,
    /// VP9 + Opus in WebM: for the web.
    WebM,
    /// Animated GIF (no sound).
    Gif,
    Mp3,
    Wav,
    /// AAC audio in M4A.
    M4a,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 8] = [
        ExportFormat::H264,
        ExportFormat::Hevc,
        ExportFormat::ProRes,
        ExportFormat::WebM,
        ExportFormat::Gif,
        ExportFormat::Mp3,
        ExportFormat::Wav,
        ExportFormat::M4a,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::H264 => "MP4 · H.264",
            ExportFormat::Hevc => "MP4 · HEVC (H.265)",
            ExportFormat::ProRes => "MOV · Apple ProRes 422 HQ",
            ExportFormat::WebM => "WebM · VP9",
            ExportFormat::Gif => "Animated GIF",
            ExportFormat::Mp3 => "MP3 audio",
            ExportFormat::Wav => "WAV audio (lossless)",
            ExportFormat::M4a => "M4A audio (AAC)",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            ExportFormat::H264 => "H.264 · MP4 · AAC",
            ExportFormat::Hevc => "HEVC · MP4 · AAC",
            ExportFormat::ProRes => "ProRes 422 HQ · MOV · PCM",
            ExportFormat::WebM => "VP9 · WebM · Opus",
            ExportFormat::Gif => "GIF",
            ExportFormat::Mp3 => "MP3",
            ExportFormat::Wav => "WAV · PCM",
            ExportFormat::M4a => "AAC · M4A",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::H264 | ExportFormat::Hevc => "mp4",
            ExportFormat::ProRes => "mov",
            ExportFormat::WebM => "webm",
            ExportFormat::Gif => "gif",
            ExportFormat::Mp3 => "mp3",
            ExportFormat::Wav => "wav",
            ExportFormat::M4a => "m4a",
        }
    }

    pub fn has_video(self) -> bool {
        !matches!(
            self,
            ExportFormat::Mp3 | ExportFormat::Wav | ExportFormat::M4a
        )
    }

    pub fn has_audio(self) -> bool {
        self != ExportFormat::Gif
    }

    /// Picks the encoders for this format from what FFmpeg offers.
    fn encoders(
        self,
        available: &[String],
    ) -> Option<(Option<&'static str>, Option<&'static str>)> {
        let has = |name: &str| available.iter().any(|a| a == name);
        let pick = |names: &[&'static str]| names.iter().copied().find(|n| has(n));
        Some(match self {
            ExportFormat::H264 => (
                Some(tools::pick_encoder(Codec::H264, available)?),
                Some("aac"),
            ),
            ExportFormat::Hevc => (
                Some(tools::pick_encoder(Codec::Hevc, available)?),
                Some("aac"),
            ),
            ExportFormat::ProRes => (
                Some(pick(&["prores_ks", "prores_videotoolbox", "prores"])?),
                Some("pcm_s16le"),
            ),
            ExportFormat::WebM => (
                Some(pick(&["libvpx-vp9"])?),
                Some(pick(&["libopus", "libvorbis"])?),
            ),
            ExportFormat::Gif => (Some(pick(&["gif"])?), None),
            ExportFormat::Mp3 => (None, Some(pick(&["libmp3lame"])?)),
            ExportFormat::Wav => (None, Some("pcm_s16le")),
            ExportFormat::M4a => (None, Some(pick(&["aac_at", "aac"])?)),
        })
    }

    /// Formats the FFmpeg in use can write.
    pub fn available() -> Vec<ExportFormat> {
        let Some(ffmpeg) = tools::ffmpeg() else {
            return Vec::new();
        };
        let available = tools::all_encoders(&ffmpeg);
        Self::ALL
            .into_iter()
            .filter(|f| f.encoders(&available).is_some())
            .collect()
    }
}

/// Everything needed to render the sequence to a file.
pub struct ExportJob {
    pub timeline: Timeline,
    /// Timeline range to export, seconds.
    pub range: (f64, f64),
    pub width: u32,
    pub height: u32,
    pub format: ExportFormat,
    pub quality: ExportQuality,
    pub output: PathBuf,
}

impl ExportJob {
    pub fn duration(&self) -> f64 {
        (self.range.1 - self.range.0).max(0.0)
    }

    fn graph(&self) -> render::Graph {
        let mut graph = render::build(
            &self.timeline,
            Request {
                start: self.range.0,
                end: self.range.1,
                canvas: (self.width, self.height),
                video: self.format.has_video(),
                audio: self.format.has_audio(),
            },
        );
        if self.format == ExportFormat::Gif {
            // Optimal 256-color palette per export.
            let fps = self.timeline.fps.min(20);
            graph.filter.push_str(&format!(
                ";[vout]fps={fps},split[g0][g1];[g0]palettegen=stats_mode=diff[gpal];\
                 [g1][gpal]paletteuse=dither=bayer:bayer_scale=4[gif]"
            ));
            graph.video = Some("gif".into());
        }
        graph
    }

    pub fn args(&self, video_encoder: Option<&str>, audio_encoder: Option<&str>) -> Vec<String> {
        let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let graph = self.graph();
        let with_audio = graph.audio.is_some();
        args.extend(graph.args());
        let fps = self.timeline.fps;
        if let Some(encoder) = video_encoder {
            match self.format {
                ExportFormat::H264 | ExportFormat::Hevc => {
                    let bitrate =
                        (self.width as f64 * self.height as f64 * fps as f64 * self.quality.bpp())
                            .clamp(1_500_000.0, 240_000_000.0) as u32;
                    args.extend(tools::encoder_args(
                        encoder,
                        bitrate,
                        fps,
                        Some(self.quality.crf()),
                    ));
                    args.extend(["-pix_fmt".into(), "yuv420p".into()]);
                    if self.format == ExportFormat::Hevc {
                        // Lets Apple players recognise the stream.
                        args.extend(["-tag:v".into(), "hvc1".into()]);
                    }
                }
                ExportFormat::ProRes => {
                    args.extend(["-c:v".into(), encoder.into()]);
                    if encoder == "prores_ks" {
                        args.extend([
                            "-profile:v".into(),
                            "3".into(),
                            "-vendor".into(),
                            "apl0".into(),
                        ]);
                    }
                    args.extend(["-pix_fmt".into(), "yuv422p10le".into()]);
                }
                ExportFormat::WebM => args.extend(
                    [
                        "-c:v",
                        encoder,
                        "-b:v",
                        "0",
                        "-crf",
                        &self.quality.vp9_crf().to_string(),
                        "-row-mt",
                        "1",
                        "-deadline",
                        "good",
                        "-cpu-used",
                        "2",
                        "-pix_fmt",
                        "yuv420p",
                    ]
                    .iter()
                    .map(|s| s.to_string()),
                ),
                ExportFormat::Gif => {
                    args.extend(["-c:v".into(), "gif".into(), "-loop".into(), "0".into()])
                }
                ExportFormat::Mp3 | ExportFormat::Wav | ExportFormat::M4a => {}
            }
        }
        if let (true, Some(encoder)) = (with_audio, audio_encoder) {
            args.extend(["-c:a".into(), encoder.into()]);
            match encoder {
                "aac" | "aac_at" => args.extend(["-b:a".into(), self.quality.audio_kbps().into()]),
                "libmp3lame" => args.extend(["-b:a".into(), self.quality.audio_kbps().into()]),
                "libopus" | "libvorbis" => args.extend(["-b:a".into(), "160k".into()]),
                _ => {}
            }
            args.extend(["-ar".into(), "48000".into()]);
        }
        if matches!(
            self.format,
            ExportFormat::H264 | ExportFormat::Hevc | ExportFormat::ProRes | ExportFormat::M4a
        ) {
            args.extend(["-movflags".into(), "+faststart".into()]);
        }
        args.extend(
            ["-progress", "pipe:1", "-nostats"]
                .iter()
                .map(|s| s.to_string()),
        );
        args.push(self.output.to_string_lossy().to_string());
        args
    }
}

pub struct ExportHandle {
    pub progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    pub done: Receiver<Result<PathBuf, String>>,
    pub output: PathBuf,
    pub started: std::time::Instant,
}

impl ExportHandle {
    /// Progress in 0..=1.
    pub fn fraction(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }

    /// Estimated seconds left, once there is enough progress to tell.
    pub fn remaining(&self) -> Option<f64> {
        let fraction = self.fraction() as f64;
        (fraction > 0.03)
            .then(|| self.started.elapsed().as_secs_f64() * (1.0 - fraction) / fraction)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub fn start(job: ExportJob, ctx: egui::Context) -> Result<ExportHandle> {
    if job.timeline.clips.is_empty() || job.duration() <= 0.0 {
        bail!("there is nothing to export in this range");
    }
    let ffmpeg = tools::ffmpeg().ok_or_else(|| anyhow!("FFmpeg was not found"))?;
    let (video_encoder, audio_encoder) = job
        .format
        .encoders(&tools::all_encoders(&ffmpeg))
        .ok_or_else(|| anyhow!("this FFmpeg build cannot write {}", job.format.label()))?;
    if let Some(dir) = job.output.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }

    let progress = Arc::new(AtomicU32::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, done) = mpsc::channel();
    let output = job.output.clone();
    let total = job.duration().max(0.01);
    let args = job.args(video_encoder, audio_encoder);

    let mut child = tools::command(&ffmpeg)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to start ffmpeg")?;

    let thread_progress = progress.clone();
    let thread_cancel = cancel.clone();
    let thread_output = output.clone();
    std::thread::Builder::new()
        .name("scroder-export".into())
        .spawn(move || {
            let stderr = child.stderr.take();
            let errors = std::thread::spawn(move || {
                let mut text = String::new();
                if let Some(stderr) = stderr {
                    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                        text.push_str(&line);
                        text.push('\n');
                    }
                }
                text
            });

            if let Some(stdout) = child.stdout.take() {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if thread_cancel.load(Ordering::Relaxed) {
                        let _ = child.kill();
                        break;
                    }
                    if let Some(us) = line.strip_prefix("out_time_us=") {
                        if let Ok(us) = us.trim().parse::<f64>() {
                            let fraction = (us / 1_000_000.0 / total).clamp(0.0, 1.0);
                            thread_progress.store((fraction * 1000.0) as u32, Ordering::Relaxed);
                            ctx.request_repaint();
                        }
                    }
                }
            }
            let status = child.wait();
            let errors = errors.join().unwrap_or_default();
            let result = if thread_cancel.load(Ordering::Relaxed) {
                let _ = std::fs::remove_file(&thread_output);
                Err("Export cancelled.".to_string())
            } else {
                match status {
                    Ok(status) if status.success() && thread_output.exists() => {
                        thread_progress.store(1000, Ordering::Relaxed);
                        Ok(thread_output)
                    }
                    _ => {
                        let tail: Vec<&str> = errors.lines().rev().take(3).collect();
                        let tail: Vec<&str> = tail.into_iter().rev().collect();
                        Err(format!("Export failed: {}", tail.join(" ").trim()))
                    }
                }
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        })
        .context("failed to start the export thread")?;

    Ok(ExportHandle {
        progress,
        cancel,
        done,
        output,
        started: std::time::Instant::now(),
    })
}

/// Writes one frame of the sequence at `t` as a PNG at full resolution.
pub fn export_frame(timeline: &Timeline, t: f64, size: (u32, u32), output: &Path) -> Result<()> {
    let ffmpeg = tools::ffmpeg().ok_or_else(|| anyhow!("FFmpeg was not found"))?;
    let frame = 1.0 / timeline.fps.max(1) as f64;
    let graph = render::build(
        timeline,
        Request {
            start: t,
            end: t + frame,
            canvas: size,
            video: true,
            audio: false,
        },
    );
    let out = tools::command(&ffmpeg)
        .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
        .args(graph.args())
        .args(["-frames:v", "1", "-update", "1"])
        .arg(output)
        .output()
        .context("failed to run ffmpeg")?;
    if !out.status.success() || !output.exists() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

pub fn default_output(first_source: &Path, format: ExportFormat) -> PathBuf {
    let stem = first_source
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "video".into());
    crate::util::recordings_dir().join(format!("{stem}_edited.{}", format.extension()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::fx::{AudioFx, VideoFx};
    use crate::editor::render::RenderClip;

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

    fn job(format: ExportFormat) -> ExportJob {
        let timeline = Timeline {
            clips: vec![
                clip("a.mp4", 1.0, 3.5, 0.0, 0),
                clip("b.mp4", 0.0, 2.0, 2.5, 1),
            ],
            size: (1280, 720),
            fps: 30,
            fill: false,
            captions: None,
        };
        ExportJob {
            range: (0.0, timeline.duration()),
            timeline,
            width: 1280,
            height: 720,
            format,
            quality: ExportQuality::Balanced,
            output: format!("out.{}", format.extension()).into(),
        }
    }

    #[test]
    fn h264_uses_crf_and_maps_both_streams() {
        let args = job(ExportFormat::H264).args(Some("libx264"), Some("aac"));
        assert!(args.windows(2).any(|w| w[0] == "-crf" && w[1] == "21"));
        assert!(args.windows(2).any(|w| w == ["-map", "[vout]"]));
        assert!(args.windows(2).any(|w| w == ["-map", "[aout]"]));
        assert_eq!(args.last().map(String::as_str), Some("out.mp4"));
    }

    #[test]
    fn audio_formats_skip_video() {
        let args = job(ExportFormat::Mp3).args(None, Some("libmp3lame"));
        assert!(!args.iter().any(|a| a == "[vout]"));
        assert!(args.windows(2).any(|w| w == ["-c:a", "libmp3lame"]));
    }

    #[test]
    fn gif_builds_a_palette_and_has_no_audio() {
        let args = job(ExportFormat::Gif).args(Some("gif"), None);
        let graph = args.iter().find(|a| a.contains("palettegen")).unwrap();
        assert!(graph.contains("paletteuse"));
        assert!(args.windows(2).any(|w| w == ["-map", "[gif]"]));
        assert!(!args.iter().any(|a| a == "[aout]"));
    }

    /// Exports a small sequence in every format this FFmpeg supports and
    /// probes the results. Needs FFmpeg on PATH (or SCRODER_FFMPEG).
    #[test]
    #[ignore = "needs ffmpeg"]
    fn exports_every_available_format() {
        use std::process::Command;
        let ffmpeg = tools::ffmpeg().expect("ffmpeg");
        let dir = std::env::temp_dir().join(format!("scroder-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mp4");
        assert!(Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x180:r=30:d=3"
            ])
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=f=440:d=3",
                "-shortest",
                "-pix_fmt",
                "yuv420p"
            ])
            .arg(&src)
            .status()
            .unwrap()
            .success());
        let mut a = clip("", 0.0, 1.5, 0.0, 0);
        a.path = src.clone();
        a.source_size = (320, 180);
        a.source_duration = 3.0;
        let mut b = a.clone();
        b.start = 1.5;
        b.end = 3.0;
        b.timeline_start = 1.5;
        b.transition_in = Some(crate::editor::fx::Transition::new(
            crate::editor::fx::TransitionKind::CrossDissolve,
        ));
        b.afx.enhance_voice();
        let timeline = Timeline {
            clips: vec![a, b],
            size: (320, 180),
            fps: 30,
            fill: false,
            captions: None,
        };
        let formats = ExportFormat::available();
        assert!(formats.contains(&ExportFormat::H264));
        for format in formats {
            let output = dir.join(format!("out.{}", format.extension()));
            let job = ExportJob {
                range: (0.0, timeline.duration()),
                timeline: timeline.clone(),
                width: 320,
                height: 180,
                format,
                quality: ExportQuality::Small,
                output: output.clone(),
            };
            let handle = start(job, egui::Context::default()).unwrap();
            let result = handle.done.recv().unwrap();
            assert!(result.is_ok(), "{format:?}: {result:?}");
            let info = crate::editor::media::probe_any(&output);
            assert!(
                info.is_some_and(|d| (d - 3.0).abs() < 0.25),
                "{format:?}: duration {info:?}"
            );
        }
        let frame = dir.join("frame.png");
        export_frame(&timeline, 1.5, (320, 180), &frame).unwrap();
        assert!(frame.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prores_writes_hq_profile() {
        let args = job(ExportFormat::ProRes).args(Some("prores_ks"), Some("pcm_s16le"));
        assert!(args.windows(2).any(|w| w == ["-profile:v", "3"]));
        assert!(args.windows(2).any(|w| w == ["-pix_fmt", "yuv422p10le"]));
    }
}
