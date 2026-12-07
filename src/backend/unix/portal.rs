//! xdg-desktop-portal integration (Linux): ScreenCast sessions for Wayland
//! recording and Screenshot.
//!
//! A ScreenCast session lives on its own worker thread. Every recording
//! segment asks the worker for a fresh PipeWire remote and hands it to a
//! GStreamer `pipewiresrc` pipeline process, whose y4m output is piped into
//! ffmpeg. The pipeline runs in `gst-launch-1.0` when the GStreamer tools are
//! installed, and otherwise in Scroder itself (see `gst`).

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{anyhow, bail, Context as _, Result};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::screenshot::Screenshot;
use ashpd::desktop::PersistMode;
use ashpd::enumflags2::BitFlags;

use super::{ffmpeg, gst, linux, PreparedVideo, SessionHandle, VideoInput};
use crate::media::{MissingDependency, PreviewFrame, Region};

enum PortalCommand {
    OpenRemote(Sender<Result<OwnedFd, String>>),
    Close,
}

/// A running ScreenCast session.
pub struct Portal {
    commands: Sender<PortalCommand>,
    worker: Option<JoinHandle<()>>,
}

impl Portal {
    fn open_remote(&self) -> Result<OwnedFd> {
        let (tx, rx) = mpsc::channel();
        self.commands
            .send(PortalCommand::OpenRemote(tx))
            .map_err(|_| anyhow!("the screen sharing session has ended"))?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| anyhow!("the screen sharing portal did not respond"))?
            .map_err(|err| anyhow!("could not connect to PipeWire: {err}"))
    }
}

impl Drop for Portal {
    fn drop(&mut self) {
        let _ = self.commands.send(PortalCommand::Close);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Started {
    node_id: u32,
    width: u32,
    height: u32,
}

fn token_path(window: bool) -> Option<PathBuf> {
    crate::util::config_dir().map(|dir| {
        dir.join(if window {
            "portal-window.token"
        } else {
            "portal-screen.token"
        })
    })
}

fn read_token(window: bool) -> Option<String> {
    token_path(window)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

pub fn has_saved_source(window: bool) -> bool {
    read_token(window).is_some()
}

pub fn clear_saved_source(window: bool) {
    if let Some(path) = token_path(window) {
        let _ = std::fs::remove_file(path);
    }
}

/// Opens the system screen-sharing dialog (or silently restores the previous
/// choice) and prepares a PipeWire video input.
pub fn prepare(window: bool, cursor: bool, region: Option<Region>) -> Result<PreparedVideo> {
    prepare_inner(window, cursor, region).map(|(prepared, _)| prepared)
}

/// Immediately opens the system screen or window chooser dialog, saves the
/// restore token for subsequent recordings, and returns the chosen dimensions.
pub fn pick_source(window: bool, cursor: bool) -> Result<(u32, u32)> {
    clear_saved_source(window);
    let (_prepared, size) = prepare_with_token(window, cursor, None, None)?;
    Ok(size)
}

fn prepare_inner(
    window: bool,
    cursor: bool,
    region: Option<Region>,
) -> Result<(PreparedVideo, (u32, u32))> {
    if let Some(missing) = missing_dependencies().into_iter().next() {
        bail!("{} {}", missing.title, missing.detail);
    }

    let token = read_token(window);
    match prepare_with_token(window, cursor, token.clone(), region) {
        Ok(prepared) => Ok(prepared),
        Err(err) if token.is_some() && !err.to_string().contains("cancelled") => {
            // Saved restore tokens become invalid if revoked or after desktop updates;
            // clear it and fall back to the interactive portal dialog once.
            clear_saved_source(window);
            prepare_with_token(window, cursor, None, region)
        }
        Err(err) => Err(err),
    }
}

fn prepare_with_token(
    window: bool,
    cursor: bool,
    token: Option<String>,
    region: Option<Region>,
) -> Result<(PreparedVideo, (u32, u32))> {
    let (ready_tx, ready_rx) = mpsc::channel::<Result<Started, String>>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<PortalCommand>();

    let worker = std::thread::Builder::new()
        .name("scroder-portal".into())
        .spawn(move || {
            pollster::block_on(async move {
                let setup = async {
                    let proxy = Screencast::new().await?;
                    let session = proxy.create_session(Default::default()).await?;

                    let sources: BitFlags<SourceType> = if window {
                        SourceType::Window.into()
                    } else {
                        SourceType::Monitor.into()
                    };
                    let mut options = SelectSourcesOptions::default()
                        .set_sources(Some(sources))
                        .set_multiple(false)
                        .set_persist_mode(PersistMode::ExplicitlyRevoked)
                        .set_restore_token(token.as_deref());
                    if let Ok(modes) = proxy.available_cursor_modes().await {
                        let wanted = if cursor {
                            CursorMode::Embedded
                        } else {
                            CursorMode::Hidden
                        };
                        if modes.contains(wanted) {
                            options = options.set_cursor_mode(wanted);
                        }
                    }
                    proxy.select_sources(&session, options).await?;
                    let streams = proxy
                        .start(&session, None, Default::default())
                        .await?
                        .response()?;
                    ashpd::Result::Ok((proxy, session, streams))
                };

                let (proxy, session, streams) = match setup.await {
                    Ok(value) => value,
                    Err(err) => {
                        let message = match &err {
                            ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => {
                                "Screen sharing was cancelled.".to_string()
                            }
                            _ => format!("The screen sharing portal failed: {err}"),
                        };
                        let _ = ready_tx.send(Err(message));
                        return;
                    }
                };

                if let (Some(token), Some(path)) = (streams.restore_token(), token_path(window)) {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(path, token);
                }

                let Some(stream) = streams.streams().first() else {
                    let _ = ready_tx.send(Err("No screen or window was shared.".into()));
                    let _ = session.close().await;
                    return;
                };
                let (width, height) = stream
                    .size()
                    .map(|(w, h)| (w.max(2) as u32, h.max(2) as u32))
                    .unwrap_or((1920, 1080));
                let _ = ready_tx.send(Ok(Started {
                    node_id: stream.pipe_wire_node_id(),
                    width,
                    height,
                }));

                while let Ok(command) = cmd_rx.recv() {
                    match command {
                        PortalCommand::OpenRemote(reply) => {
                            let result = proxy
                                .open_pipe_wire_remote(&session, Default::default())
                                .await
                                .map_err(|err| err.to_string());
                            let _ = reply.send(result);
                        }
                        PortalCommand::Close => break,
                    }
                }
                let _ = session.close().await;
            });
        })
        .context("failed to start the portal worker")?;

    let portal = Portal {
        commands: cmd_tx,
        worker: Some(worker),
    };

    // The user may take a while to pick a source in the dialog.
    let started = ready_rx
        .recv_timeout(Duration::from_secs(300))
        .map_err(|_| anyhow!("Timed out waiting for the screen sharing dialog."))?
        .map_err(|err| anyhow!(err))?;

    let crop = if !window {
        region.and_then(|r| r.normalized(started.width, started.height))
    } else {
        None
    };
    let out_height = crop.map(|c| c.height).unwrap_or(started.height);

    Ok((
        PreparedVideo {
            input: VideoInput::PipeWire {
                node_id: started.node_id,
            },
            crop,
            out_height,
            session: Some(SessionHandle::Portal(portal)),
            warnings: Vec::new(),
        },
        (started.width, started.height),
    ))
}

/// Spawned GStreamer PipeWire capture child and dedicated Y4M output pipe.
pub struct Producer {
    pub child: Child,
    pub video_pipe: OwnedFd,
}

fn pipe_cloexec() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1i32; 2];
    #[cfg(target_os = "linux")]
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
    #[cfg(not(target_os = "linux"))]
    let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    unsafe { Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))) }
}

/// GStreamer elements the Wayland capture pipeline needs.
const PIPELINE_ELEMENTS: [&str; 5] = ["pipewiresrc", "videorate", "videoconvert", "y4menc", "fdsink"];

/// The capture pipeline: the PipeWire remote arrives as fd 3 and the Y4M
/// stream leaves on fd 4.
fn pipeline_args(node_id: u32, fps: u32) -> Vec<String> {
    [
        "pipewiresrc",
        "fd=3",
        &format!("path={node_id}"),
        "do-timestamp=true",
        "keepalive-time=1000",
        "!",
        "videorate",
        "!",
        &format!("video/x-raw,framerate={fps}/1"),
        "!",
        "videoconvert",
        "n-threads=0",
        "!",
        "video/x-raw,format=I420",
        "!",
        "y4menc",
        "!",
        "fdsink",
        "fd=4",
        "sync=false",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect()
}

/// How the GStreamer pipeline is hosted.
enum Host {
    /// `gst-launch-1.0` from the GStreamer tools package.
    Launcher(PathBuf),
    /// Scroder itself, linking the GStreamer libraries at run time.
    Builtin(PathBuf),
}

impl Host {
    fn find() -> Option<Self> {
        if let Some(launcher) = ffmpeg::find_tool("gst-launch-1.0") {
            return Some(Host::Launcher(launcher));
        }
        std::env::current_exe().ok().map(Host::Builtin)
    }

    fn command(&self, node_id: u32, fps: u32) -> Command {
        let pipeline = pipeline_args(node_id, fps);
        match self {
            Host::Launcher(path) => {
                let mut command = Command::new(path);
                command.args(["-q", "-e"]).args(pipeline);
                command
            }
            Host::Builtin(exe) => {
                let mut command = Command::new(exe);
                command.arg(gst::RUN_ARG).arg(pipeline.join(" "));
                command
            }
        }
    }
}

/// Starts the GStreamer pipeline streaming the PipeWire node as Y4M on a
/// dedicated FD.
pub fn spawn_producer(portal: &Portal, node_id: u32, fps: u32) -> Result<Producer> {
    let host = Host::find().ok_or_else(|| anyhow!("GStreamer was not found"))?;
    let remote = portal.open_remote()?;
    let raw_pw = remote.as_raw_fd();
    let (read_pipe, write_pipe) =
        pipe_cloexec().context("failed to create PipeWire video pipe")?;
    let raw_out = write_pipe.as_raw_fd();

    let mut command = host.command(node_id, fps);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(move || {
            // Hand the PipeWire remote to the child as fd 3, and the Y4M sink as fd 4.
            let mut pw_fd = raw_pw;
            let mut out_fd = raw_out;
            if pw_fd == 4 {
                let duped = libc::dup(pw_fd);
                if duped == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                pw_fd = duped;
            }
            if out_fd == 3 {
                let duped = libc::dup(out_fd);
                if duped == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                out_fd = duped;
            }
            if pw_fd == 3 {
                if libc::fcntl(3, libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            } else if libc::dup2(pw_fd, 3) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            if out_fd == 4 {
                if libc::fcntl(4, libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            } else if libc::dup2(out_fd, 4) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = super::spawn_managed(command)
        .context("failed to start the PipeWire capture (GStreamer)")?;
    drop(remote);
    drop(write_pipe);
    Ok(Producer {
        child,
        video_pipe: read_pipe,
    })
}

fn launcher_has_element(name: &str) -> bool {
    match ffmpeg::find_tool("gst-inspect-1.0") {
        Some(inspect) => Command::new(inspect)
            .arg(name)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false),
        // Without gst-inspect we cannot check; assume the plugins are present.
        None => true,
    }
}

/// Asks a short-lived `scroder --gst-probe` child whether the GStreamer
/// libraries and plugins are installed, keeping GStreamer out of the GUI
/// process.
fn builtin_has_elements() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    Command::new(exe)
        .arg(gst::PROBE_ARG)
        .args(PIPELINE_ELEMENTS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

pub fn missing_dependencies() -> Vec<MissingDependency> {
    let ready = match Host::find() {
        Some(Host::Launcher(_)) => PIPELINE_ELEMENTS
            .iter()
            .all(|element| launcher_has_element(element)),
        Some(Host::Builtin(_)) => builtin_has_elements(),
        None => false,
    };
    if ready {
        return Vec::new();
    }
    vec![MissingDependency {
        title: "GStreamer PipeWire support is required".into(),
        detail: "On Wayland, Scroder receives the screen through PipeWire using GStreamer. \
                 Install the GStreamer PipeWire plugin, then click Check again."
            .into(),
        install_command: linux::install_command(
            "gstreamer1.0-pipewire gstreamer1.0-plugins-good",
            "pipewire-gstreamer gstreamer1-plugins-good",
            "gst-plugin-pipewire gst-plugins-good",
            "gstreamer-plugin-pipewire gstreamer-plugins-good",
        ),
    }]
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn png_dimensions(path: &Path) -> Option<(u32, u32)> {
    let header = std::fs::read(path).ok()?;
    if header.len() >= 24 && &header[0..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes(header[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(header[20..24].try_into().ok()?);
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    None
}

fn capture_portal_png(output: &Path, interactive: bool) -> Result<()> {
    let uri = pollster::block_on(async {
        let response = Screenshot::request()
            .interactive(interactive)
            .modal(interactive)
            .send()
            .await?
            .response()?;
        ashpd::Result::Ok(response.uri().as_str().to_string())
    })
    .map_err(|err| anyhow!("the screenshot portal failed: {err}"))?;

    let path = uri
        .strip_prefix("file://")
        .map(percent_decode)
        .ok_or_else(|| anyhow!("the portal returned an unsupported location: {uri}"))?;
    let source = PathBuf::from(path);
    if std::fs::rename(&source, output).is_err() {
        std::fs::copy(&source, output).context("failed to save the screenshot")?;
        let _ = std::fs::remove_file(&source);
    }
    Ok(())
}

/// Takes a screenshot through the portal (optionally cropped to `region`, or
/// opening GNOME's interactive Window/Area picker when `interactive` is true).
pub fn screenshot(output: &Path, region: Option<Region>, interactive: bool) -> Result<()> {
    let Some(region) = region else {
        return capture_portal_png(output, interactive);
    };

    let tmp = output.with_extension("portal-full.png");
    capture_portal_png(&tmp, false)?;
    let cropped = (|| -> Result<()> {
        let (w, h) = png_dimensions(&tmp)
            .ok_or_else(|| anyhow!("could not determine screenshot size"))?;
        let r = region
            .normalized(w, h)
            .ok_or_else(|| anyhow!("selected region is outside the screen"))?;
        let ffmpeg = ffmpeg::locate().ok_or_else(|| anyhow!("FFmpeg was not found"))?;
        let out = Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&tmp)
            .args([
                "-vf",
                &format!("crop={}:{}:{}:{}", r.width, r.height, r.x, r.y),
                "-frames:v",
                "1",
                "-update",
                "1",
            ])
            .arg(output)
            .stdin(Stdio::null())
            .output()
            .context("failed to crop portal screenshot")?;
        if !out.status.success() {
            bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&tmp);
    cropped
}

/// Grabs a preview frame of the screen through the Wayland screenshot portal
/// (used by the interactive region picker).
pub fn grab() -> Result<PreviewFrame> {
    let tmp = std::env::temp_dir().join(format!("scroder-portal-grab-{}.png", std::process::id()));
    let res = (|| {
        capture_portal_png(&tmp, false)?;
        let (w, h) = png_dimensions(&tmp)
            .ok_or_else(|| anyhow!("could not read portal screenshot dimensions"))?;
        super::decode_image(&tmp, w, h)
    })();
    let _ = std::fs::remove_file(&tmp);
    res
}
