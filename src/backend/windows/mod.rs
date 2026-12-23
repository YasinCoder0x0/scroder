//! Native Windows backend: Windows Graphics Capture for video, Media
//! Foundation for hardware encoding and webcams, WASAPI for audio.

mod audio;
mod capture;
mod input;
mod monitor_util;
mod webcam;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _, Result};
use parking_lot::Mutex;
use windows_capture::capture::{
    CaptureControl, GraphicsCaptureApiError, GraphicsCaptureApiHandler,
};
use windows_capture::encoder::VideoEncoder;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    GraphicsCaptureItemType, MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, IsIconic, IsWindow, SetForegroundWindow, ShowWindow, SW_RESTORE,
    WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};

use self::audio::AudioHandles;
use self::capture::{
    CaptureFlags, CaptureHandler, GrabFlags, GrabFrame, GrabHandler, ScreenshotFlags,
    ScreenshotHandler,
};
use self::webcam::WebcamStream;
pub use self::input::InputPoller;
use crate::media::{
    Capabilities, CaptureTarget, DisplaySource, PauseClock, PreviewFrame, RecordingOptions, Region,
    WindowSource,
};

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub type SharedEncoder = Arc<Mutex<Option<VideoEncoder>>>;
pub type SharedError = Arc<Mutex<Option<String>>>;
type Control = CaptureControl<CaptureHandler, BoxError>;
type ScreenshotControl = CaptureControl<ScreenshotHandler, BoxError>;
type GrabControl = CaptureControl<GrabHandler, BoxError>;

/// How long a one-frame capture may wait for the picture.
const FRAME_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy)]
enum NativeTarget {
    Monitor(Monitor),
    Window(Window),
}

impl NativeTarget {
    fn from_target(target: &CaptureTarget) -> Result<Self> {
        match target {
            CaptureTarget::Display(display) => Ok(NativeTarget::Monitor(
                Monitor::from_raw_hmonitor(display.id as usize as *mut std::ffi::c_void),
            )),
            CaptureTarget::Window(window) => {
                let handle = Window::from_raw_hwnd(window.id as usize as *mut std::ffi::c_void);
                if !handle.is_valid() {
                    bail!("the selected window is no longer available; refresh the window list");
                }
                Ok(NativeTarget::Window(handle))
            }
            CaptureTarget::Portal { .. } => bail!("portal capture is not available on Windows"),
        }
    }

    fn width(&self) -> u32 {
        match self {
            NativeTarget::Monitor(m) => m.width().unwrap_or(0),
            NativeTarget::Window(w) => w.width().unwrap_or(0).max(0) as u32,
        }
    }

    fn height(&self) -> u32 {
        match self {
            NativeTarget::Monitor(m) => m.height().unwrap_or(0),
            NativeTarget::Window(w) => w.height().unwrap_or(0).max(0) as u32,
        }
    }
}

pub fn capabilities() -> Capabilities {
    Capabilities {
        platform: "Windows",
        encoder_label: "Hardware accelerated (Media Foundation)".into(),
        window_capture: true,
        region_capture: true,
        portal_source: false,
        system_audio: true,
        system_audio_note: None,
        hevc: true,
        global_hotkeys: true,
        hotkey_note: None,
        missing: Vec::new(),
    }
}

pub fn list_displays() -> Vec<DisplaySource> {
    let bounds = monitor_util::enumerate();
    Monitor::enumerate()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(index, handle)| {
            let device_name = handle.device_name().unwrap_or_default();
            let name = handle.name().unwrap_or_default();
            let name = if name.trim().is_empty() {
                format!("Display {}", handle.index().unwrap_or(index + 1))
            } else {
                name
            };
            let bound = bounds
                .iter()
                .find(|b| b.device_name.eq_ignore_ascii_case(&device_name));
            DisplaySource {
                id: handle.as_raw_hmonitor() as usize as u64,
                index,
                name,
                x: bound.map(|b| b.x).unwrap_or(0),
                y: bound.map(|b| b.y).unwrap_or(0),
                width: handle.width().unwrap_or(0),
                height: handle.height().unwrap_or(0),
                scale: bound.map(|b| b.scale).unwrap_or(1.0),
                refresh_hz: handle.refresh_rate().unwrap_or(60),
                primary: bound.is_some_and(|b| b.primary),
            }
        })
        .collect()
}

/// Every window a person would call open, front to back: minimized ones
/// included (they are restored when a capture starts), Scroder's own main
/// window included, its capture card and selectors left out.
pub fn list_windows() -> Vec<WindowSource> {
    let own_pid = std::process::id();
    Window::enumerate()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|handle| {
            if !handle.is_valid() {
                return None;
            }
            let hwnd = HWND(handle.as_raw_hwnd());
            if window_cloaked(hwnd) {
                return None;
            }
            let minimized = unsafe { IsIconic(hwnd).as_bool() };
            let (width, height) = if minimized {
                restored_size(hwnd)?
            } else {
                (handle.width().unwrap_or(0), handle.height().unwrap_or(0))
            };
            if width < 120 || height < 60 {
                return None;
            }
            let title = handle.title().ok()?;
            let title = title.trim().to_string();
            if title.is_empty()
                || title == "Program Manager"
                || title == "Windows Input Experience"
            {
                return None;
            }
            // The capture card and selectors of Scroder (this copy or
            // another one that is running).
            if crate::OWN_HELPER_WINDOWS.contains(&title.as_str())
                && (handle.process_id().ok() == Some(own_pid)
                    || handle
                        .process_name()
                        .is_ok_and(|name| name.to_ascii_lowercase().starts_with("scroder")))
            {
                return None;
            }
            let app = handle
                .process_name()
                .unwrap_or_default()
                .trim_end_matches(".exe")
                .trim_end_matches(".EXE")
                .to_string();
            Some(WindowSource {
                id: handle.as_raw_hwnd() as usize as u64,
                title,
                app,
                width: width as u32,
                height: height as u32,
                minimized,
            })
        })
        .collect()
}

/// Windows that exist but are not shown: suspended Store apps and windows on
/// other virtual desktops.
fn window_cloaked(hwnd: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    ok.is_ok() && cloaked != 0
}

/// The size a minimized window gets back when it is restored.
fn restored_size(hwnd: HWND) -> Option<(i32, i32)> {
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
    // A window minimized from maximized comes back maximized.
    if placement.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 {
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            let r = info.rcWork;
            return Some((r.right - r.left, r.bottom - r.top));
        }
    }
    let r = placement.rcNormalPosition;
    Some((r.right - r.left, r.bottom - r.top))
}

/// Whether the window belongs to Scroder itself.
pub fn is_own_window(id: u64) -> bool {
    Window::from_raw_hwnd(id as usize as *mut std::ffi::c_void)
        .process_id()
        .is_ok_and(|pid| pid == std::process::id())
}

/// Pictures of `windows` taken before the window chooser covers the screen.
/// None here: Windows Graphics Capture gives each window's own picture, so
/// the chooser grabs them itself.
pub fn window_previews(windows: &[WindowSource]) -> Vec<Option<PreviewFrame>> {
    windows.iter().map(|_| None).collect()
}

/// The window's own icon, as its title bar and the taskbar show it.
pub fn window_icon(id: u64) -> Option<PreviewFrame> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassLongPtrW, SendMessageTimeoutW, GCLP_HICON, GCLP_HICONSM, HICON, ICON_BIG,
        ICON_SMALL, ICON_SMALL2, SMTO_ABORTIFHUNG, WM_GETICON,
    };
    let hwnd = HWND(id as usize as *mut std::ffi::c_void);
    unsafe {
        let mut icon = 0usize;
        for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut out = 0usize;
            let sent = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                100,
                Some(&mut out),
            );
            if sent.0 != 0 && out != 0 {
                icon = out;
                break;
            }
        }
        if icon == 0 {
            icon = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        if icon == 0 {
            icon = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        }
        if icon == 0 {
            return None;
        }
        icon_pixels(HICON(icon as *mut std::ffi::c_void))
    }
}

/// The pixels of an icon handle the window owns (it is not destroyed here).
unsafe fn icon_pixels(
    icon: windows::Win32::UI::WindowsAndMessaging::HICON,
) -> Option<PreviewFrame> {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    let mut info = ICONINFO::default();
    GetIconInfo(icon, &mut info).ok()?;
    let read = |bitmap: HBITMAP| -> Option<(u32, u32, Vec<u8>)> {
        if bitmap.is_invalid() {
            return None;
        }
        let mut header = BITMAP::default();
        let got = GetObjectW(
            bitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut header as *mut BITMAP as *mut std::ffi::c_void),
        );
        if got == 0 || header.bmWidth <= 0 || header.bmHeight <= 0 {
            return None;
        }
        let (w, h) = (header.bmWidth as u32, header.bmHeight as u32);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            h,
            Some(pixels.as_mut_ptr() as *mut std::ffi::c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        (lines > 0).then_some((w, h, pixels))
    };
    let color = read(info.hbmColor);
    let mask = read(info.hbmMask);
    if !info.hbmColor.is_invalid() {
        let _ = DeleteObject(info.hbmColor.into());
    }
    if !info.hbmMask.is_invalid() {
        let _ = DeleteObject(info.hbmMask.into());
    }
    let (w, h, bgra) = color?;
    let has_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
    let mut rgba = Vec::with_capacity(bgra.len());
    for (i, px) in bgra.chunks_exact(4).enumerate() {
        let alpha = if has_alpha {
            px[3]
        } else {
            // Old icons: the mask says which pixels are see-through.
            match &mask {
                Some((mw, _, m)) if *mw == w => {
                    if m.get(i * 4).copied().unwrap_or(0) != 0 {
                        0
                    } else {
                        255
                    }
                }
                _ => 255,
            }
        };
        rgba.extend_from_slice(&[px[2], px[1], px[0], alpha]);
    }
    Some(PreviewFrame {
        width: w,
        height: h,
        rgba,
    })
}

/// Restores a minimized window and waits until it is back on screen, so it
/// can be captured. Does nothing for other targets.
fn restore_if_minimized(target: &CaptureTarget) {
    let CaptureTarget::Window(window) = target else {
        return;
    };
    let hwnd = HWND(window.id as usize as *mut std::ffi::c_void);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsIconic(hwnd).as_bool() {
            return;
        }
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
    // Wait for the restore animation, then for the window to repaint.
    let deadline = Instant::now() + Duration::from_millis(1500);
    while unsafe { IsIconic(hwnd).as_bool() } && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(350));
}

/// Waits for a one-frame capture to finish. A window that never draws (still
/// minimized, or hung) would otherwise keep it waiting forever.
fn wait_for_frame<H, E>(control: CaptureControl<H, E>, timeout: Duration) -> Result<()>
where
    H: GraphicsCaptureApiHandler + Send + 'static,
    E: Send + Sync + 'static,
{
    let deadline = Instant::now() + timeout;
    while !control.is_finished() {
        if Instant::now() >= deadline {
            let _ = control.stop();
            bail!(
                "the window did not show any picture. Make sure it is not minimized or \
                 frozen, then try again"
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = control.wait();
    Ok(())
}

pub fn list_cameras() -> Vec<String> {
    webcam::enumerate_devices()
}

/// FFmpeg is only needed on Windows for the video editor.
pub fn ffmpeg_missing() -> crate::media::MissingDependency {
    crate::media::MissingDependency {
        title: "FFmpeg is required for editing".into(),
        detail: "The editor uses FFmpeg to preview and export video. Install it with the command below (or from ffmpeg.org), then click Check again."
            .into(),
        install_command: Some("winget install --id Gyan.FFmpeg -e".into()),
    }
}

pub struct ActiveRecording {
    control: Option<Control>,
    audio: Option<AudioHandles>,
    encoder: SharedEncoder,
    error: SharedError,
    frames: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    audio_level: Arc<AtomicU32>,
    audio_enabled: bool,
    clock: PauseClock,
    output_path: PathBuf,
}

impl ActiveRecording {
    /// Recorded time, excluding pauses.
    pub fn elapsed(&self) -> Duration {
        self.clock.elapsed()
    }

    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    #[allow(dead_code)]
    pub fn output_path(&self) -> &Path {
        &self.output_path
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().clone()
    }

    pub fn file_size(&self) -> u64 {
        std::fs::metadata(&self.output_path)
            .map(|meta| meta.len())
            .unwrap_or(0)
    }

    pub fn is_capture_alive(&self) -> bool {
        self.control
            .as_ref()
            .is_some_and(|control| !control.is_finished())
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        self.clock.pause();
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.clock.resume();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Peak audio level in percent, when audio is being recorded.
    #[allow(dead_code)]
    pub fn audio_level(&self) -> Option<u32> {
        self.audio_enabled
            .then(|| self.audio_level.load(Ordering::Relaxed))
    }

    pub fn stop(mut self) -> Result<PathBuf> {
        if self.frames() == 0 {
            // The encoder cannot write a video without a single frame.
            let _ = self.finalize();
            let _ = std::fs::remove_file(&self.output_path);
            bail!(
                "Nothing was recorded: the window didn't show any picture. Make sure it \
                 isn't minimized, then record again."
            );
        }
        self.finalize()?;
        Ok(self.output_path.clone())
    }

    /// Stops capture cleanly and discards the partial output file.
    pub fn abort(mut self) {
        let _ = self.finalize();
        let _ = std::fs::remove_file(&self.output_path);
    }

    fn finalize(&mut self) -> Result<()> {
        self.stop.store(true, Ordering::SeqCst);

        if let Some(audio) = self.audio.take() {
            audio.stop_and_join();
        }

        if let Some(control) = self.control.take() {
            let _ = control.stop();
        }

        if let Some(encoder) = self.encoder.lock().take() {
            finish_encoder(encoder)?;
        }

        Ok(())
    }
}

impl Drop for ActiveRecording {
    fn drop(&mut self) {
        let _ = self.finalize();
    }
}

fn finish_encoder(encoder: VideoEncoder) -> Result<()> {
    let handle = std::thread::Builder::new()
        .name("scroder-finalize".to_string())
        .spawn(move || {
            let _ = wasapi::initialize_mta();
            encoder.finish().map_err(|err| anyhow::anyhow!("{err}"))
        })
        .context("failed to spawn finalizer thread")?;

    handle
        .join()
        .map_err(|_| anyhow::anyhow!("encoder finalizer panicked"))?
}

pub fn start(options: RecordingOptions) -> Result<ActiveRecording> {
    restore_if_minimized(&options.target);
    let target = NativeTarget::from_target(&options.target)?;
    let target_width = target.width();
    let target_height = target.height();

    if target_width == 0 || target_height == 0 {
        bail!("the selected capture target has no size");
    }

    let region = match options.region {
        Some(region) => Some(
            region
                .normalized(target_width, target_height)
                .ok_or_else(|| anyhow::anyhow!("the selected capture region is invalid"))?,
        ),
        None => options
            .aspect_ratio
            .ratio()
            .filter(|_| options.aspect_crop)
            .and_then(|(rw, rh)| Region::centered_aspect(target_width, target_height, rw, rh)),
    };

    let width = region.map(|r| r.width).unwrap_or(target_width);
    let height = region.map(|r| r.height).unwrap_or(target_height);

    if let Some(parent) = options.output.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create output directory {}", parent.display()))?;
    }

    let encoder: SharedEncoder = Arc::new(Mutex::new(None));
    let error: SharedError = Arc::new(Mutex::new(None));
    let frames = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let audio_level = Arc::new(AtomicU32::new(0));

    let audio_enabled = options.system_audio || options.microphone;

    let camera: Option<WebcamStream> = match &options.webcam {
        Some(cam_options) => match webcam::start(cam_options.clone()) {
            Ok(stream) => Some(stream),
            Err(err) => {
                *error.lock() = Some(format!("Webcam unavailable: {err:#}"));
                None
            }
        },
        None => None,
    };

    let flags = CaptureFlags {
        encoder_slot: encoder.clone(),
        error_slot: error.clone(),
        frames: frames.clone(),
        stop: stop.clone(),
        paused: paused.clone(),
        width,
        height,
        fps: options.fps,
        bitrate: options.bitrate,
        audio: audio_enabled,
        codec: options.codec,
        output_path: options.output.clone(),
        region,
        webcam: camera.clone(),
    };

    let control = start_control(target, flags, options.capture_cursor)?;

    if encoder.lock().is_none() {
        bail!("the video encoder failed to initialize");
    }

    let audio = if audio_enabled {
        Some(audio::start(
            encoder.clone(),
            error.clone(),
            options.system_audio,
            options.microphone,
            paused.clone(),
            audio_level.clone(),
        ))
    } else {
        None
    };

    Ok(ActiveRecording {
        control: Some(control),
        audio,
        encoder,
        error,
        frames,
        stop,
        paused,
        audio_level,
        audio_enabled,
        clock: PauseClock::new(),
        output_path: options.output,
    })
}

fn start_control(target: NativeTarget, flags: CaptureFlags, cursor: bool) -> Result<Control> {
    let cursor_setting = if cursor {
        CursorCaptureSettings::WithCursor
    } else {
        CursorCaptureSettings::WithoutCursor
    };

    match target {
        NativeTarget::Monitor(monitor) => start_with_fallback(monitor, flags, cursor_setting),
        NativeTarget::Window(window) => start_with_fallback(window, flags, cursor_setting),
    }
}

fn start_with_fallback<T>(
    item: T,
    flags: CaptureFlags,
    cursor: CursorCaptureSettings,
) -> Result<Control>
where
    T: Copy + TryInto<GraphicsCaptureItemType> + Send + 'static,
{
    let attempt = |cursor: CursorCaptureSettings,
                   border: DrawBorderSettings|
     -> std::result::Result<Control, GraphicsCaptureApiError<BoxError>> {
        CaptureHandler::start_free_threaded(Settings::new(
            item,
            cursor,
            border,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            flags.clone(),
        ))
    };

    match attempt(cursor, DrawBorderSettings::WithoutBorder) {
        Ok(control) => Ok(control),
        Err(first) => attempt(CursorCaptureSettings::Default, DrawBorderSettings::Default)
            .map_err(|second| anyhow::anyhow!("capture failed: {first} / fallback: {second}")),
    }
}

/// Captures a single frame of the target (optionally cropped to a region) and
/// writes it to `output` as a PNG.
pub fn screenshot(
    target: &CaptureTarget,
    region: Option<Region>,
    output: PathBuf,
) -> Result<PathBuf> {
    restore_if_minimized(target);
    let target = NativeTarget::from_target(target)?;
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create output directory {}", parent.display()))?;
    }

    let result: Arc<Mutex<Option<std::result::Result<PathBuf, String>>>> =
        Arc::new(Mutex::new(None));

    let region = region.and_then(|r| r.normalized(target.width(), target.height()));

    let flags = ScreenshotFlags {
        output: output.clone(),
        region,
        result: result.clone(),
    };

    let control = match target {
        NativeTarget::Monitor(monitor) => screenshot_with_fallback(monitor, flags),
        NativeTarget::Window(window) => screenshot_with_fallback(window, flags),
    }?;
    wait_for_frame(control, FRAME_TIMEOUT)?;

    let outcome = result.lock().take();
    match outcome {
        Some(Ok(path)) => Ok(path),
        Some(Err(err)) => bail!("{err}"),
        None => bail!("the screenshot could not be captured"),
    }
}

fn screenshot_with_fallback<T>(item: T, flags: ScreenshotFlags) -> Result<ScreenshotControl>
where
    T: Copy + TryInto<GraphicsCaptureItemType> + Send + 'static,
{
    let attempt =
        |cursor: CursorCaptureSettings,
         border: DrawBorderSettings|
         -> std::result::Result<ScreenshotControl, GraphicsCaptureApiError<BoxError>> {
            ScreenshotHandler::start_free_threaded(Settings::new(
                item,
                cursor,
                border,
                SecondaryWindowSettings::Default,
                MinimumUpdateIntervalSettings::Default,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                flags.clone(),
            ))
        };

    match attempt(
        CursorCaptureSettings::WithoutCursor,
        DrawBorderSettings::WithoutBorder,
    ) {
        Ok(control) => Ok(control),
        Err(first) => attempt(CursorCaptureSettings::Default, DrawBorderSettings::Default)
            .map_err(|second| anyhow::anyhow!("screenshot failed: {first} / fallback: {second}")),
    }
}

/// Capture a single frame as an RGBA snapshot (used for the region picker).
pub fn grab(target: &CaptureTarget) -> Result<PreviewFrame> {
    let target = NativeTarget::from_target(target)?;
    let result: Arc<Mutex<Option<std::result::Result<GrabFrame, String>>>> =
        Arc::new(Mutex::new(None));

    let flags = GrabFlags {
        region: None,
        result: result.clone(),
    };

    let control = match target {
        NativeTarget::Monitor(monitor) => grab_with_fallback(monitor, flags),
        NativeTarget::Window(window) => grab_with_fallback(window, flags),
    }?;
    wait_for_frame(control, FRAME_TIMEOUT)?;

    let outcome = result.lock().take();
    match outcome {
        Some(Ok(frame)) => {
            let mut rgba = frame.bgra;
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            Ok(PreviewFrame {
                width: frame.width,
                height: frame.height,
                rgba,
            })
        }
        Some(Err(err)) => bail!("{err}"),
        None => bail!("the preview could not be captured"),
    }
}

fn grab_with_fallback<T>(item: T, flags: GrabFlags) -> Result<GrabControl>
where
    T: Copy + TryInto<GraphicsCaptureItemType> + Send + 'static,
{
    let attempt = |cursor: CursorCaptureSettings,
                   border: DrawBorderSettings|
     -> std::result::Result<GrabControl, GraphicsCaptureApiError<BoxError>> {
        GrabHandler::start_free_threaded(Settings::new(
            item,
            cursor,
            border,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            flags.clone(),
        ))
    };

    match attempt(
        CursorCaptureSettings::WithoutCursor,
        DrawBorderSettings::WithoutBorder,
    ) {
        Ok(control) => Ok(control),
        Err(first) => attempt(CursorCaptureSettings::Default, DrawBorderSettings::Default)
            .map_err(|second| anyhow::anyhow!("preview failed: {first} / fallback: {second}")),
    }
}

/// Dark title bar whose caption colour matches the app header (Windows 10 20H1+ / 11).
pub fn style_title_bar(title: &str, rgb: [u8; 3]) {
    use windows::core::HSTRING;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    };
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    unsafe {
        let Ok(hwnd) = FindWindowW(None, &HSTRING::from(title)) else {
            return;
        };
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const std::ffi::c_void,
            4,
        );
        let color: u32 = rgb[0] as u32 | (rgb[1] as u32) << 8 | (rgb[2] as u32) << 16;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            &color as *const u32 as *const std::ffi::c_void,
            4,
        );
    }
}

/// Hides a window from screen capture (Windows 10 2004+), so on-screen
/// controls never appear in recordings. Returns true once applied.
pub fn exclude_from_capture(title: &str) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
    };
    // Debug builds: `SCRODER_CAPTURE_OWN_WINDOWS=1` keeps them in captures,
    // for interface snapshots.
    if cfg!(debug_assertions) && std::env::var_os("SCRODER_CAPTURE_OWN_WINDOWS").is_some() {
        return true;
    }
    unsafe {
        match FindWindowW(None, &HSTRING::from(title)) {
            Ok(hwnd) => SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok(),
            Err(_) => false,
        }
    }
}

/// Gives one of Scroder's windows its own taskbar button, apart from the main
/// window's, by setting its AppUserModelID. Pinning is turned off for it:
/// the button stands for a window of Scroder, not a program to start.
/// Returns true once applied.
pub fn set_taskbar_identity(title: &str, app_id: &str) -> bool {
    use std::mem::ManuallyDrop;
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Storage::EnhancedStorage::{
        PKEY_AppUserModel_ID, PKEY_AppUserModel_PreventPinning,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Variant::{VT_BOOL, VT_LPWSTR};
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

    unsafe {
        let Ok(hwnd) = FindWindowW(None, &HSTRING::from(title)) else {
            return false;
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != std::process::id() {
            return false;
        }
        let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd) else {
            return false;
        };
        // The values borrow Rust memory, so they are never cleared through
        // `PropVariantClear` (ManuallyDrop).
        let mut wide: Vec<u16> = app_id.encode_utf16().chain(Some(0)).collect();
        let value = |vt, inner: PROPVARIANT_0_0_0| {
            ManuallyDrop::new(PROPVARIANT {
                Anonymous: PROPVARIANT_0 {
                    Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                        vt,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: inner,
                    }),
                },
            })
        };
        let id = value(
            VT_LPWSTR,
            PROPVARIANT_0_0_0 {
                pwszVal: PWSTR(wide.as_mut_ptr()),
            },
        );
        let no_pin = value(
            VT_BOOL,
            PROPVARIANT_0_0_0 {
                boolVal: windows::Win32::Foundation::VARIANT_TRUE,
            },
        );
        let ok = store.SetValue(&PKEY_AppUserModel_PreventPinning, &*no_pin).is_ok()
            && store.SetValue(&PKEY_AppUserModel_ID, &*id).is_ok();
        ok && store.Commit().is_ok()
    }
}

pub fn set_dpi_awareness() {
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn has_saved_portal_source(_window: bool) -> bool {
    false
}

pub fn pick_portal_source(_window: bool, _cursor: bool) -> Result<(u32, u32)> {
    bail!("portal source picker is only supported on Linux Wayland");
}
