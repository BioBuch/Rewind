use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use rewind::config::{normalize_loaded_config, AppConfig, ClipLength, ContainerFormat, VideoCodec};
use rewind::library::ClipLibrary;
use rewind::remuxer::{
    edit_mp4_lossless, is_mix_track_name, mux_packets_to_file, mux_packets_to_mp4,
    probe_mp4_audio_track_names, probe_mp4_metadata, ClipEditSpec, MIX_TRACK_NAME,
};
use rewind::ring_buffer::{CompressedRingBuffer, EncodedPacket, PacketTrack};

fn make_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("rewind_test_{label}_{}_{nanos}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    dir
}

fn make_h264_packet(frame_idx: usize, is_idr: bool, pts_100ns: i64, dur_100ns: i64) -> EncodedPacket {
    let mut data = if is_idr {
        vec![
            0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, 0x9A, 0x74, 0x05, 0x01, 0xE8, 0x80,
            0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80,
            0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21, 0xA0,
        ]
    } else {
        vec![0, 0, 0, 1, 0x41, 0x9A]
    };
    data.extend_from_slice(&(frame_idx as u32).to_be_bytes());
    EncodedPacket {
        track: PacketTrack::Video,
        pts_100ns,
        dts_100ns: pts_100ns,
        duration_100ns: dur_100ns,
        is_idr_keyframe: is_idr,
        data: data.into(),
    }
}

fn build_two_second_fixture(dir: &std::path::Path) -> PathBuf {
    let fps = 30_u32;
    let frame_dur = 10_000_000_i64 / fps as i64;
    let mut packets = Vec::with_capacity(60);
    for i in 0..60_usize {
        let is_idr = i % 15 == 0;
        let pts = (i as i64) * frame_dur;
        packets.push(make_h264_packet(i, is_idr, pts, frame_dur));
    }
    let src_path = dir.join("fixture_2s.mp4");
    mux_packets_to_mp4(&src_path, &packets, 640, 360, fps, VideoCodec::H264, false)
        .expect("mux 2s fixture");
    src_path
}

#[test]
fn remuxer_trim_byte_identical_and_gop_boundaries() {
    let dir = make_temp_dir("remux");
    let src = build_two_second_fixture(&dir);

    let out_a = dir.join("trim_a.mp4");
    let out_b = dir.join("trim_b.mp4");
    let spec_fixed = ClipEditSpec {
        start_secs: 0.5,
        end_secs: 1.5,
        ..Default::default()
    };
    edit_mp4_lossless(&src, &out_a, &spec_fixed).expect("trim a");
    edit_mp4_lossless(&src, &out_b, &spec_fixed).expect("trim b");
    assert_eq!(
        fs::read(&out_a).expect("read out_a"),
        fs::read(&out_b).expect("read out_b")
    );

    let out_mid_gop = dir.join("trim_mid_gop.mp4");
    let meta_mid = edit_mp4_lossless(
        &src,
        &out_mid_gop,
        &ClipEditSpec {
            start_secs: 0.7,
            end_secs: 1.4,
            ..Default::default()
        },
    )
    .expect("mid-GOP trim");
    assert!(meta_mid.duration_secs >= 0.9, "mid-GOP start should snap back to 0.5s IDR");

    let out_past_end = dir.join("trim_past_end.mp4");
    let meta_past = edit_mp4_lossless(
        &src,
        &out_past_end,
        &ClipEditSpec {
            start_secs: 1.0,
            end_secs: 3.0,
            ..Default::default()
        },
    )
    .expect("past-last-keyframe trim");
    assert!(meta_past.duration_secs >= 0.95);
    let probed = probe_mp4_metadata(&out_past_end).expect("probe past-end output");
    assert_eq!(probed.width, 640);
    assert_eq!(probed.height, 360);

    let out_cancel = dir.join("trim_cancel.mp4");
    let cancel = AtomicBool::new(true);
    let res = edit_mp4_lossless(
        &src,
        &out_cancel,
        &ClipEditSpec {
            start_secs: 0.0,
            end_secs: 2.0,
            cancel: Some(&cancel),
            ..Default::default()
        },
    );
    assert!(res.is_err());
    assert!(!out_cancel.exists());
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains("trim_cancel"))
        .collect();
    assert!(leftovers.is_empty(), "cancel must leave no partial file");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ring_buffer_nearest_idr_and_eviction() {
    let mut ring = CompressedRingBuffer::new(10, 64 * 1024);
    for sec in 0..10_i64 {
        for sub in 0..2_i64 {
            let pts = (sec * 10_000_000) + (sub * 5_000_000);
            let is_idr = sub == 0;
            ring.push(make_h264_packet((sec * 2 + sub) as usize, is_idr, pts, 5_000_000));
        }
    }
    let snap = ring.snapshot_from_nearest_idr(3, 15);
    assert!(!snap.is_empty());
    assert!(snap[0].is_idr_keyframe, "snapshot must start on IDR");
    let span_100ns = snap.last().unwrap().pts_100ns - snap[0].pts_100ns;
    assert!((30_000_000..=40_000_000).contains(&span_100ns));

    let mut tight = CompressedRingBuffer::new(30, 120);
    for i in 0..20_usize {
        let mut pkt = make_h264_packet(i, i % 2 == 0, (i as i64) * 1_000_000, 1_000_000);
        pkt.data = vec![i as u8; 40].into();
        tight.push(pkt);
    }
    assert!(tight.total_bytes() <= 120);
    let kept = tight.snapshot_from_nearest_idr(30, 15);
    assert_eq!(kept.last().unwrap().data[0], 19, "newest packet must never be dropped");
}

#[test]
fn config_normalize_and_corrupt_toml_backup() {
    let cfg = AppConfig {
        voice_clip_phrase: "  clip that now  ".to_owned(),
        max_storage_gb: 2,
        clip_post_buffer_secs: 7,
        voice_audio_volume: 250,
        music_audio_volume: 999,
        clip_length: ClipLength::Sec30,
        ..Default::default()
    };
    let norm = normalize_loaded_config(cfg);
    assert_eq!(norm.voice_clip_phrase, "clip that now");
    assert_eq!(norm.max_storage_gb, 10);
    assert_eq!(norm.clip_post_buffer_secs, 0);
    assert_eq!(norm.voice_audio_volume, 100);
    assert_eq!(norm.music_audio_volume, 100);
    assert!(norm.ring_buffer_budget_bytes() > 0);

    let empty_phrase = AppConfig {
        voice_clip_phrase: "   ".to_owned(),
        ..Default::default()
    };
    let norm_empty = normalize_loaded_config(empty_phrase);
    assert!(!norm_empty.voice_clip_phrase.is_empty());
    assert_eq!(AppConfig::default().max_storage_gb, 0);
    assert_eq!(norm_empty.max_storage_gb, 0);

    let dir = make_temp_dir("corrupt_cfg");
    fs::write(dir.join("config.toml"), "not = [valid toml").expect("write corrupt toml");
    let loaded = AppConfig::load_from_dir(&dir);
    assert_eq!(loaded.max_storage_gb, AppConfig::default().max_storage_gb);
    assert!(AppConfig::take_last_load_warning().is_some());
    let has_bad = fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .any(|e| e.file_name().to_string_lossy().starts_with("config.toml.bad."));
    assert!(has_bad, "corrupt TOML must produce config.toml.bad.* backup");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn export_preset_config_roundtrips_through_toml() {
    let dir = make_temp_dir("export_cfg");
    let cfg = AppConfig {
        last_export_preset: "custom".to_owned(),
        custom_export_cap_mb: 50,
        clips_folder: dir.join("clips").to_string_lossy().into_owned(),
        ..Default::default()
    };
    cfg.save_to_dir(&dir).expect("save config");
    let loaded = AppConfig::load_from_dir(&dir);
    assert_eq!(loaded.last_export_preset, "custom");
    assert_eq!(loaded.custom_export_cap_mb, 50);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn library_unmounted_drive_breaker_negative_dims_and_quota_exclusion() {
    let dir = make_temp_dir("lib_safety");
    let clips_root = dir.join("clips");
    fs::create_dir_all(&clips_root).expect("create clips root");
    let lib = ClipLibrary::open(&dir.join("clips.db")).expect("open db");

    let mut ids = Vec::new();
    for i in 0..6_usize {
        let p = clips_root.join(format!("clip_{i}.mp4"));
        fs::write(&p, vec![i as u8; 1024]).expect("write dummy clip");
        let rec = lib
            .register_clip(&p, &clips_root, &format!("Clip {i}"), "TestGame", 1.0, 1280, 720, 60, "H264", 100 + i as i64)
            .expect("register clip");
        ids.push(rec.id);
        let _ = fs::remove_file(&p);
    }
    let breaker = lib.sync_folder(&clips_root);
    assert!(breaker.is_err(), ">20% missing rows must trip circuit breaker");
    assert_eq!(lib.list_active_clips().expect("list").len(), 6);

    let unmounted = dir.join("missing_drive_root");
    let unmounted_res = lib.sync_folder(&unmounted);
    assert!(unmounted_res.is_err());
    assert!(!unmounted.exists(), "sync_folder must not create missing root");

    let neg_path = clips_root.join("neg.mp4");
    fs::write(&neg_path, b"dummy").expect("write neg");
    lib.register_clip(&neg_path, &clips_root, "Neg", "TestGame", 1.0, u32::MAX, 0, 0, "UNKNOWN", 200)
        .expect("register neg");
    let loaded = lib.list_active_clips().expect("list").into_iter().find(|c| c.title == "Neg").expect("find neg");
    assert_eq!(loaded.width, 0);
    assert_eq!(loaded.resolution_badge(), "unknown");

    let keep_id = ids[0];
    let _ = lib.enforce_quota(&clips_root, 1, true, Some(keep_id));
    assert!(lib.list_active_clips().expect("list").iter().any(|c| c.id == keep_id));

    let mut prev_missing = std::collections::HashSet::new();
    let first_pass = lib
        .prune_missing_clips_confirmed(&clips_root, &mut prev_missing)
        .unwrap_or(0);
    assert_eq!(first_pass, 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn long_path_over_260_and_worker_catch_unwind() {
    let base = make_temp_dir("longpath");
    let mut deep = base.clone();
    for i in 0..10 {
        deep = deep.join(format!("very_long_subdirectory_segment_{i:02}_padding"));
    }
    assert!(deep.to_string_lossy().len() > 280);
    let out = deep.join("deep_clip.mp4");
    let pkt = make_h264_packet(0, true, 0, 333_333);
    let pkt2 = make_h264_packet(1, false, 333_333, 333_333);
    mux_packets_to_file(&out, &[pkt, pkt2], 640, 360, 30, VideoCodec::H264, ContainerFormat::Mp4, false)
        .expect("mux to >280 char path");
    let v_out = rewind::win_ffi::verbatim_path(&out);
    assert!(v_out.exists());

    let caught = std::panic::catch_unwind(|| {
        panic!("deliberate worker panic");
    });
    assert!(caught.is_err(), "panic=unwind must allow catch_unwind to catch");

    let _ = fs::remove_dir_all(rewind::win_ffi::verbatim_path(&base));
}

fn inspect_audio_tkhd_flags_and_groups(mp4_bytes: &[u8]) -> Vec<(String, u8, u16)> {
    fn iter_boxes(buf: &[u8]) -> Vec<([u8; 4], &[u8])> {
        let mut out = Vec::new();
        let mut off = 0_usize;
        while off + 8 <= buf.len() {
            let size32 = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) as usize;
            let tag = [buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]];
            if size32 < 8 || off + size32 > buf.len() {
                break;
            }
            out.push((tag, &buf[off + 8..off + size32]));
            off += size32;
        }
        out
    }
    let Some((_, moov)) = iter_boxes(mp4_bytes).into_iter().find(|(t, _)| t == b"moov") else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for (tag, trak) in iter_boxes(moov) {
        if tag != *b"trak" {
            continue;
        }
        let mut flags_byte = 0_u8;
        let mut alt_group = 0_u16;
        let mut is_audio = false;
        let mut handler_name = String::new();
        for (tt, tb) in iter_boxes(trak) {
            if tt == *b"tkhd" && tb.len() >= 36 {
                flags_byte = tb[3];
                alt_group = u16::from_be_bytes([tb[34], tb[35]]);
            } else if tt == *b"mdia" {
                for (mt, mb) in iter_boxes(tb) {
                    if mt == *b"hdlr" && mb.len() >= 24 {
                        is_audio = &mb[8..12] == b"soun";
                        let raw = &mb[24..];
                        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                        handler_name = String::from_utf8_lossy(&raw[..end]).into_owned();
                    }
                }
            }
        }
        if is_audio {
            result.push((handler_name, flags_byte, alt_group));
        }
    }
    result
}

#[test]
fn multitrack_mix_name_and_trim_keeps_stems_disabled() {
    assert!(is_mix_track_name("Master Mix"));
    assert!(is_mix_track_name(MIX_TRACK_NAME));
    assert!(is_mix_track_name("rewind mix"));
    assert!(!is_mix_track_name("Game Audio"));

    let dir = make_temp_dir("multitrack");
    let fps = 30_u32;
    let frame_dur = 10_000_000_i64 / fps as i64;
    let mut packets = Vec::new();
    for i in 0..60_usize {
        packets.push(make_h264_packet(i, i % 15 == 0, (i as i64) * frame_dur, frame_dur));
    }
    let pcm_1s = vec![0_u8; 48_000 * 4];
    for sec in 0..2_i64 {
        packets.push(EncodedPacket {
            track: PacketTrack::GameAudio,
            pts_100ns: sec * 10_000_000,
            dts_100ns: sec * 10_000_000,
            duration_100ns: 10_000_000,
            is_idr_keyframe: false,
            data: pcm_1s.clone().into(),
        });
        packets.push(EncodedPacket {
            track: PacketTrack::MicAudio,
            pts_100ns: sec * 10_000_000,
            dts_100ns: sec * 10_000_000,
            duration_100ns: 10_000_000,
            is_idr_keyframe: false,
            data: pcm_1s.clone().into(),
        });
    }

    let single_path = dir.join("single.mp4");
    mux_packets_to_mp4(&single_path, &packets, 640, 360, fps, VideoCodec::H264, false)
        .expect("mux single");
    assert_eq!(probe_mp4_audio_track_names(&single_path), vec!["Rewind Mix"]);
    let single_trimmed = dir.join("single_trim.mp4");
    edit_mp4_lossless(
        &single_path,
        &single_trimmed,
        &ClipEditSpec {
            start_secs: 0.0,
            end_secs: 1.5,
            ..Default::default()
        },
    )
    .expect("trim single");
    let single_info = inspect_audio_tkhd_flags_and_groups(&fs::read(&single_trimmed).unwrap());
    assert_eq!(single_info.len(), 1);
    assert_eq!(single_info[0].1 & 0x01, 0x01);

    let multi_path = dir.join("multi.mp4");
    mux_packets_to_mp4(&multi_path, &packets, 640, 360, fps, VideoCodec::H264, true)
        .expect("mux multi");
    let multi_trimmed = dir.join("multi_trim.mp4");
    edit_mp4_lossless(
        &multi_path,
        &multi_trimmed,
        &ClipEditSpec {
            start_secs: 0.0,
            end_secs: 1.5,
            ..Default::default()
        },
    )
    .expect("trim multi");
    let multi_info = inspect_audio_tkhd_flags_and_groups(&fs::read(&multi_trimmed).unwrap());
    assert!(multi_info.len() >= 2);
    assert!(is_mix_track_name(&multi_info[0].0));
    assert_eq!(multi_info[0].1 & 0x01, 0x01);
    assert_eq!(multi_info[0].2, 0);
    for stem in &multi_info[1..] {
        assert_eq!(stem.1 & 0x01, 0x00, "stem {} must stay disabled", stem.0);
        assert_eq!(stem.2, 1, "stem {} must stay in alternate_group=1", stem.0);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_clip_saved_at_another_speed_keeps_its_tracks_and_pitch() {
    fn tone(hz: f64, sec: i64) -> Vec<u8> {
        (0..48_000)
            .flat_map(|i| {
                let t = sec as f64 + i as f64 / 48_000.0;
                let v = ((t * hz * std::f64::consts::TAU).sin() * 8_000.0) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect()
    }
    fn left(pcm: &[u8]) -> Vec<f64> {
        pcm.chunks(4).map(|f| i16::from_le_bytes([f[0], f[1]]) as f64).collect()
    }
    fn pitch(part: &[f64]) -> f64 {
        part.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64 * 48_000.0 / part.len() as f64
    }

    let dir = make_temp_dir("speed");
    let fps = 60_u32;
    let frame_dur = 10_000_000_i64 / fps as i64;
    let mut packets = Vec::new();
    for i in 0..240_usize {
        packets.push(make_h264_packet(i, i % 60 == 0, (i as i64) * frame_dur, frame_dur));
    }
    for sec in 0..4_i64 {
        for (track, hz) in [(PacketTrack::GameAudio, 440.0), (PacketTrack::MicAudio, 1000.0)] {
            packets.push(EncodedPacket {
                track,
                pts_100ns: sec * 10_000_000,
                dts_100ns: sec * 10_000_000,
                duration_100ns: 10_000_000,
                is_idr_keyframe: false,
                data: tone(hz, sec).into(),
            });
        }
    }
    let src = dir.join("clip.mp4");
    mux_packets_to_mp4(&src, &packets, 640, 360, fps, VideoCodec::H264, true).expect("mux");
    let names = probe_mp4_audio_track_names(&src);
    assert_eq!(names.len(), 3);

    for (speed, out_fps) in [(0.5_f32, 30), (0.75, 45), (1.25, 75), (1.5, 90), (2.0, 120)] {
        let out = dir.join(format!("speed_{speed}.mp4"));
        let meta = edit_mp4_lossless(
            &src,
            &out,
            &ClipEditSpec {
                start_secs: 0.0,
                end_secs: 4.0,
                speed,
                audio_mute_ranges: &[(1, 0.0, 2.0)],
                ..Default::default()
            },
        )
        .expect("save at another speed");
        let wanted = 4.0 / speed;
        assert!((meta.duration_secs - wanted).abs() < 0.02, "{speed}x lasts {}", meta.duration_secs);
        assert_eq!(meta.fps, out_fps);
        assert_eq!(probe_mp4_audio_track_names(&out), names);

        let stems = rewind::player::decode_audio_tracks_for_export(&out, wanted + 1.0);
        assert_eq!(stems.len(), 2);
        for ((_, pcm), hz) in stems.iter().zip([440.0, 1000.0]) {
            let samples = left(pcm);
            let secs = samples.len() as f32 / 48_000.0;
            assert!((secs - wanted).abs() < 0.08, "{speed}x: {hz} Hz track lasts {secs}");
            let middle = samples.len() / 2;
            let late = &samples[middle + 6_000..samples.len() - 6_000];
            assert!((pitch(late) - hz).abs() < hz * 0.02, "{speed}x: {hz} Hz became {}", pitch(late));
        }
        let muted = left(&stems[1].1);
        assert!(muted[4_800..muted.len() / 2 - 4_800].iter().all(|v| v.abs() < 100.0));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mkv_remux_and_lossless_trim_roundtrip() {
    let dir = make_temp_dir("mkv_trim");
    let fps = 30_u32;
    let frame_dur = 10_000_000_i64 / fps as i64;
    let mut packets = Vec::new();
    for i in 0..90_usize {
        packets.push(make_h264_packet(i, i % 15 == 0, (i as i64) * frame_dur, frame_dur));
    }
    let pcm_1s = vec![0_u8; 48_000 * 4];
    for sec in 0..3_i64 {
        packets.push(EncodedPacket {
            track: PacketTrack::GameAudio,
            pts_100ns: sec * 10_000_000,
            dts_100ns: sec * 10_000_000,
            duration_100ns: 10_000_000,
            is_idr_keyframe: false,
            data: pcm_1s.clone().into(),
        });
    }

    let mkv_path = dir.join("clip.mkv");
    mux_packets_to_file(
        &mkv_path,
        &packets,
        640,
        360,
        fps,
        VideoCodec::H264,
        ContainerFormat::Mkv,
        false,
    )
    .expect("mux mkv");
    assert!(mkv_path.exists());

    let trimmed_mp4 = dir.join("clip_trim.mp4");
    let meta = edit_mp4_lossless(
        &mkv_path,
        &trimmed_mp4,
        &ClipEditSpec {
            start_secs: 0.5,
            end_secs: 2.0,
            ..Default::default()
        },
    )
    .expect("trim mkv via auto-remux");
    assert!(trimmed_mp4.exists());
    assert!(meta.duration_secs >= 1.3 && meta.duration_secs <= 2.2);
    assert_eq!(meta.width, 640);
    assert_eq!(meta.height, 360);
    assert!(!rewind::remuxer::probe_mp4_keyframe_times(&trimmed_mp4).is_empty());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn anticheat_safety_no_banned_win32_apis_or_unsafe_process_flags() {
    fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    collect_rs_files(&p, out);
                } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(p);
                }
            }
        }
    }

    let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files);
    assert!(!files.is_empty(), "expected Rust source files under src/");

    const BANNED_SYMBOLS: &[&str] = &[
        "ReadProcessMemory",
        "WriteProcessMemory",
        "NtReadVirtualMemory",
        "NtWriteVirtualMemory",
        "ZwReadVirtualMemory",
        "ZwWriteVirtualMemory",
        "SetWindowsHookEx",
        "SetWindowsHookExA",
        "SetWindowsHookExW",
        "WH_KEYBOARD_LL",
        "WH_MOUSE_LL",
        "WINEVENT_INCONTEXT",
        "CreateRemoteThread",
        "CreateRemoteThreadEx",
        "VirtualAllocEx",
        "VirtualProtectEx",
        "QueueUserAPC",
        "SetThreadContext",
        "NtCreateThreadEx",
        "NtOpenProcess",
        "ZwOpenProcess",
        "DeviceIoControl",
        "CreateService",
        "OpenSCManager",
        "TH32CS_SNAPMODULE",
        "Module32First",
        "Module32Next",
        "PROCESS_ALL_ACCESS",
        "PROCESS_VM_READ",
        "PROCESS_VM_WRITE",
        "PROCESS_VM_OPERATION",
        "PROCESS_CREATE_THREAD",
        "PROCESS_SET_INFORMATION",
        "PROCESS_SUSPEND_RESUME",
        "PROCESS_TERMINATE",
        "PROCESS_DUP_HANDLE",
    ];

    for path in &files {
        let content = fs::read_to_string(path).expect("read src file");
        for sym in BANNED_SYMBOLS {
            assert!(
                !content.contains(sym),
                "Anticheat safety violation: banned symbol `{sym}` found in {}",
                path.display()
            );
        }

        // Strip `//` line comments so multiline `OpenProcess(...)` calls and
        // exact `PROCESS_QUERY_INFORMATION` checks cannot be bypassed by line breaks.
        let code_only: String = content
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        let mut search_from = 0;
        while let Some(rel) = code_only[search_from..].find("PROCESS_QUERY_INFORMATION") {
            let abs = search_from + rel;
            let after = &code_only[abs + "PROCESS_QUERY_INFORMATION".len()..];
            let next_is_ident = after
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            assert!(
                next_is_ident,
                "Anticheat safety violation: unsafe `PROCESS_QUERY_INFORMATION` in {}",
                path.display(),
            );
            search_from = abs + "PROCESS_QUERY_INFORMATION".len();
        }

        let mut call_from = 0;
        while let Some(rel) = code_only[call_from..].find("OpenProcess(") {
            let abs = call_from + rel;
            let rest = &code_only[abs..];
            let end = rest.find(')').unwrap_or(rest.len());
            let call_expr = &rest[..end];
            assert!(
                call_expr.contains("PROCESS_QUERY_LIMITED_INFORMATION"),
                "Anticheat safety violation: `OpenProcess(` must use `PROCESS_QUERY_LIMITED_INFORMATION` in {}",
                path.display(),
            );
            call_from = abs + "OpenProcess(".len();
        }
    }
}

#[test]
fn mux_rejects_empty_and_audio_only_snapshots_without_creating_file() {
    let dir = make_temp_dir("empty_mux");
    let out_empty = dir.join("empty.mp4");
    let res_empty = mux_packets_to_file(
        &out_empty,
        &[],
        1920,
        1080,
        60,
        VideoCodec::Hevc,
        ContainerFormat::Mp4,
        false,
    );
    assert!(res_empty.is_err());
    assert!(!out_empty.exists());
    assert!(!out_empty.with_extension("mp4.tmp").exists());

    let audio_only = vec![EncodedPacket {
        track: PacketTrack::GameAudio,
        pts_100ns: 0,
        dts_100ns: 0,
        duration_100ns: 100_000,
        is_idr_keyframe: false,
        data: vec![0_u8; 64].into(),
    }];
    let out_audio = dir.join("audio_only.mp4");
    let res_audio = mux_packets_to_file(
        &out_audio,
        &audio_only,
        1920,
        1080,
        60,
        VideoCodec::Av1,
        ContainerFormat::Mp4,
        false,
    );
    assert!(res_audio.is_err());
    assert!(!out_audio.exists());
    let _ = fs::remove_dir_all(&dir);
}
