//! Reads the pointer, the mouse buttons and the keyboard while recording, for
//! the editor's cursor, zooms and key overlays (see `track.rs`).
//!
//! Everything is polled, so nothing is hooked into other programs: the
//! cursor position and shape, the button states, which keys are down, and
//! the program in front.

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, MAPVK_VK_TO_CHAR,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorInfo, GetForegroundWindow, GetWindowThreadProcessId, LoadCursorW, CURSORINFO,
    CURSOR_SHOWING, HCURSOR, IDC_ARROW, IDC_HAND, IDC_IBEAM,
};

use crate::track::{CursorKind, InputSample, KeyId};

pub struct InputPoller {
    arrow: Option<HCURSOR>,
    beam: Option<HCURSOR>,
    hand: Option<HCURSOR>,
}

impl InputPoller {
    /// Whether the input can be read on this system.
    pub fn available() -> bool {
        true
    }

    pub fn new() -> Option<Self> {
        let load = |id| unsafe { LoadCursorW(None, id).ok() };
        Some(Self {
            arrow: load(IDC_ARROW),
            beam: load(IDC_IBEAM),
            hand: load(IDC_HAND),
        })
    }

    pub fn sample(&mut self) -> InputSample {
        let mut sample = InputSample::default();
        let mut info = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut info) }.is_ok() {
            let POINT { x, y } = info.ptScreenPos;
            sample.cursor = Some((x, y));
            sample.visible = info.flags.0 & CURSOR_SHOWING.0 != 0;
            let shape = info.hCursor;
            sample.kind = if Some(shape) == self.beam {
                CursorKind::Text
            } else if Some(shape) == self.hand {
                CursorKind::Hand
            } else {
                let _ = self.arrow;
                CursorKind::Arrow
            };
        }
        let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0;
        // VK_LBUTTON, VK_RBUTTON, VK_MBUTTON.
        sample.buttons = down(0x01) as u8 | (down(0x02) as u8) << 1 | (down(0x04) as u8) << 2;
        for vk in 0x08..=0xFEi32 {
            if !down(vk) {
                continue;
            }
            if let Some(key) = key_id(vk) {
                if !sample.keys.contains(&key) {
                    sample.keys.push(key);
                }
            }
        }
        sample
    }

    /// The name of the program in front, such as "chrome" or "Code".
    pub fn foreground_app(&mut self) -> Option<String> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == std::process::id() {
                return None;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buffer = [0u16; 1024];
            let mut len = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(process);
            if !ok {
                return None;
            }
            let path = String::from_utf16_lossy(&buffer[..len as usize]);
            std::path::Path::new(&path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
        }
    }

    /// Where a window is on the screen, in physical pixels.
    pub fn window_area(&mut self, id: u64) -> Option<(i32, i32, u32, u32)> {
        let hwnd = HWND(id as usize as *mut std::ffi::c_void);
        let mut rect = RECT::default();
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut rect as *mut RECT as *mut std::ffi::c_void,
                std::mem::size_of::<RECT>() as u32,
            )
            .ok()?;
        }
        let w = (rect.right - rect.left).max(0) as u32;
        let h = (rect.bottom - rect.top).max(0) as u32;
        (w > 0 && h > 0).then_some((rect.left, rect.top, w, h))
    }
}

fn key_id(vk: i32) -> Option<KeyId> {
    Some(match vk {
        // The generic Shift, Ctrl and Alt codes also report the left and
        // right keys; the side-specific codes are skipped.
        0x10 => KeyId::Shift,
        0x11 => KeyId::Ctrl,
        0x12 => KeyId::Alt,
        0x5B | 0x5C => KeyId::Meta,
        0x08 => KeyId::Named("Backspace"),
        0x09 => KeyId::Named("Tab"),
        0x0D => KeyId::Named("Enter"),
        0x1B => KeyId::Named("Esc"),
        0x20 => KeyId::Named("Space"),
        0x21 => KeyId::Named("Page Up"),
        0x22 => KeyId::Named("Page Down"),
        0x23 => KeyId::Named("End"),
        0x24 => KeyId::Named("Home"),
        0x25 => KeyId::Named("←"),
        0x26 => KeyId::Named("↑"),
        0x27 => KeyId::Named("→"),
        0x28 => KeyId::Named("↓"),
        0x2D => KeyId::Named("Insert"),
        0x2E => KeyId::Named("Delete"),
        0x30..=0x39 | 0x41..=0x5A => KeyId::Char(vk as u8 as char),
        0x60..=0x69 => KeyId::Char((b'0' + (vk - 0x60) as u8) as char),
        0x70..=0x87 => KeyId::Function((vk - 0x6F) as u8),
        0xBA..=0xE2 => {
            let c = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_CHAR) } & 0xFFFF;
            char::from_u32(c)
                .filter(|c| !c.is_control())
                .map(KeyId::Char)?
        }
        _ => return None,
    })
}
