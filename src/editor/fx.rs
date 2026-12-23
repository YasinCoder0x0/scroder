//! Clip effects, keyframes and transitions, and their FFmpeg filter chains.
//!
//! Everything here is plain data (saved in `.srproj` files) plus pure
//! functions that turn it into FFmpeg filter syntax, so preview and export
//! render exactly the same picture and sound.

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Keyframes
// ---------------------------------------------------------------------------

/// Interpolation from a keyframe to the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ease {
    #[default]
    Linear,
    /// Ease in and out (smoothstep).
    Smooth,
    EaseIn,
    EaseOut,
    /// Keep the value until the next keyframe.
    Hold,
}

impl Ease {
    pub const ALL: [Ease; 5] = [
        Ease::Linear,
        Ease::Smooth,
        Ease::EaseIn,
        Ease::EaseOut,
        Ease::Hold,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Ease::Linear => "Linear",
            Ease::Smooth => "Ease In/Out",
            Ease::EaseIn => "Ease In",
            Ease::EaseOut => "Ease Out",
            Ease::Hold => "Hold",
        }
    }

    fn apply(self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Ease::Linear => u,
            Ease::Smooth => u * u * (3.0 - 2.0 * u),
            Ease::EaseIn => u * u,
            Ease::EaseOut => u * (2.0 - u),
            Ease::Hold => 0.0,
        }
    }

    /// The same curve as an FFmpeg expression of `u` (already clamped).
    fn expr(self, u: &str) -> String {
        match self {
            Ease::Linear => u.to_string(),
            Ease::Smooth => format!("({u})*({u})*(3-2*({u}))"),
            Ease::EaseIn => format!("({u})*({u})"),
            Ease::EaseOut => format!("({u})*(2-({u}))"),
            Ease::Hold => "0".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Seconds from the start of the clip on the timeline.
    pub t: f32,
    pub v: f32,
    #[serde(default)]
    pub ease: Ease,
}

/// A parameter that is either constant or animated with keyframes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anim {
    pub value: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
}

impl Anim {
    pub const fn new(value: f32) -> Self {
        Self {
            value,
            keys: Vec::new(),
        }
    }

    pub fn animated(&self) -> bool {
        !self.keys.is_empty()
    }

    /// Value at `t` seconds into the clip.
    pub fn at(&self, t: f64) -> f32 {
        let keys = &self.keys;
        match keys.len() {
            0 => self.value,
            1 => keys[0].v,
            _ => {
                if t <= keys[0].t as f64 {
                    return keys[0].v;
                }
                for pair in keys.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if t < b.t as f64 {
                        let span = (b.t - a.t).max(1e-6) as f64;
                        let u = a.ease.apply((t - a.t as f64) / span);
                        return (a.v as f64 + (b.v - a.v) as f64 * u) as f32;
                    }
                }
                keys[keys.len() - 1].v
            }
        }
    }

    /// FFmpeg expression for the value, where `time` is an expression giving
    /// seconds into the clip.
    pub fn expr(&self, time: &str) -> String {
        let keys = &self.keys;
        if keys.len() < 2 {
            return num(self.at(0.0) as f64);
        }
        let mut out = num(keys[keys.len() - 1].v as f64);
        for pair in keys.windows(2).rev() {
            let (a, b) = (pair[0], pair[1]);
            let span = (b.t - a.t).max(1e-6) as f64;
            let u = format!("clip(({time}-{})/{},0,1)", num(a.t as f64), num(span));
            let segment = format!(
                "{}+{}*{}",
                num(a.v as f64),
                num((b.v - a.v) as f64),
                a.ease.expr(&u)
            );
            out = format!("if(lt({time},{}),{segment},{out})", num(b.t as f64));
        }
        format!(
            "if(lt({time},{}),{},{out})",
            num(keys[0].t as f64),
            num(keys[0].v as f64)
        )
    }

    /// Adds or replaces the keyframe at `t` (seconds into the clip).
    pub fn set_key(&mut self, t: f32, v: f32) {
        if let Some(key) = self.keys.iter_mut().find(|k| (k.t - t).abs() < 1.0 / 120.0) {
            key.v = v;
        } else {
            let ease = self.keys.first().map(|k| k.ease).unwrap_or_default();
            self.keys.push(Key { t, v, ease });
            self.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
        }
        self.value = v;
    }

    pub fn remove_key_near(&mut self, t: f32) -> bool {
        let before = self.keys.len();
        self.keys.retain(|k| (k.t - t).abs() >= 1.0 / 120.0);
        if self.keys.is_empty() {
            self.value = self.at(t as f64);
        }
        self.keys.len() != before
    }

    pub fn key_near(&self, t: f32) -> Option<usize> {
        self.keys.iter().position(|k| (k.t - t).abs() < 1.0 / 120.0)
    }

    /// Sets the value at `t`: updates the keyframe there when animated,
    /// otherwise the constant value.
    pub fn set_at(&mut self, t: f32, v: f32) {
        if self.animated() {
            self.set_key(t, v);
        } else {
            self.value = v;
        }
    }

    /// Moves keyframes when the clip start moves by `delta` seconds of clip time.
    pub fn shift_keys(&mut self, delta: f32) {
        for key in &mut self.keys {
            key.t -= delta;
        }
        self.keys.retain(|k| k.t >= -1e-3);
    }
}

/// Formats a number for an FFmpeg expression or option.
pub fn num(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let text = format!("{v:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-0" {
        "0".into()
    } else {
        text.to_string()
    }
}

// ---------------------------------------------------------------------------
// Color
// ---------------------------------------------------------------------------

/// A creative look applied on top of the basic correction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    #[default]
    None,
    BlackAndWhite,
    Sepia,
    Warm,
    Cool,
    Vintage,
    TealOrange,
    Faded,
    Vivid,
    Noir,
}

impl Look {
    pub const ALL: [Look; 10] = [
        Look::None,
        Look::BlackAndWhite,
        Look::Sepia,
        Look::Warm,
        Look::Cool,
        Look::Vintage,
        Look::TealOrange,
        Look::Faded,
        Look::Vivid,
        Look::Noir,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Look::None => "None",
            Look::BlackAndWhite => "Black & White",
            Look::Sepia => "Sepia",
            Look::Warm => "Warm",
            Look::Cool => "Cool",
            Look::Vintage => "Vintage",
            Look::TealOrange => "Teal & Orange",
            Look::Faded => "Faded Film",
            Look::Vivid => "Vivid",
            Look::Noir => "Noir",
        }
    }

    /// The look at full strength, as a filter chain.
    fn filters(self) -> Option<&'static str> {
        Some(match self {
            Look::None => return None,
            Look::BlackAndWhite => "hue=s=0",
            Look::Sepia => "colorchannelmixer=.393:.769:.189:0:.349:.686:.168:0:.272:.534:.131",
            Look::Warm => "colorbalance=rs=.08:gs=.02:bs=-.08:rm=.06:bm=-.06:rh=.04:bh=-.04",
            Look::Cool => "colorbalance=rs=-.06:bs=.08:rm=-.05:bm=.07:rh=-.03:bh=.05",
            Look::Vintage => "curves=preset=vintage",
            Look::TealOrange => {
                "colorbalance=rs=-.12:gs=.02:bs=.14:rm=.02:rh=.14:gh=.04:bh=-.12,eq=saturation=1.15"
            }
            Look::Faded => "curves=m='0/0.12 0.5/0.52 1/0.9',eq=saturation=0.8",
            Look::Vivid => "eq=saturation=1.45:contrast=1.08",
            Look::Noir => "hue=s=0,curves=m='0/0 0.3/0.18 0.7/0.82 1/1'",
        })
    }
}

/// Basic color correction (in the spirit of a colorist's "Basic" panel).
/// All values are 0 at neutral; most range -100..100.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorFx {
    /// Stops, -4..4.
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    /// Warm (+) / cool (-).
    pub temperature: f32,
    /// Magenta (+) / green (-).
    pub tint: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub look: Look,
    /// 0..100.
    pub look_amount: f32,
    /// A `.cube` 3D LUT file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lut: Option<String>,
}

impl Default for ColorFx {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            look: Look::None,
            look_amount: 100.0,
            lut: None,
        }
    }
}

impl ColorFx {
    pub fn is_neutral(&self) -> bool {
        *self
            == ColorFx {
                look_amount: self.look_amount,
                ..ColorFx::default()
            }
            && (self.look == Look::None || self.look_amount <= 0.0)
    }

    fn filters(&self, out: &mut Vec<String>) {
        if self.exposure.abs() > 1e-3 {
            out.push(format!("exposure=exposure={}", num(self.exposure as f64)));
        }
        let contrast = 1.0 + self.contrast as f64 / 100.0 * 0.6;
        let saturation = 1.0 + self.saturation as f64 / 100.0;
        if (contrast - 1.0).abs() > 1e-3 || (saturation - 1.0).abs() > 1e-3 {
            out.push(format!(
                "eq=contrast={}:saturation={}",
                num(contrast.max(0.0)),
                num(saturation.max(0.0))
            ));
        }
        // Tone curve: blacks, shadows, highlights and whites move four
        // points of the master curve.
        if [self.blacks, self.shadows, self.highlights, self.whites]
            .iter()
            .any(|v| v.abs() > 1e-3)
        {
            let point = |x: f64, delta: f32, reach: f64| {
                let y = (x + delta as f64 / 100.0 * reach).clamp(0.0, 1.0);
                format!("{}/{}", num(x), num(y))
            };
            out.push(format!(
                "curves=m='{} {} 0.5/0.5 {} {}'",
                point(0.0, self.blacks, 0.15),
                point(0.25, self.shadows, 0.15),
                point(0.75, self.highlights, 0.15),
                point(1.0, self.whites, 0.15),
            ));
        }
        if self.temperature.abs() > 1e-3 || self.tint.abs() > 1e-3 {
            let warm = self.temperature as f64 / 100.0 * 0.25;
            let tint = self.tint as f64 / 100.0 * 0.2;
            out.push(format!(
                "colorbalance=rs={r}:gs={g}:bs={b}:rm={r}:gm={g}:bm={b}:rh={rh}:gh={gh}:bh={bh}",
                r = num(warm),
                g = num(-tint),
                b = num(-warm),
                rh = num(warm * 0.5),
                gh = num(-tint * 0.5),
                bh = num(-warm * 0.5),
            ));
        }
        if self.vibrance.abs() > 1e-3 {
            out.push(format!(
                "vibrance=intensity={}",
                num((self.vibrance as f64 / 100.0).clamp(-2.0, 2.0))
            ));
        }
        if let Some(look) = self.look.filters() {
            let amount = (self.look_amount as f64 / 100.0).clamp(0.0, 1.0);
            if amount >= 0.999 {
                out.push(look.to_string());
            } else if amount > 0.001 {
                // Blend the look with the ungraded picture.
                out.push(format!(
                    "split[lk0][lk1];[lk1]{look}[lk2];[lk0][lk2]blend=all_mode=normal:all_opacity={}",
                    num(amount)
                ));
            }
        }
        if let Some(lut) = &self.lut {
            out.push(format!("lut3d=file='{}'", escape_path(lut)));
        }
    }
}

/// Escapes a file path for use inside a quoted filter option.
pub fn escape_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    path.replace(':', "\\\\:").replace('\'', "\\\\\\'")
}

// ---------------------------------------------------------------------------
// Video effects
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectKind {
    GaussianBlur,
    Sharpen,
    Vignette,
    Pixelate,
    FilmGrain,
    Denoise,
    Glow,
    ChromaKey,
    Invert,
    MirrorHorizontal,
    EdgeDetect,
    Posterize,
}

/// One adjustable value of an effect.
pub struct ParamSpec {
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub suffix: &'static str,
}

const fn param(
    label: &'static str,
    min: f32,
    max: f32,
    default: f32,
    suffix: &'static str,
) -> ParamSpec {
    ParamSpec {
        label,
        min,
        max,
        default,
        suffix,
    }
}

impl EffectKind {
    pub const ALL: [EffectKind; 12] = [
        EffectKind::GaussianBlur,
        EffectKind::Sharpen,
        EffectKind::Vignette,
        EffectKind::Glow,
        EffectKind::ChromaKey,
        EffectKind::Pixelate,
        EffectKind::FilmGrain,
        EffectKind::Denoise,
        EffectKind::Posterize,
        EffectKind::EdgeDetect,
        EffectKind::Invert,
        EffectKind::MirrorHorizontal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EffectKind::GaussianBlur => "Gaussian Blur",
            EffectKind::Sharpen => "Sharpen",
            EffectKind::Vignette => "Vignette",
            EffectKind::Pixelate => "Pixelate (Mosaic)",
            EffectKind::FilmGrain => "Film Grain",
            EffectKind::Denoise => "Video Denoise",
            EffectKind::Glow => "Glow",
            EffectKind::ChromaKey => "Chroma Key (Green Screen)",
            EffectKind::Invert => "Invert Colors",
            EffectKind::MirrorHorizontal => "Mirror",
            EffectKind::EdgeDetect => "Find Edges",
            EffectKind::Posterize => "Posterize",
        }
    }

    pub fn category(self) -> &'static str {
        match self {
            EffectKind::GaussianBlur | EffectKind::Sharpen | EffectKind::Denoise => {
                "Blur & Sharpen"
            }
            EffectKind::Vignette | EffectKind::Glow | EffectKind::FilmGrain => "Stylize",
            EffectKind::ChromaKey => "Keying",
            EffectKind::Pixelate
            | EffectKind::Posterize
            | EffectKind::EdgeDetect
            | EffectKind::Invert => "Stylize",
            EffectKind::MirrorHorizontal => "Transform",
        }
    }

    pub fn params(self) -> &'static [ParamSpec] {
        const BLUR: [ParamSpec; 1] = [param("Blurriness", 0.0, 100.0, 15.0, "")];
        const SHARPEN: [ParamSpec; 1] = [param("Amount", 0.0, 100.0, 40.0, "%")];
        const VIGNETTE: [ParamSpec; 1] = [param("Amount", 0.0, 100.0, 50.0, "%")];
        const PIXELATE: [ParamSpec; 1] = [param("Block Size", 2.0, 100.0, 16.0, " px")];
        const GRAIN: [ParamSpec; 1] = [param("Amount", 0.0, 100.0, 25.0, "%")];
        const DENOISE: [ParamSpec; 1] = [param("Strength", 0.0, 100.0, 40.0, "%")];
        const GLOW: [ParamSpec; 2] = [
            param("Intensity", 0.0, 100.0, 40.0, "%"),
            param("Radius", 1.0, 100.0, 20.0, ""),
        ];
        const KEY: [ParamSpec; 2] = [
            param("Similarity", 1.0, 100.0, 18.0, "%"),
            param("Edge Softness", 0.0, 100.0, 8.0, "%"),
        ];
        const POSTERIZE: [ParamSpec; 1] = [param("Levels", 2.0, 16.0, 5.0, "")];
        const NONE: [ParamSpec; 0] = [];
        match self {
            EffectKind::GaussianBlur => &BLUR,
            EffectKind::Sharpen => &SHARPEN,
            EffectKind::Vignette => &VIGNETTE,
            EffectKind::Pixelate => &PIXELATE,
            EffectKind::FilmGrain => &GRAIN,
            EffectKind::Denoise => &DENOISE,
            EffectKind::Glow => &GLOW,
            EffectKind::ChromaKey => &KEY,
            EffectKind::Posterize => &POSTERIZE,
            EffectKind::Invert | EffectKind::MirrorHorizontal | EffectKind::EdgeDetect => &NONE,
        }
    }

    pub fn has_color(self) -> bool {
        self == EffectKind::ChromaKey
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub kind: EffectKind,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub values: Vec<f32>,
    #[serde(default = "green")]
    pub color: [u8; 3],
}

fn yes() -> bool {
    true
}

fn green() -> [u8; 3] {
    [0, 255, 0]
}

impl Effect {
    pub fn new(kind: EffectKind) -> Self {
        Self {
            kind,
            enabled: true,
            values: kind.params().iter().map(|p| p.default).collect(),
            color: green(),
        }
    }

    pub fn value(&self, index: usize) -> f32 {
        self.values
            .get(index)
            .copied()
            .or_else(|| self.kind.params().get(index).map(|p| p.default))
            .unwrap_or(0.0)
    }

    /// Filter chain for the clip's own frame, in its pixels: a preview
    /// shrinks the picture only afterwards, so it looks like the export.
    fn filters(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let a = self.value(0) as f64;
        let b = self.value(1) as f64;
        Some(match self.kind {
            EffectKind::GaussianBlur => {
                if a <= 0.0 {
                    return None;
                }
                format!("gblur=sigma={}", num((a * 0.4).max(0.1)))
            }
            EffectKind::Sharpen => format!("unsharp=5:5:{}", num(a / 100.0 * 2.5)),
            EffectKind::Vignette => format!("vignette=angle={}", num(0.2 + a / 100.0 * 0.9)),
            EffectKind::Pixelate => {
                let block = a.round().max(2.0) as u32;
                format!(
                    "scale=iw/{block}:ih/{block}:flags=neighbor,scale=iw*{block}:ih*{block}:flags=neighbor"
                )
            }
            EffectKind::FilmGrain => format!("noise=alls={}:allf=t", num(a * 0.4)),
            EffectKind::Denoise => {
                let s = a / 100.0 * 8.0;
                format!("hqdn3d={}:{}:{}:{}", num(s), num(s * 0.75), num(s * 1.5), num(s * 1.1))
            }
            EffectKind::Glow => format!(
                "split[gl0][gl1];[gl1]gblur=sigma={}[gl2];[gl0][gl2]blend=all_mode=screen:all_opacity={}",
                num((b * 0.5).max(0.5)),
                num((a / 100.0).clamp(0.0, 1.0))
            ),
            EffectKind::ChromaKey => {
                let [r, g, bl] = self.color;
                format!(
                    "format=yuva420p,chromakey=color=0x{r:02X}{g:02X}{bl:02X}:similarity={}:blend={}",
                    num((a / 100.0 * 0.6).clamp(0.01, 1.0)),
                    num((b / 100.0 * 0.3).clamp(0.0, 1.0))
                )
            }
            EffectKind::Invert => "negate".into(),
            EffectKind::MirrorHorizontal => "hflip".into(),
            EffectKind::EdgeDetect => "edgedetect=mode=colormix".into(),
            EffectKind::Posterize => {
                let levels = a.round().clamp(2.0, 16.0);
                let step = num(255.0 / (levels - 1.0));
                format!("lutrgb=r='trunc(val/{step}+0.5)*{step}':g='trunc(val/{step}+0.5)*{step}':b='trunc(val/{step}+0.5)*{step}'")
            }
        })
    }
}

/// Picture properties of a clip: motion, opacity, crop, fades, color and
/// effects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoFx {
    /// Percent of the fitted size.
    pub scale: Anim,
    /// Offset from the frame center, in sequence pixels.
    pub pos_x: Anim,
    pub pos_y: Anim,
    /// Degrees, clockwise.
    pub rotation: Anim,
    /// Percent.
    pub opacity: Anim,
    /// Left, top, right, bottom, percent of the source frame.
    pub crop: [f32; 4],
    pub flip_h: bool,
    pub flip_v: bool,
    /// Seconds.
    pub fade_in: f32,
    pub fade_out: f32,
    pub color: ColorFx,
    pub effects: Vec<Effect>,
}

impl Default for VideoFx {
    fn default() -> Self {
        Self {
            scale: Anim::new(100.0),
            pos_x: Anim::new(0.0),
            pos_y: Anim::new(0.0),
            rotation: Anim::new(0.0),
            opacity: Anim::new(100.0),
            crop: [0.0; 4],
            flip_h: false,
            flip_v: false,
            fade_in: 0.0,
            fade_out: 0.0,
            color: ColorFx::default(),
            effects: Vec::new(),
        }
    }
}

impl VideoFx {
    pub fn anims_mut(&mut self) -> [&mut Anim; 5] {
        [
            &mut self.scale,
            &mut self.pos_x,
            &mut self.pos_y,
            &mut self.rotation,
            &mut self.opacity,
        ]
    }

    pub fn has_motion(&self) -> bool {
        self.scale.animated()
            || self.pos_x.animated()
            || self.pos_y.animated()
            || self.rotation.animated()
            || (self.scale.value - 100.0).abs() > 1e-3
            || self.pos_x.value.abs() > 1e-3
            || self.pos_y.value.abs() > 1e-3
            || self.rotation.value.abs() > 1e-3
    }

    pub fn is_default(&self) -> bool {
        *self == VideoFx::default()
    }
}

// ---------------------------------------------------------------------------
// Audio effects
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Channels {
    #[default]
    Stereo,
    /// Use the left channel on both sides (a mono mic recorded on the left).
    LeftToBoth,
    RightToBoth,
    /// Downmix to mono on both sides.
    Mono,
}

impl Channels {
    pub const ALL: [Channels; 4] = [
        Channels::Stereo,
        Channels::LeftToBoth,
        Channels::RightToBoth,
        Channels::Mono,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Channels::Stereo => "Stereo",
            Channels::LeftToBoth => "Left → Both",
            Channels::RightToBoth => "Right → Both",
            Channels::Mono => "Mono",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioFx {
    /// Volume keyframes (values are gain, 1.0 = 100%); `Clip::volume` is
    /// used when there are none.
    pub volume_keys: Vec<Key>,
    /// Seconds.
    pub fade_in: f32,
    pub fade_out: f32,
    /// -1 (left) .. 1 (right).
    pub pan: f32,
    pub channels: Channels,
    /// Loudness normalization to -16 LUFS (streaming standard).
    pub normalize: bool,
    /// Noise reduction, 0..100.
    pub denoise: f32,
    /// Shelf / peak EQ gains in dB.
    pub eq_low: f32,
    pub eq_mid: f32,
    pub eq_high: f32,
    /// Removes rumble below 80 Hz.
    pub high_pass: bool,
    /// Evens out loud and quiet speech.
    pub compressor: bool,
    /// Semitones.
    pub pitch: f32,
}

impl Default for AudioFx {
    fn default() -> Self {
        Self {
            volume_keys: Vec::new(),
            fade_in: 0.0,
            fade_out: 0.0,
            pan: 0.0,
            channels: Channels::Stereo,
            normalize: false,
            denoise: 0.0,
            eq_low: 0.0,
            eq_mid: 0.0,
            eq_high: 0.0,
            high_pass: false,
            compressor: false,
            pitch: 0.0,
        }
    }
}

impl AudioFx {
    pub fn is_default(&self) -> bool {
        *self == AudioFx::default()
    }

    /// Applies the "voice" preset: clean, consistent dialogue.
    pub fn enhance_voice(&mut self) {
        self.high_pass = true;
        self.compressor = true;
        self.denoise = self.denoise.max(35.0);
        self.eq_low = -2.0;
        self.eq_mid = 2.0;
        self.eq_high = 1.5;
        self.normalize = true;
    }
}

// ---------------------------------------------------------------------------
// Transitions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    CrossDissolve,
    DipToBlack,
    DipToWhite,
    FilmDissolve,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    SmoothLeft,
    SmoothRight,
    CircleOpen,
    CircleClose,
    IrisRect,
    Radial,
    DiagonalTopLeft,
    DiagonalBottomRight,
    BarnDoorOpen,
    BarnDoorClose,
    Pixelize,
    ZoomIn,
    BlurDissolve,
    Distance,
    SliceLeft,
    SqueezeHorizontal,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 28] = [
        TransitionKind::CrossDissolve,
        TransitionKind::DipToBlack,
        TransitionKind::DipToWhite,
        TransitionKind::FilmDissolve,
        TransitionKind::BlurDissolve,
        TransitionKind::WipeLeft,
        TransitionKind::WipeRight,
        TransitionKind::WipeUp,
        TransitionKind::WipeDown,
        TransitionKind::SmoothLeft,
        TransitionKind::SmoothRight,
        TransitionKind::DiagonalTopLeft,
        TransitionKind::DiagonalBottomRight,
        TransitionKind::SliceLeft,
        TransitionKind::SlideLeft,
        TransitionKind::SlideRight,
        TransitionKind::SlideUp,
        TransitionKind::SlideDown,
        TransitionKind::SqueezeHorizontal,
        TransitionKind::CircleOpen,
        TransitionKind::CircleClose,
        TransitionKind::IrisRect,
        TransitionKind::Radial,
        TransitionKind::BarnDoorOpen,
        TransitionKind::BarnDoorClose,
        TransitionKind::ZoomIn,
        TransitionKind::Pixelize,
        TransitionKind::Distance,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::CrossDissolve => "Cross Dissolve",
            TransitionKind::DipToBlack => "Dip to Black",
            TransitionKind::DipToWhite => "Dip to White",
            TransitionKind::FilmDissolve => "Film Dissolve",
            TransitionKind::BlurDissolve => "Blur Dissolve",
            TransitionKind::WipeLeft => "Wipe Left",
            TransitionKind::WipeRight => "Wipe Right",
            TransitionKind::WipeUp => "Wipe Up",
            TransitionKind::WipeDown => "Wipe Down",
            TransitionKind::SmoothLeft => "Smooth Wipe Left",
            TransitionKind::SmoothRight => "Smooth Wipe Right",
            TransitionKind::DiagonalTopLeft => "Diagonal Wipe",
            TransitionKind::DiagonalBottomRight => "Diagonal Wipe (Reverse)",
            TransitionKind::SliceLeft => "Venetian Slices",
            TransitionKind::SlideLeft => "Push Left",
            TransitionKind::SlideRight => "Push Right",
            TransitionKind::SlideUp => "Push Up",
            TransitionKind::SlideDown => "Push Down",
            TransitionKind::SqueezeHorizontal => "Squeeze",
            TransitionKind::CircleOpen => "Iris Round Open",
            TransitionKind::CircleClose => "Iris Round Close",
            TransitionKind::IrisRect => "Iris Box",
            TransitionKind::Radial => "Clock Wipe",
            TransitionKind::BarnDoorOpen => "Barn Doors Open",
            TransitionKind::BarnDoorClose => "Barn Doors Close",
            TransitionKind::ZoomIn => "Cross Zoom",
            TransitionKind::Pixelize => "Pixelate",
            TransitionKind::Distance => "Morph",
        }
    }

    pub fn category(self) -> &'static str {
        match self {
            TransitionKind::CrossDissolve
            | TransitionKind::DipToBlack
            | TransitionKind::DipToWhite
            | TransitionKind::FilmDissolve
            | TransitionKind::BlurDissolve => "Dissolve",
            TransitionKind::WipeLeft
            | TransitionKind::WipeRight
            | TransitionKind::WipeUp
            | TransitionKind::WipeDown
            | TransitionKind::SmoothLeft
            | TransitionKind::SmoothRight
            | TransitionKind::DiagonalTopLeft
            | TransitionKind::DiagonalBottomRight
            | TransitionKind::SliceLeft => "Wipe",
            TransitionKind::SlideLeft
            | TransitionKind::SlideRight
            | TransitionKind::SlideUp
            | TransitionKind::SlideDown
            | TransitionKind::SqueezeHorizontal => "Slide",
            TransitionKind::CircleOpen
            | TransitionKind::CircleClose
            | TransitionKind::IrisRect
            | TransitionKind::Radial
            | TransitionKind::BarnDoorOpen
            | TransitionKind::BarnDoorClose => "Iris",
            TransitionKind::ZoomIn | TransitionKind::Pixelize | TransitionKind::Distance => {
                "Stylize"
            }
        }
    }

    /// FFmpeg `xfade` transition name.
    pub fn xfade(self) -> &'static str {
        match self {
            TransitionKind::CrossDissolve => "fade",
            TransitionKind::DipToBlack => "fadeblack",
            TransitionKind::DipToWhite => "fadewhite",
            TransitionKind::FilmDissolve => "dissolve",
            TransitionKind::BlurDissolve => "hblur",
            TransitionKind::WipeLeft => "wipeleft",
            TransitionKind::WipeRight => "wiperight",
            TransitionKind::WipeUp => "wipeup",
            TransitionKind::WipeDown => "wipedown",
            TransitionKind::SmoothLeft => "smoothleft",
            TransitionKind::SmoothRight => "smoothright",
            TransitionKind::DiagonalTopLeft => "diagtl",
            TransitionKind::DiagonalBottomRight => "diagbr",
            TransitionKind::SliceLeft => "hlslice",
            TransitionKind::SlideLeft => "slideleft",
            TransitionKind::SlideRight => "slideright",
            TransitionKind::SlideUp => "slideup",
            TransitionKind::SlideDown => "slidedown",
            TransitionKind::SqueezeHorizontal => "squeezeh",
            TransitionKind::CircleOpen => "circleopen",
            TransitionKind::CircleClose => "circleclose",
            TransitionKind::IrisRect => "rectcrop",
            TransitionKind::Radial => "radial",
            TransitionKind::BarnDoorOpen => "horzopen",
            TransitionKind::BarnDoorClose => "horzclose",
            TransitionKind::ZoomIn => "zoomin",
            TransitionKind::Pixelize => "pixelize",
            TransitionKind::Distance => "distance",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    /// Seconds.
    pub duration: f32,
}

impl Transition {
    pub const DEFAULT_DURATION: f32 = 1.0;

    pub fn new(kind: TransitionKind) -> Self {
        Self {
            kind,
            duration: Self::DEFAULT_DURATION,
        }
    }
}

// ---------------------------------------------------------------------------
// Filter chains
// ---------------------------------------------------------------------------

/// Where a clip sits, for building its filters.
pub struct ClipGeometry {
    /// Canvas (output) size.
    pub canvas: (u32, u32),
    /// Output pixels per sequence pixel (1 for export, smaller for previews).
    pub scale: f64,
    /// Fit (letterbox) or fill (crop) the canvas before user scaling.
    pub fill: bool,
    /// Source frame size.
    pub source: (u32, u32),
    /// Clip length on the timeline, in seconds.
    pub len: f64,
}

impl ClipGeometry {
    /// Size of the source frame after cropping and fitting to the canvas.
    pub fn fitted_size(&self, crop: [f32; 4]) -> (f64, f64) {
        let (sw, sh) = (self.source.0.max(2) as f64, self.source.1.max(2) as f64);
        let cw = sw * (1.0 - (crop[0] + crop[2]) as f64 / 100.0).max(0.02);
        let ch = sh * (1.0 - (crop[1] + crop[3]) as f64 / 100.0).max(0.02);
        let (w, h) = (self.canvas.0 as f64, self.canvas.1 as f64);
        // Crop keeps the scale of the uncropped frame, like a mask.
        let fit = if self.fill {
            (w / sw).max(h / sh)
        } else {
            (w / sw).min(h / sh)
        };
        (cw * fit, ch * fit)
    }
}

/// Builds the per-clip video chain, from the decoded source (timestamps
/// starting at `local_start` seconds into the clip) up to a frame ready to
/// overlay. Returns the chain and the overlay position expressions, which use
/// `local` (an expression for seconds into the clip in terms of the overlay's
/// `t`).
pub fn video_chain(fx: &VideoFx, geo: &ClipGeometry, local: &str) -> (Vec<String>, String, String) {
    let mut chain = Vec::new();
    let [cl, ct, cr, cb] = fx.crop.map(|c| (c as f64 / 100.0).clamp(0.0, 0.98));
    if cl + ct + cr + cb > 1e-4 {
        chain.push(format!(
            "crop=w=iw*{}:h=ih*{}:x=iw*{}:y=ih*{}",
            num((1.0 - cl - cr).max(0.02)),
            num((1.0 - ct - cb).max(0.02)),
            num(cl),
            num(ct)
        ));
    }
    if fx.flip_h {
        chain.push("hflip".into());
    }
    if fx.flip_v {
        chain.push("vflip".into());
    }
    fx.color.filters(&mut chain);
    for effect in &fx.effects {
        if let Some(filters) = effect.filters() {
            chain.push(filters);
        }
    }

    let (fw, fh) = geo.fitted_size(fx.crop);
    chain.push("format=yuva420p".into());
    if fx.scale.animated() {
        let s = fx.scale.expr("t");
        chain.push(format!(
            "scale=w='max(2,2*trunc({}*({s})/200))':h='max(2,2*trunc({}*({s})/200))':eval=frame",
            num(fw),
            num(fh)
        ));
    } else {
        let s = (fx.scale.value as f64 / 100.0).max(0.001);
        let even = |v: f64| ((v * s / 2.0).round() as i64 * 2).max(2);
        chain.push(format!("scale={}:{}", even(fw), even(fh)));
    }
    if fx.rotation.animated() {
        chain.push(format!(
            "rotate=a='({})*PI/180':ow='hypot(iw,ih)':oh=ow:c=none",
            fx.rotation.expr("t")
        ));
    } else if fx.rotation.value.abs() > 1e-3 {
        let a = num(fx.rotation.value as f64 * std::f64::consts::PI / 180.0);
        chain.push(format!("rotate=a={a}:ow='rotw({a})':oh='roth({a})':c=none"));
    }
    if fx.opacity.animated() {
        chain.push(format!(
            "geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='alpha(X,Y)*clip(({})/100,0,1)'",
            fx.opacity.expr("T")
        ));
    } else if fx.opacity.value < 99.99 {
        chain.push(format!(
            "colorchannelmixer=aa={}",
            num((fx.opacity.value as f64 / 100.0).clamp(0.0, 1.0))
        ));
    }
    if fx.fade_in > 0.0 {
        chain.push(format!(
            "fade=t=in:st=0:d={}:alpha=1",
            num(fx.fade_in as f64)
        ));
    }
    if fx.fade_out > 0.0 {
        let d = (fx.fade_out as f64).min(geo.len);
        chain.push(format!(
            "fade=t=out:st={}:d={}:alpha=1",
            num((geo.len - d).max(0.0)),
            num(d)
        ));
    }

    let k = geo.scale;
    let x = if fx.pos_x.animated() {
        format!("(W-w)/2+({})*{}", fx.pos_x.expr(local), num(k))
    } else {
        format!("(W-w)/2+{}", num(fx.pos_x.value as f64 * k))
    };
    let y = if fx.pos_y.animated() {
        format!("(H-h)/2+({})*{}", fx.pos_y.expr(local), num(k))
    } else {
        format!("(H-h)/2+{}", num(fx.pos_y.value as f64 * k))
    };
    (chain, x, y)
}

/// Builds the per-clip audio chain after speed changes; timestamps start at
/// `local_start` seconds into the clip and the clip is `len` seconds long.
pub fn audio_chain(fx: &AudioFx, volume: f32, len: f64) -> Vec<String> {
    let mut chain = Vec::new();
    match fx.channels {
        Channels::Stereo => {}
        Channels::LeftToBoth => chain.push("pan=stereo|c0=c0|c1=c0".into()),
        Channels::RightToBoth => chain.push("pan=stereo|c0=c1|c1=c1".into()),
        Channels::Mono => chain.push("pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1".into()),
    }
    if fx.pitch.abs() > 0.01 {
        let ratio = 2f64.powf(fx.pitch as f64 / 12.0);
        chain.push(format!(
            "asetrate={},aresample=48000,{}",
            num(48000.0 * ratio),
            atempo(1.0 / ratio)
        ));
    }
    if fx.high_pass {
        chain.push("highpass=f=80".into());
    }
    if fx.denoise > 0.0 {
        chain.push(format!(
            "afftdn=nr={}:nf=-40",
            num((fx.denoise as f64 / 100.0 * 30.0).clamp(1.0, 97.0))
        ));
    }
    if fx.eq_low.abs() > 0.01 {
        chain.push(format!("bass=g={}:f=120", num(fx.eq_low as f64)));
    }
    if fx.eq_mid.abs() > 0.01 {
        chain.push(format!(
            "equalizer=f=2500:t=q:w=1:g={}",
            num(fx.eq_mid as f64)
        ));
    }
    if fx.eq_high.abs() > 0.01 {
        chain.push(format!("treble=g={}:f=8000", num(fx.eq_high as f64)));
    }
    if fx.compressor {
        chain.push("acompressor=threshold=0.089:ratio=3:attack=10:release=200:makeup=1.6".into());
    }
    if fx.normalize {
        chain.push("loudnorm=I=-16:TP=-1.5:LRA=11,aresample=48000".into());
    }
    if fx.volume_keys.len() >= 2 {
        let anim = Anim {
            value: volume,
            keys: fx.volume_keys.clone(),
        };
        chain.push(format!("volume='{}':eval=frame", anim.expr("t")));
    } else {
        let gain = fx.volume_keys.first().map(|k| k.v).unwrap_or(volume);
        if (gain - 1.0).abs() > 1e-3 {
            chain.push(format!("volume={}", num(gain.max(0.0) as f64)));
        }
    }
    if fx.pan.abs() > 0.01 {
        let p = (fx.pan as f64).clamp(-1.0, 1.0);
        let (l, r) = if p > 0.0 {
            (1.0 - p, 1.0)
        } else {
            (1.0, 1.0 + p)
        };
        chain.push(format!("pan=stereo|c0={}*c0|c1={}*c1", num(l), num(r)));
    }
    if fx.fade_in > 0.0 {
        chain.push(format!("afade=t=in:st=0:d={}", num(fx.fade_in as f64)));
    }
    if fx.fade_out > 0.0 {
        let d = (fx.fade_out as f64).min(len);
        chain.push(format!(
            "afade=t=out:st={}:d={}",
            num((len - d).max(0.0)),
            num(d)
        ));
    }
    chain
}

/// `atempo` accepts 0.5..=100 per instance; chain instances for slower rates.
pub fn atempo(rate: f64) -> String {
    let mut rate = rate.clamp(0.01, 100.0);
    let mut parts = Vec::new();
    while rate < 0.5 {
        parts.push("atempo=0.5".to_string());
        rate /= 0.5;
    }
    parts.push(format!("atempo={}", num(rate)));
    parts.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_compact() {
        assert_eq!(num(1.0), "1");
        assert_eq!(num(0.25), "0.25");
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(f64::NAN), "0");
    }

    #[test]
    fn keyframes_interpolate_and_hold() {
        let mut a = Anim::new(100.0);
        assert_eq!(a.at(3.0), 100.0);
        a.set_key(1.0, 100.0);
        a.set_key(3.0, 200.0);
        assert_eq!(a.at(0.0), 100.0);
        assert!((a.at(2.0) - 150.0).abs() < 1e-4);
        assert_eq!(a.at(5.0), 200.0);
        a.keys[0].ease = Ease::Hold;
        assert_eq!(a.at(2.9), 100.0);
        a.keys[0].ease = Ease::Smooth;
        assert!((a.at(2.0) - 150.0).abs() < 1e-4);
        assert!(a.at(1.5) < 125.0);
        // Same time replaces instead of duplicating.
        a.set_key(3.0, 180.0);
        assert_eq!(a.keys.len(), 2);
        assert_eq!(a.at(9.0), 180.0);
        assert!(a.remove_key_near(1.0));
        assert_eq!(a.keys.len(), 1);
    }

    #[test]
    fn keyframe_expression_matches_rust_evaluation() {
        let mut a = Anim::new(0.0);
        a.set_key(0.5, 10.0);
        a.set_key(2.0, 40.0);
        a.keys[0].ease = Ease::Smooth;
        let expr = a.expr("T");
        assert!(expr.starts_with("if(lt(T,0.5),10,"));
        assert!(expr.contains("clip((T-0.5)/1.5,0,1)"));
        assert_eq!(Anim::new(7.5).expr("t"), "7.5");
    }

    #[test]
    fn atempo_chains_for_slow_motion() {
        assert_eq!(atempo(2.0), "atempo=2");
        assert_eq!(atempo(0.25), "atempo=0.5,atempo=0.5");
        assert_eq!(atempo(0.3), "atempo=0.5,atempo=0.6");
    }

    #[test]
    fn default_fx_only_fits_the_frame() {
        let geo = ClipGeometry {
            canvas: (1280, 720),
            scale: 1.0,
            fill: false,
            source: (1920, 1080),
            len: 4.0,
        };
        let (chain, x, y) = video_chain(&VideoFx::default(), &geo, "t");
        assert_eq!(chain, vec!["format=yuva420p", "scale=1280:720"]);
        assert_eq!(x, "(W-w)/2+0");
        assert_eq!(y, "(H-h)/2+0");
    }

    #[test]
    fn motion_color_and_fades_build_a_chain() {
        let geo = ClipGeometry {
            canvas: (1920, 1080),
            scale: 0.5,
            fill: false,
            source: (1920, 1080),
            len: 4.0,
        };
        let mut fx = VideoFx::default();
        fx.scale.value = 50.0;
        fx.pos_x.value = 200.0;
        fx.opacity.value = 50.0;
        fx.fade_out = 1.0;
        fx.color.exposure = 0.5;
        fx.color.look = Look::BlackAndWhite;
        fx.effects.push(Effect::new(EffectKind::ChromaKey));
        let (chain, x, _) = video_chain(&fx, &geo, "t");
        let text = chain.join(",");
        assert!(text.contains("exposure=exposure=0.5"));
        assert!(text.contains("hue=s=0"));
        assert!(text.contains("chromakey=color=0x00FF00"));
        assert!(text.contains("scale=960:540"));
        assert!(text.contains("colorchannelmixer=aa=0.5"));
        assert!(text.contains("fade=t=out:st=3:d=1:alpha=1"));
        assert_eq!(x, "(W-w)/2+100");
    }

    #[test]
    fn effects_look_the_same_in_a_small_preview() {
        let mut fx = VideoFx::default();
        fx.effects.push(Effect::new(EffectKind::Pixelate));
        fx.effects.push(Effect::new(EffectKind::GaussianBlur));
        let chain = |canvas: (u32, u32), scale| {
            let geo = ClipGeometry {
                canvas,
                scale,
                fill: false,
                source: (1920, 1080),
                len: 4.0,
            };
            video_chain(&fx, &geo, "t").0
        };
        let export = chain((1920, 1080), 1.0);
        let preview = chain((480, 270), 0.25);
        // The effects work on the source frame, before it is fitted.
        assert_eq!(export[..2], preview[..2]);
        assert!(export[0].contains("scale=iw/16:ih/16"));
        assert!(preview.join(",").contains("scale=480:270"));
    }

    #[test]
    fn audio_chain_orders_effects() {
        let mut fx = AudioFx::default();
        fx.enhance_voice();
        fx.fade_in = 0.5;
        let chain = audio_chain(&fx, 0.8, 10.0).join(",");
        let hp = chain.find("highpass").unwrap();
        let loud = chain.find("loudnorm").unwrap();
        let vol = chain.find("volume=0.8").unwrap();
        assert!(hp < loud && loud < vol);
        assert!(chain.ends_with("afade=t=in:st=0:d=0.5"));
    }

    #[test]
    fn paths_are_escaped_for_filters() {
        assert_eq!(escape_path(r"C:\luts\a.cube"), r"C\\:/luts/a.cube");
    }
}
