//! Linux specifics: X11 enumeration, PulseAudio / PipeWire audio, V4L2
//! cameras and distribution aware install hints.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context as _, Result};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

use super::{ffmpeg, portal, PreparedVideo, VideoInput};
use crate::track::{InputSample, KeyId};
use crate::media::{
    Capabilities, CaptureTarget, DisplaySource, MissingDependency, PreviewFrame, RecordingOptions,
    Region, WindowSource,
};

pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
}

fn x_display() -> String {
    std::env::var("DISPLAY")
        .ok()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| ":0".to_string())
}

pub fn base_capabilities() -> Capabilities {
    let wayland = is_wayland();
    let mut missing = Vec::new();
    if wayland {
        missing.extend(portal::missing_dependencies());
    }
    Capabilities {
        platform: if wayland { "Linux · Wayland" } else { "Linux · X11" },
        encoder_label: String::new(),
        window_capture: true,
        region_capture: true,
        portal_source: wayland,
        system_audio: true,
        system_audio_note: None,
        hevc: false,
        global_hotkeys: !wayland,
        hotkey_note: wayland.then(|| {
            "Wayland does not allow global shortcuts. F9, F10 and F11 work while Scroder is focused."
                .to_string()
        }),
        missing,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Distro {
    Debian,
    Fedora,
    Arch,
    Suse,
    Unknown,
}

fn distro() -> Distro {
    let text = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let mut ids = String::new();
    for line in text.lines() {
        if let Some(value) = line
            .strip_prefix("ID=")
            .or_else(|| line.strip_prefix("ID_LIKE="))
        {
            ids.push(' ');
            ids.push_str(&value.trim_matches('"').to_ascii_lowercase());
        }
    }
    let has = |name: &str| ids.split_whitespace().any(|id| id == name);
    if has("debian") || has("ubuntu") {
        Distro::Debian
    } else if has("fedora") || has("rhel") || has("centos") {
        Distro::Fedora
    } else if has("arch") {
        Distro::Arch
    } else if has("suse") || has("opensuse") {
        Distro::Suse
    } else {
        Distro::Unknown
    }
}

pub fn install_command(debian: &str, fedora: &str, arch: &str, suse: &str) -> Option<String> {
    match distro() {
        Distro::Debian => Some(format!("sudo apt install {debian}")),
        Distro::Fedora => Some(format!("sudo dnf install {fedora}")),
        Distro::Arch => Some(format!("sudo pacman -S {arch}")),
        Distro::Suse => Some(format!("sudo zypper install {suse}")),
        Distro::Unknown => None,
    }
}

pub fn ffmpeg_missing() -> MissingDependency {
    MissingDependency {
        title: "FFmpeg is required".into(),
        detail: "Scroder uses FFmpeg to capture and encode on Linux. Install it with your \
                 package manager, then click Check again."
            .into(),
        install_command: install_command("ffmpeg", "ffmpeg-free", "ffmpeg", "ffmpeg"),
    }
}

pub fn explain_ffmpeg_error(tail: &str) -> String {
    let lower = tail.to_ascii_lowercase();
    if lower.contains("cannot open display") {
        "Could not connect to the X11 display. Make sure Scroder runs inside your desktop session."
            .into()
    } else if lower.contains("unknown input format: 'pulse'") {
        "This FFmpeg build has no PulseAudio support, so audio cannot be recorded. \
         Turn off audio or install your distribution's FFmpeg package."
            .into()
    } else if lower.contains("pulse") && lower.contains("connection refused") {
        "Could not connect to the audio server (PulseAudio / PipeWire). Turn off audio or start \
         the audio service."
            .into()
    } else if lower.contains("video4linux") || lower.contains("/dev/video") {
        format!("The webcam could not be opened. Turn off the webcam overlay or close other apps using it.\n{tail}")
    } else {
        tail.to_string()
    }
}

// ---------------------------------------------------------------------------
// X11 enumeration
// ---------------------------------------------------------------------------

fn connect() -> Option<(RustConnection, Window)> {
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    Some((conn, root))
}

fn x11_scale(conn: &RustConnection) -> f32 {
    if let Some(value) = std::env::var("WINIT_X11_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        return value.max(0.5);
    }
    x11rb::resource_manager::new_from_default(conn)
        .ok()
        .and_then(|db| db.get_string("Xft.dpi", "").map(str::to_string))
        .and_then(|dpi| dpi.trim().parse::<f32>().ok())
        .map(|dpi| (dpi / 96.0).max(0.5))
        .unwrap_or(1.0)
}

pub fn list_displays() -> Vec<DisplaySource> {
    if is_wayland() {
        return Vec::new();
    }
    let Some((conn, root)) = connect() else {
        return Vec::new();
    };
    let scale = x11_scale(&conn);

    let resources = conn
        .randr_get_screen_resources_current(root)
        .ok()
        .and_then(|c| c.reply().ok());

    let monitors = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.monitors)
        .unwrap_or_default();

    let mut list: Vec<DisplaySource> = monitors
        .into_iter()
        .enumerate()
        .map(|(index, m)| {
            let name = conn
                .get_atom_name(m.name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.name).to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("Display {}", index + 1));
            let refresh_hz = resources
                .as_ref()
                .and_then(|res| monitor_refresh_hz(&conn, res, &m.outputs))
                .unwrap_or(0);
            DisplaySource {
                id: index as u64,
                index,
                name,
                x: m.x as i32,
                y: m.y as i32,
                width: m.width as u32,
                height: m.height as u32,
                scale,
                refresh_hz,
                primary: m.primary,
            }
        })
        .collect();

    if list.is_empty() {
        // No RandR: the whole root window is one display.
        if let Ok(Ok(geometry)) = conn.get_geometry(root).map(|c| c.reply()) {
            list.push(DisplaySource {
                id: 0,
                index: 0,
                name: "Screen".into(),
                x: 0,
                y: 0,
                width: geometry.width as u32,
                height: geometry.height as u32,
                scale,
                refresh_hz: 0,
                primary: true,
            });
        }
    }
    list
}

/// The X server's displays in the order winit lists them (one per active
/// CRTC), so an index here is an index into the windowing library's monitor
/// list. Works under XWayland too, where `list_displays` reports none.
pub fn x11_window_monitors() -> Vec<DisplaySource> {
    let Some((conn, root)) = connect() else {
        return Vec::new();
    };
    let scale = x11_scale(&conn);
    let Some(resources) = conn
        .randr_get_screen_resources_current(root)
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return Vec::new();
    };
    let primary = conn
        .randr_get_output_primary(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.output)
        .unwrap_or(0);
    let mut list: Vec<DisplaySource> = resources
        .crtcs
        .iter()
        .filter_map(|&crtc| {
            conn.randr_get_crtc_info(crtc, resources.config_timestamp)
                .ok()?
                .reply()
                .ok()
        })
        .filter(|crtc| crtc.width > 0 && crtc.height > 0 && !crtc.outputs.is_empty())
        .enumerate()
        .map(|(index, crtc)| DisplaySource {
            id: index as u64,
            index,
            name: format!("Display {}", index + 1),
            x: crtc.x as i32,
            y: crtc.y as i32,
            width: crtc.width as u32,
            height: crtc.height as u32,
            scale,
            refresh_hz: 0,
            primary: crtc.outputs[0] == primary,
        })
        .collect();
    if !list.iter().any(|d| d.primary) {
        if let Some(first) = list.first_mut() {
            first.primary = true;
        }
    }
    list
}

fn monitor_refresh_hz(
    conn: &RustConnection,
    res: &x11rb::protocol::randr::GetScreenResourcesCurrentReply,
    outputs: &[u32],
) -> Option<u32> {
    let output = *outputs.first()?;
    let output_info = conn
        .randr_get_output_info(output, res.config_timestamp)
        .ok()?
        .reply()
        .ok()?;
    if output_info.crtc == 0 {
        return None;
    }
    let crtc = conn
        .randr_get_crtc_info(output_info.crtc, res.config_timestamp)
        .ok()?
        .reply()
        .ok()?;
    let mode = res.modes.iter().find(|m| m.id == crtc.mode)?;
    let total = mode.htotal as f64 * mode.vtotal as f64;
    if total <= 0.0 || mode.dot_clock == 0 {
        return None;
    }
    let mut hz = mode.dot_clock as f64 / total;
    if mode
        .mode_flags
        .contains(x11rb::protocol::randr::ModeFlag::DOUBLE_SCAN)
    {
        hz /= 2.0;
    }
    Some(hz.round() as u32)
}

struct Atoms {
    client_list: u32,
    wm_name: u32,
    utf8: u32,
    state: u32,
    hidden: u32,
    window_type: u32,
    type_normal: u32,
    type_dialog: u32,
}

fn intern(conn: &RustConnection, name: &str) -> u32 {
    conn.intern_atom(false, name.as_bytes())
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
        .unwrap_or(0)
}

fn property_bytes(conn: &RustConnection, window: Window, prop: u32, kind: u32) -> Vec<u8> {
    conn.get_property(false, window, prop, kind, 0, 4096)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.value)
        .unwrap_or_default()
}

fn property_u32(conn: &RustConnection, window: Window, prop: u32, kind: u32) -> Vec<u32> {
    conn.get_property(false, window, prop, kind, 0, u32::MAX / 4)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|v| v.collect()))
        .unwrap_or_default()
}

/// Absolute geometry of an X11 window in root coordinates.
fn window_geometry(
    conn: &RustConnection,
    root: Window,
    window: Window,
) -> Option<(i32, i32, u32, u32)> {
    let geometry = conn.get_geometry(window).ok()?.reply().ok()?;
    let translated = conn
        .translate_coordinates(window, root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    Some((
        translated.dst_x as i32,
        translated.dst_y as i32,
        geometry.width as u32,
        geometry.height as u32,
    ))
}

pub fn list_windows() -> Vec<WindowSource> {
    if is_wayland() {
        return Vec::new();
    }
    let Some((conn, root)) = connect() else {
        return Vec::new();
    };
    let atoms = Atoms {
        client_list: intern(&conn, "_NET_CLIENT_LIST"),
        wm_name: intern(&conn, "_NET_WM_NAME"),
        utf8: intern(&conn, "UTF8_STRING"),
        state: intern(&conn, "_NET_WM_STATE"),
        hidden: intern(&conn, "_NET_WM_STATE_HIDDEN"),
        window_type: intern(&conn, "_NET_WM_WINDOW_TYPE"),
        type_normal: intern(&conn, "_NET_WM_WINDOW_TYPE_NORMAL"),
        type_dialog: intern(&conn, "_NET_WM_WINDOW_TYPE_DIALOG"),
    };

    property_u32(&conn, root, atoms.client_list, AtomEnum::WINDOW.into())
        .into_iter()
        .filter_map(|window| {
            let types = property_u32(&conn, window, atoms.window_type, AtomEnum::ATOM.into());
            if !types.is_empty()
                && !types
                    .iter()
                    .any(|t| *t == atoms.type_normal || *t == atoms.type_dialog)
            {
                return None;
            }
            let state = property_u32(&conn, window, atoms.state, AtomEnum::ATOM.into());
            if state.contains(&atoms.hidden) {
                return None;
            }

            let mut title =
                String::from_utf8_lossy(&property_bytes(&conn, window, atoms.wm_name, atoms.utf8))
                    .to_string();
            if title.trim().is_empty() {
                title = String::from_utf8_lossy(&property_bytes(
                    &conn,
                    window,
                    AtomEnum::WM_NAME.into(),
                    AtomEnum::STRING.into(),
                ))
                .to_string();
            }
            let title = title.trim().to_string();
            // Scroder's own windows can be captured, but not its capture
            // card and selectors.
            if title.is_empty() || crate::OWN_HELPER_WINDOWS.contains(&title.as_str()) {
                return None;
            }

            let class = property_bytes(
                &conn,
                window,
                AtomEnum::WM_CLASS.into(),
                AtomEnum::STRING.into(),
            );
            // The instance name, then the class name; either can be empty
            // (Scroder's own windows have no instance name).
            let mut names = class.split(|b| *b == 0);
            let instance = names.next().unwrap_or_default();
            let app = [names.next().unwrap_or_default(), instance]
                .into_iter()
                .find(|name| !name.is_empty())
                .map(|name| String::from_utf8_lossy(name).to_string())
                .unwrap_or_default();

            let (_, _, width, height) = window_geometry(&conn, root, window)?;
            if width <= 10 || height <= 10 {
                return None;
            }
            Some(WindowSource {
                id: window as u64,
                title,
                app,
                width,
                height,
                minimized: false,
            })
        })
        .collect()
}

fn root_size(conn: &RustConnection, root: Window) -> (u32, u32) {
    conn.get_geometry(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|g| (g.width as u32, g.height as u32))
        .unwrap_or((0, 0))
}

/// Pictures of `windows` as they are now, `None` for those not on the screen.
/// The window chooser takes them before it covers the screen: without a
/// compositor X11 keeps no picture of a window apart from the screen's, so a
/// window grabbed while the chooser is open shows the chooser.
pub fn window_previews(windows: &[WindowSource]) -> Vec<Option<PreviewFrame>> {
    use x11rb::protocol::xproto::{ImageFormat, ImageOrder};

    let none = || windows.iter().map(|_| None).collect();
    if is_wayland() || windows.is_empty() {
        return none();
    }
    let Some((conn, root)) = connect() else {
        return none();
    };
    let setup = conn.setup();
    if setup.image_byte_order != ImageOrder::LSB_FIRST {
        return none();
    }
    // Read as blue, green, red and a spare byte: the 24 and 32 bit TrueColor
    // windows of every desktop on a little-endian machine.
    let readable = |depth: u8| {
        matches!(depth, 24 | 32)
            && setup
                .pixmap_formats
                .iter()
                .any(|f| f.depth == depth && f.bits_per_pixel == 32)
    };
    let root_depth = setup
        .roots
        .iter()
        .find(|s| s.root == root)
        .map(|s| s.root_depth)
        .unwrap_or(0);
    let (root_w, root_h) = root_size(&conn, root);
    windows
        .iter()
        .map(|window| {
            if window.minimized {
                return None;
            }
            let id = window.id as Window;
            let depth = conn.get_geometry(id).ok()?.reply().ok()?.depth;
            let (x, y, w, h) = window_geometry(&conn, root, id)?;
            let x0 = x.clamp(0, root_w as i32);
            let y0 = y.clamp(0, root_h as i32);
            let x1 = (x + w as i32).clamp(0, root_w as i32);
            let y1 = (y + h as i32).clamp(0, root_h as i32);
            let (width, height) = ((x1 - x0) as u32, (y1 - y0) as u32);
            if width < 2 || height < 2 {
                return None;
            }
            let read = |drawable: Window, depth: u8, left: i32, top: i32| {
                if !readable(depth) {
                    return None;
                }
                conn.get_image(
                    ImageFormat::Z_PIXMAP,
                    drawable,
                    left as i16,
                    top as i16,
                    width as u16,
                    height as u16,
                    !0,
                )
                .ok()?
                .reply()
                .ok()
            };
            // The window's own picture, which a compositing window manager
            // keeps whole where other windows cover it (Scroder's own,
            // leaving the screen as the chooser opens); otherwise the part
            // of the screen it is on.
            let image =
                read(id, depth, x0 - x, y0 - y).or_else(|| read(root, root_depth, x0, y0))?;
            let mut rgba = image.data;
            let len = width as usize * height as usize * 4;
            if rgba.len() < len {
                return None;
            }
            rgba.truncate(len);
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
            Some(PreviewFrame {
                width,
                height,
                rgba,
            })
        })
        .collect()
}

/// Screen area covered by a window, clamped to the root window and made even.
fn window_area(window_id: u64) -> Result<(i32, i32, u32, u32)> {
    let (conn, root) = connect().ok_or_else(|| anyhow!("could not connect to the X server"))?;
    let (x, y, w, h) = window_geometry(&conn, root, window_id as Window).ok_or_else(|| {
        anyhow!("the selected window is no longer available; refresh the window list")
    })?;
    let (root_w, root_h) = root_size(&conn, root);
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w as i32).min(root_w as i32);
    let y1 = (y + h as i32).min(root_h as i32);
    let width = ((x1 - x0).max(0) as u32) & !1;
    let height = ((y1 - y0).max(0) as u32) & !1;
    if width < 2 || height < 2 {
        bail!("the selected window is not visible on screen");
    }
    Ok((x0, y0, width, height))
}

fn display_area(display: &DisplaySource, region: Option<Region>) -> (i32, i32, u32, u32) {
    match region.and_then(|r| r.normalized(display.width, display.height)) {
        Some(r) => (
            display.x + r.x as i32,
            display.y + r.y as i32,
            r.width,
            r.height,
        ),
        None => (
            display.x,
            display.y,
            display.width & !1,
            display.height & !1,
        ),
    }
}

pub fn prepare_video(options: &RecordingOptions) -> Result<PreparedVideo> {
    match &options.target {
        CaptureTarget::Portal { window } => {
            portal::prepare(*window, options.capture_cursor, options.region)
        }
        CaptureTarget::Display(display) => {
            let (x, y, width, height) = display_area(display, options.region);
            Ok(PreparedVideo {
                input: VideoInput::X11Area {
                    display: x_display(),
                    x,
                    y,
                    width,
                    height,
                },
                crop: None,
                out_height: height,
                session: None,
                warnings: Vec::new(),
            })
        }
        CaptureTarget::Window(window) => {
            let supports_id = ffmpeg::locate()
                .map(|path| ffmpeg::x11grab_supports_window_id(&path))
                .unwrap_or(false);
            if supports_id {
                Ok(PreparedVideo {
                    input: VideoInput::X11Window {
                        display: x_display(),
                        window_id: window.id,
                    },
                    crop: None,
                    out_height: window.height,
                    session: None,
                    warnings: Vec::new(),
                })
            } else {
                let (x, y, width, height) = window_area(window.id)?;
                Ok(PreparedVideo {
                    input: VideoInput::X11Area {
                        display: x_display(),
                        x,
                        y,
                        width,
                        height,
                    },
                    crop: None,
                    out_height: height,
                    session: None,
                    warnings: vec![
                        "This FFmpeg version records the window's screen area; keep the window in place."
                            .into(),
                    ],
                })
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Audio
// ---------------------------------------------------------------------------

fn ffmpeg_has_input_device(name: &str) -> bool {
    let Some(ffmpeg) = ffmpeg::locate() else {
        return false;
    };
    Command::new(ffmpeg)
        .args(["-hide_banner", "-devices"])
        .stdin(Stdio::null())
        .output()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout).lines().any(|line| {
                let mut parts = line.split_whitespace();
                matches!(parts.next(), Some(flags) if flags.contains('D'))
                    && parts.next() == Some(name)
            })
        })
        .unwrap_or(false)
}

fn default_monitor_source() -> String {
    if let Some(pactl) = ffmpeg::find_tool("pactl") {
        if let Ok(out) = Command::new(&pactl).arg("get-default-sink").output() {
            let sink = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.status.success() && !sink.is_empty() {
                return format!("{sink}.monitor");
            }
        }
        if let Ok(out) = Command::new(&pactl).arg("info").output() {
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            if let Some(sink) = text
                .lines()
                .find_map(|line| line.strip_prefix("Default Sink:"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return format!("{sink}.monitor");
            }
        }
    }
    if let Some(wpctl) = ffmpeg::find_tool("wpctl") {
        if let Ok(out) = Command::new(wpctl)
            .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(node) = text.lines().find_map(|line| {
                    let (_, val) = line.split_once("node.name")?;
                    let val = val.trim().strip_prefix('=')?.trim().trim_matches('"');
                    (!val.is_empty()).then(|| val.to_string())
                }) {
                    return format!("{node}.monitor");
                }
            }
        }
    }
    "@DEFAULT_MONITOR@".to_string()
}

fn pulse_input(device: &str) -> Vec<String> {
    ["-thread_queue_size", "1024", "-f", "pulse", "-i", device]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

pub fn audio_inputs(system: bool, microphone: bool) -> (Vec<Vec<String>>, Vec<String>) {
    let mut inputs = Vec::new();
    let mut warnings = Vec::new();
    if !system && !microphone {
        return (inputs, warnings);
    }

    if ffmpeg_has_input_device("pulse") {
        if system {
            inputs.push(pulse_input(&default_monitor_source()));
        }
        if microphone {
            inputs.push(pulse_input("default"));
        }
    } else if ffmpeg_has_input_device("alsa") {
        if system {
            warnings.push(
                "System audio needs an FFmpeg build with PulseAudio support; it was skipped."
                    .into(),
            );
        }
        if microphone {
            inputs.push(
                ["-thread_queue_size", "1024", "-f", "alsa", "-i", "default"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            );
        }
    } else {
        warnings.push("This FFmpeg build cannot capture audio; recording video only.".into());
    }
    (inputs, warnings)
}

// ---------------------------------------------------------------------------
// Cameras
// ---------------------------------------------------------------------------

fn camera_devices() -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir("/sys/class/video4linux") else {
        return Vec::new();
    };
    let mut devices: Vec<(u32, PathBuf, String)> = entries
        .flatten()
        .filter_map(|entry| {
            let node = entry.file_name().to_string_lossy().to_string();
            let number: u32 = node.strip_prefix("video")?.parse().ok()?;
            let base = entry.path();
            // Each camera exposes extra metadata nodes; index 0 is the capture node.
            let index = std::fs::read_to_string(base.join("index"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| "0".into());
            if index != "0" {
                return None;
            }
            let name = std::fs::read_to_string(base.join("name"))
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let name = if name.is_empty() {
                format!("Camera {}", number + 1)
            } else {
                name
            };
            Some((number, PathBuf::from(format!("/dev/{node}")), name))
        })
        .collect();
    devices.sort_by_key(|(n, _, _)| *n);
    devices.into_iter().map(|(_, p, n)| (p, n)).collect()
}

pub fn list_cameras() -> Vec<String> {
    camera_devices().into_iter().map(|(_, name)| name).collect()
}

pub fn camera_input(index: usize) -> Option<Vec<String>> {
    let (path, _) = camera_devices().into_iter().nth(index)?;
    Some(
        [
            "-thread_queue_size",
            "512",
            "-f",
            "v4l2",
            "-framerate",
            "30",
            "-i",
            &path.to_string_lossy(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
    )
}

// ---------------------------------------------------------------------------
// Screenshots and previews
// ---------------------------------------------------------------------------

fn x11_area_for(target: &CaptureTarget, region: Option<Region>) -> Result<(i32, i32, u32, u32)> {
    match target {
        CaptureTarget::Display(display) => Ok(display_area(display, region)),
        CaptureTarget::Window(window) => window_area(window.id),
        CaptureTarget::Portal { .. } => bail!("not an X11 target"),
    }
}

fn grab_command(area: (i32, i32, u32, u32)) -> Result<Command> {
    let ffmpeg = ffmpeg::locate().ok_or_else(|| anyhow!("FFmpeg was not found"))?;
    let (x, y, width, height) = area;
    let mut command = Command::new(ffmpeg);
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "x11grab",
            "-draw_mouse",
            "0",
            "-video_size",
        ])
        .arg(format!("{width}x{height}"))
        .arg("-i")
        .arg(format!("{}+{x},{y}", x_display()))
        .args(["-frames:v", "1"])
        .stdin(Stdio::null());
    Ok(command)
}

pub fn screenshot(target: &CaptureTarget, region: Option<Region>, output: &Path) -> Result<()> {
    if let CaptureTarget::Portal { window } = target {
        return portal::screenshot(output, region, *window && region.is_none());
    }
    let area = x11_area_for(target, region)?;
    let out = grab_command(area)?
        .args(["-update", "1"])
        .arg(output)
        .output()
        .context("failed to run ffmpeg")?;
    if !out.status.success() {
        bail!(
            "{}",
            explain_ffmpeg_error(String::from_utf8_lossy(&out.stderr).trim())
        );
    }
    Ok(())
}

pub fn grab(target: &CaptureTarget) -> Result<PreviewFrame> {
    if matches!(target, CaptureTarget::Portal { .. }) {
        return portal::grab();
    }
    let area = x11_area_for(target, None)?;
    let (_, _, width, height) = area;
    let out = grab_command(area)?
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .output()
        .context("failed to run ffmpeg")?;
    let expected = width as usize * height as usize * 4;
    if out.stdout.len() < expected {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let mut rgba = out.stdout;
    rgba.truncate(expected);
    Ok(PreviewFrame {
        width,
        height,
        rgba,
    })
}

// ---------------------------------------------------------------------------
// Input while recording (see `track.rs`)
// ---------------------------------------------------------------------------

/// Reads the pointer, the buttons and the keys from the X server while
/// recording. Nothing is grabbed: the state is polled. Wayland does not let
/// programs read the input of others, so there is no poller there.
pub struct InputPoller {
    conn: RustConnection,
    root: Window,
    /// The first keysym of each keycode, from `min_keycode`.
    keysyms: Vec<u32>,
    min_keycode: u8,
    active_atom: u32,
    class_atom: u32,
    pid_atom: u32,
}

impl InputPoller {
    pub fn available() -> bool {
        !is_wayland() && std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty())
    }

    pub fn new() -> Option<Self> {
        if !Self::available() {
            return None;
        }
        let (conn, root) = connect()?;
        let min = conn.setup().min_keycode;
        let max = conn.setup().max_keycode;
        let mapping = conn
            .get_keyboard_mapping(min, max - min + 1)
            .ok()?
            .reply()
            .ok()?;
        let per = mapping.keysyms_per_keycode.max(1) as usize;
        let keysyms = mapping.keysyms.chunks(per).map(|c| c[0]).collect();
        let active_atom = intern(&conn, "_NET_ACTIVE_WINDOW");
        let class_atom = u32::from(AtomEnum::WM_CLASS);
        let pid_atom = intern(&conn, "_NET_WM_PID");
        Some(Self {
            conn,
            root,
            keysyms,
            min_keycode: min,
            active_atom,
            class_atom,
            pid_atom,
        })
    }

    pub fn sample(&mut self) -> InputSample {
        let mut sample = InputSample::default();
        let Some(pointer) = self
            .conn
            .query_pointer(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return sample;
        };
        sample.cursor = Some((pointer.root_x as i32, pointer.root_y as i32));
        sample.visible = true;
        let mask = u16::from(pointer.mask);
        // Button1 left, Button2 middle, Button3 right.
        sample.buttons = ((mask & 0x100 != 0) as u8)
            | ((mask & 0x400 != 0) as u8) << 1
            | ((mask & 0x200 != 0) as u8) << 2;
        if let Some(keymap) = self.conn.query_keymap().ok().and_then(|c| c.reply().ok()) {
            for (byte, bits) in keymap.keys.iter().enumerate() {
                for bit in 0..8 {
                    if bits & (1 << bit) == 0 {
                        continue;
                    }
                    let code = byte * 8 + bit;
                    let Some(index) = code.checked_sub(self.min_keycode as usize) else {
                        continue;
                    };
                    let Some(key) = self.keysyms.get(index).and_then(|&k| key_id(k)) else {
                        continue;
                    };
                    if !sample.keys.contains(&key) {
                        sample.keys.push(key);
                    }
                }
            }
        }
        sample
    }

    /// The class of the window in front, such as "firefox" or "Code".
    pub fn foreground_app(&mut self) -> Option<String> {
        let active = property_u32(&self.conn, self.root, self.active_atom, AtomEnum::WINDOW.into());
        let window = *active.first().filter(|&&w| w != 0)?;
        let pid = property_u32(&self.conn, window, self.pid_atom, AtomEnum::CARDINAL.into());
        if pid.first() == Some(&std::process::id()) {
            return None;
        }
        let class = property_bytes(&self.conn, window, self.class_atom, AtomEnum::STRING.into());
        // WM_CLASS holds the instance and then the class, each ending in 0.
        let mut parts = class.split(|&b| b == 0).filter(|p| !p.is_empty());
        let instance = parts.next();
        let name = parts.next().or(instance)?;
        Some(String::from_utf8_lossy(name).to_string())
    }

    /// Where a window is on the screen.
    pub fn window_area(&mut self, id: u64) -> Option<(i32, i32, u32, u32)> {
        window_geometry(&self.conn, self.root, id as Window)
    }
}

fn key_id(keysym: u32) -> Option<KeyId> {
    Some(match keysym {
        0x20 => KeyId::Named("Space"),
        0x21..=0x7e => KeyId::Char((keysym as u8 as char).to_ascii_uppercase()),
        0xff08 => KeyId::Named("Backspace"),
        0xff09 | 0xfe20 => KeyId::Named("Tab"),
        0xff0d | 0xff8d => KeyId::Named("Enter"),
        0xff1b => KeyId::Named("Esc"),
        0xff50 => KeyId::Named("Home"),
        0xff51 => KeyId::Named("←"),
        0xff52 => KeyId::Named("↑"),
        0xff53 => KeyId::Named("→"),
        0xff54 => KeyId::Named("↓"),
        0xff55 => KeyId::Named("Page Up"),
        0xff56 => KeyId::Named("Page Down"),
        0xff57 => KeyId::Named("End"),
        0xff63 => KeyId::Named("Insert"),
        0xffff => KeyId::Named("Delete"),
        0xffb0..=0xffb9 => KeyId::Char((b'0' + (keysym - 0xffb0) as u8) as char),
        0xffbe..=0xffd5 => KeyId::Function((keysym - 0xffbd) as u8),
        0xffe1 | 0xffe2 => KeyId::Shift,
        0xffe3 | 0xffe4 => KeyId::Ctrl,
        0xffe9 | 0xffea | 0xffe7 | 0xffe8 => KeyId::Alt,
        0xffeb | 0xffec => KeyId::Meta,
        _ => return None,
    })
}
