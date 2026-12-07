//! Preview playback.
//!
//! Every preview runs the same render graph as the export (see `render`):
//!
//! * `FrameWorker` renders single frames while scrubbing (newest request wins).
//! * `VideoStream` renders the sequence continuously while playing.
//! * `AudioPreview` plays the mixed sound: through FFmpeg's PulseAudio
//!   (Linux) or AudioToolbox (macOS) output, WASAPI on Windows, or `ffplay`.

use std::io::Read;
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::OnceLock;
use std::thread::JoinHandle;

use egui::ColorImage;

use super::render::Graph;
use crate::tools;

pub const PREVIEW_FPS: f64 = 30.0;

fn base_args() -> Vec<String> {
    ["-hide_banner", "-nostdin", "-loglevel", "error"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

pub struct FrameRequest {
    pub graph: Graph,
    pub size: (u32, u32),
    pub generation: u64,
}

pub struct FrameWorker {
    tx: Sender<FrameRequest>,
    rx: Receiver<(u64, ColorImage)>,
    _join: JoinHandle<()>,
}

/// Renders the first frame of `graph` at `size` (RGBA).
pub fn render_frame(graph: &Graph, size: (u32, u32)) -> Option<ColorImage> {
    let ffmpeg = tools::ffmpeg()?;
    let (w, h) = size;
    let out = tools::command(ffmpeg)
        .args(base_args())
        .args(graph.args())
        .args([
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let len = (w * h * 4) as usize;
    (out.stdout.len() >= len)
        .then(|| ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &out.stdout[..len]))
}

impl FrameWorker {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, requests) = mpsc::channel::<FrameRequest>();
        let (done_tx, rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("scroder-preview".into())
            .spawn(move || {
                while let Ok(mut request) = requests.recv() {
                    // Skip to the newest request.
                    while let Ok(newer) = requests.try_recv() {
                        request = newer;
                    }
                    if let Some(image) = render_frame(&request.graph, request.size) {
                        if done_tx.send((request.generation, image)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                }
            })
            .expect("failed to start the preview thread");
        Self {
            tx,
            rx,
            _join: join,
        }
    }

    pub fn request(&self, request: FrameRequest) {
        let _ = self.tx.send(request);
    }

    pub fn poll(&self) -> Option<(u64, ColorImage)> {
        let mut latest = None;
        while let Ok(frame) = self.rx.try_recv() {
            latest = Some(frame);
        }
        latest
    }
}

/// Continuous rendering of the sequence from `start` (timeline seconds) at
/// `PREVIEW_FPS`.
pub struct VideoStream {
    child: Child,
    rx: Receiver<ColorImage>,
    pub start: f64,
    pub end: f64,
    pub frames_taken: u64,
    pub ended: bool,
    reader: Option<JoinHandle<()>>,
}

impl VideoStream {
    pub fn start(graph: &Graph, start: f64, size: (u32, u32), ctx: egui::Context) -> Option<Self> {
        let ffmpeg = tools::ffmpeg()?;
        let (w, h) = size;
        let mut child = tools::command(ffmpeg)
            .args(base_args())
            .args(graph.args())
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdout = child.stdout.take()?;
        let (tx, rx): (SyncSender<ColorImage>, Receiver<ColorImage>) = mpsc::sync_channel(8);
        let reader = std::thread::spawn(move || {
            let len = (w * h * 4) as usize;
            loop {
                let mut frame = vec![0u8; len];
                if stdout.read_exact(&mut frame).is_err() {
                    break;
                }
                let image = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &frame);
                if tx.send(image).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Some(Self {
            child,
            rx,
            start,
            end: start + graph.duration,
            frames_taken: 0,
            ended: false,
            reader: Some(reader),
        })
    }

    /// Returns the newest frame due at timeline time `t`, if any.
    pub fn frame_for(&mut self, t: f64) -> Option<ColorImage> {
        let due = ((t - self.start) * PREVIEW_FPS).floor().max(0.0) as u64 + 1;
        let mut latest = None;
        while self.frames_taken < due {
            match self.rx.try_recv() {
                Ok(frame) => {
                    self.frames_taken += 1;
                    latest = Some(frame);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.ended = true;
                    break;
                }
            }
        }
        latest
    }

    /// Whether the first frame has been rendered (playback can start).
    pub fn first_frame(&mut self) -> Option<ColorImage> {
        if self.frames_taken > 0 {
            return None;
        }
        match self.rx.try_recv() {
            Ok(frame) => {
                self.frames_taken = 1;
                Some(frame)
            }
            Err(TryRecvError::Disconnected) => {
                self.ended = true;
                None
            }
            Err(TryRecvError::Empty) => None,
        }
    }
}

impl Drop for VideoStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Unblock the reader if it is waiting on a full channel.
        while self.rx.try_recv().is_ok() {}
        if let Some(reader) = self.reader.take() {
            drop(std::mem::replace(&mut self.rx, mpsc::sync_channel(1).1));
            let _ = reader.join();
        }
    }
}

/// How sound reaches the speakers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(windows, allow(dead_code))]
enum Sink {
    /// FFmpeg's own output device (`-f pulse` / `-f audiotoolbox`).
    Device(&'static str),
    /// Raw samples written to WASAPI by Scroder.
    #[cfg(windows)]
    Wasapi,
    /// Piped into `ffplay`.
    Ffplay,
}

fn sink() -> Option<Sink> {
    static SINK: OnceLock<Option<Sink>> = OnceLock::new();
    *SINK.get_or_init(detect_sink)
}

#[cfg(windows)]
fn detect_sink() -> Option<Sink> {
    Some(Sink::Wasapi)
}

#[cfg(not(windows))]
fn detect_sink() -> Option<Sink> {
    let device = if cfg!(target_os = "macos") {
        "audiotoolbox"
    } else {
        "pulse"
    };
    let has_device = tools::ffmpeg().is_some_and(|ffmpeg| {
        tools::command(&ffmpeg)
            .args(["-hide_banner", "-devices"])
            .output()
            .map(|out| {
                String::from_utf8_lossy(&out.stdout).lines().any(|line| {
                    let mut parts = line.split_whitespace();
                    matches!(parts.next(), Some(flags) if flags.contains('E'))
                        && parts.next() == Some(device)
                })
            })
            .unwrap_or(false)
    });
    if has_device {
        Some(Sink::Device(device))
    } else if tools::ffplay().is_some() {
        Some(Sink::Ffplay)
    } else {
        None
    }
}

pub struct AudioPreview {
    children: Vec<Child>,
    #[cfg(windows)]
    stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(windows)]
    thread: Option<JoinHandle<()>>,
}

impl AudioPreview {
    pub fn available() -> bool {
        sink().is_some()
    }

    /// Plays the sound of `graph` (which must have an audio output only).
    pub fn start(graph: &Graph) -> Option<Self> {
        let ffmpeg = tools::ffmpeg()?;
        let mut command = tools::command(&ffmpeg);
        command.args(base_args()).args(graph.args());
        match sink()? {
            Sink::Device(device) => {
                command.args(["-f", device]);
                if device == "pulse" {
                    command.args(["-stream_name", "Scroder preview", "-buffer_duration", "60"]);
                }
                let child = command
                    .arg(if device == "pulse" { "Scroder" } else { "-" })
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()?;
                Some(Self::from_children(vec![child]))
            }
            Sink::Ffplay => {
                let mut producer = command
                    .args(["-c:a", "pcm_f32le", "-f", "nut", "pipe:1"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()?;
                let pipe = producer.stdout.take()?;
                let player = tools::command(tools::ffplay()?)
                    .args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-i", "pipe:0"])
                    .stdin(Stdio::from(pipe))
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                match player {
                    Ok(player) => Some(Self::from_children(vec![producer, player])),
                    Err(_) => {
                        let _ = producer.kill();
                        let _ = producer.wait();
                        None
                    }
                }
            }
            #[cfg(windows)]
            Sink::Wasapi => wasapi_sink::start(command),
        }
    }

    fn from_children(children: Vec<Child>) -> Self {
        Self {
            children,
            #[cfg(windows)]
            stop: None,
            #[cfg(windows)]
            thread: None,
        }
    }
}

impl Drop for AudioPreview {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(stop) = &self.stop {
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        #[cfg(windows)]
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(windows)]
mod wasapi_sink {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use wasapi::{initialize_mta, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

    use super::AudioPreview;

    const RATE: usize = 48_000;
    const CHANNELS: usize = 2;
    const FRAME_BYTES: usize = 4 * CHANNELS;

    /// Streams the graph's sound as 32-bit float samples into the default
    /// output device.
    pub fn start(mut command: Command) -> Option<AudioPreview> {
        let mut child = command
            .args(["-f", "f32le", "-ar", "48000", "-ac", "2", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdout = child.stdout.take()?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::Builder::new()
            .name("scroder-audio-preview".into())
            .spawn(move || {
                let _ = play(&mut stdout, &thread_stop);
            })
            .ok()?;
        Some(AudioPreview {
            children: vec![child],
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    fn play(input: &mut impl Read, stop: &AtomicBool) -> Result<(), Box<dyn std::error::Error>> {
        let _ = initialize_mta();
        let device = DeviceEnumerator::new()?.get_default_device(Direction::Render)?;
        let mut client = device.get_iaudioclient()?;
        let format = WaveFormat::new(32, 32, SampleType::Float, RATE, CHANNELS, None);
        let mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: 1_000_000,
        };
        client.initialize_client(&format, Direction::Render, mode, None)?;
        let event = client.set_get_eventhandle()?;
        let render = client.get_audiorenderclient()?;
        let mut pending: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; FRAME_BYTES * 1024];
        let mut started = false;
        let mut eof = false;
        while !stop.load(Ordering::Relaxed) {
            let space = client.get_available_space_in_frames()? as usize;
            while !eof && pending.len() < space * FRAME_BYTES {
                match input.read(&mut chunk) {
                    Ok(0) | Err(_) => eof = true,
                    Ok(n) => pending.extend_from_slice(&chunk[..n]),
                }
            }
            let frames = (pending.len() / FRAME_BYTES).min(space);
            if frames > 0 {
                render.write_to_device(&pending[..frames * FRAME_BYTES], None)?;
                pending.drain(..frames * FRAME_BYTES);
            }
            if !started {
                client.start_stream()?;
                started = true;
            }
            if eof && pending.len() < FRAME_BYTES {
                break;
            }
            if event.wait_for_event(1000).is_err() {
                break;
            }
        }
        let _ = client.stop_stream();
        Ok(())
    }
}
