#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rewind::discord_rpc::{build_activity_strings, DiscordRpcClient};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT,
    MOD_WIN, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, ShellExecuteW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR,
    NIIF_INFO, NIIF_NOSOUND, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DispatchMessageW, GetCursorPos, GetMessageW, KillTimer, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    TrackPopupMenu, TranslateMessage, IDI_APPLICATION, MF_STRING, MSG, RI_KEY_BREAK, SW_SHOWNORMAL,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_INPUT,
    WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

use rewind::app_icon::render_icon_rgba;
use rewind::audio::{
    enumerate_active_audio_apps, enumerate_input_devices, enumerate_output_devices,
    play_sound_cue, AudioCaptureManager, SoundCueKind,
    WasapiTrackStream,
};
use rewind::auto_clip::{
    ensure_cs2_gsi_cfg, poll_game_logs_for_game, start_cs2_gsi_listener, start_lol_poller,
    AudioSpikeDetector, AutoClipBurstEngine, AutoClipEvent, AutoClipEventKind, BurstResult,
    LogTailState,
};
use rewind::voice_trigger::VoiceTriggerManager;
use rewind::capture::{detect_hardware, GpuCapturePipeline, HardwareInfo};
use rewind::config::{
    AppConfig, AutoClipConfig, BufferMode, EncoderPreference, VideoCodec, AUTO_CLIP_GAMES,
};
use rewind::game_detector::{
    detect_foreground_game, install_foreground_hook, is_window_alive, take_foreground_changed,
};
use rewind::ipc::{
    run_pipe_server, DaemonEvent, DaemonSnapshot, IpcRequest, IpcResponse, PIPE_NAME,
};
use rewind::library::{
    import_external_clips, scan_external_clip_sources, total_disk_usage_bytes, ClipLibrary,
};
use rewind::recorder::RecordingSpooler;
use rewind::remuxer::{mux_packets_to_file, probe_mp4_metadata};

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

fn sanitize_config_for_hardware(cfg: &mut AppConfig, hw: &HardwareInfo) {
    if !hw.is_encoder_supported(cfg.encoder_preference) {
        cfg.encoder_preference = EncoderPreference::Auto;
    }
    if !hw.is_codec_supported(cfg.codec) {
        cfg.codec = if hw.supports_hevc {
            VideoCodec::Hevc
        } else {
            VideoCodec::H264
        };
    }
    cfg.buffer_mode = BufferMode::SystemRam;
    cfg.downgrade_to_encode_budget(hw.encode_budget_pixels_per_sec);
}

static PROBE_ACTIVE: AtomicBool = AtomicBool::new(false);
static PROBE_CAPTURE_IDLE: AtomicBool = AtomicBool::new(false);

struct ProbePauseGuard;

impl Drop for ProbePauseGuard {
    fn drop(&mut self) {
        PROBE_ACTIVE.store(false, Ordering::Release);
    }
}

fn pause_capture_and_probe(hardware: &mut HardwareInfo, config: &mut AppConfig) -> bool {
    PROBE_ACTIVE.store(true, Ordering::Release);
    let _guard = ProbePauseGuard;
    let deadline = Instant::now() + Duration::from_millis(1500);
    while !PROBE_CAPTURE_IDLE.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    measure_encode_budget(hardware, config)
}

fn apply_cached_encode_budget(hardware: &mut HardwareInfo, config: &mut AppConfig) {
    if config.encode_budget_pixels_per_sec > 0 && config.encode_budget_gpu == hardware.gpu_name {
        hardware.encode_budget_pixels_per_sec = config.encode_budget_pixels_per_sec;
    }
}

fn measure_encode_budget(hardware: &mut HardwareInfo, config: &mut AppConfig) -> bool {
    let prev_budget = hardware.encode_budget_pixels_per_sec;
    hardware.encode_budget_pixels_per_sec = 0;
    let (measured, h264_120_ok) = rewind::capture::probe_encode_budget_and_h264_120(hardware);
    if measured == 0 {
        hardware.encode_budget_pixels_per_sec = prev_budget;
        return false;
    }
    hardware.encode_budget_pixels_per_sec = measured;
    config.encode_budget_pixels_per_sec = measured;
    config.encode_budget_gpu = hardware.gpu_name.clone();
    config.h264_120fps_ok = h264_120_ok;
    true
}

fn apply_encode_budget(
    g: &mut DaemonCore,
    hardware: HardwareInfo,
) -> Option<(RecordingSpooler, String, AppConfig, (u32, u32))> {
    g.hardware = hardware;
    let mut new_cfg = g.config.clone();
    new_cfg.encode_budget_pixels_per_sec = g.hardware.encode_budget_pixels_per_sec;
    new_cfg.encode_budget_gpu = g.hardware.gpu_name.clone();
    let hw = g.hardware.clone();
    sanitize_config_for_hardware(&mut new_cfg, &hw);
    let stream_changed = new_cfg.resolution != g.config.resolution
        || new_cfg.fps != g.config.fps
        || new_cfg.codec != g.config.codec;
    let stop_rec = if stream_changed && g.recording_active.load(Ordering::Relaxed) {
        stop_recording_locked(g)
    } else {
        None
    };
    if let Ok(mut sink) = g.packet_sink.lock() {
        sink.keep_replay = new_cfg.replay_on;
        let cap_src = if g.capture_dims.0 > 0 && g.capture_dims.1 > 0 {
            g.capture_dims
        } else {
            (1920, 1080)
        };
        sink.ring_buffer.set_budget(
            new_cfg.total_replay_window_secs(),
            new_cfg.ring_buffer_budget_bytes_for(cap_src),
        );
        if stream_changed {
            sink.ring_buffer.clear();
        }
        sink.sync_stats();
    }
    g.config = new_cfg;
    let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
    let budget = g.hardware.encode_budget_pixels_per_sec as f64 / 1_000_000.0;
    g.push_event(if stream_changed {
        format!(
            "Encoder capacity: ~{budget:.0} Mpix/s — switched to {} {}",
            g.config.resolution.label(),
            g.config.fps.compact_label()
        )
    } else {
        format!("Encoder capacity: ~{budget:.0} Mpix/s")
    });
    stop_rec
}

use rewind::ring_buffer::{CompressedRingBuffer, PacketTrack};
use rewind::win_ffi::{
    create_hicon_from_rgba, current_process_ram_mb, destroy_hicon, is_rewind_ui_open,
    is_start_with_windows_enabled, parse_hotkey_combo, pick_folder_dialog, qpc_now_100ns,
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
    let tip = "Rewind Instant Replay (Running in Tray)";
    for (i, ch) in tip.encode_utf16().take(127).enumerate() {
        nid.szTip[i] = ch;
    }
    nid
}
const HK_ID_SAVE: i32 = 1;
const HK_ID_MIC: i32 = 2;
const HK_ID_BOOKMARK: i32 = 3;
const HK_ID_TOGGLE_RECORDING: i32 = 4;
const HK_ID_TOGGLE_REPLAY: i32 = 5;
const HK_ID_SNIP: i32 = 6;
const HK_ID_SNIP_WIN: i32 = 7;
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

struct DaemonCore {
    config: AppConfig,
    hardware: HardwareInfo,
    library: ClipLibrary,
    packet_sink: Arc<Mutex<PacketSink>>,
    ring_buffer_bytes: Arc<AtomicU64>,
    recording_active: Arc<AtomicBool>,
    recording_started_at_secs: Arc<AtomicU64>,
    latest_game_audio_rms_bits: Arc<AtomicU32>,
    active_game: Option<String>,
    active_hwnd: Option<isize>,
    last_detected_game: Option<String>,
    manual_source: Option<String>,
    capture_active: bool,
    capture_dims: (u32, u32),
    capture_codec: Option<VideoCodec>,
    audio_outputs: Vec<String>,
    audio_inputs: Vec<String>,
    active_audio_apps: Vec<String>,
    voice_trigger: VoiceTriggerManager,
    recent_events: Vec<DaemonEvent>,
    pending_undo: Option<(i64, i64)>,
    clip_flash_counter: u64,
    auto_close_ui_counter: u64,
    recording_target_name: Option<String>,
    recording_forced_desktop: bool,
    pending_finalizers: Vec<thread::JoinHandle<()>>,
    disk_usage_bytes: Arc<AtomicU64>,
    disk_usage_scan_inflight: Arc<AtomicBool>,
    last_disk_usage_scan: Option<Instant>,
    cached_clips: Vec<rewind::library::ClipRecord>,
    clips_dirty: bool,
    last_sync_library: Option<Instant>,
    last_purge_check: Option<Instant>,
    auto_clip_last_trigger: Option<(Instant, String)>,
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
        sanitize_config_for_hardware(&mut config, &hardware);
        let db_path = app_dir.join("clips.db");
        let mut db_recovery_notice: Option<String> = None;
        let library = match ClipLibrary::open(&db_path) {
            Ok(lib) => lib,
            Err(open_err) => {
                let bak = app_dir.join("clips.db.corrupt");
                let _ = std::fs::remove_file(&bak);
                let _ = std::fs::rename(&db_path, &bak);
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
        if let Ok(entries) = std::fs::read_dir(Path::new(&config.clips_folder)) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    if name.starts_with(".recording_") && name.ends_with(".spool") {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }

        let ring_cap_bytes = config.ring_buffer_budget_bytes();
        let ring_buffer = CompressedRingBuffer::new(config.total_replay_window_secs(), ring_cap_bytes);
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
        Self {
            config,
            hardware,
            library,
            packet_sink,
            ring_buffer_bytes,
            recording_active,
            recording_started_at_secs,
            latest_game_audio_rms_bits: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            active_game: initial_game.as_ref().map(|g| g.display_name.clone()),
            active_hwnd: initial_game.as_ref().map(|g| g.hwnd),
            last_detected_game: initial_game.as_ref().map(|g| g.display_name.clone()),
            manual_source: initial_manual,
            capture_active: false,
            capture_dims: (0, 0),
            capture_codec: None,
            audio_outputs,
            audio_inputs,
            active_audio_apps,
            voice_trigger: VoiceTriggerManager::new(),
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
            pending_finalizers: Vec::new(),
            disk_usage_bytes: Arc::new(AtomicU64::new(0)),
            disk_usage_scan_inflight: Arc::new(AtomicBool::new(false)),
            last_disk_usage_scan: None,
            cached_clips: Vec::new(),
            clips_dirty: true,
            last_sync_library: None,
            last_purge_check: None,
            auto_clip_last_trigger: None,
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
            let sum: u64 = self.cached_clips.iter().map(|c| c.size_bytes).sum();
            self.disk_usage_bytes.store(sum, Ordering::Relaxed);
            self.clips_dirty = false;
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
        let auto_clip_status = if self.config.auto_clip.enabled && self.config.replay_on {
            if let Some((triggered_at, label)) = &self.auto_clip_last_trigger {
                if triggered_at.elapsed() < Duration::from_secs(5) {
                    Some(format!("Triggered: {label}"))
                } else {
                    None
                }
            } else {
                None
            }
            .or_else(|| {
                let Some(game_name) = self.active_game.as_deref() else {
                    return Some("Waiting for game".to_owned());
                };
                let active_gid = AutoClipConfig::match_game_id(game_name);
                if let Some(gid) = active_gid.filter(|gid| !self.config.auto_clip.rule_for_game(gid).enabled) {
                    let _ = gid;
                    return Some(format!("Paused for {game_name}"));
                }
                let mut sources = Vec::new();
                if self.config.auto_clip.cs2_gsi_enabled
                    && matches!(active_gid, Some("cs2" | "dota2"))
                    && self.config.auto_clip.rule_for_game(active_gid.unwrap_or("cs2")).enabled
                {
                    sources.push("Game Events");
                }
                if self.config.auto_clip.lol_live_enabled
                    && active_gid == Some("lol")
                    && self.config.auto_clip.rule_for_game("lol").enabled
                {
                    sources.push("LoL Events");
                }
                if auto_clip_is_log_game(Some(game_name)) {
                    sources.push("Game Logs");
                }
                if auto_clip_audio_wanted(&self.config.auto_clip, Some(game_name)) {
                    sources.push("Audio");
                }
                if sources.is_empty() {
                    Some("Waiting for triggers".to_owned())
                } else {
                    Some(format!("Listening ({})", sources.join(", ")))
                }
            })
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
            voice_trigger_status: self.voice_trigger.status(),
            auto_clip_status,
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
    if let Ok(mut g) = core.lock() {
        let en = g.config.voice_clip_enabled;
        let ph = g.config.voice_clip_phrase.clone();
        let mic = g.config.mic_device.clone();
        let lang = g.config.language;
        g.voice_trigger.sync_with_lang(en, &ph, &mic, lang, on_trigger);
    }
}

fn auto_clip_now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn auto_clip_is_log_game(active_game: Option<&str>) -> bool {
    active_game
        .and_then(AutoClipConfig::match_game_id)
        .is_some_and(|gid| matches!(gid, "minecraft" | "rocket_league"))
}

fn auto_clip_audio_wanted(ac_cfg: &AutoClipConfig, active_game: Option<&str>) -> bool {
    if ac_cfg.audio_spike_enabled {
        return true;
    }
    let Some(gid) = active_game.and_then(AutoClipConfig::match_game_id) else {
        return false;
    };
    let is_audio_game = AUTO_CLIP_GAMES
        .iter()
        .find(|spec| spec.id == gid)
        .is_some_and(|spec| spec.source_kind.contains("Audio"));
    if !is_audio_game {
        return false;
    }
    let rule = ac_cfg.rule_for_game(gid);
    rule.enabled && rule.clip_highlights
}

fn auto_clip_event_allowed(ev: &AutoClipEvent, ac_cfg: &AutoClipConfig) -> bool {
    if let Some(gid) = AutoClipConfig::match_game_id(&ev.game) {
        let rule = ac_cfg.rule_for_game(gid);
        if !rule.enabled {
            return false;
        }
        return match ev.kind {
            AutoClipEventKind::Kill | AutoClipEventKind::HeadshotKill => {
                ac_cfg.clip_kills && rule.clip_kills
            }
            AutoClipEventKind::MultiKill(_) | AutoClipEventKind::ClutchOrAce => {
                ac_cfg.clip_multikills && rule.clip_multikills
            }
            AutoClipEventKind::Victory => ac_cfg.clip_wins && rule.clip_wins,
            AutoClipEventKind::AudioExcitement => rule.clip_highlights,
        };
    }
    match ev.kind {
        AutoClipEventKind::Kill | AutoClipEventKind::HeadshotKill => ac_cfg.clip_kills,
        AutoClipEventKind::MultiKill(_) | AutoClipEventKind::ClutchOrAce => {
            ac_cfg.clip_multikills
        }
        AutoClipEventKind::Victory => ac_cfg.clip_wins,
        AutoClipEventKind::AudioExcitement => ac_cfg.audio_spike_enabled,
    }
}

fn run_auto_clip_loop(core: Arc<Mutex<DaemonCore>>, stop: Arc<AtomicBool>) {
    let (tx, rx) = std::sync::mpsc::channel::<AutoClipEvent>();
    let mut cs2_handle: Option<(Arc<AtomicBool>, thread::JoinHandle<()>)> = None;
    let mut lol_handle: Option<(Arc<AtomicBool>, thread::JoinHandle<()>)> = None;
    let mut cs2_cfg_checked = false;
    let mut cs2_retry_at: Option<Instant> = None;
    let mut engine = AutoClipBurstEngine::new();
    let mut log_state = LogTailState::new();
    let mut last_log_poll = Instant::now()
        .checked_sub(Duration::from_secs(2))
        .unwrap_or_else(Instant::now);
    let mut audio_detector = AudioSpikeDetector::new(15.0);
    let rms_bits = core
        .lock()
        .ok()
        .map(|g| g.latest_game_audio_rms_bits.clone());
    let mut cached_cfg: Option<AutoClipConfig> = None;
    let mut cached_active_game: Option<String> = None;

    while !stop.load(Ordering::Acquire) {
        let mut loop_enabled = false;
        let mut post_buffer_secs = 5;
        let lock_ok = if let Ok(g) = core.lock() {
            loop_enabled = g.config.replay_on && g.config.auto_clip.enabled;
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
            thread::sleep(Duration::from_millis(250));
            continue;
        }
        if !loop_enabled {
            if let Some((cancel, h)) = cs2_handle.take() {
                cancel.store(true, Ordering::Release);
                let _ = h.join();
            }
            if let Some((cancel, h)) = lol_handle.take() {
                cancel.store(true, Ordering::Release);
                let _ = h.join();
            }
            cs2_retry_at = None;
            cached_cfg = None;
            cached_active_game = None;
            engine.active_session = None;
            log_state.clear();
            while rx.try_recv().is_ok() {}
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        let ac_cfg = cached_cfg.as_ref().expect("cached_cfg populated when loop_enabled");
        let active_game = cached_active_game.as_deref();
        let active_gid = active_game.and_then(AutoClipConfig::match_game_id);

        let want_cs2 = ac_cfg.cs2_gsi_enabled
            && (ac_cfg.rule_for_game("cs2").enabled || ac_cfg.rule_for_game("dota2").enabled);
        let want_lol = ac_cfg.lol_live_enabled
            && active_gid == Some("lol")
            && ac_cfg.rule_for_game("lol").enabled;

        if want_cs2 && cs2_handle.is_none() {
            if cs2_retry_at.is_none_or(|t| Instant::now() >= t) {
                if !cs2_cfg_checked {
                    cs2_cfg_checked = true;
                    let _ = ensure_cs2_gsi_cfg();
                }
                let cancel = Arc::new(AtomicBool::new(false));
                match start_cs2_gsi_listener(43821, tx.clone(), cancel.clone()) {
                    Ok(h) => {
                        cs2_handle = Some((cancel, h));
                        cs2_retry_at = None;
                    }
                    Err(e) => {
                        rewind::log::warn("auto_clip", &format!("CS2 GSI listener failed: {e}"));
                        cs2_retry_at = Some(Instant::now() + Duration::from_secs(10));
                    }
                }
            }
        } else if !want_cs2 {
            if let Some((cancel, h)) = cs2_handle.take() {
                cancel.store(true, Ordering::Release);
                let _ = h.join();
            }
            cs2_retry_at = None;
        }

        if want_lol && lol_handle.is_none() {
            let cancel = Arc::new(AtomicBool::new(false));
            let h = start_lol_poller(None, tx.clone(), cancel.clone());
            lol_handle = Some((cancel, h));
        } else if !want_lol {
            if let Some((cancel, h)) = lol_handle.take() {
                cancel.store(true, Ordering::Release);
                let _ = h.join();
            }
        }

        if let Some(log_gid) = active_gid.filter(|gid| {
            matches!(*gid, "minecraft" | "rocket_league") && ac_cfg.rule_for_game(gid).enabled
        }) {
            if last_log_poll.elapsed() >= Duration::from_secs(1) {
                last_log_poll = Instant::now();
                let now_secs = auto_clip_now_secs();
                for ev in poll_game_logs_for_game(&mut log_state, Some(log_gid), now_secs) {
                    let _ = tx.send(ev);
                }
            }
        }

        let want_audio = auto_clip_audio_wanted(ac_cfg, active_game);
        engine.allow_standalone_audio = want_audio;
        audio_detector.cooldown_secs = ac_cfg.cooldown_secs as f64;
        if want_audio {
            if let Some(rms_atom) = &rms_bits {
                let rms = f32::from_bits(rms_atom.load(Ordering::Relaxed));
                let game_label = active_game.unwrap_or("Audio");
                if let Some(ev) = audio_detector.push_rms(rms, game_label, auto_clip_now_secs()) {
                    let _ = tx.send(ev);
                }
            }
        }

        while let Ok(ev) = rx.try_recv() {
            if auto_clip_event_allowed(&ev, ac_cfg) {
                let now_secs = auto_clip_now_secs();
                engine.push_event(
                    ev,
                    now_secs,
                    ac_cfg.merge_window_secs,
                    ac_cfg.cooldown_secs,
                    post_buffer_secs,
                );
            }
        }

        {
            let now_secs = auto_clip_now_secs();
            if let Some(BurstResult { game, label, .. }) = engine.poll_ready(now_secs) {
                if let Ok(mut g) = core.lock() {
                    g.auto_clip_last_trigger = Some((Instant::now(), label.clone()));
                }
                let trigger_at = Instant::now();
                let core_bg = core.clone();
                let label_c = label.clone();
                let game_c = game.clone();
                thread::spawn(move || {
                    if let Err(err) = trigger_auto_clip_save(
                        &core_bg,
                        &game_c,
                        &label_c,
                        trigger_at,
                    ) {
                        rewind::log::warn(
                            "auto_clip",
                            &format!("auto-clip save skipped ({game_c} • {label_c}): {err}"),
                        );
                        if let Ok(mut g) = core_bg.lock() {
                            g.push_event(format!("Auto-clip skipped ({label_c}): {err}"));
                        }
                    }
                });
            }
        }

        thread::sleep(Duration::from_millis(250));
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

fn spawn_ui_host() {
    if let Ok(cur) = std::env::current_exe() {
        let ui_exe = cur.with_file_name("rewind.exe");
        if ui_exe.exists() {
            let _ = Command::new(ui_exe).spawn();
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
    VoiceTrigger,
    AutoClip,
    ManualUi,
    Ipc,
}

impl ClipTriggerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hotkey => "Hotkey",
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
        ClipTriggerSource::VoiceTrigger => {
            if !cfg.voice_clip_enabled {
                return Err("Voice trigger is disabled".to_owned());
            }
        }
        ClipTriggerSource::AutoClip => {
            if !cfg.auto_clip.enabled {
                return Err("Auto-Clip is disabled".to_owned());
            }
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
    check_and_update_non_manual_cooldown(
        ClipTriggerSource::AutoClip,
        non_manual_now_ms(),
        &LAST_NON_MANUAL_TRIGGER_MS,
        NON_MANUAL_COOLDOWN_MS,
    )?;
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
        true,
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
    let (post_secs, cfg_snapshot, game_label) = {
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
        let cfg_snapshot = if post_secs > 0 && has_idr {
            Some(guard.config.clone())
        } else {
            None
        };
        let game_label = guard
            .active_game
            .clone()
            .or_else(|| guard.manual_source.clone())
            .unwrap_or_else(|| "Desktop".to_owned());
        (post_secs, cfg_snapshot, game_label)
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
        if let Some(cfg) = cfg_snapshot {
            show_overlay_toast(
                &format!("Capturing {post_secs}s post-clip..."),
                Some(game_label),
                accent_rgb_from_cfg(&cfg),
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

    let window_secs = cfg.total_replay_window_secs();
    let packets = packet_sink
        .lock()
        .map_err(|_| "Packet sink lock poisoned".to_owned())?
        .ring_buffer
        .snapshot_from_nearest_idr(window_secs);
    let snapshot_ms = trigger_at.elapsed().as_secs_f64() * 1000.0;
    let instant_idr_ok = has_video_idr(&packets);

    let mut immediate_feedback_ms: Option<f64> = None;
    if instant_idr_ok {
        let toast_accent = accent_rgb_from_cfg(&cfg);
        if play_feedback {
            play_cfg_sound(&cfg, SoundCueKind::Clip);
        }
        if cfg.ui_theme == rewind::config::UiTheme::Medal {
            let dur = packets
                .iter()
                .map(|p| p.pts_100ns)
                .max()
                .zip(packets.iter().map(|p| p.pts_100ns).min())
                .map(|(hi, lo)| ((hi - lo).max(0) as f64 / 10_000_000.0).round() as u64)
                .filter(|&d| d > 0)
                .unwrap_or_else(|| cfg.clip_length.seconds() as u64);
            show_overlay_toast(&format_medal_saved_title(dur), None, toast_accent);
        } else {
            let toast_title = if auto_clip {
                event_label.unwrap_or("Auto Clip Saved")
            } else {
                "Clip Saved"
            };
            show_overlay_toast(toast_title, Some(game_name.clone()), toast_accent);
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
                        waited_packets = sink.ring_buffer.snapshot_from_nearest_idr(window_secs);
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
                    live_pkts.extend(ma.drain_packets(cfg.mic_volume, !cfg.mic_enabled));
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
            unique_clip_path(&game_dir, &safe_game, "", cfg.container.ext(), now);
        let est_bytes: u64 = packets.iter().map(|p| p.data.len() as u64).sum();
        if let Err(e) = check_free_space_for_save(Path::new(&cfg.clips_folder), est_bytes) {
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
        let fps = cfg.fps.as_u32();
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
                if !instant_idr_ok {
                    let mut toast_accent = [52, 211, 153];
                    let mut is_medal = false;
                    let mut cfg_secs = 30_u64;
                    if let Ok(g) = core_bg.lock() {
                        toast_accent = accent_rgb_from_cfg(&g.config);
                        is_medal = g.config.ui_theme == rewind::config::UiTheme::Medal;
                        cfg_secs = g.config.clip_length.seconds() as u64;
                        if chime {
                            play_cfg_sound(&g.config, SoundCueKind::Clip);
                        }
                    }
                    if is_medal {
                        let dur = if clip_dur_secs > 0 { clip_dur_secs } else { cfg_secs };
                        show_overlay_toast(&format_medal_saved_title(dur), None, toast_accent);
                    } else {
                        let size_mb = std::fs::metadata(&out_path)
                            .map(|m| m.len() as f64 / (1024.0 * 1024.0))
                            .unwrap_or(0.0);
                        let sub = if clip_dur_secs > 0 && size_mb > 0.0 {
                            format!("{clip_dur_secs}s · {size_mb:.1} MB")
                        } else {
                            game_name.clone()
                        };
                        let toast_title = if auto_clip {
                            event_label_owned.as_deref().unwrap_or("Auto Clip Saved")
                        } else {
                            "Clip Saved"
                        };
                        show_overlay_toast(toast_title, Some(sub), toast_accent);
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

fn unique_clip_path(dir: &Path, safe_game: &str, tag: &str, ext: &str, now: i64) -> (PathBuf, u32, u64) {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_millis())
        .unwrap_or(0);
    let seq = SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = format!("{safe_game}{tag}_{now}_{ms:03}_{seq}.{ext}");
    (dir.join(file_name), ms, seq)
}

fn check_free_space_for_save(folder: &Path, required_bytes: u64) -> Result<(), String> {
    const RESERVE_BYTES: u64 = 500 * 1024 * 1024;
    let check_dir = if folder.exists() {
        folder
    } else {
        folder.parent().unwrap_or(folder)
    };
    if let Some(avail) = rewind::library::free_disk_space_bytes(check_dir) {
        let needed = required_bytes.saturating_add(RESERVE_BYTES);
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
    now: i64,
    auto_clip: bool,
    event_label: Option<&str>,
    sync_thumb: bool,
) -> Result<(), String> {
    let est_bytes: u64 = packets.iter().map(|p| p.data.len() as u64).sum();
    if let Some(parent) = out_path.parent() {
        check_free_space_for_save(parent, est_bytes)?;
    }
    mux_packets_to_file(
        out_path,
        packets,
        w,
        h,
        fps,
        codec,
        container,
        sep_audio,
    )?;
    let span_secs = match (
        packets.iter().find(|p| p.track == PacketTrack::Video),
        packets.iter().rfind(|p| p.track == PacketTrack::Video),
    ) {
        (Some(first), Some(last)) => {
            ((last.pts_100ns + last.duration_100ns - first.pts_100ns) as f32) / 10_000_000.0
        }
        _ => 0.5,
    };
    let probed_dur = probe_mp4_metadata(out_path)
        .map(|m| m.duration_secs)
        .unwrap_or(span_secs)
        .max(0.5);
    let mut async_thumb_job: Option<(i64, PathBuf, PathBuf, f32)> = None;
    if let Ok(mut g) = core_bg.lock() {
        let clips_root = PathBuf::from(&g.config.clips_folder);
        let reg_res = if sync_thumb {
            g.library.register_clip_with_meta(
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
            )
        } else {
            g.library.register_clip_with_meta_fast(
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
            )
        };
        let saved_id = match reg_res {
            Ok(rec) => {
                if !sync_thumb && rec.thumb_path.is_empty() {
                    async_thumb_job = Some((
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
    if let Some((clip_id, file_p, clips_root, dur)) = async_thumb_job {
        let core_thumb = core_bg.clone();
        thread::spawn(move || {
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
        });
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
    let (out_path, ms, seq) = unique_clip_path(&rec_dir, &safe_game, "_Rec", cfg.container.ext(), now);
    let title = format!("{target} Recording {now}_{ms:03}_{seq}");
    let cfg_dims = cfg.resolution.dimensions().unwrap_or((1920, 1080));
    let (w, h) = if dims.0 >= 2 && dims.1 >= 2 {
        dims
    } else {
        cfg_dims
    };
    let fps = cfg.fps.as_u32();
    let codec = cfg.codec;
    let container = cfg.container;
    let sep_audio = cfg.separate_audio_tracks;
    let core_bg = core.clone();

    let handle = thread::spawn(move || {
        let dropped = spooler.dropped_packets();
        let res = spooler.finish().and_then(|(_, packets)| {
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
                now,
                false,
                None,
            )
        });
        if let Ok(mut g) = core_bg.lock() {
            match res {
                Ok(()) => {
                    g.clip_flash_counter += 1;
                    g.push_event(format!("Recording saved: {title}"));
                }
                Err(e) => g.push_event(format!("Recording failed: {e}")),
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
        show_overlay_toast("Recording Stopped", Some(target.clone()), accent_rgb_from_cfg(&cfg));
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
        .join(format!(".recording_{}_{seq}.spool", unix_now_secs()));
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
    g.recording_target_name = Some(target.clone());
    g.push_event(format!("Recording started: {target}"));
    show_overlay_toast("Recording Started", Some(target.clone()), accent_rgb_from_cfg(&g.config));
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
            let prev_auto = g.config.auto_start_capture;
            let prev_accent = g.config.effective_accent_color();
            let prev_start_win = g.config.start_with_windows;
            new_cfg.encode_budget_pixels_per_sec = g.config.encode_budget_pixels_per_sec;
            new_cfg.encode_budget_gpu = g.config.encode_budget_gpu.clone();
            new_cfg.h264_120fps_ok = g.config.h264_120fps_ok;
            let requested_res = new_cfg.resolution;
            let requested_fps = new_cfg.fps;
            sanitize_config_for_hardware(&mut new_cfg, &g.hardware);
            let budget_note = if (new_cfg.resolution != requested_res || new_cfg.fps != requested_fps)
                && g.hardware.encode_budget_pixels_per_sec > 0
            {
                Some(format!(
                    "Using {} {} — your GPU encoder tops out at ~{:.0} Mpix/s",
                    new_cfg.resolution.label(),
                    new_cfg.fps.compact_label(),
                    g.hardware.encode_budget_pixels_per_sec as f64 / 1_000_000.0
                ))
            } else {
                None
            };
            let hotkeys_changed = g.config.hotkey_save_clip != new_cfg.hotkey_save_clip
                || g.config.hotkey_toggle_mic != new_cfg.hotkey_toggle_mic
                || g.config.hotkey_add_bookmark != new_cfg.hotkey_add_bookmark
                || g.config.hotkey_toggle_recording != new_cfg.hotkey_toggle_recording
                || g.config.hotkey_toggle_replay != new_cfg.hotkey_toggle_replay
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
                || g.config.fps != new_cfg.fps
                || g.config.codec != new_cfg.codec
                || g.config.desktop_monitor_index != new_cfg.desktop_monitor_index;
            let stop_rec = if video_stream_changed && g.recording_active.load(Ordering::Relaxed) {
                stop_recording_locked(&mut g)
            } else {
                None
            };
            if let Ok(mut sink) = g.packet_sink.lock() {
                sink.keep_replay = new_cfg.replay_on;
                let buf_secs = new_cfg
                    .total_replay_window_secs()
                    .saturating_add(new_cfg.gop_secs.max(2) + 2);
                sink.ring_buffer
                    .set_budget(buf_secs, new_cfg.ring_buffer_budget_bytes());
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

            if new_accent != prev_accent {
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
            let _ = new_cfg.save_to_dir(&AppConfig::app_data_dir());
            if prev_start_win != new_start_win {
                if let Ok(exe) = std::env::current_exe() {
                    if let Err(e) = set_start_with_windows(new_start_win, &exe) {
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
            launch_snip_process();
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            IpcResponse::ok_snapshot(g.snapshot(), None)
        }
        IpcRequest::TestOverlayToast => {
            let (accent_rgb, is_medal) = core
                .lock()
                .map(|g| (accent_rgb_from_cfg(&g.config), g.config.ui_theme == rewind::config::UiTheme::Medal))
                .unwrap_or(([52, 211, 153], false));
            if is_medal {
                show_overlay_toast("Saved the last 30s", None, accent_rgb);
            } else {
                show_overlay_toast("Clip Saved", Some("30s · 18.4 MB".to_owned()), accent_rgb);
            }
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            IpcResponse::ok_snapshot(g.snapshot(), Some("Test toast triggered".to_owned()))
        }
        IpcRequest::ReprobeEncoder => {
            let (mut hardware, mut config) = {
                let Ok(g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                (g.hardware.clone(), g.config.clone())
            };
            let measured = pause_capture_and_probe(&mut hardware, &mut config);
            let (stop_rec, snap) = {
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
                let stop = if measured {
                    apply_encode_budget(&mut g, hardware)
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
                    snap.hardware.encode_budget_pixels_per_sec as f64 / 1_000_000.0,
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
                || !audio_mute_ranges.is_empty();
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
                src_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(format!("{stem}_{suffix}_{created_unix}.mp4"))
            };
            rewind::log::info(
                "trim",
                &format!(
                    "id={id} start={start_secs:.2} end={end_secs:.2} overwrite={overwrite} src={} dst={}",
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
                cancel: None,
            };
            match rewind::remuxer::edit_mp4_lossless(&src_path, &dst_path, &spec) {
                Ok(meta) => {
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
                    if overwrite {
                        if dst_path != src_path {
                            let _ = std::fs::remove_file(&src_path);
                            let old_thumb = PathBuf::from(&src_rec.thumb_path);
                            if old_thumb != thumb_path {
                                let _ = std::fs::remove_file(&old_thumb);
                            }
                            if let Err(e) = g.library.update_clip_file_and_thumb_path(
                                id,
                                &dst_path,
                                &thumb_path,
                            ) {
                                return IpcResponse::err(format!("Update clip path: {e}"));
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
                let Ok(mut g) = core.lock() else {
                    return IpcResponse::err("Daemon lock failed");
                };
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
            if let Ok(lib) = ClipLibrary::open(&db_path) {
                let _ = lib.sync_folder(&folder);
            }
            let audio_outputs = enumerate_output_devices();
            let audio_inputs = enumerate_input_devices();
            let active_audio_apps = enumerate_active_audio_apps();
            let Ok(mut g) = core.lock() else {
                return IpcResponse::err("Daemon lock failed");
            };
            g.clips_dirty = true;
            g.audio_outputs = audio_outputs;
            g.audio_inputs = audio_inputs;
            g.active_audio_apps = active_audio_apps;
            IpcResponse::ok_snapshot(g.snapshot(), None)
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

    while !stop.load(Ordering::Acquire) {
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
                        if switched_from_desktop {
                            g.manual_source = Some("Desktop".to_owned());
                            switched_from_desktop = false;
                        }
                    }
                    if ui_closed_for_game {
                        ui_closed_for_game = false;
                        spawn_ui_host();
                    }
                }
            }

            let (custom_games, ignored_games) = core
                .lock()
                .ok()
                .map(|g| (g.config.custom_games.clone(), g.config.ignored_games.clone()))
                .unwrap_or_default();
            let detected = detect_foreground_game(&custom_games, &ignored_games);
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
    let rms_bits = core
        .lock()
        .ok()
        .map(|g| g.latest_game_audio_rms_bits.clone());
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
            if let Some(rms_atom) = &rms_bits {
                rms_atom.store(0.0_f32.to_bits(), Ordering::Relaxed);
            }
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
            if let Some(rms_atom) = &rms_bits {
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
                    rms_atom.store(rms.to_bits(), Ordering::Relaxed);
                }
            }
            let _ = pkt_tx.try_send(pkts);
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
    let packet_sink = loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        if let Ok(g) = core.lock() {
            break g.packet_sink.clone();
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
        (Option<isize>, i32, usize),
    )> = None;
    let mut last_video_retry = Instant::now()
        .checked_sub(Duration::from_secs(35))
        .unwrap_or_else(Instant::now);
    let mut last_reinit_at = Instant::now()
        .checked_sub(Duration::from_secs(5))
        .unwrap_or_else(Instant::now);
    let mut pending_reinit_hint: Option<(u32, u32)> = None;
    let mut attempted_reinit_dims: Option<(u32, u32)> = None;

    let mut last_cfg_refresh = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    let mut cached_should_capture = false;
    let mut cached_recording_active = false;
    let mut cached_cfg: Option<AppConfig> = None;
    let mut cached_hw: Option<HardwareInfo> = None;
    let mut cached_hwnd: Option<isize> = None;
    let _timer_guard = rewind::win_ffi::TimerPeriodGuard::acquire_1ms();
    rewind::win_ffi::boost_current_thread_priority();
    let pace_timer = HighResTimer::new();
    let mut pace_origin_qpc: i64 = 0;
    let mut pace_frame_count: u64 = 0;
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
                cached_hwnd = if g.manual_source.as_deref() == Some("Desktop") {
                    None
                } else {
                    g.active_hwnd
                };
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
            if pipeline.is_some() {
                pipeline = None;
                pace_origin_qpc = 0;
                pace_frame_count = 0;
                if !cfg.replay_on {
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
            cfg.fps.as_u32(),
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
            ),
        );
        let format_changed = active_video_cfg.as_ref().is_some_and(|prev| {
            (prev.0, prev.1, prev.2, prev.3) != (cw, ch, cfg.fps.as_u32(), cfg.codec)
        });
        let vid_retry_due = last_video_retry.elapsed() >= Duration::from_secs(2);
        if (pipeline.is_none() && vid_retry_due) || active_video_cfg != Some(vid_cfg) {
            if active_video_cfg.is_some() && active_video_cfg != Some(vid_cfg) {
                pending_reinit_hint = None;
                attempted_reinit_dims = None;
            }
            drop(pipeline.take());
            let mut budgeted_src = (0_u32, 0_u32);
            if let Ok(mut sink) = packet_sink.lock() {
                if format_changed {
                    sink.ring_buffer.clear();
                }
                let buf_secs = cfg
                    .total_replay_window_secs()
                    .saturating_add(cfg.gop_secs.max(2) + 2);
                let cap_src = core
                    .try_lock()
                    .ok()
                    .map(|g| g.capture_dims)
                    .filter(|&(w, h)| w >= 2 && h >= 2)
                    .unwrap_or((1920, 1080));
                budgeted_src = cap_src;
                sink.ring_buffer
                    .set_budget(buf_secs, cfg.ring_buffer_budget_bytes_for(cap_src));
                sink.ring_buffer.preallocate();
                sink.sync_stats();
            }
            pipeline = GpuCapturePipeline::open_with_target_hint(
                cfg,
                hw,
                cached_hwnd,
                pending_reinit_hint.take(),
            );
            if pipeline.is_none() {
                last_video_retry = Instant::now();
            }
            if let Some(p) = &pipeline {
                let dims = (p.width, p.height);
                if dims != budgeted_src {
                    if let Ok(mut sink) = packet_sink.lock() {
                        let buf_secs = cfg
                            .total_replay_window_secs()
                            .saturating_add(cfg.gop_secs.max(2) + 2);
                        sink.ring_buffer
                            .set_budget(buf_secs, cfg.ring_buffer_budget_bytes_for(dims));
                        sink.ring_buffer.preallocate();
                        sink.sync_stats();
                    }
                }
                let want = cfg.resolution.resolved_dimensions(dims);
                let clamped = !cfg.resolution.is_native() && dims != want;
                if let Ok(mut g) = core.try_lock() {
                    g.capture_dims = dims;
                    g.capture_codec = Some(p.active_codec);
                    if !p.has_hardware_encoder() {
                        g.push_event(
                            "No hardware video encoder available for this codec".to_owned(),
                        );
                    }
                    if p.hdr_active {
                        g.push_event(
                            "HDR display detected — GPU HDR-to-SDR tone mapping active."
                                .to_owned(),
                        );
                    }
                    if clamped {
                        g.push_event(format!(
                            "Recording at {}x{} — the capture source is smaller than {}",
                            dims.0,
                            dims.1,
                            cfg.resolution.label()
                        ));
                    }
                }
            }
            active_video_cfg = Some(vid_cfg);
            pace_origin_qpc = 0;
            pace_frame_count = 0;
        }

        if let Some(pipe) = &mut pipeline {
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
        if pipeline.as_ref().is_some_and(|p| p.reinit_pending)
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
        let idle_teardown_ticks = cfg.fps.as_u32().max(1).saturating_mul(300).max(18_000);
        if !cached_recording_active && empty_video_ticks >= idle_teardown_ticks {
            pipeline = None;
            active_video_cfg = None;
            empty_video_ticks = 0;
            last_video_retry = Instant::now();
        }

        let fps = cfg.fps.as_u32().max(1);
        let frame_interval_100ns = (10_000_000_i64) / (fps as i64);
        let now_qpc = qpc_now_100ns();
        if pace_origin_qpc == 0 {
            pace_origin_qpc = now_qpc;
            pace_frame_count = 0;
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
static LAST_HOTKEY_MS: [AtomicU64; 6] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn launch_snip_process() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let snip_exe = dir.join("rewind-snip.exe");
    if snip_exe.exists() {
        let _ = std::process::Command::new(&snip_exe).spawn();
    }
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

unsafe fn register_raw_keyboard_input(hwnd: HWND) {
    let rid = [RAWINPUTDEVICE {
        usUsagePage: 0x01,
        usUsage: 0x06,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    }];
    let _ = RegisterRawInputDevices(&rid, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
}

const TIMER_HOTKEY_POLL: usize = 101;
static TAKEN_HOTKEYS: OnceLock<Mutex<Vec<(i32, u32, u32, String)>>> = OnceLock::new();
static TAKEN_POLL_DOWN: OnceLock<Mutex<[bool; 256]>> = OnceLock::new();
static TAKEN_RETRY_TICKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

unsafe fn register_all_hotkeys(hwnd: HWND, cfg: &AppConfig) {
    for id in [
        HK_ID_SAVE,
        HK_ID_MIC,
        HK_ID_BOOKMARK,
        HK_ID_TOGGLE_RECORDING,
        HK_ID_TOGGLE_REPLAY,
        HK_ID_SNIP,
        HK_ID_SNIP_WIN,
    ] {
        let _ = UnregisterHotKey(hwnd, id);
    }
    let mut raw_list = Vec::with_capacity(7);
    let mut taken_list = Vec::new();
    let mod_mask = MOD_ALT.0 | MOD_CONTROL.0 | MOD_SHIFT.0 | MOD_WIN.0;
    let mut pairs: Vec<(i32, &str)> = vec![
        (HK_ID_SAVE, cfg.hotkey_save_clip.as_str()),
        (HK_ID_MIC, cfg.hotkey_toggle_mic.as_str()),
        (HK_ID_BOOKMARK, cfg.hotkey_add_bookmark.as_str()),
        (HK_ID_TOGGLE_RECORDING, cfg.hotkey_toggle_recording.as_str()),
        (HK_ID_TOGGLE_REPLAY, cfg.hotkey_toggle_replay.as_str()),
    ];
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
            if let Err(e) = RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(mods), vk) {
                rewind::log::warn(
                    "hotkeys",
                    &format!("hotkey \"{combo}\" held by another app ({e}); using fallback listener"),
                );
                taken_list.push((id, clean_mods, vk, combo.to_owned()));
            }
        }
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

fn check_key_rising_edge(down: &mut [bool; 256], vk: u32, is_down: bool) -> bool {
    if vk == 0 || vk >= 255 {
        return false;
    }
    let was_down = down[vk as usize];
    down[vk as usize] = is_down;
    is_down && !was_down
}

unsafe fn poll_and_retry_taken_hotkeys(hwnd: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let Some(taken_store) = TAKEN_HOTKEYS.get() else {
        let _ = KillTimer(hwnd, TIMER_HOTKEY_POLL);
        return;
    };
    let mut async_mods = 0_u32;
    if (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
        async_mods |= MOD_SHIFT.0;
    }
    if (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
        async_mods |= MOD_CONTROL.0;
    }
    if (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
        async_mods |= MOD_ALT.0;
    }
    if ((GetAsyncKeyState(VK_LWIN.0 as i32) as u16 | GetAsyncKeyState(VK_RWIN.0 as i32) as u16)
        & 0x8000)
        != 0
    {
        async_mods |= MOD_WIN.0;
    }
    let mut triggered = Vec::new();
    let do_retry = TAKEN_RETRY_TICKS
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(100);
    let down_store = TAKEN_POLL_DOWN.get_or_init(|| Mutex::new([false; 256]));
    if let (Ok(mut taken), Ok(mut down)) = (taken_store.lock(), down_store.lock()) {
        for &(id, req_mods, vk, _) in taken.iter() {
            let is_down = vk > 0
                && vk < 256
                && (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0;
            if check_key_rising_edge(&mut down, vk, is_down) && async_mods == req_mods {
                triggered.push(id);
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
    let slot_idx = match id {
        HK_ID_SAVE => 0,
        HK_ID_MIC => 1,
        HK_ID_BOOKMARK => 2,
        HK_ID_TOGGLE_RECORDING => 3,
        HK_ID_TOGGLE_REPLAY => 4,
        HK_ID_SNIP | HK_ID_SNIP_WIN => 5,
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
        HK_ID_SAVE => {
            let trigger_at = Instant::now();
            if let Some(core) = TRAY_CORE.get() {
                let core_c = core.clone();
                thread::spawn(move || {
                    let hk_label = core_c
                        .lock()
                        .ok()
                        .map(|g| g.config.hotkey_save_clip.clone())
                        .unwrap_or_else(|| "F8".to_owned());
                    if let Err(err) = trigger_save_clip_with_source(
                        &core_c,
                        ClipTriggerSource::Hotkey,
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
        HK_ID_BOOKMARK => {
            if let Some(core) = TRAY_CORE.get() {
                let mut bm_cfg = None;
                if let Ok(mut g) = core.lock() {
                    g.push_event("Highlight bookmark added to ring buffer");
                    bm_cfg = Some(g.config.clone());
                }
                if let Some(scfg) = bm_cfg {
                    play_cfg_sound(&scfg, SoundCueKind::Bookmark);
                    show_overlay_toast("Bookmark Added", None, accent_rgb_from_cfg(&scfg));
                }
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
            launch_snip_process();
        }
        _ => {}
    }
}

unsafe fn handle_raw_input(lparam: LPARAM) {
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
    if copied == u32::MAX || copied < hdr_sz || raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return;
    }
    let kb = raw.data.keyboard;
    let vk = kb.VKey as u32;
    if vk == 0 || vk >= 255 {
        return;
    }
    let is_up = (kb.Flags as u32 & RI_KEY_BREAK) != 0;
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
                let mut async_mods = 0_u32;
                unsafe {
                    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
                    if (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
                        async_mods |= MOD_SHIFT.0;
                    }
                    if (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
                        async_mods |= MOD_CONTROL.0;
                    }
                    if (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
                        async_mods |= MOD_ALT.0;
                    }
                    if ((GetAsyncKeyState(VK_LWIN.0 as i32) as u16
                        | GetAsyncKeyState(VK_RWIN.0 as i32) as u16)
                        & 0x8000)
                        != 0
                    {
                        async_mods |= MOD_WIN.0;
                    }
                }
                ks.mods &= async_mods;
                if let Some(bindings) = RAW_HOTKEY_BINDINGS.get() {
                    if let Ok(list) = bindings.lock() {
                        for &(id, req_mods, req_vk) in list.iter() {
                            if async_mods == req_mods && vk == req_vk {
                                matched_id = Some(id);
                                break;
                            }
                        }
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

fn accent_rgb_from_cfg(cfg: &AppConfig) -> [u8; 3] {
    let c = cfg.effective_accent_color();
    [c.r(), c.g(), c.b()]
}

fn format_medal_saved_title(secs: u64) -> String {
    let s = secs.max(1);
    if s >= 60 && s.is_multiple_of(60) {
        format!("Saved the last {}m", s / 60)
    } else {
        format!("Saved the last {s}s")
    }
}

fn show_overlay_toast(title: &str, subtitle: Option<String>, accent_rgb: [u8; 3]) {
    if let Some(m) = OVERLAY_HANDLE.get() {
        if let Ok(g) = m.lock() {
            if let Some(h) = g.as_ref() {
                h.show(title, subtitle, accent_rgb);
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
    if msg == WM_TRAY_ICON {
        let mouse_msg = lparam.0 as u32;
        if mouse_msg == WM_LBUTTONDBLCLK {
            spawn_ui_host();
            return LRESULT(0);
        } else if mouse_msg == WM_RBUTTONUP {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            if let Ok(menu) = CreatePopupMenu() {
                let is_rec = TRAY_CORE
                    .get()
                    .and_then(|c| c.try_lock().ok())
                    .is_some_and(|g| g.recording_active.load(Ordering::Relaxed));
                let open_w = to_wide_null("Open Rewind");
                let save_w = to_wide_null("Save Clip Now");
                let rec_w = to_wide_null(if is_rec {
                    "Stop Recording"
                } else {
                    "Start Recording"
                });
                let toggle_w = to_wide_null("Toggle Replay On/Off");
                let exit_w = to_wide_null("Exit Rewind Daemon");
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
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN | windows::Win32::UI::WindowsAndMessaging::TPM_RETURNCMD,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    None,
                );
                let _ = DestroyMenu(menu);

                match cmd.0 as usize {
                    MENU_OPEN_UI => spawn_ui_host(),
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
                    let nid = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: hwnd,
                        uID: 1,
                        uFlags: NIF_ICON,
                        hIcon: hicon,
                        ..Default::default()
                    };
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
    } else if msg == WM_HOTKEY {
        dispatch_hotkey_action(wparam.0 as i32);
        return LRESULT(0);
    } else if msg == WM_INPUT {
        handle_raw_input(lparam);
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

fn daemon_singleton_exists() -> bool {
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS};
    let name = to_wide_null("Local\\RewindCaptureDaemonSingleton");
    unsafe {
        match OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(name.as_ptr()),
        ) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    }
}

fn is_process_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

fn relaunch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe_w = to_wide_null(&exe.to_string_lossy());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args_w = if args.is_empty() {
        None
    } else {
        let quoted = args
            .iter()
            .map(|a| {
                if a.contains(' ') {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        Some(to_wide_null(&quoted))
    };
    let verb_w = to_wide_null("runas");
    unsafe {
        let result = ShellExecuteW(
            HWND::default(),
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(exe_w.as_ptr()),
            args_w
                .as_ref()
                .map(|a| PCWSTR(a.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        result.0 as isize > 32
    }
}

fn main() {
    rewind::win_ffi::harden_dll_search_order();
    rewind::win_ffi::enable_per_monitor_dpi_awareness();
    let is_restart = std::env::args().any(|a| a == "--restart");

    // Windows UIPI drops keyboard input for a medium-integrity process while an
    // elevated window (VALORANT, most anti-cheat protected games) has focus, which
    // makes RegisterHotKey and the raw-input fallback silently never fire. The
    // daemon has to run at the game's integrity level for clip hotkeys to work.
    //
    // Only prompt when nothing is serving the singleton yet: a redundant launch
    // must not pop UAC for the instance that is already running (and elevated).
    let mut elevation_declined = false;
    if !is_process_elevated() && !daemon_singleton_exists() {
        if relaunch_elevated() {
            return;
        }
        elevation_declined = true;
    }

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
    if elevation_declined {
        rewind::log::warn(
            "daemon",
            "running unelevated: hotkeys will not fire while an elevated game has focus",
        );
    }

    let core = Arc::new(Mutex::new(DaemonCore::new()));
    if let Ok(g) = core.lock() {
        let ov = rewind::overlay::OverlayHandle::spawn(
            g.config.effective_overlay_config(),
            Some(std::sync::Arc::new(show_tray_info_balloon)),
        );
        let _ = OVERLAY_HANDLE.set(Mutex::new(Some(ov)));
    }
    let stop = Arc::new(AtomicBool::new(false));
    {
        let boot_core = core.clone();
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
        });
    }

    let _ = TRAY_CORE.set(core.clone());
    let _ = TRAY_STOP.set(stop.clone());

    let _fg_hook = install_foreground_hook();

    // Migrate any legacy HKCU Run entry to the highest-privilege logon task, and
    // make sure the task matches the persisted setting on every start.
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
        let _ = set_start_with_windows(start_win, &exe);
        let _ = set_win_shift_s_disabled(snip_win_override);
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
                if n > 0 {
                    if let Ok(mut g) = prune_core.lock() {
                        g.clips_dirty = true;
                        g.push_event(format!("Library updated: {n} missing clip(s) removed"));
                    }
                }
            }
        }
    });

    let needs_initial_probe = core
        .lock()
        .map(|g| g.hardware.encode_budget_pixels_per_sec == 0)
        .unwrap_or(false);
    if needs_initial_probe {
        let probe_core = core.clone();
        let probe_stop = stop.clone();
        thread::spawn(move || {
            for _ in 0..20 {
                if probe_stop.load(Ordering::Acquire) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            let (mut hardware, mut config) = {
                let Ok(g) = probe_core.lock() else {
                    return;
                };
                (g.hardware.clone(), g.config.clone())
            };
            if pause_capture_and_probe(&mut hardware, &mut config) {
                let stop_rec = {
                    let Ok(mut g) = probe_core.lock() else {
                        return;
                    };
                    apply_encode_budget(&mut g, hardware)
                };
                if let Some((spooler, target, cfg, dims)) = stop_rec {
                    play_cfg_sound(&cfg, SoundCueKind::RecordStop);
                    spawn_finalize_recording(&probe_core, spooler, target, cfg, dims);
                }
            }
        });
    }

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
        if stop.load(Ordering::Acquire) {
            PostQuitMessage(0);
        }

        let init_cfg = core.lock().ok().map(|g| g.config.clone());
        if let Some(cfg) = &init_cfg {
            register_all_hotkeys(hwnd, cfg);
        }
        register_raw_keyboard_input(hwnd);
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
            HK_ID_BOOKMARK,
            HK_ID_TOGGLE_RECORDING,
            HK_ID_TOGGLE_REPLAY,
            HK_ID_SNIP,
            HK_ID_SNIP_WIN,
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
    if let Ok(mut g) = core.lock() {
        g.voice_trigger.stop();
        if let Some((spooler, target, cfg, dims)) = stop_recording_locked(&mut g) {
            drop(g);
            spawn_finalize_recording(&core, spooler, target, cfg, dims);
        }
    }
    let _ = ipc_thread.join();
    let _ = rpc_thread.join();
    let _ = auto_clip_thread.join();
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
    let mut art_cache: std::collections::HashMap<String, Option<String>> =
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
                    g.config.fps.as_u32(),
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
                                && !api_key.is_empty()
                                && rewind::game_icons::is_fetchable_game(g) =>
                        {
                            art_cache
                                .entry(g.to_owned())
                                .or_insert_with(|| {
                                    rewind::game_icons::resolve_game_art_url(g, &api_key)
                                })
                                .clone()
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
    use std::sync::Arc;

    #[test]
    fn chime_plays_only_when_feedback_enabled_and_save_succeeded() {
        assert!(should_play_save_chime(true, &Ok(())));
        assert!(!should_play_save_chime(true, &Err("mux failed".to_owned())));
        assert!(!should_play_save_chime(false, &Ok(())));
        assert!(!should_play_save_chime(false, &Err("mux failed".to_owned())));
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
            data: Arc::from(vec![0_u8; 16]),
        }];
        assert!(!has_video_idr(&audio_only));

        let non_idr = [rewind::ring_buffer::EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 0,
            dts_100ns: 0,
            duration_100ns: 166_667,
            is_idr_keyframe: false,
            data: Arc::from(vec![0_u8; 32]),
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
                data: Arc::from(vec![0_u8; 64]),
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

        cfg.hotkey_save_clip = "None".to_owned();
        assert!(check_trigger_source_allowed(ClipTriggerSource::Hotkey, &cfg, true).is_err());

        cfg.voice_clip_enabled = true;
        cfg.auto_clip.enabled = true;
        cfg.hotkey_save_clip = "F8".to_owned();
        assert!(check_trigger_source_allowed(ClipTriggerSource::VoiceTrigger, &cfg, true).is_ok());
        assert!(check_trigger_source_allowed(ClipTriggerSource::AutoClip, &cfg, true).is_ok());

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
}
