//! Scroder's icons.
//!
//! They come from `resources/fonts/ScroderIcons.ttf`, which
//! `scripts/make_icon_font.py` builds from the SVG files in
//! `resources/icons`: Lucide icons for general actions, and Scroder's own
//! drawings for the editing tools, the transport and the track headers, all
//! with the same stroke. The window controls of the title bar are thin lines
//! drawn here instead, to match the system's own.

use egui::{vec2, Color32, FontFamily, FontId, Painter, Rect, Stroke, Vec2};

use crate::icon_glyphs as g;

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
    MicrophoneOff,
    Video,
    VideoOff,
    SpeakerOff,
    Restart,
    Done,
    Cursor,
    Camera,
    Timer,
    Hourglass,
    Folder,
    FolderOpen,
    Home,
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
    Razor,
    Ripple,
    Hand,
    Text,
    Menu,
    Settings,
    Search,
    ChevronDown,
    ChevronRight,
    Headphones,
    TrackMic,
    Keyframe,
    KeyframeFilled,
    KeyPrevious,
    KeyNext,
    Fx,
    Lift,
    Extract,
    Insert,
    Overwrite,
    ZoomIn,
    ZoomOut,
    More,
}

/// Font family of the icons.
pub fn family() -> FontFamily {
    FontFamily::Name("icons".into())
}

/// The glyph for `icon`, or `None` for the ones drawn here.
fn glyph(icon: Icon) -> Option<char> {
    Some(match icon {
        Icon::Monitor => g::MONITOR,
        Icon::Window => g::APP_WINDOW,
        Icon::Region => g::SQUARE_DASHED,
        Icon::Crop => g::CROP,
        Icon::Film => g::FILM,
        Icon::Sliders => g::SLIDERS,
        Icon::Chip => g::CPU,
        Icon::Speaker => g::VOLUME,
        Icon::Microphone => g::MIC,
        Icon::MicrophoneOff => g::MIC_OFF,
        Icon::Video => g::VIDEO,
        Icon::VideoOff => g::VIDEO_OFF,
        Icon::SpeakerOff => g::VOLUME_OFF,
        Icon::Restart => g::ROTATE_CCW,
        Icon::Done => g::CIRCLE_CHECK,
        Icon::Cursor => g::SELECTION_ARROW,
        Icon::Camera => g::WEBCAM,
        Icon::Timer | Icon::Stopwatch => g::TIMER,
        Icon::Hourglass => g::HOURGLASS,
        Icon::Folder => g::FOLDER,
        Icon::FolderOpen => g::FOLDER_OPEN,
        Icon::Home => g::HOUSE,
        Icon::Refresh => g::REFRESH,
        Icon::Record => g::RECORD,
        Icon::Stop => g::STOP,
        Icon::Pause => g::PAUSE,
        Icon::Play => g::PLAY,
        Icon::Screenshot => g::CAMERA,
        Icon::Image => g::IMAGE,
        Icon::Trash => g::TRASH,
        Icon::Check => g::CHECK,
        Icon::Open => g::EXTERNAL_LINK,
        Icon::Keyboard => g::KEYBOARD,
        Icon::Alert => g::WARNING,
        Icon::Close => g::X,
        Icon::Bolt => g::ZAP,
        Icon::Mirror => g::FLIP_HORIZONTAL,
        Icon::Corner => g::PICTURE_IN_PICTURE,
        Icon::Info => g::INFO,
        Icon::Copy => g::COPY,
        Icon::Scissors => g::SCISSORS,
        Icon::Undo => g::UNDO,
        Icon::Redo => g::REDO,
        Icon::Plus => g::PLUS,
        Icon::Minus => g::MINUS,
        Icon::SkipStart => g::GO_TO_IN,
        Icon::SkipEnd => g::GO_TO_OUT,
        Icon::StepBack => g::STEP_BACK,
        Icon::StepForward => g::STEP_FORWARD,
        Icon::Export => g::UPLOAD,
        Icon::Import => g::DOWNLOAD,
        Icon::Mute => g::VOLUME_OFF,
        Icon::Fit => g::MAXIMIZE,
        Icon::Duplicate => g::COPY_PLUS,
        Icon::Edit => g::PENCIL,
        Icon::Save => g::SAVE,
        Icon::Snap => g::MAGNET,
        Icon::Lock => g::LOCK,
        Icon::Unlock => g::LOCK_OPEN,
        Icon::MarkIn => g::MARK_IN,
        Icon::MarkOut => g::MARK_OUT,
        Icon::TrackSelect => g::TRACK_SELECT_FORWARD,
        Icon::Eye => g::EYE,
        Icon::EyeOff => g::EYE_OFF,
        Icon::Link => g::LINK,
        Icon::Marker => g::MARKER,
        Icon::Razor => g::RAZOR,
        Icon::Ripple => g::RIPPLE_EDIT,
        Icon::Hand => g::HAND,
        Icon::Text => g::TYPE,
        Icon::Menu => g::MENU,
        Icon::Settings => g::SETTINGS,
        Icon::Search => g::SEARCH,
        Icon::ChevronDown => g::CHEVRON_DOWN,
        Icon::ChevronRight => g::CHEVRON_RIGHT,
        Icon::Headphones => g::HEADPHONES,
        Icon::TrackMic => g::TRACK_MIC,
        Icon::Keyframe => g::KEY,
        Icon::KeyframeFilled => g::KEY_FILLED,
        Icon::KeyPrevious => g::KEY_PREVIOUS,
        Icon::KeyNext => g::KEY_NEXT,
        Icon::Fx => g::FX,
        Icon::Lift => g::LIFT_CLIP,
        Icon::Extract => g::EXTRACT_CLIP,
        Icon::Insert => g::INSERT_CLIP,
        Icon::Overwrite => g::OVERWRITE_CLIP,
        Icon::ZoomIn => g::ZOOM_IN,
        Icon::ZoomOut => g::ZOOM_OUT,
        Icon::More => g::ELLIPSIS,
        Icon::WinMinimize | Icon::WinMaximize | Icon::WinRestore => return None,
    })
}

/// Paints `icon` centred in `rect`, as large as its shorter side.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let rect = Rect::from_center_size(rect.center(), Vec2::splat(side));
    match glyph(icon) {
        Some(ch) => {
            // Every glyph fills its em box, and the font's line is that box.
            let galley = painter.layout_no_wrap(ch.to_string(), FontId::new(side, family()), color);
            let size = galley.size();
            painter.galley(rect.center() - size / 2.0, galley, color);
        }
        None => paint_window_control(painter, rect, icon, color),
    }
}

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
        _ => {}
    }
}
