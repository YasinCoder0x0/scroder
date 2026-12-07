//! Interface snapshots for development.
//!
//! In debug builds, `SCRODER_UI_SNAPSHOT=<file.png>` saves a screenshot of
//! the window once it has settled (after `SCRODER_UI_SNAPSHOT_DELAY`
//! milliseconds, 4000 by default) and then quits. Useful for checking layout
//! changes and for documentation images.
//!
//! `SCRODER_UI_SNAPSHOT_EDITOR` sets up the editor first, e.g.
//! `select=2;playhead=1.5;tab=effects;play` (clip numbers start at 1).

use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct Snapshot {
    path: PathBuf,
    delay: Duration,
    started: Instant,
    requested: bool,
}

impl Snapshot {
    pub fn from_env() -> Option<Self> {
        if !cfg!(debug_assertions) {
            return None;
        }
        let path = PathBuf::from(std::env::var_os("SCRODER_UI_SNAPSHOT")?);
        let delay = std::env::var("SCRODER_UI_SNAPSHOT_DELAY")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(4000);
        Some(Self {
            path,
            delay: Duration::from_millis(delay),
            started: Instant::now(),
            requested: false,
        })
    }

    /// Call once per frame.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if self.requested || self.started.elapsed() < self.delay {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        self.requested = true;
        let path = self.path.clone();
        let close = ctx.clone();
        ctx.request_screenshot(move |image| {
            let [w, h] = image.size;
            let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
            match crate::util::write_png(&path, w as u32, h as u32, &rgba) {
                Ok(()) => eprintln!("snapshot saved to {}", path.display()),
                Err(err) => eprintln!("snapshot failed: {err}"),
            }
            close.send_viewport_cmd(egui::ViewportCommand::Close);
            close.request_repaint();
        });
    }
}

/// Editor state requested by `SCRODER_UI_SNAPSHOT_EDITOR` (debug builds).
#[derive(Debug, Default)]
pub struct EditorSetup {
    pub select: Option<usize>,
    pub playhead: Option<f64>,
    pub tab: Option<String>,
    pub play: bool,
}

pub fn editor_setup() -> Option<EditorSetup> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let text = std::env::var("SCRODER_UI_SNAPSHOT_EDITOR").ok()?;
    let mut setup = EditorSetup::default();
    for part in text.split(';') {
        match part.split_once('=') {
            Some(("select", v)) => setup.select = v.trim().parse().ok(),
            Some(("playhead", v)) => setup.playhead = v.trim().parse().ok(),
            Some(("tab", v)) => setup.tab = Some(v.trim().to_string()),
            None if part.trim() == "play" => setup.play = true,
            _ => {}
        }
    }
    Some(setup)
}
