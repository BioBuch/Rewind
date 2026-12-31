use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;

use egui::{Color32, ColorImage, IconData, TextureHandle, TextureOptions, ViewportCommand};
use image::imageops::FilterType;

use rewind::app_icon::{export_ico_to_install_dir, render_icon_rgba};
use rewind::capture::HardwareInfo;
use rewind::config::{AppConfig, ColorAdjust, KeystrokeConfig};
use rewind::game_icons::{
    cache_path_for_game, cover_cache_path_for_game, fetch_and_cache_game_cover,
    fetch_and_cache_game_icon, is_fetchable_game,
};
use rewind::ipc::{
    ensure_daemon_running_with_snapshot, send_request, send_request_with_timeout, DaemonSnapshot,
    IpcRequest, IpcResponse,
};
use rewind::library::{ClipRecord, ExternalClipSource};
use rewind::player::VideoDecoder;
use rewind::transcoder::{ExportPreset, ExportPresetKind};
use rewind::updater::{check_latest_release, download_and_launch_installer, ReleaseInfo};
use rewind::win_ffi::{
    capture_monitor_thumbnail, enumerate_monitors, set_active_window_borderless_fullscreen,
    set_active_window_icons_rgba, unix_now_secs, MonitorInfo,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavTab {
    Home,
    AllClips,
    Favorites,
    Folders,
    Settings,
}

impl NavTab {
    pub fn as_str(self) -> &'static str {
        match self {
            NavTab::Home => "home",
            NavTab::AllClips => "all_clips",
            NavTab::Favorites => "favorites",
            NavTab::Folders => "folders",
            NavTab::Settings => "settings",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FilterPill {
    AllClips,
    Favorites,
    AutoClips,
    Game(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortOrder {
    Newest,
    Oldest,
    Longest,
    Shortest,
    Largest,
}

impl SortOrder {
    pub const ALL: [SortOrder; 3] = [SortOrder::Newest, SortOrder::Oldest, SortOrder::Longest];

    pub fn label(self) -> &'static str {
        match self {
            SortOrder::Newest => "Newest",
            SortOrder::Oldest => "Oldest",
            SortOrder::Longest => "Longest",
            SortOrder::Shortest => "Shortest",
            SortOrder::Largest => "Largest",
        }
    }
}

fn sort_clip_refs(out: &mut Vec<&ClipRecord>, order: SortOrder) {
    match order {
        SortOrder::Newest => out.sort_by(|a, b| {
            b.created_at_unix
                .cmp(&a.created_at_unix)
                .then_with(|| b.id.cmp(&a.id))
        }),
        SortOrder::Oldest => out.sort_by(|a, b| {
            a.created_at_unix
                .cmp(&b.created_at_unix)
                .then_with(|| a.id.cmp(&b.id))
        }),
        SortOrder::Longest => out.sort_by(|a, b| {
            b.duration_secs
                .total_cmp(&a.duration_secs)
                .then_with(|| b.created_at_unix.cmp(&a.created_at_unix))
        }),
        SortOrder::Shortest => out.sort_by(|a, b| {
            a.duration_secs
                .total_cmp(&b.duration_secs)
                .then_with(|| b.created_at_unix.cmp(&a.created_at_unix))
        }),
        SortOrder::Largest => out.sort_by(|a, b| {
            b.size_bytes
                .cmp(&a.size_bytes)
                .then_with(|| b.created_at_unix.cmp(&a.created_at_unix))
                .then_with(|| b.id.cmp(&a.id))
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePopup {
    None,
    Recorder,
    CaptureSource,
    ClipLength,
    VideoQuality,
    Notifications,
    Profile,
    SortMenu,
    SettingsClipLength,
    SettingsSecondaryClipLength,
    SettingsPostClipTail,
    SettingsResolution,
    SettingsFps,
    SettingsCodec,
    SettingsEncoder,
    SettingsRateControl,
    SettingsContainer,
    SettingsGameAudio,
    SettingsMicDevice,
    SettingsVoiceApp,
    SettingsMusicApp,
    SettingsCustomAudioApp(usize),
    SettingsCustomGameApp,
    SettingsIgnoredGameApp,
    SettingsLanguage,
    SettingsOverlayMode,
    SettingsOverlayPosition,
    SettingsKeystrokeCorner,
}

impl ActivePopup {
    pub fn anim_key(self) -> u64 {
        match self {
            Self::None => 0,
            Self::Recorder => 1,
            Self::CaptureSource => 2,
            Self::ClipLength => 3,
            Self::VideoQuality => 4,
            Self::Notifications => 5,
            Self::Profile => 6,
            Self::SortMenu => 7,
            Self::SettingsClipLength => 8,
            Self::SettingsPostClipTail => 9,
            Self::SettingsResolution => 10,
            Self::SettingsFps => 11,
            Self::SettingsCodec => 12,
            Self::SettingsEncoder => 13,
            Self::SettingsRateControl => 14,
            Self::SettingsContainer => 15,
            Self::SettingsGameAudio => 16,
            Self::SettingsMicDevice => 17,
            Self::SettingsVoiceApp => 18,
            Self::SettingsMusicApp => 19,
            Self::SettingsCustomGameApp => 20,
            Self::SettingsIgnoredGameApp => 21,
            Self::SettingsLanguage => 22,
            Self::SettingsOverlayMode => 23,
            Self::SettingsOverlayPosition => 24,
            Self::SettingsKeystrokeCorner => 25,
            Self::SettingsSecondaryClipLength => 26,
            Self::SettingsCustomAudioApp(slot) => 100 + slot as u64,
        }
    }
}

pub use rewind::controller_hotkeys::Action as RebindTarget;

#[derive(Debug, Clone)]
pub struct GameDeckSummary {
    pub name: String,
    pub clip_count: usize,
    pub total_bytes: u64,
    pub latest_unix: i64,
    pub latest_thumb_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoClipGameFilter {
    #[default]
    All,
    Available,
    ComingSoon,
}

impl AutoClipGameFilter {
    pub const ALL: [Self; 3] = [Self::All, Self::Available, Self::ComingSoon];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All games",
            Self::Available => "Available",
            Self::ComingSoon => "Coming soon",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCategory {
    Capture,
    Clipping,
    Snipping,
    AutoClipping,
    Overlay,
    Audio,
    Hotkeys,
    Games,
    Storage,
    Personalization,
    Discord,
    Share,
    System,
    Updates,
    Info,
}

impl SettingsCategory {
    pub const ALL: [Self; 15] = [
        Self::Capture,
        Self::Clipping,
        Self::Snipping,
        Self::AutoClipping,
        Self::Overlay,
        Self::Audio,
        Self::Hotkeys,
        Self::Games,
        Self::Storage,
        Self::Personalization,
        Self::Discord,
        Self::Share,
        Self::System,
        Self::Updates,
        Self::Info,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Capture => "Capture & Quality",
            Self::Clipping => "Clipping",
            Self::Snipping => "Snipping Tool",
            Self::AutoClipping => "Auto Clipping",
            Self::Overlay => "Overlay",
            Self::Audio => "Audio",
            Self::Hotkeys => "Hotkeys",
            Self::Games => "Game Detection",
            Self::Storage => "Storage",
            Self::Personalization => "Personalization",
            Self::Discord => "Discord Rich Presence",
            Self::Share => "Share Settings",
            Self::System => "System & Startup",
            Self::Updates => "Updates",
            Self::Info => "Info",
        }
    }
}

pub enum ShareWorkerResult {
    Import(Result<Box<rewind::share_code::SharePayload>, String>),
}

#[derive(Default)]
pub struct ShareUiState {
    pub flags: rewind::share_code::ShareFlags,
    pub code_input: String,
    pub pending_code: Option<rewind::share_code::SharePayload>,
    pub pending_bundle_path: Option<PathBuf>,
    pub preview: Option<rewind::share_code::SharePreview>,
    pub undo_config: Option<AppConfig>,
    pub status: Option<(String, bool)>,
    pub busy: bool,
    pub worker_rx: Option<Receiver<ShareWorkerResult>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControllerCardSlot {
    pub id: egui::Id,
    pub clip_id: i64,
    pub idx: usize,
}

#[derive(Default)]
pub struct PadBindingInput {
    pub held: u16,
    pub suppressed: u16,
    pub waiting: bool,
    pub chord: Vec<u16>,
    pub error: String,
    pub next_pause: f64,
}

pub struct ControllerNavState {
    pub binding: PadBindingInput,
    pub active: bool,
    pub kind: rewind::overlay::controller::ControllerKind,
    pub is_ps4: bool,
    pub connected: bool,
    pub seen_initial_poll: bool,
    pub wake_registered: bool,
    pub prev_buttons: u16,
    pub prev_lt: bool,
    pub prev_rt: bool,
    pub prev_dir: (i8, i8),
    pub last_dir_secs: f64,
    pub dir_repeating: bool,
    pub focused_clip_idx: usize,
    pub scroll_to_focused: bool,
    pub grid_cols: usize,
    pub cards: Vec<ControllerCardSlot>,
    pub was_focused: bool,
    pub last_filter_sig: u64,
    pub focused_id: Option<egui::Id>,
    pub focus_since_secs: f64,
    pub focus_rect: Option<egui::Rect>,
    pub focus_ring_rect: Option<egui::Rect>,
    pub focus_ring_from: Option<egui::Rect>,
    pub focus_ring_at: f64,
    pub focus_label: String,
    pub return_stack: Vec<egui::Id>,
    pub holding_enter: bool,
    pub editing_text: bool,
    pub player_controls_focus: bool,
    pub strip_height: f32,
    pub last_input_secs: f64,
    pub last_frame_secs: f64,
    pub pending_scroll_rect: Option<egui::Rect>,
    pub pending_scroll_delta: f32,
    pub synthetic_keys: bool,
    pub modal_was_open: bool,
    pub needs_initial_focus: bool,
    pub needs_initial_focus_frames: u8,
    pub preferred_x: Option<f32>,
    pub focus_ring_fade_at: f64,
    pub last_pointer_pos: Option<egui::Pos2>,
    pub focus_in_settings_list: bool,
    pub focus_can_enter_sections: bool,
    pub pending_scroll_edge: Option<i8>,
}

impl Default for ControllerNavState {
    fn default() -> Self {
        Self {
            active: false,
            kind: rewind::overlay::controller::ControllerKind::Xbox,
            is_ps4: false,
            connected: false,
            seen_initial_poll: false,
            wake_registered: false,
            binding: Default::default(),
            prev_buttons: 0,
            prev_lt: false,
            prev_rt: false,
            prev_dir: (0, 0),
            last_dir_secs: 0.0,
            dir_repeating: false,
            focused_clip_idx: 0,
            scroll_to_focused: false,
            grid_cols: 3,
            cards: Vec::new(),
            was_focused: false,
            last_filter_sig: 0,
            focused_id: None,
            focus_since_secs: 0.0,
            focus_rect: None,
            focus_ring_rect: None,
            focus_ring_from: None,
            focus_ring_at: 0.0,
            focus_label: String::new(),
            return_stack: Vec::new(),
            holding_enter: false,
            editing_text: false,
            player_controls_focus: false,
            strip_height: 0.0,
            last_input_secs: 0.0,
            last_frame_secs: 0.0,
            pending_scroll_rect: None,
            pending_scroll_delta: 0.0,
            synthetic_keys: false,
            modal_was_open: false,
            needs_initial_focus: false,
            needs_initial_focus_frames: 0,
            preferred_x: None,
            focus_ring_fade_at: 0.0,
            last_pointer_pos: None,
            focus_in_settings_list: false,
            focus_can_enter_sections: false,
            pending_scroll_edge: None,
        }
    }
}

pub enum CloudWorkerResult {
    Connect(Result<String, String>),
    Upload(i64, Result<String, String>),
    Remove(Result<(), String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CloudDelete {
    pub ids: Vec<i64>,
    pub choose: bool,
    pub clips_too: bool,
    pub from_drive: bool,
    pub next_clip: Option<i64>,
}

#[derive(Default)]
pub struct CloudUiState {
    pub gdrive_secret_draft: String,
    pub busy: bool,
    pub uploading_clip_id: Option<i64>,
    pub status: Option<(String, bool)>,
    pub worker_rx: Option<Receiver<CloudWorkerResult>>,
}

#[derive(Clone)]
pub struct ThemeReveal {
    pub origin: egui::Pos2,
    pub started_at: f64,
    pub duration_secs: f32,
    pub old_accent: Color32,
    pub old_bg_texture: Option<TextureHandle>,
    pub old_brightness: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading(ReleaseInfo),
    Error(ReleaseInfo, String),
    CheckFailed(String),
}

type ThumbDecodeJob = (String, mpsc::Sender<(String, Option<ColorImage>)>);

fn bg_video_target_width(ctx: &egui::Context, blur_px: u32, fallback_win_w: f32) -> u32 {
    const BG_SHARP_MIN_W: u32 = 512;
    const BG_SHARP_MAX_W: u32 = 960;
    const BG_BLUR_W: u32 = 640;
    const BG_BLUR_STRONG_W: u32 = 420;
    let raw_w = ctx.screen_rect().width();
    let logical_w = if raw_w.is_finite() && raw_w > 100.0 && raw_w < 10_000.0 {
        raw_w
    } else {
        fallback_win_w.max(640.0)
    };
    let win_w = logical_w * ctx.pixels_per_point();
    if blur_px == 0 {
        (((win_w * 0.75) as u32).max(BG_SHARP_MIN_W) / 64 * 64)
            .clamp(BG_SHARP_MIN_W, BG_SHARP_MAX_W)
    } else if blur_px <= 10 {
        BG_BLUR_W
    } else {
        BG_BLUR_STRONG_W
    }
}

fn decode_background_image(path: &Path, blur: u32) -> Option<(ColorImage, [u8; 3], Color32)> {
    image::ImageReader::open(path)
        .ok()
        .and_then(|r| r.with_guessed_format().ok())
        .and_then(|r| r.decode().ok())
        .map(|dyn_img| {
            let sample_rgba = dyn_img
                .resize_exact(256, 144, FilterType::Triangle)
                .to_rgba8();
            let (accent_rgb, ambient) = extract_vibrant_accent_and_tint(&sample_rgba);
            let display_rgba = if blur == 0 {
                if dyn_img.width() > 1280 || dyn_img.height() > 720 {
                    dyn_img.resize(1280, 720, FilterType::Triangle).to_rgba8()
                } else {
                    dyn_img.to_rgba8()
                }
            } else {
                let (mw, mh) = if blur <= 10 { (640, 360) } else { (420, 236) };
                let scaled = dyn_img.resize(mw, mh, FilterType::Triangle).to_rgba8();
                image::imageops::blur(&scaled, (blur as f32) * 0.45)
            };
            let size = [display_rgba.width() as usize, display_rgba.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, display_rgba.as_raw());
            (color_img, accent_rgb, ambient)
        })
}

fn bg_video_path_from(cfg_path: &str) -> Option<String> {
    let p = cfg_path.trim();
    if p.is_empty() {
        return None;
    }
    let ext = Path::new(p).extension()?.to_str()?.to_ascii_lowercase();
    if matches!(
        ext.as_str(),
        "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "wmv"
    ) {
        Some(p.to_owned())
    } else {
        None
    }
}

struct ColorPreview {
    drawn: Receiver<ColorImage>,
    picture: Option<ColorImage>,
    shown: Option<(ColorAdjust, TextureHandle)>,
}

fn scene_picture() -> ColorImage {
    let pixels = crate::scene::draw().into_iter().map(|[r, g, b]| Color32::from_rgb(r, g, b));
    ColorImage { size: crate::scene::SIZE, pixels: pixels.collect() }
}

fn adjusted_picture(picture: &ColorImage, colors: ColorAdjust) -> ColorImage {
    let mut picture = picture.clone();
    if !colors.is_neutral() {
        let matrix = colors.matrix();
        for p in &mut picture.pixels {
            let [r, g, b] = ColorAdjust::apply(&matrix, [p.r(), p.g(), p.b()]);
            *p = Color32::from_rgb(r, g, b);
        }
    }
    picture
}

fn enqueue_thumb_decode(path: String, tx: mpsc::Sender<(String, Option<ColorImage>)>) {
    static WORKER_TX: std::sync::OnceLock<mpsc::Sender<ThumbDecodeJob>> =
        std::sync::OnceLock::new();
    let job_tx = WORKER_TX.get_or_init(|| {
        let (q_tx, q_rx) = mpsc::channel::<ThumbDecodeJob>();
        let shared_rx = std::sync::Arc::new(std::sync::Mutex::new(q_rx));
        for _ in 0..2 {
            let rx = shared_rx.clone();
            thread::spawn(move || loop {
                let job = {
                    let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                    guard.recv().ok()
                };
                let Some((path_owned, reply_tx)) = job else {
                    break;
                };
                let img = load_color_image_from_disk(Path::new(&path_owned), 640, 360);
                let _ = reply_tx.send((path_owned, img));
            });
        }
        q_tx
    });
    let _ = job_tx.send((path, tx));
}

enum GameArtKind {
    Icon,
    Cover,
}

type GameArtJob = (
    GameArtKind,
    String,
    String,
    mpsc::Sender<(String, Option<ColorImage>)>,
);

fn enqueue_game_art_fetch(
    kind: GameArtKind,
    game_name: String,
    api_key: String,
    tx: mpsc::Sender<(String, Option<ColorImage>)>,
) {
    static WORKER_TX: std::sync::OnceLock<mpsc::Sender<GameArtJob>> =
        std::sync::OnceLock::new();
    let job_tx = WORKER_TX.get_or_init(|| {
        let (q_tx, q_rx) = mpsc::channel::<GameArtJob>();
        let shared_rx = std::sync::Arc::new(std::sync::Mutex::new(q_rx));
        for _ in 0..2 {
            let rx = shared_rx.clone();
            thread::spawn(move || loop {
                let job = {
                    let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                    guard.recv().ok()
                };
                let Some((kind, name_owned, key, reply_tx)) = job else {
                    break;
                };
                let path_opt = match kind {
                    GameArtKind::Icon => fetch_and_cache_game_icon(&name_owned, &key),
                    GameArtKind::Cover => fetch_and_cache_game_cover(&name_owned, &key),
                };
                let (max_w, max_h) = match kind {
                    GameArtKind::Icon => (128, 128),
                    GameArtKind::Cover => (360, 540),
                };
                let img_opt = path_opt.and_then(|p| load_color_image_from_disk(&p, max_w, max_h));
                let _ = reply_tx.send((name_owned, img_opt));
            });
        }
        q_tx
    });
    let _ = job_tx.send((kind, game_name, api_key, tx));
}

pub struct RewindUiState {
    pub snapshot: DaemonSnapshot,
    pub daemon_connected: bool,
    pub store_build: bool,
    pub foreign_daemon: Arc<OnceLock<PathBuf>>,
    pub snapshot_loaded: bool,
    pub daemon_connecting_since: Option<f64>,
    pub last_poll_secs: f64,

    pub active_tab: NavTab,
    pub history: Vec<NavTab>,
    pub history_idx: usize,
    library_views: HashMap<NavTab, (FilterPill, String, SortOrder, ViewMode)>,

    pub search_open: bool,
    pub search_query: String,
    pub filter_pill: FilterPill,
    pub sort_order: SortOrder,
    pub view_mode: ViewMode,
    pub active_popup: ActivePopup,
    pub recorder_monitors: Vec<MonitorInfo>,
    pub recorder_monitor_thumbs: Vec<Option<TextureHandle>>,
    pub recorder_monitors_refresh_at: f64,
    pub rebind_target: RebindTarget,
    pub custom_game_input: String,
    pub ignored_game_input: String,
    pub running_window_apps: Vec<rewind::game_detector::RunningWindowApp>,

    pub thumb_cache: HashMap<String, Option<TextureHandle>>,
    thumb_lru: std::collections::VecDeque<String>,
    pub thumb_inflight: HashSet<String>,
    color_preview: Option<ColorPreview>,
    keystroke_preview: Option<(KeystrokeConfig, [usize; 2], TextureHandle)>,
    thumb_rx: Receiver<(String, Option<ColorImage>)>,
    thumb_tx: Sender<(String, Option<ColorImage>)>,
    reveal_rx: Receiver<bool>,
    pub reveal_tx: Sender<bool>,

    pub selected_clip_id: Option<i64>,
    pub last_watched_clip_id: Option<i64>,
    pub modal_opened_at: f64,
    pub memory_trim_due: bool,
    pub modal_fullscreen: bool,
    pub app_fullscreen: bool,
    pub viewport_fullscreen_applied: bool,
    pub modal_blur_tex: Option<TextureHandle>,
    pub modal_blur_requested_at: Option<f64>,
    pub clip_context_menu: Option<(i64, egui::Pos2)>,
    pub selected_clips: Vec<i64>,
    pub clip_select_anchor: Option<usize>,
    pub bulk_delete_confirm: bool,
    pub missing_clips_prompt_dismissed: bool,
    pub bulk_export_rx: Option<Receiver<(usize, usize)>>,
    pub bulk_label_buf: String,
    pub show_close_recording_notice: bool,
    pub allow_close_now: bool,
    pub last_seen_auto_close_counter: u64,
    pub should_auto_close_now: bool,
    pub decoder: Option<VideoDecoder>,
    pub player_texture: Option<TextureHandle>,
    pub player_zero_copy: Option<rewind::player::ZeroCopyFrame>,
    pub player_nv12: Option<rewind::player::Nv12Frame>,
    pub player_zc_supported: Arc<AtomicBool>,
    pub player_last_target_dims: (u32, u32),
    pub player_texture_nearest: bool,
    pub player_open_gen: u64,
    pub player_ambient_tex: Option<TextureHandle>,
    pub player_ambient_seq: u64,
    pub last_player_frame: Option<Arc<ColorImage>>,
    pub hover_preview: Option<rewind::player::HoverPreviewDecoder>,
    pub hover_preview_path: Option<String>,
    pub hover_preview_cache: VecDeque<(u32, TextureHandle)>,
    pub hover_preview_bucket: Option<(u32, f32)>,
    pub hover_preview_requested_at: f64,
    pub card_hover_id: Option<i64>,
    pub card_hover_since: f64,
    pub card_preview: Option<rewind::player::PreviewPlaybackDecoder>,
    pub card_preview_audio: Option<rewind::player::PreviewAudioPlayer>,
    pub card_preview_path: Option<String>,
    pub card_preview_tex: Option<(String, TextureHandle)>,
    pub card_preview_muted: bool,
    pub filmstrip_clip: Option<i64>,
    pub filmstrip_path: Option<String>,
    pub filmstrip_rx: Option<Receiver<(u32, u32, Vec<u8>)>>,
    pub filmstrip_tex: Vec<TextureHandle>,
    pub player_playing: bool,
    pub player_pos_secs: f32,
    pub player_speed: f32,
    pub player_volume: f32,
    pub player_muted: bool,
    pub trim_start_secs: f32,
    pub trim_end_secs: f32,
    pub trim_vertical_9_16: bool,
    pub rename_buf: String,
    pub rename_editing: bool,
    pub editor_rename_just_opened: bool,
    pub rename_modal_clip: Option<(i64, String)>,
    pub rename_modal_just_opened: bool,
    pub modal_editor_open: bool,
    pub edit_muted_tracks: Vec<usize>,
    pub edit_track_volumes: HashMap<usize, f32>,
    pub edit_solo_track: Option<usize>,
    pub edit_cut_ranges: Vec<(f32, f32)>,
    pub edit_audio_mute_ranges: Vec<(usize, f32, f32)>,
    pub edit_split_points: Vec<f32>,
    pub edit_audio_split_points: Vec<(usize, f32)>,
    pub edit_selected_vid_seg: Option<(f32, f32)>,
    pub edit_selected_aud_seg: Option<(usize, f32, f32)>,
    pub edit_discard_prompt_open: bool,
    pub trim_replace_confirm: Option<i64>,
    pub cloud_delete: Option<CloudDelete>,

    pub bg_cache_key: Option<(String, u32)>,
    pub bg_inflight_key: Option<(String, u32)>,
    pub bg_texture: Option<TextureHandle>,
    pub bg_ambient_tint: Option<Color32>,
    pub bg_video: Option<rewind::player::BgVideoDecoder>,
    pub bg_video_path: Option<String>,
    pub bg_video_seq: u64,
    pub bg_video_paused: bool,
    pub bg_video_accent_done: bool,
    pub bg_video_w: u32,
    pub bg_video_blur: u32,
    pub bg_video_retry_at: Option<std::time::Instant>,
    #[allow(clippy::type_complexity)]
    bg_rx: Receiver<((String, u32), Option<(ColorImage, [u8; 3], Color32)>)>,
    #[allow(clippy::type_complexity)]
    bg_tx: Sender<((String, u32), Option<(ColorImage, [u8; 3], Color32)>)>,
    pub theme_reveal: Option<ThemeReveal>,
    pub app_icon_color: Option<Color32>,
    pub app_icon_win_color: Option<Color32>,
    pub app_icon_texture: Option<TextureHandle>,
    pub profile_avatar_path: Option<String>,
    pub profile_avatar_inflight: Option<String>,
    pub profile_avatar_texture: Option<TextureHandle>,
    avatar_rx: Receiver<(String, Option<ColorImage>)>,
    avatar_tx: Sender<(String, Option<ColorImage>)>,
    pub game_icon_cache: HashMap<String, Option<TextureHandle>>,
    pub game_icon_padded: HashSet<String>,
    pub game_icon_colors: HashMap<String, Color32>,
    game_icon_inflight: HashSet<String>,
    game_icon_rx: Receiver<(String, Option<ColorImage>)>,
    game_icon_tx: Sender<(String, Option<ColorImage>)>,
    pub game_cover_cache: HashMap<String, Option<TextureHandle>>,
    game_cover_inflight: HashSet<String>,
    game_cover_rx: Receiver<(String, Option<ColorImage>)>,
    game_cover_tx: Sender<(String, Option<ColorImage>)>,

    pub restarting_from_pid: Option<u32>,
    pub daemon_restart_started_at: f64,
    pub pending_config_update: Option<AppConfig>,
    pub pending_config_at: f64,
    pub voice_phrase_draft: String,
    pub voice_phrase_editing: bool,

    pub last_seen_flash_counter: u64,
    pub clip_flash_start: Option<f64>,
    pub clip_updated_signal: Arc<AtomicBool>,
    clip_watcher_started: bool,
    pub status_banner: Option<(String, f64)>,

    pub update_status: UpdateStatus,
    pub manual_update_check: bool,
    filtered_clips_cache: Option<(usize, u64, Arc<Vec<ClipRecord>>)>,
    update_rx: Option<Receiver<Result<Option<ReleaseInfo>, String>>>,
    install_rx: Option<Receiver<Result<(), String>>>,
    pub export_progress: Option<Arc<AtomicU32>>,
    pub export_cancel: Option<Arc<AtomicBool>>,
    export_rx: Option<Receiver<Result<(PathBuf, u64), String>>>,
    pub copy_video_rx: Option<Receiver<Result<(), String>>>,
    pub export_active_kind: Option<ExportPresetKind>,
    /// Clip id whose export-preset popover is open, if any.
    pub export_preset_menu_clip: Option<i64>,
    pub onboarding_step: usize,
    pub force_onboarding_preview: bool,
    pub tour_step: Option<usize>,
    pub settings_category: SettingsCategory,
    pub settings_search: String,
    pub auto_clip_game_search: String,
    pub auto_clip_game_filter: AutoClipGameFilter,
    pub external_sources: Vec<ExternalClipSource>,
    pub external_selected: Vec<bool>,
    pub external_move_files: bool,
    pub external_scan_done: bool,
    pub show_import_modal: bool,
    pub external_preview_idx: Option<usize>,
    pub ui_renderer: &'static str,
    pub dismissed_fps_episode: Option<u64>,
    pub share: ShareUiState,
    pub controller_nav: ControllerNavState,
    pub cloud: CloudUiState,

    ipc_tx: Sender<IpcRequest>,
    ipc_rx: Receiver<Result<IpcResponse, String>>,
    pub snapshot_inflight: Arc<AtomicBool>,
    pub import_active: Arc<AtomicBool>,
    pub ipc_mutations_inflight: Arc<AtomicU32>,
}

impl RewindUiState {
    pub fn connect_and_init() -> Self {
        let (connected, initial_snap) = rewind::ipc::try_get_snapshot_once();
        let foreign_daemon = Arc::new(OnceLock::new());
        if !connected {
            let found = Arc::clone(&foreign_daemon);
            thread::spawn(move || {
                if !ensure_daemon_running_with_snapshot().0 {
                    if let Some(path) = rewind::ipc::foreign_daemon() {
                        let _ = found.set(path);
                    }
                }
            });
        }
        let snapshot_loaded = connected && initial_snap.is_some();
        let snapshot = initial_snap.unwrap_or_else(empty_snapshot);
        let mut state = Self::from_initial_snapshot(connected, snapshot, true);
        state.foreign_daemon = foreign_daemon;
        state.snapshot_loaded = snapshot_loaded;
        state.trigger_update_check(false);
        state
    }

    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self::from_initial_snapshot(true, empty_snapshot(), false)
    }

    #[cfg(test)]
    pub fn for_tests_with_ipc() -> (
        Self,
        Receiver<IpcRequest>,
        Sender<Result<IpcResponse, String>>,
    ) {
        let mut state = Self::from_initial_snapshot(true, empty_snapshot(), false);
        state.snapshot_loaded = true;
        let (req_tx, req_rx) = mpsc::channel::<IpcRequest>();
        let (res_tx, res_rx) = mpsc::channel::<Result<IpcResponse, String>>();
        state.ipc_tx = req_tx;
        state.ipc_rx = res_rx;
        (state, req_rx, res_tx)
    }

    fn from_initial_snapshot(
        connected: bool,
        snapshot: DaemonSnapshot,
        spawn_ipc_worker: bool,
    ) -> Self {
        let last_seen_flash_counter = snapshot.clip_flash_counter;
        let last_seen_auto_close_counter = snapshot.auto_close_ui_counter;
        let voice_phrase_draft = snapshot.config.voice_clip_phrase.clone();

        let (req_tx, req_rx) = mpsc::channel::<IpcRequest>();
        let (res_tx, res_rx) = mpsc::channel::<Result<IpcResponse, String>>();
        let (game_icon_tx, game_icon_rx) = mpsc::channel::<(String, Option<ColorImage>)>();
        let (game_cover_tx, game_cover_rx) = mpsc::channel::<(String, Option<ColorImage>)>();
        let (thumb_tx, thumb_rx) = mpsc::channel::<(String, Option<ColorImage>)>();
        let (bg_tx, bg_rx) = mpsc::channel::<((String, u32), Option<(ColorImage, [u8; 3], Color32)>)>();
        let (avatar_tx, avatar_rx) = mpsc::channel::<(String, Option<ColorImage>)>();
        let (reveal_tx, reveal_rx) = mpsc::channel::<bool>();
        let snapshot_inflight = Arc::new(AtomicBool::new(false));
        let import_active = Arc::new(AtomicBool::new(false));
        let import_worker = import_active.clone();
        let ipc_mutations_inflight = Arc::new(AtomicU32::new(0));
        if spawn_ipc_worker {
            let inflight_bg = Arc::clone(&snapshot_inflight);
            let mutations_bg = Arc::clone(&ipc_mutations_inflight);
            struct IpcFlagGuard {
                is_snap: bool,
                inflight: Arc<AtomicBool>,
                mutations: Arc<AtomicU32>,
                armed: bool,
            }
            impl Drop for IpcFlagGuard {
                fn drop(&mut self) {
                    if self.armed {
                        if self.is_snap {
                            self.inflight.store(false, Ordering::Release);
                        } else {
                            self.mutations.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                }
            }
            thread::spawn(move || {
                while let Ok(req) = req_rx.recv() {
                    let is_snap = matches!(req, IpcRequest::GetSnapshot);
                    let mut guard = IpcFlagGuard {
                        is_snap,
                        inflight: Arc::clone(&inflight_bg),
                        mutations: Arc::clone(&mutations_bg),
                        armed: true,
                    };
                    let res = match &req {
                        IpcRequest::ImportExternalClips { .. } => {
                            let res=send_request_with_timeout(&req, 60_000);
                            import_worker.store(false,Ordering::Release);
                            res
                        }
                        IpcRequest::TrimClip { .. } => send_request_with_timeout(&req, 180_000),
                        IpcRequest::ReprobeEncoder | IpcRequest::UpdateConfig(_) => {
                            send_request_with_timeout(&req, 15_000)
                        }
                        IpcRequest::PickFolder => send_request_with_timeout(&req, 120_000),
                        IpcRequest::GetProblemReport => send_request_with_timeout(&req, 5_000),
                        _ => send_request(&req),
                    };
                    guard.armed = false;
                    if is_snap {
                        inflight_bg.store(false, Ordering::Release);
                    } else {
                        mutations_bg.fetch_sub(1, Ordering::AcqRel);
                    }
                    if res_tx.send(res).is_err() {
                        break;
                    }
                }
            });
        }

        let init_tab = NavTab::Home;
        Self {
            snapshot,
            daemon_connected: connected,
            store_build: rewind::win_ffi::is_packaged(),
            foreign_daemon: Arc::new(OnceLock::new()),
            snapshot_loaded: false,
            last_poll_secs: 0.0,
            snapshot_inflight,
            import_active,
            ipc_mutations_inflight,

            active_tab: init_tab,
            history: vec![init_tab],
            history_idx: 0,
            library_views: HashMap::new(),

            search_open: false,
            search_query: String::new(),
            filter_pill: FilterPill::AllClips,
            sort_order: SortOrder::Newest,
            view_mode: ViewMode::Grid,
            active_popup: ActivePopup::None,
            recorder_monitors: Vec::new(),
            recorder_monitor_thumbs: Vec::new(),
            recorder_monitors_refresh_at: 0.0,
            rebind_target: RebindTarget::None,
            custom_game_input: String::new(),
            ignored_game_input: String::new(),
            running_window_apps: Vec::new(),

            thumb_cache: HashMap::new(),
            thumb_lru: std::collections::VecDeque::with_capacity(256),
            thumb_inflight: HashSet::new(),
            color_preview: None,
            keystroke_preview: None,
            thumb_rx,
            thumb_tx,
            reveal_rx,
            reveal_tx,

            selected_clip_id: None,
            last_watched_clip_id: None,
            modal_opened_at: 0.0,
            memory_trim_due: false,
            modal_fullscreen: false,
            app_fullscreen: false,
            viewport_fullscreen_applied: false,
            clip_context_menu: None,
            selected_clips: Vec::new(),
            clip_select_anchor: None,
            bulk_delete_confirm: false,
            missing_clips_prompt_dismissed: false,
            bulk_export_rx: None,
            bulk_label_buf: String::new(),
            show_close_recording_notice: false,
            allow_close_now: false,
            last_seen_auto_close_counter,
            should_auto_close_now: false,
            decoder: None,
            player_texture: None,
            player_zero_copy: None,
            player_nv12: None,
            player_zc_supported: Arc::new(AtomicBool::new(true)),
            player_last_target_dims: (0, 0),
            player_texture_nearest: false,
            player_open_gen: 0,
            player_ambient_tex: None,
            player_ambient_seq: 0,
            last_player_frame: None,
            hover_preview: None,
            hover_preview_path: None,
            hover_preview_cache: VecDeque::with_capacity(16),
            hover_preview_bucket: None,
            hover_preview_requested_at: 0.0,
            card_hover_id: None,
            card_hover_since: 0.0,
            card_preview: None,
            card_preview_audio: None,
            card_preview_path: None,
            card_preview_tex: None,
            card_preview_muted: false,
            filmstrip_clip: None,
            filmstrip_path: None,
            filmstrip_rx: None,
            filmstrip_tex: Vec::new(),
            player_playing: false,
            player_pos_secs: 0.0,
            player_speed: 1.0,
            player_volume: 0.85,
            player_muted: false,
            trim_start_secs: 0.0,
            trim_end_secs: 1.0,
            trim_vertical_9_16: false,
            rename_buf: String::new(),
            rename_editing: false,
            editor_rename_just_opened: false,
            rename_modal_clip: None,
            rename_modal_just_opened: false,
            modal_editor_open: false,
            edit_muted_tracks: Vec::new(),
            edit_track_volumes: HashMap::new(),
            edit_solo_track: None,
            edit_cut_ranges: Vec::new(),
            edit_audio_mute_ranges: Vec::new(),
            edit_split_points: Vec::new(),
            edit_audio_split_points: Vec::new(),
            edit_selected_vid_seg: None,
            edit_selected_aud_seg: None,
            edit_discard_prompt_open: false,
            trim_replace_confirm: None,
            cloud_delete: None,
            modal_blur_tex: None,
            modal_blur_requested_at: None,

            bg_cache_key: None,
            bg_inflight_key: None,
            bg_texture: None,
            bg_ambient_tint: None,
            bg_video: None,
            bg_video_path: None,
            bg_video_seq: 0,
            bg_video_paused: false,
            bg_video_accent_done: false,
            bg_video_w: 0,
            bg_video_blur: 0,
            bg_video_retry_at: None,
            bg_rx,
            bg_tx,
            theme_reveal: None,
            app_icon_color: None,
            app_icon_win_color: None,
            app_icon_texture: None,
            profile_avatar_path: None,
            profile_avatar_inflight: None,
            profile_avatar_texture: None,
            avatar_rx,
            avatar_tx,
            game_icon_cache: HashMap::new(),
            game_icon_padded: HashSet::new(),
            game_icon_colors: HashMap::new(),
            game_icon_inflight: HashSet::new(),
            game_icon_rx,
            game_icon_tx,
            game_cover_cache: HashMap::new(),
            game_cover_inflight: HashSet::new(),
            game_cover_rx,
            game_cover_tx,

            restarting_from_pid: None,
            daemon_connecting_since: None,
            daemon_restart_started_at: 0.0,
            pending_config_update: None,
            pending_config_at: 0.0,
            voice_phrase_draft,
            voice_phrase_editing: false,

            last_seen_flash_counter,
            clip_flash_start: None,
            clip_updated_signal: Arc::new(AtomicBool::new(false)),
            clip_watcher_started: false,
            status_banner: None,
            update_status: UpdateStatus::Idle,
            manual_update_check: false,
            filtered_clips_cache: None,
            update_rx: None,
            install_rx: None,
            export_progress: None,
            export_cancel: None,
            export_rx: None,
            copy_video_rx: None,
            export_active_kind: None,
            export_preset_menu_clip: None,
            onboarding_step: 0,
            force_onboarding_preview: false,
            tour_step: None,
            settings_category: SettingsCategory::Capture,
            settings_search: String::new(),
            auto_clip_game_search: String::new(),
            auto_clip_game_filter: AutoClipGameFilter::default(),
            external_sources: Vec::new(),
            external_selected: Vec::new(),
            external_move_files: false,
            external_scan_done: false,
            show_import_modal: false,
            external_preview_idx: None,
            ui_renderer: "OpenGL",
            dismissed_fps_episode: None,
            share: ShareUiState::default(),
            controller_nav: ControllerNavState::default(),
            cloud: CloudUiState::default(),
            ipc_tx: req_tx,
            ipc_rx: res_rx,
        }
    }

    fn apply_snapshot(&mut self, snap: DaemonSnapshot, now_secs: f64) {
        self.snapshot_loaded = true;
        if snap.clip_flash_counter > self.last_seen_flash_counter {
            self.last_seen_flash_counter = snap.clip_flash_counter;
            self.clip_flash_start = Some(now_secs);
        } else if snap.clip_flash_counter < self.last_seen_flash_counter {
            self.last_seen_flash_counter = snap.clip_flash_counter;
        }
        if snap.auto_close_ui_counter > self.last_seen_auto_close_counter {
            self.last_seen_auto_close_counter = snap.auto_close_ui_counter;
            self.should_auto_close_now = true;
            self.allow_close_now = true;
        } else if snap.auto_close_ui_counter < self.last_seen_auto_close_counter {
            self.last_seen_auto_close_counter = snap.auto_close_ui_counter;
        }
        let preserve_cfg = self.pending_config_update.is_some();
        let local_cfg = if preserve_cfg {
            Some(self.snapshot.config.clone())
        } else {
            None
        };
        self.snapshot = snap;
        if !self.snapshot.hardware.has_hevc_decoder {
            self.snapshot.hardware.has_hevc_decoder = rewind::capture::has_hevc_decoder();
        }
        if let Some(cfg) = local_cfg {
            self.snapshot.config = cfg;
        } else if !self.voice_phrase_editing {
            self.voice_phrase_draft = self.snapshot.config.voice_clip_phrase.clone();
        }
    }

    pub fn send_async(&self, req: IpcRequest) {
        let importing = matches!(req, IpcRequest::ImportExternalClips { .. });
        if importing {
            self.import_active.store(true, Ordering::Release);
        }
        let is_mutation = !matches!(req, IpcRequest::GetSnapshot);
        if is_mutation {
            self.ipc_mutations_inflight.fetch_add(1, Ordering::AcqRel);
        }
        if self.ipc_tx.send(req).is_err() && is_mutation {
            if importing {
                self.import_active.store(false, Ordering::Release);
            }
            self.ipc_mutations_inflight.fetch_sub(1, Ordering::AcqRel);
        }
    }

    pub fn dispatch_ipc(&mut self, req: IpcRequest, _now_secs: f64) {
        match &req {
            IpcRequest::SetReplay(on) => {
                self.snapshot.replay_on = *on;
                self.snapshot.config.replay_on = *on;
                if !*on {
                    self.snapshot.capture_active = false;
                }
            }
            IpcRequest::SetMicEnabled(on) => {
                self.snapshot.config.mic_enabled = *on;
            }
            IpcRequest::SetAutoClipEnabled(on) => {
                self.snapshot.config.auto_clip.enabled = *on;
            }
            IpcRequest::SetCaptureSource(src) => {
                self.snapshot.manual_source = src.clone();
            }
            IpcRequest::UpdateConfig(cfg) => {
                self.pending_config_update = None;
                self.snapshot.config = cfg.clone();
            }
            IpcRequest::ToggleFavorite { id } => {
                if let Some(clip) = self.snapshot.clips.iter_mut().find(|c| c.id == *id) {
                    clip.favorite = !clip.favorite;
                }
            }
            IpcRequest::RenameClip { id, title } => {
                let trimmed = title.trim();
                if !trimmed.is_empty() {
                    if let Some(clip) = self.snapshot.clips.iter_mut().find(|c| c.id == *id) {
                        clip.title = trimmed.to_owned();
                    }
                }
            }
            IpcRequest::SetClipMarkers { id, markers } => {
                if let Some(clip) = self.snapshot.clips.iter_mut().find(|c| c.id == *id) {
                    if let Ok(cleaned) =
                        rewind::library::clean_markers(markers.clone(), clip.duration_secs)
                    {
                        clip.markers = cleaned;
                    }
                }
            }
            IpcRequest::DeleteClip { id } => {
                self.snapshot.clips.retain(|c| c.id != *id);
                self.snapshot.pending_undo_clip_id = Some(*id);
            }
            IpcRequest::SaveClipNow => {}
            IpcRequest::ToggleRecording => {
                self.snapshot.recording_active = !self.snapshot.recording_active;
                if !self.snapshot.recording_active {
                    self.snapshot.recording_elapsed_secs = 0;
                }
            }
            _ => {}
        }
        self.send_async(req);
    }

    pub fn should_show_bulk_action_bar(&self, modal_blocking: bool) -> bool {
        !self.selected_clips.is_empty() && !modal_blocking
    }

    pub fn format_problem_report(report: &str, renderer: &str) -> String {
        let mut out = String::with_capacity(report.len() + 32);
        let mut inserted = false;
        for line in report.lines() {
            out.push_str(line);
            out.push('\n');
            if !inserted && line.starts_with("Window:") {
                out.push_str(&format!("Renderer: {renderer}\n"));
                inserted = true;
            }
        }
        if !inserted {
            out.push_str(&format!("Renderer: {renderer}\n"));
        }
        out
    }

    pub fn copy_problem_report_text(&mut self, ctx: &egui::Context, report: &str, now_secs: f64) {
        let full = Self::format_problem_report(report, self.ui_renderer);
        ctx.copy_text(full);
        self.status_banner = Some(("Problem report copied to clipboard".to_owned(), now_secs));
    }

    pub fn clear_clip_selection(&mut self) {
        self.selected_clips.clear();
        self.clip_select_anchor = None;
        self.bulk_delete_confirm = false;
    }

    pub fn select_all_visible_clips(&mut self) {
        let clips = self.filtered_clips_arc();
        self.bulk_delete_confirm = false;
        self.selected_clips = clips.iter().map(|c| c.id).collect();
        self.clip_select_anchor = if clips.is_empty() { None } else { Some(0) };
    }

    pub fn clip_selected(&self, id: i64) -> bool {
        self.selected_clips.contains(&id)
    }

    pub fn toggle_clip_selection(&mut self, id: i64, idx: usize) {
        if let Some(pos) = self.selected_clips.iter().position(|x| *x == id) {
            self.selected_clips.remove(pos);
        } else {
            self.selected_clips.push(id);
        }
        self.clip_select_anchor = Some(idx);
        self.bulk_delete_confirm = false;
    }

    pub fn select_clip_range(&mut self, clips: &[ClipRecord], from: usize, to: usize) {
        let (a, b) = if from <= to { (from, to) } else { (to, from) };
        self.selected_clips.clear();
        for clip in clips.iter().take(b + 1).skip(a) {
            if !self.selected_clips.contains(&clip.id) {
                self.selected_clips.push(clip.id);
            }
        }
        self.clip_select_anchor = Some(to);
        self.bulk_delete_confirm = false;
    }

    pub fn trigger_update_check(&mut self, manual: bool) {
        if self.store_build {
            return;
        }
        self.manual_update_check = manual;
        self.update_status = UpdateStatus::Checking;
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(check_latest_release());
        });
    }

    pub fn start_update_install(&mut self, info: ReleaseInfo) {
        if self.store_build {
            return;
        }
        self.update_status = UpdateStatus::Downloading(info.clone());
        let (tx, rx) = mpsc::channel();
        self.install_rx = Some(rx);
        thread::spawn(move || {
            let res = download_and_launch_installer(&info).map(|_| ());
            let _ = tx.send(res);
        });
    }

    pub fn poll_background_ipc(&mut self, ctx: &egui::Context, now_secs: f64) {
        if self.restarting_from_pid.is_some()
            && now_secs - self.daemon_restart_started_at > 12.0
        {
            self.restarting_from_pid = None;
        }
        while let Ok(ok) = self.reveal_rx.try_recv() {
            if !ok {
                self.status_banner = Some((
                    rewind::i18n::tr_dyn(
                        self.snapshot.config.language,
                        "Couldn't open the folder — the file may have been moved",
                    )
                    .to_owned(),
                    now_secs,
                ));
            }
            ctx.request_repaint();
        }
        while let Ok((thumb_path, img_opt)) = self.thumb_rx.try_recv() {
            self.thumb_inflight.remove(&thumb_path);
            let tex = img_opt.map(|img| {
                ctx.load_texture(thumb_path.as_str(), img, TextureOptions::LINEAR)
            });
            if self.thumb_cache.len() >= 48 && !self.thumb_cache.contains_key(&thumb_path) {
                while let Some(oldest) = self.thumb_lru.pop_front() {
                    if self.thumb_cache.remove(&oldest).is_some() {
                        break;
                    }
                }
            }
            self.thumb_lru.retain(|k| k != &thumb_path);
            self.thumb_lru.push_back(thumb_path.clone());
            self.thumb_cache.insert(thumb_path, tex);
            ctx.request_repaint();
        }
        while let Ok((game_name, img_opt)) = self.game_icon_rx.try_recv() {
            self.game_icon_inflight.remove(&game_name);
            let needs_padding = img_opt.as_ref().is_some_and(game_icon_needs_padding);
            if let Some(color) = img_opt.as_ref().and_then(vivid_color) {
                self.game_icon_colors.insert(game_name.clone(), color);
            }
            if needs_padding {
                self.game_icon_padded.insert(game_name.clone());
            } else {
                self.game_icon_padded.remove(&game_name);
            }
            let tex = img_opt.map(|img| {
                ctx.load_texture(format!("game_icon_{game_name}"), img, TextureOptions::LINEAR)
            });
            if self.game_icon_cache.len() >= 32 && !self.game_icon_cache.contains_key(&game_name) {
                if let Some(old_k) = self.game_icon_cache.keys().next().cloned() {
                    self.game_icon_cache.remove(&old_k);
                    self.game_icon_padded.remove(&old_k);
                }
            }
            self.game_icon_cache.insert(game_name, tex);
            ctx.request_repaint();
        }
        while let Ok((game_name, img_opt)) = self.game_cover_rx.try_recv() {
            self.game_cover_inflight.remove(&game_name);
            let tex = img_opt.map(|img| {
                ctx.load_texture(
                    format!("game_cover_{game_name}"),
                    img,
                    TextureOptions::LINEAR,
                )
            });
            if self.game_cover_cache.len() >= 24 && !self.game_cover_cache.contains_key(&game_name) {
                if let Some(old_k) = self.game_cover_cache.keys().next().cloned() {
                    self.game_cover_cache.remove(&old_k);
                }
            }
            self.game_cover_cache.insert(game_name, tex);
            ctx.request_repaint();
        }
        let bulk_state = self.bulk_export_rx.as_ref().map(|rx| rx.try_recv());
        match bulk_state {
            Some(Ok((ok, fail))) => {
                self.bulk_export_rx = None;
                ctx.request_repaint();
                let lang = self.snapshot.config.language;
                self.status_banner = Some((
                    if fail == 0 {
                        rewind::i18n::tr_fill(lang, "Copied {} clips to folder", &[&ok.to_string()])
                    } else {
                        rewind::i18n::tr_fill(lang, "Copied {} clips, {} failed", &[&ok.to_string(), &fail.to_string()])
                    },
                    now_secs,
                ));
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.bulk_export_rx = None;
                ctx.request_repaint();
            }
            _ => {}
        }

        while let Ok(res) = self.ipc_rx.try_recv() {
            ctx.request_repaint();
            match res {
                Ok(resp) => {
                    self.daemon_connected = true;
                    if let Some(snap) = resp.snapshot {
                        if let Some(old_pid) = self.restarting_from_pid {
                            if snap.daemon_pid != 0 && snap.daemon_pid != old_pid {
                                self.restarting_from_pid = None;
                                self.apply_snapshot(snap, now_secs);
                                if let Some(pending) = self.pending_config_update.take() {
                                    self.dispatch_ipc(IpcRequest::UpdateConfig(pending), now_secs);
                                } else {
                                    self.status_banner =
                                        Some(("Daemon is back online".to_owned(), now_secs));
                                }
                            } else if self.ipc_mutations_inflight.load(Ordering::Acquire) == 0 {
                                self.apply_snapshot(snap, now_secs);
                            }
                        } else if self.ipc_mutations_inflight.load(Ordering::Acquire) == 0 {
                            self.apply_snapshot(snap, now_secs);
                        }
                    }
                    if let Some(sources) = resp.external_sources {
                        self.external_selected = vec![true; sources.len()];
                        self.external_sources = sources;
                        self.external_scan_done = true;
                        self.external_preview_idx = None;
                    }
                    if let Some(report) = resp.problem_report {
                        self.copy_problem_report_text(ctx, &report, now_secs);
                    }
                    if let Some(msg) = resp.message {
                        if msg.contains("Trimmed")
                            || msg.contains("Saved edits to")
                            || msg.contains("Library updated:")
                        {
                            self.thumb_cache.clear();
                            self.thumb_lru.clear();
                            self.thumb_inflight.clear();
                        }
                        self.status_banner = Some((msg, now_secs));
                    }
                }
                Err(_) => {
                    self.daemon_connected = false;
                    if self.restarting_from_pid.is_some() {
                        self.snapshot.replay_on = false;
                        self.snapshot.capture_active = false;
                        self.snapshot.active_game = None;
                        self.snapshot.manual_source = None;
                    }
                }
            }
        }

        if !self.daemon_connected {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if self.restarting_from_pid.is_some() && (now_secs - self.daemon_restart_started_at) > 8.0 {
            self.restarting_from_pid = None;
        }
        if self.restarting_from_pid.is_none() && !ctx.input(|i| i.pointer.primary_down())
            && self.pending_config_update.is_some() {
                if (now_secs - self.pending_config_at) >= 0.35 {
                    if let Some(pending) = self.pending_config_update.take() {
                        self.dispatch_ipc(IpcRequest::UpdateConfig(pending), now_secs);
                    }
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(80));
                }
            }
        if let Some(rx) = &self.update_rx {
            if let Ok(res) = rx.try_recv() {
                self.update_rx = None;
                match res {
                    Ok(Some(info)) => {
                        self.update_status = UpdateStatus::Available(info);
                    }
                    Ok(None) => {
                        self.update_status = if self.manual_update_check {
                            UpdateStatus::UpToDate
                        } else {
                            UpdateStatus::Idle
                        };
                    }
                    Err(e) => {
                        self.update_status = if self.manual_update_check {
                            UpdateStatus::CheckFailed(e)
                        } else {
                            UpdateStatus::Idle
                        };
                    }
                }
            }
        }
        if let Some(rx) = &self.install_rx {
            if let Ok(res) = rx.try_recv() {
                self.install_rx = None;
                match res {
                    Ok(()) => {
                        std::process::exit(0);
                    }
                    Err(e) => {
                        if let UpdateStatus::Downloading(info) = self.update_status.clone() {
                            self.update_status = UpdateStatus::Error(info, e);
                        }
                    }
                }
            }
        }
        if let Some(rx) = &self.export_rx {
            if let Ok(res) = rx.try_recv() {
                let kind = self
                    .export_active_kind
                    .take()
                    .unwrap_or(ExportPresetKind::Discord);
                self.export_rx = None;
                self.export_progress = None;
                self.export_cancel = None;
                let lang = self.snapshot.config.language;
                match res {
                    Ok((path, bytes)) => {
                        let copied =
                            rewind::win_ffi::copy_file_to_clipboard(&path.to_string_lossy());
                        let mb = (bytes as f64) / 1_000_000.0;
                        let msg = if copied {
                            if kind == ExportPresetKind::Discord {
                                rewind::i18n::tr_fill(
                                    lang,
                                    "Discord clip ready ({} MB) — press Ctrl+V in Discord",
                                    &[&format!("{mb:.2}")],
                                )
                            } else {
                                rewind::i18n::tr_fill(
                                    lang,
                                    "Export ready ({} MB) — press Ctrl+V",
                                    &[&format!("{mb:.2}")],
                                )
                            }
                        } else {
                            rewind::i18n::tr_fill(
                                lang,
                                "Export saved ({} MB): {}",
                                &[&format!("{mb:.2}"), &path.display().to_string()],
                            )
                        };
                        self.status_banner = Some((msg, now_secs + 2.5));
                    }
                    Err(e) => {
                        let msg = if e == "Cancelled" {
                            "Export cancelled".to_owned()
                        } else {
                            rewind::i18n::tr_fill(lang, "Export failed: {}", &[&e])
                        };
                        self.status_banner = Some((msg, now_secs + 2.0));
                    }
                }
            }
        }
        if let Some(rx) = &self.copy_video_rx {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.copy_video_rx = None;
                    let lang = self.snapshot.config.language;
                    self.status_banner = Some((
                        rewind::i18n::tr_dyn(lang, "Video copied to clipboard").to_owned(),
                        now_secs + 1.5,
                    ));
                    ctx.request_repaint();
                }
                Ok(Err(err)) => {
                    self.copy_video_rx = None;
                    let lang = self.snapshot.config.language;
                    let prefix = rewind::i18n::tr_dyn(lang, "Could not copy edited video");
                    self.status_banner = Some((format!("{prefix}: {err}"), now_secs + 2.5));
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.copy_video_rx = None;
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let focused = ctx.input(|i| i.focused);
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let push_to_talk = self.snapshot.config.mic_enabled
            && self.snapshot.config.mic_input_mode == rewind::config::MicInputMode::PushToTalk;
        let poll_interval = if !self.daemon_connected || self.restarting_from_pid.is_some() {
            0.25
        } else if minimized || !focused {
            1.5
        } else if self.snapshot.recording_active
            || push_to_talk
            || self.export_rx.is_some()
            || self.copy_video_rx.is_some()
        {
            0.25
        } else {
            1.0
        };
        if !self.clip_watcher_started {
            self.clip_watcher_started = true;
            let sig = Arc::clone(&self.clip_updated_signal);
            let ctx_w = ctx.clone();
            std::thread::Builder::new()
                .name("rewind-clip-watcher".to_owned())
                .spawn(move || {
                    let evt = rewind::win_ffi::open_or_create_clip_updated_event().unwrap_or(0);
                    loop {
                        if rewind::win_ffi::wait_clip_updated_event(evt, 5_000) {
                            sig.store(true, Ordering::Release);
                            ctx_w.request_repaint();
                        }
                    }
                })
                .ok();
        }
        let want_clip_refresh = self.clip_updated_signal.load(Ordering::Acquire);
        if (want_clip_refresh || now_secs - self.last_poll_secs >= poll_interval)
            && !self.snapshot_inflight.swap(true, Ordering::AcqRel)
        {
            self.clip_updated_signal.store(false, Ordering::Release);
            self.last_poll_secs = now_secs;
            self.send_async(IpcRequest::GetSnapshot);
        }
        let repaint_ms = if !self.daemon_connected || self.restarting_from_pid.is_some() {
            120
        } else if minimized || !focused {
            1500
        } else if self.snapshot.recording_active || push_to_talk {
            150
        } else {
            1000
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(repaint_ms));
    }

    pub fn effective_muted_tracks(&self, track_count: usize) -> Vec<usize> {
        let mut out = self.edit_muted_tracks.clone();
        if let Some(solo) = self.edit_solo_track {
            for idx in 0..track_count {
                if idx != solo && !out.contains(&idx) {
                    out.push(idx);
                }
            }
        }
        out
    }

    pub fn active_stem_gains_vec(&self, track_count: usize) -> Vec<(usize, f32)> {
        let muted = self.effective_muted_tracks(track_count);
        let mut out = Vec::with_capacity(track_count);
        for idx in 0..track_count {
            let g = if muted.contains(&idx) {
                0.0
            } else {
                self.edit_track_volumes.get(&idx).copied().unwrap_or(1.0)
            };
            if (g - 1.0).abs() > 0.01 {
                out.push((idx, g));
            }
        }
        out
    }

    /// Preset selected by `last_export_preset` in `config.toml`.
    pub fn last_export_preset(&self) -> ExportPreset {
        let cfg = &self.snapshot.config;
        let kind = ExportPresetKind::from_key(&cfg.last_export_preset)
            .unwrap_or(ExportPresetKind::Discord);
        rewind::transcoder::preset_for_kind(kind, cfg.custom_export_cap_mb)
    }

    fn remember_export_preset(&mut self, preset: ExportPreset, now_secs: f64) {
        if self.snapshot.config.last_export_preset != preset.kind.key() {
            self.snapshot.config.last_export_preset = preset.kind.key().to_owned();
            self.push_config_update(now_secs);
        }
    }

    /// Runs the Discord preset (kept for existing call sites).
    pub fn start_discord_encode(
        &mut self,
        clip: &ClipRecord,
        trim_range: Option<(f32, f32)>,
        now_secs: f64,
    ) {
        self.start_export(clip, rewind::transcoder::discord_preset(), trim_range, now_secs);
    }

    /// Runs the preset last used by the user (split-pill primary action).
    pub fn start_last_export(
        &mut self,
        clip: &ClipRecord,
        trim_range: Option<(f32, f32)>,
        now_secs: f64,
    ) {
        let preset = self.last_export_preset();
        self.start_export(clip, preset, trim_range, now_secs);
    }

    pub fn saved_speed(&self, clip_id: i64) -> f32 {
        if self.modal_editor_open && self.selected_clip_id == Some(clip_id) {
            self.player_speed
        } else {
            1.0
        }
    }

    pub fn export_duration_secs(&self, clip: &ClipRecord, trim_range: Option<(f32, f32)>) -> f32 {
        let cuts: &[(f32, f32)] = if self.selected_clip_id == Some(clip.id) {
            &self.edit_cut_ranges
        } else {
            &[]
        };
        let (start, end) = trim_range.unwrap_or((0.0, clip.duration_secs));
        rewind::remuxer::build_kept_intervals(start, end, cuts)
            .iter()
            .map(|(s, e)| e - s)
            .sum::<f32>()
            / self.saved_speed(clip.id)
    }

    /// Single export entry point: size-capped re-encode, compatibility
    /// re-encode, or lossless remux, depending on the preset.
    pub fn start_export(
        &mut self,
        clip: &ClipRecord,
        preset: ExportPreset,
        trim_range: Option<(f32, f32)>,
        now_secs: f64,
    ) {
        if self.export_progress.is_some() {
            self.status_banner = Some(("Already exporting a clip...".to_owned(), now_secs));
            return;
        }
        self.remember_export_preset(preset, now_secs);
        let is_mp4 = clip
            .file_path
            .to_ascii_lowercase()
            .ends_with(".mp4");
        if !preset.requires_encode() && !is_mp4 {
            self.status_banner = Some((
                "Original quality export requires an MP4 clip".to_owned(),
                now_secs,
            ));
            return;
        }
        let src_path = PathBuf::from(&clip.file_path);
        let out_path = rewind::transcoder::export_path(&clip.title, clip.id, preset);
        let dur_hint = clip.duration_secs;
        let track_cnt = self
            .decoder
            .as_ref()
            .map(|d| d.audio_tracks().len())
            .unwrap_or(0);
        let stem_gains = if track_cnt > 1 {
            self.active_stem_gains_vec(track_cnt)
        } else {
            Vec::new()
        };
        let editor_edits = self.selected_clip_id == Some(clip.id);
        let cut_ranges = if editor_edits {
            self.edit_cut_ranges.clone()
        } else {
            Vec::new()
        };
        let audio_mute_ranges = if editor_edits {
            self.edit_audio_mute_ranges.clone()
        } else {
            Vec::new()
        };
        let speed = self.saved_speed(clip.id);
        let seg_dur = self.export_duration_secs(clip, trim_range);
        if preset.requires_encode() && seg_dur > rewind::transcoder::MAX_ENCODE_DURATION_SECS {
            self.export_preset_menu_clip = None;
            self.status_banner = Some((
                "Too long to encode (max 10 min) — trim first or use Original Quality".to_owned(),
                now_secs,
            ));
            return;
        }
        let prog = Arc::new(AtomicU32::new(0));
        let prog_w = prog.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_w = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.export_progress = Some(prog);
        self.export_cancel = Some(cancel);
        self.export_rx = Some(rx);
        self.export_active_kind = Some(preset.kind);
        self.export_preset_menu_clip = None;
        let lang = self.snapshot.config.language;
        let banner = if !preset.requires_encode() {
            "Saving original quality export...".to_owned()
        } else if let Some(limit) = preset.target_bytes {
            let plan = rewind::transcoder::preview_export_plan(
                preset,
                clip.width,
                clip.height,
                (clip.fps as f32 * speed).round() as u32,
                seg_dur.max(0.5),
                true,
            );
            let reduced = (clip.height > 0 && plan.height < clip.height)
                || (clip.fps > 0 && plan.fps < clip.fps);
            if seg_dur > 60.5 && reduced {
                rewind::i18n::tr_fill(
                    lang,
                    "Exporting under {} MB at {}p{} — longer clip, quality reduced",
                    &[&(limit / 1_000_000).to_string(), &plan.height.to_string(), &plan.fps.to_string()],
                )
            } else {
                rewind::i18n::tr_fill(lang, "Encoding for {}...", &[rewind::i18n::tr_dyn(lang, preset.kind.label())])
            }
        } else {
            rewind::i18n::tr_fill(lang, "Encoding for {}...", &[rewind::i18n::tr_dyn(lang, preset.kind.label())])
        };
        self.status_banner = Some((banner, now_secs));

        if preset.requires_encode() {
            thread::spawn(move || {
                let work_path = rewind::transcoder::export_work_path(&out_path);
                let res = rewind::transcoder::encode_for_preset_with_mix(
                    &src_path,
                    &work_path,
                    preset,
                    trim_range,
                    dur_hint,
                    &prog_w,
                    &cancel_w,
                    rewind::transcoder::ExportEdits {
                        track_volumes: &stem_gains,
                        cut_ranges: &cut_ranges,
                        audio_mute_ranges: &audio_mute_ranges,
                        speed,
                    },
                )
                .and_then(|(_, size)| {
                    Ok((rewind::transcoder::finish_export(&work_path, &out_path)?, size))
                });
                let _ = tx.send(res);
            });
            return;
        }

        // Original quality: lossless remux with the editor's cuts/mutes, but
        // only when the editor is actually showing this clip - otherwise a
        // previous clip's edits would leak into the export.
        let muted_tracks = if editor_edits {
            self.effective_muted_tracks(track_cnt)
        } else {
            Vec::new()
        };
        let track_volumes = if editor_edits {
            self.active_stem_gains_vec(track_cnt)
        } else {
            Vec::new()
        };
        let (start_secs, end_secs) = match trim_range {
            Some((s, e)) if e > s => (s, e),
            _ => (0.0, clip.duration_secs.max(0.1)),
        };
        thread::spawn(move || {
            prog_w.store(5, Ordering::Release);
            let spec = rewind::remuxer::ClipEditSpec {
                start_secs,
                end_secs,
                vertical_9_16: preset.vertical_9_16,
                cut_ranges: &cut_ranges,
                muted_audio_tracks: &muted_tracks,
                audio_mute_ranges: &audio_mute_ranges,
                track_volumes: &track_volumes,
                speed,
                cancel: Some(&cancel_w),
            };
            let work_path = rewind::transcoder::export_work_path(&out_path);
            let res = rewind::remuxer::edit_mp4_lossless(&src_path, &work_path, &spec).and_then(|_| {
                let size = std::fs::metadata(&work_path).map(|m| m.len()).unwrap_or(0);
                Ok((rewind::transcoder::finish_export(&work_path, &out_path)?, size))
            });
            if res.is_ok() {
                prog_w.store(100, Ordering::Release);
            }
            let _ = tx.send(res);
        });
    }

    pub fn cancel_export(&mut self, now_secs: f64) {
        if let Some(cancel) = self.export_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.export_progress = None;
        self.export_rx = None;
        self.export_active_kind = None;
        self.status_banner = Some(("Export cancelled".to_owned(), now_secs));
    }

    pub fn push_config_update(&mut self, now_secs: f64) {
        self.share.undo_config = None;
        let cfg = self.snapshot.config.clone();
        if self.restarting_from_pid.is_some() {
            self.pending_config_update = Some(cfg);
            return;
        }
        self.pending_config_update = None;
        self.dispatch_ipc(IpcRequest::UpdateConfig(cfg), now_secs);
    }

    pub fn retry_encoder_fps(&mut self, now_secs: f64) {
        let target = self
            .snapshot
            .encoder_fps
            .as_ref()
            .map_or(self.snapshot.config.effective_fps(), |e| e.requested_fps);
        self.dispatch_ipc(IpcRequest::RetryEncoderFps, now_secs);
        self.status_banner = Some((format!("Trying {} fps...", target), now_secs));
    }

    pub fn remember_library_view(&mut self) {
        if matches!(self.active_tab, NavTab::Settings | NavTab::Folders) {
            return;
        }
        let view = self.library_views.entry(self.active_tab).or_insert_with(|| {
            (FilterPill::AllClips, String::new(), self.sort_order, self.view_mode)
        });
        if view.0 != self.filter_pill {
            view.0 = self.filter_pill.clone();
        }
        view.1.clone_from(&self.search_query);
        view.2 = self.sort_order;
        view.3 = self.view_mode;
    }

    fn restore_history_tab(&mut self) {
        self.active_tab = self.history[self.history_idx];
        if let Some(view) = self.library_views.get(&self.active_tab) {
            (self.filter_pill, self.search_query, self.sort_order, self.view_mode) = view.clone();
        } else if self.active_tab == NavTab::Home {
            self.filter_pill = FilterPill::AllClips;
            self.search_query.clear();
        }
    }

    pub fn navigate(&mut self, tab: NavTab) {
        self.active_popup = ActivePopup::None;
        if self.active_tab != tab {
            self.controller_nav.focused_clip_idx = 0;
            self.controller_nav.scroll_to_focused = true;
            self.color_preview = None;
            self.keystroke_preview = None;
            if !self.recorder_monitor_thumbs.is_empty() {
                self.recorder_monitor_thumbs.clear();
                self.recorder_monitor_thumbs.shrink_to_fit();
            }
            self.history.truncate(self.history_idx + 1);
            self.history.push(tab);
            self.history_idx = self.history.len() - 1;
            if tab == NavTab::Home {
                self.restore_history_tab();
            } else {
                self.active_tab = tab;
            }
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.history_idx > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_idx + 1 < self.history.len()
    }

    pub fn go_back(&mut self) {
        self.active_popup = ActivePopup::None;
        if self.can_go_back() {
            self.history_idx -= 1;
            self.restore_history_tab();
        }
    }

    pub fn go_forward(&mut self) {
        self.active_popup = ActivePopup::None;
        if self.can_go_forward() {
            self.history_idx += 1;
            self.restore_history_tab();
        }
    }

    pub fn toggle_popup(&mut self, popup: ActivePopup) {
        if self.active_popup == popup {
            self.active_popup = ActivePopup::None;
        } else {
            self.active_popup = popup;
        }
    }

    pub fn ensure_recorder_monitors(&mut self, ctx: &egui::Context, now_secs: f64) {
        if self.snapshot.manual_source.as_deref() != Some("Desktop") {
            return;
        }
        if !self.recorder_monitors.is_empty()
            && now_secs >= self.recorder_monitors_refresh_at
            && now_secs - self.recorder_monitors_refresh_at < 2.0
        {
            return;
        }
        self.recorder_monitors_refresh_at = now_secs;
        let monitors = enumerate_monitors();
        let mut thumbs = Vec::with_capacity(monitors.len());
        for mon in &monitors {
            let tex = capture_monitor_thumbnail(mon.rect, 220, 124)
                .filter(|(w, h, rgba)| {
                    *w > 0 && *h > 0 && rgba.len() == (*w as usize) * (*h as usize) * 4
                })
                .map(|(w, h, rgba)| {
                    let img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                    ctx.load_texture(
                        format!("recorder_monitor_thumb_{}", mon.index),
                        img,
                        TextureOptions::LINEAR,
                    )
                });
            thumbs.push(tex);
        }
        self.recorder_monitors = monitors;
        self.recorder_monitor_thumbs = thumbs;
    }

    pub fn dynamic_games(&self) -> Vec<GameDeckSummary> {
        let mut by_game: BTreeMap<String, GameDeckSummary> = BTreeMap::new();
        for clip in &self.snapshot.clips {
            let entry = by_game
                .entry(clip.game.clone())
                .or_insert_with(|| GameDeckSummary {
                    name: clip.game.clone(),
                    clip_count: 0,
                    total_bytes: 0,
                    latest_unix: clip.created_at_unix,
                    latest_thumb_path: clip.thumb_path.clone(),
                });
            entry.clip_count += 1;
            entry.total_bytes += clip.size_bytes;
            if clip.created_at_unix >= entry.latest_unix {
                entry.latest_unix = clip.created_at_unix;
                if !clip.thumb_path.is_empty() {
                    entry.latest_thumb_path = clip.thumb_path.clone();
                }
            }
        }
        let mut list: Vec<GameDeckSummary> = by_game.into_values().collect();
        list.sort_by_key(|entry| std::cmp::Reverse(entry.latest_unix));
        list
    }

    pub fn filtered_clips(&self) -> Vec<&ClipRecord> {
        let query = fold_case(self.search_query.trim());
        let mut out: Vec<&ClipRecord> = self
            .snapshot
            .clips
            .iter()
            .filter(|clip| {
                if self.active_tab == NavTab::Favorites && !clip.favorite {
                    return false;
                }
                match &self.filter_pill {
                    FilterPill::AllClips => {}
                    FilterPill::Favorites => {
                        if !clip.favorite {
                            return false;
                        }
                    }
                    FilterPill::AutoClips => {
                        if !clip.auto_clip {
                            return false;
                        }
                    }
                    FilterPill::Game(g) => {
                        if &clip.game != g {
                            return false;
                        }
                    }
                }
                matches_search(&clip.title, &clip.game, &query)
            })
            .collect();

        sort_clip_refs(&mut out, self.sort_order);
        out
    }

    pub fn filtered_clips_arc(&mut self) -> Arc<Vec<ClipRecord>> {
        use std::hash::{Hash, Hasher};
        let mut fh = std::collections::hash_map::DefaultHasher::new();
        self.active_tab.hash(&mut fh);
        self.filter_pill.hash(&mut fh);
        self.sort_order.hash(&mut fh);
        self.search_query.trim().hash(&mut fh);
        let filter_sig = fh.finish();
        if self.controller_nav.last_filter_sig != 0
            && self.controller_nav.last_filter_sig != filter_sig
        {
            self.controller_nav.focused_clip_idx = 0;
            self.controller_nav.scroll_to_focused = true;
        }
        self.controller_nav.last_filter_sig = filter_sig;

        let mut h = std::collections::hash_map::DefaultHasher::new();
        filter_sig.hash(&mut h);
        self.snapshot.clips.len().hash(&mut h);
        for c in &self.snapshot.clips {
            c.id.hash(&mut h);
            c.title.hash(&mut h);
            c.game.hash(&mut h);
            c.favorite.hash(&mut h);
            c.auto_clip.hash(&mut h);
            c.created_at_unix.hash(&mut h);
            c.duration_secs.to_bits().hash(&mut h);
            c.size_bytes.hash(&mut h);
            c.thumb_path.hash(&mut h);
            c.file_path.hash(&mut h);
            c.width.hash(&mut h);
            c.height.hash(&mut h);
            c.fps.hash(&mut h);
            c.event_label.hash(&mut h);
            c.codec.hash(&mut h);
            c.collection.hash(&mut h);
            c.cloud_url.hash(&mut h);
            c.cloud_local_deleted.hash(&mut h);
            c.markers.len().hash(&mut h);
            for m in &c.markers {
                m.time_secs.to_bits().hash(&mut h);
                (m.kind as u8).hash(&mut h);
                m.label.hash(&mut h);
            }
        }
        let sig = h.finish();
        let len = self.snapshot.clips.len();
        if let Some((cached_len, cached_sig, cached)) = &self.filtered_clips_cache {
            if *cached_len == len && *cached_sig == sig {
                return Arc::clone(cached);
            }
        }
        let built = Arc::new(self.filtered_clips().into_iter().cloned().collect::<Vec<_>>());
        self.filtered_clips_cache = Some((len, sig, Arc::clone(&built)));
        built
    }

    pub fn color_preview(&mut self, ctx: &egui::Context) -> Option<TextureHandle> {
        let colors = self.snapshot.config.colors;
        let preview = self.color_preview.get_or_insert_with(|| {
            let (tx, drawn) = mpsc::channel();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let _ = tx.send(scene_picture());
                ctx.request_repaint();
            });
            ColorPreview { drawn, picture: None, shown: None }
        });
        if preview.picture.is_none() {
            preview.picture = preview.drawn.try_recv().ok();
        }
        let picture = preview.picture.as_ref()?;
        if preview.shown.as_ref().map(|(c, _)| *c) != Some(colors) {
            let image = adjusted_picture(picture, colors);
            match &mut preview.shown {
                Some((c, texture)) => {
                    *c = colors;
                    texture.set(image, TextureOptions::LINEAR);
                }
                None => {
                    let texture = ctx.load_texture("color_preview", image, TextureOptions::LINEAR);
                    preview.shown = Some((colors, texture));
                }
            }
        }
        preview.shown.as_ref().map(|(_, t)| t.clone())
    }

    pub fn keystroke_preview(&mut self, ctx: &egui::Context, size: egui::Vec2) -> Option<TextureHandle> {
        let config = self.snapshot.config.keystrokes;
        let pixels = size * ctx.pixels_per_point();
        let frame = [pixels.x.round() as usize, pixels.y.round() as usize];
        if !matches!(&self.keystroke_preview, Some((c, f, _)) if *c == config && *f == frame) {
            let picture = rewind::overlay::keystrokes::preview(config, (frame[0] as u32, frame[1] as u32))?;
            let image = ColorImage::from_rgba_premultiplied(frame, &picture);
            let texture = ctx.load_texture("keystroke_preview", image, TextureOptions::LINEAR);
            self.keystroke_preview = Some((config, frame, texture));
        }
        self.keystroke_preview.as_ref().map(|(_, _, t)| t.clone())
    }

    pub fn get_or_load_thumbnail(
        &mut self,
        _ctx: &egui::Context,
        thumb_path: &str,
    ) -> Option<TextureHandle> {
        if thumb_path.is_empty() {
            return None;
        }
        if let Some(cached) = self.thumb_cache.get(thumb_path) {
            if self.thumb_lru.back().map(String::as_str) != Some(thumb_path) {
                self.thumb_lru.retain(|k| k != thumb_path);
                self.thumb_lru.push_back(thumb_path.to_owned());
            }
            return cached.clone();
        }
        if !self.thumb_inflight.contains(thumb_path) {
            self.thumb_inflight.insert(thumb_path.to_owned());
            let path_owned = thumb_path.to_owned();
            let tx = self.thumb_tx.clone();
            enqueue_thumb_decode(path_owned, tx);
        }
        None
    }

    pub fn open_clip_modal_with_ctx(
        &mut self,
        ctx: &egui::Context,
        clip: &ClipRecord,
        now_secs: f64,
    ) {
        self.open_clip_modal_inner(clip, now_secs, Some(ctx.clone()));
    }

    fn open_clip_modal_inner(
        &mut self,
        clip: &ClipRecord,
        now_secs: f64,
        ctx_opt: Option<egui::Context>,
    ) {
        if clip.cloud_local_deleted {
            if let (Some(ctx), Some(url)) = (ctx_opt.as_ref(), clip.cloud_url.as_deref()) {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            }
            return;
        }
        let first_open = self.selected_clip_id.is_none();
        if first_open {
            self.modal_blur_tex = None;
            self.modal_blur_requested_at = None;
            self.modal_opened_at = now_secs;
        }
        self.selected_clip_id = Some(clip.id);
        self.last_watched_clip_id = Some(clip.id);
        self.player_pos_secs = 0.0;
        self.player_playing = true;
        self.player_speed = 1.0;
        self.trim_start_secs = 0.0;
        self.trim_end_secs = clip.duration_secs.max(0.5);
        self.trim_vertical_9_16 = false;
        self.rename_buf = clip.title.clone();
        self.rename_editing = false;
        self.modal_editor_open = false;
        self.edit_muted_tracks.clear();
        self.edit_track_volumes.clear();
        self.edit_solo_track = None;
        self.edit_cut_ranges.clear();
        self.edit_audio_mute_ranges.clear();
        self.edit_split_points.clear();
        self.edit_audio_split_points.clear();
        self.edit_selected_vid_seg = None;
        self.edit_selected_aud_seg = None;
        self.edit_discard_prompt_open = false;
        self.trim_replace_confirm = None;
        self.modal_fullscreen = false;
        self.player_texture = None;
        self.player_zero_copy = None;
        self.player_nv12 = None;
        self.player_last_target_dims = (0, 0);
        self.player_texture_nearest = false;
        self.player_open_gen = self.player_open_gen.wrapping_add(1);
        self.player_ambient_tex = None;
        self.player_ambient_seq = 0;
        self.last_player_frame = None;
        self.card_hover_id = None;
        self.filmstrip_clip = None;
        self.filmstrip_path = None;
        self.filmstrip_rx = None;
        self.filmstrip_tex.clear();
        self.clear_card_preview();
        self.hover_preview_cache.clear();
        self.hover_preview_bucket = None;
        self.hover_preview_path = Some(clip.file_path.clone());
        if let Some(old_hp) = self.hover_preview.take() {
            std::thread::spawn(move || drop(old_hp));
        }
        let zc_ok = self.player_zc_supported.load(Ordering::Acquire);
        let dec = VideoDecoder::open_with_ctx(
            Path::new(&clip.file_path),
            clip.duration_secs,
            ctx_opt,
            zc_ok,
        )
        .ok();
        if let Some(d) = &dec {
            let gain = if self.player_muted { 0.0 } else { self.player_volume };
            d.set_audio_gain(gain);
            d.set_playing(true);
        }
        if let Some(old) = self.decoder.take() {
            std::thread::spawn(move || drop(old));
        }
        self.decoder = dec;
    }

    pub fn close_clip_modal(&mut self) {
        self.selected_clip_id = None;
        self.export_preset_menu_clip = None;
        self.last_player_frame = None;
        self.player_zero_copy = None;
        self.player_nv12 = None;
        self.player_last_target_dims = (0, 0);
        self.hover_preview_cache.clear();
        self.hover_preview_cache.shrink_to_fit();
        self.hover_preview_bucket = None;
        self.hover_preview_path = None;
        self.filmstrip_clip = None;
        self.filmstrip_path = None;
        self.filmstrip_rx = None;
        self.filmstrip_tex.clear();
        self.filmstrip_tex.shrink_to_fit();
        self.player_ambient_tex = None;
        self.player_ambient_seq = 0;
        if let Some(old_hp) = self.hover_preview.take() {
            std::thread::spawn(move || drop(old_hp));
        }
        if let Some(old) = self.decoder.take() {
            std::thread::spawn(move || drop(old));
        }
        self.player_texture = None;
        self.player_playing = false;
        self.modal_editor_open = false;
        self.edit_discard_prompt_open = false;
        self.trim_replace_confirm = None;
        self.modal_fullscreen = false;
        self.modal_blur_tex = None;
        self.modal_blur_requested_at = None;
        if self.viewport_fullscreen_applied {
            set_active_window_borderless_fullscreen(false);
            self.viewport_fullscreen_applied = false;
        }
        self.memory_trim_due = true;
    }

    pub fn is_eco_active(&self) -> bool {
        rewind::capture::is_eco_active(&self.snapshot.config, &self.snapshot.hardware)
    }

    pub fn start_theme_reveal(
        &mut self,
        origin: egui::Pos2,
        now_secs: f64,
        old_accent: Color32,
        old_brightness: u32,
    ) {
        self.theme_reveal = Some(ThemeReveal {
            origin,
            started_at: now_secs,
            duration_secs: 0.62,
            old_accent,
            old_bg_texture: self.bg_texture.clone(),
            old_brightness,
        });
    }

    pub fn active_theme_reveal(
        &mut self,
        ctx: &egui::Context,
        now_secs: f64,
    ) -> Option<(egui::Pos2, f32, Color32, Option<TextureHandle>, u32)> {
        let rev = self.theme_reveal.as_ref()?;
        let t = ((now_secs - rev.started_at) / rev.duration_secs as f64).clamp(0.0, 1.0) as f32;
        if t >= 1.0 {
            self.theme_reveal = None;
            return None;
        }
        ctx.request_repaint();
        let ease = 1.0 - (1.0 - t).powi(3);
        let sr = ctx.screen_rect();
        let max_r = [sr.left_top(), sr.right_top(), sr.left_bottom(), sr.right_bottom()]
            .into_iter()
            .map(|c| rev.origin.distance(c))
            .fold(1.0_f32, f32::max);
        Some((
            rev.origin,
            (max_r + 4.0) * ease,
            rev.old_accent,
            rev.old_bg_texture.clone(),
            rev.old_brightness,
        ))
    }

    pub fn set_bg_video_paused(&mut self, paused: bool) {
        self.bg_video_paused = paused;
        if let Some(d) = &self.bg_video {
            d.set_paused(paused);
        }
    }

    pub fn preload_background_sync(&mut self, ctx: &egui::Context, win_w: f32) {
        if let Some(vp) = bg_video_path_from(&self.snapshot.config.background_image_path) {
            let blur_px = self.snapshot.config.background_blur.min(40);
            let max_w = bg_video_target_width(ctx, blur_px, win_w);
            self.bg_video_path = Some(vp.clone());
            self.bg_video_w = max_w;
            self.bg_video_blur = blur_px;
            self.bg_video_seq = 0;
            if let Ok(d) = rewind::player::BgVideoDecoder::open(Path::new(&vp), max_w, blur_px) {
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
                while std::time::Instant::now() < deadline {
                    if let Some((seq, w, h, rgba)) = d.take_frame() {
                        if let Some(rgb) = self.apply_bg_video_frame(ctx, seq, w, h, rgba) {
                            if self.snapshot.config.auto_adjust_palette {
                                self.snapshot.config.set_theme_accent_rgb(Some(rgb));
                            }
                        }
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                self.bg_video = Some(d);
            }
            return;
        }
        let path = self.snapshot.config.background_image_path.clone();
        let blur = self.snapshot.config.background_blur.min(40);
        if path.is_empty() || !Path::new(&path).exists() {
            return;
        }
        if let Some((color_img, accent_rgb, ambient)) =
            decode_background_image(Path::new(&path), blur)
        {
            self.bg_cache_key = Some((path, blur));
            self.bg_texture = Some(ctx.load_texture(
                "custom_user_bg",
                color_img,
                TextureOptions::LINEAR,
            ));
            self.bg_ambient_tint = Some(ambient);
            if self.snapshot.config.auto_adjust_palette {
                self.snapshot.config.set_theme_accent_rgb(Some(accent_rgb));
            }
        }
    }

    fn apply_bg_video_frame(
        &mut self,
        ctx: &egui::Context,
        seq: u64,
        w: u32,
        h: u32,
        rgba: Vec<u8>,
    ) -> Option<[u8; 3]> {
        let need = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        if seq == self.bg_video_seq || w <= 1 || h <= 1 || rgba.len() < need {
            return None;
        }
        let mut out_rgb = None;
        self.bg_video_seq = seq;
        let want_sample = !self.bg_video_accent_done
            || (self.snapshot.config.auto_adjust_palette
                && self.snapshot.config.custom_accent_rgb.is_none());
        if want_sample {
            self.bg_video_accent_done = true;
            let sw = 96_u32;
            let sh = 54_u32;
            let mut small = image::RgbaImage::new(sw, sh);
            for sy in 0..sh {
                let py = (sy * h / sh) as usize;
                for sx in 0..sw {
                    let px = ((py * w as usize) + (sx * w / sw) as usize) * 4;
                    if px + 3 < rgba.len() {
                        small.put_pixel(
                            sx,
                            sy,
                            image::Rgba([rgba[px], rgba[px + 1], rgba[px + 2], rgba[px + 3]]),
                        );
                    }
                }
            }
            let (accent_rgb, ambient) = extract_vibrant_accent_and_tint(&small);
            self.bg_ambient_tint = Some(ambient);
            out_rgb = Some(accent_rgb);
        }
        let size = [w as usize, h as usize];
        let img = ColorImage::from_rgba_unmultiplied(size, &rgba);
        match self.bg_texture.as_mut() {
            Some(t) if t.size() == size => t.set(img, TextureOptions::LINEAR),
            _ => {
                self.bg_texture = Some(ctx.load_texture(
                    "custom_user_bg",
                    img,
                    TextureOptions::LINEAR,
                ))
            }
        }
        out_rgb
    }

    pub fn ensure_background_loaded(&mut self, ctx: &egui::Context) -> Option<[u8; 3]> {
        if let Some(vp) = bg_video_path_from(&self.snapshot.config.background_image_path) {
            self.bg_cache_key = None;
            self.bg_inflight_key = None;
            let blur_px = self.snapshot.config.background_blur.min(40);
            let max_w = bg_video_target_width(ctx, blur_px, 1280.0);
            let path_changed = self.bg_video_path.as_deref() != Some(vp.as_str());
            let look_changed =
                path_changed || self.bg_video_w != max_w || self.bg_video_blur != blur_px;
            if look_changed {
                self.bg_video = None;
                self.bg_video_path = Some(vp.clone());
                self.bg_video_w = max_w;
                self.bg_video_blur = blur_px;
                self.bg_video_seq = 0;
                if path_changed {
                    self.bg_video_accent_done = false;
                    self.bg_ambient_tint = None;
                    self.bg_texture = None;
                }
                match rewind::player::BgVideoDecoder::open(Path::new(&vp), max_w, blur_px) {
                    Ok(d) => {
                        d.set_paused(self.bg_video_paused);
                        self.bg_video = Some(d);
                    }
                    Err(_) => {
                        self.bg_video_path = None;
                        self.bg_video_w = 0;
                        self.bg_video_blur = 0;
                        rewind::log::warn(
                            "state",
                            &format!("background video open failed: {vp}"),
                        );
                        self.status_banner = Some((
                            "Could not open this background video. Pick another file.".to_owned(),
                            ctx.input(|i| i.time),
                        ));
                    }
                }
            }
            let mut out_rgb: Option<[u8; 3]> = None;
            let frame = self.bg_video.as_ref().and_then(|d| d.take_frame());
            if let Some((seq, w, h, rgba)) = frame {
                out_rgb = self.apply_bg_video_frame(ctx, seq, w, h, rgba);
            }
            let live = self
                .bg_video
                .as_ref()
                .map(|d| d.is_alive())
                .unwrap_or(false);
            let need_retry = (self.bg_video.is_some() && !live)
                || (self.bg_video.is_none() && self.bg_video_path.is_some());
            if need_retry {
                let now = std::time::Instant::now();
                match self.bg_video_retry_at {
                    Some(at) if now >= at => {
                        self.bg_video_retry_at = None;
                        self.bg_video = None;
                        self.bg_video_seq = 0;
                        match rewind::player::BgVideoDecoder::open(Path::new(&vp), max_w, blur_px) {
                            Ok(d) => {
                                d.set_paused(self.bg_video_paused);
                                self.bg_video = Some(d);
                                ctx.request_repaint();
                            }
                            Err(_) => {
                                self.bg_video_path = None;
                                self.bg_video_w = 0;
                                self.bg_video_blur = 0;
                                rewind::log::warn(
                                    "state",
                                    &format!("background video reopen failed: {vp}"),
                                );
                            }
                        }
                    }
                    Some(_) => {
                        ctx.request_repaint_after(std::time::Duration::from_millis(500));
                    }
                    None => {
                        self.bg_video_retry_at =
                            Some(now + std::time::Duration::from_secs(5));
                    }
                }
            } else {
                self.bg_video_retry_at = None;
            }
            if live && !self.bg_video_paused {
                ctx.request_repaint_after(std::time::Duration::from_millis(84));
            }
            return out_rgb;
        }
        if self.bg_video_path.is_some() {
            self.bg_video = None;
            self.bg_video_path = None;
            self.bg_video_seq = 0;
            self.bg_video_accent_done = false;
            self.bg_video_w = 0;
            self.bg_video_blur = 0;
            self.bg_video_retry_at = None;
            self.bg_video_paused = false;
            self.bg_texture = None;
            self.bg_ambient_tint = None;
            self.bg_cache_key = None;
            self.bg_inflight_key = None;
        }
        let mut out_rgb: Option<[u8; 3]> = None;
        while let Ok((key, res)) = self.bg_rx.try_recv() {
            if self.bg_inflight_key.as_ref() == Some(&key) {
                self.bg_inflight_key = None;
            }
            let cur_key = (
                self.snapshot.config.background_image_path.clone(),
                self.snapshot.config.background_blur.min(40),
            );
            if key == cur_key {
                self.bg_cache_key = Some(key);
                if let Some((color_img, accent_rgb, ambient)) = res {
                    self.bg_texture = Some(ctx.load_texture(
                        "custom_user_bg",
                        color_img,
                        TextureOptions::LINEAR,
                    ));
                    self.bg_ambient_tint = Some(ambient);
                    out_rgb = Some(accent_rgb);
                } else {
                    self.bg_texture = None;
                    self.bg_ambient_tint = None;
                }
            }
        }
        let path = self.snapshot.config.background_image_path.clone();
        let blur = self.snapshot.config.background_blur.min(40);
        if path.is_empty() {
            self.bg_cache_key = None;
            self.bg_inflight_key = None;
            self.bg_texture = None;
            self.bg_ambient_tint = None;
            return out_rgb;
        }
        let wanted = (path.clone(), blur);
        if self.bg_cache_key.as_ref() == Some(&wanted)
            || self.bg_inflight_key.as_ref() == Some(&wanted)
        {
            return out_rgb;
        }
        if !Path::new(&path).exists() {
            self.bg_cache_key = None;
            self.bg_inflight_key = None;
            self.bg_texture = None;
            self.bg_ambient_tint = None;
            return out_rgb;
        }
        self.bg_inflight_key = Some(wanted.clone());
        let tx = self.bg_tx.clone();
        let ctx_bg = ctx.clone();
        thread::spawn(move || {
            let decoded = decode_background_image(Path::new(&wanted.0), wanted.1);
            let _ = tx.send((wanted, decoded));
            ctx_bg.request_repaint();
        });
        out_rgb
    }

    pub fn ensure_profile_avatar_loaded(&mut self, ctx: &egui::Context) {
        while let Ok((key, img)) = self.avatar_rx.try_recv() {
            if self.profile_avatar_inflight.as_deref() == Some(key.as_str()) {
                self.profile_avatar_inflight = None;
            }
            if self.snapshot.config.profile_avatar_path.trim() == key {
                self.profile_avatar_path = Some(key);
                self.profile_avatar_texture = img.map(|ci| {
                    ctx.load_texture("user_profile_avatar", ci, TextureOptions::LINEAR)
                });
            }
        }
        let path = self.snapshot.config.profile_avatar_path.trim().to_owned();
        if path.is_empty() {
            self.profile_avatar_path = None;
            self.profile_avatar_inflight = None;
            self.profile_avatar_texture = None;
            return;
        }
        if self.profile_avatar_path.as_deref() == Some(path.as_str())
            || self.profile_avatar_inflight.as_deref() == Some(path.as_str())
        {
            return;
        }
        if !Path::new(&path).exists() {
            self.profile_avatar_path = None;
            self.profile_avatar_inflight = None;
            self.profile_avatar_texture = None;
            return;
        }
        self.profile_avatar_inflight = Some(path.clone());
        let tx = self.avatar_tx.clone();
        let ctx_bg = ctx.clone();
        thread::spawn(move || {
            let decoded = image::ImageReader::open(Path::new(&path))
                .ok()
                .and_then(|r| r.with_guessed_format().ok())
                .and_then(|r| r.decode().ok())
                .map(|dyn_img| {
                    let (w, h) = (dyn_img.width(), dyn_img.height());
                    let side = w.min(h).max(1);
                    let cropped = dyn_img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
                    let mut rgba = cropped
                        .resize_exact(128, 128, FilterType::Lanczos3)
                        .to_rgba8();
                    let center = 63.5_f32;
                    let radius = 63.0_f32;
                    for (y, row) in rgba.rows_mut().enumerate() {
                        for (x, px) in row.enumerate() {
                            let dx = x as f32 - center;
                            let dy = y as f32 - center;
                            let dist = (dx * dx + dy * dy).sqrt();
                            if dist > radius {
                                let aa = (1.0 - (dist - radius)).clamp(0.0, 1.0);
                                px[3] = ((px[3] as f32) * aa) as u8;
                            }
                        }
                    }
                    ColorImage::from_rgba_unmultiplied([128, 128], rgba.as_raw())
                });
            let _ = tx.send((path, decoded));
            ctx_bg.request_repaint();
        });
    }

    pub fn ensure_app_icon_synced(&mut self, ctx: &egui::Context, accent: Color32) {
        let color_changed = self.app_icon_color != Some(accent);
        if color_changed || self.app_icon_texture.is_none() {
            let rgba_256 = render_icon_rgba(accent, 256);
            let rgba_128 = render_icon_rgba(accent, 128);
            let rgba_64 = render_icon_rgba(accent, 64);
            let color_img = ColorImage::from_rgba_unmultiplied([128, 128], &rgba_128);
            let tex = ctx.load_texture("rewind_app_icon", color_img, TextureOptions::LINEAR);
            self.app_icon_texture = Some(tex);
            self.app_icon_color = Some(accent);
            ctx.send_viewport_cmd(ViewportCommand::Icon(Some(Arc::new(IconData {
                rgba: rgba_256.clone(),
                width: 256,
                height: 256,
            }))));
            if set_active_window_icons_rgba(&rgba_64, 64, &rgba_256, 256) {
                self.app_icon_win_color = Some(accent);
            } else {
                self.app_icon_win_color = None;
            }
            if color_changed {
                thread::spawn(move || export_ico_to_install_dir(accent));
            }
        } else if self.app_icon_win_color != Some(accent) {
            let rgba_256 = render_icon_rgba(accent, 256);
            let rgba_64 = render_icon_rgba(accent, 64);
            let _ = set_active_window_icons_rgba(&rgba_64, 64, &rgba_256, 256);
            self.app_icon_win_color = Some(accent);
        }
    }

    pub fn get_or_fetch_game_icon(
        &mut self,
        _ctx: &egui::Context,
        game_name: &str,
    ) -> Option<TextureHandle> {
        if let Some(cached) = self.game_icon_cache.get(game_name) {
            return cached.clone();
        }
        if !is_fetchable_game(game_name) {
            self.game_icon_cache.insert(game_name.to_owned(), None);
            return None;
        }
        if self.game_icon_inflight.contains(game_name) {
            return None;
        }
        let disk_path = cache_path_for_game(game_name);
        if disk_path.exists() {
            self.game_icon_inflight.insert(game_name.to_owned());
            let tx = self.game_icon_tx.clone();
            let name = game_name.to_owned();
            std::thread::spawn(move || {
                let img = load_color_image_from_disk(&disk_path, 128, 128);
                let _ = tx.send((name, img));
            });
            return None;
        }
        let api_key = self.snapshot.config.steamgriddb_api_key.trim().to_owned();
        if api_key.is_empty() && !rewind::game_icons::has_public_icon_fallback(game_name) {
            return None;
        }
        self.game_icon_inflight.insert(game_name.to_owned());
        enqueue_game_art_fetch(
            GameArtKind::Icon,
            game_name.to_owned(),
            api_key,
            self.game_icon_tx.clone(),
        );
        None
    }

    pub fn get_or_fetch_game_cover(
        &mut self,
        _ctx: &egui::Context,
        game_name: &str,
    ) -> Option<TextureHandle> {
        if let Some(cached) = self.game_cover_cache.get(game_name) {
            return cached.clone();
        }
        if !is_fetchable_game(game_name) {
            self.game_cover_cache.insert(game_name.to_owned(), None);
            return None;
        }
        if self.game_cover_inflight.contains(game_name) {
            return None;
        }
        let disk_path = cover_cache_path_for_game(game_name);
        if disk_path.exists() {
            self.game_cover_inflight.insert(game_name.to_owned());
            let tx = self.game_cover_tx.clone();
            let name = game_name.to_owned();
            std::thread::spawn(move || {
                let img = load_color_image_from_disk(&disk_path, 360, 540);
                let _ = tx.send((name, img));
            });
            return None;
        }
        let api_key = self.snapshot.config.steamgriddb_api_key.trim().to_owned();
        if api_key.is_empty() && !rewind::game_icons::has_public_icon_fallback(game_name) {
            return None;
        }
        self.game_cover_inflight.insert(game_name.to_owned());
        enqueue_game_art_fetch(
            GameArtKind::Cover,
            game_name.to_owned(),
            api_key,
            self.game_cover_tx.clone(),
        );
        None
    }

    pub fn invalidate_thumb_cache(&mut self, thumb_path: &str) {
        self.thumb_cache.remove(thumb_path);
        self.thumb_lru.retain(|k| k != thumb_path);
        self.thumb_inflight.remove(thumb_path);
    }

    pub fn clear_card_preview(&mut self) {
        self.card_preview = None;
        self.card_preview_audio = None;
        self.card_preview_path = None;
        self.card_preview_tex = None;
    }

    pub fn clear_game_icon_cache(&mut self) {
        self.game_icon_cache.clear();
        self.game_icon_padded.clear();
        self.game_icon_inflight.clear();
        self.game_cover_cache.clear();
        self.game_cover_inflight.clear();
    }

    pub fn refresh_all_game_assets(&mut self) {
        let app_dir = AppConfig::app_data_dir();
        let _ = std::fs::remove_dir_all(app_dir.join("game_icons"));
        let _ = std::fs::remove_dir_all(app_dir.join("game_covers"));
        self.clear_game_icon_cache();
    }

    pub fn apply_rebind(&mut self, combo: String, now_secs: f64) {
        match self.rebind_target {
            RebindTarget::ToggleApp => self.snapshot.config.hotkey_toggle_app = combo,
            RebindTarget::SaveClip => self.snapshot.config.hotkey_save_clip = combo,
            RebindTarget::SaveClipSecondary => {
                self.snapshot.config.hotkey_save_clip_secondary =
                    if combo.eq_ignore_ascii_case("None") {
                        String::new()
                    } else {
                        combo
                    };
            }
            RebindTarget::ToggleMic => self.snapshot.config.hotkey_toggle_mic = combo,
            RebindTarget::PushToTalk => self.snapshot.config.hotkey_push_to_talk = combo,
            RebindTarget::ToggleRecording => self.snapshot.config.hotkey_toggle_recording = combo,
            RebindTarget::ToggleReplay => self.snapshot.config.hotkey_toggle_replay = combo,
            RebindTarget::Snip => self.snapshot.config.snip_hotkey = combo,
            RebindTarget::None => return,
        }
        self.rebind_target = RebindTarget::None;
        self.push_config_update(now_secs);
    }

    pub fn poll_share_worker(&mut self, ctx: &egui::Context, now_secs: f64) {
        let Some(rx) = self.share.worker_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(ShareWorkerResult::Import(res)) => {
                self.share.busy = false;
                self.share.worker_rx = None;
                match res {
                    Ok(mut payload) => {
                        payload.background_url = None;
                        self.apply_share_payload(*payload, now_secs);
                    }
                    Err(e) => {
                        self.share.status = Some((e, true));
                    }
                }
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.share.busy = false;
                self.share.worker_rx = None;
            }
        }
    }

    fn apply_share_payload(&mut self, payload: rewind::share_code::SharePayload, now_secs: f64) {
        let prev = self.snapshot.config.clone();
        rewind::share_code::apply_payload(&mut self.snapshot.config, &payload);
        self.bg_cache_key = None;
        self.bg_texture = None;
        self.bg_ambient_tint = None;
        self.share.pending_code = None;
        self.share.pending_bundle_path = None;
        self.share.preview = None;
        self.share.status = Some(("Settings applied".to_owned(), false));
        self.push_config_update(now_secs);
        self.share.undo_config = Some(prev);
    }

    pub fn share_copy_code(&mut self, ctx: &egui::Context) {
        match rewind::share_code::encode_share_code(&self.snapshot.config, self.share.flags) {
            Ok(code) => {
                ctx.copy_text(code);
                self.share.status = Some(("Share code copied to clipboard".to_owned(), false));
            }
            Err(e) => {
                self.share.status = Some((e, true));
            }
        }
    }

    pub fn share_preview_pasted_code(&mut self) {
        match rewind::share_code::decode_share_code(&self.share.code_input) {
            Ok(payload) => {
                let preview = rewind::share_code::preview_payload(&payload);
                self.share.pending_bundle_path = None;
                self.share.pending_code = Some(payload);
                self.share.preview = Some(preview);
                self.share.status = None;
            }
            Err(e) => {
                self.share.pending_code = None;
                self.share.preview = None;
                self.share.status = Some((e, true));
            }
        }
    }

    pub fn share_apply_pending(&mut self, now_secs: f64) {
        if self.share.busy {
            return;
        }
        if let Some(mut payload) = self.share.pending_code.take() {
            payload.background_url = None;
            self.apply_share_payload(payload, now_secs);
            return;
        }
        if let Some(path) = self.share.pending_bundle_path.clone() {
            let dest = AppConfig::app_data_dir().join("themes");
            let (tx, rx) = mpsc::channel();
            self.share.busy = true;
            self.share.worker_rx = Some(rx);
            self.share.status = Some(("Importing theme file...".to_owned(), false));
            thread::spawn(move || {
                let res = rewind::share_code::import_theme_bundle(&path, &dest).map(Box::new);
                let _ = tx.send(ShareWorkerResult::Import(res));
            });
        }
    }

    pub fn share_undo(&mut self, now_secs: f64) {
        if let Some(prev) = self.share.undo_config.take() {
            self.snapshot.config = prev;
            self.bg_cache_key = None;
            self.bg_texture = None;
            self.bg_ambient_tint = None;
            self.share.status = Some(("Reverted to previous settings".to_owned(), false));
            self.push_config_update(now_secs);
        }
    }

    pub fn has_unsaved_clip_edits(&self) -> bool {
        let Some(cid) = self.selected_clip_id else {
            return false;
        };
        let dur = self
            .snapshot
            .clips
            .iter()
            .find(|c| c.id == cid)
            .map(|c| c.duration_secs.max(0.5))
            .unwrap_or(self.trim_end_secs);
        self.trim_start_secs > 0.05
            || (dur - self.trim_end_secs) > 0.05
            || !self.edit_muted_tracks.is_empty()
            || !self.edit_track_volumes.is_empty()
            || self.edit_solo_track.is_some()
            || !self.edit_cut_ranges.is_empty()
            || !self.edit_audio_mute_ranges.is_empty()
            || self.saved_speed(cid) != 1.0
            || !self.edit_split_points.is_empty()
            || !self.edit_audio_split_points.is_empty()
    }

    pub fn poll_cloud_worker(&mut self, ctx: &egui::Context, now_secs: f64) {
        let Some(rx) = self.cloud.worker_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(CloudWorkerResult::Connect(res)) => {
                self.cloud.busy = false;
                self.cloud.worker_rx = None;
                self.cloud.status = match res {
                    Ok(_) => None,
                    Err(e) => Some((e, true)),
                };
                self.dispatch_ipc(IpcRequest::GetSnapshot, now_secs);
                ctx.request_repaint();
            }
            Ok(CloudWorkerResult::Upload(_clip_id, res)) => {
                self.cloud.busy = false;
                self.cloud.uploading_clip_id = None;
                self.cloud.worker_rx = None;
                match res {
                    Ok(url) => {
                        if !url.is_empty() {
                            ctx.copy_text(url);
                        }
                        self.cloud.status = Some(("Uploaded & link copied".to_owned(), false));
                        self.status_banner = Some(("Uploaded & link copied".to_owned(), now_secs));
                    }
                    Err(e) => {
                        self.cloud.status = Some((e.clone(), true));
                        self.status_banner = Some((e, now_secs));
                    }
                }
                self.dispatch_ipc(IpcRequest::GetSnapshot, now_secs);
                ctx.request_repaint();
            }
            Ok(CloudWorkerResult::Remove(res)) => {
                self.cloud.busy = false;
                self.cloud.worker_rx = None;
                self.cloud.status = res.as_ref().err().map(|e| (e.clone(), true));
                let text = res.err().unwrap_or_else(|| "Deleted from Google Drive".to_owned());
                self.status_banner = Some((text, now_secs));
                self.dispatch_ipc(IpcRequest::GetSnapshot, now_secs);
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(120));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.cloud.busy = false;
                self.cloud.uploading_clip_id = None;
                self.cloud.worker_rx = None;
            }
        }
    }

    pub fn run_cloud_connect_sequence(
        mut send: impl FnMut(IpcRequest, u32) -> Result<IpcResponse, String>,
        cfg: AppConfig,
    ) -> Result<String, String> {
        let saved = send(IpcRequest::UpdateConfig(cfg), 10_000)?;
        if !saved.ok {
            return Err(saved
                .message
                .unwrap_or_else(|| "Failed to save cloud settings".to_owned()));
        }
        let connected = send(IpcRequest::CloudConnect, 330_000)?;
        if connected.ok {
            Ok(connected.message.unwrap_or_default())
        } else {
            Err(connected
                .message
                .unwrap_or_else(|| "Cloud connect failed".to_owned()))
        }
    }

    pub fn cloud_start_connect(&mut self, now_secs: f64) {
        if self.cloud.busy {
            self.status_banner = Some(("Another cloud action is already running".to_owned(), now_secs));
            return;
        }
        self.pending_config_update = None;
        let cfg = self.snapshot.config.clone();
        let (tx, rx) = mpsc::channel();
        self.cloud.busy = true;
        self.cloud.worker_rx = Some(rx);
        self.cloud.status = Some(("Connecting...".to_owned(), false));
        thread::spawn(move || {
            let res = Self::run_cloud_connect_sequence(
                |req, timeout_ms| rewind::ipc::send_request_with_timeout(&req, timeout_ms),
                cfg,
            );
            let _ = tx.send(CloudWorkerResult::Connect(res));
        });
    }

    pub fn cloud_start_upload(&mut self, clip_id: i64, now_secs: f64) {
        if self.cloud.busy {
            self.status_banner = Some(("Another cloud action is already running".to_owned(), now_secs));
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.cloud.busy = true;
        self.cloud.uploading_clip_id = Some(clip_id);
        self.cloud.worker_rx = Some(rx);
        self.cloud.status = Some(("Uploading clip...".to_owned(), false));
        thread::spawn(move || {
            let res = rewind::ipc::send_request_with_timeout(
                &IpcRequest::UploadClip { id: clip_id },
                3_600_000,
            )
            .and_then(|r| {
                if r.ok {
                    Ok(r.message.unwrap_or_default())
                } else {
                    Err(r.message.unwrap_or_else(|| "Upload failed".to_owned()))
                }
            });
            let _ = tx.send(CloudWorkerResult::Upload(clip_id, res));
        });
    }

    pub fn has_drive_copy(&self, id: i64) -> bool {
        let drive = rewind::config::CloudProviderKind::GoogleDrive.id();
        self.snapshot.cloud_connected
            && self.snapshot.clips.iter().any(|c| {
                c.id == id && c.cloud_remote_id.is_some() && c.cloud_provider.as_deref() == Some(drive)
            })
    }

    pub fn is_cloud_only(&self, id: i64) -> bool {
        self.snapshot.clips.iter().any(|c| c.id == id && c.cloud_local_deleted)
    }

    pub fn request_delete(&mut self, ids: Vec<i64>, next_clip: Option<i64>, now_secs: f64) -> bool {
        if ids.iter().any(|id| self.has_drive_copy(*id)) {
            let choose = ids.iter().any(|id| self.has_drive_copy(*id) && !self.is_cloud_only(*id));
            self.cloud_delete =
                Some(CloudDelete { ids, choose, clips_too: true, from_drive: false, next_clip });
            return false;
        }
        for id in ids {
            self.dispatch_ipc(IpcRequest::DeleteClip { id }, now_secs);
        }
        true
    }

    pub fn request_drive_removal(&mut self, id: i64) {
        self.cloud_delete = Some(CloudDelete {
            ids: vec![id],
            choose: false,
            clips_too: false,
            from_drive: true,
            next_clip: None,
        });
    }

    pub fn confirm_cloud_delete(&mut self, now_secs: f64) -> bool {
        let Some(ask) = self.cloud_delete.clone() else {
            return false;
        };
        if ask.from_drive && self.cloud.busy {
            self.status_banner = Some(("Another cloud action is already running".to_owned(), now_secs));
            return false;
        }
        self.cloud_delete = None;
        let (on_drive, only_here): (Vec<i64>, Vec<i64>) =
            ask.ids.iter().partition(|id| ask.from_drive && self.has_drive_copy(**id));
        let jobs: Vec<(i64, bool)> = on_drive
            .into_iter()
            .filter(|id| ask.clips_too || !self.is_cloud_only(*id))
            .map(|id| (id, ask.clips_too && !self.is_cloud_only(id)))
            .collect();
        if ask.clips_too {
            for id in only_here {
                self.dispatch_ipc(IpcRequest::DeleteClip { id }, now_secs);
            }
        }
        if jobs.is_empty() {
            return true;
        }
        let (tx, rx) = mpsc::channel();
        self.cloud.busy = true;
        self.cloud.worker_rx = Some(rx);
        self.cloud.status = Some(("Deleting from Google Drive...".to_owned(), false));
        self.status_banner = Some(("Deleting from Google Drive...".to_owned(), now_secs));
        thread::spawn(move || {
            let send = |req, timeout_ms| send_request_with_timeout(&req, timeout_ms);
            let _ = tx.send(CloudWorkerResult::Remove(Self::run_cloud_delete(send, &jobs, ask.clips_too)));
        });
        true
    }

    pub fn run_cloud_delete(
        mut send: impl FnMut(IpcRequest, u32) -> Result<IpcResponse, String>,
        jobs: &[(i64, bool)],
        last_copy: bool,
    ) -> Result<(), String> {
        let mut ask = |request, timeout_ms| {
            let answer = send(request, timeout_ms)?;
            if answer.ok { Ok(()) } else { Err(answer.message.unwrap_or_else(|| "Delete failed".to_owned())) }
        };
        for (id, clip_too) in jobs {
            ask(IpcRequest::RemoveCloudCopy { id: *id, last_copy }, 300_000)?;
            if *clip_too {
                ask(IpcRequest::DeleteClip { id: *id }, 10_000)?;
            }
        }
        Ok(())
    }

    pub fn cloud_status_line(&self) -> Option<(String, bool)> {
        self.cloud.status.clone().or_else(|| Some((self.snapshot.cloud_last_error.clone()?, true)))
    }

    pub fn cloud_disconnect(&mut self, now_secs: f64) {
        self.cloud.status = None;
        self.dispatch_ipc(IpcRequest::CloudDisconnect, now_secs);
    }

    pub fn cloud_send_gdrive_secret(&mut self, now_secs: f64) {
        if self.cloud.gdrive_secret_draft.trim().is_empty() {
            return;
        }
        let secret = std::mem::take(&mut self.cloud.gdrive_secret_draft);
        self.cloud.status = None;
        self.dispatch_ipc(IpcRequest::CloudSetGoogleSecret { secret }, now_secs);
    }

    pub fn manual_bookmark_near(&self, clip_id: i64, at_secs: f32) -> Option<usize> {
        let clip = self.snapshot.clips.iter().find(|c| c.id == clip_id)?;
        clip.markers
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                m.kind == rewind::library::ClipMarkerKind::Manual
                    && (m.time_secs - at_secs).abs() <= 0.75
            })
            .min_by(|(_, a), (_, b)| {
                (a.time_secs - at_secs)
                    .abs()
                    .total_cmp(&(b.time_secs - at_secs).abs())
            })
            .map(|(i, _)| i)
    }

    pub fn toggle_player_bookmark(&mut self, clip_id: i64, at_secs: f32, now_secs: f64) {
        let Some(clip) = self.snapshot.clips.iter().find(|c| c.id == clip_id) else {
            return;
        };
        let dur = clip.duration_secs.max(0.0);
        let at_secs = if at_secs.is_finite() {
            at_secs.clamp(0.0, dur)
        } else {
            return;
        };
        let lang = self.snapshot.config.language;
        let mut markers = clip.markers.clone();
        if let Some(idx) = self.manual_bookmark_near(clip_id, at_secs) {
            markers.remove(idx);
            self.dispatch_ipc(IpcRequest::SetClipMarkers { id: clip_id, markers }, now_secs);
            self.status_banner = Some((
                rewind::i18n::tr_dyn(lang, "Bookmark removed").to_owned(),
                now_secs + 1.2,
            ));
            return;
        }
        if markers.len() >= rewind::library::MAX_CLIP_MARKERS {
            self.status_banner = Some((
                rewind::i18n::tr_dyn(lang, "Marker limit reached").to_owned(),
                now_secs + 1.5,
            ));
            return;
        }
        markers.push(rewind::library::ClipMarker {
            time_secs: at_secs,
            label: "Bookmark".to_owned(),
            kind: rewind::library::ClipMarkerKind::Manual,
        });
        self.dispatch_ipc(IpcRequest::SetClipMarkers { id: clip_id, markers }, now_secs);
        self.status_banner = Some((
            rewind::i18n::tr_dyn(lang, "Bookmark added").to_owned(),
            now_secs + 1.2,
        ));
    }

    pub fn remove_clip_marker(&mut self, clip_id: i64, marker_idx: usize, now_secs: f64) {
        let Some(clip) = self.snapshot.clips.iter().find(|c| c.id == clip_id) else {
            return;
        };
        if marker_idx >= clip.markers.len() {
            return;
        }
        let mut markers = clip.markers.clone();
        markers.remove(marker_idx);
        self.dispatch_ipc(IpcRequest::SetClipMarkers { id: clip_id, markers }, now_secs);
        let lang = self.snapshot.config.language;
        self.status_banner = Some((
            rewind::i18n::tr_dyn(lang, "Marker removed").to_owned(),
            now_secs + 1.2,
        ));
    }

    pub fn seek_to_marker(&mut self, at_secs: f32, dur: f32) {
        let start = self.trim_start_secs.clamp(0.0, dur);
        let end = self.trim_end_secs.clamp(start, dur);
        let target = at_secs.clamp(start, end);
        self.player_pos_secs = target;
        if let Some(dec) = &self.decoder {
            dec.seek_to(target as f64, rewind::player::SeekKind::Exact);
        }
    }

    pub fn used_storage_gb(&self) -> f32 {
        self.snapshot.used_storage_bytes as f32 / (1024.0 * 1024.0 * 1024.0)
    }

    pub fn format_relative_unix(unix_secs: i64) -> String {
        let delta = (unix_now_secs() - unix_secs).max(0);
        if delta < 60 {
            "Just now".to_owned()
        } else if delta < 3600 {
            format!("{}m ago", delta / 60)
        } else if delta < 86_400 {
            format!("{}h ago", delta / 3600)
        } else {
            format!("{}d ago", delta / 86_400)
        }
    }
}

fn load_color_image_from_disk(path: &Path, max_w: u32, max_h: u32) -> Option<ColorImage> {
    if !path.exists() {
        return None;
    }
    let mut dyn_img = image::open(path).ok()?;
    if dyn_img.width() > max_w || dyn_img.height() > max_h {
        dyn_img = dyn_img.resize(max_w, max_h, FilterType::Triangle);
    }
    let rgba = dyn_img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

fn extract_vibrant_accent_and_tint(img: &image::RgbaImage) -> ([u8; 3], Color32) {
    let mut sum_w = 0.0_f32;
    let mut acc_r = 0.0_f32;
    let mut acc_g = 0.0_f32;
    let mut acc_b = 0.0_f32;

    let mut sat_sum = 0.0_f32;
    let mut sat_count = 0_u32;

    for px in img.pixels() {
        let [r, g, b, _] = px.0;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        if max_c < 20 || min_c > 240 {
            continue;
        }
        let sat = ((max_c - min_c) as f32) / (max_c.max(1) as f32);
        sat_sum += sat;
        sat_count += 1;

        if sat >= 0.15 {
            let lum = (max_c as f32) / 255.0;
            let w = sat * sat * (0.35 + 0.65 * lum);
            acc_r += (r as f32) * w;
            acc_g += (g as f32) * w;
            acc_b += (b as f32) * w;
            sum_w += w;
        }
    }

    let avg_sat = sat_sum / (sat_count.max(1) as f32);
    if avg_sat < 0.11 || sum_w < 8.0 {
        return ([210, 214, 220], Color32::from_rgb(16, 16, 18));
    }

    let mut r = acc_r / sum_w;
    let mut g = acc_g / sum_w;
    let mut b = acc_b / sum_w;
    let peak = r.max(g).max(b).max(1.0);
    if peak < 175.0 {
        let scale = 200.0 / peak;
        r *= scale;
        g *= scale;
        b *= scale;
    } else if peak > 235.0 {
        let scale = 230.0 / peak;
        r *= scale;
        g *= scale;
        b *= scale;
    }
    let ambient = Color32::from_rgb(
        (r * 0.14).clamp(10.0, 48.0) as u8,
        (g * 0.14).clamp(10.0, 48.0) as u8,
        (b * 0.14).clamp(10.0, 48.0) as u8,
    );
    (
        [
            r.clamp(30.0, 245.0) as u8,
            g.clamp(30.0, 245.0) as u8,
            b.clamp(30.0, 245.0) as u8,
        ],
        ambient,
    )
}

fn empty_snapshot() -> DaemonSnapshot {
    DaemonSnapshot {
        config: AppConfig::load_from_dir(&AppConfig::app_data_dir()),
        hardware: HardwareInfo::default(),
        replay_on: false,
        capture_active: false,
        active_game: None,
        manual_source: None,
        ring_buffer_bytes: 0,
        clips: Vec::new(),
        used_storage_bytes: 0,
        audio_outputs: vec!["Default System Output".to_owned()],
        audio_inputs: vec!["Default Input Device".to_owned()],
        recent_events: Vec::new(),
        pending_undo_clip_id: None,
        daemon_ram_mb: 0.0,
        clip_flash_counter: 0,
        auto_close_ui_counter: 0,
        daemon_pid: 0,
        daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
        recording_active: false,
        recording_elapsed_secs: 0,
        recording_target_name: None,
        active_audio_apps: Vec::new(),
        voice_trigger_status: None,
        auto_clip_status: None,
        auto_clip_diag: None,
        encoder_fps: None,
        mic_ptt_active: false,
        capture_monitor_hz: 0,
        cloud_connected: false,
        cloud_uploading_clip: None,
        cloud_upload_percent: 0,
        cloud_last_error: None,
        all_clips_missing_count: 0,
    }
}

fn game_icon_needs_padding(img: &ColorImage) -> bool {
    let [w, h] = img.size;
    if w == 0 || h == 0 || img.pixels.len() < w * h {
        return false;
    }
    let probes = [
        (0, 0),
        (w - 1, 0),
        (0, h - 1),
        (w - 1, h - 1),
        (w / 2, 0),
        (w / 2, h - 1),
        (0, h / 2),
        (w - 1, h / 2),
    ];
    probes
        .iter()
        .any(|&(x, y)| img.pixels[y * w + x].a() < 200)
}

fn vivid_color(img: &ColorImage) -> Option<Color32> {
    let mut sum = [0.0_f32; 4];
    for p in &img.pixels {
        let (r, g, b) = (p.r() as f32, p.g() as f32, p.b() as f32);
        let weight = (r.max(g).max(b) - r.min(g).min(b)).powi(2);
        for (total, channel) in sum.iter_mut().zip([r, g, b, 1.0]) {
            *total += channel * weight;
        }
    }
    let average = |i: usize| (sum[i] / sum[3]) as u8;
    (sum[3] > 1.0).then(|| Color32::from_rgb(average(0), average(1), average(2)))
}

fn fold_case(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ς' { 'σ' } else { c })
        .collect()
}

fn matches_search(title: &str, game: &str, folded_query: &str) -> bool {
    folded_query.is_empty()
        || fold_case(title).contains(folded_query)
        || fold_case(game).contains(folded_query)
}

#[cfg(test)]
mod medal_state_tests {
    use super::*;

    fn clip(id: i64, size_bytes: u64, duration_secs: f32, created_at_unix: i64) -> ClipRecord {
        ClipRecord {
            id,
            file_path: format!("C:/clips/{id}.mp4"),
            thumb_path: String::new(),
            title: format!("Clip {id}"),
            game: "Valorant".to_owned(),
            duration_secs,
            width: 1920,
            height: 1080,
            fps: 60,
            codec: "h264".to_owned(),
            size_bytes,
            created_at_unix,
            favorite: false,
            collection: None,
            auto_clip: false,
            event_label: None,
            markers: Vec::new(),
            ..Default::default()
        }
    }

    #[test]
    fn largest_sorts_by_size_bytes_descending_with_newest_tiebreak() {
        assert_eq!(SortOrder::Largest.label(), "Largest");
        assert_eq!(SortOrder::ALL.len(), 3);
        assert!(!SortOrder::ALL.contains(&SortOrder::Largest));
        let clips = [
            clip(1, 100, 30.0, 10),
            clip(2, 500, 5.0, 20),
            clip(3, 500, 30.0, 40),
            clip(4, 900, 2.0, 5),
        ];
        let mut refs: Vec<&ClipRecord> = clips.iter().collect();
        sort_clip_refs(&mut refs, SortOrder::Largest);
        let ids: Vec<i64> = refs.iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![4, 3, 2, 1]);
    }

    #[test]
    fn padded_game_icon_detection_checks_outer_alpha() {
        let opaque = ColorImage::new([8, 8], Color32::WHITE);
        assert!(!game_icon_needs_padding(&opaque));
        let mut transparent = ColorImage::new([8, 8], Color32::WHITE);
        transparent.pixels[0] = Color32::TRANSPARENT;
        assert!(game_icon_needs_padding(&transparent));
    }

    #[test]
    fn start_export_rejects_long_encode_without_stuck_progress() {
        let mut st = RewindUiState::from_initial_snapshot(false, empty_snapshot(), false);
        let long_clip = clip(42, 1024, 900.0, 100);
        st.start_export(
            &long_clip,
            rewind::transcoder::discord_preset(),
            None,
            10.0,
        );
        assert!(st.export_progress.is_none());
        assert!(st.export_cancel.is_none());
        assert!(st.export_rx.is_none());
        assert!(st.export_active_kind.is_none());
        assert!(st
            .status_banner
            .as_ref()
            .is_some_and(|(msg, _)| msg.contains("Too long to encode")));
    }

    #[test]
    fn save_clip_now_does_not_trigger_flash_until_snapshot_counter_advances() {
        let mut st = RewindUiState::from_initial_snapshot(false, empty_snapshot(), false);
        assert!(st.clip_flash_start.is_none());
        st.dispatch_ipc(IpcRequest::SaveClipNow, 12.5);
        assert!(
            st.clip_flash_start.is_none(),
            "SaveClipNow must not flash before daemon confirms save"
        );
        let mut snap = empty_snapshot();
        snap.clip_flash_counter = 1;
        st.apply_snapshot(snap, 13.0);
        assert_eq!(st.clip_flash_start, Some(13.0));
    }

    #[test]
    fn player_bookmark_toggle_preserves_kill_markers_and_seeks_clamped() {
        let mut snap = empty_snapshot();
        let mut clip = clip(1, 100, 30.0, 10);
        clip.markers = vec![rewind::library::ClipMarker {
            time_secs: 12.0,
            label: "Kill".to_owned(),
            kind: rewind::library::ClipMarkerKind::Kill,
        }];
        snap.clips.push(clip);
        let mut st = RewindUiState::from_initial_snapshot(false, snap, false);
        st.trim_start_secs = 2.0;
        st.trim_end_secs = 25.0;

        st.toggle_player_bookmark(1, 18.0, 1.0);
        assert_eq!(st.snapshot.clips[0].markers.len(), 2);
        assert_eq!(
            st.snapshot.clips[0].markers[0].kind,
            rewind::library::ClipMarkerKind::Kill
        );
        assert_eq!(
            st.snapshot.clips[0].markers[1].kind,
            rewind::library::ClipMarkerKind::Manual
        );
        assert!((st.snapshot.clips[0].markers[1].time_secs - 18.0).abs() < 0.01);

        st.toggle_player_bookmark(1, 18.4, 2.0);
        assert_eq!(st.snapshot.clips[0].markers.len(), 1);
        assert_eq!(
            st.snapshot.clips[0].markers[0].kind,
            rewind::library::ClipMarkerKind::Kill
        );

        st.seek_to_marker(12.0, 30.0);
        assert!((st.player_pos_secs - 12.0).abs() < 0.01);
        st.seek_to_marker(29.0, 30.0);
        assert!((st.player_pos_secs - 25.0).abs() < 0.01);

        st.remove_clip_marker(1, 0, 3.0);
        assert!(st.snapshot.clips[0].markers.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_slider_clearly_changes_the_preview_scene() {
        let scene = scene_picture();
        let zero = ColorAdjust::default();
        let mean_change = |colors: ColorAdjust| {
            let now = adjusted_picture(&scene, colors);
            let change = |(a, b): (&Color32, &Color32)| {
                a.r().abs_diff(b.r()) as u64 + a.g().abs_diff(b.g()) as u64 + a.b().abs_diff(b.b()) as u64
            };
            scene.pixels.iter().zip(&now.pixels).map(change).sum::<u64>() / scene.pixels.len() as u64
        };
        assert_eq!(mean_change(zero), 0);
        for v in [-25, 25] {
            for (name, colors) in [
                ("brightness", ColorAdjust { brightness: v, ..zero }),
                ("contrast", ColorAdjust { contrast: v, ..zero }),
                ("saturation", ColorAdjust { saturation: v, ..zero }),
                ("hue", ColorAdjust { hue: v, ..zero }),
            ] {
                assert!(mean_change(colors) >= 15, "{name} {v}: {}", mean_change(colors));
            }
        }
        let luma = |c: &Color32| (c.r() as u32 * 2 + c.g() as u32 * 7 + c.b() as u32) / 10;
        assert!(scene.pixels.iter().any(|c| luma(c) < 25));
        assert!(scene.pixels.iter().any(|c| luma(c) > 235));
    }

    #[test]
    fn the_store_version_never_checks_for_or_installs_updates_itself() {
        let mut state = RewindUiState::for_tests();
        assert!(!state.store_build);
        state.store_build = true;
        state.trigger_update_check(true);
        assert!(state.update_rx.is_none());
        state.start_update_install(ReleaseInfo {
            tag_name: String::new(),
            version: String::new(),
            html_url: String::new(),
            installer_url: None,
            installer_sha256: None,
            checksum_url: None,
            notes: String::new(),
        });
        assert!(state.install_rx.is_none());
        assert_eq!(state.update_status, UpdateStatus::Idle);
    }

    #[test]
    fn search_ignores_case_in_every_language() {
        let found = |query| matches_search("ΝΙΚΗ im Übungsraum ΣΑΣΑ Αγώνας", "Valorant", &fold_case(query));
        assert!(found(""));
        assert!(found("VALO"));
        assert!(found("νικη"));
        assert!(found("übung"));
        assert!(!found("ace"));
        assert!(found("ΣΑΣ"));
        assert!(found("ΑΓΏΝΑΣ"));
    }

    #[test]
    fn cloud_connect_sends_update_config_before_connect_and_aborts_on_error() {
        let mut order: Vec<&'static str> = Vec::new();
        let cfg = AppConfig::default();
        let ok = RewindUiState::run_cloud_connect_sequence(
            |req, _timeout| match req {
                IpcRequest::UpdateConfig(_) => {
                    order.push("update");
                    Ok(IpcResponse::ok_snapshot(empty_snapshot(), None))
                }
                IpcRequest::CloudConnect => {
                    order.push("connect");
                    Ok(IpcResponse::ok_snapshot(
                        empty_snapshot(),
                        Some("Connected".to_owned()),
                    ))
                }
                _ => unreachable!(),
            },
            cfg.clone(),
        );
        assert_eq!(ok, Ok("Connected".to_owned()));
        assert_eq!(order, vec!["update", "connect"]);

        let mut aborted: Vec<&'static str> = Vec::new();
        let err = RewindUiState::run_cloud_connect_sequence(
            |req, _timeout| match req {
                IpcRequest::UpdateConfig(_) => {
                    aborted.push("update");
                    Ok(IpcResponse::err("config rejected"))
                }
                IpcRequest::CloudConnect => {
                    aborted.push("connect");
                    Ok(IpcResponse::ok_snapshot(empty_snapshot(), None))
                }
                _ => unreachable!(),
            },
            cfg,
        );
        assert_eq!(err, Err("config rejected".to_owned()));
        assert_eq!(aborted, vec!["update"]);
    }
    #[test]
    fn a_clip_is_only_deleted_here_after_its_drive_copy_is_gone() {
        let run = |refuse: Option<i64>| {
            let mut sent = Vec::new();
            let result = RewindUiState::run_cloud_delete(
                |request, _| {
                    let (step, refused) = match request {
                        IpcRequest::RemoveCloudCopy { id, last_copy: true } => {
                            (format!("drive {id}"), refuse == Some(id))
                        }
                        IpcRequest::DeleteClip { id } => (format!("clip {id}"), false),
                        other => panic!("{other:?}"),
                    };
                    sent.push(step);
                    Ok(if refused { IpcResponse::err("offline") } else { IpcResponse::ok_snapshot(empty_snapshot(), None) })
                },
                &[(1, true), (2, false), (3, true)],
                true,
            );
            (result, sent)
        };
        let all = ["drive 1", "clip 1", "drive 2", "drive 3", "clip 3"].map(str::to_owned).to_vec();
        assert_eq!(run(None), (Ok(()), all.clone()));
        assert_eq!(run(Some(3)), (Err("offline".to_owned()), all[..4].to_vec()));
    }
}
