use std::fmt::Write as _;

use windows::core::{Interface, PCWSTR};
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};

use crate::config::{AppConfig, MicInputMode, RateControl};
use crate::ipc::DaemonSnapshot;
use crate::library::ClipMarkerKind;

const REMOVED: &str = "[removed]";
const MAX_LINE_CHARS: usize = 300;
const MEDIA_ENDINGS: [&str; 9] = [".mp4", ".mkv", ".mov", ".webm", ".jpg", ".jpeg", ".png", ".wav", ".mp3"];

#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    pub scale_percent: u32,
    pub hdr: bool,
}

#[derive(Debug, Clone, Default)]
pub struct LogTexts {
    pub rewind: String,
    pub encoder: String,
    pub audio: String,
    pub ui_panic: String,
}

pub fn collect(snapshot: &DaemonSnapshot) -> String {
    let dir = AppConfig::app_data_dir();
    let read = |name: &str| {
        std::fs::read(dir.join(name)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
    };
    let logs = LogTexts {
        rewind: read("rewind.log"),
        encoder: read("encoder_diag.log"),
        audio: read("audio_diag.log"),
        ui_panic: read("ui_panic.log"),
    };
    let names: Vec<String> = ["USERNAME", "COMPUTERNAME", "USERDOMAIN"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .chain(std::env::var("USERPROFILE").ok().and_then(|p| p.rsplit(['\\', '/']).next().map(str::to_owned)))
        .collect();
    build(snapshot, &windows_version(), &monitors(), &logs, &names)
}

pub fn build(
    snapshot: &DaemonSnapshot,
    windows: &str,
    monitors: &[Monitor],
    logs: &LogTexts,
    private_names: &[String],
) -> String {
    let secrets = secrets_of(snapshot, private_names);
    let (cfg, hw) = (&snapshot.config, &snapshot.hardware);
    let on = |b: bool| if b { "on" } else { "off" };
    let mut out = String::new();
    let _ = writeln!(out, "Rewind {}", snapshot.daemon_version);
    let _ = writeln!(out, "Windows: {windows}");
    let codecs: Vec<&str> = [("H.264", hw.supports_h264), ("HEVC", hw.supports_hevc), ("AV1", hw.supports_av1)]
        .into_iter()
        .filter_map(|(name, works)| works.then_some(name))
        .collect();
    let hevc_note = if hw.supports_hevc && !hw.has_hevc_decoder {
        " (no HEVC decoder)"
    } else {
        ""
    };
    let speed = if hw.encode_budgets.measured() {
        [("H.264", hw.encode_budgets.h264), ("HEVC", hw.encode_budgets.hevc), ("AV1", hw.encode_budgets.av1)]
            .into_iter()
            .filter(|(_, speed)| *speed > 0)
            .map(|(name, speed)| format!("{name} {} Mpix/s", speed / 1_000_000))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        format!("{} Mpix/s", hw.encode_budget_pixels_per_sec / 1_000_000)
    };
    let _ = writeln!(
        out,
        "Graphics: {}, {} MB, {}, records {}{}, {}",
        redact(&hw.gpu_name, &secrets),
        hw.vram_mb,
        redact(&hw.encoder_backend, &secrets),
        codecs.join(" "),
        hevc_note,
        speed
    );
    for gpu in hw.gpus.iter().filter(|_| hw.gpus.len() > 1) {
        let _ = writeln!(out, "GPU: {}", redact(gpu, &secrets));
    }
    for (n, m) in monitors.iter().enumerate() {
        let _ = writeln!(
            out,
            "Monitor {}: {}x{} {} Hz, {} %, HDR {}",
            n + 1,
            m.width,
            m.height,
            m.hz,
            m.scale_percent,
            on(m.hdr)
        );
    }
    let quality = match cfg.rate_control {
        RateControl::Cqp => format!("quality {}", cfg.cqp_qp),
        RateControl::Cbr => format!("{} Mbit/s", cfg.bitrate_mbps),
    };
    let _ = writeln!(
        out,
        "Recording: {} {} fps {}, {quality}, encoder {:?}, key frame {} s, {:?}, sharpen {:?}, eco {:?}",
        cfg.resolution.label(),
        cfg.effective_fps(),
        cfg.codec.short_name(),
        cfg.encoder_preference,
        cfg.gop_secs,
        cfg.container,
        cfg.capture_sharpen,
        cfg.eco_mode
    );
    let _ = writeln!(
        out,
        "Clips: {} s, after {} s, overlapping {}, separate sound {}, custom tracks {}, microphone {}{}",
        cfg.clip_length.seconds(),
        cfg.clip_post_buffer_secs,
        on(cfg.allow_overlapping_clips),
        on(cfg.separate_audio_tracks),
        cfg.recorded_custom_tracks(),
        on(cfg.mic_enabled),
        if cfg.mic_input_mode == MicInputMode::PushToTalk { ", push to talk" } else { "" }
    );
    let _ = writeln!(
        out,
        "Auto Clip: {}, only marks {}, screen {}, sound {}",
        on(cfg.auto_clip.enabled),
        on(cfg.auto_clip.mark_only),
        on(cfg.auto_clip.screen_detection_enabled),
        on(cfg.auto_clip.audio_spike_enabled)
    );
    let _ = writeln!(
        out,
        "Now: replay {}, capturing {}, recording {}, buffer {} MB, memory {:.0} MB",
        on(snapshot.replay_on),
        on(snapshot.capture_active),
        on(snapshot.recording_active),
        snapshot.ring_buffer_bytes / 1_000_000,
        snapshot.daemon_ram_mb
    );
    if let Some(e) = &snapshot.encoder_fps {
        let _ = writeln!(
            out,
            "Encoder too busy: {} instead of {} fps, next try {}, {}",
            e.active_fps,
            e.requested_fps,
            e.retry_in_secs.map_or("off".to_owned(), |s| format!("in {s} s")),
            e.codec.short_name()
        );
    }
    let _ = writeln!(
        out,
        "Window: {:?}, {:?}, size {} %",
        cfg.ui_theme, cfg.language, cfg.app_size_pct
    );
    let bad = |l: &&str| l.contains("][WARN]") || l.contains("][ERROR]");
    let failed = |l: &&str| {
        let l = l.to_ascii_lowercase();
        ["fail", "error", "missing", "invalid", "lost", "no hardware"].iter().any(|w| l.contains(w))
    };
    let lines = |text: &str, wanted: &dyn Fn(&&str) -> bool, most: usize| {
        let mut found: Vec<String> = text
            .lines()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .filter(wanted)
            .take(most)
            .map(|l| redact(l, &secrets).chars().take(MAX_LINE_CHARS).collect())
            .collect();
        found.reverse();
        found
    };
    let player = lines(&logs.rewind, &|l| l.contains("][INFO][player]"), 1);
    let encoder_started = lines(&logs.encoder, &|_| true, 1);
    for (name, found) in [
        ("Player", player),
        ("Encoder", encoder_started),
        ("Warnings", lines(&logs.rewind, &bad, 16)),
        ("Encoder problems", lines(&logs.encoder, &failed, 3)),
        ("Sound problems", lines(&logs.audio, &failed, 4)),
        ("Window crashes", lines(&logs.ui_panic, &|_| true, 5)),
    ] {
        if !found.is_empty() {
            let _ = writeln!(out, "\n{name}:\n{}", found.join("\n"));
        }
    }
    out
}

fn secrets_of(snapshot: &DaemonSnapshot, private_names: &[String]) -> Vec<Vec<char>> {
    let cfg = &snapshot.config;
    let stem = |path: &str| {
        let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
        name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_owned()
    };
    let mut secrets: Vec<String> = private_names.to_vec();
    secrets.extend([
        cfg.steamgriddb_api_key.clone(),
        cfg.profile_name.clone(),
        cfg.voice_clip_phrase.clone(),
        cfg.game_audio_device.clone(),
        cfg.mic_device.clone(),
        cfg.cloud.s3_endpoint.clone(),
        cfg.cloud.s3_bucket.clone(),
        cfg.cloud.s3_public_url.clone(),
        cfg.cloud.s3_access_key_id.clone(),
        cfg.cloud.gdrive_client_id.clone(),
        cfg.cloud.dropbox_app_key.clone(),
    ]);
    secrets.extend(snapshot.audio_outputs.iter().chain(&snapshot.audio_inputs).cloned());
    for clip in &snapshot.clips {
        secrets.extend([clip.title.clone(), stem(&clip.file_path)]);
        secrets.extend(clip.collection.clone());
        secrets.extend([&clip.cloud_url, &clip.cloud_remote_id].into_iter().flatten().cloned());
        secrets.extend(clip.markers.iter().filter(|m| m.kind != ClipMarkerKind::Kill).map(|m| m.label.clone()));
    }
    for path in [
        &cfg.background_image_path,
        &cfg.profile_avatar_path,
        &cfg.custom_sound_clip,
        &cfg.custom_sound_record_start,
        &cfg.custom_sound_record_stop,
        &cfg.custom_sound_mic_unmute,
        &cfg.custom_sound_mic_mute,
        &cfg.custom_sound_bookmark,
        &cfg.custom_sound_replay,
    ] {
        secrets.push(stem(path));
    }
    let mut secrets: Vec<Vec<char>> = secrets
        .iter()
        .map(|s| s.trim().chars().collect::<Vec<char>>())
        .filter(|s| !s.is_empty())
        .collect();
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    secrets.dedup();
    secrets
}

fn redact(line: &str, secrets: &[Vec<char>]) -> String {
    let mut text: Vec<char> = line.chars().filter(|c| !c.is_control()).collect();
    for secret in secrets {
        text = without_secret(&text, secret);
    }
    let text = without_links_and_paths(&text);
    let text = without_media_names(&text);
    without_tokens(&text)
}

fn same_letter(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn without_secret(text: &[char], secret: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let found = rest.len() >= secret.len() && rest.iter().zip(secret).all(|(a, b)| same_letter(*a, *b));
        let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
        let inside_word = secret.len() < 4
            && (at.checked_sub(1).is_some_and(|i| word(text.get(i))) || word(text.get(at + secret.len())));
        if found && !inside_word {
            out.extend(REMOVED.chars());
            at += secret.len();
        } else {
            out.push(text[at]);
            at += 1;
        }
    }
    out
}

fn without_links_and_paths(text: &[char]) -> Vec<char> {
    let slash = |i: usize| matches!(text.get(i), Some('\\' | '/'));
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let starts_word = at == 0 || !text[at - 1].is_alphanumeric();
        let link = text[at..].starts_with(&[':', '/', '/']);
        let drive = starts_word && text[at].is_ascii_alphabetic() && text.get(at + 1) == Some(&':') && slash(at + 2);
        let share = slash(at) && slash(at + 1);
        let home = starts_word && slash(at) && text.get(at + 1).is_some_and(|c| c.is_alphanumeric());
        if link {
            while out.last().is_some_and(|c: &char| c.is_ascii_alphanumeric()) {
                out.pop();
            }
            out.extend("[link]".chars());
            while at < text.len() && !text[at].is_whitespace() && text[at] != '"' {
                at += 1;
            }
        } else if drive || share || home {
            out.extend("[path]".chars());
            at += 2;
            while at < text.len() {
                let ends = match text[at] {
                    '"' | '<' | '>' | '|' => true,
                    '*' | '?' => !slash(at + 1) && !slash(at.saturating_sub(1)),
                    ':' => !slash(at + 1),
                    _ => false,
                };
                if ends {
                    break;
                }
                at += 1;
            }
        } else {
            out.push(text[at]);
            at += 1;
        }
    }
    out
}

fn without_media_names(text: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let ending = MEDIA_ENDINGS.iter().find(|e| {
            let end = at + e.len();
            text.len() >= end
                && text[at..end].iter().zip(e.chars()).all(|(a, b)| same_letter(*a, b))
                && text.get(end).is_none_or(|c| !c.is_alphanumeric())
        });
        if let Some(ending) = ending {
            while out.last().is_some_and(|c| !matches!(c, '=' | '"' | ':' | '|' | '<' | '>')) {
                out.pop();
            }
            out.extend("[file]".chars());
            at += ending.len();
        } else {
            out.push(text[at]);
            at += 1;
        }
    }
    out
}

fn without_tokens(text: &[char]) -> String {
    let part_of_token = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@' | '+' | '/' | '~');
    let named = |before: &str| {
        let before = before.trim_end_matches([' ', '=', ':', '"', '\'']).to_ascii_lowercase();
        ["key", "token", "secret", "password", "bearer", "basic", "authorization", "cookie"]
            .iter()
            .any(|name| before.ends_with(name))
    };
    let mut out = String::with_capacity(text.len());
    for run in text.chunk_by(|a, b| part_of_token(*a) == part_of_token(*b)) {
        let word: String = run.iter().collect();
        let digits = word.chars().filter(char::is_ascii_digit).count();
        let letters = word.chars().filter(char::is_ascii_alphabetic).count();
        let long_mix = word.len() >= 16 && digits >= 3 && letters >= 3 && !word.ends_with(".rs");
        let token = part_of_token(run[0]) && (long_mix || word.contains('@') || (word.len() >= 6 && named(&out) && !word.eq_ignore_ascii_case("bearer")));
        out.push_str(if token { REMOVED } else { &word });
    }
    out
}

fn windows_version() -> String {
    #[repr(C)]
    struct VersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut VersionInfo) -> i32;
    }
    let mut info = VersionInfo {
        size: std::mem::size_of::<VersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    unsafe { RtlGetVersion(&mut info) };
    let name = if info.build >= 22_000 { 11 } else { info.major };
    format!("{name}, build {}.{}.{}", info.major, info.minor, info.build)
}

fn monitors() -> Vec<Monitor> {
    let mut found = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return found;
        };
        for adapter in (0..).map_while(|n| factory.EnumAdapters1(n).ok()) {
            for output in (0..).map_while(|n| adapter.EnumOutputs(n).ok()) {
                let Ok(desc) = output.GetDesc() else {
                    continue;
                };
                let hdr = output
                    .cast::<IDXGIOutput6>()
                    .and_then(|o| o.GetDesc1())
                    .is_ok_and(|d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
                let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
                let _ = EnumDisplaySettingsW(PCWSTR(desc.DeviceName.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode);
                let area = desc.DesktopCoordinates;
                found.push(Monitor {
                    width: (area.right - area.left).unsigned_abs(),
                    height: (area.bottom - area.top).unsigned_abs(),
                    hz: mode.dmDisplayFrequency,
                    scale_percent: crate::win_ffi::query_monitor_dpi(desc.Monitor) * 100 / 96,
                    hdr,
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::HardwareInfo;
    use crate::library::{ClipMarker, ClipRecord};

    const KEY: &str = "9f8e7d6c5b4a39281706f5e4d3c2b1a0";

    fn clip(title: &str, file_path: &str) -> ClipRecord {
        ClipRecord {
            id: 1,
            file_path: file_path.to_owned(),
            thumb_path: String::new(),
            title: title.to_owned(),
            game: "Valorant".to_owned(),
            duration_secs: 1.0,
            width: 1,
            height: 1,
            fps: 1,
            codec: "HEVC".to_owned(),
            size_bytes: 1,
            created_at_unix: 1,
            favorite: false,
            collection: Some("Holiday with Ana".to_owned()),
            auto_clip: false,
            event_label: None,
            markers: vec![ClipMarker {
                time_secs: 1.0,
                label: "Marker about Ana".to_owned(),
                kind: ClipMarkerKind::default(),
            }],
            cloud_url: Some("https://drive.google.com/file/d/ana-secret/view".to_owned()),
            ..Default::default()
        }
    }

    fn snapshot() -> DaemonSnapshot {
        let mut config = AppConfig {
            steamgriddb_api_key: KEY.to_owned(),
            profile_name: "Jürgen".to_owned(),
            mic_device: "Jo's AirPods".to_owned(),
            clips_folder: r"D:\Private Videos\Rewind".to_owned(),
            custom_sound_clip: r"C:\sounds\mum laughing.wav".to_owned(),
            separate_audio_tracks: true,
            custom_audio_tracks: vec![crate::config::CustomAudioTrack {
                name: "Therapy call".to_owned(),
                app: "PillowTalk.exe".to_owned(),
                ..Default::default()
            }],
            ..AppConfig::default()
        };
        config.auto_clip.enabled = true;
        DaemonSnapshot {
            config,
            hardware: HardwareInfo {
                gpu_name: "AMD Radeon RX 6600".to_owned(),
                encoder_backend: "AMD AMF".to_owned(),
                vram_mb: 8176,
                supports_hevc: true,
                encode_budgets: crate::config::EncodeBudgets { h264: 250_000_000, hevc: 380_000_000, av1: 0 },
                gpus: vec!["Intel(R) UHD Graphics, 1920x1080".to_owned(), "NVIDIA GeForce MX330, no monitor".to_owned()],
                ..Default::default()
            },
            replay_on: true,
            capture_active: true,
            active_game: Some("Valorant".to_owned()),
            manual_source: None,
            ring_buffer_bytes: 1_000_000,
            clips: vec![
                clip("My 1v5 vs Marcus: finally!", r"D:\Private Videos\Rewind\Valorant\secret plan.mp4"),
                clip("ace", r"D:\Private Videos\Rewind\Valorant\ace.mp4"),
            ],
            used_storage_bytes: 0,
            audio_outputs: vec!["Kitchen TV".to_owned()],
            audio_inputs: vec![],
            recent_events: vec![],
            pending_undo_clip_id: None,
            daemon_ram_mb: 1.0,
            clip_flash_counter: 0,
            auto_close_ui_counter: 0,
            daemon_pid: 0,
            daemon_version: "2.0.3".to_owned(),
            recording_active: false,
            recording_elapsed_secs: 0,
            recording_target_name: None,
            active_audio_apps: vec![],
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

    fn names() -> Vec<String> {
        vec!["Bo".to_owned(), "BO-GAMING-PC".to_owned(), "Bo Miller".to_owned()]
    }

    #[test]
    fn nothing_private_is_left_in_the_report() {
        let rewind = [
            r"[1][WARN][trim] failed dst=D:\Private Videos\Rewind\Valorant\a new name (2).mp4: Access is denied. (os error 5)",
            r#"[2][ERROR][daemon] open "C:\\Users\\Bo Miller\\Videos\\x y.mkv" failed"#,
            r"[3][WARN][library] \\nas-of-bo\films\Rewind\movie night.mp4 is gone",
            r"[4][WARN][library] moved C:/Users/Bo/a b.mp4 to E:\other place\c d.mp4: no space",
            &format!("[5][ERROR][icons] https://www.steamgriddb.com/api/v2/search?key={KEY} said 401"),
            &format!("[6][ERROR][icons] key {} refused", KEY.to_uppercase()),
            "[7][WARN][icons] Authorization: Bearer abcDEF.ghiJKL and api_key=hunter2",
            "[8][WARN][daemon] clip My 1V5 VS Marcus: finally! not saved for BO",
            "[9][WARN][player] unknown title long ago.mp4 cannot be opened",
            "[10][WARN][audio] JO'S AIRPODS and Kitchen TV are gone, jürgen",
            "[11][WARN][mail] sent by bo.miller@example.com",
            r"[12][WARN][x] \\?\C:\Users\Bo\deep folder\file.txt: gone",
            "[13][WARN][x] /home/bo/thing: gone",
            "[14][WARN][x] mum laughing, holiday with ana, marker about ana, secret plan",
            "[15][INFO][clip] an info line about nothing",
            "[16][INFO][player] video=hevc 1920x1080 fps=120 path=direct decoder=\"HEVCVideoExtension\"",
        ]
        .join("\n");
        let logs = LogTexts {
            rewind,
            encoder: "99 vendor=AMD adapter_vendor_id=0x1002 mft=amdh265encoder zero_copy=true\n".to_owned(),
            audio: "[1] audio wait handles=4\n[2] device open failed Kitchen TV hr=0x88890004\n".to_owned(),
            ui_panic: "panicked at C:\\Users\\Bo Miller\\.cargo\\registry\\src\\wgpu.rs:12:5:\nTexture lost\n".to_owned(),
        };
        let monitor = Monitor { width: 2560, height: 1440, hz: 165, scale_percent: 125, hdr: true };
        let report = build(&snapshot(), "11, build 10.0.26200", &[monitor], &logs, &names());
        let lower = report.to_lowercase();
        for private in [
            "private", "videos", "users", "miller", "a new name", "x y", "nas-of", "films", "movie night", "a b", "c d",
            "other place", KEY, "steamgriddb", "abcdef", "hunter2", "1v5", "marcus", "finally", "long ago", "airpods",
            "kitchen", "jürgen", "example.com", "deep folder", "home", "laughing", "holiday", "marker about", "secret plan",
            "gaming-pc", "info line", "therapy", "pillowtalk", "c:", "d:", "e:", "cargo",
        ] {
            assert!(!lower.contains(private), "{private:?} is in the report:\n{report}");
        }
        assert!(!lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == "bo" || w == "ace"), "{report}");
        for useful in [
            "Rewind 2.0.3",
            "build 10.0.26200",
            "AMD Radeon RX 6600, 8176 MB, AMD AMF, records H.264 HEVC, H.264 250 Mpix/s, HEVC 380 Mpix/s",
            "Monitor 1: 2560x1440 165 Hz, 125 %, HDR on",
            "GPU: Intel(R) UHD Graphics, 1920x1080",
            "GPU: NVIDIA GeForce MX330, no monitor",
            "Access is denied. (os error 5)",
            "fps=120 path=direct decoder=\"HEVCVideoExtension\"",
            "mft=amdh265encoder",
            "hr=0x88890004",
            ":12:5:",
            "Texture lost",
            "separate sound on, custom tracks 1,",
        ] {
            assert!(report.contains(useful), "{useful:?} is missing:\n{report}");
        }
        assert!(!report.contains("audio wait"));
    }

    #[test]
    fn a_long_log_becomes_a_short_report() {
        let many = |line: &str| (0..500).map(|n| format!("{line} {n}\n")).collect::<String>();
        let logs = LogTexts {
            rewind: many("[1][WARN][capture] frames missing"),
            encoder: many("1 encoder missing"),
            audio: many("[1] failed"),
            ui_panic: many(&"x".repeat(2_000)),
        };
        let mut snapshot = snapshot();
        assert!(!build(&snapshot, "", &[], &logs, &names()).contains("push to talk"));
        snapshot.config.mic_input_mode = MicInputMode::PushToTalk;
        let report = build(&snapshot, "", &[], &logs, &names());
        assert!(report.contains("microphone on, push to talk\n"));
        assert!(report.lines().count() < 60, "{}", report.lines().count());
        assert!(report.contains("frames missing 499") && !report.contains("frames missing 400"));
        assert!(report.lines().all(|l| l.chars().count() <= MAX_LINE_CHARS));
    }

    #[test]
    fn this_computer_can_be_described() {
        assert!(windows_version().contains("build 10.0."), "{}", windows_version());
        assert!(monitors().iter().all(|m| m.width > 0 && m.height > 0 && m.scale_percent >= 75));
        let mut snap = snapshot();
        snap.hardware.has_hevc_decoder = false;
        let report = build(&snap, "11", &[], &LogTexts::default(), &[]);
        assert!(report.contains("(no HEVC decoder)"), "{report}");
    }
}
