//! Scroder's icons.
//!
//! The icons come from the Phosphor icon font (MIT license, bundled in
//! `resources/fonts`): solid shapes from its filled weight, and line symbols
//! (arrows, plus, close, check and the like) from its bold weight, so they
//! stay crisp and readable on the dark surfaces. The window controls of the
//! title bar are thin lines drawn here instead, to match the system's own,
//! and so are the Mark In and Mark Out brackets, which Phosphor lacks.

use egui::{pos2, vec2, Color32, FontFamily, FontId, Painter, Rect, Stroke, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Icon {
    Monitor,
    Window,
    Region,
    Crop,
    Film,
    Sliders,
    Chip,
    Speaker,
    Microphone,
    Cursor,
    Camera,
    Timer,
    Hourglass,
    Folder,
    Refresh,
    Record,
    Stop,
    Pause,
    Play,
    Screenshot,
    Image,
    Trash,
    Check,
    Open,
    Keyboard,
    Alert,
    Close,
    Bolt,
    Mirror,
    Corner,
    Info,
    Copy,
    Scissors,
    Undo,
    Redo,
    Plus,
    Minus,
    SkipStart,
    SkipEnd,
    StepBack,
    StepForward,
    Export,
    Import,
    Mute,
    Fit,
    Duplicate,
    Edit,
    Save,
    Snap,
    Lock,
    Unlock,
    WinMinimize,
    WinMaximize,
    WinRestore,
    /// Mark In and Mark Out: a bracket with a dot, drawn here.
    MarkIn,
    MarkOut,
    TrackSelect,
    Eye,
    EyeOff,
    Link,
    Marker,
    Stopwatch,
}

/// Font family of the bold (line) icons.
pub fn bold() -> FontFamily {
    FontFamily::Name("icons-bold".into())
}

/// Font family of the filled icons.
pub fn filled() -> FontFamily {
    FontFamily::Name("icons-fill".into())
}

/// The glyph for `icon`, and whether it comes from the filled weight
/// (otherwise the bold one).
fn glyph(icon: Icon) -> Option<(char, bool)> {
    let (code, fill) = match icon {
        Icon::Monitor => (0xE32E, true),
        Icon::Window => (0xE5DA, true),
        Icon::Region => (0xE69A, false),
        Icon::Crop => (0xE1D4, false),
        Icon::Film => (0xE792, false),
        Icon::Sliders => (0xE434, true),
        Icon::Chip => (0xE610, true),
        Icon::Speaker => (0xE44A, true),
        Icon::Microphone => (0xE326, true),
        Icon::Cursor => (0xE1DC, true),
        Icon::Camera => (0xE4DA, true),
        Icon::Timer => (0xED2C, true),
        Icon::Hourglass => (0xE2B2, true),
        Icon::Folder => (0xE24A, true),
        Icon::Refresh => (0xE036, false),
        Icon::Record => (0xE3EE, true),
        Icon::Stop => (0xE46C, true),
        Icon::Pause => (0xE39E, true),
        Icon::Play => (0xE3D0, true),
        Icon::Screenshot => (0xE10E, true),
        Icon::Image => (0xE2CA, true),
        Icon::Trash => (0xE4A6, true),
        Icon::Check => (0xE182, false),
        Icon::Open => (0xE5DE, true),
        Icon::Keyboard => (0xE2D8, true),
        Icon::Alert => (0xE4E0, true),
        Icon::Close => (0xE4F6, false),
        Icon::Bolt => (0xE2DE, true),
        Icon::Mirror => (0xED6A, false),
        Icon::Corner => (0xE64C, false),
        Icon::Info => (0xE2CE, true),
        Icon::Copy => (0xE1CA, true),
        Icon::Scissors => (0xEAE0, false),
        Icon::Undo => (0xE08A, false),
        Icon::Redo => (0xE08C, false),
        Icon::Plus => (0xE3D4, false),
        Icon::Minus => (0xE32A, false),
        Icon::SkipStart => (0xE5A4, true),
        Icon::SkipEnd => (0xE5A6, true),
        Icon::StepBack => (0xE138, false),
        Icon::StepForward => (0xE13A, false),
        Icon::Export => (0xEAF0, true),
        Icon::Import => (0xE20C, true),
        Icon::Mute => (0xE45A, true),
        Icon::Fit => (0xE1D0, false),
        Icon::Duplicate => (0xE1CC, true),
        Icon::Edit => (0xE3B4, true),
        Icon::Save => (0xE248, true),
        Icon::Snap => (0xE680, true),
        Icon::Lock => (0xE308, true),
        Icon::Unlock => (0xE30A, true),
        Icon::TrackSelect => (0xE064, true),
        Icon::Eye => (0xE220, true),
        Icon::EyeOff => (0xE224, true),
        Icon::Link => (0xE2E2, false),
        Icon::Marker => (0xE0EA, true),
        Icon::Stopwatch => (0xE19A, false),
        Icon::WinMinimize
        | Icon::WinMaximize
        | Icon::WinRestore
        | Icon::MarkIn
        | Icon::MarkOut => return None,
    };
    char::from_u32(code).map(|c| (c, fill))
}

/// Paints `icon` centred in `rect`, as large as its shorter side.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let rect = Rect::from_center_size(rect.center(), Vec2::splat(side));
    match glyph(icon) {
        Some((ch, fill)) => {
            let family = if fill { filled() } else { bold() };
            let galley = painter.layout_no_wrap(ch.to_string(), FontId::new(side, family), color);
            // Phosphor draws every icon inside a square em box: centre that
            // box, not the line (which also holds the font's line gap).
            let size = galley.size();
            let top = rect.center().y - size.y / 2.0 + side * GLYPH_SHIFT;
            painter.galley(pos2(rect.center().x - size.x / 2.0, top), galley, color);
        }
        None => paint_window_control(painter, rect, icon, color),
    }
}

/// How far the em box sits above the centre of the font's line, as a share
/// of the font size.
const GLYPH_SHIFT: f32 = 0.0;

/// The title bar's minimize, maximize and restore symbols: hairlines, as the
/// system draws them.
fn paint_window_control(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width() / 24.0;
    let stroke = Stroke::new((1.2 * s).clamp(1.0, 1.6), color);
    let p = |x: f32, y: f32| rect.min + vec2(x * s, y * s);
    match icon {
        Icon::WinMinimize => {
            painter.line_segment([p(5.5, 12.0), p(18.5, 12.0)], stroke);
        }
        Icon::WinMaximize => {
            painter.rect_stroke(
                Rect::from_min_max(p(5.5, 5.5), p(18.5, 18.5)),
                1.5 * s,
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        Icon::WinRestore => {
            painter.rect_stroke(
                Rect::from_min_max(p(4.5, 8.0), p(15.5, 19.0)),
                1.2 * s,
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.line(
                vec![p(8.0, 8.0), p(8.0, 5.0), p(19.0, 5.0), p(19.0, 16.0), p(15.5, 16.0)],
                stroke,
            );
        }
        Icon::MarkIn | Icon::MarkOut => {
            let bold = Stroke::new((2.2 * s).max(1.5), color);
            let flip = |x: f32| if icon == Icon::MarkIn { x } else { 24.0 - x };
            painter.line(
                vec![p(flip(13.0), 4.0), p(flip(7.0), 4.0), p(flip(7.0), 20.0), p(flip(13.0), 20.0)],
                bold,
            );
            painter.circle_filled(p(flip(15.5), 12.0), 2.2 * s, color);
        }
        _ => {}
    }
}
