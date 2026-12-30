use std::fs;
use std::ops::{Deref, Range};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Media::MediaFoundation::{
    eAVEncCommonRateControlMode_PeakConstrainedVBR, eAVEncH264VProfile_High, IMFAttributes,
    IMFMediaBuffer, IMFMediaType, IMFSample, IMFSinkWriter, IMFSourceReader, MFAudioFormat_AAC,
    MFAudioFormat_PCM, MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFCreateSourceReaderFromURL, MFShutdown, MFStartup,
    MFTranscodeContainerType_MPEG4, MFVideoArea, MFVideoFormat_H264, MFVideoFormat_HEVC,
    MFVideoFormat_NV12, MFVideoFormat_P010, MFVideoFormat_RGB32, MFNominalRange_16_235,
    MFVideoPrimaries_BT709, MFVideoTransFunc_709, MFVideoTransferMatrix_BT709,
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMaxBitRate,
    CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncH264CABACEnable, CODECAPI_AVEncMPVDefaultBPictureCount,
    CODECAPI_AVEncMPVGOPSize, MFSTARTUP_NOSOCKET, MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE,
    MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION,
    MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX, MF_PD_DURATION,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_ANY_STREAM,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_MEDIASOURCE,
    MF_TRANSCODE_CONTAINERTYPE, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::config::{store_exports_dir, AppConfig, ContainerFormat, VideoCodec};
use crate::library::sanitize_filename;
use crate::remuxer::build_kept_intervals;
use crate::win_ffi::{is_packaged, to_wide_null};

pub const DISCORD_LIMIT_BYTES: u64 = 20_000_000;

/// Below this video bitrate HEVC/AV1 saves enough space to be worth the
/// encoding cost (and the H.264 fallback when no hardware encoder supports it).
const DISCORD_HEVC_MAX_VIDEO_BPS: u32 = 4_000_000;

/// Maximum segment duration (seconds) allowed for re-encoding exports.
/// Longer videos must be trimmed first or exported with Original Quality (remux).
pub const MAX_ENCODE_DURATION_SECS: f32 = 600.0;

/// Video bitrate used by presets without a size cap (compatibility exports).
const UNCAPPED_VIDEO_BPS: u32 = 8_000_000;

/// One export target: a size cap, a codec preference, and the container/audio
/// settings needed to turn a clip into a shareable file.
///
/// Built-ins are a static table ([`ExportPresetKind::ALL`]); user choices (last
/// used preset, custom cap) live in `config.toml`. Platform limits drift, so the
/// table is versioned with the app and never fetched at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportPreset {
    pub kind: ExportPresetKind,
    /// Hard size cap in bytes. `None` means the export is not size-limited.
    pub target_bytes: Option<u64>,
    /// Width ceiling. `0` = no width cap.
    pub max_width: u32,
    /// Height ceiling. `0` = no height cap.
    pub max_height: u32,
    /// Frame-rate ceiling. `0` = no fps cap.
    pub max_fps: u32,
    /// Codec preference, most preferred first.
    pub codec_preference: [VideoCodec; 2],
    /// AAC bitrate. `0` = adapt to the clip length.
    pub audio_bps: u32,
    pub container: ContainerFormat,
    pub vertical_9_16: bool,
}

impl ExportPreset {
    /// The size the planner aims for (98.25% of the hard cap, matching the
    /// long-standing 19.65 MB Discord target).
    pub fn planning_target_bytes(self) -> Option<u64> {
        self.target_bytes.map(|b| b.saturating_mul(9825) / 10_000)
    }

    fn playable_with(mut self, hevc_decoder: bool) -> Self {
        if !hevc_decoder {
            self.codec_preference = [VideoCodec::H264; 2];
        }
        self
    }

    fn prefer_hevc(self, video_bps: u32) -> bool {
        self.codec_preference[0] == VideoCodec::Hevc && video_bps < DISCORD_HEVC_MAX_VIDEO_BPS
    }

    /// Original-quality exports are remuxed, never re-encoded.
    pub fn requires_encode(self) -> bool {
        self.kind != ExportPresetKind::OriginalQuality
    }

    /// Short label for the split pill.
    pub fn short_label(self, custom_cap_mb: u32) -> String {
        match self.kind {
            ExportPresetKind::Discord => "Discord 20MB".to_owned(),
            ExportPresetKind::CustomSizeCap => format!("{custom_cap_mb}MB cap"),
            ExportPresetKind::H264Compatibility => "H.264".to_owned(),
            ExportPresetKind::OriginalQuality => "Original".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportPresetKind {
    Discord,
    CustomSizeCap,
    H264Compatibility,
    OriginalQuality,
}

impl ExportPresetKind {
    pub const ALL: [Self; 4] = [
        Self::Discord,
        Self::CustomSizeCap,
        Self::H264Compatibility,
        Self::OriginalQuality,
    ];

    /// Stable key persisted in `config.toml`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Discord => "discord",
            Self::CustomSizeCap => "custom",
            Self::H264Compatibility => "h264",
            Self::OriginalQuality => "original",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "discord" => Some(Self::Discord),
            "custom" => Some(Self::CustomSizeCap),
            "h264" => Some(Self::H264Compatibility),
            "original" => Some(Self::OriginalQuality),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Discord => "Discord <20 MB",
            Self::CustomSizeCap => "Custom size cap",
            Self::H264Compatibility => "H.264 compatibility",
            Self::OriginalQuality => "Original quality",
        }
    }
}

pub fn preset_for_kind(kind: ExportPresetKind, custom_cap_mb: u32) -> ExportPreset {
    match kind {
        ExportPresetKind::Discord => ExportPreset {
            kind,
            target_bytes: Some(DISCORD_LIMIT_BYTES),
            max_width: 0,
            max_height: 1080,
            max_fps: 60,
            codec_preference: [VideoCodec::Hevc, VideoCodec::H264],
            audio_bps: 0,
            container: ContainerFormat::Mp4,
            vertical_9_16: false,
        },
        ExportPresetKind::CustomSizeCap => ExportPreset {
            kind,
            target_bytes: Some(custom_cap_mb.clamp(5, 500) as u64 * 1_000_000),
            max_width: 0,
            max_height: 1080,
            max_fps: 60,
            codec_preference: [VideoCodec::Hevc, VideoCodec::H264],
            audio_bps: 0,
            container: ContainerFormat::Mp4,
            vertical_9_16: false,
        },
        ExportPresetKind::H264Compatibility => ExportPreset {
            kind,
            target_bytes: None,
            max_width: 1920,
            max_height: 1080,
            max_fps: 60,
            codec_preference: [VideoCodec::H264, VideoCodec::H264],
            audio_bps: 128_000,
            container: ContainerFormat::Mp4,
            vertical_9_16: false,
        },
        ExportPresetKind::OriginalQuality => ExportPreset {
            kind,
            target_bytes: None,
            max_width: 0,
            max_height: 0,
            max_fps: 0,
            codec_preference: [VideoCodec::H264, VideoCodec::H264],
            audio_bps: 0,
            container: ContainerFormat::Mp4,
            vertical_9_16: false,
        },
    }
}

pub fn discord_preset() -> ExportPreset {
    preset_for_kind(ExportPresetKind::Discord, 0)
}

const MF_MEDIATYPE_VIDEO: GUID = GUID::from_u128(0x73646976_0000_0010_8000_00aa00389b71);
const MF_MEDIATYPE_AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);

#[repr(C)]
struct RawI64PropVariant {
    vt: u16,
    w1: u16,
    w2: u16,
    w3: u16,
    val: i64,
    _pad: i64,
}

#[derive(Debug, Clone, Copy)]
struct EncodePlan {
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    target_fps: u32,
    video_bps: u32,
    audio_bytes_per_sec: u32,
    prefer_hevc: bool,
}

fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

fn unpack_u32_pair(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, (v & 0xFFFF_FFFF) as u32)
}

fn compute_encode_plan(
    src_w: u32,
    src_h: u32,
    src_fps: u32,
    dur_secs: f32,
    has_audio: bool,
    preset: ExportPreset,
) -> EncodePlan {
    let dur = dur_secs.max(0.5) as f64;
    let audio_bytes_per_sec = if !has_audio {
        0
    } else if preset.audio_bps > 0 {
        preset.audio_bps / 8
    } else if dur <= 35.0 {
        16_000
    } else if dur <= 75.0 {
        12_000
    } else {
        8_000
    };
    let audio_bps = audio_bytes_per_sec * 8;
    let video_bps = match preset.planning_target_bytes() {
        Some(target) => {
            let total_bps = ((target as f64 * 8.0) / dur) as u32;
            total_bps.saturating_sub(audio_bps).clamp(100_000, 12_000_000)
        }
        None => UNCAPPED_VIDEO_BPS,
    };
    let prefer_hevc = preset.prefer_hevc(video_bps);

    let (ladder_h, ladder_fps) =
        if (prefer_hevc && video_bps >= 2_100_000) || video_bps >= 2_800_000 {
            (1080_u32, 60_u32)
        } else if (prefer_hevc && video_bps >= 900_000) || video_bps >= 1_400_000 {
            (720_u32, 60_u32)
        } else if video_bps >= 420_000 {
            (720_u32, 30_u32)
        } else if video_bps >= 260_000 {
            (540_u32, 30_u32)
        } else {
            (480_u32, 24_u32)
        };
    let max_h = if preset.max_height > 0 {
        ladder_h.min(preset.max_height)
    } else {
        ladder_h
    };
    let max_fps = if preset.max_fps > 0 {
        ladder_fps.min(preset.max_fps)
    } else {
        ladder_fps
    };

    let (mut out_w, mut out_h) = if src_h > max_h && src_h > 0 {
        let scale = max_h as f64 / src_h as f64;
        let w = (((src_w as f64 * scale).round() as u32) & !1).clamp(16, 16384);
        let h = (max_h & !1).clamp(16, 16384);
        (w, h)
    } else {
        ((src_w & !1).clamp(16, 16384), (src_h & !1).clamp(16, 16384))
    };
    if preset.max_width > 0 && out_w > preset.max_width {
        let scale = preset.max_width as f64 / out_w as f64;
        out_w = (preset.max_width & !1).clamp(16, 16384);
        out_h = (((out_h as f64 * scale).round() as u32) & !1).clamp(16, 16384);
    }

    let target_fps = src_fps.clamp(15, 240).min(max_fps).max(15);
    EncodePlan {
        src_w: (src_w & !1).max(2),
        src_h: (src_h & !1).max(2),
        out_w,
        out_h,
        target_fps,
        video_bps,
        audio_bytes_per_sec,
        prefer_hevc,
    }
}

/// Predicted export settings without touching the clip file.
///
/// Mirrors the first pass of [`compute_encode_plan`] so the UI can warn about
/// reduced resolution/fps before starting an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportPreview {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub video_bps: u32,
    pub audio_bytes_per_sec: u32,
    pub prefer_hevc: bool,
}

pub fn preview_export_plan(
    preset: ExportPreset,
    src_w: u32,
    src_h: u32,
    src_fps: u32,
    duration_secs: f32,
    has_audio: bool,
) -> ExportPreview {
    let preset = preset.playable_with(crate::capture::has_hevc_decoder());
    if !preset.requires_encode() {
        return ExportPreview {
            width: (src_w & !1).clamp(16, 16384),
            height: (src_h & !1).clamp(16, 16384),
            fps: src_fps.clamp(15, 240),
            video_bps: 0,
            audio_bytes_per_sec: 0,
            prefer_hevc: false,
        };
    }
    let plan = compute_encode_plan(
        src_w,
        src_h,
        src_fps,
        duration_secs,
        has_audio,
        preset,
    );
    ExportPreview {
        width: plan.out_w,
        height: plan.out_h,
        fps: plan.target_fps,
        video_bps: plan.video_bps,
        audio_bytes_per_sec: plan.audio_bytes_per_sec,
        prefer_hevc: plan.prefer_hevc,
    }
}

pub fn preview_discord_export(
    src_w: u32,
    src_h: u32,
    src_fps: u32,
    duration_secs: f32,
    has_audio: bool,
) -> ExportPreview {
    preview_export_plan(
        discord_preset(),
        src_w,
        src_h,
        src_fps,
        duration_secs,
        has_audio,
    )
}

/// Exports live outside the clips folder so `enforce_quota` never purges them.
/// Keep this path out of the clips tree: if `clips_folder` were an ancestor,
/// the quota scan would count files it can never delete.
pub fn exports_dir() -> PathBuf {
    exports_dir_for(is_packaged())
}

fn exports_dir_for(packaged: bool) -> PathBuf {
    if packaged {
        store_exports_dir()
    } else {
        AppConfig::app_data_dir().join("exports")
    }
}

pub fn export_path(title: &str, clip_id: i64, preset: ExportPreset) -> PathBuf {
    let dir = exports_dir();
    let _ = fs::create_dir_all(&dir);
    if !is_packaged() {
        prune_old_exports(&dir, 8);
    }
    let safe = sanitize_filename(title);
    let stem = if safe.is_empty() {
        format!("clip_{clip_id}")
    } else {
        safe
    };
    let suffix = match preset.kind {
        ExportPresetKind::Discord => "discord".to_owned(),
        // Include the cap so 10 MB and 50 MB exports of one clip don't clobber
        // each other.
        ExportPresetKind::CustomSizeCap => {
            format!("custom_{}mb", preset.target_bytes.unwrap_or(0) / 1_000_000)
        }
        ExportPresetKind::H264Compatibility => "h264".to_owned(),
        ExportPresetKind::OriginalQuality => "original".to_owned(),
    };
    dir.join(format!("{stem}_{suffix}.mp4"))
}

pub fn export_work_path(out_path: &Path) -> PathBuf {
    if is_packaged() {
        unique_work_path(out_path)
    } else {
        out_path.to_path_buf()
    }
}

fn unique_work_path(out_path: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    out_path.with_extension(format!("{}-{seq}.part.mp4", std::process::id()))
}

pub fn finish_export(work_path: &Path, out_path: &Path) -> Result<PathBuf, String> {
    if work_path == out_path {
        return Ok(out_path.to_path_buf());
    }
    move_without_replacing(work_path, out_path).map_err(|e| {
        let _ = fs::remove_file(work_path);
        format!("finalize export file: {e}")
    })
}

fn move_without_replacing(from: &Path, wanted: &Path) -> windows::core::Result<PathBuf> {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
    let stem = wanted.file_stem().unwrap_or_default().to_string_lossy();
    let source = to_wide_null(&from.to_string_lossy());
    let mut copy = 1_u32;
    loop {
        let target = if copy == 1 {
            wanted.to_path_buf()
        } else {
            wanted.with_file_name(format!("{stem} ({copy}).mp4"))
        };
        let target_wide = to_wide_null(&target.to_string_lossy());
        let moved = unsafe {
            MoveFileExW(PCWSTR(source.as_ptr()), PCWSTR(target_wide.as_ptr()), MOVE_FILE_FLAGS(0))
        };
        match moved {
            Ok(()) => return Ok(target),
            Err(e)
                if e.code() == ERROR_ALREADY_EXISTS.to_hresult()
                    || e.code() == ERROR_FILE_EXISTS.to_hresult() =>
            {
                copy += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

pub fn discord_export_path(title: &str, clip_id: i64) -> PathBuf {
    export_path(title, clip_id, discord_preset())
}

fn prune_old_exports(dir: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("mp4") {
                return None;
            }
            let m = e.metadata().ok()?.modified().ok()?;
            Some((m, p))
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, p) in files.into_iter().skip(keep) {
        let _ = fs::remove_file(p);
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ExportEdits<'a> {
    pub track_volumes: &'a [(usize, f32)],
    pub cut_ranges: &'a [(f32, f32)],
    pub audio_mute_ranges: &'a [(usize, f32, f32)],
    pub speed: f32,
}

#[allow(clippy::too_many_arguments)]
pub fn encode_for_preset_with_mix(
    src_path: &Path,
    out_path: &Path,
    preset: ExportPreset,
    trim_range: Option<(f32, f32)>,
    duration_hint_secs: f32,
    progress_pct: &Arc<AtomicU32>,
    cancel: &AtomicBool,
    edits: ExportEdits<'_>,
) -> Result<(PathBuf, u64), String> {
    encode_for_preset_inner(
        src_path,
        out_path,
        preset,
        trim_range,
        duration_hint_secs,
        progress_pct,
        cancel,
        edits,
    )
}

pub fn encode_for_discord_with_mix(
    src_path: &Path,
    out_path: &Path,
    trim_range: Option<(f32, f32)>,
    duration_hint_secs: f32,
    progress_pct: &Arc<AtomicU32>,
    cancel: &AtomicBool,
    edits: ExportEdits<'_>,
) -> Result<(PathBuf, u64), String> {
    encode_for_preset_with_mix(
        src_path,
        out_path,
        discord_preset(),
        trim_range,
        duration_hint_secs,
        progress_pct,
        cancel,
        edits,
    )
}

pub fn encode_for_discord_cancellable(
    src_path: &Path,
    out_path: &Path,
    trim_range: Option<(f32, f32)>,
    duration_hint_secs: f32,
    progress_pct: &Arc<AtomicU32>,
    cancel: &AtomicBool,
) -> Result<(PathBuf, u64), String> {
    encode_for_preset_with_mix(
        src_path,
        out_path,
        discord_preset(),
        trim_range,
        duration_hint_secs,
        progress_pct,
        cancel,
        ExportEdits::default(),
    )
}

#[allow(clippy::too_many_arguments)]
fn encode_for_preset_inner(
    src_path: &Path,
    out_path: &Path,
    preset: ExportPreset,
    trim_range: Option<(f32, f32)>,
    duration_hint_secs: f32,
    progress_pct: &Arc<AtomicU32>,
    cancel: &AtomicBool,
    edits: ExportEdits<'_>,
) -> Result<(PathBuf, u64), String> {
    let preset = preset.playable_with(crate::capture::has_hevc_decoder());
    if !src_path.exists() {
        return Err("Source clip file does not exist".to_owned());
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".to_owned());
    }
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create export dir: {e}"))?;
    }
    progress_pct.store(1, Ordering::Release);

    let (src_w, src_h, src_fps, probed_dur, has_audio) =
        probe_source_video(src_path, duration_hint_secs)?;
    let full_dur = probed_dur.max(duration_hint_secs).max(0.5);
    let (start_s, end_s) = match trim_range {
        Some((s, e)) if e - s >= 0.3 => {
            let st = s.clamp(0.0, (full_dur - 0.3).max(0.0));
            let en = e.clamp((st + 0.3).min(full_dur), full_dur);
            (st, en)
        }
        _ => (0.0, full_dur),
    };
    let kept = build_kept_intervals(start_s, end_s, edits.cut_ranges);
    if kept.is_empty() {
        return Err("Nothing left in clip after cuts".to_owned());
    }
    let speed = crate::stretch::clip_speed(edits.speed);
    let seg_dur = (kept.iter().map(|(s, e)| e - s).sum::<f32>() / speed).max(0.5);
    if preset.requires_encode() && seg_dur > MAX_ENCODE_DURATION_SECS {
        return Err(format!(
            "Video is too long to encode ({:.0}s > {:.0}s max). Trim it to 10 minutes or less, or export Original Quality.",
            seg_dur, MAX_ENCODE_DURATION_SECS
        ));
    }

    let out_fps = (src_fps as f32 * speed).round() as u32;
    let mut plan = compute_encode_plan(src_w, src_h, out_fps, seg_dur, has_audio, preset);

    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
    let tmp_seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = out_path.with_extension(format!(
        "{}.{tmp_seq}.tmp.mp4",
        preset.kind.key()
    ));
    struct TempFileGuard(Option<PathBuf>);
    impl Drop for TempFileGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let mut tmp_guard = TempFileGuard(Some(tmp_path.clone()));
    run_with_fallbacks(
        src_path,
        &tmp_path,
        &kept,
        plan,
        has_audio,
        progress_pct,
        0,
        95,
        cancel,
        edits,
    )?;

    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&tmp_path);
        return Err("Cancelled".to_owned());
    }

    let mut actual_size = fs::metadata(&tmp_path)
        .map_err(|e| format!("read output size: {e}"))?
        .len();

    if let (Some(limit), Some(planning_target)) =
        (preset.target_bytes, preset.planning_target_bytes())
    {
        for attempt in 0..3 {
            if actual_size <= limit {
                break;
            }
            let scaled_bps = ((plan.video_bps as u128 * (planning_target as u128 * 90 / 100))
                / (actual_size as u128))
                .clamp(80_000, plan.video_bps.saturating_sub(10_000).max(80_000) as u128)
                as u32;
            plan.video_bps = scaled_bps;
            plan.prefer_hevc = preset.prefer_hevc(plan.video_bps);
            if (plan.video_bps < 400_000 || attempt >= 1) && plan.out_h > 480 {
                let scale = 480.0 / (plan.out_h as f64);
                plan.out_w = (((plan.out_w as f64 * scale).round() as u32) & !1).max(16);
                plan.out_h = 480;
                plan.target_fps = plan.target_fps.min(24);
            } else if attempt >= 2 && plan.out_h > 360 {
                let scale = 360.0 / (plan.out_h as f64);
                plan.out_w = (((plan.out_w as f64 * scale).round() as u32) & !1).max(16);
                plan.out_h = 360;
                plan.target_fps = plan.target_fps.min(20);
            }
            run_with_fallbacks(
                src_path,
                &tmp_path,
                &kept,
                plan,
                has_audio,
                progress_pct,
                50,
                99,
                cancel,
                edits,
            )?;
            actual_size = fs::metadata(&tmp_path)
                .map_err(|e| format!("read retry output size: {e}"))?
                .len();
        }

        if actual_size > limit {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "Exported clip ({:.1} MB) still exceeds the {} MB size cap",
                actual_size as f64 / 1_000_000.0,
                limit / 1_000_000
            ));
        }
    }

    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&tmp_path);
        return Err("Cancelled".to_owned());
    }
    if out_path.exists() {
        let _ = fs::remove_file(out_path);
    }
    fs::rename(&tmp_path, out_path).map_err(|e| format!("finalize export file: {e}"))?;
    tmp_guard.0 = None;
    progress_pct.store(100, Ordering::Release);
    Ok((out_path.to_path_buf(), actual_size))
}

fn probe_source_video(
    src_path: &Path,
    dur_hint: f32,
) -> Result<(u32, u32, u32, f32, bool), String> {
    unsafe {
        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe {
                        CoUninitialize();
                    }
                }
            }
        }
        let _com_guard = ComGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).map_err(|e| format!("MFStartup: {e}"))?;
        let res = (|| -> Result<(u32, u32, u32, f32, bool), String> {
            let wide = to_wide_null(&src_path.to_string_lossy());
            let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None)
                .map_err(|e| format!("open source clip: {e}"))?;
            let (vid_idx, aud_indices) = find_stream_indices(&reader);
            let vid_idx = vid_idx.ok_or_else(|| "Source clip has no video stream".to_owned())?;
            let mt = reader
                .GetNativeMediaType(vid_idx, 0)
                .or_else(|_| reader.GetCurrentMediaType(vid_idx))
                .map_err(|e| format!("read video media type: {e}"))?;
            let packed_sz = mt
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .unwrap_or(pack_u32_pair(1920, 1080));
            let (coded_w, coded_h) = unpack_u32_pair(packed_sz);
            let (w, h) = read_display_aperture(&mt)
                .map(|(w, h, _, _)| (w, h))
                .unwrap_or((coded_w, coded_h));
            let fps_packed = mt
                .GetUINT64(&MF_MT_FRAME_RATE)
                .unwrap_or(pack_u32_pair(60, 1));
            let (fnum, fden) = unpack_u32_pair(fps_packed);
            let fps = if fnum > 0 && fden > 0 {
                ((fnum as f64 / fden as f64).round() as u32).clamp(15, 240)
            } else {
                60
            };
            let dur_secs = read_reader_duration_secs(&reader).unwrap_or(dur_hint.max(0.5));
            Ok((w.max(16), h.max(16), fps, dur_secs, !aud_indices.is_empty()))
        })();
        let _ = MFShutdown();
        res
    }
}

unsafe fn find_stream_indices(reader: &IMFSourceReader) -> (Option<u32>, Vec<u32>) {
    let mut vid = None;
    let mut aud = Vec::new();
    for idx in 0..16_u32 {
        let Ok(mt) = reader.GetNativeMediaType(idx, 0) else {
            continue;
        };
        if let Ok(major) = mt.GetMajorType() {
            if major == MF_MEDIATYPE_VIDEO && vid.is_none() {
                vid = Some(idx);
            } else if major == MF_MEDIATYPE_AUDIO {
                aud.push(idx);
            }
        }
    }
    (vid, aud)
}

unsafe fn read_display_aperture(mt: &IMFMediaType) -> Option<(u32, u32, u32, u32)> {
    let mut area = MFVideoArea::default();
    let bytes = std::slice::from_raw_parts_mut(
        (&mut area as *mut MFVideoArea) as *mut u8,
        std::mem::size_of::<MFVideoArea>(),
    );
    if mt.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok()
        && area.Area.cx > 0
        && area.Area.cy > 0
    {
        let cx = area.OffsetX.value.max(0) as u32 & !1;
        let cy = area.OffsetY.value.max(0) as u32 & !1;
        return Some((area.Area.cx as u32, area.Area.cy as u32, cx, cy));
    }
    None
}

unsafe fn read_reader_duration_secs(reader: &IMFSourceReader) -> Option<f32> {
    let pv = reader
        .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
        .ok()?;
    let raw = &*(&pv as *const windows::core::PROPVARIANT as *const RawI64PropVariant);
    if raw.vt == 20 || raw.vt == 21 {
        let dur_100ns = raw.val;
        if dur_100ns > 0 {
            return Some((dur_100ns as f64 / 10_000_000.0) as f32);
        }
    }
    None
}

unsafe fn seek_reader_to(reader: &IMFSourceReader, secs: f32) {
    let pos_100ns = (secs.max(0.0) as f64 * 10_000_000.0) as i64;
    let pv = RawI64PropVariant {
        vt: 20,
        w1: 0,
        w2: 0,
        w3: 0,
        val: pos_100ns,
        _pad: 0,
    };
    let _ = reader.SetCurrentPosition(
        &GUID::zeroed(),
        &pv as *const RawI64PropVariant as *const windows::core::PROPVARIANT,
    );
}

fn export_time_100ns(ts: i64, kept: &[(f32, f32)]) -> Option<i64> {
    let mut before = 0_i64;
    for &(start, end) in kept {
        let (start, end) = (secs_to_100ns(start), secs_to_100ns(end));
        if (start..=end).contains(&ts) {
            return Some(before + ts - start);
        }
        before += end - start;
    }
    None
}

fn pcm_byte_at(secs: f32) -> usize {
    ((secs.max(0.0) as f64 * 48_000.0) as usize) * 4
}

fn keep_intervals_pcm(pcm: Vec<u8>, kept: &[(f32, f32)]) -> Vec<u8> {
    if kept.len() < 2 {
        return pcm;
    }
    let origin = pcm_byte_at(kept[0].0);
    let mut out = Vec::with_capacity(pcm.len());
    for &(start, end) in kept {
        let from = (pcm_byte_at(start) - origin).min(pcm.len());
        let to = (pcm_byte_at(end) - origin).min(pcm.len());
        out.extend_from_slice(&pcm[from..to]);
    }
    out
}

fn muted_bytes(track: usize, start_secs: f32, mutes: &[(usize, f32, f32)]) -> Vec<Range<usize>> {
    let origin = pcm_byte_at(start_secs);
    let at = |secs: f32| pcm_byte_at(secs).saturating_sub(origin);
    mutes
        .iter()
        .filter(|m| m.0 == track)
        .map(|&(_, a, b)| at(a.min(b))..at(a.max(b)))
        .collect()
}

struct ExportTrack<P> {
    pcm: P,
    gain: f32,
    muted: Vec<Range<usize>>,
}

fn secs_to_100ns(secs: f32) -> i64 {
    (secs.max(0.0) as f64 * 10_000_000.0) as i64
}

const AUD_FRAMES_PER_CHUNK: usize = 4800;

fn decode_mixed_audio(
    src_path: &Path,
    indices: &[u32],
    kept: &[(f32, f32)],
    cancel: &AtomicBool,
    edits: ExportEdits<'_>,
) -> Result<Vec<u8>, String> {
    let (Some(&(start_secs, _)), Some(&(_, end_secs))) = (kept.first(), kept.last()) else {
        return Ok(Vec::new());
    };
    if indices.is_empty() {
        return Ok(Vec::new());
    }
    let track_names = crate::remuxer::probe_mp4_audio_track_names(src_path);
    let has_master = indices.len() >= 2
        && track_names.len() >= 2
        && track_names
            .first()
            .is_some_and(|n| crate::remuxer::is_mix_track_name(n));
    let mut ordered: Vec<u32> = indices.to_vec();
    if ordered.len() > 1 {
        ordered.reverse();
    }
    let selected: Vec<(usize, u32)> = if has_master {
        if !edits.track_volumes.is_empty() || !edits.audio_mute_ranges.is_empty() {
            ordered
                .into_iter()
                .skip(1)
                .enumerate()
                .collect()
        } else {
            vec![(0, ordered[0])]
        }
    } else {
        ordered.into_iter().enumerate().collect()
    };
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_err() {
            if com_ok {
                CoUninitialize();
            }
            return Ok(Vec::new());
        }
        let mut tracks = Vec::with_capacity(selected.len());
        let mut complete = true;
        for (stem_idx, idx) in selected {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            let gain = edits
                .track_volumes
                .iter()
                .find(|&&(i, _)| i == stem_idx)
                .map(|&(_, v)| v)
                .unwrap_or(1.0)
                .clamp(0.0, 2.0);
            if gain <= 0.001 {
                continue;
            }
            let Some(pcm) = crate::player::decode_single_audio_stream_window(
                src_path,
                idx,
                start_secs,
                end_secs,
                true,
                cancel,
            ) else {
                complete = cancel.load(Ordering::Acquire);
                break;
            };
            complete &= pcm.complete;
            if !pcm.is_empty() {
                let muted = muted_bytes(stem_idx, start_secs, edits.audio_mute_ranges);
                tracks.push(ExportTrack { pcm, gain, muted });
            }
        }
        let _ = MFShutdown();
        if com_ok {
            CoUninitialize();
        }
        if !complete {
            return Err("Could not read all the sound of this clip".to_owned());
        }
        let mixed = mix_segment_weighted(&tracks, 0.0, (end_secs - start_secs).max(0.05));
        let mixed = keep_intervals_pcm(mixed, kept);
        Ok(if crate::stretch::clip_speed(edits.speed) == 1.0 {
            mixed
        } else {
            crate::stretch::stretch_pcm(&mixed, edits.speed)
        })
    }
}

fn mix_segment_weighted<P: Deref<Target = [u8]>>(
    tracks: &[ExportTrack<P>],
    start_secs: f32,
    end_secs: f32,
) -> Vec<u8> {
    if tracks.is_empty() {
        return Vec::new();
    }
    let start_byte = ((start_secs.max(0.0) * 48_000.0) as usize) * 4;
    let end_byte = ((end_secs.max(start_secs) * 48_000.0) as usize) * 4;
    let frames = end_byte.saturating_sub(start_byte) / 4;
    if frames == 0 {
        return Vec::new();
    }
    let mut out = vec![0_u8; frames * 4];
    let mut acc_buf = vec![0_i32; 48_000 * 2];
    let mut done = 0_usize;
    while done < frames {
        let n = (frames - done).min(48_000);
        let acc = &mut acc_buf[..n * 2];
        acc.fill(0);
        for ExportTrack { pcm: tr, gain: tr_gain, muted } in tracks {
            let base = start_byte + done * 4;
            if base >= tr.len() {
                continue;
            }
            let m = ((tr.len() - base) / 4).min(n);
            for i in 0..m {
                let o = base + i * 4;
                if muted.iter().any(|m| m.contains(&o)) {
                    continue;
                }
                acc[i * 2] += (i16::from_le_bytes([tr[o], tr[o + 1]]) as f32 * *tr_gain) as i32;
                acc[i * 2 + 1] += (i16::from_le_bytes([tr[o + 2], tr[o + 3]]) as f32 * *tr_gain) as i32;
            }
        }
        let mut peak = 0_i32;
        for v in acc.iter() {
            peak = peak.max(v.abs());
        }
        let gain = if peak > 32_767 {
            32_767.0 / peak as f32
        } else {
            1.0
        };
        let dst = &mut out[done * 4..(done + n) * 4];
        for i in 0..n {
            let l = scale_pcm_sample(acc[i * 2], gain).to_le_bytes();
            let r = scale_pcm_sample(acc[i * 2 + 1], gain).to_le_bytes();
            dst[i * 4..i * 4 + 2].copy_from_slice(&l);
            dst[i * 4 + 2..i * 4 + 4].copy_from_slice(&r);
        }
        done += n;
    }
    out
}

fn scale_pcm_sample(v: i32, gain: f32) -> i16 {
    if gain == 1.0 {
        return v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    }
    let scaled = v as f32 * gain;
    if scaled >= 32_767.0 {
        32_767
    } else if scaled <= -32_768.0 {
        -32_768
    } else {
        scaled as i16
    }
}

fn flush_audio(
    writer: &IMFSinkWriter,
    sink_idx: u32,
    pcm: &[u8],
    cursor_frames: &mut usize,
    until_rel: i64,
) -> Result<(), String> {
    let total = pcm.len() / 4;
    while *cursor_frames < total {
        let chunk = (total - *cursor_frames).min(AUD_FRAMES_PER_CHUNK);
        let chunk_end = (*cursor_frames as i64 + chunk as i64) * 10_000_000 / 48_000;
        if chunk_end > until_rel {
            break;
        }
        let ts = (*cursor_frames as i64) * 10_000_000 / 48_000;
        write_audio_sample(writer, sink_idx, pcm, *cursor_frames, chunk, ts)?;
        *cursor_frames += chunk;
    }
    Ok(())
}

fn write_audio_sample(
    writer: &IMFSinkWriter,
    sink_idx: u32,
    pcm: &[u8],
    frame_off: usize,
    frames: usize,
    ts: i64,
) -> Result<(), String> {
    let bytes = frames * 4;
    let start = frame_off * 4;
    if start + bytes > pcm.len() {
        return Ok(());
    }
    unsafe {
        let sample = MFCreateSample().map_err(|e| format!("audio sample: {e}"))?;
        let buf = MFCreateMemoryBuffer(bytes as u32).map_err(|e| format!("audio buffer: {e}"))?;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        buf.Lock(&mut ptr, None, None)
            .map_err(|e| format!("lock audio: {e}"))?;
        let copied = if ptr.is_null() {
            false
        } else {
            std::ptr::copy_nonoverlapping(pcm[start..start + bytes].as_ptr(), ptr, bytes);
            true
        };
        let _ = buf.Unlock();
        if !copied {
            return Ok(());
        }
        let _ = buf.SetCurrentLength(bytes as u32);
        let _ = sample.AddBuffer(&buf);
        let _ = sample.SetSampleTime(ts);
        let _ = sample.SetSampleDuration((frames as i64) * 10_000_000 / 48_000);
        writer
            .WriteSample(sink_idx, &sample)
            .map_err(|e| format!("write audio: {e}"))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_with_fallbacks(
    src_path: &Path,
    tmp_path: &Path,
    kept: &[(f32, f32)],
    plan: EncodePlan,
    has_audio: bool,
    progress_pct: &Arc<AtomicU32>,
    pct_min: u32,
    pct_max: u32,
    cancel: &AtomicBool,
    edits: ExportEdits<'_>,
) -> Result<(), String> {
    let attempts: &[(bool, bool)] = if plan.prefer_hevc {
        &[(true, true), (false, true), (false, false)]
    } else {
        &[(false, true), (false, false)]
    };
    let mut last_err = String::from("Transcode failed");
    for &(use_hevc, use_hw) in attempts.iter() {
        let _ = fs::remove_file(tmp_path);
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled".to_owned());
        }
        match transcode_pass(
            src_path,
            tmp_path,
            kept,
            plan,
            has_audio,
            use_hevc,
            use_hw,
            progress_pct,
            pct_min,
            pct_max,
            cancel,
            edits,
        ) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if cancel.load(Ordering::Acquire) {
                    let _ = fs::remove_file(tmp_path);
                    return Err("Cancelled".to_owned());
                }
                last_err = e;
            }
        }
    }
    Err(last_err)
}

#[allow(clippy::too_many_arguments)]
fn transcode_pass(
    src_path: &Path,
    out_path: &Path,
    kept: &[(f32, f32)],
    plan: EncodePlan,
    want_audio: bool,
    use_hevc: bool,
    use_hardware_encoder: bool,
    progress_pct: &Arc<AtomicU32>,
    pct_min: u32,
    pct_max: u32,
    cancel: &AtomicBool,
    edits: ExportEdits<'_>,
) -> Result<(), String> {
    let start_secs = kept.first().map_or(0.0, |k| k.0);
    let end_secs = kept.last().map_or(0.0, |k| k.1);
    let speed = crate::stretch::clip_speed(edits.speed) as f64;
    unsafe {
        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe {
                        CoUninitialize();
                    }
                }
            }
        }
        let _com_guard = ComGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).map_err(|e| format!("MFStartup: {e}"))?;

        let result = (|| -> Result<(), String> {
            let mut r_attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut r_attrs, 2).map_err(|e| format!("reader attrs: {e}"))?;
            let r_attrs = r_attrs.ok_or_else(|| "missing reader attrs".to_owned())?;
            let _ = r_attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
            let _ = r_attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);

            let src_wide = to_wide_null(&src_path.to_string_lossy());
            let reader = MFCreateSourceReaderFromURL(PCWSTR(src_wide.as_ptr()), &r_attrs)
                .map_err(|e| format!("open reader: {e}"))?;

            let (vid_idx, aud_indices) = find_stream_indices(&reader);
            let vid_idx = vid_idx.ok_or_else(|| "no video stream".to_owned())?;
            let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
            reader
                .SetStreamSelection(vid_idx, true)
                .map_err(|e| format!("select video: {e}"))?;

            let native_fourcc = reader
                .GetNativeMediaType(vid_idx, 0)
                .ok()
                .and_then(|mt| mt.GetGUID(&MF_MT_SUBTYPE).ok())
                .map(|g| g.data1)
                .unwrap_or(0);
            crate::log::info(
                "transcode",
                &format!(
                    "src={} subtype={}",
                    src_path.display(),
                    fourcc_str(native_fourcc)
                ),
            );

            let reader_vid_mt = MFCreateMediaType().map_err(|e| format!("vid mt: {e}"))?;
            reader_vid_mt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO)
                .map_err(|e| e.to_string())?;
            let mut active_subtype = MFVideoFormat_NV12;
            let mut set_ok = false;
            for cand in [MFVideoFormat_NV12, MFVideoFormat_P010, MFVideoFormat_RGB32] {
                reader_vid_mt
                    .SetGUID(&MF_MT_SUBTYPE, &cand)
                    .map_err(|e| e.to_string())?;
                if reader.SetCurrentMediaType(vid_idx, None, &reader_vid_mt).is_ok() {
                    active_subtype = cand;
                    set_ok = true;
                    break;
                }
            }
            if !set_ok {
                return Err(format!(
                    "No video decoder available for {} ({}). Install the AV1, HEVC, or H.264 Video Extension.",
                    src_path.display(),
                    fourcc_str(native_fourcc)
                ));
            }
            let mut scratch_nv12: Vec<u8> = Vec::new();

            let cur_vid_mt = reader
                .GetCurrentMediaType(vid_idx)
                .map_err(|e| format!("get cur vid mt: {e}"))?;
            let (mut src_coded_w, mut src_coded_h) = unpack_u32_pair(
                cur_vid_mt
                    .GetUINT64(&MF_MT_FRAME_SIZE)
                    .unwrap_or(pack_u32_pair(plan.out_w, plan.out_h)),
            );
            let (mut src_vis_w, mut src_vis_h, mut src_crop_x, mut src_crop_y) =
                read_display_aperture(&cur_vid_mt).unwrap_or((plan.src_w, plan.src_h, 0, 0));
            src_crop_x = src_crop_x.min(src_coded_w.saturating_sub(2)) & !1;
            src_crop_y = src_crop_y.min(src_coded_h.saturating_sub(2)) & !1;
            src_vis_w = (src_vis_w.min(plan.src_w).min(src_coded_w - src_crop_x) & !1).max(2);
            src_vis_h = (src_vis_h.min(plan.src_h).min(src_coded_h - src_crop_y) & !1).max(2);
            let mut src_stride = (cur_vid_mt
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .unwrap_or(src_coded_w) as i32)
                .unsigned_abs()
                .max(src_coded_w);

            let mixed_audio = if want_audio {
                decode_mixed_audio(src_path, &aud_indices, kept, cancel, edits)?
            } else {
                Vec::new()
            };

            let mut w_attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut w_attrs, 2).map_err(|e| format!("writer attrs: {e}"))?;
            let w_attrs = w_attrs.ok_or_else(|| "missing writer attrs".to_owned())?;
            if use_hardware_encoder {
                let _ = w_attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
            }
            let _ = w_attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4);

            let out_wide = to_wide_null(&out_path.to_string_lossy());
            let writer: IMFSinkWriter =
                MFCreateSinkWriterFromURL(PCWSTR(out_wide.as_ptr()), None, &w_attrs)
                    .map_err(|e| format!("create sink writer: {e}"))?;

            let vid_out_mt = MFCreateMediaType().map_err(|e| e.to_string())?;
            vid_out_mt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO)
                .map_err(|e| e.to_string())?;
            vid_out_mt
                .SetGUID(
                    &MF_MT_SUBTYPE,
                    if use_hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 },
                )
                .map_err(|e| e.to_string())?;
            if !use_hevc {
                vid_out_mt
                    .SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)
                    .map_err(|e| e.to_string())?;
            }
            vid_out_mt
                .SetUINT32(&MF_MT_AVG_BITRATE, plan.video_bps)
                .map_err(|e| e.to_string())?;
            vid_out_mt
                .SetUINT32(&MF_MT_INTERLACE_MODE, 2)
                .map_err(|e| e.to_string())?;
            vid_out_mt
                .SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(plan.out_w, plan.out_h))
                .map_err(|e| e.to_string())?;
            vid_out_mt
                .SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(plan.target_fps, 1))
                .map_err(|e| e.to_string())?;
            vid_out_mt
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))
                .map_err(|e| e.to_string())?;
            let _ = vid_out_mt.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
            let _ = vid_out_mt.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
            let _ = vid_out_mt.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
            let _ = vid_out_mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
            let sink_vid_idx = writer
                .AddStream(&vid_out_mt)
                .map_err(|e| format!("add H264 stream: {e}"))?;

            let vid_in_mt = MFCreateMediaType().map_err(|e| e.to_string())?;
            vid_in_mt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO)
                .map_err(|e| e.to_string())?;
            vid_in_mt
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(|e| e.to_string())?;
            vid_in_mt
                .SetUINT32(&MF_MT_INTERLACE_MODE, 2)
                .map_err(|e| e.to_string())?;
            vid_in_mt
                .SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(plan.out_w, plan.out_h))
                .map_err(|e| e.to_string())?;
            vid_in_mt
                .SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(plan.target_fps, 1))
                .map_err(|e| e.to_string())?;
            vid_in_mt
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))
                .map_err(|e| e.to_string())?;
            vid_in_mt
                .SetUINT32(&MF_MT_DEFAULT_STRIDE, plan.out_w)
                .map_err(|e| e.to_string())?;
            let _ = vid_in_mt.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
            let _ = vid_in_mt.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
            let _ = vid_in_mt.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
            let _ = vid_in_mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);

            let max_bps = (plan.video_bps as u64 * 2).min(14_000_000) as u32;
            let buf_sz = (plan.video_bps / 2).max(200_000);
            let gop = (plan.target_fps * 5).max(120);

            let mut enc_attrs_opt: Option<IMFAttributes> = None;
            if MFCreateAttributes(&mut enc_attrs_opt, 7).is_ok() {
                if let Some(ea) = &enc_attrs_opt {
                    let _ = ea.SetUINT32(
                        &CODECAPI_AVEncCommonRateControlMode,
                        eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32,
                    );
                    let _ = ea.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, plan.video_bps);
                    let _ = ea.SetUINT32(&CODECAPI_AVEncCommonMaxBitRate, max_bps);
                    let _ = ea.SetUINT32(&CODECAPI_AVEncCommonBufferSize, buf_sz);
                    if !use_hevc {
                        let _ = ea.SetUINT32(&CODECAPI_AVEncH264CABACEnable, 1);
                    }
                    let _ = ea.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0);
                    let _ = ea.SetUINT32(&CODECAPI_AVEncMPVGOPSize, gop);
                }
            }

            let set_res = match &enc_attrs_opt {
                Some(ea) => writer
                    .SetInputMediaType(sink_vid_idx, &vid_in_mt, ea)
                    .or_else(|_| writer.SetInputMediaType(sink_vid_idx, &vid_in_mt, None)),
                None => writer.SetInputMediaType(sink_vid_idx, &vid_in_mt, None),
            };
            set_res.map_err(|e| format!("set H264 input NV12: {e}"))?;

            let sink_aud_idx = if !mixed_audio.is_empty() && plan.audio_bytes_per_sec > 0 {
                let aud_out_mt = MFCreateMediaType().map_err(|e| e.to_string())?;
                aud_out_mt
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_AUDIO)
                    .map_err(|e| e.to_string())?;
                aud_out_mt
                    .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)
                    .map_err(|e| e.to_string())?;
                aud_out_mt
                    .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                    .map_err(|e| e.to_string())?;
                aud_out_mt
                    .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)
                    .map_err(|e| e.to_string())?;
                aud_out_mt
                    .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)
                    .map_err(|e| e.to_string())?;
                aud_out_mt
                    .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, plan.audio_bytes_per_sec)
                    .map_err(|e| e.to_string())?;
                let s_idx = writer
                    .AddStream(&aud_out_mt)
                    .map_err(|e| format!("add AAC stream: {e}"))?;

                let aud_in_mt = MFCreateMediaType().map_err(|e| e.to_string())?;
                aud_in_mt
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_AUDIO)
                    .map_err(|e| e.to_string())?;
                aud_in_mt
                    .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                    .map_err(|e| e.to_string())?;
                aud_in_mt
                    .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                    .map_err(|e| e.to_string())?;
                aud_in_mt
                    .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)
                    .map_err(|e| e.to_string())?;
                aud_in_mt
                    .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)
                    .map_err(|e| e.to_string())?;
                aud_in_mt
                    .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)
                    .map_err(|e| e.to_string())?;
                aud_in_mt
                    .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 192_000)
                    .map_err(|e| e.to_string())?;
                writer
                    .SetInputMediaType(s_idx, &aud_in_mt, None)
                    .map_err(|e| format!("set AAC input PCM: {e}"))?;
                Some(s_idx)
            } else {
                None
            };

            writer
                .BeginWriting()
                .map_err(|e| format!("BeginWriting: {e}"))?;

            if start_secs > 0.05 {
                seek_reader_to(&reader, start_secs);
            }

            let start_100ns = (start_secs.max(0.0) as f64 * 10_000_000.0) as i64;
            let end_100ns = (end_secs.max(start_secs + 0.1) as f64 * 10_000_000.0) as i64;
            let span = kept.iter().map(|&(s, e)| secs_to_100ns(e) - secs_to_100ns(s)).sum::<i64>();
            let seg_span_100ns = ((span as f64 / speed) as i64).max(1_000_000);
            let frame_dur_100ns = (10_000_000_i64) / (plan.target_fps.max(1) as i64);
            let out_nv12_bytes = (plan.out_w as usize) * (plan.out_h as usize) * 3 / 2;
            let out_buf_u32 = u32::try_from(out_nv12_bytes)
                .map_err(|_| "output frame buffer size overflow".to_owned())?;

            let mut next_vid_pts: i64 = 0;
            let mut vid_done = false;
            let mut aud_cursor_frames = 0_usize;
            let mut written_vid_frames = 0_u64;
            let mut last_pct = pct_min;

            while !vid_done {
                if cancel.load(Ordering::Acquire) {
                    return Err("Cancelled".to_owned());
                }
                let mut actual_stream = 0_u32;
                let mut flags = 0_u32;
                let mut ts_100ns = 0_i64;
                let mut sample_opt: Option<IMFSample> = None;
                reader
                    .ReadSample(
                        MF_SOURCE_READER_ANY_STREAM.0 as u32,
                        0,
                        Some(&mut actual_stream),
                        Some(&mut flags),
                        Some(&mut ts_100ns),
                        Some(&mut sample_opt),
                    )
                    .map_err(|e| format!("ReadSample: {e}"))?;

                let fmt_changed = (MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED.0
                    | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0)
                    as u32;
                if (flags & fmt_changed) != 0 && actual_stream == vid_idx {
                    if let Ok(mt) = reader.GetCurrentMediaType(vid_idx) {
                        if let Ok(sub) = mt.GetGUID(&MF_MT_SUBTYPE) {
                            active_subtype = sub;
                        }
                        let (cw, ch) = unpack_u32_pair(
                            mt.GetUINT64(&MF_MT_FRAME_SIZE)
                                .unwrap_or(pack_u32_pair(src_coded_w, src_coded_h)),
                        );
                        src_coded_w = cw.max(2);
                        src_coded_h = ch.max(2);
                        let (vw, vh, cx, cy) =
                            read_display_aperture(&mt).unwrap_or((plan.src_w, plan.src_h, 0, 0));
                        src_crop_x = cx.min(src_coded_w.saturating_sub(2)) & !1;
                        src_crop_y = cy.min(src_coded_h.saturating_sub(2)) & !1;
                        src_vis_w = (vw.min(plan.src_w).min(src_coded_w - src_crop_x) & !1).max(2);
                        src_vis_h = (vh.min(plan.src_h).min(src_coded_h - src_crop_y) & !1).max(2);
                        src_stride = (mt.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(src_coded_w) as i32)
                            .unsigned_abs()
                            .max(src_coded_w);
                    }
                }

                if (flags & 0x02) != 0 {
                    vid_done = true;
                    continue;
                }

                let Some(sample) = sample_opt else {
                    continue;
                };

                if ts_100ns < start_100ns {
                    continue;
                }
                if ts_100ns > end_100ns {
                    vid_done = true;
                    continue;
                }

                let Some(rel_ts) = export_time_100ns(ts_100ns, kept) else {
                    continue;
                };
                let rel_ts = (rel_ts as f64 / speed) as i64;

                if actual_stream == vid_idx && !vid_done && !crate::player::is_hidden_frame(&sample) {
                    if rel_ts + (frame_dur_100ns / 4) < next_vid_pts {
                        continue;
                    }
                    let safe_fdur = frame_dur_100ns.max(1);
                    let out_ts = rel_ts.max(next_vid_pts);
                    let next_step = (out_ts / safe_fdur) + 1;
                    next_vid_pts = next_step * safe_fdur;

                    let buf: IMFMediaBuffer = sample
                        .ConvertToContiguousBuffer()
                        .map_err(|e| format!("vid buffer: {e}"))?;
                    let mut ptr: *mut u8 = std::ptr::null_mut();
                    let mut cur_len = 0_u32;
                    buf.Lock(&mut ptr, None, Some(&mut cur_len))
                        .map_err(|e| format!("lock vid: {e}"))?;
                    struct BufUnlockGuard<'a>(&'a IMFMediaBuffer, bool);
                    impl Drop for BufUnlockGuard<'_> {
                        fn drop(&mut self) {
                            if self.1 {
                                unsafe {
                                    let _ = self.0.Unlock();
                                }
                            }
                        }
                    }
                    let mut unlock_guard = BufUnlockGuard(&buf, true);

                    let write_res = if !ptr.is_null() && cur_len > 0 {
                        let raw = std::slice::from_raw_parts(ptr, cur_len as usize);
                        let exact_match = active_subtype == MFVideoFormat_NV12
                            && src_crop_x == 0
                            && src_crop_y == 0
                            && src_vis_w == plan.out_w
                            && src_vis_h == plan.out_h
                            && src_stride == plan.out_w
                            && raw.len() == out_nv12_bytes;

                        if exact_match {
                            unlock_guard.1 = false;
                            let _ = buf.Unlock();
                            let _ = sample.SetSampleTime(out_ts);
                            let _ = sample.SetSampleDuration(frame_dur_100ns);
                            writer.WriteSample(sink_vid_idx, &sample)
                        } else {
                            let out_sample = MFCreateSample().map_err(|e| e.to_string())?;
                            let out_buf =
                                MFCreateMemoryBuffer(out_buf_u32).map_err(|e| e.to_string())?;
                            let _ = out_sample.AddBuffer(&out_buf);
                            let max_len = out_buf.GetMaxLength().unwrap_or(0) as usize;
                            let mut dst_ptr: *mut u8 = std::ptr::null_mut();
                            out_buf
                                .Lock(&mut dst_ptr, None, None)
                                .map_err(|e| e.to_string())?;
                            if !dst_ptr.is_null() && max_len >= out_nv12_bytes {
                                let dst = std::slice::from_raw_parts_mut(dst_ptr, out_nv12_bytes);
                                if active_subtype == MFVideoFormat_P010 {
                                    p010_to_nv12(
                                        raw,
                                        src_stride as usize,
                                        src_coded_w as usize,
                                        src_coded_h as usize,
                                        src_crop_x as usize,
                                        src_crop_y as usize,
                                        src_vis_w as usize,
                                        src_vis_h as usize,
                                        &mut scratch_nv12,
                                    );
                                    scale_nv12_frame(
                                        &scratch_nv12,
                                        src_vis_w as usize,
                                        src_vis_h as usize,
                                        src_vis_w as usize,
                                        src_vis_h as usize,
                                        plan.out_w as usize,
                                        plan.out_h as usize,
                                        dst,
                                    );
                                } else if active_subtype == MFVideoFormat_RGB32 {
                                    bgra_to_nv12(
                                        raw,
                                        src_stride as usize,
                                        src_coded_w as usize,
                                        src_crop_x as usize,
                                        src_crop_y as usize,
                                        src_vis_w as usize,
                                        src_vis_h as usize,
                                        &mut scratch_nv12,
                                    );
                                    scale_nv12_frame(
                                        &scratch_nv12,
                                        src_vis_w as usize,
                                        src_vis_h as usize,
                                        src_vis_w as usize,
                                        src_vis_h as usize,
                                        plan.out_w as usize,
                                        plan.out_h as usize,
                                        dst,
                                    );
                                } else {
                                    scale_nv12_frame_cropped(
                                        raw,
                                        src_stride as usize,
                                        src_coded_h as usize,
                                        src_crop_x as usize,
                                        src_crop_y as usize,
                                        src_vis_w as usize,
                                        src_vis_h as usize,
                                        plan.out_w as usize,
                                        plan.out_h as usize,
                                        dst,
                                    );
                                }
                            }
                            let _ = out_buf.Unlock();
                            let _ = out_buf.SetCurrentLength(out_nv12_bytes as u32);
                            unlock_guard.1 = false;
                            let _ = buf.Unlock();
                            let _ = out_sample.SetSampleTime(out_ts);
                            let _ = out_sample.SetSampleDuration(frame_dur_100ns);
                            writer.WriteSample(sink_vid_idx, &out_sample)
                        }
                    } else {
                        unlock_guard.1 = false;
                        let _ = buf.Unlock();
                        Ok(())
                    };

                    write_res.map_err(|e| format!("write video sample: {e}"))?;
                    written_vid_frames += 1;

                    if let Some(s_aud) = sink_aud_idx {
                        flush_audio(
                            &writer,
                            s_aud,
                            &mixed_audio,
                            &mut aud_cursor_frames,
                            out_ts + frame_dur_100ns,
                        )?;
                    }

                    let frac = (rel_ts as f64 / seg_span_100ns as f64).clamp(0.0, 1.0);
                    let pct = pct_min + ((pct_max - pct_min) as f64 * frac) as u32;
                    if pct > last_pct {
                        last_pct = pct;
                        progress_pct.store(pct, Ordering::Release);
                    }
                }
            }

            if let Some(s_aud) = sink_aud_idx {
                flush_audio(
                    &writer,
                    s_aud,
                    &mixed_audio,
                    &mut aud_cursor_frames,
                    i64::MAX,
                )?;
            }

            if written_vid_frames == 0 {
                return Err("No video frames decoded from clip".to_owned());
            }

            writer.Finalize().map_err(|e| format!("Finalize MP4: {e}"))?;
            Ok(())
        })();

        let _ = MFShutdown();
        result
    }
}

#[allow(clippy::too_many_arguments)]
fn scale_nv12_frame(
    src: &[u8],
    src_stride: usize,
    src_coded_h: usize,
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
    dst: &mut [u8],
) {
    scale_nv12_frame_cropped(src, src_stride, src_coded_h, 0, 0, src_w, src_h, dst_w, dst_h, dst);
}

#[allow(clippy::too_many_arguments)]
fn scale_nv12_frame_cropped(
    src: &[u8],
    src_stride: usize,
    src_coded_h: usize,
    crop_x: usize,
    crop_y: usize,
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
    dst: &mut [u8],
) {
    let cx = crop_x & !1;
    let cy = crop_y & !1;
    let stride = src_stride.max(cx + src_w).max(1);
    let buf_h = ((src.len() * 2) / (3 * stride)) & !1;
    let min_h = cy + src_h;
    let plane_h = if src_coded_h > min_h && stride * src_coded_h * 3 / 2 <= src.len() {
        src_coded_h
    } else {
        buf_h.max(src_coded_h).max(min_h)
    };
    let src_uv_base = stride * plane_h;
    let dst_uv_base = dst_w * dst_h;
    let src_len = src.len();

    if src_w == dst_w && src_h == dst_h {
        for y in 0..dst_h {
            let s_off = (cy + y) * stride + cx;
            let d_off = y * dst_w;
            if s_off + dst_w <= src_len {
                dst[d_off..d_off + dst_w].copy_from_slice(&src[s_off..s_off + dst_w]);
            }
        }
        let uv_h = dst_h / 2;
        let uv_cy = cy / 2;
        for y in 0..uv_h {
            let s_off = src_uv_base + (uv_cy + y) * stride + cx;
            let d_off = dst_uv_base + y * dst_w;
            if s_off + dst_w <= src_len {
                dst[d_off..d_off + dst_w].copy_from_slice(&src[s_off..s_off + dst_w]);
            }
        }
        return;
    }

    let y_x_ranges: Vec<(usize, usize)> = (0..dst_w)
        .map(|dx| {
            let sx0 = cx + (dx * src_w) / dst_w;
            let sx1 = cx + (((dx + 1) * src_w) / dst_w).max((dx * src_w) / dst_w + 1).min(src_w);
            (sx0, sx1)
        })
        .collect();

    for dy in 0..dst_h {
        let sy0 = cy + (dy * src_h) / dst_h;
        let sy1 = cy + (((dy + 1) * src_h) / dst_h).max((dy * src_h) / dst_h + 1).min(src_h);
        let d_row = dy * dst_w;
        if (sy1 - 1) * stride + cx + src_w > src_len {
            dst[d_row..d_row + dst_w].fill(16);
            continue;
        }
        for (dx, &(sx0, sx1)) in y_x_ranges.iter().enumerate() {
            let mut sum = 0_u32;
            let mut cnt = 0_u32;
            for sy in sy0..sy1 {
                let row = sy * stride;
                for sx in sx0..sx1 {
                    sum += src[row + sx] as u32;
                    cnt += 1;
                }
            }
            dst[d_row + dx] = ((sum + (cnt >> 1)) / cnt) as u8;
        }
    }

    let dst_uv_h = dst_h / 2;
    let src_uv_h = (src_h / 2).max(1);
    let dst_uv_pairs = dst_w / 2;
    let src_uv_pairs = (src_w / 2).max(1);
    let uv_cx_pairs = cx / 2;
    let uv_cy = cy / 2;
    let uv_x_ranges: Vec<(usize, usize)> = (0..dst_uv_pairs)
        .map(|px| {
            let base = (px * src_uv_pairs) / dst_uv_pairs;
            let sx0 = uv_cx_pairs + base;
            let sx1 = uv_cx_pairs
                + (((px + 1) * src_uv_pairs) / dst_uv_pairs)
                    .max(base + 1)
                    .min(src_uv_pairs);
            (sx0, sx1)
        })
        .collect();
    for dy in 0..dst_uv_h {
        let base_y = (dy * src_uv_h) / dst_uv_h;
        let sy0 = uv_cy + base_y;
        let sy1 = uv_cy
            + (((dy + 1) * src_uv_h) / dst_uv_h)
                .max(base_y + 1)
                .min(src_uv_h);
        let d_row = dst_uv_base + dy * dst_w;
        if src_uv_base + (sy1 - 1) * stride + cx + src_uv_pairs * 2 > src_len {
            dst[d_row..d_row + dst_w].fill(128);
            continue;
        }
        for (px, &(sx0, sx1)) in uv_x_ranges.iter().enumerate() {
            let mut sum_u = 0_u32;
            let mut sum_v = 0_u32;
            let mut cnt = 0_u32;
            for sy in sy0..sy1 {
                let row = src_uv_base + sy * stride;
                for sx in sx0..sx1 {
                    sum_u += src[row + sx * 2] as u32;
                    sum_v += src[row + sx * 2 + 1] as u32;
                    cnt += 1;
                }
            }
            let half = cnt >> 1;
            dst[d_row + px * 2] = ((sum_u + half) / cnt) as u8;
            dst[d_row + px * 2 + 1] = ((sum_v + half) / cnt) as u8;
        }
    }
}

fn fourcc_str(code: u32) -> String {
    let bytes = code.to_le_bytes();
    if bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b' ' || *b == b'_')
    {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        format!("0x{code:08X}")
    }
}

#[allow(clippy::too_many_arguments)]
fn p010_to_nv12(
    src: &[u8],
    src_stride: usize,
    coded_w: usize,
    coded_h: usize,
    crop_x: usize,
    crop_y: usize,
    vis_w: usize,
    vis_h: usize,
    dst: &mut Vec<u8>,
) {
    let cx = crop_x & !1;
    let cy = crop_y & !1;
    let dst_len = vis_w * vis_h * 3 / 2;
    dst.resize(dst_len, 0);
    let stride = if src_stride >= coded_w * 2 {
        src_stride
    } else {
        src_stride.max(coded_w) * 2
    };
    let buf_h = ((src.len() * 2) / (3 * stride.max(1))) & !1;
    let min_h = cy + vis_h;
    let plane_h = if coded_h > min_h && stride * coded_h * 3 / 2 <= src.len() {
        coded_h
    } else {
        buf_h.max(coded_h).max(min_h)
    };
    let src_uv_base = stride * plane_h;
    let src_len = src.len();

    for y in 0..vis_h {
        let s_row = (cy + y) * stride + cx * 2;
        let d_row = y * vis_w;
        if s_row + vis_w * 2 > src_len {
            dst[d_row..d_row + vis_w].fill(16);
            continue;
        }
        for x in 0..vis_w {
            let v10 = u16::from_le_bytes([src[s_row + x * 2], src[s_row + x * 2 + 1]]) >> 6;
            dst[d_row + x] = (v10 >> 2) as u8;
        }
    }

    let uv_h = vis_h / 2;
    let uv_cy = cy / 2;
    let dst_uv_base = vis_w * vis_h;
    for y in 0..uv_h {
        let s_row = src_uv_base + (uv_cy + y) * stride + cx * 2;
        let d_row = dst_uv_base + y * vis_w;
        if s_row + vis_w * 2 > src_len {
            dst[d_row..d_row + vis_w].fill(128);
            continue;
        }
        for x in 0..vis_w {
            let v10 = u16::from_le_bytes([src[s_row + x * 2], src[s_row + x * 2 + 1]]) >> 6;
            dst[d_row + x] = (v10 >> 2) as u8;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn bgra_to_nv12(
    src: &[u8],
    src_stride: usize,
    coded_w: usize,
    crop_x: usize,
    crop_y: usize,
    vis_w: usize,
    vis_h: usize,
    dst: &mut Vec<u8>,
) {
    let cx = crop_x & !1;
    let cy = crop_y & !1;
    let dst_len = vis_w * vis_h * 3 / 2;
    dst.resize(dst_len, 0);
    let stride = if src_stride >= coded_w * 4 {
        src_stride
    } else {
        src_stride.max(coded_w) * 4
    };
    let src_len = src.len();

    for y in 0..vis_h {
        let s_row = (cy + y) * stride + cx * 4;
        let d_row = y * vis_w;
        if s_row + vis_w * 4 > src_len {
            dst[d_row..d_row + vis_w].fill(16);
            continue;
        }
        for x in 0..vis_w {
            let off = s_row + x * 4;
            let b = src[off] as i32;
            let g = src[off + 1] as i32;
            let r = src[off + 2] as i32;
            dst[d_row + x] = (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
        }
    }

    let uv_h = vis_h / 2;
    let uv_pairs = vis_w / 2;
    let dst_uv_base = vis_w * vis_h;
    for py in 0..uv_h {
        let r0 = (cy + py * 2) * stride + cx * 4;
        let r1 = (cy + py * 2 + 1) * stride + cx * 4;
        let d_row = dst_uv_base + py * vis_w;
        if r1 + vis_w * 4 > src_len {
            dst[d_row..d_row + vis_w].fill(128);
            continue;
        }
        for px in 0..uv_pairs {
            let x0 = px * 8;
            let x1 = x0 + 4;
            let b = (src[r0 + x0] as i32
                + src[r0 + x1] as i32
                + src[r1 + x0] as i32
                + src[r1 + x1] as i32
                + 2)
                >> 2;
            let g = (src[r0 + x0 + 1] as i32
                + src[r0 + x1 + 1] as i32
                + src[r1 + x0 + 1] as i32
                + src[r1 + x1 + 1] as i32
                + 2)
                >> 2;
            let r = (src[r0 + x0 + 2] as i32
                + src[r0 + x1 + 2] as i32
                + src[r1 + x0 + 2] as i32
                + src[r1 + x1 + 2] as i32
                + 2)
                >> 2;
            let cb = (((-26 * r - 87 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            let cr = (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            dst[d_row + px * 2] = cb;
            dst[d_row + px * 2 + 1] = cr;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_exports_go_to_videos_but_not_into_the_clips_folder() {
        let store = exports_dir_for(true);
        let clips = crate::config::default_clips_folder();
        assert_eq!(store.parent(), clips.parent());
        assert!(!store.starts_with(&clips) && !clips.starts_with(&store));
        assert_eq!(exports_dir_for(false), AppConfig::app_data_dir().join("exports"));
    }

    #[test]
    fn store_exports_with_the_same_name_never_replace_each_other() {
        let dir = std::env::temp_dir().join(format!("rewind_export_names_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let wanted = dir.join("Ace v1.2_discord.mp4");
        fs::write(&wanted, "the user's own file").unwrap();
        let saved: Vec<PathBuf> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|i| {
                    let wanted = &wanted;
                    scope.spawn(move || {
                        let work = unique_work_path(wanted);
                        fs::write(&work, format!("export {i}")).unwrap();
                        finish_export(&work, wanted).unwrap()
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(fs::read(&wanted).unwrap(), b"the user's own file");
        for (i, path) in saved.iter().enumerate() {
            assert_eq!(fs::read(path).unwrap(), format!("export {i}").as_bytes());
        }
        assert!(saved.contains(&dir.join("Ace v1.2_discord (2).mp4")));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 9);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_30s_clip_under_20mb() {
        let src = PathBuf::from(r"C:\Users\Administrator\Videos\Rewind\Fortnite\Replay 2026-11-17 15-14-51.mp4");
        if !src.is_file() {
            return;
        }
        let out = std::env::temp_dir().join("rewind_discord_30s_test.mp4");
        let _ = fs::remove_file(&out);
        let pct = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (path, bytes) = encode_for_discord_with_mix(
            &src,
            &out,
            Some((0.0, 30.0)),
            30.0,
            &pct,
            &cancel,
            ExportEdits::default(),
        )
        .expect("30s discord export");
        assert!(bytes <= DISCORD_LIMIT_BYTES, "bytes={bytes}");
        let mb = (bytes as f64) / 1_000_000.0;
        println!("DISCORD_EXPORT_RESULT bytes={bytes} banner=\"Discord clip ready ({mb:.2} MB) — press Ctrl+V in Discord\"");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn an_export_stops_when_a_track_cannot_be_opened() {
        let src = std::env::temp_dir().join(format!("rewind_no_sound_{}.mp4", std::process::id()));
        fs::write(&src, b"not a video").unwrap();
        let mixed = |cancelled| {
            decode_mixed_audio(
                &src,
                &[1],
                &[(0.0, 2.0)],
                &AtomicBool::new(cancelled),
                ExportEdits::default(),
            )
        };
        let (unreadable, cancelled) = (mixed(false), mixed(true));
        let _ = fs::remove_file(&src);
        assert!(unreadable.is_err());
        assert!(cancelled.is_ok());
    }

    #[test]
    fn preview_60s_export_prefers_hevc_at_1080p60() {
        let plan = compute_encode_plan(1920, 1080, 60, 60.0, true, discord_preset());
        assert!(plan.prefer_hevc, "60s clips should prefer HEVC");
        assert_eq!(plan.out_h, 1080);
        assert_eq!(plan.target_fps, 60);
        assert!(plan.video_bps < DISCORD_HEVC_MAX_VIDEO_BPS);
    }

    #[test]
    fn without_an_hevc_decoder_exports_are_planned_for_h264() {
        for kind in ExportPresetKind::ALL {
            let preset = preset_for_kind(kind, 20);
            assert_eq!(preset.playable_with(true), preset);
            let plan = compute_encode_plan(1920, 1080, 60, 60.0, true, preset.playable_with(false));
            assert!(!plan.prefer_hevc, "{kind:?}");
        }
        let plan = compute_encode_plan(1920, 1080, 60, 60.0, true, discord_preset().playable_with(false));
        assert_eq!((plan.out_h, plan.target_fps), (720, 60));
    }

    #[test]
    fn preview_longer_export_drops_resolution_instead_of_being_blocked() {
        let plan = |secs, hevc| {
            compute_encode_plan(1920, 1080, 60, secs, true, discord_preset().playable_with(hevc))
        };
        for (secs, hevc, fps, least_bps) in [
            (120.0, true, 60, 900_000),
            (120.0, false, 30, 900_000),
            (240.0, true, 30, 100_000),
            (240.0, false, 30, 100_000),
        ] {
            let plan = plan(secs, hevc);
            assert_eq!((plan.out_h, plan.target_fps), (720, fps), "{secs} s, HEVC {hevc}");
            assert_eq!(plan.prefer_hevc, hevc);
            assert!(plan.video_bps >= least_bps, "{secs} s, HEVC {hevc}: {}", plan.video_bps);
        }
        for secs in [120.0, 240.0] {
            let shown = preview_discord_export(1920, 1080, 60, secs, true);
            let wanted = plan(secs, crate::capture::has_hevc_decoder());
            assert_eq!(
                (shown.height, shown.fps, shown.prefer_hevc, shown.video_bps),
                (wanted.out_h, wanted.target_fps, wanted.prefer_hevc, wanted.video_bps)
            );
        }
    }

    #[test]
    fn custom_cap_trades_bitrate_for_size() {
        let plan = |mb| {
            let preset = preset_for_kind(ExportPresetKind::CustomSizeCap, mb);
            compute_encode_plan(1920, 1080, 60, 60.0, true, preset)
        };
        let (p10, p20, p50) = (plan(10), plan(20), plan(50));
        assert!(p10.video_bps < p20.video_bps, "10 MB must plan below 20 MB");
        assert!(p20.video_bps < p50.video_bps, "50 MB must plan above 20 MB");
        assert_eq!(p20.out_h, 1080);
        assert_eq!(p50.out_h, 1080);
        assert_eq!(p10.target_fps, 60);
    }

    #[test]
    fn custom_cap_is_clamped_to_the_supported_range() {
        let tiny = preset_for_kind(ExportPresetKind::CustomSizeCap, 1);
        let huge = preset_for_kind(ExportPresetKind::CustomSizeCap, 9_999);
        assert_eq!(tiny.target_bytes, Some(5_000_000));
        assert_eq!(huge.target_bytes, Some(500_000_000));
    }

    #[test]
    fn h264_compatibility_never_prefers_hevc() {
        let preset = preset_for_kind(ExportPresetKind::H264Compatibility, 0);
        let plan = preview_export_plan(preset, 3840, 2160, 120, 300.0, true);
        assert!(!plan.prefer_hevc);
        assert!(plan.width <= 1920);
        assert!(plan.height <= 1080);
        assert!(plan.fps <= 60);
    }

    #[test]
    fn original_quality_is_remux_only() {
        let preset = preset_for_kind(ExportPresetKind::OriginalQuality, 0);
        assert!(!preset.requires_encode());
        let preview = preview_export_plan(preset, 2560, 1440, 120, 30.0, true);
        assert_eq!(
            (preview.width, preview.height, preview.fps),
            (2560, 1440, 120)
        );
    }

    #[test]
    fn preview_matches_encode_plan_for_every_encoding_preset() {
        for kind in ExportPresetKind::ALL {
            let preset = preset_for_kind(kind, 25);
            if !preset.requires_encode() {
                continue;
            }
            let here = preset.playable_with(crate::capture::has_hevc_decoder());
            let plan = compute_encode_plan(1920, 1080, 60, 45.0, true, here);
            let preview = preview_export_plan(preset, 1920, 1080, 60, 45.0, true);
            assert_eq!(preview.width, plan.out_w, "{kind:?}");
            assert_eq!(preview.height, plan.out_h, "{kind:?}");
            assert_eq!(preview.fps, plan.target_fps, "{kind:?}");
            assert_eq!(preview.video_bps, plan.video_bps, "{kind:?}");
            assert_eq!(
                preview.audio_bytes_per_sec, plan.audio_bytes_per_sec,
                "{kind:?}"
            );
            assert_eq!(preview.prefer_hevc, plan.prefer_hevc, "{kind:?}");
        }
    }

    #[test]
    fn discord_planning_target_is_unchanged() {
        assert_eq!(discord_preset().planning_target_bytes(), Some(19_650_000));
    }

    #[test]
    fn custom_cap_20_matches_discord_plan() {
        let custom = preset_for_kind(ExportPresetKind::CustomSizeCap, 20);
        for (w, h, fps, dur) in [(1920, 1080, 60, 30.0), (3840, 2160, 120, 180.0)] {
            assert_eq!(
                preview_export_plan(custom, w, h, fps, dur, true),
                preview_discord_export(w, h, fps, dur, true)
            );
        }
    }

    #[test]
    fn h264_preset_caps_ultrawide_by_width() {
        let preset = preset_for_kind(ExportPresetKind::H264Compatibility, 0);
        let plan = preview_export_plan(preset, 5120, 1440, 60, 30.0, true);
        assert!(plan.width <= 1920, "width={}", plan.width);
        assert!(plan.height <= 1080, "height={}", plan.height);
        assert_eq!(plan.width % 2, 0);
        assert_eq!(plan.height % 2, 0);
    }

    #[test]
    fn cut_parts_are_left_out_of_an_export() {
        let kept = build_kept_intervals(1.0, 10.0, &[(3.0, 5.0)]);
        let at = |secs: f64| export_time_100ns((secs * 1e7) as i64, &kept);
        assert_eq!(at(0.5), None);
        assert_eq!(at(1.0), Some(0));
        assert_eq!(at(4.0), None);
        assert_eq!(at(5.0), Some(20_000_000));
        assert_eq!(at(10.5), None);

        let pcm: Vec<u8> = (1..10_u8)
            .flat_map(|sec| vec![sec; 48_000 * 4])
            .collect();
        let out = keep_intervals_pcm(pcm, &kept);
        assert_eq!(out.len(), 7 * 48_000 * 4);
        assert_eq!(out[48_000 * 4 * 2 - 1], 2);
        assert_eq!(out[48_000 * 4 * 2], 5);
    }

    #[test]
    fn muted_parts_are_silent_in_an_export() {
        let pcm = vec![7_u8; 48_000 * 4 * 4];
        let muted = muted_bytes(1, 2.0, &[(1, 3.0, 4.0), (0, 2.0, 6.0)]);
        let pcm = mix_segment_weighted(&[ExportTrack { pcm, gain: 1.0, muted }], 0.0, 4.0);
        let sec = 48_000 * 4;
        assert!(pcm[..sec].iter().all(|&b| b == 7));
        assert!(pcm[sec..2 * sec].iter().all(|&b| b == 0));
        assert!(pcm[2 * sec..].iter().all(|&b| b == 7));
    }

    #[test]
    fn preset_keys_roundtrip() {
        for kind in ExportPresetKind::ALL {
            assert_eq!(ExportPresetKind::from_key(kind.key()), Some(kind));
        }
        assert_eq!(ExportPresetKind::from_key("nope"), None);
    }

    #[test]
    fn nv12_1440x1080_padded_plane_h_uses_real_uv_offset() {
        let w = 1440_usize;
        let h = 1080_usize;
        let coded_h = 1088_usize;
        let mut src = vec![16_u8; w * coded_h * 3 / 2];
        src[..w * h].fill(200);
        src[w * coded_h..].fill(128);
        let mut dst = vec![0_u8; w * h * 3 / 2];
        scale_nv12_frame(&src, w, h, w, h, w, h, &mut dst);
        assert_eq!(dst[0], 200);
        assert_eq!(dst[w * h], 128);
        assert_eq!(dst[w * h + 1], 128);
    }

    #[test]
    fn nv12_nonzero_crop_offset_skips_green_top_padding() {
        let w = 64_usize;
        let h = 48_usize;
        let crop_y = 8_usize;
        let coded_h = h + crop_y;
        let mut src = vec![0_u8; w * coded_h * 3 / 2];
        // Active Y rows below crop_y = 200; top padding rows stay 0 (green if read)
        src[w * crop_y..w * coded_h].fill(200);
        // Active UV rows below crop_y/2 = 128; top padding UV rows stay 0
        let uv_base = w * coded_h;
        src[uv_base + w * (crop_y / 2)..].fill(128);
        let mut dst = vec![0_u8; w * h * 3 / 2];
        scale_nv12_frame_cropped(&src, w, coded_h, 0, crop_y, w, h, w, h, &mut dst);
        assert_eq!(dst[0], 200);
        assert_eq!(dst[w * h], 128);
        assert_eq!(dst[w * h + 1], 128);
    }

    #[test]
    fn encode_duration_limit_constant_is_10_minutes() {
        assert_eq!(MAX_ENCODE_DURATION_SECS, 600.0);
        assert!(preset_for_kind(ExportPresetKind::Discord, 10).requires_encode());
        assert!(!preset_for_kind(ExportPresetKind::OriginalQuality, 10).requires_encode());
    }

    #[test]
    fn non_16_aligned_h264_transcode_preserves_vertical_bars() {
        use windows::Win32::Media::MediaFoundation::{
            MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED,
            MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        };
        let base = std::env::temp_dir().join(format!("rewind_stride_t_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let src = base.join("src_1366x768.mp4");
        let dst = base.join("dst_1366x768.mp4");
        let (w, h) = (1366_u32, 768_u32);
        let ok = unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let mf_ok = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok();
            let mut attrs: Option<IMFAttributes> = None;
            let _ = MFCreateAttributes(&mut attrs, 1);
            let attrs = attrs.unwrap();
            let _ = attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4);
            let wide = to_wide_null(&src.to_string_lossy());
            let res = MFCreateSinkWriterFromURL(PCWSTR(wide.as_ptr()), None, &attrs).map(|writer| {
                let out_mt = MFCreateMediaType().unwrap();
                let _ = out_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO);
                let _ = out_mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264);
                let _ = out_mt.SetUINT32(&MF_MT_AVG_BITRATE, 4_000_000);
                let _ = out_mt.SetUINT32(&MF_MT_INTERLACE_MODE, 2);
                let _ = out_mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(w, h));
                let _ = out_mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(30, 1));
                let _ = out_mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1));
                let stream = writer.AddStream(&out_mt).unwrap();
                let in_mt = MFCreateMediaType().unwrap();
                let _ = in_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO);
                let _ = in_mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12);
                let _ = in_mt.SetUINT32(&MF_MT_INTERLACE_MODE, 2);
                let _ = in_mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(w, h));
                let _ = in_mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(30, 1));
                let _ = in_mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1));
                let _ = in_mt.SetUINT32(&MF_MT_DEFAULT_STRIDE, w);
                writer.SetInputMediaType(stream, &in_mt, None).unwrap();
                writer.BeginWriting().unwrap();
                let nbytes = (w as usize) * (h as usize) * 3 / 2;
                let mut nv12 = vec![128_u8; nbytes];
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        nv12[y * w as usize + x] = if (x * 4 / w as usize).is_multiple_of(2) { 220 } else { 30 };
                    }
                }
                let dur = 10_000_000_i64 / 30;
                for i in 0..8_i64 {
                    let buf = MFCreateMemoryBuffer(nbytes as u32).unwrap();
                    let mut p = std::ptr::null_mut();
                    buf.Lock(&mut p, None, None).unwrap();
                    std::ptr::copy_nonoverlapping(nv12.as_ptr(), p, nbytes);
                    let _ = buf.Unlock();
                    let _ = buf.SetCurrentLength(nbytes as u32);
                    let sample = MFCreateSample().unwrap();
                    let _ = sample.AddBuffer(&buf);
                    let _ = sample.SetSampleTime(i * dur);
                    let _ = sample.SetSampleDuration(dur);
                    writer.WriteSample(stream, &sample).unwrap();
                }
                writer.Finalize().is_ok()
            });
            if mf_ok {
                let _ = MFShutdown();
            }
            if com_ok {
                CoUninitialize();
            }
            res.unwrap_or(false)
        };
        assert!(ok, "failed to create 1366x768 source");

        let progress = Arc::new(AtomicU32::new(0));
        let cancel = AtomicBool::new(false);
        let preset = preset_for_kind(ExportPresetKind::H264Compatibility, 20);
        let (out_path, _) = encode_for_preset_with_mix(
            &src,
            &dst,
            preset,
            None,
            0.3,
            &progress,
            &cancel,
            ExportEdits::default(),
        )
        .expect("transcode 1366x768");

        let delta = unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let mf_ok = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok();
            let wide = to_wide_null(&out_path.to_string_lossy());
            let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None).unwrap();
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
            reader.SetStreamSelection(stream, true).unwrap();
            let mt = MFCreateMediaType().unwrap();
            let _ = mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO);
            let _ = mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12);
            reader.SetCurrentMediaType(stream, None, &mt).unwrap();
            let mut cur = reader.GetCurrentMediaType(stream).unwrap();
            let mut flags = 0_u32;
            let mut sample = None;
            reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample)).unwrap();
            let chg = (MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0
                | MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED.0) as u32;
            if (flags & chg) != 0 {
                cur = reader.GetCurrentMediaType(stream).unwrap();
            }
            let (cw, ch) = unpack_u32_pair(cur.GetUINT64(&MF_MT_FRAME_SIZE).unwrap());
            let stride = (cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(cw) as i32)
                .unsigned_abs()
                .max(cw) as usize;
            let (vw, vh, cx, cy) = read_display_aperture(&cur).unwrap_or((cw, ch, 0, 0));
            let s = sample.unwrap();
            let buf = s.ConvertToContiguousBuffer().unwrap();
            let (mut ptr, mut len) = (std::ptr::null_mut(), 0_u32);
            buf.Lock(&mut ptr, None, Some(&mut len)).unwrap();
            let raw = std::slice::from_raw_parts(ptr, len as usize);
            let mut sum = 0_u64;
            let mut rows = 0_u64;
            for y in (vh as usize / 8)..(vh as usize * 7 / 8) {
                let mut d = 0_u64;
                for x in 0..vw as usize {
                    let a = raw[(y + cy as usize) * stride + x + cx as usize];
                    let b = raw[(y + 1 + cy as usize) * stride + x + cx as usize];
                    d += a.abs_diff(b) as u64;
                }
                sum += d / vw.max(1) as u64;
                rows += 1;
            }
            let _ = buf.Unlock();
            drop(reader);
            if mf_ok {
                let _ = MFShutdown();
            }
            if com_ok {
                CoUninitialize();
            }
            sum as f64 / rows.max(1) as f64
        };
        let _ = fs::remove_dir_all(&base);
        assert!(delta < 2.0, "transcoded 1366x768 frame is sheared: delta={delta:.2}");
    }

    #[test]
    fn an_export_mixes_custom_tracks_with_their_own_volume() {
        use crate::remuxer::tests::{all_stems_clip, assert_levels};
        let src = std::env::temp_dir().join(format!("rewind_custom_export_{}.mp4", std::process::id()));
        let _ = fs::remove_file(&src);
        all_stems_clip(&src, crate::config::ContainerFormat::Mp4, true);
        let indices = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).unwrap();
            let reader = MFCreateSourceReaderFromURL(PCWSTR(to_wide_null(&src.to_string_lossy()).as_ptr()), None).unwrap();
            find_stream_indices(&reader).1
        };
        assert_eq!(indices.len(), 9);
        let mixed = |track_volumes: &[(usize, f32)]| {
            let edits = ExportEdits { track_volumes, ..Default::default() };
            decode_mixed_audio(&src, &indices, &[(0.0, 4.0)], &AtomicBool::new(false), edits).unwrap()
        };
        assert_levels(&mixed(&[]), 48_000, [1.0; 8], "untouched");
        let volumes = [(0, 0.0), (5, 0.5), (7, 1.5)];
        assert_levels(&mixed(&volumes), 48_000, [0.0, 1.0, 1.0, 1.0, 1.0, 0.5, 1.0, 1.5], "edited");
        unsafe {
            let _ = MFShutdown();
        }
        let _ = fs::remove_file(&src);
    }
}
