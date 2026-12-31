#[cfg(feature = "ui")]
use egui::Color32;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

static LAST_CONFIG_WARNING: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
    std::sync::OnceLock::new();

pub const MAX_CUSTOM_AUDIO_TRACKS: usize = 4;
const MAX_TRACK_NAME_CHARS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomAudioTrack {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub app: String,
    #[serde(default = "default_custom_track_enabled")]
    pub enabled: bool,
    #[serde(default = "default_custom_track_volume")]
    pub volume: u32,
}

impl Default for CustomAudioTrack {
    fn default() -> Self {
        Self {
            name: String::new(),
            app: String::new(),
            enabled: default_custom_track_enabled(),
            volume: default_custom_track_volume(),
        }
    }
}

impl CustomAudioTrack {
    pub fn target_app(&self) -> Option<&str> {
        Some(self.app.trim()).filter(|app| !app.is_empty() && !app.eq_ignore_ascii_case("None"))
    }

    pub fn display_name(&self, slot: usize) -> String {
        let app = Path::new(self.target_app().unwrap_or_default());
        let is_exe = app.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
        let stem = if is_exe { app.file_stem() } else { app.file_name() };
        [clean_track_name(&self.name), clean_track_name(&stem.unwrap_or_default().to_string_lossy())]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_else(|| fallback_track_name(slot))
    }
}

pub(crate) fn fallback_track_name(slot: usize) -> String {
    format!("Custom Track {}", slot + 1)
}

pub(crate) fn clean_track_name(name: &str) -> String {
    let visible: String = name.chars().filter(|c| !c.is_control()).collect();
    let short: String = visible.trim().chars().take(MAX_TRACK_NAME_CHARS).collect();
    short.trim_end().to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BufferMode {
    SystemRam,
    LocalDisk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    #[serde(alias = "720p")]
    P720,
    #[serde(alias = "1080p")]
    P1080,
    #[serde(alias = "1440p")]
    P1440,
    #[serde(alias = "4K", alias = "2160p")]
    K4,
    #[serde(alias = "InGame", alias = "In-Game", alias = "native")]
    Native,
}

impl Resolution {
    pub const ALL: [Resolution; 5] = [
        Resolution::P720,
        Resolution::P1080,
        Resolution::P1440,
        Resolution::K4,
        Resolution::Native,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Resolution::P720 => "720p",
            Resolution::P1080 => "1080p",
            Resolution::P1440 => "1440p",
            Resolution::K4 => "4K",
            Resolution::Native => "Native",
        }
    }

    pub fn sublabel(self) -> Option<&'static str> {
        match self {
            Resolution::Native => Some("Matches active screen or game resolution (1:1)"),
            _ => None,
        }
    }

    pub fn is_native(self) -> bool {
        self == Resolution::Native
    }

    pub fn dimensions(self) -> Option<(u32, u32)> {
        match self {
            Resolution::P720 => Some((1280, 720)),
            Resolution::P1080 => Some((1920, 1080)),
            Resolution::P1440 => Some((2560, 1440)),
            Resolution::K4 => Some((3840, 2160)),
            Resolution::Native => None,
        }
    }

    pub fn resolve_native_dimensions(source: (u32, u32)) -> (u32, u32) {
        if source.0 == 0 || source.1 == 0 {
            return (1920, 1080);
        }
        let even = |v: u32| (v.max(2)) & !1;
        (even(source.0), even(source.1))
    }

    pub fn resolved_dimensions(self, source: (u32, u32)) -> (u32, u32) {
        if self.is_native() {
            Self::resolve_native_dimensions(source)
        } else {
            self.dimensions().unwrap_or((1920, 1080))
        }
    }

    pub fn native_size_for(source: (u32, u32), fps: u32, budget_pixels_per_sec: u64) -> (u32, u32) {
        let native = Self::resolve_native_dimensions(source);
        let sizes = Self::smaller_sizes(native);
        std::iter::once(native)
            .chain(sizes.iter().copied())
            .find(|&(w, h)| {
                fits_encode_budget(w as u64 * h as u64 * fps.min(120) as u64, budget_pixels_per_sec)
            })
            .or(sizes.last().copied())
            .unwrap_or(native)
    }

    pub fn smaller_sizes(size: (u32, u32)) -> Vec<(u32, u32)> {
        let pixels = size.0 as u64 * size.1 as u64;
        [Resolution::P1440, Resolution::P1080, Resolution::P720]
            .into_iter()
            .map(Resolution::pixel_count)
            .filter(|&wanted| wanted < pixels)
            .map(|wanted| {
                let scale = (wanted as f64 / pixels as f64).sqrt();
                let even = |v: u32| ((v as f64 * scale + 0.001) as u32).max(2) & !1;
                (even(size.0), even(size.1))
            })
            .collect()
    }

    pub fn pixel_count(self) -> u64 {
        match self.dimensions() {
            Some((w, h)) => w as u64 * h as u64,
            None => 1920 * 1080,
        }
    }

    pub fn resolved_pixel_count(self, source: (u32, u32)) -> u64 {
        let (w, h) = self.resolved_dimensions(source);
        (w as u64).saturating_mul(h as u64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameRate {
    Fps30,
    Fps60,
    Fps90,
    Fps120,
}

impl FrameRate {
    pub const ALL: [FrameRate; 4] = [FrameRate::Fps30, FrameRate::Fps60, FrameRate::Fps90, FrameRate::Fps120];

    pub fn as_u32(self) -> u32 {
        match self {
            FrameRate::Fps30 => 30,
            FrameRate::Fps60 => 60,
            FrameRate::Fps90 => 90,
            FrameRate::Fps120 => 120,
        }
    }

    pub fn nearest(fps: u32) -> Self {
        Self::ALL.into_iter().min_by_key(|rate| rate.as_u32().abs_diff(fps)).unwrap_or(FrameRate::Fps60)
    }

    pub fn label(self) -> &'static str {
        match self {
            FrameRate::Fps30 => "30 fps",
            FrameRate::Fps60 => "60 fps",
            FrameRate::Fps90 => "90 fps",
            FrameRate::Fps120 => "120 fps",
        }
    }

    pub fn compact_label(self) -> &'static str {
        match self {
            FrameRate::Fps30 => "30fps",
            FrameRate::Fps60 => "60fps",
            FrameRate::Fps90 => "90fps",
            FrameRate::Fps120 => "120fps",
        }
    }

    pub fn pixel_rate(self, res: Resolution) -> u64 {
        res.pixel_count() * self.as_u32() as u64
    }

    pub fn pixel_rate_for(self, res: Resolution, source: (u32, u32)) -> u64 {
        res.resolved_pixel_count(source) * self.as_u32() as u64
    }
}

pub const MIN_FPS: u32 = 15;
pub const MAX_FPS: u32 = 240;
pub const FASTEST_UNPROBED_H264_FPS: u32 = 90;

fn size_factor_of_fps(fps: u32) -> f32 {
    const KNOWN: [(f32, f32); 6] = [(15.0, 0.4), (30.0, 0.65), (60.0, 1.0), (90.0, 1.3), (120.0, 1.55), (240.0, 2.4)];
    let fps = (fps as f32).clamp(KNOWN[0].0, KNOWN[5].0);
    let at = KNOWN.iter().position(|k| k.0 >= fps).unwrap_or(5).max(1);
    let ((slow, small), (fast, big)) = (KNOWN[at - 1], KNOWN[at]);
    small + (big - small) * (fps - slow) / (fast - slow)
}

pub const ENCODE_BUDGET_TOLERANCE_PCT: u64 = 110;
pub const SCREEN_DETECTION_RETENTION_SECS: u32 = 180;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncodeBudgets {
    pub h264: u64,
    pub hevc: u64,
    pub av1: u64,
}

impl EncodeBudgets {
    pub fn get(&self, codec: VideoCodec) -> u64 {
        match codec {
            VideoCodec::H264 => self.h264,
            VideoCodec::Hevc => self.hevc,
            VideoCodec::Av1 => self.av1,
        }
    }

    pub fn set(&mut self, codec: VideoCodec, pixels_per_sec: u64) {
        match codec {
            VideoCodec::H264 => self.h264 = pixels_per_sec,
            VideoCodec::Hevc => self.hevc = pixels_per_sec,
            VideoCodec::Av1 => self.av1 = pixels_per_sec,
        }
    }

    pub fn measured(&self) -> bool {
        *self != Self::default()
    }
}

pub fn fits_encode_budget(pixels_per_sec: u64, budget_pixels_per_sec: u64) -> bool {
    budget_pixels_per_sec == 0
        || pixels_per_sec <= budget_pixels_per_sec.saturating_mul(ENCODE_BUDGET_TOLERANCE_PCT) / 100
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoQuality {
    Fhd60,
    Fhd120,
    Qhd60,
    Uhd60,
}

impl VideoQuality {
    pub const ALL: [VideoQuality; 4] = [
        VideoQuality::Fhd60,
        VideoQuality::Fhd120,
        VideoQuality::Qhd60,
        VideoQuality::Uhd60,
    ];

    pub fn title(self) -> &'static str {
        match self {
            VideoQuality::Fhd60 => "1080p 60fps",
            VideoQuality::Fhd120 => "1080p 120fps",
            VideoQuality::Qhd60 => "1440p 60fps",
            VideoQuality::Uhd60 => "4K 60fps",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            VideoQuality::Fhd60 => "Balanced Full HD",
            VideoQuality::Fhd120 => "Ultra-smooth competitive",
            VideoQuality::Qhd60 => "Crisp QHD capture",
            VideoQuality::Uhd60 => "Maximum UHD clarity",
        }
    }

    pub fn parts(self) -> (Resolution, FrameRate) {
        match self {
            VideoQuality::Fhd60 => (Resolution::P1080, FrameRate::Fps60),
            VideoQuality::Fhd120 => (Resolution::P1080, FrameRate::Fps120),
            VideoQuality::Qhd60 => (Resolution::P1440, FrameRate::Fps60),
            VideoQuality::Uhd60 => (Resolution::K4, FrameRate::Fps60),
        }
    }

    pub fn pixel_rate(self) -> u64 {
        let (res, fps) = self.parts();
        fps.pixel_rate(res)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCodec {
    Hevc,
    Av1,
    H264,
}

impl VideoCodec {
    pub const ALL: [VideoCodec; 3] = [VideoCodec::Hevc, VideoCodec::Av1, VideoCodec::H264];

    pub fn label(self) -> &'static str {
        match self {
            VideoCodec::Hevc => "HEVC / H.265",
            VideoCodec::Av1 => "AV1 (Hardware)",
            VideoCodec::H264 => "AVC / H.264",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            VideoCodec::Hevc => "HEVC",
            VideoCodec::Av1 => "AV1",
            VideoCodec::H264 => "H.264",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EncoderPreference {
    Auto,
    Nvenc,
    Amf,
    Qsv,
}

impl EncoderPreference {
    pub const ALL: [EncoderPreference; 4] = [
        EncoderPreference::Auto,
        EncoderPreference::Nvenc,
        EncoderPreference::Amf,
        EncoderPreference::Qsv,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EncoderPreference::Auto => "Auto (GPU Vendor)",
            EncoderPreference::Nvenc => "NVIDIA NVENC",
            EncoderPreference::Amf => "AMD AMF",
            EncoderPreference::Qsv => "Intel QuickSync",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RateControl {
    Cqp,
    Cbr,
}

impl RateControl {
    pub fn label(self) -> &'static str {
        match self {
            RateControl::Cqp => "CQP (Quality)",
            RateControl::Cbr => "CBR (Bitrate)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContainerFormat {
    Mp4,
    Mkv,
}

impl ContainerFormat {
    pub fn ext(self) -> &'static str {
        match self {
            ContainerFormat::Mp4 => "mp4",
            ContainerFormat::Mkv => "mkv",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ContainerFormat::Mp4 => "MP4 (.mp4)",
            ContainerFormat::Mkv => "MKV (.mkv)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipLength {
    Sec15,
    Sec30,
    Min1,
    Min2,
    Min5,
}

impl ClipLength {
    pub const ALL: [ClipLength; 5] = [
        ClipLength::Sec15,
        ClipLength::Sec30,
        ClipLength::Min1,
        ClipLength::Min2,
        ClipLength::Min5,
    ];

    pub fn seconds(self) -> u32 {
        match self {
            ClipLength::Sec15 => 15,
            ClipLength::Sec30 => 30,
            ClipLength::Min1 => 60,
            ClipLength::Min2 => 120,
            ClipLength::Min5 => 300,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            ClipLength::Sec15 => "Clip 15s",
            ClipLength::Sec30 => "Clip 30s",
            ClipLength::Min1 => "Clip 1m",
            ClipLength::Min2 => "Clip 2m",
            ClipLength::Min5 => "Clip 5m",
        }
    }

    pub fn settings_label(self) -> &'static str {
        match self {
            ClipLength::Sec15 => "15 seconds",
            ClipLength::Sec30 => "30 seconds",
            ClipLength::Min1 => "1 minute",
            ClipLength::Min2 => "2 minutes",
            ClipLength::Min5 => "5 minutes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccentColor {
    White,
    Blue,
    Purple,
    Emerald,
    Coral,
    Amber,
}

impl AccentColor {
    pub const ALL: [AccentColor; 6] = [
        AccentColor::White,
        AccentColor::Blue,
        AccentColor::Purple,
        AccentColor::Emerald,
        AccentColor::Coral,
        AccentColor::Amber,
    ];

    pub fn rgb(self) -> [u8; 3] {
        match self {
            AccentColor::White => [255, 255, 255],
            AccentColor::Blue => [76, 141, 255],
            AccentColor::Purple => [139, 92, 246],
            AccentColor::Emerald => [16, 185, 129],
            AccentColor::Coral => [244, 63, 94],
            AccentColor::Amber => [245, 158, 11],
        }
    }

    #[cfg(feature = "ui")]
    pub fn color(self) -> Color32 {
        let [r, g, b] = self.rgb();
        Color32::from_rgb(r, g, b)
    }

    #[cfg(feature = "ui")]
    pub fn soft_bg(self) -> Color32 {
        let c = self.color();
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 34)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ColorAdjust {
    pub brightness: i32,
    pub contrast: i32,
    pub saturation: i32,
    pub hue: i32,
}

impl ColorAdjust {
    pub fn is_neutral(self) -> bool {
        self.clamped() == Self::default()
    }

    pub(crate) fn clamped(self) -> Self {
        Self {
            brightness: self.brightness.clamp(-100, 100),
            contrast: self.contrast.clamp(-100, 100),
            saturation: self.saturation.clamp(-100, 100),
            hue: self.hue.clamp(-180, 180),
        }
    }

    pub fn matrix(self) -> [[f32; 4]; 3] {
        let c = self.clamped();
        let contrast = 1.0 + c.contrast as f32 / 100.0;
        let saturation = 1.0 + c.saturation as f32 / 100.0;
        let offset = 0.5 - 0.5 * contrast + c.brightness as f32 / 200.0;
        let (sin, cos) = (c.hue as f32).to_radians().sin_cos();
        let mut m = [[0.0, 0.0, 0.0, offset]; 3];
        for channel in 0..3 {
            let mut rgb = [0.0_f32; 3];
            rgb[channel] = 1.0;
            let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            let (cb, cr) = ((rgb[2] - luma) / 1.8556, (rgb[0] - luma) / 1.5748);
            let turned_cb = (cb * cos - cr * sin) * saturation;
            let turned_cr = (cb * sin + cr * cos) * saturation;
            m[0][channel] = contrast * (luma + 1.5748 * turned_cr);
            m[1][channel] = contrast * (luma - 0.187324 * turned_cb - 0.468124 * turned_cr);
            m[2][channel] = contrast * (luma + 1.8556 * turned_cb);
        }
        m
    }

    pub fn apply(m: &[[f32; 4]; 3], rgb: [u8; 3]) -> [u8; 3] {
        let [r, g, b] = rgb.map(|v| v as f32);
        m.map(|row| (row[0] * r + row[1] * g + row[2] * b + row[3] * 255.0).round().clamp(0.0, 255.0) as u8)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CloudProviderKind {
    #[default]
    GoogleDrive,
    Dropbox,
    S3,
}

impl CloudProviderKind {
    pub const ALL: [Self; 3] = [Self::GoogleDrive, Self::Dropbox, Self::S3];

    pub fn label(self) -> &'static str {
        match self {
            Self::GoogleDrive => "Google Drive",
            Self::Dropbox => "Dropbox",
            Self::S3 => "S3 / Cloudflare R2",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::GoogleDrive => "gdrive",
            Self::Dropbox => "dropbox",
            Self::S3 => "s3",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CloudConfig {
    pub enabled: bool,
    pub provider: CloudProviderKind,
    pub auto_upload: bool,
    pub auto_upload_since_unix: i64,
    pub local_delete_after_days: Option<u32>,
    pub cloud_delete_after_days: Option<u32>,
    pub s3_endpoint: String,
    pub s3_region: String,
    pub s3_bucket: String,
    pub s3_public_url: String,
    pub s3_access_key_id: String,
    pub gdrive_client_id: String,
    pub dropbox_app_key: String,
}

impl CloudConfig {
    pub fn follow(&mut self, old: &Self, now_unix: i64) {
        let on = |c: &Self| c.enabled && c.auto_upload;
        self.auto_upload_since_unix =
            if on(self) && !on(old) { now_unix } else { old.auto_upload_since_unix };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KeystrokeInputMode {
    KeyboardMouse,
    Controller,
    #[default]
    Auto,
}

impl KeystrokeInputMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::KeyboardMouse, Self::Controller];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::KeyboardMouse => "Keyboard & mouse",
            Self::Controller => "Controller",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ControllerLabelStyle {
    #[default]
    Auto,
    Xbox,
    #[serde(alias = "PlayStation")]
    Ps5,
    Ps4,
    Generic,
}

impl ControllerLabelStyle {
    pub const ALL: [Self; 5] = [Self::Auto, Self::Xbox, Self::Ps5, Self::Ps4, Self::Generic];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Xbox => "Xbox",
            Self::Ps5 => "PS5",
            Self::Ps4 => "PS4",
            Self::Generic => "Generic",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeystrokeConfig {
    pub enabled: bool,
    pub position: OverlayPosition,
    pub scale: u32,
    pub margin: u32,
    pub opacity: u32,
    pub mouse: bool,
    pub desktop: bool,
    pub input_mode: KeystrokeInputMode,
    pub controller_labels: ControllerLabelStyle,
}

impl Default for KeystrokeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            position: OverlayPosition::BottomLeft,
            scale: 100,
            margin: 24,
            opacity: 90,
            mouse: true,
            desktop: false,
            input_mode: KeystrokeInputMode::Auto,
            controller_labels: ControllerLabelStyle::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SharpenLevel {
    Off,
    #[default]
    Light,
    Medium,
}

impl SharpenLevel {
    pub const ALL: [Self; 3] = [Self::Off, Self::Light, Self::Medium];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Light => "Light",
            Self::Medium => "Medium",
        }
    }

    pub fn strength(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Light => 0.42,
            Self::Medium => 0.72,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MicInputMode {
    #[default]
    OpenMic,
    PushToTalk,
}

impl MicInputMode {
    pub const ALL: [Self; 2] = [Self::OpenMic, Self::PushToTalk];

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenMic => "Open Mic",
            Self::PushToTalk => "Push to Talk",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EcoMode {
    #[default]
    Auto,
    On,
    Off,
}

impl EcoMode {
    pub const ALL: [EcoMode; 3] = [EcoMode::Auto, EcoMode::On, EcoMode::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::On => "On",
            Self::Off => "Off",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String")]
pub enum UiTheme {
    #[default]
    Rewind,
    RewindRefresh,
    Medal,
}

impl From<String> for UiTheme {
    fn from(name: String) -> Self {
        match name.as_str() {
            "RewindRefresh" => Self::RewindRefresh,
            "Medal" | "Normal" | "normal" => Self::Medal,
            _ => Self::Rewind,
        }
    }
}

impl UiTheme {
    pub const ALL: [UiTheme; 3] = [UiTheme::Rewind, UiTheme::RewindRefresh, UiTheme::Medal];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rewind => "Rewind",
            Self::RewindRefresh => "Rewind Refresh",
            Self::Medal => "Medal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub clip_length: ClipLength,
    pub buffer_mode: BufferMode,
    pub resolution: Resolution,
    pub fps: FrameRate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_fps: Option<u32>,
    pub codec: VideoCodec,
    pub encoder_preference: EncoderPreference,
    pub rate_control: RateControl,
    pub cqp_qp: u32,
    pub bitrate_mbps: u32,
    pub gop_secs: u32,
    pub container: ContainerFormat,

    pub game_audio_device: String,
    pub game_audio_volume: u32,
    pub mic_device: String,
    pub mic_enabled: bool,
    #[serde(default)]
    pub mic_input_mode: MicInputMode,
    pub mic_volume: u32,
    #[serde(default = "default_clip_editor_enabled")]
    pub clip_editor_enabled: bool,
    #[serde(default)]
    pub clip_editor_v2_migrated: bool,
    #[serde(alias = "multi_track_audio")]
    pub separate_audio_tracks: bool,
    #[serde(default)]
    pub audio_tracks_v2_migrated: bool,
    #[serde(default)]
    pub excluded_apps: Vec<String>,
    #[serde(default = "default_voice_comms_app")]
    pub voice_comms_app: String,
    #[serde(default = "default_voice_track_enabled")]
    pub voice_track_enabled: bool,
    #[serde(default = "default_voice_audio_volume")]
    pub voice_audio_volume: u32,
    #[serde(default = "default_music_app")]
    pub music_app: String,
    #[serde(default)]
    pub music_track_enabled: bool,
    #[serde(default = "default_music_audio_volume")]
    pub music_audio_volume: u32,
    #[serde(default)]
    pub custom_audio_tracks: Vec<CustomAudioTrack>,
    #[serde(default)]
    pub voice_clip_enabled: bool,
    #[serde(default = "default_voice_clip_phrase")]
    pub voice_clip_phrase: String,

    #[serde(default)]
    pub controller_hotkeys: crate::controller_hotkeys::Bindings,
    #[serde(default = "unbound_app")]
    pub hotkey_toggle_app: String,
    pub hotkey_save_clip: String,
    #[serde(default)]
    pub hotkey_save_clip_secondary: String,
    #[serde(default = "default_replay_length_secondary_secs")]
    pub replay_length_secondary_secs: u32,
    pub hotkey_toggle_mic: String,
    pub hotkey_add_bookmark: String,
    #[serde(default = "default_hotkey_toggle_recording")]
    pub hotkey_toggle_recording: String,
    #[serde(default = "default_hotkey_toggle_replay")]
    pub hotkey_toggle_replay: String,
    #[serde(default = "default_hotkey_push_to_talk")]
    pub hotkey_push_to_talk: String,
    #[serde(default)]
    pub allow_overlapping_clips: bool,

    pub clips_folder: String,
    pub max_storage_gb: u32,
    pub auto_delete_oldest: bool,
    pub accent_color: AccentColor,
    pub replay_on: bool,
    pub auto_start_capture: bool,
    pub start_with_windows: bool,
    pub close_ui_on_game_launch: bool,

    pub background_image_path: String,
    pub background_blur: u32,
    pub background_brightness: u32,
    pub auto_adjust_palette: bool,
    pub custom_accent_rgb: Option<[u8; 3]>,
    #[serde(default)]
    pub medal_accent_rgb: Option<[u8; 3]>,
    pub steamgriddb_api_key: String,
    pub custom_games: Vec<String>,
    pub ignored_games: Vec<String>,
    pub onboarding_completed: bool,
    pub discord_rich_presence: bool,
    pub discord_app_id: String,
    #[serde(default)]
    pub clip_post_buffer_secs: u32,
    #[serde(default)]
    pub suppress_recording_close_prompt: bool,
    #[serde(default)]
    pub capture_sharpen: SharpenLevel,
    #[serde(default)]
    pub colors: ColorAdjust,
    #[serde(default)]
    pub keystrokes: KeystrokeConfig,
    #[serde(default)]
    pub cloud: CloudConfig,
    #[serde(default)]
    pub auto_switch_to_game: bool,
    #[serde(default)]
    pub stretch_clips_16_9: bool,
    #[serde(default)]
    pub stretch_to_16_9: bool,
    #[serde(default)]
    pub profile_name: String,
    #[serde(default)]
    pub profile_avatar_path: String,
    #[serde(default)]
    pub custom_game_covers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub hidden_game_covers: Vec<String>,
    #[serde(default)]
    pub encode_budget_pixels_per_sec: u64,
    #[serde(default)]
    pub encode_budgets: EncodeBudgets,
    #[serde(default)]
    pub encode_budget_gpu: String,
    #[serde(default)]
    pub language: AppLanguage,
    #[serde(default)]
    pub window_width: Option<i32>,
    #[serde(default)]
    pub window_height: Option<i32>,
    #[serde(default)]
    pub window_x: Option<i32>,
    #[serde(default)]
    pub window_y: Option<i32>,
    #[serde(default)]
    pub last_tab: Option<String>,
    /// Last export preset used (`discord`, `custom`, `h264`, `original`).
    #[serde(default = "default_last_export_preset")]
    pub last_export_preset: String,
    /// Size cap for the custom export preset, clamped to 5–500 MB.
    #[serde(default = "default_custom_export_cap_mb")]
    pub custom_export_cap_mb: u32,
    #[serde(default)]
    pub eco_mode: EcoMode,
    #[serde(default)]
    pub h264_120fps_ok: bool,
    #[serde(default)]
    pub ui_theme: UiTheme,
    #[serde(default)]
    pub app_size_pct: u32,
    #[serde(default)]
    pub auto_clip: AutoClipConfig,
    #[serde(default)]
    pub desktop_monitor_index: usize,
    #[serde(default)]
    pub custom_keybind_sounds_enabled: bool,
    #[serde(default = "default_custom_sound_master_volume")]
    pub custom_sound_master_volume: u32,
    #[serde(default)]
    pub custom_sound_clip: String,
    #[serde(default = "default_custom_sound_volume")]
    pub custom_sound_clip_volume: u32,
    #[serde(default)]
    pub custom_sound_record_start: String,
    #[serde(default = "default_custom_sound_volume")]
    pub custom_sound_record_start_volume: u32,
    #[serde(default)]
    pub custom_sound_record_stop: String,
    #[serde(default = "default_custom_sound_volume")]
    pub custom_sound_record_stop_volume: u32,
    #[serde(default)]
    pub custom_sound_mic_unmute: String,
    #[serde(default = "default_custom_sound_volume")]
    pub custom_sound_mic_unmute_volume: u32,
    #[serde(default)]
    pub custom_sound_mic_mute: String,
    #[serde(default = "default_custom_sound_volume")]
    pub custom_sound_mic_mute_volume: u32,
    #[serde(default)]
    pub custom_sound_bookmark: String,
    #[serde(default = "default_custom_sound_volume")]
    pub custom_sound_bookmark_volume: u32,
    #[serde(default)]
    pub custom_sound_replay: String,
    #[serde(default = "default_custom_sound_volume")]
    pub custom_sound_replay_volume: u32,
    #[serde(default)]
    pub snip_enabled: bool,
    #[serde(default)]
    pub snip_replace_win_shift_s: bool,
    #[serde(default = "default_snip_hotkey")]
    pub snip_hotkey: String,
    #[serde(default = "default_snip_auto_copy")]
    pub snip_auto_copy: bool,
    #[serde(default = "default_snip_auto_save")]
    pub snip_auto_save: bool,
    #[serde(default)]
    pub snip_folder: String,
    #[serde(default)]
    pub overlay: OverlayConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OverlayMode {
    #[default]
    CustomOverlay,
    NativeToast,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OverlayPosition {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    pub mode: OverlayMode,
    pub position: OverlayPosition,
    pub duration_ms: u32,
    pub opacity: u8,
    pub exclude_from_capture: bool,
    pub animate_fade: bool,
    #[serde(skip)]
    pub medal_style: bool,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            mode: OverlayMode::CustomOverlay,
            position: OverlayPosition::TopRight,
            duration_ms: 2000,
            opacity: 235,
            exclude_from_capture: true,
            animate_fade: true,
            medal_style: false,
        }
    }
}

impl OverlayConfig {
    pub fn normalized(mut self) -> Self {
        self.duration_ms = self.duration_ms.clamp(500, 10_000);
        self.opacity = self.opacity.clamp(100, 255);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoClipGameRule {
    pub game_id: String,
    pub enabled: bool,
    pub clip_kills: bool,
    pub clip_multikills: bool,
    pub clip_wins: bool,
    pub clip_highlights: bool,
    pub screen_detection: bool,
}

impl Default for AutoClipGameRule {
    fn default() -> Self {
        Self {
            game_id: String::new(),
            enabled: true,
            clip_kills: true,
            clip_multikills: true,
            clip_wins: true,
            clip_highlights: true,
            screen_detection: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoClipRuleFlag {
    Kills,
    Multikills,
    Wins,
    Highlights,
    ScreenKills,
}

impl AutoClipRuleFlag {
    pub fn get(self, rule: &AutoClipGameRule) -> bool {
        match self {
            Self::Kills => rule.clip_kills,
            Self::Multikills => rule.clip_multikills,
            Self::Wins => rule.clip_wins,
            Self::Highlights => rule.clip_highlights,
            Self::ScreenKills => rule.screen_detection,
        }
    }

    pub fn set(self, rule: &mut AutoClipGameRule, value: bool) {
        match self {
            Self::Kills => rule.clip_kills = value,
            Self::Multikills => rule.clip_multikills = value,
            Self::Wins => rule.clip_wins = value,
            Self::Highlights => rule.clip_highlights = value,
            Self::ScreenKills => rule.screen_detection = value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AutoClipGameCaps {
    pub kills: bool,
    pub multikills: bool,
    pub wins: bool,
    pub audio: bool,
    pub kill_sounds: bool,
    pub screen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoClipEventOption {
    pub label: &'static str,
    pub flag: Option<AutoClipRuleFlag>,
}

const fn event_supported(label: &'static str, flag: AutoClipRuleFlag) -> AutoClipEventOption {
    AutoClipEventOption {
        label,
        flag: Some(flag),
    }
}

const fn event_soon(label: &'static str) -> AutoClipEventOption {
    AutoClipEventOption { label, flag: None }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoClipGameSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub source_kind: &'static str,
    pub caps: AutoClipGameCaps,
    pub events: &'static [AutoClipEventOption],
}

impl AutoClipGameSpec {
    pub fn supports_game_events(&self) -> bool {
        self.caps.kills || self.caps.multikills || self.caps.wins
    }

    pub fn coming_soon(&self) -> bool {
        !self.supports_game_events() && !self.caps.screen
    }

    pub fn supported_events(&self) -> impl Iterator<Item = &AutoClipEventOption> {
        self.events.iter().filter(|ev| ev.flag.is_some())
    }

    pub fn upcoming_events(&self) -> impl Iterator<Item = &AutoClipEventOption> {
        self.events.iter().filter(|ev| ev.flag.is_none())
    }
}

pub fn auto_clip_game_spec(game_id: &str) -> Option<&'static AutoClipGameSpec> {
    AUTO_CLIP_GAMES
        .iter()
        .find(|spec| spec.id.eq_ignore_ascii_case(game_id))
}

const AUDIO_ONLY_CAPS: AutoClipGameCaps = AutoClipGameCaps {
    kills: false,
    multikills: false,
    wins: false,
    audio: true,
    kill_sounds: true,
    screen: false,
};

const SCREEN_CAPS: AutoClipGameCaps = AutoClipGameCaps {
    kills: false,
    multikills: false,
    wins: false,
    audio: true,
    kill_sounds: true,
    screen: true,
};

pub const AUTO_CLIP_GAMES: &[AutoClipGameSpec] = &[
    AutoClipGameSpec {
        id: "cs2",
        name: "Counter-Strike 2",
        source_kind: "GSI",
        caps: AutoClipGameCaps {
            kills: true,
            multikills: false,
            wins: true,
            audio: false,
            kill_sounds: false,
            screen: false,
        },
        events: &[
            event_supported("Kills & Headshots", AutoClipRuleFlag::Kills),
            event_supported("Round Wins", AutoClipRuleFlag::Wins),
        ],
    },
    AutoClipGameSpec {
        id: "dota2",
        name: "Dota 2",
        source_kind: "GSI",
        caps: AutoClipGameCaps {
            kills: true,
            multikills: false,
            wins: true,
            audio: false,
            kill_sounds: false,
            screen: false,
        },
        events: &[
            event_supported("Kills", AutoClipRuleFlag::Kills),
            event_supported("Match Wins", AutoClipRuleFlag::Wins),
            event_soon("Multi-Kills"),
            event_soon("Roshan / Rampage"),
        ],
    },
    AutoClipGameSpec {
        id: "lol",
        name: "League of Legends",
        source_kind: "Live API",
        caps: AutoClipGameCaps {
            kills: true,
            multikills: true,
            wins: true,
            audio: false,
            kill_sounds: false,
            screen: false,
        },
        events: &[
            event_supported("Champion Kills", AutoClipRuleFlag::Kills),
            event_supported("Multi-Kills & Ace", AutoClipRuleFlag::Multikills),
            event_supported("Victory", AutoClipRuleFlag::Wins),
        ],
    },
    AutoClipGameSpec {
        id: "valorant",
        name: "Valorant",
        source_kind: "Screen",
        caps: SCREEN_CAPS,
        events: &[
            event_supported("Kills (Screen)", AutoClipRuleFlag::ScreenKills),
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Round / Match Win"),
        ],
    },
    AutoClipGameSpec {
        id: "rocket_league",
        name: "Rocket League",
        source_kind: "Logs",
        caps: AutoClipGameCaps {
            kills: false,
            multikills: false,
            wins: false,
            audio: false,
            kill_sounds: false,
            screen: false,
        },
        events: &[
            event_soon("Goals"),
            event_soon("Match Wins"),
            event_soon("Saves"),
            event_soon("Epic Highlights"),
        ],
    },
    AutoClipGameSpec {
        id: "fortnite",
        name: "Fortnite",
        source_kind: "Audio",
        caps: AUDIO_ONLY_CAPS,
        events: &[
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Victory Royale"),
        ],
    },
    AutoClipGameSpec {
        id: "apex",
        name: "Apex Legends",
        source_kind: "Audio",
        caps: AUDIO_ONLY_CAPS,
        events: &[
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Squad Wipe"),
            event_soon("Champion"),
        ],
    },
    AutoClipGameSpec {
        id: "minecraft",
        name: "Minecraft",
        source_kind: "Logs",
        caps: AutoClipGameCaps {
            kills: true,
            multikills: true,
            wins: true,
            audio: false,
            kill_sounds: false,
            screen: false,
        },
        events: &[
            event_supported("Deaths", AutoClipRuleFlag::Kills),
            event_supported("Advancements", AutoClipRuleFlag::Multikills),
            event_supported("Boss Kills", AutoClipRuleFlag::Wins),
        ],
    },
    AutoClipGameSpec {
        id: "overwatch2",
        name: "Overwatch 2",
        source_kind: "Audio",
        caps: AUDIO_ONLY_CAPS,
        events: &[
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Play of the Game"),
            event_soon("Victory"),
        ],
    },
    AutoClipGameSpec {
        id: "r6_siege",
        name: "Rainbow Six Siege",
        source_kind: "Audio",
        caps: AUDIO_ONLY_CAPS,
        events: &[
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Round / Match Win"),
        ],
    },
    AutoClipGameSpec {
        id: "cod",
        name: "Call of Duty",
        source_kind: "Audio",
        caps: AUDIO_ONLY_CAPS,
        events: &[
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Killstreaks"),
            event_soon("Victory"),
        ],
    },
    AutoClipGameSpec {
        id: "rust",
        name: "Rust",
        source_kind: "Audio",
        caps: AUDIO_ONLY_CAPS,
        events: &[
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Raid Highlights"),
        ],
    },
    AutoClipGameSpec {
        id: "pubg",
        name: "PUBG",
        source_kind: "Audio",
        caps: AUDIO_ONLY_CAPS,
        events: &[
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Chicken Dinner"),
        ],
    },
    AutoClipGameSpec {
        id: "gta5",
        name: "Grand Theft Auto V",
        source_kind: "Audio",
        caps: AUDIO_ONLY_CAPS,
        events: &[
            event_supported("Kill Sounds", AutoClipRuleFlag::Kills),
            event_supported("Audio Highlights", AutoClipRuleFlag::Highlights),
            event_soon("Heists / Stunts"),
            event_soon("Missions"),
        ],
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AutoClipSensitivity {
    Low,
    #[default]
    Medium,
    High,
}

impl AutoClipSensitivity {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Low => "Pickiest: only huge, sustained audio spikes trigger a clip",
            Self::Medium => "Balanced: strong audio spikes trigger a clip, smaller spikes are ignored",
            Self::High => "Most sensitive: smaller or shorter audio spikes trigger more clips",
        }
    }
}

fn default_min_kills_to_clip() -> u8 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoClipConfig {
    pub enabled: bool,
    #[serde(default)]
    pub mark_only: bool,
    pub cs2_gsi_enabled: bool,
    pub lol_live_enabled: bool,
    pub audio_spike_enabled: bool,
    /// Screen-based kill detection (beta). Off by default; separate from official events and audio.
    pub screen_detection_enabled: bool,
    pub sensitivity: AutoClipSensitivity,
    pub clip_kills: bool,
    pub clip_multikills: bool,
    pub clip_wins: bool,
    #[serde(default = "default_min_kills_to_clip")]
    pub min_kills_to_clip: u8,
    pub cooldown_secs: u32,
    pub merge_window_secs: u32,
    #[serde(default)]
    pub game_rules: Vec<AutoClipGameRule>,
}

impl Default for AutoClipConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mark_only: false,
            cs2_gsi_enabled: true,
            lol_live_enabled: true,
            audio_spike_enabled: false,
            screen_detection_enabled: false,
            sensitivity: AutoClipSensitivity::Medium,
            clip_kills: true,
            clip_multikills: true,
            clip_wins: true,
            min_kills_to_clip: 1,
            cooldown_secs: 15,
            merge_window_secs: 12,
            game_rules: Vec::new(),
        }
    }
}

impl AutoClipConfig {
    pub fn match_game_id(game_name: &str) -> Option<&'static str> {
        let lower = game_name.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }

        const SUBSTRING_MATCHES: &[(&str, &[&str])] = &[
            ("cs2", &["cs2", "counter-strike", "counter strike", "cs:go", "csgo"]),
            ("dota2", &["dota 2", "dota2", "dota"]),
            ("lol", &["league of legends", "leagueclient"]),
            ("valorant", &["valorant"]),
            ("rocket_league", &["rocket league", "rocket_league", "rocketleague"]),
            ("fortnite", &["fortnite"]),
            ("apex", &["apex legends", "apex"]),
            ("minecraft", &["minecraft"]),
            ("overwatch2", &["overwatch 2", "overwatch2", "overwatch"]),
            ("r6_siege", &["rainbow six", "r6_siege", "r6 siege", "siege"]),
            ("cod", &["call of duty", "warzone", "modern warfare", "black ops"]),
            ("pubg", &["pubg", "playerunknown"]),
            ("gta5", &["grand theft auto", "gta5", "gta v"]),
        ];

        for (id, aliases) in SUBSTRING_MATCHES {
            if aliases.iter().any(|alias| lower.contains(alias)) {
                return Some(id);
            }
        }

        const TOKEN_MATCHES: &[(&str, &[&str])] = &[
            ("lol", &["lol"]),
            ("r6_siege", &["r6"]),
            ("cod", &["cod"]),
            ("rust", &["rust"]),
            ("gta5", &["gta"]),
        ];

        for (id, tokens) in TOKEN_MATCHES {
            if lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|part| tokens.contains(&part))
            {
                return Some(id);
            }
        }

        None
    }

    pub fn rule_for_game(&self, game_id: &str) -> AutoClipGameRule {
        let mut rule = self
            .game_rules
            .iter()
            .find(|r| r.game_id.eq_ignore_ascii_case(game_id))
            .cloned()
            .unwrap_or_else(|| AutoClipGameRule {
                game_id: game_id.to_owned(),
                ..AutoClipGameRule::default()
            });
        rule.enabled &= !auto_clip_game_spec(game_id).is_some_and(|spec| spec.coming_soon());
        rule
    }

    pub fn watching(&self, replay_on: bool, recording: bool) -> bool {
        self.enabled && (replay_on || (self.mark_only && recording))
    }

    pub fn screen_kills_on(&self, game_id: &str) -> bool {
        let rule = self.rule_for_game(game_id);
        self.enabled
            && self.screen_detection_enabled
            && rule.enabled
            && rule.screen_detection
            && auto_clip_game_spec(game_id).is_some_and(|spec| spec.caps.screen)
    }

    pub fn set_rule_for_game(&mut self, rule: AutoClipGameRule) {
        if let Some(existing) = self
            .game_rules
            .iter_mut()
            .find(|r| r.game_id.eq_ignore_ascii_case(&rule.game_id))
        {
            *existing = rule;
        } else {
            self.game_rules.push(rule);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AppLanguage {
    #[default]
    English,
    Deutsch,
    Greek,
    #[serde(alias = "ar-EG", alias = "Arabic")]
    ArabicEgypt,
    #[serde(alias = "ru")]
    Russian,
    #[serde(alias = "fr")]
    French,
}

impl AppLanguage {
    pub const ALL: [AppLanguage; 6] = [
        AppLanguage::English,
        AppLanguage::Deutsch,
        AppLanguage::Greek,
        AppLanguage::ArabicEgypt,
        AppLanguage::Russian,
        AppLanguage::French,
    ];

    pub fn is_rtl(self) -> bool {
        self == AppLanguage::ArabicEgypt
    }

    pub fn label(self) -> &'static str {
        match self {
            AppLanguage::English => "English",
            AppLanguage::Deutsch => "Deutsch",
            AppLanguage::Greek => "Ελληνικά",
            AppLanguage::ArabicEgypt => "العربية (مصري)",
            AppLanguage::Russian => "Русский",
            AppLanguage::French => "Français",
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            clip_length: ClipLength::Sec30,
            buffer_mode: BufferMode::SystemRam,
            resolution: Resolution::Native,
            fps: FrameRate::Fps60,
            custom_fps: None,
            codec: VideoCodec::Hevc,
            encoder_preference: EncoderPreference::Auto,
            rate_control: RateControl::Cqp,
            cqp_qp: 19,
            bitrate_mbps: 30,
            gop_secs: 2,
            container: ContainerFormat::Mp4,
            game_audio_device: "Default System Output".to_owned(),
            game_audio_volume: 100,
            mic_device: "Default Input Device".to_owned(),
            mic_enabled: true,
            mic_input_mode: MicInputMode::default(),
            mic_volume: 85,
            clip_editor_enabled: true,
            clip_editor_v2_migrated: true,
            separate_audio_tracks: false,
            audio_tracks_v2_migrated: true,
            excluded_apps: Vec::new(),
            voice_comms_app: default_voice_comms_app(),
            voice_track_enabled: default_voice_track_enabled(),
            voice_audio_volume: default_voice_audio_volume(),
            music_app: default_music_app(),
            music_track_enabled: false,
            music_audio_volume: default_music_audio_volume(),
            custom_audio_tracks: Vec::new(),
            voice_clip_enabled: false,
            voice_clip_phrase: default_voice_clip_phrase(),
            controller_hotkeys: Default::default(),
            hotkey_toggle_app: unbound_app(),
            hotkey_save_clip: "F8".to_owned(),
            hotkey_save_clip_secondary: String::new(),
            replay_length_secondary_secs: default_replay_length_secondary_secs(),
            hotkey_toggle_mic: "Ctrl+M".to_owned(),
            hotkey_add_bookmark: "F9".to_owned(),
            hotkey_toggle_recording: default_hotkey_toggle_recording(),
            hotkey_toggle_replay: default_hotkey_toggle_replay(),
            hotkey_push_to_talk: default_hotkey_push_to_talk(),
            allow_overlapping_clips: false,
            clips_folder: default_clips_folder().to_string_lossy().into_owned(),
            max_storage_gb: 0,
            auto_delete_oldest: false,
            accent_color: AccentColor::White,
            replay_on: true,
            auto_start_capture: false,
            start_with_windows: false,
            close_ui_on_game_launch: false,
            background_image_path: String::new(),
            background_blur: 0,
            background_brightness: 55,
            auto_adjust_palette: true,
            custom_accent_rgb: None,
            medal_accent_rgb: None,
            steamgriddb_api_key: String::new(),
            custom_games: Vec::new(),
            ignored_games: Vec::new(),
            onboarding_completed: false,
            discord_rich_presence: true,
            discord_app_id: DEFAULT_DISCORD_APP_ID.to_owned(),
            clip_post_buffer_secs: 0,
            suppress_recording_close_prompt: false,
            capture_sharpen: SharpenLevel::Off,
            colors: ColorAdjust::default(),
            keystrokes: KeystrokeConfig::default(),
            cloud: CloudConfig::default(),
            auto_switch_to_game: false,
            stretch_clips_16_9: false,
            stretch_to_16_9: false,
            profile_name: String::new(),
            profile_avatar_path: String::new(),
            custom_game_covers: std::collections::BTreeMap::new(),
            hidden_game_covers: Vec::new(),
            encode_budget_pixels_per_sec: 0,
            encode_budgets: EncodeBudgets::default(),
            encode_budget_gpu: String::new(),
            language: AppLanguage::English,
            window_width: None,
            window_height: None,
            window_x: None,
            window_y: None,
            last_tab: None,
            last_export_preset: default_last_export_preset(),
            custom_export_cap_mb: default_custom_export_cap_mb(),
            eco_mode: EcoMode::Auto,
            h264_120fps_ok: false,
            ui_theme: UiTheme::Rewind,
            app_size_pct: 0,
            auto_clip: AutoClipConfig::default(),
            desktop_monitor_index: 0,
            custom_keybind_sounds_enabled: false,
            custom_sound_master_volume: default_custom_sound_master_volume(),
            custom_sound_clip: String::new(),
            custom_sound_clip_volume: default_custom_sound_volume(),
            custom_sound_record_start: String::new(),
            custom_sound_record_start_volume: default_custom_sound_volume(),
            custom_sound_record_stop: String::new(),
            custom_sound_record_stop_volume: default_custom_sound_volume(),
            custom_sound_mic_unmute: String::new(),
            custom_sound_mic_unmute_volume: default_custom_sound_volume(),
            custom_sound_mic_mute: String::new(),
            custom_sound_mic_mute_volume: default_custom_sound_volume(),
            custom_sound_bookmark: String::new(),
            custom_sound_bookmark_volume: default_custom_sound_volume(),
            custom_sound_replay: String::new(),
            custom_sound_replay_volume: default_custom_sound_volume(),
            snip_enabled: false,
            snip_replace_win_shift_s: false,
            snip_hotkey: default_snip_hotkey(),
            snip_auto_copy: default_snip_auto_copy(),
            snip_auto_save: default_snip_auto_save(),
            snip_folder: String::new(),
            overlay: OverlayConfig::default(),
        }
    }
}

fn default_custom_sound_volume() -> u32 {
    80
}

fn default_custom_sound_master_volume() -> u32 {
    100
}

pub const DEFAULT_CUSTOM_EXPORT_CAP_MB: u32 = 25;

fn default_custom_export_cap_mb() -> u32 {
    DEFAULT_CUSTOM_EXPORT_CAP_MB
}

fn default_last_export_preset() -> String {
    "discord".to_owned()
}

pub const DEFAULT_DISCORD_APP_ID: &str = "1574498981218746409";

fn unbound_app() -> String { "None".to_owned() }

fn default_hotkey_toggle_recording() -> String {
    "F10".to_owned()
}

fn default_hotkey_toggle_replay() -> String {
    "None".to_owned()
}

fn default_hotkey_push_to_talk() -> String {
    "Mouse 4".to_owned()
}

fn default_snip_hotkey() -> String {
    "Ctrl+Shift+S".to_owned()
}

fn default_snip_auto_copy() -> bool {
    true
}

fn default_snip_auto_save() -> bool {
    true
}

fn default_voice_comms_app() -> String {
    "Discord.exe".to_owned()
}

fn default_clip_editor_enabled() -> bool {
    true
}

fn default_voice_track_enabled() -> bool {
    true
}

fn default_voice_audio_volume() -> u32 {
    100
}

fn default_music_app() -> String {
    "Spotify.exe".to_owned()
}

fn default_music_audio_volume() -> u32 {
    100
}

fn default_custom_track_enabled() -> bool {
    true
}

fn default_custom_track_volume() -> u32 {
    100
}

fn default_voice_clip_phrase() -> String {
    "Rewind, clip that".to_owned()
}

fn default_replay_length_secondary_secs() -> u32 {
    60
}

pub(crate) fn clamp_secondary_length(secs: u32) -> u32 {
    secs.clamp(5, 300)
}

pub fn normalize_loaded_config(mut cfg: AppConfig) -> AppConfig {
    if !cfg.audio_tracks_v2_migrated {
        cfg.separate_audio_tracks = false;
        cfg.audio_tracks_v2_migrated = true;
    }
    if !cfg.clip_editor_v2_migrated {
        cfg.clip_editor_enabled = true;
        cfg.clip_editor_v2_migrated = true;
    }
    if cfg.discord_app_id.trim().is_empty() {
        cfg.discord_app_id = DEFAULT_DISCORD_APP_ID.to_owned();
    }
    if cfg.clips_folder.trim().is_empty() {
        cfg.clips_folder = default_clips_folder().to_string_lossy().into_owned();
    }
    keep_clips_out_of_exports(&mut cfg, reserved_exports_dir().as_deref());
    if cfg.max_storage_gb != 0 && cfg.max_storage_gb < 10 {
        cfg.max_storage_gb = 10;
    }
    cfg.clip_post_buffer_secs = match cfg.clip_post_buffer_secs {
        5 | 10 | 15 => cfg.clip_post_buffer_secs,
        _ => 0,
    };
    if cfg.voice_comms_app.trim().is_empty() {
        cfg.voice_comms_app = default_voice_comms_app();
    } else {
        cfg.voice_comms_app = cfg.voice_comms_app.trim().to_owned();
    }
    if cfg.voice_clip_phrase.trim().is_empty() {
        cfg.voice_clip_phrase = default_voice_clip_phrase();
    } else {
        cfg.voice_clip_phrase = cfg.voice_clip_phrase.trim().to_owned();
    }
    cfg.voice_audio_volume = cfg.voice_audio_volume.min(100);
    if cfg.music_app.trim().is_empty() {
        cfg.music_app = default_music_app();
    } else {
        cfg.music_app = cfg.music_app.trim().to_owned();
    }
    cfg.music_audio_volume = cfg.music_audio_volume.min(100);
    cfg.custom_audio_tracks.truncate(MAX_CUSTOM_AUDIO_TRACKS);
    for track in &mut cfg.custom_audio_tracks {
        track.name = clean_track_name(&track.name);
        track.app = track.target_app().unwrap_or_default().to_owned();
        track.volume = track.volume.min(100);
    }
    let mut dedup_excluded = Vec::with_capacity(cfg.excluded_apps.len());
    for raw in cfg.excluded_apps.drain(..) {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        if !dedup_excluded
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(t))
        {
            dedup_excluded.push(t.to_owned());
        }
    }
    cfg.excluded_apps = dedup_excluded;
    cfg.cqp_qp = cfg.cqp_qp.clamp(10, 32);
    cfg.set_effective_fps(cfg.effective_fps());
    cfg.custom_export_cap_mb = cfg.custom_export_cap_mb.clamp(5, 500);
    cfg.auto_clip.cooldown_secs = cfg.auto_clip.cooldown_secs.clamp(5, 120);
    cfg.auto_clip.min_kills_to_clip = cfg.auto_clip.min_kills_to_clip.clamp(1, 5);
    cfg.auto_clip.merge_window_secs = cfg.auto_clip.merge_window_secs.clamp(3, 60);
    let preset_key = cfg.last_export_preset.trim().to_ascii_lowercase();
    cfg.last_export_preset = if matches!(
        preset_key.as_str(),
        "discord" | "custom" | "h264" | "original"
    ) {
        preset_key
    } else {
        "discord".to_owned()
    };
    cfg.custom_sound_master_volume = cfg.custom_sound_master_volume.min(100);
    cfg.custom_sound_clip = cfg.custom_sound_clip.trim().to_owned();
    cfg.custom_sound_clip_volume = cfg.custom_sound_clip_volume.min(100);
    cfg.custom_sound_record_start = cfg.custom_sound_record_start.trim().to_owned();
    cfg.custom_sound_record_start_volume = cfg.custom_sound_record_start_volume.min(100);
    cfg.custom_sound_record_stop = cfg.custom_sound_record_stop.trim().to_owned();
    cfg.custom_sound_record_stop_volume = cfg.custom_sound_record_stop_volume.min(100);
    cfg.custom_sound_mic_unmute = cfg.custom_sound_mic_unmute.trim().to_owned();
    cfg.custom_sound_mic_unmute_volume = cfg.custom_sound_mic_unmute_volume.min(100);
    cfg.custom_sound_mic_mute = cfg.custom_sound_mic_mute.trim().to_owned();
    cfg.custom_sound_mic_mute_volume = cfg.custom_sound_mic_mute_volume.min(100);
    cfg.custom_sound_bookmark = cfg.custom_sound_bookmark.trim().to_owned();
    cfg.custom_sound_bookmark_volume = cfg.custom_sound_bookmark_volume.min(100);
    cfg.custom_sound_replay = cfg.custom_sound_replay.trim().to_owned();
    cfg.custom_sound_replay_volume = cfg.custom_sound_replay_volume.min(100);
    for hotkey in [
        &mut cfg.hotkey_toggle_app,
        &mut cfg.hotkey_save_clip,
        &mut cfg.hotkey_toggle_mic,
        &mut cfg.hotkey_add_bookmark,
        &mut cfg.hotkey_toggle_recording,
        &mut cfg.hotkey_toggle_replay,
        &mut cfg.hotkey_push_to_talk,
        &mut cfg.snip_hotkey,
    ] {
        *hotkey = match hotkey.trim() {
            "" => "None".to_owned(),
            combo if combo.eq_ignore_ascii_case("none") => "None".to_owned(),
            combo => combo.to_owned(),
        };
    }
    cfg.hotkey_save_clip_secondary = match cfg.hotkey_save_clip_secondary.trim() {
        combo if combo.eq_ignore_ascii_case("none") => String::new(),
        combo => combo.to_owned(),
    };
    cfg.replay_length_secondary_secs = clamp_secondary_length(cfg.replay_length_secondary_secs);
    cfg.snip_folder = cfg.snip_folder.trim().to_owned();
    cfg.overlay = cfg.overlay.normalized();
    cfg
}

fn salvage_config(raw: &str) -> Option<AppConfig> {
    let read = |table: &toml::Table| toml::from_str::<AppConfig>(&toml::to_string(table).ok()?).ok();
    let mut table: toml::Table = toml::from_str(raw).ok()?;
    table.retain(|key, value| {
        read(&toml::Table::from_iter([(key.to_owned(), value.clone())])).is_some()
    });
    read(&table)
}

fn is_cargo_test_exe(exe: &Path) -> bool {
    exe.file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.rsplit_once('-'))
        .is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl AppConfig {
    pub fn effective_fps(&self) -> u32 {
        self.custom_fps
            .map(|fps| fps.clamp(MIN_FPS, MAX_FPS))
            .filter(|&fps| FrameRate::nearest(fps) == self.fps)
            .unwrap_or(self.fps.as_u32())
    }

    pub fn set_effective_fps(&mut self, fps: u32) {
        let fps = fps.clamp(MIN_FPS, MAX_FPS);
        self.fps = FrameRate::nearest(fps);
        self.custom_fps = (self.fps.as_u32() != fps).then_some(fps);
    }

    pub fn h264_fps_blocked(&self) -> bool {
        self.codec == VideoCodec::H264
            && self.effective_fps() > FASTEST_UNPROBED_H264_FPS
            && !self.h264_speed_known()
    }

    pub fn h264_speed_known(&self) -> bool {
        self.h264_120fps_ok || self.encode_budgets.h264 > 0
    }

    pub fn effective_overlay_config(&self) -> OverlayConfig {
        let mut ov = self.overlay.clone().normalized();
        ov.medal_style = self.ui_theme == UiTheme::Medal;
        ov
    }

    pub fn effective_snip_folder(&self) -> PathBuf {
        if self.snip_folder.trim().is_empty() {
            default_snip_folder()
        } else {
            PathBuf::from(self.snip_folder.trim())
        }
    }
    pub fn app_data_dir() -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
            if cfg!(debug_assertions) && is_cargo_test_exe(&exe) {
                return std::env::temp_dir().join("rewind-tests");
            }
            if let Some(dir) = crate::win_ffi::package_local_state_dir() {
                return dir;
            }
            if let Some(dir) = exe.parent() {
                if dir.join("portable.flag").exists() {
                    return dir.join("data");
                }
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            PathBuf::from(appdata).join("Rewind")
        } else {
            PathBuf::from(".").join(".rewind")
        }
    }

    pub fn take_last_load_warning() -> Option<String> {
        LAST_CONFIG_WARNING
            .get_or_init(|| std::sync::Mutex::new(None))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    pub fn load_from_dir(dir: &Path) -> Self {
        let import_pending = import_pending(dir);
        let toml_path = dir.join("config.toml");
        let mut toml_err: Option<String> = None;
        match fs::read_to_string(&toml_path) {
            Ok(raw) => match toml::from_str::<AppConfig>(&raw) {
                Ok(cfg) => return normalize_loaded_config(cfg),
                Err(e) => toml_err = Some(e.to_string()),
            },
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                toml_err = Some(e.to_string());
            }
            Err(_) => {}
        }

        let json_path = dir.join("config.json");
        let mut json_err: Option<String> = None;
        if toml_err.is_none() {
            match fs::read_to_string(&json_path) {
                Ok(raw) => match serde_json::from_str::<AppConfig>(&raw) {
                    Ok(cfg) => return normalize_loaded_config(cfg),
                    Err(e) => json_err = Some(e.to_string()),
                },
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    json_err = Some(e.to_string());
                }
                Err(_) => {}
            }
        }

        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut salvaged = None;
        if let Some(err) = toml_err {
            salvaged = fs::read_to_string(&toml_path).ok().and_then(|raw| salvage_config(&raw));
            let bad = dir.join(format!("config.toml.bad.{unix}"));
            let _ = fs::rename(&toml_path, &bad);
            let msg = format!(
                "config.toml failed to parse ({err}); backed up to {} and {}.",
                bad.display(),
                if salvaged.is_some() { "kept every setting that still works" } else { "reset to defaults" }
            );
            crate::log::error("config", &msg);
            *LAST_CONFIG_WARNING
                .get_or_init(|| std::sync::Mutex::new(None))
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(msg);
        } else if let Some(err) = json_err {
            let bad = dir.join(format!("config.json.bad.{unix}"));
            let _ = fs::rename(&json_path, &bad);
            let msg = format!(
                "config.json failed to parse ({err}); backed up to {} and reset to defaults.",
                bad.display()
            );
            crate::log::error("config", &msg);
            *LAST_CONFIG_WARNING
                .get_or_init(|| std::sync::Mutex::new(None))
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(msg);
        }

        let cfg = salvaged.map_or_else(Self::default, normalize_loaded_config);
        if !import_pending {
            let _ = cfg.save_to_dir(dir);
        }
        cfg
    }

    pub fn save_to_dir(&self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let _ = fs::create_dir_all(&self.clips_folder);
        if let Ok(toml_txt) = toml::to_string_pretty(self) {
            write_atomic(&dir.join("config.toml"), toml_txt.as_bytes())?;
        }
        if let Ok(json_txt) = serde_json::to_string_pretty(self) {
            write_atomic(&dir.join("config.json"), json_txt.as_bytes())?;
        }
        Ok(())
    }

    pub fn estimated_clip_mb(&self) -> u32 {
        self.estimated_clip_mb_for((1920, 1080))
    }

    pub fn estimated_clip_mb_for(&self, source: (u32, u32)) -> u32 {
        let effective_mbps = match self.rate_control {
            RateControl::Cqp => {
                let res_scale = match self.resolution {
                    Resolution::K4 => 2.8,
                    Resolution::P1440 => 1.6,
                    Resolution::P1080 => 1.0,
                    Resolution::P720 => 0.55,
                    Resolution::Native => {
                        let px = self.resolution.resolved_pixel_count(source) as f32;
                        (px / (1920.0 * 1080.0)).clamp(0.45, 3.0)
                    }
                };
                let fps_scale = size_factor_of_fps(self.effective_fps());
                let codec_scale = match self.codec {
                    VideoCodec::Hevc => 1.0,
                    VideoCodec::Av1 => 0.80,
                    VideoCodec::H264 => 1.35,
                };
                let qp = self.cqp_qp.clamp(10, 28) as f32;
                let qp_scale = 2.0_f32.powf((20.0 - qp) / 6.0);
                (18.0 * res_scale * fps_scale * codec_scale * qp_scale).clamp(4.0, 240.0)
            }
            RateControl::Cbr => self.bitrate_mbps as f32,
        };
        let total_secs = self.replay_retention_secs() as f32;
        ((effective_mbps * total_secs) / 8.0).round() as u32
    }

    pub fn secondary_save_hotkey(&self) -> Option<(u32, u32)> {
        let combo = crate::win_ffi::parse_hotkey_combo(&self.hotkey_save_clip_secondary)?;
        (crate::win_ffi::parse_hotkey_combo(&self.hotkey_save_clip) != Some(combo)).then_some(combo)
    }

    pub fn clip_secs(&self, secondary: bool) -> u32 {
        if secondary {
            clamp_secondary_length(self.replay_length_secondary_secs)
        } else {
            self.clip_length.seconds()
        }
    }

    pub fn total_replay_window_secs(&self) -> u32 {
        self.replay_window_secs(false)
    }

    pub fn replay_window_secs(&self, secondary: bool) -> u32 {
        let post = match self.clip_post_buffer_secs {
            5 | 10 | 15 => self.clip_post_buffer_secs,
            _ => 0,
        };
        self.clip_secs(secondary).saturating_add(post)
    }

    /// Extra ring-buffer retention so a multi-kill burst (which waits for the merge
    /// window before saving) still has the lead-up to its first event.
    pub fn auto_clip_retention_slack_secs(&self) -> u32 {
        if self.auto_clip.enabled && !self.auto_clip.mark_only {
            self.auto_clip.merge_window_secs.clamp(3, 60).saturating_add(10)
        } else {
            0
        }
    }

    /// Ring-buffer retention window: normal replay window plus Auto Clip burst slack.
    pub fn replay_retention_secs(&self) -> u32 {
        let base = self
            .total_replay_window_secs()
            .max(self.secondary_save_hotkey().map_or(0, |_| self.replay_window_secs(true)))
            .saturating_add(self.auto_clip_retention_slack_secs());
        if self.auto_clip.screen_kills_on("valorant") && !self.auto_clip.mark_only {
            base.max(SCREEN_DETECTION_RETENTION_SECS)
        } else {
            base
        }
    }

    pub fn custom_audio_track_names(&self) -> Vec<String> {
        self.custom_audio_tracks.iter().enumerate().map(|(slot, t)| t.display_name(slot)).collect()
    }

    pub fn recorded_custom_tracks(&self) -> usize {
        let recorded = |t: &&CustomAudioTrack| t.enabled && t.target_app().is_some();
        if self.separate_audio_tracks {
            self.custom_audio_tracks.iter().take(MAX_CUSTOM_AUDIO_TRACKS).filter(recorded).count()
        } else {
            0
        }
    }

    pub fn ring_buffer_budget_bytes(&self) -> usize {
        self.ring_buffer_budget_bytes_for((1920, 1080))
    }

    pub fn ring_buffer_budget_bytes_for(&self, source: (u32, u32)) -> usize {
        let clip_mb = self.estimated_clip_mb_for(source) as u64;
        let audio_kb_per_sec = 384 + 192 * self.recorded_custom_tracks() as u64;
        let audio_mb = (self.replay_retention_secs() as u64 * audio_kb_per_sec) / 1024;
        let headroom_pct = match self.rate_control {
            RateControl::Cqp => 300,
            RateControl::Cbr => 180,
        };
        let with_headroom = (clip_mb.saturating_mul(headroom_pct) / 100) + audio_mb + 16;
        with_headroom.clamp(48, 4096) as usize * 1024 * 1024
    }

    pub fn fits_encode_budget(&self, budget_pixels_per_sec: u64) -> bool {
        self.fits_encode_budget_for((1920, 1080), budget_pixels_per_sec)
    }

    pub fn fits_encode_budget_for(&self, source: (u32, u32), budget_pixels_per_sec: u64) -> bool {
        crate::config::fits_encode_budget(
            self.resolution.resolved_pixel_count(source) * self.effective_fps() as u64,
            budget_pixels_per_sec,
        )
    }

    pub fn downgrade_to_encode_budget(&mut self, budget_pixels_per_sec: u64) -> bool {
        let h264_120_ok = self.h264_speed_known() || budget_pixels_per_sec == 0;
        self.downgrade_to_encode_budget_for((1920, 1080), budget_pixels_per_sec, h264_120_ok)
    }

    pub fn downgrade_to_encode_budget_for(
        &mut self,
        source: (u32, u32),
        budget_pixels_per_sec: u64,
        h264_120_ok: bool,
    ) -> bool {
        let before = (self.resolution, self.effective_fps());
        let h264_too_fast =
            |fps| self.codec == VideoCodec::H264 && fps > FASTEST_UNPROBED_H264_FPS && !h264_120_ok;
        let wanted = if h264_too_fast(before.1) { FASTEST_UNPROBED_H264_FPS } else { before.1 };
        let max_px = self.resolution.resolved_pixel_count(source);
        let fits = |pixels: u64, fps: u32| {
            crate::config::fits_encode_budget(pixels * fps as u64, budget_pixels_per_sec)
        };
        let picked = if fits(max_px, wanted) {
            (self.resolution, wanted)
        } else {
            std::iter::once(wanted)
                .chain([120, 60, 30].into_iter().filter(|&fps| fps < wanted && !h264_too_fast(fps)))
                .flat_map(|fps| [Resolution::P1440, Resolution::P1080, Resolution::P720].map(|res| (res, fps)))
                .filter(|&(res, fps)| res.pixel_count() <= max_px && (fps <= 120 || res != Resolution::P720))
                .find(|&(res, fps)| fits(res.pixel_count(), fps))
                .unwrap_or((Resolution::P720, wanted.min(30)))
        };
        self.resolution = picked.0;
        self.set_effective_fps(picked.1);
        picked != before
    }

    pub fn effective_accent_rgb(&self) -> [u8; 3] {
        if self.ui_theme == UiTheme::Medal {
            if let Some(rgb) = self.medal_accent_rgb {
                return rgb;
            }
            return [0xFF, 0xFF, 0xFF];
        }
        if let Some(rgb) = self.custom_accent_rgb {
            return rgb;
        }
        self.accent_color.rgb()
    }

    #[cfg(feature = "ui")]
    pub fn effective_accent_color(&self) -> Color32 {
        let [r, g, b] = self.effective_accent_rgb();
        Color32::from_rgb(r, g, b)
    }

    pub fn theme_accent_rgb(&self) -> Option<[u8; 3]> {
        if self.ui_theme == UiTheme::Medal {
            self.medal_accent_rgb
        } else {
            self.custom_accent_rgb
        }
    }

    pub fn set_theme_accent_rgb(&mut self, rgb: Option<[u8; 3]>) {
        if self.ui_theme == UiTheme::Medal {
            self.medal_accent_rgb = rgb;
        } else {
            self.custom_accent_rgb = rgb;
        }
    }
}

fn classic_data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("Rewind"))
}

const CLASSIC_FILES: [&str; 3] = ["config.toml", "clips.db", "clips.db-wal"];
const DESKTOP_FILES: [&str; 4] = ["config.toml", "config.json", "clips.db", "clips.db-wal"];

fn staged_import_dir(dir: &Path) -> PathBuf {
    dir.join("desktop-import")
}

fn needs_classic_import(classic: &Path, dir: &Path) -> bool {
    staged_import_dir(dir).join("ready").exists()
        || (classic.join("config.toml").exists()
            && !dir.join("config.toml").exists()
            && !dir.join("clips.db").exists())
}

fn stage_classic_data(classic: &Path, dir: &Path) -> std::io::Result<()> {
    let staged = staged_import_dir(dir);
    if staged.exists() {
        fs::remove_dir_all(&staged)?;
    }
    fs::create_dir_all(&staged)?;
    copy_data_files(classic, &staged, &CLASSIC_FILES)?;
    fs::File::create(staged.join("ready"))?.sync_all()
}

fn copy_data_files(from: &Path, to: &Path, names: &[&str]) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for name in names {
        if from.join(name).exists() {
            fs::copy(from.join(name), to.join(name))?;
            fs::OpenOptions::new().write(true).open(to.join(name))?.sync_all()?;
        }
    }
    Ok(())
}

fn publish_staged_data(dir: &Path) -> std::io::Result<()> {
    let staged = staged_import_dir(dir);
    for name in CLASSIC_FILES {
        if staged.join(name).exists() {
            fs::rename(staged.join(name), dir.join(name))?;
        }
    }
    if staged.join("previous").exists() {
        fs::rename(staged.join("previous"), backup_dir(dir, "desktop"))?;
    }
    fs::remove_file(staged.join("ready"))?;
    let _ = fs::remove_dir_all(staged);
    Ok(())
}

fn run_classic_import(classic: &Path, dir: &Path) -> std::io::Result<()> {
    if !staged_import_dir(dir).join("ready").exists() {
        stage_classic_data(classic, dir)?;
    }
    publish_staged_data(dir)
}

const STORE_FAMILY_NAME: &str = "Biobuch.Rewind-GameClipper_24bswqhywsp5g";
const STORE_ANSWERED: &str = "store-import.done";

fn store_data_dir(dir: &Path) -> Option<PathBuf> {
    if crate::win_ffi::is_packaged() || classic_data_dir().as_deref() != Some(dir) {
        return None;
    }
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("Packages").join(STORE_FAMILY_NAME).join("LocalState"))
}

fn has_own_data(dir: &Path) -> bool {
    ["config.toml", "config.json", "clips.db"].iter().any(|name| dir.join(name).exists())
}

fn has_new_store_data(store: &Path, dir: &Path) -> bool {
    store.join("config.toml").exists()
        && store.join("clips.db").exists()
        && !staged_import_dir(store).join("ready").exists()
        && !staged_import_dir(dir).join("ready").exists()
        && !dir.join(STORE_ANSWERED).exists()
}

fn needs_store_import(store: &Path, dir: &Path) -> bool {
    staged_import_dir(dir).join("ready").exists()
        || (has_new_store_data(store, dir) && !has_own_data(dir))
}

fn backup_dir(dir: &Path, version: &str) -> PathBuf {
    dir.join(format!("backup-{version}-{}", crate::win_ffi::unix_now_secs()))
}

fn copy_store_data(store: &Path, to: &Path) -> std::io::Result<()> {
    let had_log = store.join("clips.db-wal").exists();
    copy_data_files(store, to, &CLASSIC_FILES)?;
    let complete = |dir: &Path| {
        dir.join("config.toml").exists()
            && dir.join("clips.db").exists()
            && dir.join("clips.db-wal").exists() == had_log
    };
    if complete(to) && complete(store) {
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "The files of the Microsoft Store version are no longer complete.",
    ))
}

fn stage_store_data(store: &Path, dir: &Path) -> std::io::Result<()> {
    let staged = staged_import_dir(dir);
    if staged.exists() {
        fs::remove_dir_all(&staged)?;
    }
    if has_own_data(dir) {
        copy_data_files(dir, &staged.join("previous"), &DESKTOP_FILES)?;
    }
    copy_store_data(store, &staged)?;
    if !staged.join("clips.db-wal").exists() {
        fs::File::create(staged.join("clips.db-wal"))?.sync_all()?;
    }
    fs::File::create(staged.join("ready"))?.sync_all()
}

fn run_store_import(store: &Path, dir: &Path) -> std::io::Result<bool> {
    if staged_import_dir(dir).join("undo").exists() {
        undo_store_import(dir)?;
        return Ok(false);
    }
    if !staged_import_dir(dir).join("ready").exists() {
        stage_store_data(store, dir)?;
    }
    fs::write(dir.join(STORE_ANSWERED), "")?;
    publish_staged_data(dir)?;
    Ok(true)
}

fn undo_store_import(dir: &Path) -> std::io::Result<()> {
    let staged = staged_import_dir(dir);
    let previous = staged.join("previous");
    if staged.join("ready").exists() {
        let undoing = staged.join("undo").exists();
        if !undoing && !previous.exists() && CLASSIC_FILES.iter().all(|name| !staged.join(name).exists()) {
            return fs::remove_dir_all(staged);
        }
        if !undoing {
            fs::File::create(staged.join("undo"))?.sync_all()?;
        }
        if previous.exists() {
            copy_data_files(&previous, dir, &DESKTOP_FILES)?;
        }
        for name in DESKTOP_FILES {
            if !previous.join(name).exists() && dir.join(name).exists() {
                fs::remove_file(dir.join(name))?;
            }
        }
        if dir.join(STORE_ANSWERED).exists() {
            fs::remove_file(dir.join(STORE_ANSWERED))?;
        }
        fs::remove_file(staged.join("ready"))?;
    }
    if staged.exists() {
        fs::remove_dir_all(staged)?;
    }
    Ok(())
}

fn decline_store_data(store: &Path, dir: &Path) -> std::io::Result<()> {
    copy_store_data(store, &backup_dir(dir, "store"))?;
    fs::write(dir.join(STORE_ANSWERED), "")
}

pub fn must_choose_store_data(dir: &Path) -> bool {
    store_data_dir(dir).is_some_and(|store| has_new_store_data(&store, dir) && has_own_data(dir))
}

pub fn import_store_data(dir: &Path) -> std::io::Result<bool> {
    let Some(store) = store_data_dir(dir) else {
        return Ok(false);
    };
    let imported = run_store_import(&store, dir)?;
    if imported {
        crate::log::info("config", "copied settings and clip list from the Microsoft Store version");
    }
    Ok(imported)
}

pub fn keep_desktop_data(dir: &Path) -> std::io::Result<()> {
    store_data_dir(dir).map_or(Ok(()), |store| decline_store_data(&store, dir))
}

pub fn import_pending(dir: &Path) -> bool {
    if crate::win_ffi::is_packaged() {
        classic_data_dir().is_some_and(|classic| needs_classic_import(&classic, dir))
    } else {
        store_data_dir(dir).is_some_and(|store| needs_store_import(&store, dir))
    }
}

pub fn import_other_version(dir: &Path) -> std::io::Result<bool> {
    if !import_pending(dir) {
        return Ok(false);
    }
    if !crate::win_ffi::is_packaged() {
        return import_store_data(dir);
    }
    let Some(classic) = classic_data_dir() else {
        return Ok(false);
    };
    run_classic_import(&classic, dir)?;
    crate::log::info("config", "copied settings and clip list from the desktop version");
    Ok(true)
}

pub fn skip_import(dir: &Path) -> std::io::Result<()> {
    if !crate::win_ffi::is_packaged() {
        return undo_store_import(dir);
    }
    let staged = staged_import_dir(dir);
    if staged.exists() {
        fs::remove_dir_all(staged)?;
    }
    AppConfig::default().save_to_dir(dir)
}

pub fn store_exports_dir() -> PathBuf {
    default_clips_folder().with_file_name("Rewind Exports")
}

pub fn reserved_exports_dir() -> Option<PathBuf> {
    crate::win_ffi::is_packaged().then(store_exports_dir)
}

pub fn is_inside_exports(path: &Path, exports: Option<&Path>) -> bool {
    let comparable = |path: &Path| {
        let full = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let text = full.to_string_lossy().replace('/', "\\").to_lowercase();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    };
    exports.is_some_and(|exports| comparable(path).starts_with(comparable(exports)))
}

fn keep_clips_out_of_exports(cfg: &mut AppConfig, exports: Option<&Path>) {
    if is_inside_exports(Path::new(&cfg.clips_folder), exports) {
        cfg.clips_folder = default_clips_folder().to_string_lossy().into_owned();
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp_name = format!(
        "{}.tmp.{}.{:?}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("config"),
        std::process::id(),
        std::thread::current().id()
    )
    .replace(['(', ')', ' '], "");
    let tmp = path.with_file_name(tmp_name);
    fs::write(&tmp, data)?;

    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};
    let src_w: Vec<u16> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst_w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut last_err = None;
    for _ in 0..4 {
        let res = unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING,
            )
        };
        match res {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(std::io::Error::other(e.to_string()));
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(last_err.unwrap_or_else(|| std::io::Error::other("MoveFileExW failed")))
}

pub fn default_clips_folder() -> PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        PathBuf::from(profile).join("Videos").join("Rewind")
    } else {
        PathBuf::from(".").join("RewindClips")
    }
}

pub fn default_snip_folder() -> PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        PathBuf::from(profile).join("Pictures").join("Rewind")
    } else {
        default_clips_folder().join("Screenshots")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_playstation_choice_still_loads() {
        let style = |name: &str| serde_json::from_str::<ControllerLabelStyle>(&format!("\"{name}\"")).unwrap();
        assert_eq!(style("PlayStation"), ControllerLabelStyle::Ps5);
        for kept in ControllerLabelStyle::ALL {
            assert_eq!(style(&format!("{kept:?}")), kept);
        }
    }

    #[test]
    fn the_cloud_is_off_at_first_and_only_later_clips_are_sent_on_their_own() {
        let old: AppConfig = toml::from_str("replay_on = true").unwrap_or_default();
        assert_eq!(old.cloud, CloudConfig::default());
        assert!(!old.cloud.enabled && !old.cloud.auto_upload && old.cloud.local_delete_after_days.is_none());
        let mut cfg = AppConfig::default();
        cfg.cloud.local_delete_after_days = Some(0);
        cfg.cloud.s3_bucket = "clips".to_owned();
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert_eq!(toml::from_str::<AppConfig>(&text).unwrap().cloud, cfg.cloud);

        let off = CloudConfig { enabled: true, ..Default::default() };
        let mut on = CloudConfig { auto_upload: true, ..off.clone() };
        on.follow(&off, 100);
        assert_eq!(on.auto_upload_since_unix, 100);
        let mut stale = CloudConfig { auto_upload_since_unix: 0, ..on.clone() };
        stale.follow(&on, 200);
        assert_eq!(stale.auto_upload_since_unix, 100);
    }

    #[test]
    fn downgrade_4k60_at_250_mpix_budget() {
        let mut cfg = AppConfig {
            codec: VideoCodec::Hevc,
            resolution: Resolution::K4,
            fps: FrameRate::Fps60,
            ..AppConfig::default()
        };
        assert!(cfg.downgrade_to_encode_budget(250_000_000));
        assert_eq!(cfg.resolution, Resolution::P1440);
        assert_eq!(cfg.fps, FrameRate::Fps60);
    }

    #[test]
    fn downgrade_keeps_modes_that_fit() {
        let mut cfg = AppConfig {
            codec: VideoCodec::Hevc,
            resolution: Resolution::P1080,
            fps: FrameRate::Fps60,
            ..AppConfig::default()
        };
        assert!(!cfg.downgrade_to_encode_budget(250_000_000));
        assert_eq!(cfg.resolution, Resolution::P1080);
        assert_eq!(cfg.fps, FrameRate::Fps60);
    }

    #[test]
    fn h264_120fps_unlocked_when_probed_and_falls_back_when_unsupported() {
        let mut cfg_ok = AppConfig {
            codec: VideoCodec::H264,
            resolution: Resolution::P1080,
            fps: FrameRate::Fps120,
            h264_120fps_ok: true,
            ..AppConfig::default()
        };
        assert!(!cfg_ok.downgrade_to_encode_budget(280_000_000));
        assert_eq!(cfg_ok.fps, FrameRate::Fps120);

        let mut cfg_no = AppConfig {
            codec: VideoCodec::H264,
            resolution: Resolution::P1080,
            fps: FrameRate::Fps120,
            h264_120fps_ok: false,
            ..AppConfig::default()
        };
        assert!(cfg_no.downgrade_to_encode_budget(280_000_000));
        assert_eq!(cfg_no.fps, FrameRate::Fps90);

        let loaded = normalize_loaded_config(AppConfig {
            codec: VideoCodec::H264,
            fps: FrameRate::Fps120,
            ..AppConfig::default()
        });
        assert_eq!(loaded.fps, FrameRate::Fps120);
    }

    #[test]
    fn ninety_fps_is_a_real_choice_and_works_with_h264() {
        assert_eq!(FrameRate::ALL.map(FrameRate::as_u32), [30, 60, 90, 120]);
        assert_eq!((FrameRate::Fps90.label(), FrameRate::Fps90.compact_label()), ("90 fps", "90fps"));
        let cfg = |resolution, fps| AppConfig { codec: VideoCodec::H264, resolution, fps, ..AppConfig::default() };
        let mut fits = cfg(Resolution::P1080, FrameRate::Fps90);
        assert!(!fits.downgrade_to_encode_budget(200_000_000));
        assert_eq!(fits.fps, FrameRate::Fps90);
        let mut smaller = cfg(Resolution::K4, FrameRate::Fps90);
        assert!(smaller.downgrade_to_encode_budget(200_000_000));
        assert_eq!((smaller.resolution, smaller.fps), (Resolution::P1080, FrameRate::Fps90));
        let mut slower = cfg(Resolution::P720, FrameRate::Fps90);
        assert!(slower.downgrade_to_encode_budget(60_000_000));
        assert_eq!((slower.resolution, slower.fps), (Resolution::P720, FrameRate::Fps60));
        let mb = |fps| cfg(Resolution::P1080, fps).estimated_clip_mb_for((1920, 1080));
        assert!(mb(FrameRate::Fps60) < mb(FrameRate::Fps90) && mb(FrameRate::Fps90) < mb(FrameRate::Fps120));
        let text = toml::to_string(&fits).unwrap();
        assert_eq!(toml::from_str::<AppConfig>(&text).unwrap().fps, FrameRate::Fps90);
    }

    #[test]
    fn any_frame_rate_from_15_to_240_can_be_chosen_and_an_older_rewind_still_reads_the_file() {
        let mut cfg = AppConfig::default();
        for (asked, fps, preset, custom) in [
            (15, 15, FrameRate::Fps30, Some(15)),
            (60, 60, FrameRate::Fps60, None),
            (75, 75, FrameRate::Fps60, Some(75)),
            (144, 144, FrameRate::Fps120, Some(144)),
            (240, 240, FrameRate::Fps120, Some(240)),
            (1, 15, FrameRate::Fps30, Some(15)),
            (999, 240, FrameRate::Fps120, Some(240)),
            (120, 120, FrameRate::Fps120, None),
        ] {
            cfg.set_effective_fps(asked);
            assert_eq!((cfg.effective_fps(), cfg.fps, cfg.custom_fps), (fps, preset, custom), "{asked}");
            let text = toml::to_string_pretty(&cfg).unwrap();
            assert_eq!(toml::from_str::<AppConfig>(&text).unwrap().effective_fps(), fps);
            let table: toml::Table = toml::from_str(&text).unwrap();
            let old: FrameRate = table["fps"].clone().try_into().unwrap();
            assert_eq!((old, table.contains_key("custom_fps")), (preset, custom.is_some()));
        }
        cfg.set_effective_fps(144);
        cfg.fps = FrameRate::Fps60;
        assert_eq!(cfg.effective_fps(), 60);
        assert_eq!(normalize_loaded_config(cfg).custom_fps, None);
        let read = |text: &str| normalize_loaded_config(toml::from_str(text).unwrap());
        let odd = read("fps = \"Fps120\"\ncustom_fps = 5000\ncqp_qp = 3\n");
        assert_eq!((odd.effective_fps(), odd.cqp_qp), (240, 10));
    }

    #[test]
    fn a_custom_frame_rate_obeys_the_same_limits_as_a_preset() {
        let after = |codec, resolution, fps, budget: u64, h264_ok| {
            let mut cfg = AppConfig { codec, resolution, ..AppConfig::default() };
            cfg.set_effective_fps(fps);
            let changed = cfg.downgrade_to_encode_budget_for((1920, 1080), budget * 1_000_000, h264_ok);
            assert_eq!(changed, (cfg.resolution, cfg.effective_fps()) != (resolution, fps));
            (cfg.resolution, cfg.effective_fps())
        };
        use Resolution::*;
        use VideoCodec::*;
        assert_eq!(after(H264, P1080, 144, 0, false), (P1080, 90));
        assert_eq!(after(H264, P1080, 100, 900, false), (P1080, 90));
        assert_eq!(after(H264, P1080, 144, 900, true), (P1080, 144));
        assert_eq!(after(Hevc, P1080, 240, 900, false), (P1080, 240));
        assert_eq!(after(Hevc, P1080, 240, 250, false), (P1080, 120));
        assert_eq!(after(Hevc, P1080, 165, 250, false), (P1080, 120));
        assert_eq!(after(Hevc, P1080, 240, 130, false), (P720, 120));
        assert_eq!(after(Hevc, K4, 30, 150, false), (P1440, 30));
        assert_eq!(after(Hevc, K4, 24, 210, false), (K4, 24));
        assert_eq!(after(Hevc, P1080, 24, 20, false), (P720, 24));
        assert_eq!(after(Hevc, P720, 15, 1, false), (P720, 15));
        let mut fast = AppConfig { codec: H264, ..AppConfig::default() };
        fast.set_effective_fps(144);
        assert!(fast.h264_fps_blocked());
        fast.h264_120fps_ok = true;
        assert!(!fast.h264_fps_blocked());
    }

    #[test]
    fn each_codec_keeps_its_own_measured_speed_and_older_files_still_load() {
        let mut cfg = AppConfig { codec: VideoCodec::H264, encode_budget_pixels_per_sec: 246, ..AppConfig::default() };
        cfg.set_effective_fps(144);
        assert!(cfg.h264_fps_blocked());
        for (codec, speed) in [(VideoCodec::H264, 250), (VideoCodec::Hevc, 380), (VideoCodec::Av1, 500)] {
            cfg.encode_budgets.set(codec, speed);
            assert_eq!(cfg.encode_budgets.get(codec), speed);
        }
        assert!(!cfg.h264_fps_blocked());
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert_eq!(toml::from_str::<AppConfig>(&text).unwrap().encode_budgets, cfg.encode_budgets);
        let mut older: toml::Table = toml::from_str(&text).unwrap();
        older.remove("encode_budgets").unwrap();
        let older: AppConfig = older.try_into().unwrap();
        assert_eq!((older.encode_budgets.measured(), older.encode_budget_pixels_per_sec), (false, 246));
    }

    #[test]
    fn a_rate_above_120_never_makes_the_native_picture_smaller() {
        let size = |fps, speed: u64| Resolution::native_size_for((1920, 1080), fps, speed * 1_000_000);
        assert_eq!([120, 144, 240].map(|fps| size(fps, 250)), [(1920, 1080); 3]);
        assert_eq!([120, 240].map(|fps| size(fps, 130)), [(1280, 720); 2]);
    }

    #[test]
    fn the_size_estimate_follows_quality_and_every_frame_rate() {
        let mb = |qp, fps| {
            let mut cfg = AppConfig { cqp_qp: qp, codec: VideoCodec::Hevc, ..AppConfig::default() };
            cfg.set_effective_fps(fps);
            (cfg.estimated_clip_mb_for((1920, 1080)), cfg.ring_buffer_budget_bytes_for((1920, 1080)))
        };
        let sizes = |all: [(u32, usize); 6]| assert!(all.windows(2).all(|w| w[0] < w[1]), "{all:?}");
        sizes([15, 24, 30, 60, 144, 240].map(|fps| mb(20, fps)));
        sizes([20, 14, 13, 12, 11, 10].map(|qp| mb(qp, 60)));
        assert_eq!([30, 60, 90, 120].map(size_factor_of_fps), [0.65, 1.0, 1.3, 1.55]);
    }

    #[test]
    fn an_older_config_keeps_both_new_clip_switches_off() {
        let old: AppConfig = toml::from_str("replay_on = true\n[auto_clip]\nenabled = true\n").unwrap();
        assert!(!old.allow_overlapping_clips);
        assert!(old.auto_clip.enabled && !old.auto_clip.mark_only);
    }

    #[test]
    fn marking_kills_needs_no_longer_replay_and_also_runs_while_recording() {
        let mut cfg = AppConfig::default();
        let plain = cfg.replay_retention_secs();
        cfg.auto_clip.enabled = true;
        cfg.auto_clip.screen_detection_enabled = true;
        assert!(cfg.replay_retention_secs() > plain);
        assert!(cfg.auto_clip.watching(true, false) && !cfg.auto_clip.watching(false, true));
        cfg.auto_clip.mark_only = true;
        assert_eq!(cfg.replay_retention_secs(), plain);
        assert!(cfg.auto_clip.watching(true, false) && cfg.auto_clip.watching(false, true));
        assert!(!cfg.auto_clip.watching(false, false));
        cfg.auto_clip.enabled = false;
        assert!(!cfg.auto_clip.watching(true, true));
    }

    #[test]
    fn a_native_picture_never_asks_for_more_than_the_encoder_can_do() {
        let size = |w, h, fps, budget: u64| Resolution::native_size_for((w, h), fps, budget * 1_000_000);
        assert_eq!(size(1920, 1080, 60, 243), (1920, 1080));
        assert_eq!(size(2560, 1440, 60, 243), (2560, 1440));
        assert_eq!(size(2560, 1440, 120, 243), (1920, 1080));
        assert_eq!(size(2560, 1440, 60, 160), (1920, 1080));
        assert_eq!(size(2560, 1440, 120, 0), (2560, 1440));
        assert_eq!(size(3840, 2160, 60, 243), (2560, 1440));
        assert_eq!(size(1280, 720, 120, 10), (1280, 720));
        let (w, h) = size(3440, 1440, 120, 243);
        assert!((w as f64 / h as f64 - 3440.0 / 1440.0).abs() < 0.01, "{w}x{h}");
        assert!(w % 2 == 0 && h % 2 == 0 && w * h <= 1920 * 1080, "{w}x{h}");
    }

    #[test]
    fn native_budget_scales_with_source_dims() {
        let cfg = AppConfig {
            resolution: Resolution::Native,
            fps: FrameRate::Fps60,
            ..AppConfig::default()
        };
        assert_eq!(Resolution::Native.resolved_pixel_count((1920, 1080)), 1920 * 1080);
        assert!(cfg.estimated_clip_mb_for((1280, 720)) < cfg.estimated_clip_mb_for((3840, 2160)));
    }

    #[test]
    fn export_preset_config_is_clamped_and_validated() {
        let low = normalize_loaded_config(AppConfig {
            last_export_preset: "  CUSTOM ".to_owned(),
            custom_export_cap_mb: 2,
            ..AppConfig::default()
        });
        assert_eq!(low.last_export_preset, "custom");
        assert_eq!(low.custom_export_cap_mb, 5);

        let high = normalize_loaded_config(AppConfig {
            last_export_preset: "bogus".to_owned(),
            custom_export_cap_mb: 900,
            ..AppConfig::default()
        });
        assert_eq!(high.last_export_preset, "discord");
        assert_eq!(high.custom_export_cap_mb, 500);
    }

    #[test]
    fn missing_export_fields_fall_back_to_serde_defaults() {
        let cfg: AppConfig = toml::from_str("").expect("empty toml is a valid config");
        assert_eq!(cfg.last_export_preset, "discord");
        assert_eq!(cfg.custom_export_cap_mb, DEFAULT_CUSTOM_EXPORT_CAP_MB);
    }

    #[test]
    fn ui_theme_defaults_to_rewind_and_round_trips() {
        assert_eq!(UiTheme::default(), UiTheme::Rewind);
        assert_eq!(UiTheme::ALL[0], UiTheme::Rewind);
        assert_eq!(AppConfig::default().ui_theme, UiTheme::Rewind);

        let cfg = AppConfig {
            ui_theme: UiTheme::Medal,
            ..AppConfig::default()
        };

        let toml_txt = toml::to_string_pretty(&cfg).expect("serialize toml");
        let back_toml: AppConfig = toml::from_str(&toml_txt).expect("parse toml");
        assert_eq!(back_toml.ui_theme, UiTheme::Medal);
        assert!(toml_txt.contains("Medal"));

        let json_txt = serde_json::to_string(&cfg).expect("serialize json");
        let back_json: AppConfig = serde_json::from_str(&json_txt).expect("parse json");
        assert_eq!(back_json.ui_theme, UiTheme::Medal);
        assert!(json_txt.contains("\"Medal\""));

        let legacy_toml: AppConfig = toml::from_str("").expect("legacy toml");
        assert_eq!(legacy_toml.ui_theme, UiTheme::Rewind);
        let legacy_json: AppConfig = serde_json::from_str("{}").expect("legacy json");
        assert_eq!(legacy_json.ui_theme, UiTheme::Rewind);
    }

    #[test]
    fn rewind_refresh_is_its_own_theme_and_round_trips() {
        assert_ne!(UiTheme::RewindRefresh, UiTheme::Rewind);
        assert_eq!(UiTheme::RewindRefresh.label(), "Rewind Refresh");
        let cfg = AppConfig {
            ui_theme: UiTheme::RewindRefresh,
            ..AppConfig::default()
        };
        let toml_txt = toml::to_string_pretty(&cfg).expect("serialize toml");
        assert!(toml_txt.contains("\"RewindRefresh\""));
        let back: AppConfig = toml::from_str(&toml_txt).expect("parse toml");
        assert_eq!(back.ui_theme, UiTheme::RewindRefresh);
    }

    #[test]
    fn a_theme_this_version_does_not_know_keeps_the_other_settings() {
        let cfg: AppConfig =
            toml::from_str("ui_theme = \"FromTheFuture\"\nmax_storage_gb = 77").expect("parse toml");
        assert_eq!(cfg.ui_theme, UiTheme::Rewind);
        assert_eq!(cfg.max_storage_gb, 77);
    }

    #[test]
    fn one_unreadable_setting_does_not_reset_the_others() {
        let dir = std::env::temp_dir().join(format!("rewind_salvage_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let clips = dir.join("clips").to_string_lossy().replace('\\', "/");
        fs::write(
            dir.join("config.toml"),
            format!("clips_folder = \"{clips}\"\naccent_color = \"Plaid\"\nmax_storage_gb = 77\n[overlay]\nopacity = \"no\"\n"),
        )
        .unwrap();
        let cfg = AppConfig::load_from_dir(&dir);
        assert_eq!(cfg.max_storage_gb, 77);
        assert_eq!(cfg.clips_folder, clips);
        assert_eq!(cfg.accent_color, AppConfig::default().accent_color);
        assert_eq!(AppConfig::load_from_dir(&dir), cfg);
        fs::write(dir.join("config.toml"), "max_storage_gb = = 5").unwrap();
        assert_eq!(AppConfig::load_from_dir(&dir).max_storage_gb, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn medal_theme_accepts_legacy_normal_aliases() {
        assert_eq!(
            UiTheme::ALL,
            [UiTheme::Rewind, UiTheme::RewindRefresh, UiTheme::Medal]
        );
        assert_eq!(UiTheme::Rewind.label(), "Rewind");
        assert_eq!(UiTheme::Medal.label(), "Medal");
        assert_eq!(serde_json::from_str::<UiTheme>("\"Normal\"").unwrap(), UiTheme::Medal);
        assert_eq!(serde_json::from_str::<UiTheme>("\"normal\"").unwrap(), UiTheme::Medal);
        assert_eq!(serde_json::from_str::<UiTheme>("\"Medal\"").unwrap(), UiTheme::Medal);
        assert_eq!(serde_json::from_str::<UiTheme>("\"Rewind\"").unwrap(), UiTheme::Rewind);
        assert_eq!(serde_json::to_string(&UiTheme::Medal).unwrap(), "\"Medal\"");

        let legacy_json: AppConfig =
            serde_json::from_str("{\"ui_theme\":\"Normal\"}").expect("legacy json Normal");
        assert_eq!(legacy_json.ui_theme, UiTheme::Medal);
        let legacy_json_lower: AppConfig =
            serde_json::from_str("{\"ui_theme\":\"normal\"}").expect("legacy json normal");
        assert_eq!(legacy_json_lower.ui_theme, UiTheme::Medal);
        let legacy_toml: AppConfig =
            toml::from_str("ui_theme = \"Normal\"").expect("legacy toml Normal");
        assert_eq!(legacy_toml.ui_theme, UiTheme::Medal);
        let legacy_toml_lower: AppConfig =
            toml::from_str("ui_theme = \"normal\"").expect("legacy toml normal");
        assert_eq!(legacy_toml_lower.ui_theme, UiTheme::Medal);
        let medal_toml: AppConfig =
            toml::from_str("ui_theme = \"Medal\"").expect("toml Medal");
        assert_eq!(medal_toml.ui_theme, UiTheme::Medal);
    }

    #[test]
    fn medal_accent_defaults_white_and_accepts_override() {
        let mut cfg = AppConfig {
            ui_theme: UiTheme::Medal,
            ..AppConfig::default()
        };
        assert_eq!(cfg.effective_accent_color(), Color32::from_rgb(0xFF, 0xFF, 0xFF));
        cfg.set_theme_accent_rgb(Some([16, 185, 129]));
        assert_eq!(cfg.effective_accent_color(), Color32::from_rgb(16, 185, 129));
        assert_eq!(cfg.custom_accent_rgb, None);
        cfg.ui_theme = UiTheme::Rewind;
        assert_eq!(cfg.effective_accent_color(), AccentColor::White.color());
        cfg.set_theme_accent_rgb(Some([1, 2, 3]));
        assert_eq!(cfg.medal_accent_rgb, Some([16, 185, 129]));
        assert_eq!(cfg.custom_accent_rgb, Some([1, 2, 3]));
    }

    #[test]
    fn screen_detection_retention_is_three_minutes() {
        let mut cfg = AppConfig::default();
        let base = cfg.replay_retention_secs();
        assert!(base < SCREEN_DETECTION_RETENTION_SECS);
        cfg.auto_clip.enabled = true;
        cfg.auto_clip.screen_detection_enabled = true;
        let mut rule = cfg.auto_clip.rule_for_game("valorant");
        rule.enabled = true;
        rule.screen_detection = true;
        cfg.auto_clip.set_rule_for_game(rule.clone());
        assert_eq!(cfg.replay_retention_secs(), SCREEN_DETECTION_RETENTION_SECS);
        rule.enabled = false;
        cfg.auto_clip.set_rule_for_game(rule.clone());
        assert!(cfg.replay_retention_secs() < SCREEN_DETECTION_RETENTION_SECS);
        rule.enabled = true;
        cfg.auto_clip.set_rule_for_game(rule);
        assert!(cfg.ring_buffer_budget_bytes() > 0);
        cfg.clip_length = ClipLength::Min5;
        assert!(cfg.replay_retention_secs() >= 300);
    }

    #[test]
    fn auto_clip_catalog_and_rules_work() {
        assert_eq!(AUTO_CLIP_GAMES.len(), 14);
        assert_eq!(AutoClipConfig::match_game_id("Counter-Strike 2"), Some("cs2"));
        assert_eq!(AutoClipConfig::match_game_id("CS2"), Some("cs2"));
        assert_eq!(AutoClipConfig::match_game_id("League of Legends"), Some("lol"));
        assert_eq!(AutoClipConfig::match_game_id("lol"), Some("lol"));
        assert_eq!(AutoClipConfig::match_game_id("Rocket League"), Some("rocket_league"));
        assert_eq!(AutoClipConfig::match_game_id("Rainbow Six Siege"), Some("r6_siege"));
        assert_eq!(AutoClipConfig::match_game_id("Call of Duty: Warzone"), Some("cod"));
        assert_eq!(AutoClipConfig::match_game_id("Grand Theft Auto V"), Some("gta5"));
        assert_eq!(AutoClipConfig::match_game_id("Rust"), Some("rust"));
        assert_eq!(AutoClipConfig::match_game_id("Unknown Game"), None);

        let mut cfg = AutoClipConfig::default();
        let default_cs2 = cfg.rule_for_game("cs2");
        assert!(default_cs2.enabled);
        assert!(default_cs2.clip_kills);
        assert!(default_cs2.clip_highlights);

        cfg.set_rule_for_game(AutoClipGameRule {
            game_id: "cs2".to_owned(),
            enabled: false,
            clip_kills: false,
            ..AutoClipGameRule::default()
        });
        assert!(!cfg.rule_for_game("cs2").enabled);
        assert!(!cfg.rule_for_game("cs2").clip_kills);
        assert_eq!(cfg.game_rules.len(), 1);
    }

    #[test]
    fn games_without_their_own_detection_are_coming_soon_and_stay_off() {
        let soon: Vec<&str> = AUTO_CLIP_GAMES
            .iter()
            .filter(|spec| spec.coming_soon())
            .map(|spec| spec.id)
            .collect();
        assert_eq!(
            soon,
            ["rocket_league", "fortnite", "apex", "overwatch2", "r6_siege", "cod", "rust", "pubg", "gta5"]
        );
        let mut cfg = AutoClipConfig::default();
        for game_id in soon {
            cfg.set_rule_for_game(AutoClipGameRule {
                game_id: game_id.to_owned(),
                ..AutoClipGameRule::default()
            });
            assert!(!cfg.rule_for_game(game_id).enabled, "{game_id}");
        }
        assert!(cfg.rule_for_game("valorant").enabled);
    }

    #[test]
    fn auto_clip_specs_declare_real_capabilities() {
        let valorant = auto_clip_game_spec("valorant").expect("valorant spec");
        assert!(valorant.caps.audio);
        assert!(valorant.caps.kill_sounds);
        assert!(valorant.caps.screen);
        assert!(!valorant.supports_game_events());
        assert!(!valorant.caps.kills);
        assert!(!valorant.caps.multikills);
        assert!(!valorant.caps.wins);
        assert!(valorant
            .upcoming_events()
            .any(|ev| ev.label == "Round / Match Win"));
        assert_eq!(
            valorant
                .supported_events()
                .map(|ev| ev.label)
                .collect::<Vec<_>>(),
            vec!["Kills (Screen)", "Kill Sounds", "Audio Highlights"]
        );
        let fortnite = auto_clip_game_spec("fortnite").expect("fortnite spec");
        assert!(!fortnite.caps.screen);

        let cs2 = auto_clip_game_spec("cs2").expect("cs2 spec");
        assert!(cs2.caps.kills);
        assert!(cs2.caps.wins);
        assert!(!cs2.caps.multikills);
        assert!(!cs2.caps.audio);

        let lol = auto_clip_game_spec("lol").expect("lol spec");
        assert!(lol.supports_game_events());
        assert_eq!(lol.supported_events().count(), 3);

        let audio_only = AUTO_CLIP_GAMES
            .iter()
            .filter(|spec| spec.caps.audio && !spec.supports_game_events())
            .count();
        assert_eq!(audio_only, 9);
        let event_games = AUTO_CLIP_GAMES
            .iter()
            .filter(|spec| spec.supports_game_events())
            .count();
        assert_eq!(event_games, 4);

        let mut rule = AutoClipGameRule::default();
        AutoClipRuleFlag::Kills.set(&mut rule, false);
        AutoClipRuleFlag::Multikills.set(&mut rule, false);
        assert!(!AutoClipRuleFlag::Kills.get(&rule));
        assert!(!AutoClipRuleFlag::Multikills.get(&rule));
        assert!(AutoClipRuleFlag::Wins.get(&rule));
        assert!(AutoClipRuleFlag::Highlights.get(&rule));
    }

    #[test]
    fn auto_clip_sensitivity_defaults_to_medium_and_round_trips() {
        assert_eq!(AutoClipSensitivity::default(), AutoClipSensitivity::Medium);
        assert_eq!(
            AutoClipSensitivity::ALL,
            [
                AutoClipSensitivity::Low,
                AutoClipSensitivity::Medium,
                AutoClipSensitivity::High,
            ]
        );

        // Configs written before the sensitivity field existed should get the new default.
        let legacy: AppConfig =
            toml::from_str("[auto_clip]\nenabled = true\ncooldown_secs = 25\n")
                .expect("legacy auto_clip table should parse");
        assert_eq!(legacy.auto_clip.sensitivity, AutoClipSensitivity::Medium);
        assert_eq!(legacy.auto_clip.cooldown_secs, 25);

        let mut cfg = AppConfig::default();
        cfg.auto_clip.sensitivity = AutoClipSensitivity::Low;
        cfg.auto_clip.cooldown_secs = 42;
        let toml_txt = toml::to_string_pretty(&cfg).expect("serialize toml");
        let back_toml: AppConfig = toml::from_str(&toml_txt).expect("parse toml");
        assert_eq!(back_toml.auto_clip.sensitivity, AutoClipSensitivity::Low);
        assert_eq!(back_toml.auto_clip.cooldown_secs, 42);
        assert!(toml_txt.contains("Low"));

        let json_txt = serde_json::to_string(&cfg).expect("serialize json");
        let back_json: AppConfig = serde_json::from_str(&json_txt).expect("parse json");
        assert_eq!(back_json.auto_clip.sensitivity, AutoClipSensitivity::Low);
        assert_eq!(back_json.auto_clip.cooldown_secs, 42);
    }

    #[test]
    fn custom_sound_volume_clamped_and_paths_roundtrip_toml() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.custom_sound_clip_volume, 80);
        assert!(!cfg.custom_keybind_sounds_enabled);
        assert_eq!(cfg.custom_sound_master_volume, 100);
        assert_eq!(cfg.custom_sound_mic_mute_volume, 80);
        cfg.custom_keybind_sounds_enabled = true;
        cfg.custom_sound_master_volume = 150;
        cfg.custom_sound_clip = "  C:\\Sounds\\clip.wav  ".to_owned();
        cfg.custom_sound_clip_volume = 250;
        cfg.custom_sound_record_start = "C:\\Sounds\\rec_start.mp3".to_owned();
        cfg.custom_sound_record_start_volume = 45;
        cfg.custom_sound_mic_mute = "C:\\Sounds\\mute.ogg".to_owned();
        cfg.custom_sound_mic_mute_volume = 120;
        cfg.custom_sound_bookmark = "C:\\Sounds\\bm.wav".to_owned();
        cfg.custom_sound_bookmark_volume = 65;

        let raw = toml::to_string(&cfg).expect("serialize");
        let parsed: AppConfig = toml::from_str(&raw).expect("deserialize");
        let norm = normalize_loaded_config(parsed);
        assert_eq!(norm.custom_sound_clip, "C:\\Sounds\\clip.wav");
        assert!(norm.custom_keybind_sounds_enabled);
        assert_eq!(norm.custom_sound_master_volume, 100);
        assert_eq!(norm.custom_sound_clip_volume, 100);
        assert_eq!(norm.custom_sound_record_start, "C:\\Sounds\\rec_start.mp3");
        assert_eq!(norm.custom_sound_record_start_volume, 45);
        assert_eq!(norm.custom_sound_mic_mute, "C:\\Sounds\\mute.ogg");
        assert_eq!(norm.custom_sound_mic_mute_volume, 100);
        assert_eq!(norm.custom_sound_bookmark, "C:\\Sounds\\bm.wav");
        assert_eq!(norm.custom_sound_bookmark_volume, 65);
    }

    #[test]
    fn a_config_without_push_to_talk_keeps_an_open_microphone() {
        let old: String = toml::to_string(&AppConfig { mic_volume: 61, ..AppConfig::default() })
            .unwrap()
            .lines()
            .filter(|l| !l.starts_with("mic_input_mode") && !l.starts_with("hotkey_push_to_talk"))
            .map(|l| format!("{l}\n"))
            .collect();
        let mut cfg = normalize_loaded_config(toml::from_str(&old).unwrap());
        assert_eq!((cfg.mic_input_mode, cfg.mic_volume), (MicInputMode::OpenMic, 61));
        assert_eq!(cfg.hotkey_push_to_talk, "Mouse 4");

        cfg.mic_input_mode = MicInputMode::PushToTalk;
        for (typed, kept) in [("None", "None"), ("  ", "None"), (" Ctrl+Mouse 5 ", "Ctrl+Mouse 5")] {
            cfg.hotkey_push_to_talk = typed.to_owned();
            let raw = toml::to_string(&cfg).unwrap();
            let loaded = normalize_loaded_config(toml::from_str(&raw).unwrap());
            assert_eq!(loaded.mic_input_mode, MicInputMode::PushToTalk);
            assert_eq!(loaded.hotkey_push_to_talk, kept);
        }
    }

    #[test]
    fn disabled_toggle_recording_and_other_hotkeys_stay_disabled_after_reload() {
        let old: String = toml::to_string(&AppConfig::default())
            .unwrap()
            .lines()
            .filter(|l| !l.starts_with("hotkey_toggle_recording"))
            .map(|l| format!("{l}\n"))
            .collect();
        let migrated = normalize_loaded_config(toml::from_str(&old).unwrap());
        assert_eq!(migrated.hotkey_toggle_recording, "F10");

        for (typed, kept) in [("None", "None"), ("none", "None"), ("  ", "None"), (" F11 ", "F11")] {
            let cfg = AppConfig {
                hotkey_save_clip: typed.to_owned(),
                hotkey_toggle_mic: typed.to_owned(),
                hotkey_add_bookmark: typed.to_owned(),
                hotkey_toggle_recording: typed.to_owned(),
                hotkey_toggle_replay: typed.to_owned(),
                hotkey_push_to_talk: typed.to_owned(),
                snip_hotkey: typed.to_owned(),
                ..AppConfig::default()
            };
            let raw = toml::to_string(&cfg).unwrap();
            let loaded = normalize_loaded_config(toml::from_str(&raw).unwrap());
            assert_eq!(loaded.hotkey_save_clip, kept);
            assert_eq!(loaded.hotkey_toggle_mic, kept);
            assert_eq!(loaded.hotkey_add_bookmark, kept);
            assert_eq!(loaded.hotkey_toggle_recording, kept);
            assert_eq!(loaded.hotkey_toggle_replay, kept);
            assert_eq!(loaded.hotkey_push_to_talk, kept);
            assert_eq!(loaded.snip_hotkey, kept);
        }
    }

    #[test]
    fn snip_config_defaults_and_roundtrip_toml() {
        let mut cfg = AppConfig::default();
        assert!(!cfg.snip_enabled);
        assert!(!cfg.snip_replace_win_shift_s);
        assert_eq!(cfg.snip_hotkey, "Ctrl+Shift+S");
        assert!(cfg.snip_auto_copy);
        assert!(cfg.snip_auto_save);
        assert!(cfg.snip_folder.is_empty());
        assert_eq!(cfg.effective_snip_folder(), default_snip_folder());

        cfg.snip_enabled = true;
        cfg.snip_replace_win_shift_s = true;
        cfg.snip_hotkey = "  PrintScreen ".to_owned();
        cfg.snip_auto_copy = false;
        cfg.snip_auto_save = false;
        cfg.snip_folder = "  C:\\Shots  ".to_owned();

        let raw = toml::to_string(&cfg).expect("serialize");
        let parsed: AppConfig = toml::from_str(&raw).expect("deserialize");
        let norm = normalize_loaded_config(parsed);
        assert!(norm.snip_enabled);
        assert!(norm.snip_replace_win_shift_s);
        assert_eq!(norm.snip_hotkey, "PrintScreen");
        assert!(!norm.snip_auto_copy);
        assert!(!norm.snip_auto_save);
        assert_eq!(norm.snip_folder, "C:\\Shots");
        assert_eq!(norm.effective_snip_folder(), PathBuf::from("C:\\Shots"));
    }

    #[test]
    fn overlay_config_defaults_clamping_and_roundtrip_toml() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.overlay.mode, OverlayMode::CustomOverlay);
        assert_eq!(cfg.overlay.position, OverlayPosition::TopRight);
        assert_eq!(cfg.overlay.duration_ms, 2000);
        assert_eq!(cfg.overlay.opacity, 235);
        assert!(cfg.overlay.exclude_from_capture);
        assert!(cfg.overlay.animate_fade);

        cfg.overlay.mode = OverlayMode::NativeToast;
        cfg.overlay.position = OverlayPosition::BottomLeft;
        cfg.overlay.duration_ms = 50;
        cfg.overlay.opacity = 10;
        cfg.overlay.exclude_from_capture = false;
        cfg.overlay.animate_fade = false;

        let raw = toml::to_string(&cfg).expect("serialize");
        let parsed: AppConfig = toml::from_str(&raw).expect("deserialize");
        let norm = normalize_loaded_config(parsed);
        assert_eq!(norm.overlay.mode, OverlayMode::NativeToast);
        assert_eq!(norm.overlay.position, OverlayPosition::BottomLeft);
        assert_eq!(norm.overlay.duration_ms, 500);
        assert_eq!(norm.overlay.opacity, 100);
        assert!(!norm.overlay.exclude_from_capture);
        assert!(!norm.overlay.animate_fade);
    }

    #[test]
    fn color_sliders_do_what_they_say() {
        let run = |c: ColorAdjust, rgb| ColorAdjust::apply(&c.matrix(), rgb);
        let zero = ColorAdjust::default();
        assert!(zero.is_neutral());
        for rgb in [[0, 0, 0], [255, 255, 255], [200, 40, 40], [17, 133, 250]] {
            assert_eq!(run(zero, rgb), rgb);
        }
        assert_eq!(run(ColorAdjust { brightness: 20, ..zero }, [100; 3]), [126; 3]);
        assert_eq!(run(ColorAdjust { contrast: 100, ..zero }, [158; 3]), [189; 3]);
        assert_eq!(run(ColorAdjust { contrast: -100, ..zero }, [9, 80, 250]), [128; 3]);
        let grey = run(ColorAdjust { saturation: -100, ..zero }, [200, 40, 40]);
        assert!(grey[0] == grey[1] && grey[1] == grey[2]);
        let vivid = run(ColorAdjust { saturation: 50, ..zero }, [160, 100, 100]);
        assert!(vivid[0] > 160 && vivid[1] < 100);
        let turned = run(ColorAdjust { hue: 120, ..zero }, [180, 90, 90]);
        assert!(turned[1] > turned[0] && turned[1] > turned[2], "{turned:?}");
        assert_eq!(run(ColorAdjust { hue: 77, ..zero }, [90; 3]), [90; 3]);
        assert!(ColorAdjust { hue: 9000, ..zero }.matrix() == ColorAdjust { hue: 180, ..zero }.matrix());
    }

    #[test]
    fn old_settings_files_get_neutral_colors() {
        let cfg: AppConfig = toml::from_str("cqp_qp = 21").expect("old file");
        assert!(cfg.colors.is_neutral());
        assert!(!cfg.keystrokes.enabled);
        assert!(!cfg.keystrokes.desktop);
        let colors = ColorAdjust { hue: -30, contrast: 12, ..ColorAdjust::default() };
        let text = toml::to_string(&AppConfig { colors, ..AppConfig::default() }).expect("write");
        assert_eq!(toml::from_str::<AppConfig>(&text).expect("read").colors, colors);
    }

    #[test]
    fn clip_editor_defaults_on_for_upgraded_configs_and_respects_explicit_off() {
        let legacy: AppConfig = toml::from_str("cqp_qp = 21").expect("legacy");
        assert!(legacy.clip_editor_enabled);
        let legacy = normalize_loaded_config(legacy);
        assert!(legacy.clip_editor_enabled);
        assert!(legacy.clip_editor_v2_migrated);

        let upgraded: AppConfig =
            toml::from_str("cqp_qp = 21\nclip_editor_enabled = false\n").expect("v2.0.0 file");
        let migrated = normalize_loaded_config(upgraded);
        assert!(migrated.clip_editor_enabled);
        assert!(migrated.clip_editor_v2_migrated);

        let explicit_off: AppConfig = toml::from_str(
            "cqp_qp = 21\nclip_editor_enabled = false\nclip_editor_v2_migrated = true\n",
        )
        .expect("explicit off");
        let kept = normalize_loaded_config(explicit_off);
        assert!(!kept.clip_editor_enabled);
        assert!(kept.clip_editor_v2_migrated);
    }

    #[test]
    fn custom_audio_tracks_are_cleaned_named_and_kept_in_the_file() {
        let old: AppConfig = toml::from_str("cqp_qp = 21").expect("older file");
        assert!(normalize_loaded_config(old).custom_audio_tracks.is_empty());

        let sparse: AppConfig = toml::from_str("[[custom_audio_tracks]]\napp = \"chrome.exe\"\n").expect("sparse");
        let chrome = CustomAudioTrack { app: "chrome.exe".to_owned(), ..Default::default() };
        assert_eq!(sparse.custom_audio_tracks, [chrome]);
        assert!(sparse.custom_audio_tracks[0].enabled && sparse.custom_audio_tracks[0].volume == 100);

        let track = |name: &str, app: &str, volume| CustomAudioTrack {
            name: name.to_owned(),
            app: app.to_owned(),
            enabled: true,
            volume,
        };
        let cfg = normalize_loaded_config(AppConfig {
            custom_audio_tracks: vec![
                track("  Mu\0sik \u{1f3b5}\r\n ", " Spotify.exe ", 250),
                track("\t", "OBS.Studio.EXE", 0),
                track("", "None", 7),
                track(&"\u{e4}".repeat(80), "", 100),
                track("fifth", "a.exe", 100),
            ],
            ..AppConfig::default()
        });
        let long = "\u{e4}".repeat(MAX_TRACK_NAME_CHARS);
        assert_eq!(cfg.custom_audio_track_names(), ["Musik \u{1f3b5}", "OBS.Studio", "Custom Track 3", long.as_str()]);
        assert_eq!(cfg.custom_audio_tracks[0], track("Musik \u{1f3b5}", "Spotify.exe", 100));
        assert_eq!(cfg.custom_audio_tracks[2].app, "");
        assert_eq!(track("", "foobar.2000", 1).display_name(0), "foobar.2000");
        assert_eq!(track("Rewind", "", 1).display_name(0), "Rewind");

        let toml = toml::to_string(&cfg).expect("write toml");
        let again = normalize_loaded_config(toml::from_str(&toml).expect("read toml"));
        assert_eq!(again.custom_audio_tracks, cfg.custom_audio_tracks);
        let json = serde_json::to_string(&cfg).expect("write json");
        let again: AppConfig = serde_json::from_str(&json).expect("read json");
        assert_eq!(again.custom_audio_tracks, cfg.custom_audio_tracks);

        let broken = toml.replacen("\nvolume = 100", "\nvolume = \"loud\"", 1);
        assert!(toml::from_str::<AppConfig>(&broken).is_err());
        let salvaged = salvage_config(&broken).expect("the other settings survive");
        assert!(salvaged.custom_audio_tracks.is_empty());
        assert_eq!(salvaged.cqp_qp, cfg.cqp_qp);
    }

    #[test]
    fn the_replay_memory_grows_with_every_recorded_custom_track() {
        let track = |app: &str, enabled| CustomAudioTrack { app: app.to_owned(), enabled, ..Default::default() };
        let mut cfg = AppConfig {
            custom_audio_tracks: vec![track("a.exe", true), track("b.exe", true), track("", true), track("c.exe", false)],
            ..AppConfig::default()
        };
        assert_eq!(cfg.recorded_custom_tracks(), 0);
        let before = cfg.ring_buffer_budget_bytes();
        cfg.separate_audio_tracks = true;
        assert_eq!(cfg.recorded_custom_tracks(), 2);
        let secs = cfg.replay_retention_secs() as usize;
        let more = cfg.ring_buffer_budget_bytes() - before;
        assert!(more + (2 << 20) > secs * 2 * 192_000, "{more} more bytes for {secs} s");
    }

    #[test]
    fn imported_settings_cannot_keep_clips_in_the_exports_folder() {
        let exports = store_exports_dir();
        let folder_after = |folder: &Path, exports: Option<&Path>| {
            let mut cfg = AppConfig {
                clips_folder: folder.to_string_lossy().into_owned(),
                ..AppConfig::default()
            };
            keep_clips_out_of_exports(&mut cfg, exports);
            PathBuf::from(cfg.clips_folder)
        };
        let typed = PathBuf::from(exports.to_string_lossy().to_uppercase().replace('\\', "/"));
        for folder in [exports.clone(), exports.join("Valorant"), typed] {
            assert_eq!(folder_after(&folder, Some(&exports)), default_clips_folder());
            assert_eq!(folder_after(&folder, None), folder);
        }
        for folder in [default_clips_folder(), exports.with_file_name("Rewind Exports 2")] {
            assert_eq!(folder_after(&folder, Some(&exports)), folder);
        }
    }

    #[test]
    fn a_second_save_key_is_off_by_default_and_only_then_costs_nothing() {
        let old: String = toml::to_string(&AppConfig::default())
            .unwrap()
            .lines()
            .filter(|line| !line.contains("secondary"))
            .map(|line| format!("{line}\n"))
            .collect();
        let mut cfg = normalize_loaded_config(toml::from_str(&old).unwrap());
        assert_eq!((cfg.hotkey_save_clip_secondary.as_str(), cfg.replay_length_secondary_secs), ("", 60));
        cfg.auto_clip.enabled = false;
        cfg.clip_length = ClipLength::Sec30;
        cfg.replay_length_secondary_secs = 120;
        for unused in ["", "None", "F8"] {
            cfg.hotkey_save_clip_secondary = unused.to_owned();
            assert_eq!(cfg.replay_retention_secs(), 30, "{unused}");
        }
        cfg.hotkey_save_clip_secondary = "LCtrl".to_owned();
        assert_eq!(cfg.replay_retention_secs(), 120);
        assert_eq!((cfg.replay_window_secs(false), cfg.replay_window_secs(true)), (30, 120));
        cfg.clip_post_buffer_secs = 10;
        assert_eq!((cfg.replay_window_secs(true), cfg.replay_retention_secs()), (130, 130));
        cfg.clip_length = ClipLength::Min5;
        assert_eq!(cfg.replay_retention_secs(), 310);

        cfg.hotkey_save_clip_secondary = " none ".to_owned();
        cfg.replay_length_secondary_secs = 9000;
        let cfg = normalize_loaded_config(cfg);
        assert_eq!((cfg.hotkey_save_clip_secondary.as_str(), cfg.replay_length_secondary_secs), ("", 300));
    }

    fn import_folders(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("rewind_import_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (classic, store) = (root.join("classic"), root.join("store"));
        fs::create_dir_all(&classic).unwrap();
        fs::create_dir_all(&store).unwrap();
        (root, classic, store)
    }

    fn write_classic_data(classic: &Path) {
        for name in CLASSIC_FILES {
            fs::write(classic.join(name), format!("desktop {name}")).unwrap();
        }
    }

    fn assert_imported(classic: &Path, store: &Path) {
        for name in CLASSIC_FILES {
            assert_eq!(fs::read(classic.join(name)).unwrap(), fs::read(store.join(name)).unwrap());
        }
        assert_eq!(fs::read_dir(store).unwrap().count(), CLASSIC_FILES.len());
        assert!(!needs_classic_import(classic, store));
    }

    #[test]
    fn the_store_version_copies_the_desktop_settings_and_clips_once() {
        let (root, classic, store) = import_folders("once");
        assert!(!needs_classic_import(&classic, &store));
        write_classic_data(&classic);
        assert!(needs_classic_import(&classic, &store));
        run_classic_import(&classic, &store).unwrap();
        assert_imported(&classic, &store);

        fs::remove_file(store.join("config.toml")).unwrap();
        assert!(!needs_classic_import(&classic, &store), "the Store clip list must never be replaced");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failed_copy_publishes_nothing_and_is_tried_again() {
        let (root, classic, store) = import_folders("copy");
        fs::write(classic.join("config.toml"), "desktop config.toml").unwrap();
        fs::create_dir(classic.join("clips.db")).unwrap();
        assert!(run_classic_import(&classic, &store).is_err());
        assert!(!store.join("config.toml").exists() && !store.join("clips.db").exists());
        assert!(needs_classic_import(&classic, &store));

        fs::remove_dir(classic.join("clips.db")).unwrap();
        write_classic_data(&classic);
        run_classic_import(&classic, &store).unwrap();
        assert_imported(&classic, &store);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_import_stopped_halfway_is_finished_on_the_next_start() {
        for already_moved in 0..=CLASSIC_FILES.len() {
            let (root, classic, store) = import_folders(&format!("restart{already_moved}"));
            write_classic_data(&classic);
            stage_classic_data(&classic, &store).unwrap();
            for name in &CLASSIC_FILES[..already_moved] {
                fs::rename(staged_import_dir(&store).join(name), store.join(name)).unwrap();
            }
            assert!(needs_classic_import(&classic, &store), "{already_moved} files moved");
            run_classic_import(&classic, &store).unwrap();
            assert_imported(&classic, &store);
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn a_file_that_cannot_be_put_in_place_keeps_the_import_open() {
        for blocked in CLASSIC_FILES {
            let (root, classic, store) = import_folders(&format!("blocked_{blocked}"));
            write_classic_data(&classic);
            stage_classic_data(&classic, &store).unwrap();
            fs::create_dir(store.join(blocked)).unwrap();
            assert!(run_classic_import(&classic, &store).is_err());
            assert!(needs_classic_import(&classic, &store), "{blocked}");
            fs::remove_dir(store.join(blocked)).unwrap();
            run_classic_import(&classic, &store).unwrap();
            assert_imported(&classic, &store);
            fs::remove_dir_all(&root).unwrap();
        }
    }

    fn write_data(dir: &Path, owner: &str, names: &[&str]) {
        for name in names {
            fs::write(dir.join(name), format!("{owner} {name}")).unwrap();
        }
    }

    fn assert_data(dir: &Path, owner: &str) {
        for name in CLASSIC_FILES {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), format!("{owner} {name}"));
        }
    }

    fn only_backup(dir: &Path, version: &str) -> PathBuf {
        let mut found = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).filter(|path| {
            path.file_name().unwrap().to_string_lossy().starts_with(&format!("backup-{version}-"))
        });
        let backup = found.next().expect("a backup folder");
        assert!(found.next().is_none());
        backup
    }

    #[test]
    fn a_new_desktop_install_takes_over_the_store_data_once() {
        let (root, desktop, store) = import_folders("back_new");
        write_data(&store, "store", &["config.toml"]);
        assert!(!needs_store_import(&store, &desktop), "the Store clip list is missing");
        write_data(&store, "store", &CLASSIC_FILES);
        assert!(needs_store_import(&store, &desktop));
        run_store_import(&store, &desktop).unwrap();
        assert_data(&desktop, "store");
        assert_data(&store, "store");
        assert!(!needs_store_import(&store, &desktop) && !has_new_store_data(&store, &desktop));
        assert_eq!(fs::read_dir(&desktop).unwrap().count(), CLASSIC_FILES.len() + 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn desktop_data_is_never_replaced_without_an_answer_and_is_backed_up() {
        let (root, desktop, store) = import_folders("back_ask");
        write_data(&store, "store", &CLASSIC_FILES[..2]);
        write_data(&desktop, "desktop", &CLASSIC_FILES);
        assert!(!needs_store_import(&store, &desktop) && has_new_store_data(&store, &desktop));
        run_store_import(&store, &desktop).unwrap();
        assert_eq!(fs::read_to_string(desktop.join("clips.db")).unwrap(), "store clips.db");
        assert_eq!(fs::metadata(desktop.join("clips.db-wal")).unwrap().len(), 0);
        assert_data(&only_backup(&desktop, "desktop"), "desktop");
        assert!(!has_new_store_data(&store, &desktop));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn keeping_the_desktop_data_saves_a_copy_of_the_store_data() {
        let (root, desktop, store) = import_folders("back_keep");
        write_data(&store, "store", &CLASSIC_FILES);
        write_data(&desktop, "desktop", &CLASSIC_FILES);
        decline_store_data(&store, &desktop).unwrap();
        assert_data(&desktop, "desktop");
        assert_data(&only_backup(&desktop, "store"), "store");
        assert!(!has_new_store_data(&store, &desktop) && !needs_store_import(&store, &desktop));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_store_import_stopped_halfway_is_finished_or_undone() {
        for undo in [false, true] {
            for already_moved in 0..=CLASSIC_FILES.len() {
                let (root, desktop, store) = import_folders(&format!("back_{undo}_{already_moved}"));
                write_data(&store, "store", &CLASSIC_FILES);
                write_data(&desktop, "desktop", &CLASSIC_FILES);
                stage_store_data(&store, &desktop).unwrap();
                fs::write(desktop.join(STORE_ANSWERED), "").unwrap();
                for name in &CLASSIC_FILES[..already_moved] {
                    fs::rename(staged_import_dir(&desktop).join(name), desktop.join(name)).unwrap();
                }
                assert!(needs_store_import(&store, &desktop));
                if undo {
                    undo_store_import(&desktop).unwrap();
                    assert_data(&desktop, "desktop");
                    assert!(has_new_store_data(&store, &desktop), "it asks again next time");
                } else {
                    run_store_import(&store, &desktop).unwrap();
                    assert_data(&desktop, "store");
                    assert_data(&only_backup(&desktop, "desktop"), "desktop");
                }
                assert!(!needs_store_import(&store, &desktop));
                assert!(!staged_import_dir(&desktop).exists());
                fs::remove_dir_all(&root).unwrap();
            }
        }
    }

    fn assert_desktop_is_back(desktop: &Path, store: &Path, had: &[&str]) {
        for name in DESKTOP_FILES {
            let expected = had.contains(&name).then(|| format!("desktop {name}"));
            assert_eq!(fs::read_to_string(desktop.join(name)).ok(), expected, "{name}");
        }
        assert!(!needs_store_import(store, desktop) || had.is_empty());
        assert!(has_new_store_data(store, desktop), "it asks again next time");
        assert!(!staged_import_dir(desktop).exists());
    }

    #[test]
    fn an_undo_stopped_after_any_file_is_finished_on_the_next_start() {
        for had in [&DESKTOP_FILES[..], &DESKTOP_FILES[1..2], &[]] {
            for published in 0..=CLASSIC_FILES.len() {
                for restored in 0..=DESKTOP_FILES.len() {
                    if had.is_empty() && published == CLASSIC_FILES.len() {
                        continue;
                    }
                    let (root, desktop, store) =
                        import_folders(&format!("undo_{}_{published}_{restored}", had.len()));
                    write_data(&store, "store", &CLASSIC_FILES);
                    write_data(&desktop, "desktop", had);
                    stage_store_data(&store, &desktop).unwrap();
                    let staged = staged_import_dir(&desktop);
                    for name in &CLASSIC_FILES[..published] {
                        fs::rename(staged.join(name), desktop.join(name)).unwrap();
                    }
                    fs::write(staged.join("undo"), "").unwrap();
                    for name in &DESKTOP_FILES[..restored] {
                        let _ = fs::remove_file(desktop.join(name));
                        let _ = fs::copy(staged.join("previous").join(name), desktop.join(name));
                    }
                    assert!(needs_store_import(&store, &desktop));
                    assert!(!run_store_import(&store, &desktop).unwrap());
                    assert_desktop_is_back(&desktop, &store, had);
                    fs::remove_dir_all(&root).unwrap();
                }
            }
        }
    }

    #[test]
    fn an_undo_that_fails_on_a_file_never_turns_back_into_an_import() {
        for blocked in DESKTOP_FILES {
            let (root, desktop, store) = import_folders(&format!("undo_blocked_{blocked}"));
            write_data(&store, "store", &CLASSIC_FILES);
            write_data(&desktop, "desktop", &DESKTOP_FILES);
            stage_store_data(&store, &desktop).unwrap();
            fs::rename(staged_import_dir(&desktop).join("config.toml"), desktop.join("config.toml")).unwrap();
            fs::remove_file(desktop.join(blocked)).unwrap();
            fs::create_dir(desktop.join(blocked)).unwrap();
            assert!(undo_store_import(&desktop).is_err());
            assert!(needs_store_import(&store, &desktop), "{blocked}");
            fs::remove_dir(desktop.join(blocked)).unwrap();
            assert!(!run_store_import(&store, &desktop).unwrap());
            assert_desktop_is_back(&desktop, &store, &DESKTOP_FILES);
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn store_files_that_are_gone_stop_the_import_before_it_changes_anything() {
        for missing in [&CLASSIC_FILES[..1], &CLASSIC_FILES[1..2], &CLASSIC_FILES[..]] {
            let (root, desktop, store) = import_folders(&format!("gone_{}_{}", missing[0], missing.len()));
            write_data(&store, "store", &CLASSIC_FILES);
            write_data(&desktop, "desktop", &DESKTOP_FILES);
            assert!(has_new_store_data(&store, &desktop));
            for name in missing {
                fs::remove_file(store.join(name)).unwrap();
            }
            assert!(run_store_import(&store, &desktop).is_err());
            assert!(!staged_import_dir(&desktop).join("ready").exists());
            assert!(decline_store_data(&store, &desktop).is_err());
            undo_store_import(&desktop).unwrap();
            assert_data(&desktop, "desktop");
            assert!(!desktop.join(STORE_ANSWERED).exists());
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn old_json_settings_are_in_the_backup() {
        let (root, desktop, store) = import_folders("back_json");
        write_data(&store, "store", &CLASSIC_FILES);
        write_data(&desktop, "desktop", &["config.json"]);
        assert!(!needs_store_import(&store, &desktop));
        assert!(run_store_import(&store, &desktop).unwrap());
        assert_data(&desktop, "store");
        let backup = only_backup(&desktop, "desktop");
        assert_eq!(fs::read_to_string(backup.join("config.json")).unwrap(), "desktop config.json");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn undo_keeps_an_import_that_was_already_complete() {
        let (root, desktop, store) = import_folders("back_complete");
        write_data(&store, "store", &CLASSIC_FILES);
        run_store_import(&store, &desktop).unwrap();
        fs::create_dir_all(staged_import_dir(&desktop)).unwrap();
        fs::write(staged_import_dir(&desktop).join("ready"), "").unwrap();
        undo_store_import(&desktop).unwrap();
        assert_data(&desktop, "store");
        assert!(!needs_store_import(&store, &desktop) && !has_new_store_data(&store, &desktop));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failed_copy_from_the_store_leaves_the_desktop_data_alone() {
        let (root, desktop, store) = import_folders("back_fail");
        write_data(&desktop, "desktop", &CLASSIC_FILES);
        write_data(&store, "store", &["config.toml"]);
        fs::create_dir(store.join("clips.db")).unwrap();
        assert!(run_store_import(&store, &desktop).is_err());
        assert_data(&desktop, "desktop");
        undo_store_import(&desktop).unwrap();
        assert_data(&desktop, "desktop");
        assert!(!needs_store_import(&store, &desktop) && has_new_store_data(&store, &desktop));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_the_installed_desktop_version_looks_for_store_data() {
        let classic = classic_data_dir().unwrap();
        let store = store_data_dir(&classic).unwrap();
        assert!(store.ends_with(Path::new("Packages").join(STORE_FAMILY_NAME).join("LocalState")));
        assert_eq!(store_data_dir(Path::new("D:\\Rewind\\data")), None);
        let manifest = fs::read_to_string("packaging/msix/AppxManifest.xml").unwrap_or_default();
        let name = STORE_FAMILY_NAME.split('_').next().unwrap();
        assert!(manifest.is_empty() || manifest.contains(&format!("Name=\"{name}\"")));
    }

    #[cfg(feature = "db")]
    #[test]
    fn the_replaced_clip_list_does_not_mix_with_the_old_log() {
        let (root, desktop, store) = import_folders("back_wal");
        let fill = |dir: &Path, title: &str| {
            write_data(dir, title, &["config.toml"]);
            let db = rusqlite::Connection::open(dir.join("clips.db")).unwrap();
            db.execute_batch(&format!(
                "PRAGMA journal_mode = WAL; CREATE TABLE clips (title TEXT); INSERT INTO clips VALUES ('{title}');"
            ))
            .unwrap();
            db
        };
        drop(fill(&store, "store"));
        assert!(!store.join("clips.db-wal").exists());
        let live = fill(&desktop, "desktop");
        let (kept, old_log) = (root.join("kept"), desktop.join("clips.db-wal"));
        copy_data_files(&desktop, &kept, &CLASSIC_FILES).unwrap();
        drop(live);
        fs::copy(kept.join("clips.db"), desktop.join("clips.db")).unwrap();
        fs::copy(kept.join("clips.db-wal"), &old_log).unwrap();
        assert!(fs::metadata(&old_log).unwrap().len() > 0);
        run_store_import(&store, &desktop).unwrap();
        let title = |dir: &Path| -> String {
            let db = rusqlite::Connection::open(dir.join("clips.db")).unwrap();
            db.query_row("SELECT title FROM clips", [], |row| row.get(0)).unwrap()
        };
        assert_eq!(title(&desktop), "store");
        assert_eq!(title(&only_backup(&desktop, "desktop")), "desktop");
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(feature = "db")]
    #[test]
    fn clips_not_yet_merged_into_the_database_file_are_copied_too() {
        let root = std::env::temp_dir().join(format!("rewind_store_wal_{}", std::process::id()));
        let (classic, store) = (root.join("classic"), root.join("store"));
        fs::create_dir_all(&classic).unwrap();
        fs::write(classic.join("config.toml"), "settings").unwrap();
        let open = rusqlite::Connection::open(classic.join("clips.db")).unwrap();
        open.execute_batch(
            "PRAGMA journal_mode = WAL; CREATE TABLE clips (title TEXT); INSERT INTO clips VALUES ('ace');",
        )
        .unwrap();
        assert!(fs::metadata(classic.join("clips.db-wal")).unwrap().len() > 0);
        run_classic_import(&classic, &store).unwrap();
        let copy = rusqlite::Connection::open(store.join("clips.db")).unwrap();
        let title: String = copy.query_row("SELECT title FROM clips", [], |row| row.get(0)).unwrap();
        assert_eq!(title, "ace");
        drop((open, copy));
        fs::remove_dir_all(&root).unwrap();
    }
}
