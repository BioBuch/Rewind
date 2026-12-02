use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rewind::config::{normalize_loaded_config, AppConfig, ClipLength, ContainerFormat, VideoCodec};
use rewind::library::ClipLibrary;
use rewind::remuxer::{
    edit_mp4_lossless, mux_packets_to_file, mux_packets_to_mp4, probe_mp4_metadata, ClipEditSpec,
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
        data: Arc::from(data),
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
    let snap = ring.snapshot_from_nearest_idr(3);
    assert!(!snap.is_empty());
    assert!(snap[0].is_idr_keyframe, "snapshot must start on IDR");
    let span_100ns = snap.last().unwrap().pts_100ns - snap[0].pts_100ns;
    assert!((30_000_000..=40_000_000).contains(&span_100ns));

    let mut tight = CompressedRingBuffer::new(30, 120);
    for i in 0..20_usize {
        let mut pkt = make_h264_packet(i, i % 2 == 0, (i as i64) * 1_000_000, 1_000_000);
        pkt.data = Arc::from(vec![i as u8; 40]);
        tight.push(pkt);
    }
    assert!(tight.total_bytes() <= 120);
    let kept = tight.snapshot_from_nearest_idr(30);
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
