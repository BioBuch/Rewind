#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rewind::discord_rpc::{build_activity_strings, DiscordRpcClient};
use rewind::i18n::{native, native_is_rtl, native_message, set_native_lang};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MBUTTON, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_XBUTTON1, VK_XBUTTON2,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_INFO,
    NIIF_NOSOUND, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DispatchMessageW, GetCursorPos, GetMessageTime, GetMessageW, KillTimer, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    TrackPopupMenu, TranslateMessage, IDI_APPLICATION, MF_STRING, MSG, RI_KEY_BREAK, RI_KEY_E0,
    RI_MOUSE_BUTTON_3_DOWN, RI_MOUSE_BUTTON_3_UP, RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_4_UP,
    RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_BUTTON_5_UP, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, WM_APP, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_INPUT,
    WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

use rewind::app_icon::render_icon_rgba;
use rewind::audio::{
    enumerate_active_audio_apps, enumerate_input_devices, enumerate_output_devices,
    play_sound_cue, AudioCaptureManager, SoundCueKind,
    WasapiTrackStream,
};
use rewind::auto_clip::{
    auto_clip_audio_wanted, auto_clip_cues_wanted, auto_clip_event_allowed, auto_clip_sources,
    ensure_gsi_cfgs, kill_marks_possible, start_cs2_gsi_listener, GsiHealth, GsiPackets, GsiWatch,
    start_lol_poller, AudioLevelFeed, AudioSpikeDetector, AutoClipBurstEngine,
    AutoClipDiagnostics, AutoClipEvent, AutoClipEventKind, BurstResult, KillCueFeed, LogTailState,
};
use rewind::overlay::{keystrokes, DOT_RECORDING, DOT_SAVED, DOT_STOPPED};
use rewind::push_to_talk::PUSH_TO_TALK;
use rewind::voice_trigger::VoiceTriggerManager;
use rewind::capture::{detect_hardware, GpuCapturePipeline, HardwareInfo, SharedFpsControl};
use rewind::config::{
    AppConfig, AutoClipConfig, BufferMode, EncodeBudgets, EncoderPreference, MicInputMode, VideoCodec,
};
use rewind::game_detector::{
    detect_foreground_game, install_foreground_hook, is_window_alive, is_window_foreground,
    take_foreground_changed, window_exe_name, window_of_exe, DetectedGame,
};
use rewind::ipc::{
    run_pipe_server, DaemonEvent, DaemonSnapshot, IpcRequest, IpcResponse, PIPE_NAME,
};
use rewind::library::{
    import_external_clips, markers_after_edit, scan_external_clip_sources, total_disk_usage_bytes,
    ClipLibrary, ClipMarker, ClipMarkerKind, MAX_CLIP_MARKERS,
};
use rewind::recorder::{
    leftover_recordings, read_spool_packets, recording_file_stem, spool_file_name,
    LeftoverRecording, RecordingSpooler,
};
use rewind::screen_detect::live::{clip_label, ScreenCropFeed, ValorantLive};
use rewind::screen_detect::tap::ScreenTap;
use rewind::screen_detect::valorant::{RoundAction, SaveReason, LEAD_SECS};
use rewind::remuxer::{
    detect_video_codec, mux_packets_to_file, probe_mp4_metadata, split_on_format_change,
    stream_dimensions,
};

fn mux_codec(pipeline_codec: Option<VideoCodec>, configured: VideoCodec) -> VideoCodec {
    pipeline_codec.unwrap_or(configured)
}

fn should_play_save_chime(play_feedback: bool, finalize_res: &Result<(), String>) -> bool {
    play_feedback && finalize_res.is_ok()
}

fn play_cfg_sound(cfg: &AppConfig, kind: SoundCueKind) {
    if cfg.custom_sound_master_volume == 0 {
        return;
    }
    if !cfg.custom_keybind_sounds_enabled {
        play_sound_cue(kind, "", cfg.custom_sound_master_volume);
        return;
    }
    let (custom, vol) = match kind {
        SoundCueKind::Clip => (cfg.custom_sound_clip.as_str(), cfg.custom_sound_clip_volume),
        SoundCueKind::RecordStart => (
            cfg.custom_sound_record_start.as_str(),
            cfg.custom_sound_record_start_volume,
        ),
        SoundCueKind::RecordStop => (
            cfg.custom_sound_record_stop.as_str(),
            cfg.custom_sound_record_stop_volume,
        ),
        SoundCueKind::MicUnmute => (
            cfg.custom_sound_mic_unmute.as_str(),
            cfg.custom_sound_mic_unmute_volume,
        ),
        SoundCueKind::MicMute => (
            cfg.custom_sound_mic_mute.as_str(),
            cfg.custom_sound_mic_mute_volume,
        ),
        SoundCueKind::Bookmark => (
            cfg.custom_sound_bookmark.as_str(),
            cfg.custom_sound_bookmark_volume,
        ),
        SoundCueKind::ToggleReplay => (
            cfg.custom_sound_replay.as_str(),
            cfg.custom_sound_replay_volume,
        ),
    };
    let effective_vol = ((vol.min(100) * cfg.custom_sound_master_volume.min(100)) + 50) / 100;
    play_sound_cue(kind, custom, effective_vol);
}

fn has_video_idr(packets: &[rewind::ring_buffer::EncodedPacket]) -> bool {
    packets
        .iter()
        .any(|p| p.track == PacketTrack::Video && p.is_idr_keyframe)
}

fn apply_first_run_codec_default(cfg: &mut AppConfig, hw: &HardwareInfo, is_first_run: bool) {
    if is_first_run
        && cfg.codec == VideoCodec::Hevc
        && !hw.has_hevc_decoder
        && hw.supports_h264
    {
        cfg.codec = VideoCodec::H264;
        if cfg.h264_fps_blocked() {
            cfg.set_effective_fps(rewind::config::FASTEST_UNPROBED_H264_FPS);
        }
    }
}

fn sanitize_config_for_hardware(cfg: &mut AppConfig, hw: &HardwareInfo) {
    if !hw.is_encoder_supported(cfg.encoder_preference) {
        cfg.encoder_preference = EncoderPreference::Auto;
    }
    let codec_replaced = !hw.is_codec_supported(cfg.codec);
    if codec_replaced {
        cfg.codec = if hw.can_play_hevc() {
            VideoCodec::Hevc
        } else {
            VideoCodec::H264
        };
    }
    cfg.buffer_mode = BufferMode::SystemRam;
    cfg.set_effective_fps(cfg.effective_fps());
    if codec_replaced || !cfg.onboarding_completed {
        cfg.downgrade_to_encode_budget(hw.encode_budget_for(cfg.codec));
    }
}

static PROBE_ACTIVE: AtomicBool = AtomicBool::new(false);
static PROBE_CAPTURE_IDLE: AtomicBool = AtomicBool::new(false);
static PROBE_RUNNING: Mutex<()> = Mutex::new(());

struct ProbePauseGuard;

impl Drop for ProbePauseGuard {
    fn drop(&mut self) {
        PROBE_ACTIVE.store(false, Ordering::Release);
    }
}

fn probe_may_run(g: &DaemonCore, at_start: bool) -> bool {
    let live = g.config.replay_on && g.manual_source.as_deref() == Some("Desktop");
    g.active_game.is_none() && !g.recording_active.load(Ordering::Relaxed) && (at_start || !live)
}

fn pause_capture_and_probe(
    hardware: &mut HardwareInfo,
    config: &mut AppConfig,
    cancelled: &dyn Fn() -> bool,
) -> bool {
    let _one_at_a_time = PROBE_RUNNING.lock();
    let _guard = ProbePauseGuard;
    if cancelled() {
        return false;
    }
    PROBE_ACTIVE.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_millis(1500);
    while !PROBE_CAPTURE_IDLE.load(Ordering::Acquire) && !cancelled() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    measure_encode_budget(hardware, config, cancelled)
}

fn apply_cached_encode_budget(hardware: &mut HardwareInfo, config: &mut AppConfig) {
    if config.encode_budget_pixels_per_sec > 0 && config.encode_budget_gpu == hardware.gpu_name {
        hardware.encode_budget_pixels_per_sec = config.encode_budget_pixels_per_sec;
        hardware.encode_budgets = config.encode_budgets;
    } else {
        config.encode_budgets = EncodeBudgets::default();
    }
}

fn measure_encode_budget(
    hardware: &mut HardwareInfo,
    config: &mut AppConfig,
    cancelled: &dyn Fn() -> bool,
) -> bool {
    let mut unlimited = hardware.clone();
    unlimited.limit_encode_budget(0);
    let budgets = rewind::capture::probe_encode_budgets(&unlimited, cancelled);
    if !budgets.measured() {
        return false;
    }
    hardware.set_encode_budgets(budgets);
    config.encode_budget_pixels_per_sec = hardware.encode_budget_pixels_per_sec;
    config.encode_budgets = budgets;
    config.encode_budget_gpu = hardware.gpu_name.clone();
    config.h264_120fps_ok = budgets.h264 >= 1920 * 1080 * 110;
    true
}

fn run_initial_probe(core: &Arc<Mutex<DaemonCore>>, stop: &AtomicBool) {
    let mut at_start = true;
    let mut failures = 0;
    while failures < 3 && !stop.load(Ordering::Acquire) {
        let may_run = || !stop.load(Ordering::Acquire) && core.try_lock().map_or(true, |g| probe_may_run(&g, at_start));
        let mut idle_ticks = if at_start { 4 } else { 0 };
        while idle_ticks < 4 {
            thread::sleep(Duration::from_millis(500));
            if stop.load(Ordering::Acquire) {
                return;
            }
            idle_ticks = if may_run() { idle_ticks + 1 } else { 0 };
        }
        let (mut hardware, mut config) = {
            let Ok(g) = core.lock() else {
                PROBE_ACTIVE.store(false, Ordering::Release);
                return;
            };
            if g.hardware.encode_budgets.measured() {
                return;
            }
            (g.hardware.clone(), g.config.clone())
        };
        let gave_way = std::cell::Cell::new(false);
        let cancelled = || {
            gave_way.set(gave_way.get() || !may_run());
            gave_way.get()
        };
        if pause_capture_and_probe(&mut hardware, &mut config, &cancelled) {
            let stop_rec = {
                let Ok(mut g) = core.lock() else {
                    return;
                };
                apply_encode_budget(&mut g, hardware, config.h264_120fps_ok)
            };
            if let Some((spooler, target, cfg, dims)) = stop_rec {
                play_cfg_sound(&cfg, SoundCueKind::RecordStop);
                spawn_finalize_recording(core, spooler, target, cfg, dims);
            }
            return;
        }
        if !gave_way.get() {
            failures += 1;
        }
        at_start = false;
    }
}

fn replay_budget(cfg: &AppConfig, capture_dims: (u32, u32)) -> (u32, usize) {
    let dims = if capture_dims.0 >= 2 && capture_dims.1 >= 2 {
        capture_dims
    } else {
        (1920, 1080)
    };
    let secs = cfg
        .replay_retention_secs()
        .saturating_add(cfg.gop_secs.max(2) + 2);
    (secs, cfg.ring_buffer_budget_bytes_for(dims))
}

fn apply_encode_budget(
    g: &mut DaemonCore,
    hardware: HardwareInfo,
    h264_120fps_ok: bool,
) -> Option<(RecordingSpooler, String, AppConfig, (u32, u32))> {
    g.hardware = hardware;
    let mut new_cfg = g.config.clone();
    new_cfg.h264_120fps_ok = h264_120fps_ok;
    new_cfg.encode_budget_pixels_per_sec = g.hardware.encode_budget_pixels_per_sec;
    new_cfg.encode_budgets = g.hardware.encode_budgets;
    new_cfg.encode_budget_gpu = g.hardware.gpu_name.clone();
    let hw = g.hardware.clone();
    sanitize_config_for_hardware(&mut new_cfg, &hw);
    let stream_changed = new_cfg.resolution != g.config.resolution
        || new_cfg.effective_fps() != g.config.effective_fps()
        || new_cfg.codec != g.config.codec;
    let stop_rec = if stream_changed && g.recording_active.load(Ordering::Relaxed) {
        stop_recording_locked(g)
    } else {
        None
    };
    if let Ok(mut sink) = g.packet_sink.lock() {
        sink.keep_replay = new_cfg.replay_on;
        let (buf_secs, buf_bytes) = replay_budget(&new_cfg, g.capture_dims);
        sink.ring_buffer.set_budget(buf_secs, buf_bytes);
        if stream_changed {
            sink.ring_buffer.clear();
        }
        sink.sync_stats();
    }
    g.config = new_cfg;
    let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
    let budget = g.hardware.encode_budget_for(g.config.codec) as f64 / 1_000_000.0;
    g.push_event(if stream_changed {
        format!(
            "Encoder capacity: ~{budget:.0} Mpix/s — switched to {} {}fps",
            g.config.resolution.label(),
            g.config.effective_fps()
        )
    } else {
        format!("Encoder capacity: ~{budget:.0} Mpix/s")
    });
    stop_rec
}

use rewind::config::{is_inside_exports, reserved_exports_dir};
use rewind::ring_buffer::{CompressedRingBuffer, EncodedPacket, PacketTrack};
use rewind::win_ffi::{
    create_hicon_from_rgba, current_process_ram_mb, destroy_hicon, is_mouse_vk, is_rewind_ui_open,
    is_packaged, is_solo_modifier_vk, is_start_with_windows_enabled, parse_hotkey_combo, pick_folder_dialog, qpc_now_100ns,
    set_start_with_windows, set_win_shift_s_disabled, to_wide_null, unix_now_secs, HighResTimer,
};

const WM_TRAY_ICON: u32 = WM_APP + 1;
const WM_UPDATE_TRAY_ICON: u32 = WM_APP + 2;
const WM_REBIND_HOTKEYS: u32 = WM_APP + 3;
static TASKBAR_CREATED_MSG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe fn build_tray_nid(
    hwnd: HWND,
    hicon: windows::Win32::UI::WindowsAndMessaging::HICON,
) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: hicon,
        ..Default::default()
    };
    let tip = native("Rewind Instant Replay (Running in Tray)");
    for (i, ch) in tip.encode_utf16().take(127).enumerate() {
        nid.szTip[i] = ch;
    }
    nid
}
const HK_ID_APP: i32 = 9;
const HK_ID_SAVE: i32 = 1;
const HK_ID_MIC: i32 = 2;
const HK_ID_TOGGLE_RECORDING: i32 = 4;
const HK_ID_TOGGLE_REPLAY: i32 = 5;
const HK_ID_SNIP: i32 = 6;
const HK_ID_SNIP_WIN: i32 = 7;
const HK_ID_SAVE_SECONDARY: i32 = 8;
const MENU_OPEN_UI: usize = 1001;
const MENU_SAVE_CLIP: usize = 1002;
const MENU_TOGGLE_REPLAY: usize = 1003;
const MENU_EXIT_DAEMON: usize = 1004;
const MENU_TOGGLE_RECORDING: usize = 1005;

struct PacketSink {
    ring_buffer: CompressedRingBuffer,
    recording_spooler: Option<RecordingSpooler>,
    keep_replay: bool,
    ring_buffer_bytes: Arc<AtomicU64>,
    recording_active: Arc<AtomicBool>,
    recording_started_at_secs: Arc<AtomicU64>,
}

impl PacketSink {
    fn sync_stats(&self) {
        self.ring_buffer_bytes
            .store(self.ring_buffer.total_bytes() as u64, Ordering::Relaxed);
        self.recording_active
            .store(self.recording_spooler.is_some(), Ordering::Relaxed);
    }
}

struct RecordedGame {
    hwnd: isize,
    exe: String,
    name: String,
    gone_since: Option<Instant>,
}

impl RecordedGame {
    const WAIT_FOR_NEW_WINDOW: Duration = Duration::from_secs(8);

    fn closed(&mut self, alive: bool, new_window: Option<isize>, now: Instant) -> bool {
        if alive || new_window.is_some() {
            self.hwnd = new_window.unwrap_or(self.hwnd);
            self.gone_since = None;
            return false;
        }
        now - *self.gone_since.get_or_insert(now) >= Self::WAIT_FOR_NEW_WINDOW
    }
}

#[derive(Default)]
struct KillMarks(std::collections::VecDeque<(i64, String)>);

impl KillMarks {
    const KEPT: usize = 2_000;
    const RELABEL_100NS: i64 = 50_000_000;

    fn add(&mut self, at_100ns: i64, label: String) {
        if self.0.len() >= Self::KEPT {
            self.0.pop_front();
        }
        self.0.push_back((at_100ns, label));
    }

    fn note(&mut self, ev: &AutoClipEvent, now_100ns: i64) {
        let usual_delay_100ns = match AutoClipConfig::match_game_id(&ev.game) {
            Some("minecraft") => return,
            Some("cs2" | "dota2") => 1_500_000,
            _ => 6_000_000,
        };
        let at_100ns = now_100ns - usual_delay_100ns;
        match ev.kind {
            AutoClipEventKind::Kill | AutoClipEventKind::HeadshotKill => {
                self.add(at_100ns, ev.label.clone());
            }
            AutoClipEventKind::MultiKill(_) | AutoClipEventKind::ClutchOrAce => {
                if let Some(last) = self
                    .0
                    .back_mut()
                    .filter(|last| at_100ns - last.0 < Self::RELABEL_100NS)
                {
                    last.1 = ev.label.clone();
                }
            }
            AutoClipEventKind::Victory
            | AutoClipEventKind::AudioExcitement
            | AutoClipEventKind::AudioKillCue => {}
        }
    }

    fn within(&self, from_100ns: i64, to_100ns: i64) -> Vec<ClipMarker> {
        self.0
            .iter()
            .rev()
            .filter(|(at, _)| (from_100ns..to_100ns).contains(at))
            .take(MAX_CLIP_MARKERS)
            .map(|(at, label)| ClipMarker {
                time_secs: ((at - from_100ns) as f64 / 10_000_000.0) as f32,
                label: label.clone(),
                kind: ClipMarkerKind::Kill,
            })
            .collect()
    }
}

struct DaemonCore {
    config: AppConfig,
    hardware: HardwareInfo,
    library: ClipLibrary,
    packet_sink: Arc<Mutex<PacketSink>>,
    ring_buffer_bytes: Arc<AtomicU64>,
    recording_active: Arc<AtomicBool>,
    recording_started_at_secs: Arc<AtomicU64>,
    audio_levels: Arc<AudioLevelFeed>,
    audio_cues: Arc<KillCueFeed>,
    screen_crops: Arc<ScreenCropFeed>,
    lol_api_reachable: Arc<AtomicBool>,
    active_game: Option<String>,
    active_hwnd: Option<isize>,
    last_detected_game: Option<String>,
    manual_source: Option<String>,
    capture_active: bool,
    capture_dims: (u32, u32),
    capture_codec: Option<VideoCodec>,
    capture_monitor_hz: u32,
    audio_outputs: Vec<String>,
    audio_inputs: Vec<String>,
    active_audio_apps: Vec<String>,
    voice_trigger: Arc<Mutex<VoiceTriggerManager>>,
    voice_status: Arc<Mutex<Option<String>>>,
    recent_events: Vec<DaemonEvent>,
    pending_undo: Option<(i64, i64)>,
    clip_flash_counter: u64,
    auto_close_ui_counter: u64,
    recording_target_name: Option<String>,
    recording_forced_desktop: bool,
    recorded_game: Option<RecordedGame>,
    kill_marks: KillMarks,
    fps_control: SharedFpsControl,
    pending_finalizers: Vec<thread::JoinHandle<()>>,
    disk_usage_bytes: Arc<AtomicU64>,
    disk_usage_scan_inflight: Arc<AtomicBool>,
    last_disk_usage_scan: Option<Instant>,
    cached_clips: Vec<rewind::library::ClipRecord>,
    clips_dirty: bool,
    last_sync_library: Option<Instant>,
    all_clips_missing: usize,
    last_purge_check: Option<Instant>,
    auto_clip_last_trigger: Option<(Instant, String)>,
    auto_clip_last_failure: Option<(Instant, String)>,
    auto_clip_diagnostics: AutoClipDiagnostics,
    cs2_gsi_note: Option<String>,
    cloud_uploading: Option<i64>,
    cloud_percent: Arc<AtomicU64>,
    cloud_last_error: Option<String>,
}

impl DaemonCore {
    fn new() -> Self {
        let app_dir = AppConfig::app_data_dir();
        let had_cfg = app_dir.join("config.toml").exists();
        let mut config = AppConfig::load_from_dir(&app_dir);
        if !had_cfg {
            config.start_with_windows = is_start_with_windows_enabled();
        }
        let mut hardware = detect_hardware();
        apply_cached_encode_budget(&mut hardware, &mut config);
        let is_first_run = !had_cfg || !config.onboarding_completed;
        apply_first_run_codec_default(&mut config, &hardware, is_first_run);
        sanitize_config_for_hardware(&mut config, &hardware);
        let db_path = app_dir.join("clips.db");
        let mut db_recovery_notice: Option<String> = None;
        let library = match ClipLibrary::open(&db_path) {
            Ok(lib) => lib,
            Err(open_err) => {
                let bak = rewind::library::set_database_aside(&db_path, unix_now_secs());
                rewind::log::error(
                    "daemon",
                    &format!("clips.db corrupt ({open_err}); backed up to {}", bak.display()),
                );
                match ClipLibrary::open(&db_path) {
                    Ok(lib) => {
                        db_recovery_notice = Some(format!(
                            "clips.db was corrupt (backed up to {}); rebuilt index from clips folder.",
                            bak.display()
                        ));
                        lib
                    }
                    Err(reopen_err) => {
                        rewind::log::error(
                            "daemon",
                            &format!("failed to recreate clips.db ({reopen_err}); using temporary in-memory DB"),
                        );
                        db_recovery_notice = Some(format!(
                            "clips.db could not be opened on disk ({reopen_err}); using temporary in-memory library."
                        ));
                        match ClipLibrary::open(Path::new(":memory:")) {
                            Ok(mem) => mem,
                            Err(mem_err) => {
                                rewind::log::error("daemon", &format!("SQLite :memory: failed: {mem_err}"));
                                panic!("SQLite initialization failed: {mem_err}");
                            }
                        }
                    }
                }
            }
        };
        let _ = library.purge_expired_deletes(unix_now_secs(), 0);

        let ring_cap_bytes = config.ring_buffer_budget_bytes();
        let ring_buffer = CompressedRingBuffer::new(config.replay_retention_secs(), ring_cap_bytes);
        let audio_outputs = enumerate_output_devices();
        let audio_inputs = enumerate_input_devices();
        let active_audio_apps = enumerate_active_audio_apps();
        let initial_game =
            detect_foreground_game(&config.custom_games, &config.ignored_games);
        let force_desktop = std::env::args().any(|a| a == "--source=Desktop");
        let initial_manual = if config.auto_start_capture || force_desktop {
            if config.auto_start_capture {
                config.replay_on = true;
            }
            Some("Desktop".to_owned())
        } else {
            None
        };

        let ring_buffer_bytes = Arc::new(AtomicU64::new(0));
        let recording_active = Arc::new(AtomicBool::new(false));
        let recording_started_at_secs = Arc::new(AtomicU64::new(0));
        let packet_sink = Arc::new(Mutex::new(PacketSink {
            ring_buffer,
            recording_spooler: None,
            keep_replay: config.replay_on,
            ring_buffer_bytes: ring_buffer_bytes.clone(),
            recording_active: recording_active.clone(),
            recording_started_at_secs: recording_started_at_secs.clone(),
        }));

        let mut startup_notices: Vec<String> = Vec::new();
        if let Some(cfg_warn) = AppConfig::take_last_load_warning() {
            startup_notices.push(cfg_warn);
        }
        if let Some(db_warn) = db_recovery_notice {
            startup_notices.push(db_warn);
        }
        let voice_trigger = VoiceTriggerManager::new();
        Self {
            config,
            hardware,
            library,
            packet_sink,
            ring_buffer_bytes,
            recording_active,
            recording_started_at_secs,
            audio_levels: Arc::new(AudioLevelFeed::new()),
            audio_cues: Arc::new(KillCueFeed::new()),
            screen_crops: Arc::new(ScreenCropFeed::default()),
            lol_api_reachable: Arc::new(AtomicBool::new(false)),
            active_game: initial_game.as_ref().map(|g| g.display_name.clone()),
            active_hwnd: initial_game.as_ref().map(|g| g.hwnd),
            last_detected_game: initial_game.as_ref().map(|g| g.display_name.clone()),
            manual_source: initial_manual,
            capture_active: false,
            capture_dims: (0, 0),
            capture_codec: None,
            capture_monitor_hz: 0,
            audio_outputs,
            audio_inputs,
            active_audio_apps,
            voice_status: voice_trigger.status_slot(),
            voice_trigger: Arc::new(Mutex::new(voice_trigger)),
            recent_events: startup_notices
                .into_iter()
                .map(|message| DaemonEvent {
                    message,
                    unix_secs: unix_now_secs(),
                })
                .collect(),
            pending_undo: None,
            clip_flash_counter: 0,
            auto_close_ui_counter: 0,
            recording_target_name: None,
            recording_forced_desktop: false,
            recorded_game: None,
            kill_marks: KillMarks::default(),
            fps_control: SharedFpsControl::default(),
            pending_finalizers: Vec::new(),
            disk_usage_bytes: Arc::new(AtomicU64::new(0)),
            disk_usage_scan_inflight: Arc::new(AtomicBool::new(false)),
            last_disk_usage_scan: None,
            cached_clips: Vec::new(),
            clips_dirty: true,
            last_sync_library: None,
            all_clips_missing: 0,
            last_purge_check: None,
            auto_clip_last_trigger: None,
            auto_clip_last_failure: None,
            auto_clip_diagnostics: AutoClipDiagnostics::default(),
            cs2_gsi_note: None,
            cloud_uploading: None,
            cloud_percent: Arc::new(AtomicU64::new(0)),
            cloud_last_error: None,
        }
    }

    fn push_event(&mut self, msg: impl Into<String>) {
        self.recent_events.insert(
            0,
            DaemonEvent {
                message: msg.into(),
                unix_secs: unix_now_secs(),
            },
        );
        self.recent_events.truncate(12);
    }

    fn snapshot(&mut self) -> DaemonSnapshot {
        let now = unix_now_secs();
        if self
            .last_purge_check
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
        {
            self.last_purge_check = Some(Instant::now());
            if self.library.purge_expired_deletes(now, 8).unwrap_or(0) > 0 {
                self.clips_dirty = true;
            }
            if self
                .pending_undo
                .is_some_and(|(_, deleted_at)| now - deleted_at >= 8)
            {
                self.pending_undo = None;
            }
        }
        if self.clips_dirty {
            self.cached_clips = self.library.list_active_clips().unwrap_or_default();
            let sum: u64 = self.cached_clips.iter().filter(|c| !c.cloud_local_deleted).map(|c| c.size_bytes).sum();
            self.disk_usage_bytes.store(sum, Ordering::Relaxed);
            self.clips_dirty = false;
            if self.all_clips_missing > 0 {
                let clips_root = Path::new(&self.config.clips_folder);
                self.all_clips_missing = self.library.all_clips_missing_count(clips_root);
            }
        }
        let clips = self.cached_clips.clone();
        let need_scan = self
            .last_disk_usage_scan
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(600));
        if need_scan && !self.disk_usage_scan_inflight.swap(true, Ordering::AcqRel) {
            self.last_disk_usage_scan = Some(Instant::now());
            let clips_root = PathBuf::from(&self.config.clips_folder);
            let out = Arc::clone(&self.disk_usage_bytes);
            let inflight = Arc::clone(&self.disk_usage_scan_inflight);
            thread::spawn(move || {
                let bytes = total_disk_usage_bytes(&clips_root);
                out.store(bytes, Ordering::Relaxed);
                inflight.store(false, Ordering::Release);
            });
        }
        let used_storage_bytes = self.disk_usage_bytes.load(Ordering::Relaxed);
        let rec_active = self.recording_active.load(Ordering::Relaxed);
        let rec_elapsed = if rec_active {
            let started = self.recording_started_at_secs.load(Ordering::Relaxed);
            if started > 0 {
                (unix_now_secs().max(0) as u64).saturating_sub(started)
            } else {
                0
            }
        } else {
            0
        };
        let auto_clip_status = if !self.config.auto_clip.watching(self.config.replay_on, rec_active) {
            None
        } else if self.config.auto_clip.mark_only {
            let lol_reachable = self.lol_api_reachable.load(Ordering::Relaxed);
            let note = match self.active_game.as_deref().and_then(AutoClipConfig::match_game_id) {
                Some("cs2" | "dota2") => self.cs2_gsi_note.as_deref(),
                Some("lol") if !lol_reachable => Some("LoL Live Client API not reachable"),
                _ => None,
            };
            Some(kill_marking_status(&self.config.auto_clip, self.active_game.as_deref(), note))
        } else {
            let triggered = self
                .auto_clip_last_trigger
                .as_ref()
                .filter(|(t, _)| t.elapsed() < Duration::from_secs(5));
            let failed = self
                .auto_clip_last_failure
                .as_ref()
                .filter(|(t, _)| t.elapsed() < Duration::from_secs(5));
            if let Some((_, label)) = triggered {
                Some(format!("Triggered: {label}"))
            } else if let Some((_, err)) = failed {
                Some(format!("Auto clip failed: {err}"))
            } else if let Some(game_name) = self.active_game.as_deref() {
                let active_gid = AutoClipConfig::match_game_id(game_name);
                if active_gid
                    .and_then(rewind::config::auto_clip_game_spec)
                    .is_some_and(|spec| spec.coming_soon())
                {
                    Some(format!("Coming soon for {game_name}"))
                } else if active_gid
                    .is_some_and(|gid| !self.config.auto_clip.rule_for_game(gid).enabled)
                {
                    Some(format!("Paused for {game_name}"))
                } else {
                    let mut sources = auto_clip_sources(&self.config.auto_clip, Some(game_name));
                    let mut note: Option<String> = None;
                    if let Some(gid) = active_gid {
                        match gid {
                            "cs2" | "dota2" => {
                                if self.config.auto_clip.cs2_gsi_enabled {
                                    if let Some(n) = &self.cs2_gsi_note {
                                        if !n.starts_with("Restart") {
                                            sources.retain(|s| *s != "Game Events");
                                        }
                                        note = Some(n.clone());
                                    }
                                }
                            }
                            "lol" => {
                                let rule_on = self.config.auto_clip.lol_live_enabled
                                    && self.config.auto_clip.rule_for_game("lol").enabled;
                                if rule_on && !self.lol_api_reachable.load(Ordering::Relaxed) {
                                    sources.retain(|s| *s != "LoL Events");
                                    note = Some("LoL Live Client API not reachable".to_owned());
                                }
                            }
                            "minecraft"
                                if self.config.auto_clip.rule_for_game(gid).enabled
                                    && !rewind::minecraft::log_found() =>
                            {
                                sources.retain(|s| *s != "Game Logs");
                                note = Some("Game log file not found".to_owned());
                            }
                            _ => {}
                        }
                    }
                    if let Some(n) = note {
                        if sources.is_empty() {
                            Some(n)
                        } else {
                            Some(format!("Listening ({}) - {n}", sources.join(", ")))
                        }
                    } else if sources.is_empty() {
                        Some("Waiting for triggers".to_owned())
                    } else {
                        Some(format!("Listening ({})", sources.join(", ")))
                    }
                }
            } else {
                Some("Waiting for game".to_owned())
            }
        };
        let auto_clip_diag = if self.config.auto_clip.enabled {
            Some(self.auto_clip_diagnostics.summary(now))
        } else {
            None
        };
        DaemonSnapshot {
            config: self.config.clone(),
            hardware: self.hardware.clone(),
            replay_on: self.config.replay_on,
            capture_active: self.capture_active,
            active_game: self.active_game.clone(),
            manual_source: self.manual_source.clone(),
            ring_buffer_bytes: self.ring_buffer_bytes.load(Ordering::Relaxed) as usize,
            clips,
            used_storage_bytes,
            audio_outputs: self.audio_outputs.clone(),
            audio_inputs: self.audio_inputs.clone(),
            recent_events: self.recent_events.clone(),
            pending_undo_clip_id: self.pending_undo.map(|(id, _)| id),
            daemon_ram_mb: current_process_ram_mb(),
            clip_flash_counter: self.clip_flash_counter,
            auto_close_ui_counter: self.auto_close_ui_counter,
            daemon_pid: std::process::id(),
            daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
            recording_active: rec_active,
            recording_elapsed_secs: rec_elapsed,
            recording_target_name: self.recording_target_name.clone(),
            active_audio_apps: self.active_audio_apps.clone(),
            voice_trigger_status: self.voice_status.lock().ok().and_then(|s| s.clone()),
            auto_clip_status,
            auto_clip_diag,
            encoder_fps: self
                .fps_control
                .lock()
                .ok()
                .filter(|_| self.capture_active && (self.config.replay_on || rec_active))
                .filter(|c| c.asked_fps() == self.config.effective_fps())
                .and_then(|c| {
                    let codec = self.capture_codec.unwrap_or(self.config.codec);
                    c.status(qpc_now_100ns(), codec, self.hardware.supports_h264)
                }),
            mic_ptt_active: PUSH_TO_TALK.mic_active(&self.config, qpc_now_100ns()),
            capture_monitor_hz: self.capture_monitor_hz,
            cloud_connected: rewind::cloud::is_connected(&self.config.cloud),
            cloud_uploading_clip: self.cloud_uploading,
            cloud_upload_percent: self.cloud_percent.load(Ordering::Relaxed) as u8,
            cloud_last_error: self.cloud_last_error.clone(),
            all_clips_missing_count: self.all_clips_missing,
        }
    }
}

fn kill_marking_status(ac_cfg: &AutoClipConfig, game: Option<&str>, note: Option<&str>) -> String {
    let Some(game) = game else {
        return "Waiting for game".to_owned();
    };
    let game_id = AutoClipConfig::match_game_id(game);
    if game_id.and_then(rewind::config::auto_clip_game_spec).is_some_and(|spec| spec.coming_soon()) {
        return format!("Coming soon for {game}");
    }
    if game_id.is_some_and(|id| !ac_cfg.rule_for_game(id).enabled) {
        return format!("Paused for {game}");
    }
    match note {
        _ if !kill_marks_possible(ac_cfg, game) => format!("No kill marks for {game}"),
        Some(note) => format!("Marking kills ({game}) - {note}"),
        None => format!("Marking kills ({game})"),
    }
}

fn wants_store_data(dir: &Path) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDNO, IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNOCANCEL,
    };
    if !rewind::config::must_choose_store_data(dir) {
        return false;
    }
    let text = to_wide_null(&format!(
        "Rewind found settings and a clip list from the Microsoft Store version. Do you want to use them here?\n\nYes: use the ones from the Store version.\nNo: keep the ones you have here.\nCancel: decide next time.\n\nYour clips are not changed. The settings and clip list you do not choose are saved in {}.",
        dir.display()
    ));
    let title = to_wide_null("Rewind");
    let answer = unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNOCANCEL | MB_ICONQUESTION | MB_SETFOREGROUND,
        )
    };
    if answer == IDNO {
        if let Err(e) = rewind::config::keep_desktop_data(dir) {
            rewind::log::warn("config", &format!("saving a copy of the Store version's data failed: {e}"));
        }
    }
    answer == IDYES
}

fn import_other_version_or_ask(dir: &Path) -> Option<bool> {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDIGNORE, IDRETRY, MB_ABORTRETRYIGNORE, MB_ICONWARNING, MB_SETFOREGROUND,
    };
    let (source, ignore) = if is_packaged() {
        ("desktop", "start with new settings. Your clips and the desktop version stay as they are.")
    } else {
        ("Microsoft Store", "start without them. Your clips and the Store version stay as they are.")
    };
    let import = if wants_store_data(dir) {
        rewind::config::import_store_data
    } else {
        rewind::config::import_other_version
    };
    loop {
        let error = match import(dir) {
            Ok(imported) => return Some(imported),
            Err(e) => e,
        };
        rewind::log::error("config", &format!("copying from the {source} version failed: {error}"));
        let text = to_wide_null(&format!(
            "Rewind could not copy your settings and clip list from the {source} version.\n\n{error}\n\nAbort: close Rewind and try again next time.\nRetry: try again now.\nIgnore: {ignore}"
        ));
        let title = to_wide_null("Rewind");
        let answer = unsafe {
            MessageBoxW(
                HWND::default(),
                PCWSTR(text.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_ABORTRETRYIGNORE | MB_ICONWARNING | MB_SETFOREGROUND,
            )
        };
        if answer == IDIGNORE {
            match rewind::config::skip_import(dir) {
                Ok(()) => return Some(false),
                Err(e) => rewind::log::error("config", &format!("starting without the import failed: {e}")),
            }
        } else if answer != IDRETRY {
            return None;
        }
    }
}

const EXPORTS_FOLDER_REFUSED: &str =
    "That folder is used for exports. Choose another folder for clips.";

fn use_picked_clips_folder(
    core: &Mutex<DaemonCore>,
    picked: String,
    exports: Option<&Path>,
) -> IpcResponse {
    let Ok(mut g) = core.lock() else {
        return IpcResponse::err("Daemon lock failed");
    };
    if is_inside_exports(Path::new(&picked), exports) {
        return IpcResponse::ok_snapshot(g.snapshot(), Some(EXPORTS_FOLDER_REFUSED.to_owned()));
    }
    g.config.clips_folder = picked.clone();
    let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
    g.clips_dirty = true;
    drop(g);
    sync_library_folder(Path::new(&picked));
    let Ok(mut g) = core.lock() else {
        return IpcResponse::err("Daemon lock failed");
    };
    let mut resp = IpcResponse::ok_snapshot(g.snapshot(), Some("Clips folder updated".to_owned()));
    resp.picked_folder = Some(picked);
    resp
}

fn store_windows_startup_state(core: &Mutex<DaemonCore>) {
    let enabled = is_start_with_windows_enabled();
    if let Ok(mut g) = core.lock() {
        if g.config.start_with_windows != enabled {
            g.config.start_with_windows = enabled;
            let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
        }
    }
}

fn sync_library_folder(clips_root: &Path) -> bool {
    let db_path = AppConfig::app_data_dir().join("clips.db");
    match ClipLibrary::open(&db_path).and_then(|lib| lib.sync_folder(clips_root)) {
        Ok(()) => true,
        Err(e) => {
            rewind::log::warn("daemon", &format!("library sync failed: {e}"));
            false
        }
    }
}

fn enforce_library_quota(clips_root: &Path, max_bytes: u64, auto_delete_oldest: bool) {
    let db_path = AppConfig::app_data_dir().join("clips.db");
    if let Ok(lib) = ClipLibrary::open(&db_path) {
        let _ = lib.enforce_quota(clips_root, max_bytes, auto_delete_oldest, None);
    }
}

fn sync_voice_trigger(core: &Arc<Mutex<DaemonCore>>) {
    let core_bg = core.clone();
    let on_trigger: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let c = core_bg.clone();
        let trigger_at = Instant::now();
        thread::spawn(move || {
            if let Err(err) = trigger_save_clip_with_source(
                &c,
                ClipTriggerSource::VoiceTrigger,
                Some("voice_kws".to_owned()),
                trigger_at,
            ) {
                rewind::log::warn("voice_trigger", &format!("trigger_save_clip failed: {err}"));
                if let Ok(mut g) = c.lock() {
                    g.push_event(format!("Voice clip skipped: {err}"));
                }
            }
        });
    });
    let Some(voice_trigger) = core.lock().ok().map(|g| g.voice_trigger.clone()) else {
        return;
    };
    let Ok(mut voice_trigger) = voice_trigger.lock() else {
        return;
    };
    let Ok(cfg) = core.lock().map(|g| g.config.clone()) else {
        return;
    };
    voice_trigger.sync_with_lang(
        cfg.voice_clip_enabled,
        &cfg.voice_clip_phrase,
        &cfg.mic_device,
        cfg.language,
        on_trigger,
    );
}

fn auto_clip_now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn watching_for_kills(core: &DaemonCore) -> bool {
    let recording = core.recording_active.load(Ordering::Relaxed);
    core.config.auto_clip.watching(core.config.replay_on, recording)
}

const GSI_CFG_CHECK: Duration = Duration::from_secs(300);
const CS2_SILENT: (&str, &str, &str) = (
    "Restart CS2 once",
    "Auto Clip can then see your kills",
    "Restart CS2 once to enable game events",
);
const DOTA2_SILENT: (&str, &str, &str) = (
    "Restart Dota 2 once",
    "First add -gamestateintegration to its Steam launch options",
    "Restart Dota 2 with -gamestateintegration in its Steam launch options",
);

fn run_auto_clip_loop(core: Arc<Mutex<DaemonCore>>, stop: Arc<AtomicBool>) {
    let (tx, rx) = std::sync::mpsc::channel::<AutoClipEvent>();
    let mut cs2_handle: Option<(Arc<AtomicBool>, thread::JoinHandle<()>)> = None;
    let mut lol_handle: Option<(Arc<AtomicBool>, thread::JoinHandle<()>)> = None;
    let mut cs2_retry_at: Option<Instant> = None;
    let mut gsi_cfg_checked_for: Option<&'static str> = None;
    let mut gsi_cfg_due: Option<Instant> = None;
    let mut gsi_cfg_note: Option<String> = None;
    let gsi_packets = Arc::new(GsiPackets::default());
    let mut gsi_watch = GsiWatch::default();
    let mut minecraft_log = rewind::minecraft::MinecraftLog::default();
    let mut gsi_active_note: Option<String> = None;
    let engine = Arc::new(Mutex::new(AutoClipBurstEngine::new()));
    let mut log_state = LogTailState::new();
    let mut last_log_poll = Instant::now()
        .checked_sub(Duration::from_secs(2))
        .unwrap_or_else(Instant::now);
    let mut audio_detector = AudioSpikeDetector::new(15.0);
    let (audio_levels, audio_cues, lol_reachable) = match core.lock().ok().as_ref() {
        Some(g) => (
            Some(g.audio_levels.clone()),
            Some(g.audio_cues.clone()),
            Some(g.lol_api_reachable.clone()),
        ),
        None => (None, None, None),
    };
    let mut audio_last_seq = audio_levels
        .as_ref()
        .map(|feed| feed.current_seq())
        .unwrap_or(0);
    let mut cue_last_seq = audio_cues
        .as_ref()
        .map(|feed| feed.current_seq())
        .unwrap_or(0);
    let mut cached_cfg: Option<AutoClipConfig> = None;
    let mut cached_active_game: Option<String> = None;
    let mut last_active_gid: Option<String> = None;

    while !stop.load(Ordering::Acquire) {
        let mut loop_enabled = false;
        let mut post_buffer_secs = 5;
        let (mut gsi_wanted, mut gsi_game_runs) = (false, false);
        let lock_ok = if let Ok(g) = core.lock() {
            let ac = &g.config.auto_clip;
            gsi_wanted = ac.enabled
                && ac.cs2_gsi_enabled
                && (ac.rule_for_game("cs2").enabled || ac.rule_for_game("dota2").enabled);
            let playing = g.active_game.as_deref().and_then(AutoClipConfig::match_game_id);
            gsi_game_runs = matches!(playing, Some("cs2" | "dota2"));
            loop_enabled = watching_for_kills(&g);
            if loop_enabled {
                if cached_cfg.as_ref() != Some(&g.config.auto_clip) {
                    cached_cfg = Some(g.config.auto_clip.clone());
                }
                if cached_active_game.as_deref() != g.active_game.as_deref() {
                    cached_active_game = g.active_game.clone();
                }
                post_buffer_secs = g.config.clip_post_buffer_secs;
            }
            true
        } else {
            false
        };
        if !lock_ok {
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        if !gsi_wanted {
            gsi_cfg_due = None;
        } else if gsi_cfg_due.is_none_or(|due| Instant::now() >= due) {
            gsi_cfg_due = Some(Instant::now() + GSI_CFG_CHECK);
            if !gsi_game_runs {
                let _ = ensure_gsi_cfgs();
            }
        }
        if !loop_enabled {
            gsi_watch = GsiWatch::default();
            minecraft_log = Default::default();
            if let Some((cancel, h)) = cs2_handle.take() {
                cancel.store(true, Ordering::Release);
                let _ = h.join();
            }
            if let Some((cancel, h)) = lol_handle.take() {
                cancel.store(true, Ordering::Release);
                let _ = h.join();
            }
            cs2_retry_at = None;
            gsi_cfg_checked_for = None;
            gsi_cfg_note = None;
            gsi_active_note = None;
            if let Ok(mut g) = core.lock() {
                g.cs2_gsi_note = None;
            }
            cached_cfg = None;
            cached_active_game = None;
            last_active_gid = None;
            if let Ok(mut eng) = engine.lock() {
                eng.active_session = None;
                eng.allow_standalone_audio = false;
            }
            audio_detector.reset();
            if let Some(feed) = &audio_levels {
                feed.clear();
                audio_last_seq = feed.current_seq();
            }
            if let Some(cues) = &audio_cues {
                cues.clear();
                cue_last_seq = cues.current_seq();
            }
            log_state.clear();
            while rx.try_recv().is_ok() {}
            thread::sleep(Duration::from_millis(200));
            continue;
        }
        let ac_cfg = cached_cfg
            .as_ref()
            .expect("cached_cfg populated when loop_enabled")
            .clone();
        let active_game = cached_active_game.clone();
        let active_gid = active_game.as_deref().and_then(AutoClipConfig::match_game_id);

        if last_active_gid.as_deref() != active_gid {
            if last_active_gid.is_some() {
                if let Ok(mut eng) = engine.lock() {
                    eng.active_session = None;
                }
                audio_detector.reset();
                if let Some(feed) = &audio_levels {
                    feed.clear();
                    audio_last_seq = feed.current_seq();
                }
                if let Some(cues) = &audio_cues {
                    cues.clear();
                    cue_last_seq = cues.current_seq();
                }
            }
            last_active_gid = active_gid.map(str::to_owned);
        }

        let want_cs2 = ac_cfg.cs2_gsi_enabled
            && (ac_cfg.rule_for_game("cs2").enabled || ac_cfg.rule_for_game("dota2").enabled);
        let want_lol = ac_cfg.lol_live_enabled
            && active_gid == Some("lol")
            && ac_cfg.rule_for_game("lol").enabled;

        if want_cs2 {
            let active_gsi = match active_gid {
                Some("cs2") => Some("cs2"),
                Some("dota2") => Some("dota2"),
                _ => None,
            };
            let mut file_is_new = false;
            if gsi_cfg_checked_for != active_gsi {
                gsi_cfg_checked_for = active_gsi;
                gsi_cfg_note = None;
                if let Some(gid) = active_gsi {
                    let (cs2_cfg, dota2_cfg) = ensure_gsi_cfgs();
                    let cfg = if gid == "dota2" { dota2_cfg } else { cs2_cfg };
                    file_is_new = cfg.ok && cfg.changed;
                    if !cfg.ok {
                        let why = cfg.error.unwrap_or_else(|| "GSI not configured".to_owned());
                        rewind::log::warn("auto_clip", &why);
                        gsi_cfg_note = Some(why);
                    }
                }
                gsi_active_note = gsi_cfg_note.clone();
                if let Ok(mut g) = core.lock() {
                    g.cs2_gsi_note = gsi_active_note.clone();
                }
            }
            let health = if cs2_handle.is_some() || active_gsi.is_none() {
                gsi_watch.update(active_gsi, file_is_new, &gsi_packets, auto_clip_now_secs())
            } else {
                None
            };
            match health {
                Some(GsiHealth::Silent) if gsi_cfg_note.is_none() => {
                    let (toast, hint, note) = if active_gsi == Some("dota2") { DOTA2_SILENT } else { CS2_SILENT };
                    rewind::log::warn("auto_clip", "the game runs but sends no game events");
                    show_overlay_toast(toast, Some(hint.to_owned()), DOT_STOPPED);
                    gsi_cfg_note = Some(note.to_owned());
                    gsi_active_note = gsi_cfg_note.clone();
                    if let Ok(mut g) = core.lock() {
                        g.cs2_gsi_note = gsi_active_note.clone();
                    }
                }
                Some(GsiHealth::Working) => {
                    rewind::log::info("auto_clip", "receiving game events");
                    (gsi_cfg_note, gsi_active_note) = (None, None);
                    if let Ok(mut g) = core.lock() {
                        g.cs2_gsi_note = None;
                    }
                }
                _ => {}
            }

            if cs2_handle.is_none() && cs2_retry_at.is_none_or(|t| Instant::now() >= t) {
                let cancel = Arc::new(AtomicBool::new(false));
                    match start_cs2_gsi_listener(43821, tx.clone(), gsi_packets.clone(), cancel.clone()) {
                        Ok(h) => {
                            rewind::log::info("auto_clip", "listening for CS2 and Dota 2 game events");
                            cs2_handle = Some((cancel, h));
                            cs2_retry_at = None;
                            gsi_active_note = gsi_cfg_note.clone();
                            if let Ok(mut g) = core.lock() {
                                g.cs2_gsi_note = gsi_active_note.clone();
                            }
                        }
                        Err(e) => {
                            let note = "CS2 GSI port busy".to_owned();
                            if gsi_active_note.as_deref() != Some(note.as_str()) {
                                rewind::log::warn(
                                    "auto_clip",
                                    &format!("CS2 GSI listener failed: {e}"),
                                );
                            }
                            gsi_active_note = Some(note);
                            if let Ok(mut g) = core.lock() {
                                g.cs2_gsi_note = gsi_active_note.clone();
                            }
                        cs2_retry_at = Some(Instant::now() + Duration::from_secs(10));
                    }
                }
            }
        } else {
            if let Some((cancel, h)) = cs2_handle.take() {
                cancel.store(true, Ordering::Release);
                let _ = h.join();
            }
            cs2_retry_at = None;
            gsi_cfg_checked_for = None;
            gsi_cfg_note = None;
            if gsi_active_note.take().is_some() {
                if let Ok(mut g) = core.lock() {
                    g.cs2_gsi_note = None;
                }
            }
        }

        if want_lol && lol_handle.is_none() {
            let cancel = Arc::new(AtomicBool::new(false));
            let reachable = lol_reachable
                .clone()
                .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
            let h = start_lol_poller(tx.clone(), cancel.clone(), reachable);
            lol_handle = Some((cancel, h));
        } else if !want_lol {
            if let Some((cancel, h)) = lol_handle.take() {
                cancel.store(true, Ordering::Release);
                let _ = h.join();
            }
        }

        if active_gid == Some("minecraft")
            && ac_cfg.rule_for_game("minecraft").enabled
            && last_log_poll.elapsed() >= Duration::from_secs(1)
        {
            last_log_poll = Instant::now();
            for ev in minecraft_log.poll(&mut log_state, auto_clip_now_secs()) {
                let _ = tx.send(ev);
            }
        }

        let kills_from_screen =
            active_gid == Some("valorant") && ac_cfg.screen_kills_on("valorant");
        let use_audio = !kills_from_screen && !ac_cfg.mark_only;
        let want_audio = use_audio && auto_clip_audio_wanted(&ac_cfg, active_game.as_deref());
        if let Ok(mut eng) = engine.lock() {
            eng.allow_standalone_audio = want_audio;
            if ac_cfg.mark_only {
                eng.active_session = None;
            }
        }
        audio_detector.cooldown_secs = ac_cfg.cooldown_secs as f64;
        audio_detector.set_sensitivity(ac_cfg.sensitivity);
        if let Some(feed) = &audio_levels {
            if want_audio {
                let (levels, newest) = feed.drain_since(audio_last_seq);
                audio_last_seq = newest;
                let game_label = active_game.as_deref().unwrap_or("Audio");
                for level in levels {
                    if let Some(ev) =
                        audio_detector.push_rms(level, game_label, auto_clip_now_secs())
                    {
                        let _ = tx.send(ev);
                    }
                }
            } else {
                feed.clear();
                audio_last_seq = feed.current_seq();
            }
        }
        if let Some(cues) = &audio_cues {
            cues.set_sensitivity(ac_cfg.sensitivity);
            if use_audio && auto_clip_cues_wanted(&ac_cfg, active_game.as_deref()) {
                let (count, newest) = cues.drain_since(cue_last_seq);
                cue_last_seq = newest;
                if count > 0 {
                    let game_label = active_game.clone().unwrap_or_else(|| "Audio".to_owned());
                    let now_cue = auto_clip_now_secs();
                    for _ in 0..count {
                        let _ = tx.send(AutoClipEvent {
                            game: game_label.clone(),
                            kind: AutoClipEventKind::AudioKillCue,
                            label: "Kill Sound".to_owned(),
                            confidence: 0.78,
                            timestamp_secs: now_cue,
                        });
                    }
                }
            } else {
                cues.clear();
                cue_last_seq = cues.current_seq();
            }
        }

        while let Ok(ev) = rx.try_recv() {
            let allowed = auto_clip_event_allowed(&ev, &ac_cfg);
            let now_secs = auto_clip_now_secs();
            let ev_label = if ev.label.is_empty() {
                format!("{:?}", ev.kind)
            } else {
                ev.label.clone()
            };
            if allowed && !ac_cfg.mark_only {
                if let Ok(mut eng) = engine.lock() {
                    eng.push_event(
                        ev.clone(),
                        now_secs,
                        ac_cfg.merge_window_secs,
                        ac_cfg.cooldown_secs,
                        post_buffer_secs,
                    );
                }
            }
            if let Ok(mut g) = core.lock() {
                g.kill_marks.note(&ev, qpc_now_100ns());
                g.auto_clip_diagnostics.events_seen += 1;
                if allowed {
                    g.auto_clip_diagnostics.events_allowed += 1;
                    g.auto_clip_diagnostics.last_event_label = Some(ev_label);
                    g.auto_clip_diagnostics.last_event_unix = unix_now_secs();
                } else {
                    g.auto_clip_diagnostics.events_skipped += 1;
                    g.auto_clip_diagnostics.last_skip_reason =
                        Some(format!("{ev_label} ({})", ev.game));
                }
            }
        }

        let now_secs = auto_clip_now_secs();
        let ready = engine.lock().ok().and_then(|mut eng| {
            eng.poll_ready_with_min_kills(
                now_secs,
                ac_cfg.min_kills_to_clip,
                ac_cfg.merge_window_secs,
            )
        });
        if let Some(BurstResult { game, label, .. }) = ready {
            if let Ok(mut g) = core.lock() {
                g.auto_clip_diagnostics.triggers += 1;
            }
            let trigger_at = Instant::now();
            let core_bg = core.clone();
            let engine_bg = engine.clone();
            let label_c = label.clone();
            let game_c = game.clone();
            thread::spawn(move || {
                let mut result = trigger_auto_clip_save(&core_bg, &game_c, &label_c, trigger_at);
                if result
                    .as_ref()
                    .err()
                    .is_some_and(|err| err == "Save already in progress")
                {
                    for _ in 0..20 {
                        if !SAVE_IN_FLIGHT.load(Ordering::Acquire) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                    result = trigger_auto_clip_save(&core_bg, &game_c, &label_c, trigger_at);
                }
                match result {
                    Ok(_) => {
                        let now_saved = auto_clip_now_secs();
                        if let Ok(mut eng) = engine_bg.lock() {
                            eng.mark_saved(now_saved);
                        }
                        if let Ok(mut g) = core_bg.lock() {
                            g.auto_clip_last_trigger = Some((Instant::now(), label_c.clone()));
                            g.auto_clip_last_failure = None;
                            g.auto_clip_diagnostics.saves_ok += 1;
                            g.auto_clip_diagnostics.last_save_error = None;
                        }
                    }
                    Err(err) => {
                        rewind::log::warn(
                            "auto_clip",
                            &format!("auto-clip save skipped ({game_c} - {label_c}): {err}"),
                        );
                        if let Ok(mut g) = core_bg.lock() {
                            g.auto_clip_last_failure = Some((Instant::now(), err.clone()));
                            g.auto_clip_diagnostics.saves_failed += 1;
                            g.auto_clip_diagnostics.last_save_error = Some(err.clone());
                            g.push_event(format!("Auto-clip skipped ({label_c}): {err}"));
                        }
                    }
                }
            });
        }

        thread::sleep(Duration::from_millis(100));
    }

    if let Some((cancel, h)) = cs2_handle.take() {
        cancel.store(true, Ordering::Release);
        let _ = h.join();
    }
    if let Some((cancel, h)) = lol_handle.take() {
        cancel.store(true, Ordering::Release);
        let _ = h.join();
    }
}

static SESSION_LOCKED: AtomicBool = AtomicBool::new(false);
fn begin_toggle(busy: &AtomicBool) -> bool {
    !busy.swap(true, Ordering::AcqRel)
}

#[test]
fn hotkey_pause_expires_and_launch_is_exclusive() {
    let busy = AtomicBool::new(false);
    assert!(begin_toggle(&busy));
    assert!(!begin_toggle(&busy));
    let end = AtomicU64::new(0);
    assert!(controller_enabled(&end, 0, false, false));
    assert!(!controller_enabled(&end, 1, true, false));
    assert!(!controller_enabled(&end, 401, true, false));
    assert!(!controller_enabled(&end, 2400, false, false));
    assert!(controller_enabled(&end, 2401, false, false));
    assert!(!controller_enabled(&end, 2402, false, true));
}

fn controller_enabled(deadline: &AtomicU64, now: u64, pause: bool, locked: bool) -> bool {
    if pause {
        deadline.store(now + 2000, Ordering::Release);
    }
    !locked && now >= deadline.load(Ordering::Acquire)
}

fn bind_controller(cfg: &AppConfig) {
    use rewind::controller_hotkeys::{buttons, style, Action, Engine};
    use rewind::overlay::controller::{listen_for_hotkeys, ControllerKind, ControllerState};
    let bindings = cfg.controller_hotkeys;
    let labels = cfg.keystrokes.controller_labels;
    let snip = cfg.snip_enabled;
    let talk = cfg.mic_input_mode == MicInputMode::PushToTalk;
    if bindings.empty() {
        listen_for_hotkeys(None);
        return;
    }
    let mut engine = Engine::default();
    let mut previous = 0;
    static PAUSED_UNTIL: AtomicU64 = AtomicU64::new(0);
    let start = HOTKEY_EPOCH.get_or_init(Instant::now);
    listen_for_hotkeys(Some(Box::new(move |sample: Option<ControllerState>| {
        let now = start.elapsed().as_millis() as u64;
        let active = controller_enabled(
            &PAUSED_UNTIL,
            now,
            rewind::win_ffi::hotkey_event(true, false),
            SESSION_LOCKED.load(Ordering::Acquire),
        );
        let down = sample
            .filter(|_| active)
            .map(|s| buttons(s.buttons, s.lt, s.rt, previous));
        previous = down.unwrap_or_default();
        let actions = engine.step(&bindings, down, now);
        PUSH_TO_TALK.controller(talk && engine.talking);
        for action in actions {
            let id = match action {
                Action::ToggleApp => HK_ID_APP,
                Action::SaveClip => HK_ID_SAVE,
                Action::SaveClipSecondary => HK_ID_SAVE_SECONDARY,
                Action::ToggleRecording => HK_ID_TOGGLE_RECORDING,
                Action::ToggleReplay => HK_ID_TOGGLE_REPLAY,
                Action::ToggleMic => HK_ID_MIC,
                Action::Snip if snip => HK_ID_SNIP,
                _ => continue,
            };
            let Some(pad) = sample else { continue };
            let (ps, ps4) = style(labels, pad.kind == ControllerKind::PlayStation, pad.is_ps4);
            let label = bindings.get(action).label(ps, ps4);
            if !cfg!(test) {
                thread::spawn(move || dispatch_bound_action(id, Some(label)));
            }
        }
    })));
}

fn ui_window() -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let hwnd = unsafe { FindWindowW(None, windows::core::w!("Rewind")).ok()? };
    rewind::win_ffi::is_hwnd_process_exe(hwnd, "rewind.exe").then_some(hwnd)
}

fn toggle_ui() {
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
        IsWindow, SetForegroundWindow, ShowWindow, ASFW_ANY, SW_RESTORE, SW_SHOW,
    };
    static PREVIOUS: AtomicIsize = AtomicIsize::new(0);
    static TOGGLING_UI: AtomicBool = AtomicBool::new(false);
    if !begin_toggle(&TOGGLING_UI) {
        return;
    }
    let foreground = unsafe { GetForegroundWindow() };
    let existing = ui_window();
    let closing = existing == Some(foreground) && !unsafe { IsIconic(foreground) }.as_bool();
    if !closing {
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            if let Some(hwnd) = existing {
                let _ = ShowWindow(
                    hwnd,
                    if IsIconic(hwnd).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_SHOW
                    },
                );
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
    let fg_raw = foreground.0 as isize;
    let ex_raw = existing.map(|h| h.0 as isize).unwrap_or(0);
    thread::spawn(move || {
        let foreground = HWND(fg_raw as *mut _);
        let mut window = if ex_raw != 0 {
            Some(HWND(ex_raw as *mut _))
        } else {
            ui_window()
        };
        if closing {
            rewind::win_ffi::hotkey_event(false, true);
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                if !unsafe { IsWindow(foreground) }.as_bool() {
                    let old = HWND(PREVIOUS.swap(0, Ordering::AcqRel) as *mut _);
                    if !old.0.is_null() && unsafe { IsWindow(old) }.as_bool() {
                        unsafe {
                            let mut old_pid = 0u32;
                            let _ = GetWindowThreadProcessId(old, Some(&mut old_pid));
                            if old_pid != 0 {
                                let _ = AllowSetForegroundWindow(old_pid);
                            }
                            let _ = SetForegroundWindow(old);
                        }
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
        } else {
            PREVIOUS.store(foreground.0 as isize, Ordering::Release);
            if window.is_none() {
                if !rewind::win_ffi::is_ui_instance_alive() {
                    let _ = spawn_ui_host();
                }
                let deadline = Instant::now() + Duration::from_secs(5);
                while Instant::now() < deadline {
                    window = ui_window();
                    if window.is_some() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            }
            if let Some(hwnd) = window {
                if rewind::win_ffi::activate_window(hwnd) == rewind::win_ffi::ActivateResult::TimedOut
                {
                    show_overlay_toast("Rewind is open", None, DOT_SAVED);
                }
            }
        }
        TOGGLING_UI.store(false, Ordering::Release);
    });
}

fn open_ui_window() {
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, IsIconic, SetForegroundWindow, ShowWindow, ASFW_ANY, SW_RESTORE,
        SW_SHOW,
    };
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    if let Some(hwnd) = ui_window() {
        unsafe {
            let _ = ShowWindow(
                hwnd,
                if IsIconic(hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            let _ = SetForegroundWindow(hwnd);
        }
        if !rewind::win_ffi::window_has_focus(hwnd) {
            let raw = hwnd.0 as isize;
            thread::spawn(move || {
                let _ = rewind::win_ffi::activate_window(HWND(raw as *mut _));
            });
        }
        return;
    }
    let _ = spawn_ui_host();
    thread::spawn(|| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(hwnd) = ui_window() {
                let _ = rewind::win_ffi::activate_window(hwnd);
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
    });
}

fn spawn_ui_host() -> Option<u32> {
    if let Ok(cur) = std::env::current_exe() {
        let ui_exe = cur.with_file_name("rewind.exe");
        if ui_exe.exists() {
            if let Ok(pid) = rewind::win_ffi::spawn_rewind_program(&ui_exe) {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
                }
                return Some(pid);
            }
        }
    }
    None
}

fn run_screen_detect_loop(core: Arc<Mutex<DaemonCore>>, stop: Arc<AtomicBool>) {
    let Some(crops) = core.lock().ok().map(|g| g.screen_crops.clone()) else {
        return;
    };
    let now_secs = || rewind::win_ffi::qpc_now_100ns() as f64 / 10_000_000.0;
    let (saved_tx, saved_rx) = std::sync::mpsc::channel::<(u64, bool)>();
    let mut live = ValorantLive::new();
    let mut game_hwnd: Option<isize> = None;

    while !stop.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(100));
        let Some((enabled, hwnd)) = core.lock().ok().map(|g| {
            let in_valorant = g
                .active_game
                .as_deref()
                .and_then(AutoClipConfig::match_game_id)
                == Some("valorant");
            (
                watching_for_kills(&g) && g.config.auto_clip.screen_kills_on("valorant"),
                g.active_hwnd.filter(|_| in_valorant),
            )
        }) else {
            continue;
        };
        if !enabled {
            crops.set_wanted(false);
            if game_hwnd.take().is_some() {
                live = ValorantLive::new();
            }
            while crops.pop().is_some() {}
            continue;
        }

        if let Some(h) = hwnd.filter(|&h| is_window_alive(h)) {
            game_hwnd = Some(h);
        }
        crops.set_wanted(game_hwnd.is_some_and(is_window_foreground));

        let mut actions = Vec::new();
        while let Some(crop) = crops.pop() {
            actions.extend(live.on_crop(&crop));
        }
        while let Ok((request_id, saved)) = saved_rx.try_recv() {
            for given_up in live.on_save_result(request_id, saved, now_secs()) {
                if let RoundAction::Warning(message) = given_up {
                    record_save_error(&core, "Auto Clip", &message);
                }
            }
        }
        actions.extend(live.tick(now_secs()));
        if game_hwnd.is_some_and(|h| !is_window_alive(h)) {
            game_hwnd = None;
            actions.extend(live.on_game_closed(now_secs()));
        }
        for action in actions {
            run_round_action(&core, action, &saved_tx);
        }
    }

    crops.set_wanted(false);
    for action in live.on_game_closed(now_secs()) {
        run_round_action(&core, action, &saved_tx);
    }
}

fn run_round_action(
    core: &Arc<Mutex<DaemonCore>>,
    action: RoundAction,
    saved_tx: &std::sync::mpsc::Sender<(u64, bool)>,
) {
    match action {
        RoundAction::KillRecorded { time_secs, round_kills, game_kills, .. } => {
            rewind::log::info(
                "screen_detect",
                &format!("kill seen: {round_kills} this round, {game_kills} this game"),
            );
            if let Ok(mut g) = core.lock() {
                g.kill_marks.add(
                    (time_secs * 10_000_000.0) as i64,
                    clip_label(round_kills, SaveReason::RoundEnd),
                );
                g.auto_clip_diagnostics.events_seen += 1;
                g.auto_clip_diagnostics.events_allowed += 1;
                g.auto_clip_diagnostics.last_event_label = Some("Kill (Screen)".to_owned());
                g.auto_clip_diagnostics.last_event_unix = unix_now_secs();
            }
        }
        RoundAction::RoundEnded { kills, .. } => {
            rewind::log::info("screen_detect", &format!("round ended with {kills} kill(s)"));
        }
        RoundAction::Warning(message) => rewind::log::warn("screen_detect", &message),
        RoundAction::SaveClip {
            request_id,
            clip_start_secs,
            clip_end_secs,
            round_kills,
            reason,
            ..
        } => {
            if core.lock().is_ok_and(|g| g.config.auto_clip.mark_only) {
                let _ = saved_tx.send((request_id, true));
                return;
            }
            let core_bg = core.clone();
            let saved_tx = saved_tx.clone();
            let handle = thread::spawn(move || {
                let result = save_round_clip(
                    &core_bg,
                    clip_start_secs,
                    clip_end_secs,
                    round_kills,
                    reason,
                );
                rewind::win_ffi::trim_working_set();
                if let Err(err) = &result {
                    rewind::log::warn("screen_detect", &format!("round clip not saved: {err}"));
                }
                if let Ok(mut g) = core_bg.lock() {
                    let stats = &mut g.auto_clip_diagnostics;
                    stats.triggers += 1;
                    match &result {
                        Ok(()) => stats.saves_ok += 1,
                        Err(_) => stats.saves_failed += 1,
                    }
                    stats.last_save_error = result.as_ref().err().cloned();
                }
                let _ = saved_tx.send((request_id, result.is_ok()));
            });
            if let Ok(mut g) = core.lock() {
                g.pending_finalizers.retain(|h| !h.is_finished());
                g.pending_finalizers.push(handle);
            }
        }
    }
}

fn save_round_clip(
    core: &Arc<Mutex<DaemonCore>>,
    start_secs: f64,
    end_secs: f64,
    round_kills: u32,
    reason: SaveReason,
) -> Result<(), String> {
    const GAME: &str = "Valorant";
    let (packet_sink, cfg, (w, h), pipeline_codec) = {
        let g = core.lock().map_err(|_| "Mutex poisoned".to_owned())?;
        (
            g.packet_sink.clone(),
            g.config.clone(),
            g.capture_dims,
            g.capture_codec,
        )
    };
    let ticks = |secs: f64| (secs * 10_000_000.0) as i64;
    let keep_from = ticks(start_secs + LEAD_SECS - KILL_LEAD_MIN_SECS);
    let (packets, mark) = {
        let mut sink = packet_sink
            .lock()
            .map_err(|_| "Packet sink lock poisoned".to_owned())?;
        let packets =
            sink.ring_buffer
                .snapshot_range(ticks(start_secs), ticks(end_secs), keep_from);
        if !has_video_idr(&packets) {
            return Err("The replay buffer has no video of this round".to_owned());
        }
        let mark = ClippedMark::set(&mut sink.ring_buffer, &packets, cfg.allow_overlapping_clips);
        (packets, mark)
    };

    let label = clip_label(round_kills, reason);
    let label = label.as_str();
    let title = format!("{GAME} • {label}");
    let now = unix_now_secs();
    let game_dir = PathBuf::from(&cfg.clips_folder).join(GAME);
    let (out_path, ..) = unique_clip_path(&game_dir, GAME, cfg.container.ext(), now);
    finalize_packets_to_library_fast(
        core,
        &packets,
        &out_path,
        &title,
        GAME,
        w,
        h,
        cfg.effective_fps(),
        mux_codec(pipeline_codec, cfg.codec),
        cfg.container,
        cfg.separate_audio_tracks,
        &cfg.custom_audio_track_names(),
        now,
        true,
        Some(label),
    )
    .inspect_err(|_| mark.undo(&packet_sink))?;

    if let Ok(mut g) = core.lock() {
        g.clip_flash_counter += 1;
        g.push_event(format!("Saved clip: {title}"));
        g.auto_clip_last_trigger = Some((Instant::now(), label.to_owned()));
    }
    rewind::win_ffi::signal_clip_updated_event();
    Ok(())
}

const KILL_LEAD_MIN_SECS: f64 = 3.0;
const CLIP_KEEP_SECS: u32 = 15;

#[derive(Clone, Copy)]
struct ClippedMark {
    until_100ns: i64,
    previous_100ns: i64,
}

impl ClippedMark {
    fn set(buffer: &mut CompressedRingBuffer, packets: &[EncodedPacket], overlap: bool) -> Self {
        let previous_100ns = buffer.fresh_from();
        if overlap {
            return Self { until_100ns: previous_100ns, previous_100ns };
        }
        let until_100ns = packets
            .iter()
            .filter(|p| p.track == PacketTrack::Video)
            .map(|p| p.pts_100ns.saturating_add(1))
            .max()
            .unwrap_or(previous_100ns)
            .max(previous_100ns);
        buffer.set_fresh_from(until_100ns);
        Self {
            until_100ns,
            previous_100ns,
        }
    }

    fn undo(self, packet_sink: &Mutex<PacketSink>) {
        if let Ok(mut sink) = packet_sink.lock() {
            if sink.ring_buffer.fresh_from() == self.until_100ns {
                sink.ring_buffer.set_fresh_from(self.previous_100ns);
            }
        }
    }
}

static SAVE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static NON_MANUAL_COOLDOWN_EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_NON_MANUAL_TRIGGER_MS: AtomicU64 = AtomicU64::new(0);
const NON_MANUAL_COOLDOWN_MS: u64 = 1_750;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipTriggerSource {
    Hotkey,
    SecondaryHotkey,
    Controller,
    ControllerSecondary,
    VoiceTrigger,
    AutoClip,
    ManualUi,
    Ipc,
}

impl ClipTriggerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hotkey => "Hotkey",
            Self::Controller => "Controller",
            Self::ControllerSecondary => "ControllerSecondary",
            Self::SecondaryHotkey => "SecondaryHotkey",
            Self::VoiceTrigger => "VoiceTrigger",
            Self::AutoClip => "AutoClip",
            Self::ManualUi => "ManualUi",
            Self::Ipc => "Ipc",
        }
    }

    pub fn is_manual(self) -> bool {
        matches!(self, Self::ManualUi | Self::Ipc)
    }
}

fn check_trigger_source_allowed(
    source: ClipTriggerSource,
    cfg: &AppConfig,
    has_capture_source: bool,
) -> Result<(), String> {
    if !cfg.replay_on {
        return Err("Replay is Off — turn Replay On to save clips.".to_owned());
    }
    if !has_capture_source {
        return Err("No capture source active — launch a game or select Desktop.".to_owned());
    }
    match source {
        ClipTriggerSource::Hotkey => {
            if rewind::win_ffi::parse_hotkey_combo(&cfg.hotkey_save_clip).is_none() {
                return Err("Save-clip hotkey is unbound".to_owned());
            }
        }
        ClipTriggerSource::SecondaryHotkey => {
            if cfg.secondary_save_hotkey().is_none() {
                return Err("Second save-clip hotkey is unbound".to_owned());
            }
        }
        ClipTriggerSource::VoiceTrigger => {
            if !cfg.voice_clip_enabled {
                return Err("Voice trigger is disabled".to_owned());
            }
        }
        ClipTriggerSource::AutoClip => {
            if !cfg.auto_clip.enabled {
                return Err("Auto-Clip is disabled".to_owned());
            }
            if cfg.auto_clip.mark_only {
                return Err("Auto-Clip only marks kills".to_owned());
            }
        }
        ClipTriggerSource::Controller | ClipTriggerSource::ControllerSecondary => {
            use rewind::controller_hotkeys::Action;
            let act = if source == ClipTriggerSource::Controller { Action::SaveClip } else { Action::SaveClipSecondary };
            if cfg.controller_hotkeys.get(act).mask() == 0 {return Err("Controller hotkey is unbound".into())}
        }
        ClipTriggerSource::ManualUi | ClipTriggerSource::Ipc => {}
    }
    Ok(())
}

fn check_and_update_non_manual_cooldown(
    source: ClipTriggerSource,
    now_ms: u64,
    last_non_manual_ms: &AtomicU64,
    cooldown_ms: u64,
) -> Result<(), String> {
    if source.is_manual() {
        return Ok(());
    }
    let prev = last_non_manual_ms.load(Ordering::Acquire);
    if prev != 0 && now_ms.saturating_sub(prev) < cooldown_ms {
        let rem = cooldown_ms.saturating_sub(now_ms.saturating_sub(prev));
        return Err(format!("Trigger cooldown active ({rem}ms remaining)"));
    }
    last_non_manual_ms
        .compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Acquire)
        .map(|_| ())
        .map_err(|_| "Concurrent trigger cooldown".to_owned())
}

fn non_manual_now_ms() -> u64 {
    let epoch = NON_MANUAL_COOLDOWN_EPOCH.get_or_init(Instant::now);
    epoch.elapsed().as_millis() as u64 + 1
}

struct SaveInFlightGuard;
impl Drop for SaveInFlightGuard {
    fn drop(&mut self) {
        SAVE_IN_FLIGHT.store(false, Ordering::Release);
    }
}

fn show_tray_error_balloon(title: &str, body: &str) {
    let hwnd_val = TRAY_HWND.load(Ordering::Acquire);
    if hwnd_val == 0 {
        return;
    }
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(hwnd_val as *mut _),
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_ERROR,
        ..Default::default()
    };
    let (title, body) = (native(title), native_message(body));
    for (i, ch) in title.encode_utf16().take(63).enumerate() {
        nid.szInfoTitle[i] = ch;
    }
    for (i, ch) in body.encode_utf16().take(255).enumerate() {
        nid.szInfo[i] = ch;
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn record_save_error(core: &Arc<Mutex<DaemonCore>>, context: &str, err: &str) {
    let msg = format!("{context}: {err}");
    rewind::log::warn("daemon", &msg);
    if let Ok(mut g) = core.lock() {
        g.push_event(&msg);
    }
    show_tray_error_balloon("Rewind Clip Save Failed", err);
}

fn trigger_auto_clip_save(
    core: &Arc<Mutex<DaemonCore>>,
    game: &str,
    label: &str,
    trigger_at: Instant,
) -> Result<String, String> {
    {
        let guard = core.lock().map_err(|_| "Mutex poisoned".to_owned())?;
        let has_capture_source =
            guard.active_game.is_some() || guard.manual_source.as_deref() == Some("Desktop");
        check_trigger_source_allowed(
            ClipTriggerSource::AutoClip,
            &guard.config,
            has_capture_source,
        )?;
    }
    if SAVE_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("Save already in progress".to_owned());
    }
    let _save_guard = SaveInFlightGuard;
    rewind::log::info(
        "clip_trigger",
        &format!(
            "trigger source={} reason=\"{game} • {label}\"",
            ClipTriggerSource::AutoClip.as_str()
        ),
    );
    save_clip_immediate_with_meta(
        core,
        false,
        true,
        Some(label),
        ClipTriggerSource::AutoClip,
        Some(label),
        trigger_at,
    )
}

fn trigger_save_clip_with_source(
    core: &Arc<Mutex<DaemonCore>>,
    source: ClipTriggerSource,
    reason: Option<String>,
    trigger_at: Instant,
) -> Result<String, String> {
    let (post_secs, has_idr, game_label) = {
        let guard = core.lock().map_err(|_| "Mutex poisoned".to_owned())?;
        let has_capture_source =
            guard.active_game.is_some() || guard.manual_source.as_deref() == Some("Desktop");
        check_trigger_source_allowed(source, &guard.config, has_capture_source)?;
        let post_secs = guard.config.clip_post_buffer_secs.min(15);
        let has_idr = if post_secs > 0 {
            guard
                .packet_sink
                .lock()
                .map(|s| s.ring_buffer.has_video_idr())
                .unwrap_or(false)
        } else {
            false
        };
        let game_label = guard
            .active_game
            .clone()
            .or_else(|| guard.manual_source.clone())
            .unwrap_or_else(|| "Desktop".to_owned());
        (post_secs, has_idr, game_label)
    };

    if SAVE_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("Save already in progress".to_owned());
    }
    let save_guard = SaveInFlightGuard;

    check_and_update_non_manual_cooldown(
        source,
        non_manual_now_ms(),
        &LAST_NON_MANUAL_TRIGGER_MS,
        NON_MANUAL_COOLDOWN_MS,
    )?;

    if post_secs > 0 {
        if let Ok(mut guard) = core.lock() {
            guard.push_event(format!("Capturing {post_secs}s post-clip..."));
        }
    }
    rewind::log::info(
        "clip_trigger",
        &format!(
            "trigger source={} reason={:?}",
            source.as_str(),
            reason.as_deref().unwrap_or("")
        ),
    );

    if post_secs > 0 {
        if has_idr {
            show_overlay_toast(
                &native("Capturing {}s post-clip...").replace("{}", &post_secs.to_string()),
                Some(game_label),
                DOT_RECORDING,
            );
        }
        let core_bg = core.clone();
        let reason_c = reason.clone();
        thread::spawn(move || {
            let _guard = save_guard;
            thread::sleep(Duration::from_secs(post_secs as u64));
            if let Err(err) = save_clip_immediate_with_meta(
                &core_bg,
                true,
                false,
                None,
                source,
                reason_c.as_deref(),
                trigger_at,
            ) {
                record_save_error(&core_bg, "Save failed", &err);
            }
        });
        return Ok(format!("Capturing {post_secs}s post-clip..."));
    }

    let res = {
        let _guard = save_guard;
        save_clip_immediate_with_meta(
            core,
            true,
            false,
            None,
            source,
            reason.as_deref(),
            trigger_at,
        )
    };
    res
}

fn save_clip_immediate_with_meta(
    core: &Arc<Mutex<DaemonCore>>,
    play_feedback: bool,
    auto_clip: bool,
    event_label: Option<&str>,
    source: ClipTriggerSource,
    reason: Option<&str>,
    trigger_at: Instant,
) -> Result<String, String> {
    let (packet_sink, cfg, hw, game_name, capture_dims, pipeline_codec) = {
        let guard = core.lock().map_err(|_| "Mutex poisoned".to_owned())?;
        let has_capture_source =
            guard.active_game.is_some() || guard.manual_source.as_deref() == Some("Desktop");
        check_trigger_source_allowed(source, &guard.config, has_capture_source)?;
        let game = guard
            .active_game
            .clone()
            .or_else(|| guard.last_detected_game.clone())
            .or_else(|| guard.manual_source.clone())
            .unwrap_or_else(|| "Desktop".to_owned());
        (
            guard.packet_sink.clone(),
            guard.config.clone(),
            guard.hardware.clone(),
            game,
            guard.capture_dims,
            guard.capture_codec,
        )
    };

    let secondary = matches!(source, ClipTriggerSource::SecondaryHotkey | ClipTriggerSource::ControllerSecondary);
    let window_secs = cfg.replay_window_secs(secondary);
    let (packets, instant_idr_ok, mark) = {
        let mut sink = packet_sink
            .lock()
            .map_err(|_| "Packet sink lock poisoned".to_owned())?;
        let packets = sink
            .ring_buffer
            .snapshot_from_nearest_idr(window_secs, CLIP_KEEP_SECS);
        let idr_ok = has_video_idr(&packets);
        let mark = idr_ok.then(|| ClippedMark::set(&mut sink.ring_buffer, &packets, cfg.allow_overlapping_clips));
        (packets, idr_ok, mark)
    };
    let snapshot_ms = trigger_at.elapsed().as_secs_f64() * 1000.0;
    if instant_idr_ok {
        let pts_min = packets.iter().map(|p| p.pts_100ns).min();
        let pts_max = packets.iter().map(|p| p.pts_100ns).max();
        if let (Some(lo), Some(hi)) = (pts_min, pts_max) {
            let span_secs = hi.saturating_sub(lo) as f64 / 10_000_000.0;
            if span_secs + 1.0 < window_secs as f64 {
                rewind::log::warn(
                    "auto_clip",
                    &format!(
                        "clip window shorter than requested: {:.1}s of {}s ({game_name} - {})",
                        span_secs,
                        window_secs,
                        reason.unwrap_or("")
                    ),
                );
            }
        }
    }

    let mut immediate_feedback_ms: Option<f64> = None;
    if instant_idr_ok && play_feedback {
        play_cfg_sound(&cfg, SoundCueKind::Clip);
        if cfg.ui_theme == rewind::config::UiTheme::Medal {
            let dur = packets
                .iter()
                .map(|p| p.pts_100ns)
                .max()
                .zip(packets.iter().map(|p| p.pts_100ns).min())
                .map(|(hi, lo)| ((hi - lo).max(0) as f64 / 10_000_000.0).round() as u64)
                .filter(|&d| d > 0)
                .unwrap_or_else(|| cfg.clip_secs(secondary) as u64);
            show_overlay_toast(&format_medal_saved_title(dur), None, DOT_SAVED);
        } else {
            show_overlay_toast("Clip Saved", Some(game_name.clone()), DOT_SAVED);
        }
        immediate_feedback_ms = Some(trigger_at.elapsed().as_secs_f64() * 1000.0);
    }

    let core_bg = core.clone();
    let event_label_owned = event_label.map(str::to_owned);
    let reason_owned = reason.unwrap_or("").to_owned();

    let handle = thread::spawn(move || {
        let packets = if instant_idr_ok {
            packets
        } else {
            let mut waited_packets = packets;
            if cfg.replay_on && !has_video_idr(&waited_packets) {
                for _ in 0..25 {
                    thread::sleep(Duration::from_millis(35));
                    if let Ok(sink) = packet_sink.lock() {
                        waited_packets = sink
                            .ring_buffer
                            .snapshot_from_nearest_idr(window_secs, CLIP_KEEP_SECS);
                        if has_video_idr(&waited_packets) {
                            break;
                        }
                    }
                }
            }
            waited_packets
        };

        let mut fallback_dims: Option<(u32, u32)> = None;
        let mut fallback_codec: Option<VideoCodec> = None;
        let packets = if !has_video_idr(&packets) {
            let active_hwnd = core_bg.lock().ok().and_then(|g| {
                if g.manual_source.as_deref() == Some("Desktop") {
                    None
                } else {
                    g.active_hwnd
                }
            });
            let Some(mut temp_pipe) = GpuCapturePipeline::open_with_target(&cfg, &hw, active_hwnd) else {
                record_save_error(
                    &core_bg,
                    "Clip save failed",
                    "Unable to open D3D11/DXGI capture pipeline",
                );
                return;
            };
            if !temp_pipe.has_hardware_encoder() {
                record_save_error(
                    &core_bg,
                    "Clip save failed",
                    &format!(
                        "No hardware video encoder available for {} on {}",
                        cfg.codec.short_name(),
                        hw.gpu_name
                    ),
                );
                return;
            }
            fallback_dims = Some((temp_pipe.width, temp_pipe.height));
            fallback_codec = Some(temp_pipe.active_codec);
            let mut temp_ga = WasapiTrackStream::open_loopback(&cfg.game_audio_device);
            let mut temp_ma = WasapiTrackStream::open_microphone(&cfg.mic_device);
            let mut live_pkts = Vec::new();
            for _ in 0..45 {
                live_pkts.extend(temp_pipe.capture_and_encode_frame());
                if let Some(ga) = &mut temp_ga {
                    live_pkts.extend(ga.drain_packets(cfg.game_audio_volume, false));
                }
                if let Some(ma) = &mut temp_ma {
                    let volume = PUSH_TO_TALK.mic_volume(&cfg, qpc_now_100ns());
                    live_pkts.extend(ma.drain_packets(volume, !cfg.mic_enabled));
                }
                thread::sleep(Duration::from_millis(25));
            }
            if !has_video_idr(&live_pkts) {
                record_save_error(
                    &core_bg,
                    "Clip save failed",
                    "No game/desktop keyframe captured yet. Turn Replay On while a game or display is active.",
                );
                return;
            }
            live_pkts
        } else {
            packets
        };

        let now = unix_now_secs();
        let safe_game = rewind::library::sanitize_filename(&game_name);
        let game_dir = PathBuf::from(&cfg.clips_folder).join(&safe_game);
        let (out_path, ms, seq) =
            unique_clip_path(&game_dir, &safe_game, cfg.container.ext(), now);
        let est_bytes: u64 = packets.iter().map(|p| p.data.len() as u64).sum();
        if let Err(e) = check_free_space_for_save(Path::new(&cfg.clips_folder), est_bytes) {
            if let Some(mark) = mark {
                mark.undo(&packet_sink);
            }
            record_save_error(&core_bg, "Clip save failed", &e);
            return;
        }
        let cfg_dims = cfg.resolution.dimensions().unwrap_or((1920, 1080));
        let (w, h) = if let Some((fw, fh)) = fallback_dims.filter(|&(w, h)| w >= 2 && h >= 2) {
            (fw, fh)
        } else if capture_dims.0 >= 2 && capture_dims.1 >= 2 {
            capture_dims
        } else {
            cfg_dims
        };
        let fps = cfg.effective_fps();
        let codec = mux_codec(fallback_codec.or(pipeline_codec), cfg.codec);
        let container = cfg.container;
        let sep_audio = cfg.separate_audio_tracks;
        let title = if auto_clip {
            match event_label_owned.as_deref().filter(|l| !l.is_empty()) {
                Some(label) => format!("{game_name} • {label}"),
                None => format!("{game_name} Clip {now}_{ms:03}_{seq}"),
            }
        } else {
            format!("{game_name} Clip {now}_{ms:03}_{seq}")
        };

        let vid_cnt = packets.iter().filter(|p| p.track == PacketTrack::Video).count();
        let game_aud_cnt = packets
            .iter()
            .filter(|p| p.track == PacketTrack::GameAudio)
            .count();
        let mic_aud_cnt = packets
            .iter()
            .filter(|p| p.track == PacketTrack::MicAudio)
            .count();
        rewind::audio::log_audio_diag(&format!(
            "save_clip source={} game=\"{game_name}\" dev=\"{}\" vol={} sep_tracks={} ext={} pkts(vid={vid_cnt}, game_aud={game_aud_cnt}, mic_aud={mic_aud_cnt})",
            source.as_str(),
            cfg.game_audio_device,
            cfg.game_audio_volume,
            sep_audio,
            cfg.container.ext()
        ));

        let clip_dur_secs = packets
            .iter()
            .map(|p| p.pts_100ns)
            .max()
            .zip(packets.iter().map(|p| p.pts_100ns).min())
            .map(|(hi, lo)| ((hi - lo).max(0) as f64 / 10_000_000.0).round() as u64)
            .unwrap_or(0);
        let res = finalize_packets_to_library_fast(
            &core_bg,
            &packets,
            &out_path,
            &title,
            &game_name,
            w,
            h,
            fps,
            codec,
            container,
            sep_audio,
            &cfg.custom_audio_track_names(),
            now,
            auto_clip,
            event_label_owned.as_deref(),
        );
        let file_saved_ms = trigger_at.elapsed().as_secs_f64() * 1000.0;
        let chime = should_play_save_chime(play_feedback, &res);
        drop(packets);
        rewind::win_ffi::trim_working_set();
        match res {
            Ok(()) => {
                if !instant_idr_ok && play_feedback {
                    let mut is_medal = false;
                    let mut cfg_secs = 30_u64;
                    if let Ok(g) = core_bg.lock() {
                        is_medal = g.config.ui_theme == rewind::config::UiTheme::Medal;
                        cfg_secs = g.config.clip_secs(secondary) as u64;
                        if chime {
                            play_cfg_sound(&g.config, SoundCueKind::Clip);
                        }
                    }
                    if is_medal {
                        let dur = if clip_dur_secs > 0 { clip_dur_secs } else { cfg_secs };
                        show_overlay_toast(&format_medal_saved_title(dur), None, DOT_SAVED);
                    } else {
                        let size_mb = std::fs::metadata(&out_path)
                            .map(|m| m.len() as f64 / (1024.0 * 1024.0))
                            .unwrap_or(0.0);
                        let sub = if clip_dur_secs > 0 && size_mb > 0.0 {
                            clip_saved_details(clip_dur_secs, size_mb)
                        } else {
                            game_name.clone()
                        };
                        show_overlay_toast("Clip Saved", Some(sub), DOT_SAVED);
                    }
                }
                let feedback_ms = immediate_feedback_ms
                    .unwrap_or_else(|| trigger_at.elapsed().as_secs_f64() * 1000.0);
                if let Ok(mut g) = core_bg.lock() {
                    if chime {
                        g.clip_flash_counter += 1;
                    }
                    g.push_event(format!("Saved clip: {title}"));
                }
                rewind::win_ffi::signal_clip_updated_event();
                let ui_visible_ms = trigger_at.elapsed().as_secs_f64() * 1000.0;
                rewind::log::info(
                    "clip_latency",
                    &format!(
                        "source={} reason={:?} feedback_ms={feedback_ms:.2} snapshot_ms={snapshot_ms:.2} file_saved_ms={file_saved_ms:.2} ui_visible_ms={ui_visible_ms:.2}",
                        source.as_str(),
                        reason_owned
                    ),
                );
            }
            Err(e) => {
                if let Some(mark) = mark {
                    mark.undo(&packet_sink);
                }
                record_save_error(&core_bg, "Clip save failed", &e);
            }
        }
    });
    if let Ok(mut g) = core.lock() {
        g.pending_finalizers.retain(|h| !h.is_finished());
        g.pending_finalizers.push(handle);
    }

    Ok("Saving clip...".to_owned())
}

fn unique_clip_path(dir: &Path, safe_game: &str, ext: &str, now: i64) -> (PathBuf, u32, u64) {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_millis())
        .unwrap_or(0);
    let seq = SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = format!("{safe_game}_{now}_{ms:03}_{seq}.{ext}");
    (dir.join(file_name), ms, seq)
}

const SAVE_RESERVE_BYTES: u64 = 500 * 1024 * 1024;

fn check_free_space_for_save(folder: &Path, required_bytes: u64) -> Result<(), String> {
    let check_dir = if folder.exists() {
        folder
    } else {
        folder.parent().unwrap_or(folder)
    };
    if let Some(avail) = rewind::library::free_disk_space_bytes(check_dir) {
        let needed = required_bytes.saturating_add(SAVE_RESERVE_BYTES);
        if avail < needed {
            return Err(format!(
                "Low disk space: {} MB free, need {} MB (incl. 500 MB reserve)",
                avail / (1024 * 1024),
                needed / (1024 * 1024)
            ));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn finalize_packets_to_library_fast(
    core_bg: &Arc<Mutex<DaemonCore>>,
    packets: &[rewind::ring_buffer::EncodedPacket],
    out_path: &Path,
    title: &str,
    game_name: &str,
    w: u32,
    h: u32,
    fps: u32,
    codec: VideoCodec,
    container: rewind::config::ContainerFormat,
    sep_audio: bool,
    custom_track_names: &[String],
    now: i64,
    auto_clip: bool,
    event_label: Option<&str>,
) -> Result<(), String> {
    finalize_packets_to_library_inner(
        core_bg,
        packets,
        out_path,
        title,
        game_name,
        w,
        h,
        fps,
        codec,
        container,
        sep_audio,
        custom_track_names,
        now,
        auto_clip,
        event_label,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_packets_to_library(
    core_bg: &Arc<Mutex<DaemonCore>>,
    packets: &[rewind::ring_buffer::EncodedPacket],
    out_path: &Path,
    title: &str,
    game_name: &str,
    w: u32,
    h: u32,
    fps: u32,
    codec: VideoCodec,
    container: rewind::config::ContainerFormat,
    sep_audio: bool,
    custom_track_names: &[String],
    now: i64,
    auto_clip: bool,
    event_label: Option<&str>,
) -> Result<(), String> {
    finalize_packets_to_library_inner(
        core_bg,
        packets,
        out_path,
        title,
        game_name,
        w,
        h,
        fps,
        codec,
        container,
        sep_audio,
        custom_track_names,
        now,
        auto_clip,
        event_label,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_packets_to_library_inner(
    core_bg: &Arc<Mutex<DaemonCore>>,
    packets: &[rewind::ring_buffer::EncodedPacket],
    out_path: &Path,
    title: &str,
    game_name: &str,
    w: u32,
    h: u32,
    fps: u32,
    codec: VideoCodec,
    container: rewind::config::ContainerFormat,
    sep_audio: bool,
    custom_track_names: &[String],
    now: i64,
    auto_clip: bool,
    event_label: Option<&str>,
    recording: bool,
) -> Result<(), String> {
    const MIN_PART_100NS: i64 = 10_000_000;
    let est_bytes: u64 = packets.iter().map(|p| p.data.len() as u64).sum();
    if let Some(parent) = out_path.parent() {
        check_free_space_for_save(parent, est_bytes)?;
    }
    let codec = detect_video_codec(packets).unwrap_or(codec);
    let mut parts = split_on_format_change(packets, codec);
    if let Some(newest) = parts.pop() {
        let save = |part: &[EncodedPacket], path: &Path, title: &str| {
            finalize_packets_to_library_inner(
                core_bg,
                part,
                path,
                title,
                game_name,
                w,
                h,
                fps,
                codec,
                container,
                sep_audio,
                custom_track_names,
                now,
                auto_clip,
                event_label,
                recording,
            )
        };
        save(&newest, out_path, title)?;
        let stem = out_path.file_stem().unwrap_or_default().to_string_lossy();
        for (idx, part) in parts.iter().enumerate() {
            let span: i64 = part
                .iter()
                .filter(|p| p.track == PacketTrack::Video)
                .map(|p| p.duration_100ns)
                .sum();
            if span >= MIN_PART_100NS {
                let name = format!("{stem}_part{}.{}", idx + 1, container.ext());
                let title = format!("{title} (part {})", idx + 1);
                save(part, &out_path.with_file_name(name), &title)?;
            }
        }
        return Ok(());
    }
    if recording && out_path.exists() {
        return Ok(());
    }
    let (w, h) = stream_dimensions(packets, codec).unwrap_or((w, h));
    mux_packets_to_file(
        out_path,
        packets,
        w,
        h,
        fps,
        codec,
        container,
        sep_audio,
        custom_track_names,
    )?;
    let (from_100ns, to_100ns) = match (
        packets.iter().find(|p| p.track == PacketTrack::Video),
        packets.iter().rfind(|p| p.track == PacketTrack::Video),
    ) {
        (Some(first), Some(last)) => {
            (first.pts_100ns, last.pts_100ns + last.duration_100ns)
        }
        _ => (0, 5_000_000),
    };
    let span_secs = (to_100ns - from_100ns) as f32 / 10_000_000.0;
    let probed_dur = probe_mp4_metadata(out_path)
        .map(|m| m.duration_secs)
        .unwrap_or(span_secs)
        .max(0.5);
    let mut thumb_job: Option<(i64, PathBuf, PathBuf, f32)> = None;
    if let Ok(mut g) = core_bg.lock() {
        let clips_root = PathBuf::from(&g.config.clips_folder);
        let reg_res = g.library.register_clip_with_meta_fast(
            out_path,
            &clips_root,
            title,
            game_name,
            probed_dur,
            w,
            h,
            fps,
            codec.short_name(),
            now,
            auto_clip,
            event_label,
        );
        let saved_id = match reg_res {
            Ok(rec) => {
                let marks = g.kill_marks.within(from_100ns, to_100ns);
                if !marks.is_empty() {
                    if let Err(e) = g.library.set_clip_markers(rec.id, marks) {
                        rewind::log::warn("daemon", &format!("kill marks not saved: {e}"));
                    }
                }
                if rec.thumb_path.is_empty() {
                    thumb_job = Some((
                        rec.id,
                        out_path.to_path_buf(),
                        clips_root.clone(),
                        probed_dur,
                    ));
                }
                Some(rec.id)
            }
            Err(e) => {
                rewind::log::error(
                    "daemon",
                    &format!("register_clip failed for {}: {e}", out_path.display()),
                );
                g.push_event(format!(
                    "Saved to {} but library DB failed: {e}",
                    out_path.display()
                ));
                None
            }
        };
        let max_bytes = (g.config.max_storage_gb as u64) * 1024 * 1024 * 1024;
        let auto_del = g.config.auto_delete_oldest;
        if let Err(e) = g.library.enforce_quota(&clips_root, max_bytes, auto_del, saved_id) {
            rewind::log::warn("daemon", &format!("enforce_quota failed: {e}"));
            g.push_event(format!("Storage quota cleanup failed: {e}"));
        }
        g.clips_dirty = true;
    }
    if let Some((clip_id, file_p, clips_root, dur)) = thumb_job {
        let core_thumb = core_bg.clone();
        let add_thumbnail = move || {
            let tp = rewind::library::thumb_path_for(&clips_root, &file_p);
            let seek = (dur * 0.15).min(0.5);
            if rewind::player::extract_mp4_thumbnail_jpg(&file_p, &tp, seek).is_ok()
                && tp.exists()
            {
                let tp_str = tp.to_string_lossy().into_owned();
                if let Ok(mut g) = core_thumb.lock() {
                    let _ = g.library.set_clip_thumb_path(clip_id, &tp_str);
                    g.clips_dirty = true;
                }
                rewind::win_ffi::signal_clip_updated_event();
            }
        };
        if recording {
            add_thumbnail();
        } else {
            thread::spawn(add_thumbnail);
        }
    }
    Ok(())
}

static SPOOL_SEQ: AtomicU64 = AtomicU64::new(1);
static RECORDING_TOGGLE_BUSY: AtomicBool = AtomicBool::new(false);

fn stop_recording_locked(
    g: &mut DaemonCore,
) -> Option<(RecordingSpooler, String, AppConfig, (u32, u32))> {
    let spooler = {
        let mut sink = g.packet_sink.lock().ok()?;
        let s = sink.recording_spooler.take()?;
        sink.recording_active.store(false, Ordering::Relaxed);
        sink.recording_started_at_secs.store(0, Ordering::Relaxed);
        s
    };
    let target = g
        .recording_target_name
        .take()
        .unwrap_or_else(|| "Desktop".to_owned());
    g.recorded_game = None;
    if g.recording_forced_desktop {
        g.recording_forced_desktop = false;
        if g.manual_source.as_deref() == Some("Desktop") {
            g.manual_source = None;
        }
    }
    let mut cfg = g.config.clone();
    let dims = g.capture_dims;
    cfg.codec = mux_codec(g.capture_codec, cfg.codec);
    g.push_event(format!("Stopping recording ({target})..."));
    Some((spooler, target, cfg, dims))
}

fn spawn_finalize_recording(
    core: &Arc<Mutex<DaemonCore>>,
    spooler: RecordingSpooler,
    target: String,
    cfg: AppConfig,
    dims: (u32, u32),
) {
    let now = unix_now_secs();
    let safe_game = rewind::library::sanitize_filename(&target);
    let rec_dir = PathBuf::from(&cfg.clips_folder).join(&safe_game);
    let stem = recording_file_stem(spooler.path()).unwrap_or_else(|| format!("{safe_game}_Rec_{now}"));
    let out_path = rec_dir.join(format!("{stem}.{}", cfg.container.ext()));
    let title = format!("{target} Recording {now}");
    let cfg_dims = cfg.resolution.dimensions().unwrap_or((1920, 1080));
    let (w, h) = if dims.0 >= 2 && dims.1 >= 2 {
        dims
    } else {
        cfg_dims
    };
    let fps = cfg.effective_fps();
    let codec = cfg.codec;
    let container = cfg.container;
    let sep_audio = cfg.separate_audio_tracks;
    let custom_track_names = cfg.custom_audio_track_names();
    let core_bg = core.clone();

    let handle = thread::spawn(move || {
        let dropped = spooler.dropped_packets();
        let mut cut_short = None;
        let res = spooler.finish().and_then(|done| {
            cut_short = done.cut_short;
            let packets = done.packets;
            finalize_packets_to_library(
                &core_bg,
                &packets,
                &out_path,
                &title,
                &target,
                w,
                h,
                fps,
                codec,
                container,
                sep_audio,
                &custom_track_names,
                now,
                false,
                None,
            )?;
            drop(packets);
            let _ = std::fs::remove_file(&done.path);
            Ok(())
        });
        if let Err(e) = &res {
            show_tray_error_balloon("Recording not saved", e);
        } else if let Some(e) = &cut_short {
            show_tray_error_balloon("Recording ends early", e);
        }
        if let Ok(mut g) = core_bg.lock() {
            match res {
                Ok(()) => {
                    g.clip_flash_counter += 1;
                    g.push_event(match cut_short {
                        None => format!("Recording saved: {title}"),
                        Some(e) => format!("Recording saved, but it ends early: {title} ({e})"),
                    });
                }
                Err(e) => {
                    rewind::log::error("recorder", &format!("recording not saved: {e}"));
                    g.push_event(format!("Recording not saved: {e}. Rewind tries again when it starts"));
                }
            }
            if dropped > 0 {
                g.push_event(format!(
                    "Recording dropped {dropped} packet(s) — disk was too slow"
                ));
            }
        }
    });
    if let Ok(mut g) = core.lock() {
        g.pending_finalizers.retain(|h| !h.is_finished());
        g.pending_finalizers.push(handle);
    }
}

fn recording_disk_problem(failed: bool, written: u64, free: Option<u64>) -> Option<&'static str> {
    const HEADROOM_BYTES: u64 = 256 * 1024 * 1024;
    if failed {
        Some("The disk stopped accepting data")
    } else if free.is_some_and(|free| free < written + SAVE_RESERVE_BYTES + HEADROOM_BYTES) {
        Some("The disk is almost full")
    } else {
        None
    }
}

fn stop_recording_on_disk_problem(core: &Arc<Mutex<DaemonCore>>) {
    let Some((failed, written, spool)) = core.lock().ok().and_then(|g| {
        let sink = g.packet_sink.lock().ok()?;
        let spooler = sink.recording_spooler.as_ref()?;
        Some((spooler.failed(), spooler.written_bytes(), spooler.path().to_owned()))
    }) else {
        return;
    };
    let free = spool.parent().and_then(rewind::library::free_disk_space_bytes);
    let Some(problem) = recording_disk_problem(failed, written, free) else {
        return;
    };
    if stop_recording_because(core, problem) {
        rewind::log::error("recorder", &format!("recording stopped: {problem}"));
        show_tray_error_balloon("Recording stopped", problem);
    }
}

fn stop_recording_because(core: &Arc<Mutex<DaemonCore>>, reason: &str) -> bool {
    let Ok(mut g) = core.lock() else {
        return false;
    };
    let Some((spooler, target, cfg, dims)) = stop_recording_locked(&mut g) else {
        return false;
    };
    g.push_event(format!("Recording stopped: {reason}"));
    drop(g);
    play_cfg_sound(&cfg, SoundCueKind::RecordStop);
    show_overlay_toast("Recording Stopped", Some(reason.to_owned()), DOT_STOPPED);
    spawn_finalize_recording(core, spooler, target, cfg, dims);
    true
}

fn stop_recording_of_closed_game(core: &Arc<Mutex<DaemonCore>>, seen: Option<&DetectedGame>) {
    let Some((hwnd, exe, name)) = core.lock().ok().and_then(|g| {
        let game = g.recorded_game.as_ref()?;
        Some((game.hwnd, game.exe.clone(), game.name.clone()))
    }) else {
        return;
    };
    let alive = is_window_alive(hwnd);
    let new_window = if alive {
        None
    } else {
        seen.filter(|dg| dg.display_name == name)
            .map(|dg| dg.hwnd)
            .or_else(|| window_of_exe(&exe))
    };
    let closed = core.lock().is_ok_and(|mut g| {
        g.recorded_game
            .as_mut()
            .filter(|game| game.hwnd == hwnd)
            .is_some_and(|game| game.closed(alive, new_window, Instant::now()))
    });
    if closed && stop_recording_because(core, &format!("{name} was closed")) {
        rewind::log::info("recorder", "recording stopped: the game was closed");
    }
}

fn recover_leftover_recordings(core: &Arc<Mutex<DaemonCore>>, leftovers: Vec<LeftoverRecording>) {
    let Ok(cfg) = core.lock().map(|g| g.config.clone()) else {
        return;
    };
    let clips_dir = PathBuf::from(&cfg.clips_folder);
    for left in leftovers {
        let readable = std::fs::File::open(&left.path)
            .and_then(|mut f| std::io::copy(&mut f, &mut std::io::sink()))
            .map_err(|e| e.to_string());
        let packets = match readable.and_then(|_| read_spool_packets(&left.path)) {
            Ok(packets) => packets,
            Err(e) => {
                rewind::log::warn("recorder", &format!("leftover recording unreadable: {e}"));
                continue;
            }
        };
        let first_frame = packets.iter().find(|p| p.track == PacketTrack::Video);
        let Some((codec, first_frame)) = detect_video_codec(&packets).zip(first_frame) else {
            drop(packets);
            let _ = std::fs::remove_file(&left.path);
            continue;
        };
        let fps = (10_000_000.0 / first_frame.duration_100ns.max(1) as f64).round() as u32;
        let (w, h) = cfg.resolution.dimensions().unwrap_or((1920, 1080));
        let rec_dir = clips_dir.join(&left.game);
        let stem = recording_file_stem(&left.path)
            .unwrap_or_else(|| format!("{}_Rec_{}", left.game, left.started_unix));
        let out_path = rec_dir.join(format!("{stem}.{}", cfg.container.ext()));
        let title = format!("{} Recording {}", left.game, left.started_unix);
        let res = finalize_packets_to_library(
            core,
            &packets,
            &out_path,
            &title,
            &left.game,
            w,
            h,
            fps,
            codec,
            cfg.container,
            cfg.separate_audio_tracks,
            &cfg.custom_audio_track_names(),
            left.started_unix,
            false,
            None,
        );
        drop(packets);
        let event = match res {
            Ok(()) => {
                let _ = std::fs::remove_file(&left.path);
                format!("Recovered recording: {title}")
            }
            Err(e) => format!("Recording not recovered yet: {e}"),
        };
        rewind::log::info("recorder", &event);
        if let Ok(mut g) = core.lock() {
            g.push_event(event);
        }
    }
}

fn free_file(dir: &Path, stem: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.mp4"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem}_{n}.mp4"));
        n += 1;
    }
    path
}

fn toggle_recording(core: &Arc<Mutex<DaemonCore>>) -> Result<String, String> {
    if RECORDING_TOGGLE_BUSY
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok("Recording toggle already in progress".to_owned());
    }
    struct ToggleGuard;
    impl Drop for ToggleGuard {
        fn drop(&mut self) {
            RECORDING_TOGGLE_BUSY.store(false, Ordering::Release);
        }
    }
    let _guard = ToggleGuard;

    let mut g = core.lock().map_err(|_| "Daemon lock failed".to_owned())?;
    if let Some((spooler, target, cfg, dims)) = stop_recording_locked(&mut g) {
        drop(g);
        play_cfg_sound(&cfg, SoundCueKind::RecordStop);
        show_overlay_toast("Recording Stopped", Some(target.clone()), DOT_STOPPED);
        spawn_finalize_recording(core, spooler, target, cfg, dims);
        return Ok("Stopping recording...".to_owned());
    }

    let target = if let Some(game) = &g.active_game {
        (game.clone(), false)
    } else if let Some(src) = &g.manual_source {
        (src.clone(), false)
    } else {
        ("Desktop".to_owned(), true)
    };

    let clips_dir = PathBuf::from(&g.config.clips_folder);
    const MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
    if let Some(avail) = rewind::library::free_disk_space_bytes(&clips_dir) {
        if avail < MIN_FREE_BYTES {
            let avail_mb = avail / (1024 * 1024);
            let msg = format!("Not enough free disk space to record ({avail_mb} MB free; need 2048 MB)");
            g.push_event(msg.clone());
            return Err(msg);
        }
    }

    let seq = SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
    let spool_path = clips_dir
        .join(spool_file_name(
            unix_now_secs(),
            seq,
            &rewind::library::sanitize_filename(&target.0),
        ));
    let spooler = RecordingSpooler::start(spool_path)?;
    let forced_desktop = target.1;
    let target = target.0;
    {
        let Ok(mut sink) = g.packet_sink.lock() else {
            return Err("Packet sink lock failed".to_owned());
        };
        sink.recording_spooler = Some(spooler);
        sink.recording_active.store(true, Ordering::Relaxed);
        sink.recording_started_at_secs
            .store(unix_now_secs().max(0) as u64, Ordering::Relaxed);
    }
    if forced_desktop {
        g.manual_source = Some("Desktop".to_owned());
        g.recording_forced_desktop = true;
    }
    g.recorded_game = g
        .active_hwnd
        .filter(|_| g.active_game.is_some() && g.manual_source.as_deref() != Some("Desktop"))
        .map(|hwnd| RecordedGame {
            hwnd,
            exe: window_exe_name(hwnd).unwrap_or_default(),
            name: target.clone(),
            gone_since: None,
        });
    g.recording_target_name = Some(target.clone());
    g.push_event(format!("Recording started: {target}"));
    show_overlay_toast("Recording Started", Some(target.clone()), DOT_RECORDING);
    play_cfg_sound(&g.config, SoundCueKind::RecordStart);
    Ok(format!("Recording started ({target})"))
}

fn handle_ipc_request(
    req: IpcRequest,
    core: &Arc<Mutex<DaemonCore>>,
    stop: &Arc<AtomicBool>,
) -> IpcResponse {
    match req {
        IpcRequest::GetSnapshot => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            IpcResponse::ok_snapshot(g.snapshot(), None)
        }
        IpcRequest::SetReplay(on) => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            g.config.replay_on = on;
            let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
            if let Ok(mut sink) = g.packet_sink.lock() {
                sink.keep_replay = on;
                if !on {
                    sink.ring_buffer.clear();
                    sink.sync_stats();
                }
            }
            if !on {
                g.capture_active = false;
            }
            g.push_event(if on { "Instant Replay enabled" } else { "Instant Replay paused" });
            IpcResponse::ok_snapshot(g.snapshot(), None)
        }
        IpcRequest::SetAutoClipEnabled(enabled) => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            g.config.auto_clip.enabled = enabled;
            let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
            g.push_event(if enabled {
                "Auto-Clip enabled"
            } else {
                "Auto-Clip disabled"
            });
            IpcResponse::ok_snapshot(g.snapshot(), None)
        }
        IpcRequest::SetMicEnabled(enabled) => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            g.config.mic_enabled = enabled;
            if !enabled {
                PUSH_TO_TALK.close();
            }
            let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
            let sound_cfg = g.config.clone();
            let snap = g.snapshot();
            drop(g);
            play_cfg_sound(
                &sound_cfg,
                if enabled {
                    SoundCueKind::MicUnmute
                } else {
                    SoundCueKind::MicMute
                },
            );
            IpcResponse::ok_snapshot(snap, None)
        }
        IpcRequest::SetCaptureSource(src) => {
            let mut stop_rec = None;
            {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                if g.manual_source == src {
                    return IpcResponse::ok_snapshot(g.snapshot(), None);
                }
                if g.recording_active.load(Ordering::Relaxed) {
                    stop_rec = stop_recording_locked(&mut g);
                }
                g.manual_source = src;
            }
            if let Some((spooler, target, cfg, dims)) = stop_rec {
                play_cfg_sound(&cfg, SoundCueKind::RecordStop);
                spawn_finalize_recording(core, spooler, target, cfg, dims);
            }
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            IpcResponse::ok_snapshot(g.snapshot(), Some("Capture source updated".to_owned()))
        }
        IpcRequest::SetPlaybackPause(_) => IpcResponse {
            ok: true,
            message: None,
            picked_folder: None,
            snapshot: None,
            restarting: false,
            external_sources: None,
            problem_report: None,
        },
        IpcRequest::SaveClipNow => {
            match trigger_save_clip_with_source(
                core,
                ClipTriggerSource::Ipc,
                Some("ipc_save_clip_now".to_owned()),
                Instant::now(),
            ) {
                Ok(msg) => {
                    let Ok(mut g) = core.lock() else {
                        return IpcResponse::err("Daemon lock failed");
                    };
                    IpcResponse::ok_snapshot(g.snapshot(), Some(msg))
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::ToggleRecording => match toggle_recording(core) {
            Ok(msg) => {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                IpcResponse::ok_snapshot(g.snapshot(), Some(msg))
            }
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::UpdateConfig(mut new_cfg) => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            new_cfg.replay_on = g.config.replay_on;
            new_cfg.cloud.follow(&g.config.cloud, unix_now_secs());
            if new_cfg.cloud != g.config.cloud {
                g.cloud_last_error = None;
            }
            if is_inside_exports(Path::new(&new_cfg.clips_folder), reserved_exports_dir().as_deref()) {
                new_cfg.clips_folder = g.config.clips_folder.clone();
                g.push_event(EXPORTS_FOLDER_REFUSED.to_owned());
            }
            let prev_auto = g.config.auto_start_capture;
            let prev_accent = g.config.effective_accent_color();
            let prev_start_win = g.config.start_with_windows;
            let prev_language = g.config.language;
            set_native_lang(new_cfg.language);
            new_cfg.encode_budget_pixels_per_sec = g.config.encode_budget_pixels_per_sec;
            new_cfg.encode_budgets = g.config.encode_budgets;
            new_cfg.encode_budget_gpu = g.config.encode_budget_gpu.clone();
            new_cfg.h264_120fps_ok = g.config.h264_120fps_ok;
            let requested_res = new_cfg.resolution;
            let requested_fps = new_cfg.effective_fps();
            sanitize_config_for_hardware(&mut new_cfg, &g.hardware);
            let budget_note = if (new_cfg.resolution != requested_res || new_cfg.effective_fps() != requested_fps)
                && g.hardware.encode_budget_for(new_cfg.codec) > 0
            {
                Some(format!(
                    "Using {} {}fps — your GPU encoder tops out at ~{:.0} Mpix/s",
                    new_cfg.resolution.label(),
                    new_cfg.effective_fps(),
                    g.hardware.encode_budget_for(new_cfg.codec) as f64 / 1_000_000.0
                ))
            } else {
                None
            };
            let hotkeys_changed = g.config.controller_hotkeys != new_cfg.controller_hotkeys
                || g.config.hotkey_toggle_app != new_cfg.hotkey_toggle_app
                || g.config.keystrokes.controller_labels != new_cfg.keystrokes.controller_labels
                || g.config.hotkey_save_clip != new_cfg.hotkey_save_clip
                || g.config.hotkey_save_clip_secondary != new_cfg.hotkey_save_clip_secondary
                || g.config.hotkey_toggle_mic != new_cfg.hotkey_toggle_mic
                || g.config.hotkey_toggle_recording != new_cfg.hotkey_toggle_recording
                || g.config.hotkey_toggle_replay != new_cfg.hotkey_toggle_replay
                || g.config.mic_input_mode != new_cfg.mic_input_mode
                || g.config.hotkey_push_to_talk != new_cfg.hotkey_push_to_talk
                || g.config.snip_enabled != new_cfg.snip_enabled
                || g.config.snip_hotkey != new_cfg.snip_hotkey
                || g.config.snip_replace_win_shift_s != new_cfg.snip_replace_win_shift_s;
            let snip_win_changed = (g.config.snip_enabled && g.config.snip_replace_win_shift_s)
                != (new_cfg.snip_enabled && new_cfg.snip_replace_win_shift_s);
            let overlay_changed =
                g.config.overlay != new_cfg.overlay || g.config.ui_theme != new_cfg.ui_theme;

            if new_cfg.auto_start_capture && !prev_auto && g.manual_source.is_none() {
                g.manual_source = Some("Desktop".to_owned());
                new_cfg.replay_on = true;
            } else if !new_cfg.auto_start_capture
                && prev_auto
                && g.manual_source.as_deref() == Some("Desktop")
            {
                g.manual_source = None;
            }
            let folder_changed = g.config.clips_folder != new_cfg.clips_folder;
            let quota_changed = folder_changed
                || g.config.max_storage_gb != new_cfg.max_storage_gb
                || g.config.auto_delete_oldest != new_cfg.auto_delete_oldest;
            let video_stream_changed = g.config.resolution != new_cfg.resolution
                || g.config.effective_fps() != new_cfg.effective_fps()
                || g.config.codec != new_cfg.codec
                || g.config.desktop_monitor_index != new_cfg.desktop_monitor_index;
            let stop_rec = if video_stream_changed && g.recording_active.load(Ordering::Relaxed) {
                stop_recording_locked(&mut g)
            } else {
                None
            };
            if let Ok(mut sink) = g.packet_sink.lock() {
                sink.keep_replay = new_cfg.replay_on;
                let (buf_secs, buf_bytes) = replay_budget(&new_cfg, g.capture_dims);
                sink.ring_buffer.set_budget(buf_secs, buf_bytes);
                if video_stream_changed {
                    sink.ring_buffer.clear();
                }
                sink.sync_stats();
            }
            let new_accent = new_cfg.effective_accent_color();
            let new_overlay = new_cfg.effective_overlay_config();
            let new_start_win = new_cfg.start_with_windows;
            let voice_changed = g.config.voice_clip_enabled != new_cfg.voice_clip_enabled
                || g.config.voice_clip_phrase != new_cfg.voice_clip_phrase
                || g.config.mic_device != new_cfg.mic_device
                || g.config.language != new_cfg.language;
            g.config = new_cfg.clone();
            if !new_cfg.mic_enabled {
                PUSH_TO_TALK.close();
            }
            g.clips_dirty = true;
            let clips_root = PathBuf::from(&new_cfg.clips_folder);
            let quota = if quota_changed {
                Some((
                    (new_cfg.max_storage_gb as u64) * 1024 * 1024 * 1024,
                    new_cfg.auto_delete_oldest,
                ))
            } else {
                None
            };

            if new_accent != prev_accent || g.config.language != prev_language {
                let hwnd_val = TRAY_HWND.load(Ordering::Acquire);
                if hwnd_val != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_val as *mut _),
                            WM_UPDATE_TRAY_ICON,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
            if hotkeys_changed {
                let hwnd_val = TRAY_HWND.load(Ordering::Acquire);
                if hwnd_val != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_val as *mut _),
                            WM_REBIND_HOTKEYS,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
            drop(g);
            if folder_changed {
                sync_library_folder(&clips_root);
            }
            if let Some((max_bytes, auto_del)) = quota {
                enforce_library_quota(&clips_root, max_bytes, auto_del);
            }
            if let Ok(g) = core.lock() {
                let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
            }
            if prev_start_win != new_start_win {
                if let Ok(exe) = std::env::current_exe() {
                    if let Err(e) = set_start_with_windows(new_start_win, &exe) {
                        if is_packaged() {
                            store_windows_startup_state(core);
                        }
                        if let Ok(mut g) = core.lock() {
                            g.push_event(e);
                        }
                    }
                }
            }
            if overlay_changed {
                overlay_update_config(&new_overlay);
            }
            if snip_win_changed {
                if let Err(e) = set_win_shift_s_disabled(
                    new_cfg.snip_enabled && new_cfg.snip_replace_win_shift_s,
                ) {
                    if let Ok(mut g) = core.lock() {
                        g.push_event(e);
                    }
                }
            }
            if voice_changed {
                sync_voice_trigger(core);
            }
            let snap = {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                g.snapshot()
            };
            if let Some((spooler, target, cfg, dims)) = stop_rec {
                play_cfg_sound(&cfg, SoundCueKind::RecordStop);
                spawn_finalize_recording(core, spooler, target, cfg, dims);
            }
            IpcResponse::ok_snapshot(
                snap,
                Some(budget_note.unwrap_or_else(|| "Settings applied".to_owned())),
            )
        }
        IpcRequest::LaunchSnip => {
            let enabled = core
                .lock()
                .map(|g| g.config.snip_enabled)
                .unwrap_or(true);
            if !enabled {
                return IpcResponse::err("Snipping Tool is disabled in Settings");
            }
            if let Err(err_msg) = launch_snip_process() {
                if let Ok(mut g) = core.lock() {
                    g.push_event(&err_msg);
                }
                return IpcResponse::err(err_msg);
            }
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            IpcResponse::ok_snapshot(g.snapshot(), None)
        }
        IpcRequest::TestOverlayToast => {
            let is_medal = core
                .lock()
                .is_ok_and(|g| g.config.ui_theme == rewind::config::UiTheme::Medal);
            if is_medal {
                show_overlay_toast(&format_medal_saved_title(30), None, DOT_SAVED);
            } else {
                show_overlay_toast("Clip Saved", Some(clip_saved_details(30, 18.4)), DOT_SAVED);
            }
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            IpcResponse::ok_snapshot(g.snapshot(), Some("Test toast triggered".to_owned()))
        }
        IpcRequest::ReprobeEncoder => {
            let (mut hardware, mut config, recording) = {
                let Ok(g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                (g.hardware.clone(), g.config.clone(), g.recording_active.clone())
            };
            let is_recording = || recording.load(Ordering::Relaxed);
            let measured = pause_capture_and_probe(&mut hardware, &mut config, &is_recording);
            if !measured && is_recording() {
                return IpcResponse::err("Stop the recording before checking the encoder");
            }
            let (stop_rec, snap) = {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                let stop = if measured {
                    apply_encode_budget(&mut g, hardware, config.h264_120fps_ok)
                } else {
                    None
                };
                (stop, g.snapshot())
            };
            if let Some((spooler, target, cfg, dims)) = stop_rec {
                play_cfg_sound(&cfg, SoundCueKind::RecordStop);
                spawn_finalize_recording(core, spooler, target, cfg, dims);
            }
            let msg = if measured {
                format!(
                    "Encoder check: ~{:.0} Mpix/s ({})",
                    snap.hardware.encode_budget_for(snap.config.codec) as f64 / 1_000_000.0,
                    snap.hardware.gpu_name
                )
            } else {
                "Encoder check could not capture the desktop — try again while it is visible"
                    .to_owned()
            };
            IpcResponse::ok_snapshot(snap, Some(msg))
        }
        IpcRequest::ToggleFavorite { id } => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            match g.library.toggle_favorite(id) {
                Ok(_) => {
                    g.clips_dirty = true;
                    IpcResponse::ok_snapshot(g.snapshot(), None)
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::RenameClip { id, title } => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            match g.library.rename_clip(id, &title) {
                Ok(rec) => {
                    g.clips_dirty = true;
                    g.push_event(format!("Renamed clip to {}", rec.title));
                    IpcResponse::ok_snapshot(g.snapshot(), Some("Clip renamed".to_owned()))
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::SetCollection { id, collection } => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            match g.library.set_collection(id, collection.as_deref()) {
                Ok(()) => {
                    g.clips_dirty = true;
                    IpcResponse::ok_snapshot(g.snapshot(), None)
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::SetClipMarkers { id, markers } => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            match g.library.set_clip_markers(id, markers) {
                Ok(()) => {
                    g.clips_dirty = true;
                    IpcResponse::ok_snapshot(g.snapshot(), None)
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::DeleteClip { id } => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            let now = unix_now_secs();
            g.pending_undo = None;
            match g.library.soft_delete_clip(id, now) {
                Ok(()) => {
                    g.clips_dirty = true;
                    g.pending_undo = Some((id, now));
                    IpcResponse::ok_snapshot(g.snapshot(), Some("Clip deleted (Undo available)".to_owned()))
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::UndoDelete { id } => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            match g.library.undo_delete_clip(id) {
                Ok(()) => {
                    g.clips_dirty = true;
                    g.pending_undo = None;
                    IpcResponse::ok_snapshot(g.snapshot(), Some("Clip restored".to_owned()))
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::TrimClip {
            id,
            start_secs,
            end_secs,
            vertical_9_16,
            overwrite,
            muted_audio_tracks,
            cut_ranges,
            audio_mute_ranges,
            track_volumes,
            speed,
        } => {
            let (src_rec, clips_folder) = {
                let Ok(g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                let Some(rec) = g.library.get_by_id(id).ok().flatten() else {
                    return IpcResponse::err("Source clip not found");
                };
                (rec, PathBuf::from(&g.config.clips_folder))
            };
            let src_path = PathBuf::from(&src_rec.file_path);
            let src_is_mkv = src_path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("mkv"))
                .unwrap_or(false);
            let has_non_trim_edits = !muted_audio_tracks.is_empty()
                || !cut_ranges.is_empty()
                || !audio_mute_ranges.is_empty()
                || !track_volumes.is_empty()
                || rewind::stretch::clip_speed(speed) != 1.0;
            let created_unix = unix_now_secs();
            let dst_path = if overwrite {
                if src_is_mkv {
                    let cand = src_path.with_extension("mp4");
                    if cand.exists() {
                        let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
                        src_path
                            .parent()
                            .unwrap_or_else(|| Path::new("."))
                            .join(format!("{stem}_{created_unix}.mp4"))
                    } else {
                        cand
                    }
                } else {
                    src_path.clone()
                }
            } else {
                let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
                let suffix = if vertical_9_16 {
                    "9x16_trim"
                } else if has_non_trim_edits {
                    "edited"
                } else {
                    "trim"
                };
                free_file(
                    src_path.parent().unwrap_or_else(|| Path::new(".")),
                    &format!("{stem}_{suffix}_{created_unix}"),
                )
            };
            rewind::log::info(
                "trim",
                &format!(
                    "id={id} start={start_secs:.2} end={end_secs:.2} speed={speed} overwrite={overwrite} src={} dst={}",
                    src_path.display(),
                    dst_path.display()
                ),
            );

            let spec = rewind::remuxer::ClipEditSpec {
                start_secs,
                end_secs,
                vertical_9_16,
                cut_ranges: &cut_ranges,
                muted_audio_tracks: &muted_audio_tracks,
                audio_mute_ranges: &audio_mute_ranges,
                track_volumes: &track_volumes,
                speed,
                cancel: None,
            };
            match rewind::remuxer::edit_mp4_lossless_parts(&src_path, &dst_path, &spec) {
                Ok((meta, kept)) => {
                    let thumb_path = rewind::library::thumb_path_for(&clips_folder, &dst_path);
                    if let Some(parent) = thumb_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                        rewind::win_ffi::hide_path(parent);
                    }
                    if overwrite || !thumb_path.exists() {
                        let seek = (meta.duration_secs * 0.15).min(0.5);
                        let _ = rewind::player::extract_mp4_thumbnail_jpg(&dst_path, &thumb_path, seek);
                    }
                    let size_bytes = std::fs::metadata(&dst_path).map(|m| m.len()).unwrap_or(0);
                    rewind::log::info(
                        "trim",
                        &format!(
                            "ok dst={} bytes={size_bytes} dur={:.2}",
                            dst_path.display(),
                            meta.duration_secs
                        ),
                    );
                    let Ok(mut g) = core.lock() else {
                        return IpcResponse::err("Daemon lock failed");
                    };
                    let markers = g.library.get_by_id(id).ok().flatten().unwrap_or(src_rec.clone()).markers;
                    let markers = markers_after_edit(&markers, &kept, speed);
                    let move_markers = |g: &DaemonCore, clip_id: i64| {
                        if let Err(e) = g.library.set_clip_markers(clip_id, markers) {
                            rewind::log::warn("trim", &format!("markers not saved: {e}"));
                        }
                    };
                    if overwrite {
                        if dst_path != src_path {
                            if let Err(e) = g.library.update_clip_file_and_thumb_path(
                                id,
                                &dst_path,
                                &thumb_path,
                            ) {
                                return IpcResponse::err(format!("Update clip path: {e}"));
                            }
                            let _ = std::fs::remove_file(&src_path);
                            let old_thumb = PathBuf::from(&src_rec.thumb_path);
                            if old_thumb != thumb_path {
                                let _ = std::fs::remove_file(&old_thumb);
                            }
                        }
                        if let Err(e) = g.library.update_clip_after_edit(
                            id,
                            meta.duration_secs,
                            meta.width,
                            meta.height,
                            meta.fps,
                            &meta.codec,
                            size_bytes,
                        ) {
                            return IpcResponse::err(format!("Update clip metadata: {e}"));
                        }
                        if let Err(e) = g.library.forget_cloud_copy(id, false) {
                            rewind::log::warn("trim", &format!("cloud link not cleared: {e}"));
                        }
                        move_markers(&g, id);
                        g.clips_dirty = true;
                        g.push_event(format!("Saved edits to {}", src_rec.title));
                        IpcResponse::ok_snapshot(
                            g.snapshot(),
                            Some(format!("Saved edits to {}", src_rec.title)),
                        )
                    } else {
                        let new_title = if vertical_9_16 {
                            format!("{} (9:16)", src_rec.title)
                        } else if has_non_trim_edits {
                            format!("{} (Edited)", src_rec.title)
                        } else {
                            format!("{} (Trim)", src_rec.title)
                        };
                        match g.library.register_clip(
                            &dst_path,
                            &clips_folder,
                            &new_title,
                            &src_rec.game,
                            meta.duration_secs,
                            meta.width,
                            meta.height,
                            meta.fps,
                            &meta.codec,
                            created_unix,
                        ) {
                            Ok(rec) => {
                                move_markers(&g, rec.id);
                                g.clips_dirty = true;
                                g.push_event(format!("Exported edited clip: {}", rec.title));
                                IpcResponse::ok_snapshot(
                                    g.snapshot(),
                                    Some(format!("Saved {}", rec.title)),
                                )
                            }
                            Err(e) => IpcResponse::err(format!(
                                "Trimmed file written to {} but could not be added to the library: {e}",
                                dst_path.display()
                            )),
                        }
                    }
                }
                Err(e) => {
                    rewind::log::warn("trim", &format!("failed dst={}: {e}", dst_path.display()));
                    if dst_path != src_path && dst_path.exists() {
                        let _ = std::fs::remove_file(&dst_path);
                    }
                    IpcResponse::err(e)
                }
            }
        }
        IpcRequest::PickFolder => {
            let initial = {
                core.lock()
                    .map(|g| g.config.clips_folder.clone())
                    .unwrap_or_default()
            };
            if let Some(picked) = pick_folder_dialog(&initial) {
                use_picked_clips_folder(core, picked, reserved_exports_dir().as_deref())
            } else {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                IpcResponse::ok_snapshot(g.snapshot(), None)
            }
        }
        IpcRequest::SyncLibrary => {
            let folder = {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                if g.last_sync_library
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(10))
                {
                    return IpcResponse::ok_snapshot(g.snapshot(), None);
                }
                g.last_sync_library = Some(Instant::now());
                PathBuf::from(&g.config.clips_folder)
            };
            let db_path = AppConfig::app_data_dir().join("clips.db");
            let mut all_missing = 0;
            if let Ok(lib) = ClipLibrary::open(&db_path) {
                let _ = lib.sync_folder(&folder);
                all_missing = lib.all_clips_missing_count(&folder);
            }
            let audio_outputs = enumerate_output_devices();
            let audio_inputs = enumerate_input_devices();
            let active_audio_apps = enumerate_active_audio_apps();
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            g.clips_dirty = true;
            g.all_clips_missing = all_missing;
            g.audio_outputs = audio_outputs;
            g.audio_inputs = audio_inputs;
            g.active_audio_apps = active_audio_apps;
            IpcResponse::ok_snapshot(g.snapshot(), None)
        }
        IpcRequest::PruneMissingClips => {
            let Ok(folder) = core.lock().map(|g| PathBuf::from(&g.config.clips_folder)) else {
                return IpcResponse::err("Daemon lock failed");
            };
            let db_path = AppConfig::app_data_dir().join("clips.db");
            let pruned = ClipLibrary::open(&db_path).and_then(|lib| lib.prune_all_missing_clips(&folder));
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            g.clips_dirty = true;
            match pruned {
                Ok(n) => {
                    if n > 0 {
                        g.push_event(format!("Library updated: {n} missing clip(s) removed"));
                    }
                    IpcResponse::ok_snapshot(g.snapshot(), None)
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::ScanExternalClips => {
            let clips_root = core
                .lock()
                .map(|g| PathBuf::from(&g.config.clips_folder))
                .unwrap_or_else(|_| rewind::config::default_clips_folder());
            let sources = scan_external_clip_sources(&clips_root);
            let mut resp = if let Ok(mut g) = core.lock() {
                IpcResponse::ok_snapshot(g.snapshot(), None)
            } else {
                IpcResponse::err("Daemon lock failed")
            };
            resp.external_sources = Some(sources);
            resp
        }
        IpcRequest::ImportExternalClips {
            folders,
            move_files,
        } => {
            let clips_root = {
                let Ok(g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                PathBuf::from(&g.config.clips_folder)
            };
            let paths: Vec<PathBuf> = folders.into_iter().map(PathBuf::from).collect();
            match import_external_clips(&paths, &clips_root, move_files) {
                Ok((imported, skipped)) => {
                    let Ok(mut g) = core.lock() else {
                        return IpcResponse::err("Daemon lock failed");
                    };
                    g.clips_dirty = true;
                    drop(g);
                    let sync_failed = !sync_library_folder(&clips_root);
                    let Ok(mut g) = core.lock() else {
                        return IpcResponse::err("Daemon lock failed");
                    };
                    let msg = if sync_failed {
                        format!("Imported {imported} clip(s) — library refresh failed, see log")
                    } else if skipped > 0 {
                        format!("Imported {imported} clip(s) ({skipped} already present)")
                    } else {
                        format!("Imported {imported} clip(s) into Rewind")
                    };
                    IpcResponse::ok_snapshot(g.snapshot(), Some(msg))
                }
                Err(e) => IpcResponse::err(e),
            }
        }
        request @ (IpcRequest::RetryEncoderFps | IpcRequest::KeepEncoderFps) => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            let done = g.capture_active
                && g.fps_control.lock().is_ok_and(|mut c| match request {
                    IpcRequest::RetryEncoderFps => c.retry(qpc_now_100ns()),
                    _ => c.keep(),
                });
            IpcResponse { ok: done, ..IpcResponse::ok_snapshot(g.snapshot(), None) }
        }
        IpcRequest::UploadClip { id } => match upload_to_cloud(core, stop, id, true) {
            Ok(url) => {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                IpcResponse::ok_snapshot(g.snapshot(), Some(url))
            }
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::RemoveCloudCopy { id, last_copy } => match remove_from_cloud(core, id, last_copy) {
            Ok(()) => {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                IpcResponse::ok_snapshot(g.snapshot(), None)
            }
            Err(e) => IpcResponse::err(e),
        },
        request @ (IpcRequest::CloudConnect
        | IpcRequest::CloudDisconnect
        | IpcRequest::CloudSetGoogleSecret { .. }) => {
            let Ok(cloud) = core.lock().map(|g| g.config.cloud.clone()) else {
                return IpcResponse::err("Daemon lock failed");
            };
            let (result, done) = match request {
                IpcRequest::CloudConnect => {
                    let keep_going = || {
                        !stop.load(Ordering::Acquire)
                            && core.lock().is_ok_and(|g| {
                                g.config.cloud.enabled && g.config.cloud.provider == cloud.provider
                            })
                    };
                    (rewind::cloud::connect(&cloud, &keep_going), "Connected")
                }
                IpcRequest::CloudSetGoogleSecret { secret } => {
                    (rewind::cloud::set_google_secret(&secret), "Key saved")
                }
                _ => (rewind::cloud::disconnect(&cloud), "Disconnected"),
            };
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            g.cloud_last_error = result.as_ref().err().cloned();
            match result {
                Ok(()) => IpcResponse::ok_snapshot(g.snapshot(), Some(done.to_owned())),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::GetProblemReport => {
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            let snapshot = g.snapshot();
            drop(g);
            IpcResponse::ok_problem_report(rewind::problem_report::collect(&snapshot))
        }
        IpcRequest::ShutdownDaemon => {
            if let Ok(g) = core.lock() {
                if g.recording_active.load(Ordering::Acquire) {
                    return IpcResponse::err("Cannot shut down while a recording is in progress");
                }
            }
            stop.store(true, Ordering::Release);
            let hwnd_val = TRAY_HWND.load(Ordering::Acquire);
            if hwnd_val != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(hwnd_val as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            IpcResponse {
                ok: true,
                message: Some("Daemon shutting down".to_owned()),
                picked_folder: None,
                snapshot: None,
                restarting: false,
                external_sources: None,
                problem_report: None,
            }
        }
    }
}

static CLOUD_UPLOAD: Mutex<()> = Mutex::new(());
static MANUAL_UPLOAD: AtomicBool = AtomicBool::new(false);
static CLOUD_CLEAN_SOON: AtomicBool = AtomicBool::new(false);

struct ManualUpload;

impl ManualUpload {
    fn begin() -> Option<Self> {
        (!MANUAL_UPLOAD.swap(true, Ordering::AcqRel)).then_some(Self)
    }
}

impl Drop for ManualUpload {
    fn drop(&mut self) {
        MANUAL_UPLOAD.store(false, Ordering::Release);
    }
}

fn cloud_may_work(g: &DaemonCore, manual: bool) -> bool {
    g.config.cloud.enabled
        && (manual || (g.active_game.is_none() && !g.recording_active.load(Ordering::Relaxed)))
}

fn upload_to_cloud(
    core: &Arc<Mutex<DaemonCore>>,
    stop: &AtomicBool,
    id: i64,
    manual: bool,
) -> Result<String, String> {
    let _asked = if manual {
        Some(ManualUpload::begin().ok_or("Another upload is still running")?)
    } else {
        None
    };
    let _alone = CLOUD_UPLOAD.lock().unwrap_or_else(|e| e.into_inner());
    let (cloud, percent, size) = {
        let mut g = core.lock().map_err(|_| "Daemon lock failed")?;
        let size = g.library.get_by_id(id)?.map_or(0, |c| c.size_bytes).max(1);
        g.cloud_percent.store(0, Ordering::Relaxed);
        g.cloud_uploading = Some(id);
        (g.config.cloud.clone(), g.cloud_percent.clone(), size)
    };
    let last_look = std::cell::Cell::new((Instant::now() - Duration::from_secs(1), true));
    let progress = |sent: u64| {
        percent.store((sent.saturating_mul(100) / size).min(99), Ordering::Relaxed);
        if stop.load(Ordering::Acquire) || (!manual && MANUAL_UPLOAD.load(Ordering::Acquire)) {
            return false;
        }
        if last_look.get().0.elapsed() >= Duration::from_millis(250) {
            let allowed = core.lock().is_ok_and(|g| {
                cloud_may_work(&g, manual)
                    && g.config.cloud.provider == cloud.provider
                    && (manual || g.config.cloud.auto_upload)
            });
            last_look.set((Instant::now(), allowed));
        }
        last_look.get().1
    };
    let result = rewind::cloud::provider(&cloud).and_then(|provider| {
        let library = ClipLibrary::open(&AppConfig::app_data_dir().join("clips.db"))?;
        rewind::cloud::upload_clip(&library, provider.as_ref(), id, &progress)
    });
    if let Ok(mut g) = core.lock() {
        g.cloud_uploading = None;
        g.clips_dirty = true;
        match &result {
            Ok(_) => {
                g.cloud_last_error = None;
                CLOUD_CLEAN_SOON.store(true, Ordering::Release);
            }
            Err(e) if e == rewind::cloud::PAUSED => {}
            Err(e) => {
                rewind::log::warn("cloud", &format!("upload of clip {id} failed: {e}"));
                g.cloud_last_error = Some(e.clone());
            }
        }
    }
    result
}

fn remove_from_cloud(core: &Arc<Mutex<DaemonCore>>, id: i64, last_copy: bool) -> Result<(), String> {
    let _asked = ManualUpload::begin().ok_or("Another upload is still running")?;
    let _alone = CLOUD_UPLOAD.lock().unwrap_or_else(|e| e.into_inner());
    let cloud = core.lock().map_err(|_| "Daemon lock failed")?.config.cloud.clone();
    let result = rewind::cloud::provider(&cloud).and_then(|provider| {
        let library = ClipLibrary::open(&AppConfig::app_data_dir().join("clips.db"))?;
        rewind::cloud::remove_copy(&library, provider.as_ref(), id, last_copy)
    });
    if let Err(e) = &result {
        rewind::log::warn("cloud", &format!("removing the cloud copy of clip {id} failed: {e}"));
    }
    core.lock().map_err(|_| "Daemon lock failed")?.clips_dirty = true;
    result
}

fn clean_up_cloud(core: &Arc<Mutex<DaemonCore>>, stop: &AtomicBool) -> Result<usize, String> {
    let _alone = CLOUD_UPLOAD.lock().unwrap_or_else(|e| e.into_inner());
    let cloud = core.lock().map_err(|_| "Daemon lock failed")?.config.cloud.clone();
    let provider = rewind::cloud::provider(&cloud)?;
    let library = ClipLibrary::open(&AppConfig::app_data_dir().join("clips.db"))?;
    let keep_going = || {
        !stop.load(Ordering::Acquire)
            && !MANUAL_UPLOAD.load(Ordering::Acquire)
            && core.lock().is_ok_and(|g| cloud_may_work(&g, false) && g.config.cloud == cloud)
    };
    let changed = rewind::cloud::clean_up(
        &library,
        provider.as_ref(),
        &cloud,
        reserved_exports_dir().as_deref(),
        unix_now_secs(),
        &keep_going,
        &rewind::win_ffi::move_to_recycle_bin,
    );
    if let Ok(mut g) = core.lock() {
        g.clips_dirty = true;
        g.last_disk_usage_scan = None;
    }
    changed
}

fn run_cloud_loop(core: Arc<Mutex<DaemonCore>>, stop: Arc<AtomicBool>) {
    const IDLE_FIRST: Duration = Duration::from_secs(10);
    const CLEAN_EVERY: Duration = Duration::from_secs(1800);
    const MOST_FAILURES: u32 = 3;
    let mut idle_since: Option<Instant> = None;
    let mut next_clean = Instant::now();
    let mut next_upload = Instant::now();
    let mut failures = std::collections::HashMap::<i64, u32>::new();
    let mut seen = rewind::config::CloudConfig::default();
    while !stop.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(500));
        let next = {
            let Ok(g) = core.lock() else {
                continue;
            };
            if !cloud_may_work(&g, false) {
                idle_since = None;
                continue;
            }
            if idle_since.get_or_insert_with(Instant::now).elapsed() < IDLE_FIRST {
                continue;
            }
            if seen != g.config.cloud {
                seen = g.config.cloud.clone();
                failures.clear();
                next_upload = Instant::now();
                next_clean = Instant::now();
            }
            if !rewind::cloud::is_connected(&seen) {
                continue;
            }
            if !seen.auto_upload || Instant::now() < next_upload {
                None
            } else {
                let given_up = |id| failures.get(&id).is_some_and(|n| *n >= MOST_FAILURES);
                let clips = g.library.list_active_clips().unwrap_or_default();
                rewind::cloud::next_auto_upload(&clips, &seen, unix_now_secs(), given_up)
            }
        };
        if let Some(id) = next {
            match upload_to_cloud(&core, &stop, id, false) {
                Ok(_) => {}
                Err(e) if e == rewind::cloud::PAUSED => {}
                Err(_) => {
                    let count = failures.entry(id).or_default();
                    *count += 1;
                    next_upload = Instant::now() + Duration::from_secs(300) * *count;
                }
            }
        } else {
            if next_upload <= Instant::now() {
                next_upload = Instant::now() + Duration::from_secs(5);
            }
            if CLOUD_CLEAN_SOON.swap(false, Ordering::AcqRel) || Instant::now() >= next_clean {
                next_clean = Instant::now() + CLEAN_EVERY;
                if let Err(e) = clean_up_cloud(&core, &stop) {
                    rewind::log::warn("cloud", &format!("clean-up stopped: {e}"));
                }
            }
        }
    }
}

fn run_foreground_poll_loop(core: Arc<Mutex<DaemonCore>>, stop: Arc<AtomicBool>) {
    let mut tracked_game_hwnd: Option<isize> = None;
    let mut ui_closed_for_game = false;
    let mut last_fg_poll = Instant::now() - Duration::from_millis(350);
    let mut switched_from_desktop = false;
    let mut last_game_exit_at: Option<Instant> = None;
    let mut last_disk_check = Instant::now();

    while !stop.load(Ordering::Acquire) {
        if last_disk_check.elapsed() >= Duration::from_secs(1) {
            last_disk_check = Instant::now();
            stop_recording_on_disk_problem(&core);
        }
        if take_foreground_changed() || last_fg_poll.elapsed() >= Duration::from_millis(350) {
            last_fg_poll = Instant::now();
            if let Some(ghwnd) = tracked_game_hwnd {
                if !is_window_alive(ghwnd) {
                    tracked_game_hwnd = None;
                    last_game_exit_at = Some(Instant::now());
                    if let Ok(mut g) = core.lock() {
                        g.active_game = None;
                        g.active_hwnd = None;
                        g.last_detected_game = None;
                    }
                    if ui_closed_for_game {
                        ui_closed_for_game = false;
                        open_ui_window();
                    }
                }
            }

            let (custom_games, ignored_games) = core
                .lock()
                .ok()
                .map(|g| (g.config.custom_games.clone(), g.config.ignored_games.clone()))
                .unwrap_or_default();
            let detected = detect_foreground_game(&custom_games, &ignored_games);
            stop_recording_of_closed_game(&core, detected.as_ref());
            if let Some(dg) = detected {
                let newly_detected = tracked_game_hwnd != Some(dg.hwnd);
                tracked_game_hwnd = Some(dg.hwnd);
                if newly_detected {
                    rewind::game_icons::queue_local_game_icon(&dg.display_name, dg.hwnd);
                }
                let in_exit_cooldown = last_game_exit_at
                    .map(|t| t.elapsed() < Duration::from_secs(2))
                    .unwrap_or(false);
                if let Ok(mut g) = core.lock() {
                    g.active_game = Some(dg.display_name.clone());
                    g.active_hwnd = Some(dg.hwnd);
                    g.last_detected_game = Some(dg.display_name);
                    if newly_detected
                        && g.config.auto_switch_to_game
                        && !g.recording_forced_desktop
                        && g.manual_source.as_deref() == Some("Desktop")
                    {
                        g.manual_source = None;
                        switched_from_desktop = true;
                    }
                    if newly_detected
                        && !in_exit_cooldown
                        && g.config.close_ui_on_game_launch
                        && !ui_closed_for_game
                        && is_rewind_ui_open()
                    {
                        g.auto_close_ui_counter += 1;
                        ui_closed_for_game = true;
                    }
                }
            } else if tracked_game_hwnd.is_none() {
                if let Ok(mut g) = core.lock() {
                    g.active_game = None;
                    g.active_hwnd = None;
                    g.last_detected_game = None;
                    if switched_from_desktop && g.recorded_game.is_none() {
                        g.manual_source = Some("Desktop".to_owned());
                        switched_from_desktop = false;
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn run_audio_capture_loop(
    core: Arc<Mutex<DaemonCore>>,
    stop: Arc<AtomicBool>,
    pkt_tx: std::sync::mpsc::SyncSender<Vec<rewind::ring_buffer::EncodedPacket>>,
) {
    let _mmcss_guard = unsafe {
        use windows::Win32::System::Threading::{
            AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, AvSetMmThreadPriority,
            GetCurrentThread, SetThreadPriority, AVRT_PRIORITY_NORMAL, THREAD_PRIORITY_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL);
        let task_w = to_wide_null("Pro Audio");
        let mut task_idx = 0_u32;
        let avrt = AvSetMmThreadCharacteristicsW(PCWSTR(task_w.as_ptr()), &mut task_idx).ok();
        if let Some(h) = avrt {
            let _ = AvSetMmThreadPriority(h, AVRT_PRIORITY_NORMAL);
        }
        struct MmcssGuard(Option<windows::Win32::Foundation::HANDLE>);
        impl Drop for MmcssGuard {
            fn drop(&mut self) {
                if let Some(h) = self.0 {
                    unsafe {
                        let _ = AvRevertMmThreadCharacteristics(h);
                    }
                }
            }
        }
        MmcssGuard(avrt)
    };

    let mut audio_mgr = AudioCaptureManager::new();
    let audio_levels = core.lock().ok().map(|g| g.audio_levels.clone());
    let audio_cues = core.lock().ok().map(|g| g.audio_cues.clone());
    let mut mono_buf: Vec<f32> = Vec::with_capacity(9600);
    let mut last_level_push = Instant::now()
        .checked_sub(Duration::from_millis(200))
        .unwrap_or_else(Instant::now);
    let mut last_cfg_refresh = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    let mut last_idle_app_scan = Instant::now()
        .checked_sub(Duration::from_secs(5))
        .unwrap_or_else(Instant::now);
    let mut cached_should_capture = false;
    let mut cached_cfg: Option<AppConfig> = None;

    while !stop.load(Ordering::Acquire) {
        let refresh_due = cached_cfg.is_none()
            || (cached_should_capture && last_cfg_refresh.elapsed() >= Duration::from_millis(200))
            || (!cached_should_capture && last_cfg_refresh.elapsed() >= Duration::from_millis(400));
        if refresh_due {
            let guard = if cached_cfg.is_some() && cached_should_capture {
                core.try_lock().ok()
            } else {
                core.lock().ok()
            };
            if let Some(g) = guard {
                let has_capture_source =
                    g.active_game.is_some() || g.manual_source.as_deref() == Some("Desktop");
                cached_should_capture = (g.config.replay_on
                    || g.recording_active.load(Ordering::Relaxed))
                    && has_capture_source;
                cached_cfg = Some(g.config.clone());
                last_cfg_refresh = Instant::now();
            } else if cached_cfg.is_none() {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        }

        let Some(cfg) = cached_cfg.as_ref() else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };

        if !cached_should_capture {
            audio_mgr.clear();
            if let Some(feed) = &audio_levels {
                feed.clear();
            }
            if let Some(cues) = &audio_cues {
                cues.clear();
            }
            last_level_push = Instant::now();
            let idle_scan_interval = if cfg.separate_audio_tracks {
                Duration::from_secs(10)
            } else {
                Duration::from_secs(30)
            };
            if last_idle_app_scan.elapsed() >= idle_scan_interval {
                let apps = enumerate_active_audio_apps();
                if let Ok(mut g) = core.try_lock() {
                    g.active_audio_apps = apps;
                }
                last_idle_app_scan = Instant::now();
            }
            thread::sleep(Duration::from_millis(200));
            continue;
        }

        let device_lost = audio_mgr.refresh_and_rebind(cfg, false);
        let fallback_warned = std::mem::take(&mut audio_mgr.audio_fallback_warned);
        let active_apps = audio_mgr.active_audio_apps();
        if let Ok(mut g) = core.try_lock() {
            if device_lost {
                g.push_event("Audio device disconnected — switched to default");
            }
            if fallback_warned {
                g.push_event(
                    "Game audio: per-app capture unavailable, using system audio for this session",
                );
            }
            if g.active_audio_apps != active_apps {
                g.active_audio_apps = active_apps.to_vec();
            }
        }

        let pkts = audio_mgr.drain_all(cfg, qpc_now_100ns());
        if !pkts.is_empty() {
            if let Some(cues) = &audio_cues {
                mono_buf.clear();
                for pkt in &pkts {
                    if pkt.track == PacketTrack::GameAudio {
                        for frame in pkt.data.as_chunks::<4>().0 {
                            let l = i16::from_le_bytes([frame[0], frame[1]]) as f32;
                            let r = i16::from_le_bytes([frame[2], frame[3]]) as f32;
                            mono_buf.push((l + r) * 0.5 / 32768.0);
                        }
                    }
                }
                if !mono_buf.is_empty() {
                    cues.push_samples(&mono_buf, auto_clip_now_secs());
                }
            }
            if let Some(feed) = &audio_levels {
                let mut sum_sq = 0.0_f64;
                let mut sample_count = 0_usize;
                for pkt in &pkts {
                    if pkt.track == PacketTrack::GameAudio {
                        for &[b0, b1] in pkt.data.as_chunks::<2>().0 {
                            let s = i16::from_le_bytes([b0, b1]) as f32 / 32768.0;
                            sum_sq += (s * s) as f64;
                            sample_count += 1;
                        }
                    }
                }
                if sample_count > 0 {
                    let rms = (sum_sq / sample_count as f64).sqrt() as f32;
                    feed.push_level(rms);
                    last_level_push = Instant::now();
                }
            }
            let _ = pkt_tx.try_send(pkts);
        }
        if let Some(feed) = &audio_levels {
            if last_level_push.elapsed() >= Duration::from_millis(100) {
                feed.push_level(0.0);
                last_level_push = Instant::now();
            }
        }

        audio_mgr.wait_for_audio_event(16);
    }
}

fn run_packet_sink_worker(
    packet_sink: Arc<Mutex<PacketSink>>,
    pkt_rx: std::sync::mpsc::Receiver<Vec<rewind::ring_buffer::EncodedPacket>>,
) {
    while let Ok(batch) = pkt_rx.recv() {
        if batch.is_empty() {
            continue;
        }
        if let Ok(mut sink) = packet_sink.lock() {
            let keep_replay = sink.keep_replay;
            for pkt in batch {
                if let Some(spooler) = &sink.recording_spooler {
                    spooler.push(pkt.clone());
                }
                if keep_replay {
                    sink.ring_buffer.push(pkt);
                }
            }
            sink.sync_stats();
        }
    }
}

type VideoSettings = (
    rewind::config::Resolution,
    u32,
    VideoCodec,
    rewind::config::RateControl,
    [u32; 3],
    EncoderPreference,
    rewind::config::SharpenLevel,
);

#[derive(Default)]
struct FpsReset {
    video: Option<(VideoSettings, usize)>,
    game_window: Option<isize>,
}

impl FpsReset {
    fn follow(&mut self, cfg: &AppConfig, game_window: Option<isize>, control: &SharedFpsControl) {
        let settings = (
            cfg.resolution,
            cfg.effective_fps(),
            cfg.codec,
            cfg.rate_control,
            [cfg.cqp_qp, cfg.bitrate_mbps, cfg.gop_secs],
            cfg.encoder_preference,
            cfg.capture_sharpen,
        );
        let video = Some((settings, cfg.desktop_monitor_index));
        let game_window = game_window.or(self.game_window);
        if (video, game_window) != (self.video, self.game_window) {
            *self = Self { video, game_window };
            Self::reset(control);
        }
    }

    fn capture_stopped(&mut self, control: &SharedFpsControl) {
        if self.video.is_some() {
            *self = Self::default();
            Self::reset(control);
        }
    }

    fn reset(control: &SharedFpsControl) {
        if let Ok(mut c) = control.lock() {
            c.reset();
        }
    }
}

struct EncoderLimit<S> {
    source: S,
    reached: Option<u64>,
    since: Instant,
    wait: Duration,
}

impl<S: PartialEq> EncoderLimit<S> {
    const FIRST_WAIT: Duration = Duration::from_secs(600);
    const LONGEST_WAIT: Duration = Duration::from_secs(4800);
    const RECORDING_PATIENCE_SECS: u32 = 30;

    fn after(old: Option<Self>, source: S, reached: u64, now: Instant) -> Self {
        let wait = match old {
            Some(old) if old.source != source => Self::FIRST_WAIT,
            Some(old) if old.reached.is_some() => old.wait,
            Some(old) if now - old.since < Self::FIRST_WAIT => (old.wait * 2).min(Self::LONGEST_WAIT),
            _ => Self::FIRST_WAIT,
        };
        Self { source, reached: Some(reached), since: now, wait }
    }

    fn reached_by(&self, source: &S) -> Option<u64> {
        self.reached.filter(|_| self.source == *source)
    }

    fn try_full_size_again(&mut self, source: &S, recording: bool, now: Instant) -> bool {
        let due = self.reached_by(source).is_some() && !recording && now - self.since >= self.wait;
        if due {
            self.reached = None;
            self.since = now;
        }
        due
    }

    fn shrink_now(overload: rewind::capture::Overload, recording: bool) -> bool {
        !recording || overload.lasted_secs >= Self::RECORDING_PATIENCE_SECS
    }
}

fn recording_size(
    recording: bool,
    locked: Option<(u32, u32)>,
    current: Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    if recording { locked.or(current) } else { None }
}

#[derive(Default)]
struct EncoderRetry {
    misses: u32,
    told: bool,
}

impl EncoderRetry {
    fn wait(&self) -> Duration {
        Duration::from_secs(1 << self.misses.clamp(1, 6))
    }

    fn keep_working<P>(&mut self, opened: Option<P>, has_encoder: impl Fn(&P) -> bool) -> Option<P> {
        let pipeline = opened?;
        if has_encoder(&pipeline) {
            *self = Self::default();
            return Some(pipeline);
        }
        self.misses += 1;
        None
    }
}

#[allow(clippy::type_complexity)]
fn run_capture_loop(core: Arc<Mutex<DaemonCore>>, stop: Arc<AtomicBool>) {
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, GetCurrentThread, SetPriorityClass, SetThreadPriority,
            NORMAL_PRIORITY_CLASS, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    rewind::log::info("capture", "video capture thread priority=ABOVE_NORMAL");
    let (packet_sink, screen_crops, fps_control) = loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        if let Ok(g) = core.lock() {
            break (g.packet_sink.clone(), g.screen_crops.clone(), g.fps_control.clone());
        }
        thread::sleep(Duration::from_millis(10));
    };

    let (pkt_tx, pkt_rx) = std::sync::mpsc::sync_channel::<Vec<rewind::ring_buffer::EncodedPacket>>(256);
    let sink_clone = packet_sink.clone();
    let sink_thread = thread::spawn(move || run_packet_sink_worker(sink_clone, pkt_rx));
    let audio_core = core.clone();
    let audio_stop = stop.clone();
    let audio_tx = pkt_tx.clone();
    let audio_thread = thread::spawn(move || run_audio_capture_loop(audio_core, audio_stop, audio_tx));

    let mut pipeline: Option<GpuCapturePipeline> = None;
    let mut active_video_cfg: Option<(
        u32,
        u32,
        u32,
        VideoCodec,
        rewind::config::RateControl,
        u32,
        u32,
        u32,
        rewind::config::EncoderPreference,
        rewind::config::SharpenLevel,
        (Option<isize>, i32, usize, bool),
    )> = None;
    let mut last_video_retry = Instant::now()
        .checked_sub(Duration::from_secs(35))
        .unwrap_or_else(Instant::now);
    let mut last_reinit_at = Instant::now()
        .checked_sub(Duration::from_secs(5))
        .unwrap_or_else(Instant::now);
    let mut pending_reinit_hint: Option<(u32, u32)> = None;
    let mut attempted_reinit_dims: Option<(u32, u32)> = None;
    let mut locked_size: Option<(u32, u32)> = None;
    let mut encoder_limit = None;
    let mut encoder_retry = EncoderRetry::default();
    let mut fps_reset = FpsReset::default();
    let mut monitor_hz = 0;

    let mut last_cfg_refresh = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    let mut cached_should_capture = false;
    let mut cached_recording_active = false;
    let recording_now = core.lock().map(|g| g.recording_active.clone()).unwrap_or_default();
    let mut was_recording = false;
    let mut cached_cfg: Option<AppConfig> = None;
    let mut cached_hw: Option<HardwareInfo> = None;
    let mut cached_hwnd: Option<isize> = None;
    let mut last_source_hwnd: Option<isize> = None;
    let _timer_guard = rewind::win_ffi::TimerPeriodGuard::acquire_1ms();
    rewind::win_ffi::boost_current_thread_priority();
    let pace_timer = HighResTimer::new();
    let mut pace_origin_qpc: i64 = 0;
    let mut pace_frame_count: u64 = 0;
    let mut pace_fps: u32 = 0;
    let mut empty_video_ticks: u32 = 0;
    let mut overshoot_ema_100ns: i64 = 2_000;
    while !stop.load(Ordering::Acquire) {
        if PROBE_ACTIVE.load(Ordering::Acquire) {
            pipeline = None;
            PROBE_CAPTURE_IDLE.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(50));
            continue;
        }
        PROBE_CAPTURE_IDLE.store(false, Ordering::Release);
        let refresh_due = if cached_cfg.is_none() {
            true
        } else if cached_should_capture {
            last_cfg_refresh.elapsed() >= Duration::from_millis(200)
        } else {
            last_cfg_refresh.elapsed() >= Duration::from_millis(400)
        };
        if refresh_due {
            let guard = if cached_cfg.is_some() && cached_should_capture {
                core.try_lock().ok()
            } else {
                core.lock().ok()
            };
            if let Some(mut g) = guard {
                let has_capture_source =
                    g.active_game.is_some() || g.manual_source.as_deref() == Some("Desktop");
                let rec_now = g.recording_active.load(Ordering::Relaxed);
                let active = (g.config.replay_on || rec_now) && has_capture_source;
                g.capture_active = active;
                cached_should_capture = active;
                cached_recording_active = rec_now;
                cached_cfg = Some(g.config.clone());
                cached_hw = Some(g.hardware.clone());
                g.capture_monitor_hz = if active && pipeline.is_some() { monitor_hz } else { 0 };
                cached_hwnd = if g.manual_source.as_deref() == Some("Desktop") {
                    None
                } else {
                    g.active_hwnd
                };
                if active {
                    fps_reset.follow(&g.config, cached_hwnd, &fps_control);
                } else {
                    fps_reset.capture_stopped(&fps_control);
                }
                last_cfg_refresh = Instant::now();
            } else if cached_cfg.is_none() {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        }

        let Some(cfg) = cached_cfg.as_ref() else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let Some(hw) = cached_hw.as_ref() else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };

        if !cached_should_capture {
            keystrokes::stop();
            if pipeline.is_some() {
                let why = if cfg.replay_on { "no game or Desktop source" } else { "replay switched off" };
                rewind::log::info("capture", &format!("capture stopped: {why}"));
                pipeline = None;
                pace_origin_qpc = 0;
                pace_frame_count = 0;
                if !cfg.replay_on {
                    encoder_limit = None;
                    active_video_cfg = None;
                    if let Ok(mut sink) = packet_sink.lock() {
                        sink.ring_buffer.clear();
                        sink.sync_stats();
                    }
                    rewind::win_ffi::trim_working_set();
                }
            } else if !cfg.replay_on {
                let had_buf = packet_sink
                    .lock()
                    .map(|mut sink| {
                        let had = !sink.ring_buffer.is_empty() || sink.ring_buffer.capacity() > 64;
                        if had {
                            sink.ring_buffer.clear();
                            sink.sync_stats();
                        }
                        had
                    })
                    .unwrap_or(false);
                if had_buf {
                    active_video_cfg = None;
                    rewind::win_ffi::trim_working_set();
                }
            }
            thread::sleep(Duration::from_millis(200));
            continue;
        }

        let (cw, ch) = cfg.resolution.dimensions().unwrap_or((0, 0));
        let vid_cfg = (
            cw,
            ch,
            cfg.effective_fps(),
            cfg.codec,
            cfg.rate_control,
            cfg.cqp_qp,
            cfg.bitrate_mbps,
            cfg.gop_secs,
            cfg.encoder_preference,
            cfg.capture_sharpen,
            (
                cached_hwnd,
                rewind::game_detector::capture_mode_token(cached_hwnd),
                if cached_hwnd.is_none() { cfg.desktop_monitor_index } else { 0 },
                cfg.stretch_to_16_9,
            ),
        );
        let settled = pipeline.as_ref().filter(|p| !p.wants_new_size());
        locked_size = recording_size(cached_recording_active, locked_size, settled.map(|p| (p.width, p.height)));
        if let Some(p) = &mut pipeline {
            p.lock_size(locked_size.is_some());
        }
        let format_changed = active_video_cfg.as_ref().is_some_and(|prev| {
            (prev.0, prev.1, prev.2, prev.3) != (cw, ch, cfg.effective_fps(), cfg.codec)
        });
        let vid_retry_due = last_video_retry.elapsed() >= encoder_retry.wait();
        if (pipeline.is_none() && vid_retry_due) || active_video_cfg != Some(vid_cfg) {
            if active_video_cfg != Some(vid_cfg) {
                encoder_retry = EncoderRetry::default();
            }
            if active_video_cfg.is_some() && active_video_cfg != Some(vid_cfg) {
                pending_reinit_hint = None;
                attempted_reinit_dims = None;
            }
            drop(pipeline.take());
            let new_game_window = cached_hwnd.is_some() && cached_hwnd != last_source_hwnd;
            last_source_hwnd = cached_hwnd;
            let mut budgeted_src = (0_u32, 0_u32);
            if let Ok(mut sink) = packet_sink.lock() {
                if new_game_window {
                    sink.ring_buffer.set_fresh_from(qpc_now_100ns());
                }
                if format_changed {
                    sink.ring_buffer.clear();
                }
                let cap_src = core
                    .try_lock()
                    .ok()
                    .map(|g| g.capture_dims)
                    .filter(|&(w, h)| w >= 2 && h >= 2)
                    .unwrap_or((1920, 1080));
                budgeted_src = cap_src;
                let (buf_secs, buf_bytes) = replay_budget(cfg, cap_src);
                sink.ring_buffer.set_budget(buf_secs, buf_bytes);
                sink.ring_buffer.preallocate();
                sink.sync_stats();
            }
            let mut hw = hw.clone();
            if let Some(rate) = encoder_limit.as_ref().and_then(|l: &EncoderLimit<_>| l.reached_by(&vid_cfg)) {
                hw.limit_encode_budget(rate);
            }
            let opened = GpuCapturePipeline::open_with_target_hint(
                cfg,
                &hw,
                cached_hwnd,
                pending_reinit_hint.take(),
                locked_size,
            );
            pipeline = encoder_retry.keep_working(opened, |p| p.has_hardware_encoder());
            if pipeline.is_none() {
                last_video_retry = Instant::now();
            }
            if encoder_retry.misses > 0 {
                rewind::log::warn(
                    "capture",
                    &format!("no hardware video encoder, next try in {} s", encoder_retry.wait().as_secs()),
                );
                if !encoder_retry.told {
                    if let Ok(mut g) = core.try_lock() {
                        g.push_event("No hardware video encoder available for this codec".to_owned());
                        encoder_retry.told = true;
                    }
                }
            }
            if let Some(p) = &mut pipeline {
                p.screen_tap = Some(ScreenTap::new(screen_crops.clone()));
                p.share_fps_control(fps_control.clone());
                monitor_hz = rewind::capture::captured_monitor_hz(cfg, cached_hwnd);
                let dims = (p.width, p.height);
                if dims != budgeted_src {
                    if let Ok(mut sink) = packet_sink.lock() {
                        let (buf_secs, buf_bytes) = replay_budget(cfg, dims);
                        sink.ring_buffer.set_budget(buf_secs, buf_bytes);
                        sink.ring_buffer.preallocate();
                        sink.sync_stats();
                    }
                }
                if let Ok(mut g) = core.try_lock() {
                    g.capture_dims = dims;
                    g.capture_codec = Some(p.active_codec);
                    if p.fps < p.asked_fps {
                        g.push_event(format!(
                            "Recording at {} fps: the video encoder refused {} fps",
                            p.fps, p.asked_fps
                        ));
                    }
                    if p.hdr_active {
                        g.push_event(
                            "HDR display detected — GPU HDR-to-SDR tone mapping active."
                                .to_owned(),
                        );
                    }
                    if let Some((w, h)) = p.shrunk_from() {
                        g.push_event(format!(
                            "Recording at {}x{}: the video encoder is too slow for {w}x{h} at {} fps",
                            dims.0, dims.1, p.fps
                        ));
                    }
                }
            }
            active_video_cfg = Some(vid_cfg);
            pace_origin_qpc = 0;
            pace_frame_count = 0;
        }

        if let Some(pipe) = &mut pipeline {
            pipe.colors = cfg.colors;
            pipe.keys = if cfg.keystrokes.enabled {
                Some((cfg.keystrokes, keystrokes::watch(cached_hwnd, cfg.keystrokes)))
            } else {
                keystrokes::stop();
                None
            };
            let recording = recording_now.load(Ordering::Relaxed);
            if recording && !was_recording {
                pipe.request_force_idr();
            }
            was_recording = recording;
            let vpkts = pipe.capture_and_encode_frame();
            if vpkts.iter().any(|p| p.track == PacketTrack::Video) {
                empty_video_ticks = 0;
                if pkt_tx.try_send(vpkts).is_err() {
                    pipe.request_force_idr();
                }
            } else {
                empty_video_ticks = empty_video_ticks.saturating_add(1);
            }
        }
        let overload = pipeline.as_mut().and_then(|p| p.overload.take());
        let retry_full_size = encoder_limit
            .as_mut()
            .is_some_and(|l| l.try_full_size_again(&vid_cfg, cached_recording_active, Instant::now()));
        let mut reopen = retry_full_size;
        if reopen {
            rewind::log::info("capture", "trying the full picture size again");
        }
        if let Some(rate) = overload
            .filter(|&o| EncoderLimit::<()>::shrink_now(o, cached_recording_active))
            .map(|o| o.reached_pixels_per_sec)
        {
            rewind::log::warn(
                "capture",
                &format!("the encoder only reaches {} Mpix/s, recording a smaller picture", rate / 1_000_000),
            );
            encoder_limit = Some(EncoderLimit::after(encoder_limit.take(), vid_cfg, rate, Instant::now()));
            locked_size = None;
            reopen = true;
        }
        if reopen {
            pipeline = None;
            active_video_cfg = None;
            last_video_retry = Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now);
        }
        if pipeline.as_ref().is_some_and(|p| p.wants_new_size())
            && last_reinit_at.elapsed() >= Duration::from_secs(2)
        {
            let target_dims = pipeline.as_ref().and_then(|p| p.reinit_dims);
            if target_dims.is_some() && target_dims == attempted_reinit_dims {
                if let Some(p) = &mut pipeline {
                    p.reinit_pending = false;
                }
            } else {
                attempted_reinit_dims = target_dims;
                pending_reinit_hint = target_dims;
                last_reinit_at = Instant::now();
                pipeline = None;
                active_video_cfg = None;
                last_video_retry = Instant::now()
                    .checked_sub(Duration::from_secs(5))
                    .unwrap_or_else(Instant::now);
            }
        }
        let idle_teardown_ticks = cfg.effective_fps().max(1).saturating_mul(300).max(18_000);
        if !cached_recording_active && empty_video_ticks >= idle_teardown_ticks {
            pipeline = None;
            active_video_cfg = None;
            empty_video_ticks = 0;
            last_video_retry = Instant::now();
        }

        let fps = pipeline.as_ref().map_or(cfg.effective_fps(), |p| p.active_fps()).max(1);
        let frame_interval_100ns = (10_000_000_i64) / (fps as i64);
        let now_qpc = qpc_now_100ns();
        if pace_origin_qpc == 0 || pace_fps != fps {
            pace_origin_qpc = now_qpc;
            pace_frame_count = 0;
            pace_fps = fps;
        }
        pace_frame_count += 1;
        let mut target_qpc =
            pace_origin_qpc + (((pace_frame_count as i128) * 10_000_000) / (fps as i128)) as i64;
        if target_qpc <= now_qpc - frame_interval_100ns * 4
            || target_qpc > now_qpc + frame_interval_100ns * 4
        {
            pace_origin_qpc = now_qpc;
            pace_frame_count = 0;
            target_qpc = now_qpc;
        }
        let spin_guard = if fps >= 55 {
            overshoot_ema_100ns.clamp(800, 2_200)
        } else {
            0
        };
        let rem_100ns = target_qpc - qpc_now_100ns();
        if rem_100ns > spin_guard + 500 {
            let sleep_100ns = rem_100ns - spin_guard;
            let before = qpc_now_100ns();
            if let Some(t) = &pace_timer {
                t.wait_100ns(sleep_100ns);
            } else {
                thread::sleep(Duration::from_micros((sleep_100ns / 10) as u64));
            }
            let actual = qpc_now_100ns() - before;
            let overshoot = (actual - sleep_100ns).clamp(0, 4_000);
            overshoot_ema_100ns = (overshoot_ema_100ns * 7 + overshoot) / 8;
        }
        if fps >= 55 {
            while qpc_now_100ns() < target_qpc {
                std::hint::spin_loop();
            }
        }
    }

    drop(pipeline);
    drop(pkt_tx);
    let _ = audio_thread.join();
    let _ = sink_thread.join();
}

static RAW_HOTKEY_BINDINGS: OnceLock<Mutex<Vec<(i32, u32, u32)>>> = OnceLock::new();
static RAW_KEY_STATE: OnceLock<Mutex<RawKeyState>> = OnceLock::new();
static HOTKEY_EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_HOTKEY_MS: [AtomicU64; 7] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn launch_snip_in_dir(dir: &std::path::Path) -> Result<u32, String> {
    let snip_exe = dir.join("rewind-snip.exe");
    if !snip_exe.exists() {
        let msg = format!(
            "Snipping Tool executable not found at {}",
            snip_exe.display()
        );
        rewind::log::error("daemon", &msg);
        return Err(
            "Snipping Tool (rewind-snip.exe) is missing from the installation folder. Re-run the installer to repair."
                .to_owned(),
        );
    }
    match rewind::win_ffi::spawn_rewind_program(&snip_exe) {
        Ok(pid) => {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
            }
            Ok(pid)
        }
        Err(e) => {
            let msg = format!("Failed to launch {}: {e}", snip_exe.display());
            rewind::log::error("daemon", &msg);
            Err(format!("Failed to launch Snipping Tool: {e}"))
        }
    }
}

fn launch_snip_process() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| {
        let msg = format!("Failed to resolve daemon executable path: {e}");
        rewind::log::error("daemon", &msg);
        msg
    })?;
    let dir = exe.parent().ok_or_else(|| {
        let msg = "Failed to resolve daemon installation folder".to_owned();
        rewind::log::error("daemon", &msg);
        msg
    })?;
    launch_snip_in_dir(dir).map(|_| ())
}

struct RawKeyState {
    mods: u32,
    down: [bool; 256],
}

impl Default for RawKeyState {
    fn default() -> Self {
        Self {
            mods: 0,
            down: [false; 256],
        }
    }
}

const RAW_MOUSE: u16 = 0x02;
const RAW_KEYBOARD: u16 = 0x06;

unsafe fn listen_to_raw_input(hwnd: HWND, usage: u16, wanted: bool) -> bool {
    let (flags, target) = if wanted { (RIDEV_INPUTSINK, hwnd) } else { (RIDEV_REMOVE, HWND::default()) };
    let rid = [RAWINPUTDEVICE {
        usUsagePage: 0x01,
        usUsage: usage,
        dwFlags: flags,
        hwndTarget: target,
    }];
    RegisterRawInputDevices(&rid, std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_ok()
}

const MOUSE_BUTTONS: [(u32, u32, u32); 3] = [
    (VK_MBUTTON.0 as u32, RI_MOUSE_BUTTON_3_DOWN, RI_MOUSE_BUTTON_3_UP),
    (VK_XBUTTON1.0 as u32, RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_4_UP),
    (VK_XBUTTON2.0 as u32, RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_BUTTON_5_UP),
];

fn mouse_buttons_in(flags: u16) -> impl Iterator<Item = (u32, bool)> {
    MOUSE_BUTTONS
        .into_iter()
        .flat_map(|(vk, down, up)| [(vk, true, down), (vk, false, up)])
        .filter(move |&(_, _, bit)| flags as u32 & bit != 0)
        .map(|(vk, down, _)| (vk, down))
}

unsafe fn held_mods() -> u32 {
    let held = |vk: u16| GetAsyncKeyState(vk as i32) < 0;
    let mut mods = 0;
    if held(VK_SHIFT.0) {
        mods |= MOD_SHIFT.0;
    }
    if held(VK_CONTROL.0) {
        mods |= MOD_CONTROL.0;
    }
    if held(VK_MENU.0) {
        mods |= MOD_ALT.0;
    }
    if held(VK_LWIN.0) || held(VK_RWIN.0) {
        mods |= MOD_WIN.0;
    }
    mods
}

fn push_to_talk_bind(cfg: &AppConfig) -> Option<(u32, u32)> {
    match cfg.mic_input_mode {
        MicInputMode::PushToTalk => parse_hotkey_combo(&cfg.hotkey_push_to_talk),
        MicInputMode::OpenMic => None,
    }
}

unsafe fn note_push_to_talk(hwnd: HWND, vk: u32, down: bool) {
    if PUSH_TO_TALK.key(vk, down, qpc_now_100ns(), || held_mods()) {
        let _ = SetTimer(hwnd, TIMER_PUSH_TO_TALK, 100, None);
    }
}

const TIMER_HOTKEY_POLL: usize = 101;
const TIMER_PUSH_TO_TALK: usize = 102;
static TAKEN_HOTKEYS: OnceLock<Mutex<Vec<(i32, u32, u32, String)>>> = OnceLock::new();
static TAKEN_POLL_DOWN: OnceLock<Mutex<[bool; 256]>> = OnceLock::new();
static TAKEN_RETRY_TICKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

unsafe fn register_all_hotkeys(hwnd: HWND, cfg: &AppConfig) {
    for id in [
        HK_ID_SAVE,
        HK_ID_MIC,
        HK_ID_TOGGLE_RECORDING,
        HK_ID_TOGGLE_REPLAY,
        HK_ID_SNIP,
        HK_ID_SNIP_WIN,
        HK_ID_SAVE_SECONDARY,
        HK_ID_APP,
    ] {
        let _ = UnregisterHotKey(hwnd, id);
    }
    let mut raw_list = Vec::with_capacity(5);
    let mut taken_list = Vec::new();
    let mod_mask = MOD_ALT.0 | MOD_CONTROL.0 | MOD_SHIFT.0 | MOD_WIN.0;
    let mut pairs: Vec<(i32, &str)> = vec![
        (HK_ID_APP, cfg.hotkey_toggle_app.as_str()),
        (HK_ID_SAVE, cfg.hotkey_save_clip.as_str()),
        (HK_ID_MIC, cfg.hotkey_toggle_mic.as_str()),
        (HK_ID_TOGGLE_RECORDING, cfg.hotkey_toggle_recording.as_str()),
        (HK_ID_TOGGLE_REPLAY, cfg.hotkey_toggle_replay.as_str()),
    ];
    if cfg.secondary_save_hotkey().is_some() {
        pairs.push((HK_ID_SAVE_SECONDARY, cfg.hotkey_save_clip_secondary.as_str()));
    }
    if cfg.snip_enabled {
        if cfg.snip_replace_win_shift_s {
            pairs.push((HK_ID_SNIP_WIN, "Win+Shift+S"));
        } else {
            pairs.push((HK_ID_SNIP, cfg.snip_hotkey.as_str()));
        }
    }
    for (id, combo) in pairs {
        if let Some((mods, vk)) = parse_hotkey_combo(combo) {
            if vk == 0 || vk >= 256 {
                continue;
            }
            let clean_mods = mods & mod_mask;
            raw_list.push((id, clean_mods, vk));
            if is_mouse_vk(vk) || is_solo_modifier_vk(vk) {
                continue;
            }
            if let Err(e) = RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(mods), vk) {
                rewind::log::warn(
                    "hotkeys",
                    &format!("hotkey \"{combo}\" held by another app ({e}); using fallback listener"),
                );
                taken_list.push((id, clean_mods, vk, combo.to_owned()));
            }
        }
    }
    let talk = push_to_talk_bind(cfg);
    PUSH_TO_TALK.bind(talk);
    bind_controller(cfg);
    let mouse = raw_list.iter().any(|&(_, _, vk)| is_mouse_vk(vk)) || talk.is_some_and(|(_, vk)| is_mouse_vk(vk));
    MOUSE_BOUND.store(mouse, Ordering::Release);
    if let Ok(mut tap) = SOLO_TAP.lock() {
        *tap = SoloTap::new();
    }
    if !listen_to_raw_input(hwnd, RAW_MOUSE, mouse) && mouse {
        rewind::log::warn("hotkeys", "mouse buttons cannot be used as hotkeys: raw input was refused");
    }
    let store = RAW_HOTKEY_BINDINGS.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut guard) = store.lock() {
        *guard = raw_list;
    }
    if let Some(raw_state) = RAW_KEY_STATE.get() {
        if let Ok(mut ks) = raw_state.lock() {
            ks.mods = 0;
            ks.down.fill(false);
        }
    }
    if let Some(down_store) = TAKEN_POLL_DOWN.get() {
        if let Ok(mut down) = down_store.lock() {
            down.fill(false);
        }
    }
    let has_taken = !taken_list.is_empty();
    let taken_store = TAKEN_HOTKEYS.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut guard) = taken_store.lock() {
        *guard = taken_list;
    }
    TAKEN_RETRY_TICKS.store(0, Ordering::Relaxed);
    if has_taken {
        let _ = SetTimer(hwnd, TIMER_HOTKEY_POLL, 50, None);
    } else {
        let _ = KillTimer(hwnd, TIMER_HOTKEY_POLL);
    }
}

const SOLO_TAP_MS: u32 = 400;
const ALT_GR_GAP_MS: u32 = 15;
const MOUSE_PRESS_OR_WHEEL: u16 = 0x0D55;
static SOLO_TAP: Mutex<SoloTap> = Mutex::new(SoloTap::new());
static MOUSE_BOUND: AtomicBool = AtomicBool::new(false);

struct SoloTap {
    down: [bool; 256],
    pressed: Option<(u32, u32)>,
}

impl SoloTap {
    const fn new() -> Self {
        Self { down: [false; 256], pressed: None }
    }

    fn key(&mut self, vk: u32, down: bool, now_ms: u32, held: impl Fn(u32) -> bool) -> Option<u32> {
        let was_down = std::mem::replace(&mut self.down[vk as usize], down);
        if !down {
            let (_, since) = self.pressed.take_if(|(pressed, _)| *pressed == vk)?;
            return (now_ms.wrapping_sub(since) < SOLO_TAP_MS).then_some(vk);
        }
        if was_down {
            return None;
        }
        let alt_gr = vk == VK_RMENU.0 as u32
            && self.pressed.is_some_and(|(pressed, since)| {
                pressed == VK_LCONTROL.0 as u32 && now_ms.wrapping_sub(since) <= ALT_GR_GAP_MS
            });
        let other_modifier = || {
            (0..256_u32).any(|other| {
                let modifier = is_solo_modifier_vk(other) || other == VK_LWIN.0 as u32 || other == VK_RWIN.0 as u32;
                other != vk && modifier && self.down[other as usize] && held(other)
            })
        };
        let alone = is_solo_modifier_vk(vk) && (alt_gr || !other_modifier());
        self.pressed = alone.then_some((vk, now_ms));
        None
    }

    fn mouse(&mut self, flags: u16, now_ms: u32) {
        self.pressed.take_if(|(_, since)| {
            flags & MOUSE_PRESS_OR_WHEEL != 0 || now_ms.wrapping_sub(*since) >= SOLO_TAP_MS
        });
    }
}

fn left_or_right(vk: u32, make_code: u16, extended: bool) -> Option<u32> {
    let side = |left: u16, right: u16, is_right: bool| Some(if is_right { right } else { left } as u32);
    match vk as u16 {
        x if x == VK_SHIFT.0 && extended => None,
        x if x == VK_SHIFT.0 => side(VK_LSHIFT.0, VK_RSHIFT.0, make_code == 0x36),
        x if x == VK_CONTROL.0 => side(VK_LCONTROL.0, VK_RCONTROL.0, extended),
        x if x == VK_MENU.0 => side(VK_LMENU.0, VK_RMENU.0, extended),
        _ => Some(vk),
    }
}

fn solo_hotkey_for(vk: u32) -> Option<i32> {
    let bindings = RAW_HOTKEY_BINDINGS.get()?.lock().ok()?;
    bindings.iter().find(|&&(_, mods, bound)| mods == 0 && bound == vk).map(|&(id, _, _)| id)
}

unsafe fn with_solo_tap<T>(hwnd: HWND, change: impl FnOnce(&mut SoloTap, u32) -> T) -> Option<T> {
    let watching = |tap: &SoloTap| tap.pressed.is_some_and(|(vk, _)| solo_hotkey_for(vk).is_some());
    let mut tap = SOLO_TAP.lock().ok()?;
    let before = watching(&tap);
    let result = change(&mut tap, GetMessageTime() as u32);
    let after = watching(&tap);
    if before != after && !MOUSE_BOUND.load(Ordering::Acquire) {
        listen_to_raw_input(hwnd, RAW_MOUSE, after);
    }
    Some(result)
}

fn hotkey_for(bindings: &[(i32, u32, u32)], mods: u32, vk: u32) -> Option<i32> {
    let bound_to = |wanted: u32| {
        bindings
            .iter()
            .find(|&&(_, req_mods, req_vk)| req_vk == vk && req_mods == wanted)
            .map(|&(id, _, _)| id)
    };
    bound_to(mods).or_else(|| bound_to(0).filter(|_| mods & MOD_WIN.0 == 0))
}

fn check_key_rising_edge(down: &mut [bool; 256], vk: u32, is_down: bool) -> bool {
    if vk == 0 || vk >= 255 {
        return false;
    }
    let was_down = down[vk as usize];
    down[vk as usize] = is_down;
    is_down && !was_down
}

unsafe fn poll_and_retry_taken_hotkeys(hwnd: HWND) {
    let Some(taken_store) = TAKEN_HOTKEYS.get() else {
        let _ = KillTimer(hwnd, TIMER_HOTKEY_POLL);
        return;
    };
    let async_mods = held_mods();
    let mut triggered = Vec::new();
    let do_retry = TAKEN_RETRY_TICKS
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(100);
    let down_store = TAKEN_POLL_DOWN.get_or_init(|| Mutex::new([false; 256]));
    if let (Ok(mut taken), Ok(mut down)) = (taken_store.lock(), down_store.lock()) {
        let bindings: Vec<(i32, u32, u32)> =
            taken.iter().map(|&(id, req_mods, vk, _)| (id, req_mods, vk)).collect();
        for &(_, _, vk) in &bindings {
            let is_down = vk > 0
                && vk < 256
                && (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0;
            if check_key_rising_edge(&mut down, vk, is_down) {
                triggered.extend(hotkey_for(&bindings, async_mods, vk));
            }
        }
        if do_retry {
            taken.retain(|&(id, req_mods, vk, ref combo)| {
                let mods = req_mods | 0x4000;
                if RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(mods), vk).is_ok() {
                    rewind::log::info("hotkeys", &format!("reclaimed hotkey \"{combo}\""));
                    false
                } else {
                    true
                }
            });
        }
        if taken.is_empty() {
            let _ = KillTimer(hwnd, TIMER_HOTKEY_POLL);
        }
    }
    for id in triggered {
        dispatch_hotkey_action(id);
    }
}

fn dispatch_hotkey_action(id: i32) {
    dispatch_bound_action(id, None);
}

fn dispatch_bound_action(id: i32, controller: Option<String>) {
    let slot_idx = match id {
        HK_ID_SAVE => 0,
        HK_ID_MIC => 1,
        HK_ID_TOGGLE_RECORDING => 2,
        HK_ID_TOGGLE_REPLAY => 3,
        HK_ID_SNIP | HK_ID_SNIP_WIN => 4,
        HK_ID_SAVE_SECONDARY => 5,
        HK_ID_APP => 6,
        _ => return,
    };
    let epoch = HOTKEY_EPOCH.get_or_init(Instant::now);
    let now_ms = epoch.elapsed().as_millis() as u64 + 1;
    let prev_ms = LAST_HOTKEY_MS[slot_idx].load(Ordering::Acquire);
    if prev_ms != 0 && now_ms.saturating_sub(prev_ms) < 250 {
        return;
    }
    if LAST_HOTKEY_MS[slot_idx]
        .compare_exchange(prev_ms, now_ms, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    match id {
        HK_ID_APP => toggle_ui(),
        HK_ID_SAVE | HK_ID_SAVE_SECONDARY => {
            let trigger_at = Instant::now();
            let source = match (id == HK_ID_SAVE, controller.is_some()) {
                (true,true) => ClipTriggerSource::Controller,
                (false,true) => ClipTriggerSource::ControllerSecondary,
                (true,false) => ClipTriggerSource::Hotkey,
                (false,false) => ClipTriggerSource::SecondaryHotkey,
            };
            if let Some(core) = TRAY_CORE.get() {
                let core_c = core.clone();
                thread::spawn(move || {
                    let hk_label = controller.unwrap_or_else(|| core_c
                        .lock()
                        .ok()
                        .map(|g| match source {
                            ClipTriggerSource::SecondaryHotkey => g.config.hotkey_save_clip_secondary.clone(),
                            _ => g.config.hotkey_save_clip.clone(),
                        })
                        .unwrap_or_else(|| "F8".to_owned()));
                    if let Err(err) = trigger_save_clip_with_source(
                        &core_c,
                        source,
                        Some(hk_label),
                        trigger_at,
                    ) {
                        if err.starts_with("Trigger cooldown active")
                            || err == "Save already in progress"
                        {
                            rewind::log::info("clip_trigger", &format!("hotkey save skipped: {err}"));
                        } else {
                            record_save_error(&core_c, "Save skipped", &err);
                        }
                    }
                });
            }
        }
        HK_ID_MIC => {
            let mut mic_cfg_opt: Option<(bool, AppConfig)> = None;
            if let Some(core) = TRAY_CORE.get() {
                if let Ok(mut g) = core.lock() {
                    g.config.mic_enabled = !g.config.mic_enabled;
                    let enabled = g.config.mic_enabled;
                    if !enabled {
                        PUSH_TO_TALK.close();
                    }
                    let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
                    let state_str = if enabled { "unmuted" } else { "muted" };
                    g.push_event(format!("Microphone {state_str}"));
                    mic_cfg_opt = Some((enabled, g.config.clone()));
                }
            }
            if let Some((enabled, scfg)) = mic_cfg_opt {
                play_cfg_sound(
                    &scfg,
                    if enabled {
                        SoundCueKind::MicUnmute
                    } else {
                        SoundCueKind::MicMute
                    },
                );
            }
        }
        HK_ID_TOGGLE_RECORDING => {
            if let Some(core) = TRAY_CORE.get() {
                std::thread::spawn(move || {
                    let _ = toggle_recording(core);
                });
            }
        }
        HK_ID_TOGGLE_REPLAY => {
            if let Some(core) = TRAY_CORE.get() {
                let mut replay_cfg = None;
                if let Ok(mut g) = core.lock() {
                    g.config.replay_on = !g.config.replay_on;
                    let on = g.config.replay_on;
                    let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
                    if let Ok(mut sink) = g.packet_sink.lock() {
                        sink.keep_replay = on;
                        if !on {
                            sink.ring_buffer.clear();
                            sink.sync_stats();
                        }
                    }
                    g.push_event(if on {
                        "Instant Replay turned On (hotkey)"
                    } else {
                        "Instant Replay turned Off (hotkey)"
                    });
                    replay_cfg = Some(g.config.clone());
                }
                if let Some(scfg) = replay_cfg {
                    play_cfg_sound(&scfg, SoundCueKind::ToggleReplay);
                }
            }
        }
        HK_ID_SNIP | HK_ID_SNIP_WIN => {
            if let Err(err_msg) = launch_snip_process() {
                if let Some(core) = TRAY_CORE.get() {
                    if let Ok(mut g) = core.lock() {
                        g.push_event(&err_msg);
                    }
                }
                show_tray_error_balloon("Snipping Tool Error", &err_msg);
            }
        }
        _ => {}
    }
}

unsafe fn handle_mouse_buttons(hwnd: HWND, flags: u16) {
    for (vk, down) in mouse_buttons_in(flags) {
        note_push_to_talk(hwnd, vk, down);
        if !down {
            continue;
        }
        let matched_id = RAW_HOTKEY_BINDINGS
            .get()
            .and_then(|bindings| bindings.lock().ok())
            .and_then(|list| hotkey_for(&list, held_mods(), vk));
        if let Some(id) = matched_id {
            dispatch_hotkey_action(id);
        }
    }
}

unsafe fn handle_raw_input(hwnd: HWND, lparam: LPARAM) {
    // One RAWINPUT holds any keyboard packet, so a single fixed-size read is
    // enough and avoids the usual two-call size negotiation.
    let mut raw: RAWINPUT = std::mem::zeroed();
    let hdr_sz = std::mem::size_of::<RAWINPUTHEADER>() as u32;
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    let copied = GetRawInputData(
        HRAWINPUT(lparam.0 as *mut _),
        RID_INPUT,
        Some(&mut raw as *mut _ as *mut core::ffi::c_void),
        &mut size,
        hdr_sz,
    );
    if copied == u32::MAX || copied < hdr_sz {
        return;
    }
    if raw.header.dwType == RIM_TYPEMOUSE.0 {
        let flags = raw.data.mouse.Anonymous.Anonymous.usButtonFlags;
        let _ = with_solo_tap(hwnd, |tap, now| tap.mouse(flags, now));
        if flags != 0 {
            handle_mouse_buttons(hwnd, flags);
        }
        return;
    }
    if raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return;
    }
    let kb = raw.data.keyboard;
    let vk = kb.VKey as u32;
    if vk == 0 || vk >= 255 {
        return;
    }
    let is_up = (kb.Flags as u32 & RI_KEY_BREAK) != 0;
    keystrokes::note_key(vk, kb.MakeCode, !is_up);
    note_push_to_talk(hwnd, vk, !is_up);
    if let Some(sided) = left_or_right(vk, kb.MakeCode, kb.Flags as u32 & RI_KEY_E0 != 0) {
        if sided != vk {
            note_push_to_talk(hwnd, sided, !is_up);
        }
        let held = |vk: u32| GetAsyncKeyState(vk as i32) < 0;
        let tapped = with_solo_tap(hwnd, |tap, now| tap.key(sided, !is_up, now, held)).flatten();
        if let Some(id) = tapped.and_then(solo_hotkey_for) {
            dispatch_hotkey_action(id);
        }
    }
    let mod_bit = if vk == VK_SHIFT.0 as u32 || vk == VK_LSHIFT.0 as u32 || vk == VK_RSHIFT.0 as u32 {
        Some(MOD_SHIFT.0)
    } else if vk == VK_CONTROL.0 as u32 || vk == VK_LCONTROL.0 as u32 || vk == VK_RCONTROL.0 as u32 {
        Some(MOD_CONTROL.0)
    } else if vk == VK_MENU.0 as u32 || vk == VK_LMENU.0 as u32 || vk == VK_RMENU.0 as u32 {
        Some(MOD_ALT.0)
    } else if vk == VK_LWIN.0 as u32 || vk == VK_RWIN.0 as u32 {
        Some(MOD_WIN.0)
    } else {
        None
    };

    let state = RAW_KEY_STATE.get_or_init(|| Mutex::new(RawKeyState::default()));
    let mut matched_id = None;
    if let Ok(mut ks) = state.lock() {
        if let Some(bit) = mod_bit {
            ks.down[vk as usize] = !is_up;
            let still_down = match bit {
                x if x == MOD_SHIFT.0 => {
                    ks.down[VK_SHIFT.0 as usize]
                        || ks.down[VK_LSHIFT.0 as usize]
                        || ks.down[VK_RSHIFT.0 as usize]
                }
                x if x == MOD_CONTROL.0 => {
                    ks.down[VK_CONTROL.0 as usize]
                        || ks.down[VK_LCONTROL.0 as usize]
                        || ks.down[VK_RCONTROL.0 as usize]
                }
                x if x == MOD_ALT.0 => {
                    ks.down[VK_MENU.0 as usize]
                        || ks.down[VK_LMENU.0 as usize]
                        || ks.down[VK_RMENU.0 as usize]
                }
                _ => ks.down[VK_LWIN.0 as usize] || ks.down[VK_RWIN.0 as usize],
            };
            if still_down {
                ks.mods |= bit;
            } else {
                ks.mods &= !bit;
            }
        } else if is_up {
            ks.down[vk as usize] = false;
        } else {
            let was_down = ks.down[vk as usize];
            ks.down[vk as usize] = true;
            if !was_down {
                let async_mods = held_mods();
                ks.mods &= async_mods;
                if let Some(bindings) = RAW_HOTKEY_BINDINGS.get() {
                    if let Ok(list) = bindings.lock() {
                        matched_id = hotkey_for(&list, async_mods, vk);
                    }
                }
            }
        }
    }
    if let Some(id) = matched_id {
        dispatch_hotkey_action(id);
    }
}

static TRAY_CORE: OnceLock<Arc<Mutex<DaemonCore>>> = OnceLock::new();
static OVERLAY_HANDLE: OnceLock<Mutex<Option<rewind::overlay::OverlayHandle>>> = OnceLock::new();

fn show_tray_info_balloon(title: &str, body: &str) {
    let hwnd_val = TRAY_HWND.load(Ordering::Acquire);
    if hwnd_val == 0 {
        return;
    }
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(hwnd_val as *mut _),
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO | NIIF_NOSOUND,
        ..Default::default()
    };
    for (i, ch) in title.encode_utf16().take(63).enumerate() {
        nid.szInfoTitle[i] = ch;
    }
    for (i, ch) in body.encode_utf16().take(255).enumerate() {
        nid.szInfo[i] = ch;
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn format_medal_saved_title(secs: u64) -> String {
    let s = secs.max(1);
    let (text, count) = if s >= 60 && s.is_multiple_of(60) {
        ("Saved the last {}m", s / 60)
    } else {
        ("Saved the last {}s", s)
    };
    native(text).replace("{}", &count.to_string())
}

fn clip_saved_details(secs: u64, size_mb: f64) -> String {
    native("{}s · {} MB")
        .replacen("{}", &secs.to_string(), 1)
        .replacen("{}", &format!("{size_mb:.1}"), 1)
}

fn show_overlay_toast(title: &str, subtitle: Option<String>, dot_rgb: [u8; 3]) {
    if let Some(m) = OVERLAY_HANDLE.get() {
        if let Ok(g) = m.lock() {
            if let Some(h) = g.as_ref() {
                h.show(native(title), subtitle.map(|s| native_message(&s)), dot_rgb);
            }
        }
    }
}

fn overlay_update_config(cfg: &rewind::config::OverlayConfig) {
    if let Some(m) = OVERLAY_HANDLE.get() {
        if let Ok(g) = m.lock() {
            if let Some(h) = g.as_ref() {
                h.update_config(cfg.clone());
            }
        }
    }
}
static TRAY_STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static TRAY_HICON: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_WTSSESSION_CHANGE {
        match wparam.0 {
            7 | 2 | 4 => { SESSION_LOCKED.store(true, Ordering::Release); PUSH_TO_TALK.close(); }
            8 | 1 | 3 => SESSION_LOCKED.store(false, Ordering::Release),
            _ => {}
        }
    }
    if msg == WM_TRAY_ICON {
        let mouse_msg = lparam.0 as u32;
        if mouse_msg == WM_LBUTTONDBLCLK {
            open_ui_window();
            return LRESULT(0);
        } else if mouse_msg == WM_RBUTTONUP {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            if let Ok(menu) = CreatePopupMenu() {
                let is_rec = TRAY_CORE
                    .get()
                    .and_then(|c| c.try_lock().ok())
                    .is_some_and(|g| g.recording_active.load(Ordering::Relaxed));
                let open_w = to_wide_null(native("Open Rewind"));
                let save_w = to_wide_null(native("Save Clip Now"));
                let rec_w = to_wide_null(native(if is_rec {
                    "Stop Recording"
                } else {
                    "Start Recording"
                }));
                let toggle_w = to_wide_null(native("Toggle Replay On/Off"));
                let exit_w = to_wide_null(native("Exit Rewind Daemon"));
                let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN_UI, PCWSTR(open_w.as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, MENU_SAVE_CLIP, PCWSTR(save_w.as_ptr()));
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    MENU_TOGGLE_RECORDING,
                    PCWSTR(rec_w.as_ptr()),
                );
                let _ = AppendMenuW(menu, MF_STRING, MENU_TOGGLE_REPLAY, PCWSTR(toggle_w.as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT_DAEMON, PCWSTR(exit_w.as_ptr()));

                let _ = SetForegroundWindow(hwnd);
                let direction = if native_is_rtl() {
                    windows::Win32::UI::WindowsAndMessaging::TPM_LAYOUTRTL
                } else {
                    TPM_LEFTALIGN
                };
                let cmd = TrackPopupMenu(
                    menu,
                    direction | TPM_BOTTOMALIGN | windows::Win32::UI::WindowsAndMessaging::TPM_RETURNCMD,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    None,
                );
                let _ = DestroyMenu(menu);

                match cmd.0 as usize {
                    MENU_OPEN_UI => open_ui_window(),
                    MENU_SAVE_CLIP => {
                        if let Some(core) = TRAY_CORE.get() {
                            let trigger_at = Instant::now();
                            std::thread::spawn(move || {
                                if let Err(err) = trigger_save_clip_with_source(
                                    core,
                                    ClipTriggerSource::ManualUi,
                                    Some("tray_menu".to_owned()),
                                    trigger_at,
                                ) {
                                    record_save_error(core, "Save skipped", &err);
                                }
                            });
                        }
                    }
                    MENU_TOGGLE_RECORDING => {
                        if let Some(core) = TRAY_CORE.get() {
                            std::thread::spawn(move || {
                                let _ = toggle_recording(core);
                            });
                        }
                    }
                    MENU_TOGGLE_REPLAY => {
                        if let Some(core) = TRAY_CORE.get() {
                            std::thread::spawn(move || {
                                if let Ok(mut g) = core.lock() {
                                    let on = !g.config.replay_on;
                                    g.config.replay_on = on;
                                    let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
                                    if let Ok(mut sink) = g.packet_sink.lock() {
                                        sink.keep_replay = on;
                                        if !on {
                                            sink.ring_buffer.clear();
                                            sink.sync_stats();
                                        }
                                    }
                                    if !on {
                                        g.capture_active = false;
                                    }
                                    g.push_event(if on {
                                        "Instant Replay enabled"
                                    } else {
                                        "Instant Replay paused"
                                    });
                                }
                            });
                        }
                    }
                    MENU_EXIT_DAEMON => {
                        if let Some(stop) = TRAY_STOP.get() {
                            stop.store(true, Ordering::Release);
                        }
                        PostQuitMessage(0);
                    }
                    _ => {}
                }
            }
            return LRESULT(0);
        }
    }
    let taskbar_msg = TASKBAR_CREATED_MSG.load(Ordering::Acquire);
    if taskbar_msg != 0 && msg == taskbar_msg {
        let raw = TRAY_HICON.load(Ordering::Acquire);
        let hicon = if raw != 0 {
            windows::Win32::UI::WindowsAndMessaging::HICON(raw as *mut _)
        } else {
            LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
        };
        let nid = build_tray_nid(hwnd, hicon);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        return LRESULT(0);
    } else if msg == WM_UPDATE_TRAY_ICON {
        if let Some(core) = TRAY_CORE.get() {
            let accent = core.lock().ok().map(|g| g.config.effective_accent_color());
            if let Some(accent) = accent {
                let rgba = render_icon_rgba(accent, 64);
                if let Some(hicon) = create_hicon_from_rgba(&rgba, 64, 64) {
                    let nid = build_tray_nid(hwnd, hicon);
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                    let prev = TRAY_HICON.swap(hicon.0 as isize, Ordering::AcqRel);
                    if prev != 0 {
                        destroy_hicon(windows::Win32::UI::WindowsAndMessaging::HICON(
                            prev as *mut _,
                        ));
                    }
                }
            }
        }
        return LRESULT(0);
    } else if msg == WM_TIMER && wparam.0 == TIMER_HOTKEY_POLL {
        poll_and_retry_taken_hotkeys(hwnd);
        return LRESULT(0);
    } else if msg == WM_TIMER && wparam.0 == TIMER_PUSH_TO_TALK {
        if !PUSH_TO_TALK.still_held(qpc_now_100ns(), |vk| GetAsyncKeyState(vk as i32) < 0) {
            let _ = KillTimer(hwnd, TIMER_PUSH_TO_TALK);
        }
        return LRESULT(0);
    } else if msg == WM_HOTKEY {
        let _ = with_solo_tap(hwnd, |tap, _| tap.pressed = None);
        dispatch_hotkey_action(wparam.0 as i32);
        return LRESULT(0);
    } else if msg == WM_INPUT {
        handle_raw_input(hwnd, lparam);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    } else if msg == WM_REBIND_HOTKEYS {
        if let Some(core) = TRAY_CORE.get() {
            let cfg = core.lock().ok().map(|g| g.config.clone());
            if let Some(cfg) = cfg {
                register_all_hotkeys(hwnd, &cfg);
            }
        }
        return LRESULT(0);
    } else if msg == WM_CLOSE || msg == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn main() {
    rewind::win_ffi::harden_dll_search_order();
    rewind::win_ffi::enable_per_monitor_dpi_awareness();
    let is_restart = std::env::args().any(|a| a == "--restart");

    // Always run at the user's normal integrity level: never self-elevate or
    // prompt for UAC. Windows UIPI still blocks hotkeys while an elevated
    // window has focus, which is the accepted tradeoff for running without
    // administrator rights.

    let mutex_name = to_wide_null("Local\\RewindCaptureDaemonSingleton");
    let mutex_handle = unsafe {
        let mut acquired = None;
        let max_attempts = if is_restart { 100 } else { 1 };
        for attempt in 0..max_attempts {
            let h = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr()));
            if windows::Win32::Foundation::GetLastError() == ERROR_ALREADY_EXISTS {
                if let Ok(handle) = h {
                    let _ = CloseHandle(handle);
                }
                if attempt + 1 < max_attempts {
                    thread::sleep(Duration::from_millis(100));
                }
            } else {
                acquired = h.ok();
                break;
            }
        }
        let Some(h) = acquired else {
            return;
        };
        h
    };

    rewind::log::install_panic_hook("rewind-daemon");
    rewind::log::info("daemon", "rewind-daemon starting");

    let Some(imported_data) = import_other_version_or_ask(&AppConfig::app_data_dir()) else {
        return;
    };
    let core = Arc::new(Mutex::new(DaemonCore::new()));
    if let Ok(g) = core.lock() {
        set_native_lang(g.config.language);
        let ov = rewind::overlay::OverlayHandle::spawn(
            g.config.effective_overlay_config(),
            Some(std::sync::Arc::new(show_tray_info_balloon)),
        );
        let _ = OVERLAY_HANDLE.set(Mutex::new(Some(ov)));
    }
    let stop = Arc::new(AtomicBool::new(false));
    {
        let boot_core = core.clone();
        let daemon_started = unix_now_secs();
        thread::spawn(move || {
            let folder = match boot_core.lock() {
                Ok(g) => PathBuf::from(&g.config.clips_folder),
                Err(_) => return,
            };
            if sync_library_folder(&folder) {
                if let Ok(mut g) = boot_core.lock() {
                    g.clips_dirty = true;
                }
            }
            let folders: std::collections::BTreeSet<PathBuf> = boot_core
                .lock()
                .map(|g| g.library.folders_with_clips())
                .unwrap_or_default()
                .into_iter()
                .chain([folder])
                .collect();
            let leftovers = folders
                .iter()
                .flat_map(|folder| leftover_recordings(folder))
                .filter(|left| left.started_unix < daemon_started)
                .collect();
            recover_leftover_recordings(&boot_core, leftovers);
            rewind::updater::remove_old_installers(
                &rewind::updater::updates_dir(),
                Duration::from_secs(3600),
            );
        });
    }

    let _ = TRAY_CORE.set(core.clone());
    let _ = TRAY_STOP.set(stop.clone());

    let _fg_hook = install_foreground_hook();

    // Migrate any legacy elevated startup task to the per-user Run key, and
    // make sure the startup entry matches the persisted setting on every start.
    if let Ok(exe) = std::env::current_exe() {
        let (start_win, snip_win_override) = core
            .lock()
            .ok()
            .map(|g| {
                (
                    g.config.start_with_windows,
                    g.config.snip_enabled && g.config.snip_replace_win_shift_s,
                )
            })
            .unwrap_or((false, false));
        if !is_packaged() || (imported_data && start_win) {
            if let Err(e) = set_start_with_windows(start_win, &exe) {
                rewind::log::warn("startup", &e);
            }
        }
        if is_packaged() {
            store_windows_startup_state(&core);
        }
        if snip_win_override {
            let _ = set_win_shift_s_disabled(true);
        }
    }

    fn spawn_supervised<F>(
        name: &'static str,
        stop: Arc<AtomicBool>,
        mut body: F,
    ) -> thread::JoinHandle<()>
    where
        F: FnMut() + Send + 'static,
    {
        thread::spawn(move || {
            let mut backoff_ms = 250_u64;
            while !stop.load(Ordering::Acquire) {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut body));
                if stop.load(Ordering::Acquire) {
                    break;
                }
                match res {
                    Ok(()) => {
                        rewind::log::warn(
                            "supervisor",
                            &format!("worker '{name}' exited unexpectedly; restarting in {backoff_ms} ms"),
                        );
                    }
                    Err(payload) => {
                        let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                            (*s).to_owned()
                        } else if let Some(s) = payload.downcast_ref::<String>() {
                            s.clone()
                        } else {
                            "non-string panic".to_owned()
                        };
                        rewind::log::error(
                            "supervisor",
                            &format!("worker '{name}' panicked ({msg}); restarting in {backoff_ms} ms"),
                        );
                    }
                }
                thread::sleep(Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(5_000);
            }
        })
    }

    let fg_core = core.clone();
    let fg_stop = stop.clone();
    let fg_thread = spawn_supervised("foreground_poll", stop.clone(), move || {
        run_foreground_poll_loop(fg_core.clone(), fg_stop.clone());
    });

    let needs_initial_probe = core
        .lock()
        .is_ok_and(|g| !g.hardware.encode_budgets.measured());
    if needs_initial_probe {
        PROBE_ACTIVE.store(true, Ordering::Release);
        let probe_core = core.clone();
        let probe_stop = stop.clone();
        thread::spawn(move || run_initial_probe(&probe_core, &probe_stop));
    }

    let cap_core = core.clone();
    let cap_stop = stop.clone();
    let cap_thread = spawn_supervised("capture_encode", stop.clone(), move || {
        run_capture_loop(cap_core.clone(), cap_stop.clone());
    });

    let prune_core = core.clone();
    let prune_stop = stop.clone();
    let prune_thread = spawn_supervised("library_prune", stop.clone(), move || {
        let mut prev_missing = std::collections::HashSet::new();
        let db_path = AppConfig::app_data_dir().join("clips.db");
        while !prune_stop.load(Ordering::Acquire) {
            for _ in 0..60 {
                if prune_stop.load(Ordering::Acquire) {
                    return;
                }
                thread::sleep(Duration::from_secs(1));
            }
            let clips_root = match prune_core.lock() {
                Ok(g) => PathBuf::from(&g.config.clips_folder),
                Err(_) => continue,
            };
            if let Ok(lib) = ClipLibrary::open(&db_path) {
                let n = lib
                    .prune_missing_clips_confirmed(&clips_root, &mut prev_missing)
                    .unwrap_or(0);
                let all_missing = lib.all_clips_missing_count(&clips_root);
                if let Ok(mut g) = prune_core.lock() {
                    g.all_clips_missing = all_missing;
                    if n > 0 {
                        g.clips_dirty = true;
                        g.push_event(format!("Library updated: {n} missing clip(s) removed"));
                    }
                }
            }
        }
    });

    let ipc_core = core.clone();
    let ipc_stop = stop.clone();
    let ipc_thread = spawn_supervised("ipc_pipe", stop.clone(), move || {
        run_pipe_server(PIPE_NAME, &ipc_stop, |req| {
            handle_ipc_request(req, &ipc_core, &ipc_stop)
        });
    });

    let rpc_core = core.clone();
    let rpc_stop = stop.clone();
    let rpc_thread = spawn_supervised("discord_rpc", stop.clone(), move || {
        run_discord_rpc_loop(rpc_core.clone(), rpc_stop.clone());
    });

    let ac_core = core.clone();
    let ac_stop = stop.clone();
    let auto_clip_thread = spawn_supervised("auto_clip", stop.clone(), move || {
        run_auto_clip_loop(ac_core.clone(), ac_stop.clone());
    });

    let sd_core = core.clone();
    let sd_stop = stop.clone();
    let screen_detect_thread = spawn_supervised("screen_detect", stop.clone(), move || {
        run_screen_detect_loop(sd_core.clone(), sd_stop.clone());
    });

    let cloud_core = core.clone();
    let cloud_stop = stop.clone();
    spawn_supervised("cloud", stop.clone(), move || {
        run_cloud_loop(cloud_core.clone(), cloud_stop.clone());
    });

    rewind::win_ffi::trim_working_set();

    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls_name = to_wide_null("RewindTrayHostWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        let title_w = to_wide_null("Rewind Capture Daemon");
        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default();
        TRAY_HWND.store(hwnd.0 as isize, Ordering::Release);
        let _ = windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(hwnd, windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION);
        if stop.load(Ordering::Acquire) {
            PostQuitMessage(0);
        }

        let init_cfg = core.lock().ok().map(|g| g.config.clone());
        if let Some(cfg) = &init_cfg {
            register_all_hotkeys(hwnd, cfg);
        }
        listen_to_raw_input(hwnd, RAW_KEYBOARD, true);
        sync_voice_trigger(&core);
        let init_accent = init_cfg
            .as_ref()
            .map(|c| c.effective_accent_color())
            .unwrap_or_else(|| rewind::config::AccentColor::Blue.color());
        let init_rgba = render_icon_rgba(init_accent, 64);
        let init_hicon = match create_hicon_from_rgba(&init_rgba, 64, 64) {
            Some(h) => {
                TRAY_HICON.store(h.0 as isize, Ordering::Release);
                h
            }
            None => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        };

        let tb_w = to_wide_null("TaskbarCreated");
        let tb_msg = RegisterWindowMessageW(PCWSTR(tb_w.as_ptr()));
        TASKBAR_CREATED_MSG.store(tb_msg, Ordering::Release);

        let nid = build_tray_nid(hwnd, init_hicon);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        let mut msg = MSG::default();
        while !stop.load(Ordering::Acquire) && GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        for id in [
            HK_ID_SAVE,
            HK_ID_MIC,
            HK_ID_TOGGLE_RECORDING,
            HK_ID_TOGGLE_REPLAY,
            HK_ID_SNIP,
            HK_ID_SNIP_WIN,
            HK_ID_SAVE_SECONDARY,
        HK_ID_APP,
        ] {
            let _ = UnregisterHotKey(hwnd, id);
        }
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        let prev_icon = TRAY_HICON.swap(0, Ordering::AcqRel);
        if prev_icon != 0 {
            destroy_hicon(windows::Win32::UI::WindowsAndMessaging::HICON(
                prev_icon as *mut _,
            ));
        }
    }

    stop.store(true, Ordering::Release);
    if let Some(m) = OVERLAY_HANDLE.get() {
        if let Ok(mut g) = m.lock() {
            if let Some(mut h) = g.take() {
                h.shutdown();
            }
        }
    }
    let _ = cap_thread.join();
    let _ = fg_thread.join();
    let voice_trigger = core.lock().ok().map(|g| g.voice_trigger.clone());
    if let Some(Ok(mut voice_trigger)) = voice_trigger.as_ref().map(|v| v.lock()) {
        voice_trigger.stop();
    }
    if let Ok(mut g) = core.lock() {
        if let Some((spooler, target, cfg, dims)) = stop_recording_locked(&mut g) {
            drop(g);
            spawn_finalize_recording(&core, spooler, target, cfg, dims);
        }
    }
    let _ = ipc_thread.join();
    let _ = rpc_thread.join();
    let _ = auto_clip_thread.join();
    let _ = screen_detect_thread.join();
    let _ = prune_thread.join();
    let pending: Vec<thread::JoinHandle<()>> = core
        .lock()
        .map(|mut g| std::mem::take(&mut g.pending_finalizers))
        .unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(120);
    for h in pending {
        while !h.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        if h.is_finished() {
            let _ = h.join();
        } else {
            rewind::log::warn("daemon", "Finalizer timed out during shutdown");
        }
    }
    unsafe {
        let _ = CloseHandle(mutex_handle);
    }
}

fn run_discord_rpc_loop(core: Arc<Mutex<DaemonCore>>, stop: Arc<AtomicBool>) {
    let mut client = DiscordRpcClient::new();
    let mut start_unix = unix_now_secs();
    let mut current_source: Option<String> = None;
    let mut last_key: Option<(bool, String, Option<String>, bool, String, u32)> = None;
    let mut art_cache: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut art_rejected: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut badge_cache: Option<Option<String>> = None;

    while !stop.load(Ordering::Acquire) {
        let snap = {
            if let Ok(g) = core.lock() {
                let app_id = if g.config.discord_app_id.trim().is_empty() {
                    rewind::config::DEFAULT_DISCORD_APP_ID.to_owned()
                } else {
                    g.config.discord_app_id.trim().to_owned()
                };
                Some((
                    g.config.discord_rich_presence,
                    app_id,
                    g.active_game.clone().or_else(|| g.manual_source.clone()),
                    g.config.replay_on,
                    g.config.resolution.label().to_owned(),
                    g.config.effective_fps(),
                    g.config.steamgriddb_api_key.trim().to_owned(),
                ))
            } else {
                None
            }
        };

        if let Some((enabled, app_id, game, replay_on, res_lbl, fps, api_key)) = snap {
            if !enabled || app_id.is_empty() {
                if client.is_connected_to(&app_id) || last_key.is_some() {
                    client.clear_activity();
                    client.disconnect();
                    last_key = None;
                }
            } else {
                if game != current_source {
                    current_source = game.clone();
                    start_unix = unix_now_secs();
                }
                let key = (enabled, app_id.clone(), game.clone(), replay_on, res_lbl.clone(), fps);
                let need_send = !client.is_connected_to(&app_id) || last_key.as_ref() != Some(&key);
                if need_send {
                    let name = match game.as_deref() {
                        Some("Desktop") | None => "Rewind".to_owned(),
                        Some(g) => format!("{g} with Rewind"),
                    };
                    let (details, state) =
                        build_activity_strings(game.as_deref(), replay_on, &res_lbl, fps);
                    let art_url = match game.as_deref() {
                        Some(g)
                            if !art_rejected.contains(g)
                                && rewind::game_icons::is_fetchable_game(g) =>
                        {
                            if !art_cache.contains_key(g) {
                                if let Some(url) = rewind::game_icons::game_icon_url(g, &api_key) {
                                    art_cache.insert(g.to_owned(), url);
                                }
                            }
                            art_cache.get(g).cloned()
                        }
                        _ => None,
                    };
                    let art = match (&game, &art_url) {
                        (Some(g), Some(u)) => {
                            let badge = badge_cache
                                .get_or_insert_with(|| {
                                    rewind::game_icons::fetch_discord_app_icon_url(&app_id)
                                })
                                .as_deref()
                                .unwrap_or("rewind_logo");
                            Some((u.as_str(), g.as_str(), badge))
                        }
                        _ => None,
                    };
                    if client.set_activity(&app_id, &name, &details, &state, start_unix, art) {
                        last_key = Some(key);
                    } else if art.is_some() {
                        if let Some(g) = game.as_ref() {
                            art_rejected.insert(g.clone());
                        }
                        if client.set_activity(&app_id, &name, &details, &state, start_unix, None)
                        {
                            last_key = Some(key);
                        } else {
                            last_key = None;
                        }
                    } else {
                        last_key = None;
                    }
                }
            }
        }

        for _ in 0..5 {
            if stop.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    client.clear_activity();
    client.disconnect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chime_plays_only_when_feedback_enabled_and_save_succeeded() {
        assert!(should_play_save_chime(true, &Ok(())));
        assert!(!should_play_save_chime(true, &Err("mux failed".to_owned())));
        assert!(!should_play_save_chime(false, &Ok(())));
        assert!(!should_play_save_chime(false, &Err("mux failed".to_owned())));
    }

    #[test]
    fn a_short_overload_does_not_keep_the_small_picture_forever() {
        type Limit = EncoderLimit<u32>;
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut limit = Limit::after(None, 1, 100, at(0));
        assert_eq!(limit.reached_by(&1), Some(100));
        assert_eq!(limit.reached_by(&2), None);
        assert!(!limit.try_full_size_again(&1, false, at(599)));
        assert!(!limit.try_full_size_again(&1, true, at(900)));
        assert!(!limit.try_full_size_again(&2, false, at(901)));
        assert!(limit.try_full_size_again(&1, false, at(901)));
        assert_eq!(limit.reached_by(&1), None);
        assert!(!limit.try_full_size_again(&1, false, at(9_000)));

        let mut again = Limit::after(Some(limit), 1, 90, at(911));
        assert!(!again.try_full_size_again(&1, false, at(911 + 1_199)));
        assert!(again.try_full_size_again(&1, false, at(911 + 1_200)));
        let much_later = Limit::after(Some(again), 1, 90, at(20_000));
        assert_eq!(much_later.wait, Limit::FIRST_WAIT);
        assert_eq!(Limit::after(Some(much_later), 2, 90, at(20_001)).wait, Limit::FIRST_WAIT);
    }

    #[test]
    fn a_second_export_in_the_same_second_gets_its_own_file() {
        let dir = std::env::temp_dir().join(format!("rewind-free-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = free_file(&dir, "clip_edited_1");
        std::fs::write(&first, b"a").unwrap();
        let second = free_file(&dir, "clip_edited_1");
        std::fs::write(&second, b"b").unwrap();
        assert_ne!(first, second);
        assert_eq!(free_file(&dir, "clip_edited_1").file_name().unwrap(), "clip_edited_1_3.mp4");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recording_keeps_the_size_it_started_with() {
        let (desktop, game) = (Some((1920, 1080)), Some((1280, 960)));
        assert_eq!(recording_size(false, None, desktop), None);
        let locked = recording_size(true, None, desktop);
        assert_eq!(locked, desktop);
        assert_eq!(recording_size(true, locked, None), desktop);
        assert_eq!(recording_size(true, locked, game), desktop);
        assert_eq!(recording_size(false, locked, game), None);
        assert_eq!(recording_size(true, None, None), None);
    }

    #[test]
    fn a_short_overload_does_not_split_a_recording() {
        let lasted = |lasted_secs| rewind::capture::Overload { reached_pixels_per_sec: 1, lasted_secs };
        assert!(EncoderLimit::<()>::shrink_now(lasted(9), false));
        assert!(!EncoderLimit::<()>::shrink_now(lasted(9), true));
        assert!(EncoderLimit::<()>::shrink_now(lasted(30), true));
    }

    #[test]
    fn a_capture_without_an_encoder_is_dropped_and_tried_again_later_each_time() {
        let mut retry = EncoderRetry::default();
        let waits: Vec<u64> = (0..8)
            .map(|_| {
                assert_eq!(retry.keep_working(Some(false), |&works| works), None);
                retry.wait().as_secs()
            })
            .collect();
        assert_eq!(waits, [2, 4, 8, 16, 32, 64, 64, 64]);
        assert_eq!(retry.keep_working(None, |&works| works), None);
        assert_eq!(retry.misses, 8);
        retry.told = true;
        assert_eq!(retry.keep_working(Some(true), |&works| works), Some(true));
        assert_eq!((retry.misses, retry.told, retry.wait().as_secs()), (0, false, 2));
    }

    #[test]
    fn a_recording_stops_while_there_is_still_room_to_save_it() {
        const GB: u64 = 1024 * 1024 * 1024;
        assert_eq!(recording_disk_problem(false, 5 * GB, None), None);
        assert_eq!(recording_disk_problem(false, 5 * GB, Some(7 * GB)), None);
        let full = recording_disk_problem(false, 5 * GB, Some(5 * GB + SAVE_RESERVE_BYTES));
        assert!(full.is_some());
        assert!(recording_disk_problem(true, 0, Some(100 * GB)).is_some());
    }

    #[test]
    fn has_video_idr_rejects_empty_and_no_idr_snapshots() {
        assert!(!has_video_idr(&[]));
        let audio_only = [rewind::ring_buffer::EncodedPacket {
            track: PacketTrack::GameAudio,
            pts_100ns: 0,
            dts_100ns: 0,
            duration_100ns: 100_000,
            is_idr_keyframe: false,
            data: vec![0_u8; 16].into(),
        }];
        assert!(!has_video_idr(&audio_only));

        let non_idr = [rewind::ring_buffer::EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 0,
            dts_100ns: 0,
            duration_100ns: 166_667,
            is_idr_keyframe: false,
            data: vec![0_u8; 32].into(),
        }];
        assert!(!has_video_idr(&non_idr));

        let with_idr = [
            non_idr[0].clone(),
            rewind::ring_buffer::EncodedPacket {
                track: PacketTrack::Video,
                pts_100ns: 166_667,
                dts_100ns: 166_667,
                duration_100ns: 166_667,
                is_idr_keyframe: true,
                data: vec![0_u8; 64].into(),
            },
        ];
        assert!(has_video_idr(&with_idr));
    }

    #[test]
    fn mux_codec_prefers_active_or_fallback_pipeline_codec() {
        assert_eq!(
            mux_codec(Some(VideoCodec::H264), VideoCodec::Av1),
            VideoCodec::H264
        );
        assert_eq!(mux_codec(None, VideoCodec::Hevc), VideoCodec::Hevc);
    }

    #[test]
    fn clip_trigger_source_gating_blocks_disabled_sources() {
        let mut cfg = AppConfig {
            replay_on: true,
            voice_clip_enabled: false,
            hotkey_save_clip: "F8".to_owned(),
            ..Default::default()
        };
        cfg.auto_clip.enabled = false;

        assert!(check_trigger_source_allowed(ClipTriggerSource::VoiceTrigger, &cfg, true).is_err());
        assert!(check_trigger_source_allowed(ClipTriggerSource::AutoClip, &cfg, true).is_err());
        assert!(check_trigger_source_allowed(ClipTriggerSource::Hotkey, &cfg, true).is_ok());
        assert!(check_trigger_source_allowed(ClipTriggerSource::ManualUi, &cfg, true).is_ok());
        assert!(check_trigger_source_allowed(ClipTriggerSource::Ipc, &cfg, true).is_ok());

        assert!(check_trigger_source_allowed(ClipTriggerSource::SecondaryHotkey, &cfg, true).is_err());
        cfg.hotkey_save_clip_secondary = "RShift".to_owned();
        assert!(check_trigger_source_allowed(ClipTriggerSource::SecondaryHotkey, &cfg, true).is_ok());
        cfg.hotkey_save_clip = "None".to_owned();
        assert!(check_trigger_source_allowed(ClipTriggerSource::Hotkey, &cfg, true).is_err());

        cfg.voice_clip_enabled = true;
        cfg.auto_clip.enabled = true;
        cfg.hotkey_save_clip = "F8".to_owned();
        assert!(check_trigger_source_allowed(ClipTriggerSource::VoiceTrigger, &cfg, true).is_ok());
        assert!(check_trigger_source_allowed(ClipTriggerSource::AutoClip, &cfg, true).is_ok());

        cfg.auto_clip.mark_only = true;
        assert!(check_trigger_source_allowed(ClipTriggerSource::AutoClip, &cfg, true).is_err());
        assert!(check_trigger_source_allowed(ClipTriggerSource::Hotkey, &cfg, true).is_ok());

        cfg.replay_on = false;
        assert!(check_trigger_source_allowed(ClipTriggerSource::Hotkey, &cfg, true).is_err());
        assert!(check_trigger_source_allowed(ClipTriggerSource::Ipc, &cfg, true).is_err());
        cfg.replay_on = true;
        assert!(check_trigger_source_allowed(ClipTriggerSource::Hotkey, &cfg, false).is_err());
    }

    #[test]
    fn non_manual_cooldown_blocks_rapid_repeat_but_allows_manual() {
        let last = AtomicU64::new(0);
        assert!(check_and_update_non_manual_cooldown(
            ClipTriggerSource::Hotkey,
            1000,
            &last,
            NON_MANUAL_COOLDOWN_MS,
        )
        .is_ok());
        assert!(check_and_update_non_manual_cooldown(
            ClipTriggerSource::Hotkey,
            1500,
            &last,
            NON_MANUAL_COOLDOWN_MS,
        )
        .is_err());
        assert!(check_and_update_non_manual_cooldown(
            ClipTriggerSource::VoiceTrigger,
            2000,
            &last,
            NON_MANUAL_COOLDOWN_MS,
        )
        .is_err());
        assert!(check_and_update_non_manual_cooldown(
            ClipTriggerSource::ManualUi,
            2000,
            &last,
            NON_MANUAL_COOLDOWN_MS,
        )
        .is_ok());
        assert!(check_and_update_non_manual_cooldown(
            ClipTriggerSource::Ipc,
            2000,
            &last,
            NON_MANUAL_COOLDOWN_MS,
        )
        .is_ok());
        assert!(check_and_update_non_manual_cooldown(
            ClipTriggerSource::AutoClip,
            1000 + NON_MANUAL_COOLDOWN_MS,
            &last,
            NON_MANUAL_COOLDOWN_MS,
        )
        .is_ok());
    }

    #[test]
    fn key_rising_edge_ignores_zero_and_held_keys() {
        let mut down = [false; 256];
        assert!(!check_key_rising_edge(&mut down, 0, true));
        assert!(!check_key_rising_edge(&mut down, 255, true));
        assert!(!check_key_rising_edge(&mut down, 256, true));
        assert!(check_key_rising_edge(&mut down, 0x77, true)); // F8 down -> triggers
        assert!(!check_key_rising_edge(&mut down, 0x77, true)); // F8 held -> no repeat
        assert!(!check_key_rising_edge(&mut down, 0x77, false)); // F8 up -> resets
        assert!(check_key_rising_edge(&mut down, 0x77, true)); // F8 down again -> triggers
    }

    #[test]
    fn launch_snip_in_dir_reports_missing_executable() {
        let dir = std::env::temp_dir().join(format!(
            "rewind_snip_missing_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let res = launch_snip_in_dir(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let err = res.expect_err("missing rewind-snip.exe must return an error");
        assert!(err.contains("rewind-snip.exe"), "unexpected error: {err}");
    }

    #[test]
    fn replay_budget_follows_the_captured_picture_size() {
        let cfg = AppConfig {
            resolution: rewind::config::Resolution::Native,
            ..Default::default()
        };
        let (secs, small) = replay_budget(&cfg, (0, 0));
        assert_eq!(small, replay_budget(&cfg, (1920, 1080)).1);
        assert!(replay_budget(&cfg, (3840, 2160)).1 > small);
        assert!(secs > cfg.replay_retention_secs() + cfg.gop_secs);
    }

    #[test]
    fn every_button_in_a_mouse_packet_counts() {
        let seen = |flags: u16| mouse_buttons_in(flags).collect::<Vec<_>>();
        assert_eq!(seen(0x0010), [(4, true)]);
        assert_eq!(seen(0x0020), [(4, false)]);
        assert_eq!(seen(0x0040), [(5, true)]);
        assert_eq!(seen(0x0080), [(5, false)]);
        assert_eq!(seen(0x0100), [(6, true)]);
        assert_eq!(seen(0x0200), [(6, false)]);
        assert_eq!(seen(0x0040 | 0x0200 | 0x0400), [(5, true), (6, false)]);
        assert_eq!(seen(0x0040 | 0x0080), [(5, true), (5, false)]);
        assert!(seen(0).is_empty());
        assert!(seen(0x000F | 0x0400 | 0x0800).is_empty(), "left, right and the wheel are never used");
    }

    #[test]
    fn mouse_input_is_only_listened_to_while_a_mouse_button_is_bound() {
        use windows::Win32::UI::Input::GetRegisteredRawInputDevices;
        use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, HWND_MESSAGE, WINDOW_STYLE};
        let listening = || unsafe {
            let mut devices = [RAWINPUTDEVICE::default(); 8];
            let mut room = devices.len() as u32;
            let size = std::mem::size_of::<RAWINPUTDEVICE>() as u32;
            let found = GetRegisteredRawInputDevices(Some(devices.as_mut_ptr()), &mut room, size) as usize;
            devices[..found].iter().map(|d| (d.usUsagePage, d.usUsage)).collect::<Vec<_>>()
        };
        let cfg = AppConfig {
            hotkey_save_clip: "None".to_owned(),
            hotkey_toggle_mic: "None".to_owned(),
            hotkey_toggle_recording: "None".to_owned(),
            hotkey_toggle_replay: "None".to_owned(),
            ..AppConfig::default()
        };
        let save = AppConfig { hotkey_save_clip: "Ctrl+Mouse 5".to_owned(), ..cfg.clone() };
        let talk = AppConfig { mic_input_mode: MicInputMode::PushToTalk, ..cfg.clone() };
        let talk_key = AppConfig { hotkey_push_to_talk: "V".to_owned(), ..talk.clone() };
        unsafe {
            let class = to_wide_null("STATIC");
            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                None,
                None,
            )
            .unwrap();
            for (cfg, mouse) in [(&cfg, false), (&save, true), (&talk_key, false), (&talk, true), (&cfg, false)] {
                register_all_hotkeys(hwnd, cfg);
                assert_eq!(listening().contains(&(1, RAW_MOUSE)), mouse);
                let taken = TAKEN_HOTKEYS.get().unwrap().lock().unwrap().len();
                assert_eq!(taken, 0, "a mouse button is never reported as taken by another app");
            }
            register_all_hotkeys(hwnd, &save);
            assert_eq!(*RAW_HOTKEY_BINDINGS.get().unwrap().lock().unwrap(), [(HK_ID_SAVE, MOD_CONTROL.0, 6)]);
            let ctrl = VK_LCONTROL.0 as u32;
            let solo = AppConfig { hotkey_save_clip_secondary: "LCtrl".to_owned(), ..cfg.clone() };
            register_all_hotkeys(hwnd, &solo);
            assert_eq!(solo_hotkey_for(ctrl), Some(HK_ID_SAVE_SECONDARY));
            assert!(TAKEN_HOTKEYS.get().unwrap().lock().unwrap().is_empty());
            let press = |down| with_solo_tap(hwnd, |tap, _| tap.key(ctrl, down, 0, |_| true)).flatten();
            assert!(!listening().contains(&(1, RAW_MOUSE)));
            assert_eq!(press(true), None);
            assert!(listening().contains(&(1, RAW_MOUSE)), "clicks are watched only during a tap");
            assert_eq!(press(false), Some(ctrl));
            assert!(!listening().contains(&(1, RAW_MOUSE)));
            register_all_hotkeys(hwnd, &cfg);
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn a_lone_modifier_fires_only_on_a_short_clean_tap() {
        let [ctrl, right_ctrl, shift, alt_gr] =
            [VK_LCONTROL, VK_RCONTROL, VK_LSHIFT, VK_RMENU].map(|vk| vk.0 as u32);
        let (w, c) = (0x57, 0x43);
        let run = |events: &[(u32, bool, u32)]| -> Vec<u32> {
            let mut tap = SoloTap::new();
            events.iter().filter_map(|&(vk, down, at)| tap.key(vk, down, at, |_| true)).collect()
        };
        assert_eq!(run(&[(ctrl, true, 0), (ctrl, false, 399)]), [ctrl]);
        assert_eq!(run(&[(right_ctrl, true, u32::MAX - 50), (right_ctrl, false, 50)]), [right_ctrl]);
        assert!(run(&[(ctrl, true, 0), (ctrl, false, 400)]).is_empty());
        assert!(run(&[(ctrl, true, 0), (ctrl, true, 300), (ctrl, true, 330), (ctrl, false, 600)]).is_empty());
        assert!(run(&[(ctrl, true, 0), (c, true, 50), (c, false, 90), (ctrl, false, 120)]).is_empty());
        assert!(run(&[(ctrl, true, 0), (c, true, 50), (ctrl, false, 60), (c, false, 90)]).is_empty());
        assert!(run(&[(shift, true, 0), (ctrl, true, 50), (ctrl, false, 90), (shift, false, 120)]).is_empty());
        let while_walking = [(w, true, 0), (w, true, 500), (ctrl, true, 510), (w, true, 530), (ctrl, false, 600)];
        assert_eq!(run(&while_walking), [ctrl]);
        let alt_gr_tap = [(ctrl, true, 0), (alt_gr, true, 0), (ctrl, false, 80), (alt_gr, false, 80)];
        assert_eq!(run(&alt_gr_tap), [alt_gr]);

        let mut tap = SoloTap::new();
        tap.key(shift, true, 0, |_| true);
        tap.key(ctrl, true, 1000, |_| false);
        assert_eq!(tap.key(ctrl, false, 1100, |_| false), Some(ctrl), "a missed release must not block it");
        for (flags, fires) in [(0, true), (0x0002, true), (0x0001, false), (0x0400, false), (0x0100, false)] {
            let mut tap = SoloTap::new();
            tap.key(ctrl, true, 0, |_| true);
            tap.mouse(flags, 50);
            assert_eq!(tap.key(ctrl, false, 100, |_| true).is_some(), fires, "{flags:#x}");
        }
        assert_eq!(left_or_right(VK_SHIFT.0 as u32, 0x36, false), Some(VK_RSHIFT.0 as u32));
        assert_eq!(left_or_right(VK_SHIFT.0 as u32, 0x2A, false), Some(shift));
        assert_eq!(left_or_right(VK_SHIFT.0 as u32, 0x2A, true), None);
        assert_eq!(left_or_right(VK_CONTROL.0 as u32, 0x1D, true), Some(right_ctrl));
        assert_eq!(left_or_right(VK_MENU.0 as u32, 0x38, false), Some(VK_LMENU.0 as u32));
        assert_eq!(left_or_right(c, 0x2E, false), Some(c));
    }

    #[test]
    fn a_hotkey_works_while_game_keys_are_held() {
        let (ctrl, shift, win) = (MOD_CONTROL.0, MOD_SHIFT.0, MOD_WIN.0);
        let bindings = [(1, 0, 0x77), (2, ctrl, 0x77), (3, shift, 0x78)];
        assert_eq!(hotkey_for(&bindings, 0, 0x77), Some(1));
        assert_eq!(hotkey_for(&bindings, shift, 0x77), Some(1));
        assert_eq!(hotkey_for(&bindings, ctrl, 0x77), Some(2));
        assert_eq!(hotkey_for(&bindings, win, 0x77), None);
        assert_eq!(hotkey_for(&bindings, 0, 0x78), None);
        assert_eq!(hotkey_for(&bindings, shift | ctrl, 0x78), None);
        assert_eq!(hotkey_for(&bindings, shift, 0x78), Some(3));
        assert_eq!(hotkey_for(&bindings, 0, 0x79), None);
    }

    #[test]
    fn a_recording_ends_eight_seconds_after_its_game_is_gone() {
        let start = Instant::now();
        let at = |secs: f32| start + Duration::from_secs_f32(secs);
        let mut game = RecordedGame {
            hwnd: 1,
            exe: "game.exe".to_owned(),
            name: "Game".to_owned(),
            gone_since: None,
        };
        assert!(!game.closed(true, None, at(0.0)));
        assert!(!game.closed(true, None, at(600.0)));
        assert!(!game.closed(false, None, at(601.0)));
        assert!(!game.closed(false, None, at(608.9)));
        assert!(!game.closed(false, Some(2), at(609.0)));
        assert_eq!(game.hwnd, 2);
        assert!(!game.closed(false, None, at(700.0)));
        assert!(!game.closed(false, None, at(707.9)));
        assert!(game.closed(false, None, at(708.0)));
    }

    #[test]
    fn kill_marking_says_what_it_does_for_every_game() {
        let mut cfg = AutoClipConfig { enabled: true, mark_only: true, screen_detection_enabled: true, ..Default::default() };
        let mut valorant = cfg.rule_for_game("valorant");
        valorant.screen_detection = true;
        cfg.set_rule_for_game(valorant);
        let status = |cfg: &AutoClipConfig, game, note| kill_marking_status(cfg, game, note);
        assert_eq!(status(&cfg, None, None), "Waiting for game");
        assert_eq!(status(&cfg, Some("Valorant"), None), "Marking kills (Valorant)");
        assert_eq!(status(&cfg, Some("Counter-Strike 2"), None), "Marking kills (Counter-Strike 2)");
        assert_eq!(
            status(&cfg, Some("Counter-Strike 2"), Some("CS2 GSI port busy")),
            "Marking kills (Counter-Strike 2) - CS2 GSI port busy"
        );
        assert_eq!(status(&cfg, Some("Minecraft"), None), "No kill marks for Minecraft");
        assert_eq!(status(&cfg, Some("Celeste"), None), "No kill marks for Celeste");
        cfg.screen_detection_enabled = false;
        assert_eq!(status(&cfg, Some("Valorant"), None), "No kill marks for Valorant");
        let mut paused = cfg.rule_for_game("cs2");
        paused.enabled = false;
        cfg.set_rule_for_game(paused);
        assert_eq!(status(&cfg, Some("Counter-Strike 2"), None), "Paused for Counter-Strike 2");
    }

    #[test]
    fn overlapping_clips_can_reach_into_the_last_one_only_when_allowed() {
        let filled = || {
            let mut buffer = CompressedRingBuffer::new(60, 64 << 20);
            for i in 0..60_i64 {
                buffer.push(EncodedPacket {
                    track: PacketTrack::Video,
                    pts_100ns: i * 10_000_000,
                    dts_100ns: i * 10_000_000,
                    duration_100ns: 10_000_000,
                    is_idr_keyframe: true,
                    data: vec![0; 8].into(),
                });
            }
            buffer
        };
        for (overlap, second_len) in [(false, 1), (true, 30)] {
            let mut buffer = filled();
            let first = buffer.snapshot_from_nearest_idr(30, 0);
            assert!((29..=31).contains(&first.len()), "{}", first.len());
            ClippedMark::set(&mut buffer, &first, overlap);
            let second = buffer.snapshot_from_nearest_idr(30, 0);
            assert!(second.len().abs_diff(second_len) <= 1, "overlap={overlap}: {}", second.len());
        }
        let mut new_game = filled();
        new_game.set_fresh_from(500_000_000);
        ClippedMark::set(&mut new_game, &[], true);
        assert_eq!(new_game.fresh_from(), 500_000_000);
    }

    #[test]
    fn a_reduced_rate_ends_with_the_settings_it_was_about() {
        let mut cfg = AppConfig { fps: rewind::config::FrameRate::Fps90, ..Default::default() };
        let control = SharedFpsControl::default();
        control.lock().unwrap().opened(90, 90, 0);
        let mut follower = FpsReset::default();
        follower.follow(&cfg, Some(7), &control);
        let keep = || control.lock().unwrap().keep();
        let slow_down = || {
            let mut c = control.lock().unwrap();
            c.opened(90, 90, 0);
            for second in 3..=6 {
                c.note(second * 10_000_000, 50);
            }
        };
        assert!(!keep());
        slow_down();
        follower.follow(&cfg, None, &control);
        follower.follow(&cfg, Some(7), &control);
        assert!(keep());
        follower.follow(&cfg, Some(8), &control);
        assert!(!keep());
        slow_down();
        cfg.desktop_monitor_index += 1;
        follower.follow(&cfg, Some(8), &control);
        assert!(!keep());
        slow_down();
        cfg.codec = VideoCodec::Av1;
        follower.follow(&cfg, Some(8), &control);
        assert!(!keep());
        slow_down();
        follower.capture_stopped(&control);
        assert!(!keep());
    }

    #[test]
    fn a_refused_speed_check_never_pauses_capture() {
        let paused = std::cell::Cell::new(false);
        let recording = || {
            paused.set(paused.get() || PROBE_ACTIVE.load(Ordering::Acquire));
            true
        };
        let (mut hw, mut cfg) = (HardwareInfo::default(), AppConfig::default());
        assert!(!pause_capture_and_probe(&mut hw, &mut cfg, &recording));
        assert!(!paused.get());
    }

    #[test]
    fn the_speed_check_gives_way_to_games_recordings_and_live_replay() {
        let mut core = DaemonCore::new();
        core.config.replay_on = true;
        core.manual_source = Some("Desktop".to_owned());
        assert_eq!((probe_may_run(&core, true), probe_may_run(&core, false)), (true, false));
        core.config.replay_on = false;
        assert!(probe_may_run(&core, false));
        core.recording_active.store(true, Ordering::Relaxed);
        assert!(!probe_may_run(&core, true));
        core.recording_active.store(false, Ordering::Relaxed);
        core.active_game = Some("Game".to_owned());
        assert!(!probe_may_run(&core, true));
    }

    #[test]
    fn a_chosen_rate_above_the_measured_speed_is_kept_after_setup() {
        use rewind::config::Resolution::P1080;
        let mut hw = HardwareInfo { supports_hevc: true, ..Default::default() };
        hw.set_encode_budgets(EncodeBudgets { h264: 250_000_000, hevc: 380_000_000, av1: 0 });
        let after = |codec, fps, onboarding_completed| {
            let mut cfg = AppConfig { codec, resolution: P1080, onboarding_completed, encode_budgets: hw.encode_budgets, ..Default::default() };
            cfg.set_effective_fps(fps);
            sanitize_config_for_hardware(&mut cfg, &hw);
            (cfg.codec, cfg.resolution, cfg.effective_fps())
        };
        assert_eq!(after(VideoCodec::H264, 240, true), (VideoCodec::H264, P1080, 240));
        assert_eq!(after(VideoCodec::H264, 240, false), (VideoCodec::H264, P1080, 120));
        assert_eq!(after(VideoCodec::Hevc, 144, false), (VideoCodec::Hevc, P1080, 144));
        assert_eq!(after(VideoCodec::Av1, 240, true), (VideoCodec::Hevc, P1080, 120));
    }

    #[test]
    fn a_reduced_rate_is_still_shown_when_the_encoder_refused_the_chosen_rate() {
        let mut core = DaemonCore::new();
        core.config = AppConfig { replay_on: true, ..Default::default() };
        core.config.set_effective_fps(240);
        core.capture_active = true;
        let control = core.fps_control.clone();
        control.lock().unwrap().opened(240, 120, 0);
        let shown = |core: &mut DaemonCore| core.snapshot().encoder_fps.map(|e| (e.requested_fps, e.active_fps));
        assert_eq!(shown(&mut core), None);
        for second in 3..=6 {
            control.lock().unwrap().note(second * 10_000_000, 50);
        }
        assert_eq!(shown(&mut core), Some((120, 60)));
        assert!(control.lock().unwrap().retry(70_000_000));
        for second in 10..=13 {
            control.lock().unwrap().note(second * 10_000_000, 50);
        }
        assert_eq!(shown(&mut core), Some((120, 60)));
        core.config.set_effective_fps(120);
        assert_eq!(shown(&mut core), None);
    }

    #[test]
    fn automatic_cloud_work_waits_for_games_and_recordings() {
        let mut core = DaemonCore::new();
        core.active_game = None;
        assert!(!cloud_may_work(&core, false) && !cloud_may_work(&core, true), "the cloud is off at first");
        core.config.cloud.enabled = true;
        assert!(cloud_may_work(&core, false));
        core.active_game = Some("Valorant".to_owned());
        assert!(!cloud_may_work(&core, false) && cloud_may_work(&core, true));
        core.active_game = None;
        core.recording_active.store(true, Ordering::Relaxed);
        assert!(!cloud_may_work(&core, false) && cloud_may_work(&core, true));
        core.recording_active.store(false, Ordering::Relaxed);

        core.config.cloud = Default::default();
        let core = Arc::new(Mutex::new(core));
        for request in [
            IpcRequest::UploadClip { id: 1 },
            IpcRequest::RemoveCloudCopy { id: 1, last_copy: true },
            IpcRequest::CloudConnect,
        ] {
            let answer = handle_ipc_request(request, &core, &Arc::default());
            assert_eq!((answer.ok, answer.message.as_deref()), (false, Some("Cloud storage is turned off")));
        }
        assert!(!MANUAL_UPLOAD.load(Ordering::Acquire));
        let g = core.lock().unwrap();
        assert!(g.cloud_uploading.is_none() && g.cloud_last_error.is_some());
    }

    #[test]
    fn a_reduced_rate_is_shown_only_while_capturing_and_can_be_kept_or_retried() {
        let mut core = DaemonCore::new();
        core.config = AppConfig { fps: rewind::config::FrameRate::Fps90, replay_on: true, ..Default::default() };
        core.capture_active = true;
        let control = core.fps_control.clone();
        control.lock().unwrap().opened(90, 90, 0);
        assert_eq!(core.snapshot().encoder_fps, None);
        for second in 3..=6 {
            control.lock().unwrap().note(second * 10_000_000, 50);
        }
        core.capture_active = false;
        assert_eq!(core.snapshot().encoder_fps, None);
        core.capture_active = true;
        let core = Arc::new(Mutex::new(core));
        let ask = |request| {
            let answer = handle_ipc_request(request, &core, &Arc::default());
            (answer.ok, answer.snapshot.unwrap().encoder_fps.map(|e| (e.state, e.requested_fps, e.active_fps)))
        };
        let reduced = Some((rewind::ipc::EncoderFpsState::Reduced, 90, 60));
        assert_eq!(ask(IpcRequest::GetSnapshot), (true, reduced));
        let kept = Some((rewind::ipc::EncoderFpsState::Kept, 90, 60));
        assert_eq!(ask(IpcRequest::KeepEncoderFps), (true, kept));
        assert_eq!(ask(IpcRequest::RetryEncoderFps), (true, None));
        assert_eq!(ask(IpcRequest::RetryEncoderFps), (false, None));
        assert_eq!(ask(IpcRequest::KeepEncoderFps), (false, None));
    }

    #[test]
    fn missing_hevc_decoder_defaults_first_run_to_h264_without_overriding_existing_choice() {
        let no_dec = HardwareInfo {
            supports_hevc: true,
            has_hevc_decoder: false,
            supports_h264: true,
            ..Default::default()
        };
        let mut fresh = AppConfig {
            codec: VideoCodec::Hevc,
            fps: rewind::config::FrameRate::Fps120,
            ..Default::default()
        };
        apply_first_run_codec_default(&mut fresh, &no_dec, true);
        sanitize_config_for_hardware(&mut fresh, &no_dec);
        assert_eq!(fresh.codec, VideoCodec::H264);
        assert_eq!(fresh.fps, rewind::config::FrameRate::Fps90);

        let mut deliberate = AppConfig {
            codec: VideoCodec::Hevc,
            fps: rewind::config::FrameRate::Fps120,
            onboarding_completed: true,
            ..Default::default()
        };
        apply_first_run_codec_default(&mut deliberate, &no_dec, false);
        sanitize_config_for_hardware(&mut deliberate, &no_dec);
        assert_eq!(deliberate.codec, VideoCodec::Hevc);

        let mut unsupported_av1 = AppConfig {
            codec: VideoCodec::Av1,
            ..Default::default()
        };
        sanitize_config_for_hardware(&mut unsupported_av1, &no_dec);
        assert_eq!(unsupported_av1.codec, VideoCodec::H264);

        let with_dec = HardwareInfo { has_hevc_decoder: true, ..no_dec };
        let mut fresh_with_dec = AppConfig {
            codec: VideoCodec::Hevc,
            fps: rewind::config::FrameRate::Fps120,
            ..Default::default()
        };
        apply_first_run_codec_default(&mut fresh_with_dec, &with_dec, true);
        assert_eq!(fresh_with_dec.codec, VideoCodec::Hevc);
        assert_eq!(fresh_with_dec.fps, rewind::config::FrameRate::Fps120);
    }

    #[test]
    fn only_kills_become_marks_and_a_series_renames_the_last_one() {
        let event = |game: &str, kind, label: &str| AutoClipEvent {
            game: game.to_owned(),
            kind,
            label: label.to_owned(),
            confidence: 1.0,
            timestamp_secs: 0.0,
        };
        let secs = |s: f64| (s * 10_000_000.0) as i64;
        let mut marks = KillMarks::default();
        marks.note(&event("Counter-Strike 2", AutoClipEventKind::Kill, "Kill"), secs(100.15));
        marks.note(&event("Counter-Strike 2", AutoClipEventKind::HeadshotKill, "Headshot"), secs(103.15));
        marks.note(&event("Counter-Strike 2", AutoClipEventKind::MultiKill(2), "Double Kill"), secs(103.2));
        marks.note(&event("Counter-Strike 2", AutoClipEventKind::ClutchOrAce, "Ace"), secs(120.0));
        marks.note(&event("Counter-Strike 2", AutoClipEventKind::AudioKillCue, "Cue"), secs(121.0));
        marks.note(&event("Counter-Strike 2", AutoClipEventKind::Victory, "Win"), secs(122.0));
        marks.note(&event("Minecraft", AutoClipEventKind::Kill, "Death"), secs(123.0));
        marks.note(&event("League of Legends", AutoClipEventKind::Kill, "Kill"), secs(130.6));
        let found = |from: f64, to: f64| {
            let mut found: Vec<(i32, String)> = marks
                .within(secs(from), secs(to))
                .into_iter()
                .map(|m| ((m.time_secs * 100.0).round() as i32, m.label))
                .collect();
            found.sort();
            found
        };
        assert_eq!(
            found(90.0, 140.0),
            [(1_000, "Kill".to_owned()), (1_300, "Double Kill".to_owned()), (4_000, "Kill".to_owned())]
        );
        assert_eq!(found(102.0, 110.0), [(100, "Double Kill".to_owned())]);
        assert!(found(110.0, 129.0).is_empty());
        for i in 0..3_000 {
            marks.add(secs(200.0) + i, String::new());
        }
        assert_eq!(marks.0.len(), KillMarks::KEPT);
        assert_eq!(marks.within(0, i64::MAX).len(), MAX_CLIP_MARKERS);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn saving_an_edit_drops_kill_marks_and_keeps_bookmarks_in_place() {
        let dir = std::env::temp_dir().join(format!("rewind_test_edit_marks_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("clip.mp4");
        let packets: Vec<_> = (0..60_i64)
            .map(|i| {
                let head: &[u8] = if i % 15 == 0 {
                    &[
                        0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, 0x9A, 0x74, 0x05, 0x01, 0xE8, 0x80, 0, 0, 0, 1,
                        0x68, 0xCE, 0x3C, 0x80, 0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21, 0xA0,
                    ]
                } else {
                    &[0, 0, 0, 1, 0x41, 0x9A]
                };
                rewind::ring_buffer::EncodedPacket {
                    track: PacketTrack::Video,
                    pts_100ns: i * 333_333,
                    dts_100ns: i * 333_333,
                    duration_100ns: 333_333,
                    is_idr_keyframe: i % 15 == 0,
                    data: [head, &(i as u32).to_be_bytes()].concat().into(),
                }
            })
            .collect();
        rewind::remuxer::mux_packets_to_mp4(&src, &packets, 640, 360, 30, VideoCodec::H264, false, &[]).unwrap();

        let mut core = DaemonCore::new();
        core.config.clips_folder = dir.to_string_lossy().into_owned();
        core.library = ClipLibrary::open(&dir.join("clips.db")).unwrap();
        let id = core
            .library
            .register_clip(&src, &dir, "Clip", "Game", 2.0, 640, 360, 30, "H264", 100)
            .unwrap()
            .id;
        let mark = |time_secs, kind| ClipMarker { time_secs, label: "mark".to_owned(), kind };
        let before = vec![
            mark(0.25, ClipMarkerKind::Kill),
            mark(0.3, ClipMarkerKind::Manual),
            mark(1.5, ClipMarkerKind::Kill),
            mark(1.7, ClipMarkerKind::Manual),
        ];
        core.library.set_clip_markers(id, before.clone()).unwrap();
        let core = Arc::new(Mutex::new(core));
        for overwrite in [false, true] {
            let resp = handle_ipc_request(
                IpcRequest::TrimClip {
                    id,
                    start_secs: 0.0,
                    end_secs: 2.0,
                    vertical_9_16: false,
                    overwrite,
                    muted_audio_tracks: Vec::new(),
                    cut_ranges: vec![(0.6, 0.8)],
                    audio_mute_ranges: Vec::new(),
                    track_volumes: Vec::new(),
                    speed: 1.0,
                },
                &core,
                &Arc::new(AtomicBool::new(false)),
            );
            let clips = resp.snapshot.expect("edit saved").clips;
            assert_eq!(clips.len(), 2);
            let of = |own: bool| clips.iter().find(|c| (c.id == id) == own).unwrap().markers.clone();
            let edited = of(overwrite);
            assert!(edited.iter().all(|m| m.kind == ClipMarkerKind::Manual), "overwrite={overwrite}: {edited:?}");
            assert_eq!(edited.len(), 2, "overwrite={overwrite}: {edited:?}");
            assert!((edited[0].time_secs - 0.3).abs() < 0.04, "{edited:?}");
            assert!((edited[1].time_secs - 1.5).abs() < 0.04, "{edited:?}");
            if !overwrite {
                assert_eq!(of(true), before);
            }
        }
        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_picker_refuses_the_exports_folder() {
        let dir = std::env::temp_dir().join(format!("rewind_pick_exports_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (clips, exports) = (dir.join("clips"), dir.join("Rewind Exports"));
        for folder in [clips.clone(), exports.join("sub")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(exports.join("ace.mp4"), b"exported").unwrap();
        let mut core = DaemonCore::new();
        core.config.clips_folder = clips.to_string_lossy().into_owned();
        core.library = ClipLibrary::open(&dir.join("clips.db")).unwrap();
        let core = Mutex::new(core);
        for refused in [exports.clone(), exports.join("sub")] {
            let picked = refused.to_string_lossy().into_owned();
            let resp = use_picked_clips_folder(&core, picked, Some(&exports));
            assert_eq!(resp.message.as_deref(), Some(EXPORTS_FOLDER_REFUSED));
            assert_eq!(resp.picked_folder, None);
            let snapshot = resp.snapshot.unwrap();
            assert_eq!(Path::new(&snapshot.config.clips_folder), clips);
            assert!(snapshot.clips.is_empty());
        }
        assert!(exports.join("ace.mp4").exists());
        drop(core);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
