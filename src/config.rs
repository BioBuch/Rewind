use egui::Color32;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

static LAST_CONFIG_WARNING: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
    std::sync::OnceLock::new();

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
    Fps120,
}

impl FrameRate {
    pub const ALL: [FrameRate; 3] = [FrameRate::Fps30, FrameRate::Fps60, FrameRate::Fps120];

    pub fn as_u32(self) -> u32 {
        match self {
            FrameRate::Fps30 => 30,
            FrameRate::Fps60 => 60,
            FrameRate::Fps120 => 120,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FrameRate::Fps30 => "30 fps",
            FrameRate::Fps60 => "60 fps",
            FrameRate::Fps120 => "120 fps",
        }
    }

    pub fn compact_label(self) -> &'static str {
        match self {
            FrameRate::Fps30 => "30fps",
            FrameRate::Fps60 => "60fps",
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

pub const ENCODE_BUDGET_TOLERANCE_PCT: u64 = 110;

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
    Blue,
    Purple,
    Emerald,
    Coral,
    Amber,
}

impl AccentColor {
    pub const ALL: [AccentColor; 5] = [
        AccentColor::Blue,
        AccentColor::Purple,
        AccentColor::Emerald,
        AccentColor::Coral,
        AccentColor::Amber,
    ];

    pub fn color(self) -> Color32 {
        match self {
            AccentColor::Blue => Color32::from_rgb(76, 141, 255),
            AccentColor::Purple => Color32::from_rgb(139, 92, 246),
            AccentColor::Emerald => Color32::from_rgb(16, 185, 129),
            AccentColor::Coral => Color32::from_rgb(244, 63, 94),
            AccentColor::Amber => Color32::from_rgb(245, 158, 11),
        }
    }

    pub fn soft_bg(self) -> Color32 {
        let c = self.color();
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 34)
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
pub enum UiTheme {
    #[default]
    Rewind,
    #[serde(alias = "Normal", alias = "normal")]
    Medal,
}

impl UiTheme {
    pub const ALL: [UiTheme; 2] = [UiTheme::Rewind, UiTheme::Medal];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rewind => "Rewind",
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
    pub mic_volume: u32,
    #[serde(default)]
    pub clip_editor_enabled: bool,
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
    pub voice_clip_enabled: bool,
    #[serde(default = "default_voice_clip_phrase")]
    pub voice_clip_phrase: String,

    pub hotkey_save_clip: String,
    pub hotkey_toggle_mic: String,
    pub hotkey_add_bookmark: String,
    #[serde(default = "default_hotkey_toggle_recording")]
    pub hotkey_toggle_recording: String,
    #[serde(default = "default_hotkey_toggle_replay")]
    pub hotkey_toggle_replay: String,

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
    pub auto_switch_to_game: bool,
    #[serde(default)]
    pub stretch_clips_16_9: bool,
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
    pub auto_clip: AutoClipConfig,
    #[serde(default)]
    pub desktop_monitor_index: usize,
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
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoClipGameSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub source_kind: &'static str,
    pub events: [&'static str; 4],
}

pub const AUTO_CLIP_GAMES: &[AutoClipGameSpec] = &[
    AutoClipGameSpec {
        id: "cs2",
        name: "Counter-Strike 2",
        source_kind: "GSI",
        events: ["Kills", "Headshots", "Multi-Kills / Ace", "Round Wins / Clutch"],
    },
    AutoClipGameSpec {
        id: "dota2",
        name: "Dota 2",
        source_kind: "GSI",
        events: ["Kills", "Multi-Kills", "Roshan / Rampage", "Match Wins"],
    },
    AutoClipGameSpec {
        id: "lol",
        name: "League of Legends",
        source_kind: "Live API",
        events: ["Champion Kills", "Multi-Kills", "Ace / Objectives", "Victory"],
    },
    AutoClipGameSpec {
        id: "valorant",
        name: "Valorant",
        source_kind: "Audio / HUD",
        events: ["Eliminations", "Multi-Kills / Ace", "Round / Match Win", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "rocket_league",
        name: "Rocket League",
        source_kind: "Log / Audio",
        events: ["Goals", "Saves", "Epic Highlights", "Match Wins"],
    },
    AutoClipGameSpec {
        id: "fortnite",
        name: "Fortnite",
        source_kind: "Audio / HUD",
        events: ["Eliminations", "Multi-Kills", "Victory Royale", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "apex",
        name: "Apex Legends",
        source_kind: "Audio / HUD",
        events: ["Eliminations", "Squad Wipe", "Champion", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "minecraft",
        name: "Minecraft",
        source_kind: "Log / Audio",
        events: ["Advancements", "Boss Kills", "Deaths", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "overwatch2",
        name: "Overwatch 2",
        source_kind: "Audio / HUD",
        events: ["Eliminations", "Play of the Game", "Victory", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "r6_siege",
        name: "Rainbow Six Siege",
        source_kind: "Audio / HUD",
        events: ["Kills", "Multi-Kills / Clutch", "Round / Match Win", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "cod",
        name: "Call of Duty",
        source_kind: "Audio / HUD",
        events: ["Eliminations", "Killstreaks", "Victory", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "rust",
        name: "Rust",
        source_kind: "Audio / HUD",
        events: ["PvP Kills", "Raid Highlights", "Deaths", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "pubg",
        name: "PUBG",
        source_kind: "Audio / HUD",
        events: ["Kills", "Multi-Kills", "Chicken Dinner", "Audio Highlights"],
    },
    AutoClipGameSpec {
        id: "gta5",
        name: "Grand Theft Auto V",
        source_kind: "Audio / HUD",
        events: ["Heists / Stunts", "PvP Kills", "Missions", "Audio Highlights"],
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoClipConfig {
    pub enabled: bool,
    pub cs2_gsi_enabled: bool,
    pub lol_live_enabled: bool,
    pub audio_spike_enabled: bool,
    pub clip_kills: bool,
    pub clip_multikills: bool,
    pub clip_wins: bool,
    pub cooldown_secs: u32,
    pub merge_window_secs: u32,
    #[serde(default)]
    pub game_rules: Vec<AutoClipGameRule>,
}

impl Default for AutoClipConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cs2_gsi_enabled: true,
            lol_live_enabled: true,
            audio_spike_enabled: false,
            clip_kills: true,
            clip_multikills: true,
            clip_wins: true,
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
        self.game_rules
            .iter()
            .find(|r| r.game_id.eq_ignore_ascii_case(game_id))
            .cloned()
            .unwrap_or_else(|| AutoClipGameRule {
                game_id: game_id.to_owned(),
                ..AutoClipGameRule::default()
            })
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
}

impl AppLanguage {
    pub const ALL: [AppLanguage; 3] = [
        AppLanguage::English,
        AppLanguage::Deutsch,
        AppLanguage::Greek,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AppLanguage::English => "English",
            AppLanguage::Deutsch => "Deutsch",
            AppLanguage::Greek => "Ελληνικά",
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
            mic_volume: 85,
            clip_editor_enabled: false,
            separate_audio_tracks: false,
            audio_tracks_v2_migrated: true,
            excluded_apps: Vec::new(),
            voice_comms_app: default_voice_comms_app(),
            voice_track_enabled: default_voice_track_enabled(),
            voice_audio_volume: default_voice_audio_volume(),
            music_app: default_music_app(),
            music_track_enabled: false,
            music_audio_volume: default_music_audio_volume(),
            voice_clip_enabled: false,
            voice_clip_phrase: default_voice_clip_phrase(),
            hotkey_save_clip: "F8".to_owned(),
            hotkey_toggle_mic: "Ctrl+M".to_owned(),
            hotkey_add_bookmark: "F9".to_owned(),
            hotkey_toggle_recording: default_hotkey_toggle_recording(),
            hotkey_toggle_replay: default_hotkey_toggle_replay(),
            clips_folder: default_clips_folder().to_string_lossy().into_owned(),
            max_storage_gb: 0,
            auto_delete_oldest: false,
            accent_color: AccentColor::Blue,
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
            auto_switch_to_game: false,
            stretch_clips_16_9: false,
            profile_name: String::new(),
            profile_avatar_path: String::new(),
            custom_game_covers: std::collections::BTreeMap::new(),
            hidden_game_covers: Vec::new(),
            encode_budget_pixels_per_sec: 0,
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
            auto_clip: AutoClipConfig::default(),
            desktop_monitor_index: 0,
        }
    }
}

pub const DEFAULT_CUSTOM_EXPORT_CAP_MB: u32 = 25;

fn default_custom_export_cap_mb() -> u32 {
    DEFAULT_CUSTOM_EXPORT_CAP_MB
}

fn default_last_export_preset() -> String {
    "discord".to_owned()
}

pub const DEFAULT_DISCORD_APP_ID: &str = "1574498981218746409";

fn default_hotkey_toggle_recording() -> String {
    "F10".to_owned()
}

fn default_hotkey_toggle_replay() -> String {
    "None".to_owned()
}

fn default_voice_comms_app() -> String {
    "Discord.exe".to_owned()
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

fn default_voice_clip_phrase() -> String {
    "Rewind, clip that".to_owned()
}

pub fn normalize_loaded_config(mut cfg: AppConfig) -> AppConfig {
    if !cfg.audio_tracks_v2_migrated {
        cfg.separate_audio_tracks = false;
        cfg.audio_tracks_v2_migrated = true;
    }
    if cfg.discord_app_id.trim().is_empty() {
        cfg.discord_app_id = DEFAULT_DISCORD_APP_ID.to_owned();
    }
    if cfg.hotkey_toggle_recording.trim().is_empty()
        || cfg.hotkey_toggle_recording.eq_ignore_ascii_case("none")
    {
        cfg.hotkey_toggle_recording = default_hotkey_toggle_recording();
    }
    if cfg.clips_folder.trim().is_empty() {
        cfg.clips_folder = default_clips_folder().to_string_lossy().into_owned();
    }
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
    cfg.cqp_qp = cfg.cqp_qp.clamp(12, 32);
    cfg.custom_export_cap_mb = cfg.custom_export_cap_mb.clamp(5, 500);
    cfg.auto_clip.cooldown_secs = cfg.auto_clip.cooldown_secs.clamp(5, 120);
    cfg.auto_clip.merge_window_secs = cfg.auto_clip.merge_window_secs.clamp(3, 30);
    let preset_key = cfg.last_export_preset.trim().to_ascii_lowercase();
    cfg.last_export_preset = if matches!(
        preset_key.as_str(),
        "discord" | "custom" | "h264" | "original"
    ) {
        preset_key
    } else {
        "discord".to_owned()
    };
    cfg
}

impl AppConfig {
    pub fn app_data_dir() -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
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
        if let Some(err) = toml_err {
            let bad = dir.join(format!("config.toml.bad.{unix}"));
            let _ = fs::rename(&toml_path, &bad);
            let msg = format!(
                "config.toml failed to parse ({err}); backed up to {} and reset to defaults.",
                bad.display()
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

        let cfg = Self::default();
        let _ = cfg.save_to_dir(dir);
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
                let fps_scale = match self.fps {
                    FrameRate::Fps30 => 0.65,
                    FrameRate::Fps60 => 1.0,
                    FrameRate::Fps120 => 1.55,
                };
                let codec_scale = match self.codec {
                    VideoCodec::Hevc => 1.0,
                    VideoCodec::Av1 => 0.80,
                    VideoCodec::H264 => 1.35,
                };
                let qp = self.cqp_qp.clamp(14, 28) as f32;
                let qp_scale = 2.0_f32.powf((20.0 - qp) / 6.0);
                (18.0 * res_scale * fps_scale * codec_scale * qp_scale).clamp(4.0, 120.0)
            }
            RateControl::Cbr => self.bitrate_mbps as f32,
        };
        let total_secs = self.total_replay_window_secs() as f32;
        ((effective_mbps * total_secs) / 8.0).round() as u32
    }

    pub fn total_replay_window_secs(&self) -> u32 {
        let post = match self.clip_post_buffer_secs {
            5 | 10 | 15 => self.clip_post_buffer_secs,
            _ => 0,
        };
        self.clip_length.seconds().saturating_add(post)
    }

    pub fn ring_buffer_budget_bytes(&self) -> usize {
        self.ring_buffer_budget_bytes_for((1920, 1080))
    }

    pub fn ring_buffer_budget_bytes_for(&self, source: (u32, u32)) -> usize {
        let clip_mb = self.estimated_clip_mb_for(source) as u64;
        let audio_mb = (self.total_replay_window_secs() as u64 * 384) / 1024;
        let headroom_pct = match self.rate_control {
            RateControl::Cqp => 300,
            RateControl::Cbr => 180,
        };
        let with_headroom = (clip_mb.saturating_mul(headroom_pct) / 100) + audio_mb + 16;
        with_headroom.clamp(48, 4096) as usize * 1024 * 1024
    }

    pub fn top_bar_quality_label(&self) -> String {
        format!("{} {}", self.resolution.label(), self.fps.compact_label())
    }

    pub fn fits_encode_budget(&self, budget_pixels_per_sec: u64) -> bool {
        self.fits_encode_budget_for((1920, 1080), budget_pixels_per_sec)
    }

    pub fn fits_encode_budget_for(&self, source: (u32, u32), budget_pixels_per_sec: u64) -> bool {
        crate::config::fits_encode_budget(
            self.fps.pixel_rate_for(self.resolution, source),
            budget_pixels_per_sec,
        )
    }

    pub fn downgrade_to_encode_budget(&mut self, budget_pixels_per_sec: u64) -> bool {
        let h264_120_ok = self.h264_120fps_ok || budget_pixels_per_sec == 0;
        self.downgrade_to_encode_budget_for((1920, 1080), budget_pixels_per_sec, h264_120_ok)
    }

    pub fn downgrade_to_encode_budget_for(
        &mut self,
        source: (u32, u32),
        budget_pixels_per_sec: u64,
        h264_120_ok: bool,
    ) -> bool {
        let mut changed = false;
        if self.codec == VideoCodec::H264 && self.fps == FrameRate::Fps120 && !h264_120_ok {
            self.fps = FrameRate::Fps60;
            changed = true;
        }
        if budget_pixels_per_sec > 0 && !self.fits_encode_budget_for(source, budget_pixels_per_sec) {
            let max_px = self.resolution.resolved_pixel_count(source);
            let candidates: &[(Resolution, FrameRate)] = if self.fps == FrameRate::Fps120 {
                &[
                    (Resolution::P1080, FrameRate::Fps120),
                    (Resolution::P720, FrameRate::Fps120),
                    (Resolution::P1440, FrameRate::Fps60),
                    (Resolution::P1080, FrameRate::Fps60),
                    (Resolution::P720, FrameRate::Fps60),
                    (Resolution::P1080, FrameRate::Fps30),
                    (Resolution::P720, FrameRate::Fps30),
                ]
            } else {
                &[
                    (Resolution::P1440, FrameRate::Fps60),
                    (Resolution::P1080, FrameRate::Fps60),
                    (Resolution::P720, FrameRate::Fps60),
                    (Resolution::P1080, FrameRate::Fps30),
                    (Resolution::P720, FrameRate::Fps30),
                ]
            };
            let picked = candidates
                .iter()
                .copied()
                .find(|&(res, fps)| {
                    res.pixel_count() <= max_px
                        && !(self.codec == VideoCodec::H264 && fps == FrameRate::Fps120 && !h264_120_ok)
                        && crate::config::fits_encode_budget(
                            fps.pixel_rate(res),
                            budget_pixels_per_sec,
                        )
                })
                .unwrap_or((Resolution::P720, FrameRate::Fps30));
            if picked != (self.resolution, self.fps) {
                self.resolution = picked.0;
                self.fps = picked.1;
                changed = true;
            }
        }
        changed
    }

    pub fn effective_accent_color(&self) -> Color32 {
        if self.ui_theme == UiTheme::Medal {
            if let Some([r, g, b]) = self.medal_accent_rgb {
                return Color32::from_rgb(r, g, b);
            }
            return Color32::from_rgb(0xFF, 0xFF, 0xFF);
        }
        if let Some([r, g, b]) = self.custom_accent_rgb {
            return Color32::from_rgb(r, g, b);
        }
        self.accent_color.color()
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(cfg_no.fps, FrameRate::Fps60);

        let loaded = normalize_loaded_config(AppConfig {
            codec: VideoCodec::H264,
            fps: FrameRate::Fps120,
            ..AppConfig::default()
        });
        assert_eq!(loaded.fps, FrameRate::Fps120);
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
    fn medal_theme_accepts_legacy_normal_aliases() {
        assert_eq!(UiTheme::ALL, [UiTheme::Rewind, UiTheme::Medal]);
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
        assert_eq!(cfg.effective_accent_color(), AccentColor::Blue.color());
        cfg.set_theme_accent_rgb(Some([1, 2, 3]));
        assert_eq!(cfg.medal_accent_rgb, Some([16, 185, 129]));
        assert_eq!(cfg.custom_accent_rgb, Some([1, 2, 3]));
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
}
