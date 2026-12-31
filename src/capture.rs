use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::ipc::{EncoderFpsState, EncoderFpsStatus};
use crate::enhance::{GpuColorAdjuster, GpuHdrToneMapper, GpuSharpener, GpuUprightTurner};

use windows::core::{Interface, GUID, VARIANT};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind,
    GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_FILTER_ANAMORPHIC_SCALING, D3D11_VIDEO_PROCESSOR_FILTER_EDGE_ENHANCEMENT,
    D3D11_VIDEO_PROCESSOR_FILTER_NOISE_REDUCTION,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_OPTIMAL_QUALITY, D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_MODE_ROTATION, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput1,
    IDXGIOutput5, IDXGIOutput6, IDXGIOutputDuplication, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, HMONITOR, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonQuality, CODECAPI_AVEncCommonQualityVsSpeed,
    CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncH264CABACEnable, CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
    CODECAPI_AVEncVideoEncodeQP, CODECAPI_AVEncVideoForceKeyFrame,
    CODECAPI_AVLowLatencyMode, ICodecAPI, IMFActivate, IMFDXGIDeviceManager, IMFMediaBuffer,
    IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFShutdown, IMFTransform, MFCreateDXGIDeviceManager,
    MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFStartup, MFTEnumEx, METransformHaveOutput, METransformNeedInput,
    MFSampleExtension_CleanPoint, MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_LOCALMFT,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_ENUM_FLAG,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_REGISTER_TYPE_INFO,
    MFVideoFormat_ARGB32, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
    MFSTARTUP_NOSOCKET, MF_EVENT_FLAG_NO_WAIT, MF_E_BUFFERTOOSMALL, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_MPEG_SEQUENCE_HEADER,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_MT_VIDEO_PRIMARIES,
    MF_MT_YUV_MATRIX, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
    MFNominalRange_0_255, MFNominalRange_16_235, MFVideoPrimaries_BT709,
    MFVideoTransferMatrix_BT709,
    MFVideoTransFunc_709,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

use crate::config::{
    AppConfig, ColorAdjust, EncodeBudgets, EncoderPreference, KeystrokeConfig, RateControl, Resolution,
    VideoCodec,
};
use crate::nv12::{Area, VideoFramePainter};
use crate::overlay::keystrokes::{Held, KeystrokePainter};
use crate::ring_buffer::{EncodedPacket, PacketTrack};
use crate::screen_detect::tap::ScreenTap;
use crate::win_ffi::{from_wide_slice, qpc_now_100ns, HighResTimer};

const CODECAPI_AVENC_VIDEO_ENABLE_SPATIAL_AQ: GUID =
    GUID::from_u128(0x659cb943_15ca_448d_b99a_875619db4de4);
const CODECAPI_AVENC_VIDEO_OUTPUT_COLOR_NOMINAL_RANGE: GUID =
    GUID::from_u128(0x972835ed_87b5_4e95_9500_c73958566e54);

const MF_MEDIATYPE_VIDEO: GUID = GUID::from_u128(0x73646976_0000_0010_8000_00aa00389b71);
const MF_VIDEO_FORMAT_AV1: GUID = GUID::from_u128(0x31305641_0000_0010_8000_00aa00389b71);

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HardwareInfo {
    pub gpu_name: String,
    pub vendor_id: u32,
    pub encoder_backend: String,
    #[serde(default)]
    pub vendor: String,
    pub vram_mb: u32,
    pub supports_hevc: bool,
    #[serde(default = "default_true")]
    pub has_hevc_decoder: bool,
    pub supports_av1: bool,
    pub supports_h264: bool,
    #[serde(default)]
    pub encode_budget_pixels_per_sec: u64,
    #[serde(default)]
    pub encode_budgets: EncodeBudgets,
    #[serde(default)]
    pub gpus: Vec<String>,
}

impl Default for HardwareInfo {
    fn default() -> Self {
        Self {
            gpu_name: "Unknown GPU".to_owned(),
            vendor_id: 0,
            encoder_backend: "Hardware MFT".to_owned(),
            vendor: "Unknown".to_owned(),
            vram_mb: 0,
            supports_hevc: false,
            has_hevc_decoder: true,
            supports_av1: false,
            supports_h264: true,
            encode_budget_pixels_per_sec: 0,
            encode_budgets: EncodeBudgets::default(),
            gpus: Vec::new(),
        }
    }
}

impl HardwareInfo {
    fn name_gpu(&mut self, gpu: &Gpu) {
        let vendor = classify_vendor(gpu.vendor_id);
        self.gpu_name = gpu.name.clone();
        self.vendor_id = gpu.vendor_id;
        self.vram_mb = gpu.vram_mb;
        self.vendor = vendor.label().to_owned();
        self.encoder_backend = vendor.backend_label().to_owned();
    }

    pub fn native_encoder(&self) -> EncoderPreference {
        match self.vendor_id {
            0x10DE => EncoderPreference::Nvenc,
            0x1002 => EncoderPreference::Amf,
            0x8086 => EncoderPreference::Qsv,
            _ => EncoderPreference::Auto,
        }
    }

    pub fn is_encoder_supported(&self, enc: EncoderPreference) -> bool {
        match enc {
            EncoderPreference::Auto => true,
            EncoderPreference::Nvenc => self.vendor_id == 0x10DE,
            EncoderPreference::Amf => self.vendor_id == 0x1002,
            EncoderPreference::Qsv => self.vendor_id == 0x8086,
        }
    }

    pub fn is_codec_supported(&self, codec: VideoCodec) -> bool {
        match codec {
            VideoCodec::Hevc => self.supports_hevc,
            VideoCodec::Av1 => self.supports_av1,
            VideoCodec::H264 => self.supports_h264,
        }
    }

    pub fn can_play_hevc(&self) -> bool {
        self.supports_hevc && self.has_hevc_decoder
    }

    pub fn fits_pixel_rate(&self, pixels_per_sec: u64) -> bool {
        crate::config::fits_encode_budget(pixels_per_sec, self.encode_budget_pixels_per_sec)
    }

    pub fn set_encode_budgets(&mut self, budgets: EncodeBudgets) {
        let main = if self.can_play_hevc() { VideoCodec::Hevc } else { VideoCodec::H264 };
        self.encode_budgets = budgets;
        self.encode_budget_pixels_per_sec = [main, VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1]
            .into_iter()
            .map(|codec| budgets.get(codec))
            .find(|&speed| speed > 0)
            .unwrap_or(0);
    }

    pub fn limit_encode_budget(&mut self, pixels_per_sec: u64) {
        self.encode_budgets = EncodeBudgets::default();
        self.encode_budget_pixels_per_sec = pixels_per_sec;
    }

    pub fn encode_budget_for(&self, codec: VideoCodec) -> u64 {
        if self.encode_budgets.measured() {
            self.encode_budgets.get(codec)
        } else {
            self.encode_budget_pixels_per_sec
        }
    }

    pub fn max_budget_fps_for(&self, res: Resolution, codec: VideoCodec, source: (u32, u32)) -> Option<u32> {
        const SPEED_LEFT_WHILE_IN_USE_PCT: u64 = 80;
        const MEASURING_ERROR_PCT: u64 = 2;
        let budget = self.encode_budget_for(codec);
        let fps_at = |percent: u64| budget.saturating_mul(percent) / 100 / res.resolved_pixel_count(source).max(1);
        let fps = fps_at(SPEED_LEFT_WHILE_IN_USE_PCT).max(fps_at(100 + MEASURING_ERROR_PCT).min(120));
        (budget > 0).then_some(fps.min(crate::config::MAX_FPS as u64) as u32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Unknown,
}

impl GpuVendor {
    pub fn label(self) -> &'static str {
        match self {
            GpuVendor::Nvidia => "NVIDIA",
            GpuVendor::Amd => "AMD",
            GpuVendor::Intel => "Intel",
            GpuVendor::Unknown => "Unknown",
        }
    }

    pub fn backend_label(self) -> &'static str {
        match self {
            GpuVendor::Nvidia => "NVIDIA NVENC",
            GpuVendor::Amd => "AMD AMF",
            GpuVendor::Intel => "Intel QuickSync",
            GpuVendor::Unknown => "DXGI Hardware MFT",
        }
    }

    fn allows_b_frames(self) -> bool {
        matches!(self, GpuVendor::Nvidia | GpuVendor::Intel)
    }
}

pub fn classify_vendor(vendor_id: u32) -> GpuVendor {
    match vendor_id {
        0x10DE => GpuVendor::Nvidia,
        0x1002 => GpuVendor::Amd,
        0x8086 => GpuVendor::Intel,
        _ => GpuVendor::Unknown,
    }
}

fn append_encoder_diag(line: &str) {
    let path = crate::config::AppConfig::app_data_dir().join("encoder_diag.log");
    crate::log::append_rotating(&path, 128 * 1024, line);
}

#[allow(clippy::too_many_arguments)]
fn log_encoder_startup(
    vendor: GpuVendor,
    adapter_vendor_id: u32,
    mft_name: &str,
    zero_copy: bool,
    ring_len: usize,
    low_latency: bool,
    b_frames: u32,
    spatial_aq: bool,
    full_range: bool,
) {
    let stamp = crate::win_ffi::unix_now_secs();
    let line = format!(
        "{stamp} vendor={} adapter_vendor_id=0x{adapter_vendor_id:04X} mft={} zero_copy={zero_copy} ring_surfaces={ring_len} low_latency={low_latency} b_frames={b_frames} spatial_aq={spatial_aq} full_range={full_range}\n",
        vendor.label(),
        if mft_name.is_empty() { "<unnamed>" } else { mft_name },
    );
    append_encoder_diag(&line);
}

fn log_encoder_missing(vendor_id: u32, w: u32, h: u32, codec: VideoCodec) {
    let stamp = crate::win_ffi::unix_now_secs();
    let line = format!(
        "{stamp} vendor={} adapter_vendor_id=0x{vendor_id:04X} mft=<none> hardware_encoder_unavailable codec={} size={w}x{h}\n",
        classify_vendor(vendor_id).label(),
        codec.short_name(),
    );
    append_encoder_diag(&line);
}

fn ensure_mf_started() -> bool {
    static MF_READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MF_READY.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok() })
}

pub fn is_eco_active(cfg: &AppConfig, hw: &HardwareInfo) -> bool {
    match cfg.eco_mode {
        crate::config::EcoMode::On => true,
        crate::config::EcoMode::Off => false,
        crate::config::EcoMode::Auto => {
            let speed = hw.encode_budget_for(cfg.codec);
            crate::win_ffi::is_on_battery_or_power_saver()
                || crate::win_ffi::logical_cpu_count() <= 4
                || (hw.vram_mb > 0 && hw.vram_mb <= 2048)
                || (speed > 0 && speed < 140_000_000)
        }
    }
}

struct ComInitGuard(bool);
impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn detect_hardware() -> HardwareInfo {
    let mut info = HardwareInfo::default();

    unsafe {
        let _com = ComInitGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        ensure_mf_started();

        let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let gpus = real_gpus();
        info.gpus = gpus.iter().map(Gpu::describe).collect();
        info.supports_hevc = has_hardware_encoder(MFVideoFormat_HEVC);
        info.has_hevc_decoder = has_video_decoder(MFVideoFormat_HEVC);
        info.supports_av1 = has_hardware_encoder(MF_VIDEO_FORMAT_AV1);
        info.supports_h264 = has_hardware_encoder(MFVideoFormat_H264);
        let order = gpu_order(&gpus.iter().map(|g| (g.luid, g.shows(Some(primary)))).collect::<Vec<_>>(), None);
        let mut chosen = gpus.first();
        if gpus.len() > 1 {
            let codecs = [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1];
            let works = order.iter().map(|&n| &gpus[n]).find_map(|gpu| {
                let opens = codecs.map(|codec| gpu.opens_encoder(codec));
                (opens[0] || opens[1]).then_some((gpu, opens))
            });
            if let Some((gpu, opens)) = works {
                [info.supports_h264, info.supports_hevc, info.supports_av1] = opens;
                chosen = Some(gpu);
            }
        }
        if let Some(gpu) = chosen {
            info.name_gpu(gpu);
        }
    }

    info
}

struct Gpu {
    adapter: Option<IDXGIAdapter1>,
    luid: i64,
    name: String,
    vendor_id: u32,
    vram_mb: u32,
    monitors: Vec<(isize, String)>,
}

impl Gpu {
    fn shows(&self, monitor: Option<HMONITOR>) -> bool {
        monitor.is_some_and(|hmon| self.monitors.iter().any(|m| m.0 == hmon.0 as isize))
    }

    fn describe(&self) -> String {
        let monitors: Vec<&str> = self.monitors.iter().map(|m| m.1.as_str()).collect();
        let shows = if monitors.is_empty() { "no monitor".to_owned() } else { monitors.join(", ") };
        format!("{}, vendor 0x{:04X}, {} MB, {shows}", self.name, self.vendor_id, self.vram_mb)
    }

    unsafe fn opens_encoder(&self, codec: VideoCodec) -> bool {
        let Some(adapter) = self.adapter.as_ref().and_then(|a| a.cast::<IDXGIAdapter>().ok()) else {
            return false;
        };
        let Some((device, _)) = create_video_device(Some(&adapter)) else {
            return false;
        };
        let mut token = 0_u32;
        let mut manager: Option<IMFDXGIDeviceManager> = None;
        if MFCreateDXGIDeviceManager(&mut token, &mut manager).is_err() {
            return false;
        }
        let Some(manager) = manager.filter(|m| m.ResetDevice(&device, token).is_ok()) else {
            return false;
        };
        let cfg = AppConfig::default();
        let opened = create_hardware_encoder_mft(codec, 1280, 720, 30, &cfg, &manager, self.vendor_id, false, true);
        if let Some(shutdown) = opened.as_ref().and_then(|o| o.0.cast::<IMFShutdown>().ok()) {
            let _ = shutdown.Shutdown();
        }
        opened.is_some()
    }
}

unsafe fn real_gpus() -> Vec<Gpu> {
    const MICROSOFT: u32 = 0x1414;
    const SOFTWARE: u32 = 2;
    let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
        return Vec::new();
    };
    let mut gpus: Vec<Gpu> = Vec::new();
    for adapter in (0..8_u32).map_while(|n| factory.EnumAdapters1(n).ok()) {
        let Ok(desc) = adapter.GetDesc1() else {
            continue;
        };
        let luid = ((desc.AdapterLuid.HighPart as i64) << 32) | desc.AdapterLuid.LowPart as i64;
        if desc.Flags & SOFTWARE != 0 || desc.VendorId == MICROSOFT || gpus.iter().any(|g| g.luid == luid) {
            continue;
        }
        let monitors = (0..8_u32)
            .map_while(|n| adapter.EnumOutputs(n).ok())
            .filter_map(|output| output.GetDesc().ok())
            .map(|d| {
                let area = d.DesktopCoordinates;
                let size = format!("{}x{}", area.right - area.left, area.bottom - area.top);
                (d.Monitor.0 as isize, size)
            })
            .collect();
        gpus.push(Gpu {
            luid,
            name: from_wide_slice(&desc.Description).trim().to_owned(),
            vendor_id: desc.VendorId,
            vram_mb: (desc.DedicatedVideoMemory / (1024 * 1024)) as u32,
            monitors,
            adapter: Some(adapter),
        });
    }
    gpus
}

fn gpu_order(gpus: &[(i64, bool)], worked: Option<i64>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..gpus.len()).collect();
    order.sort_by_key(|&n| (Some(gpus[n].0) != worked, !gpus[n].1));
    order
}

fn best_opened<T>(opened: impl Iterator<Item = T>, encoder_and_picture: impl Fn(&T) -> (bool, bool)) -> Option<(T, bool)> {
    let mut spare: Option<T> = None;
    for one in opened {
        let (encoder, picture) = encoder_and_picture(&one);
        if encoder && picture {
            return Some((one, true));
        }
        if spare.as_ref().is_none_or(|s| encoder && !encoder_and_picture(s).0) {
            spare = Some(one);
        }
    }
    spare.map(|s| (s, false))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sight {
    Clear,
    NothingYet,
    Lost,
}

#[derive(Default)]
struct BlindWatch {
    since: Option<i64>,
}

impl BlindWatch {
    const PATIENCE: i64 = 50_000_000;

    fn look(&mut self, now: i64, capture_open: bool, new_picture: bool, seen_any: bool) -> Sight {
        if !seen_any {
            return Sight::NothingYet;
        }
        if new_picture {
            self.since = None;
        }
        if new_picture || (capture_open && self.since.is_none()) {
            return Sight::Clear;
        }
        if now - *self.since.get_or_insert(now) >= Self::PATIENCE {
            Sight::Lost
        } else {
            Sight::Clear
        }
    }
}

struct WorkingGpu {
    shown_on: i64,
    luid: i64,
    since: std::time::Instant,
}

impl WorkingGpu {
    fn luid_for(&self, shown_on: i64, now: std::time::Instant) -> Option<i64> {
        let fresh = now.duration_since(self.since) < std::time::Duration::from_secs(600);
        (fresh && self.shown_on == shown_on).then_some(self.luid)
    }
}

static WORKING_GPU: Mutex<Option<WorkingGpu>> = Mutex::new(None);

unsafe fn create_video_device(adapter: Option<&IDXGIAdapter>) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    D3D11CreateDevice(
        adapter,
        if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE },
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )
    .ok()?;
    let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device?, context?);
    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        let _ = mt.SetMultithreadProtected(true);
    }
    Some((device, context))
}

fn encoder_vendor_id(text: &str) -> u32 {
    let id = text.trim().get(..4).filter(|p| p.eq_ignore_ascii_case("VEN_")).map(|_| &text.trim()[4..]);
    id.and_then(|hex| u32::from_str_radix(hex, 16).ok()).unwrap_or(0)
}

unsafe fn activate_text(act: &IMFActivate, key: &GUID) -> String {
    let mut text = windows::core::PWSTR::null();
    let mut len = 0_u32;
    if act.GetAllocatedString(key, &mut text, &mut len).is_err() || text.is_null() {
        return String::new();
    }
    let copy = String::from_utf16_lossy(std::slice::from_raw_parts(text.0, len as usize));
    CoTaskMemFree(Some(text.0.cast()));
    copy
}

pub fn has_hevc_decoder() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| unsafe {
        let _com = ComInitGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        ensure_mf_started();
        has_video_decoder(MFVideoFormat_HEVC)
    })
}

unsafe fn has_video_decoder(subtype: GUID) -> bool {
    let in_type = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MF_MEDIATYPE_VIDEO,
        guidSubtype: subtype,
    };
    has_mft(
        MFT_CATEGORY_VIDEO_DECODER,
        MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER,
        Some(&in_type),
        None,
    )
}

unsafe fn has_hardware_encoder(subtype: GUID) -> bool {
    let out_type = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MF_MEDIATYPE_VIDEO,
        guidSubtype: subtype,
    };
    has_mft(
        MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
        None,
        Some(&out_type),
    )
}

unsafe fn has_mft(
    category: GUID,
    flags: MFT_ENUM_FLAG,
    in_type: Option<&MFT_REGISTER_TYPE_INFO>,
    out_type: Option<&MFT_REGISTER_TYPE_INFO>,
) -> bool {
    let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0_u32;
    let res = MFTEnumEx(
        category,
        flags,
        in_type.map(|t| t as *const _),
        out_type.map(|t| t as *const _),
        &mut activates,
        &mut count,
    );
    let found = res.is_ok() && count > 0;
    if !activates.is_null() {
        for i in 0..count as usize {
            let slot = activates.add(i);
            std::ptr::drop_in_place(slot);
        }
        CoTaskMemFree(Some(activates.cast()));
    }
    found
}

fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

const WGC_FRAME_POOL_SIZE: i32 = 2;
const NV12_VRAM_BUDGET_BYTES: u64 = 96 * 1024 * 1024;

fn rates_to_open(fps: u32) -> Vec<u32> {
    let mut rates = vec![fps];
    while let Some(&last) = rates.last().filter(|&&last| fps > 120 && last > 60) {
        rates.push(FpsControl::below(fps, last));
    }
    rates
}

fn nv12_pool_size_for(w: u32, h: u32) -> usize {
    let bytes_per_surface = ((w.max(1) as u64) * (h.max(1) as u64) * 3) / 2;
    ((NV12_VRAM_BUDGET_BYTES / bytes_per_surface.max(1)) as usize).clamp(6, 12)
}

const NV12_POOL_START: usize = 4;

#[derive(Debug, PartialEq, Eq)]
enum SlotChoice {
    Use(usize),
    Grow,
    None,
}

fn choose_nv12_slot(free: u32, avoid: Option<usize>, len: usize, max: usize) -> SlotChoice {
    let free = free & ((1_u32 << len.min(31)) - 1);
    let preferred = free & !avoid.map_or(0, |s| 1_u32 << s);
    if preferred != 0 {
        SlotChoice::Use(preferred.trailing_zeros() as usize)
    } else if len < max {
        SlotChoice::Grow
    } else if free != 0 {
        SlotChoice::Use(free.trailing_zeros() as usize)
    } else {
        SlotChoice::None
    }
}

#[derive(Default)]
struct SlotUses([AtomicU32; 32]);

impl SlotUses {
    fn free(&self) -> u32 {
        let unused = |(_, uses): &(usize, &AtomicU32)| uses.load(Ordering::Acquire) == 0;
        self.0.iter().enumerate().filter(unused).fold(0, |mask, (slot, _)| mask | 1 << slot)
    }

    fn take(&self, slot: usize) {
        self.0[slot].fetch_add(1, Ordering::AcqRel);
    }

    fn give_back(&self, slot: usize) {
        if self.0[slot].load(Ordering::Acquire) > 0 {
            self.0[slot].fetch_sub(1, Ordering::AcqRel);
        }
    }

    fn clear(&self) {
        self.0.iter().for_each(|uses| uses.store(0, Ordering::Release));
    }
}

const LONGEST_INPUT_WAIT_100NS: i64 = 10_000_000;

struct InFlight {
    slot: Option<usize>,
    pool_epoch: u64,
    abs_pts: i64,
}

fn take_finished(
    in_flight: &mut VecDeque<InFlight>,
    output_pts: Option<i64>,
    finish: &mut dyn FnMut(InFlight, bool),
) -> Option<i64> {
    const ROUNDING: i64 = 40_000;
    let done = match output_pts {
        Some(at) => in_flight.iter().position(|p| (p.abs_pts - at).abs() <= ROUNDING).map_or(0, |n| n + 1),
        None => in_flight.len().min(1),
    };
    let own_pts = in_flight.get(done.wrapping_sub(1)).map(|p| p.abs_pts);
    for (n, picture) in in_flight.drain(..done).enumerate() {
        finish(picture, n + 1 < done);
    }
    own_pts
}

#[derive(Default)]
struct SilentEncoder {
    since: i64,
}

impl SilentEncoder {
    const PATIENCE: i64 = 50_000_000;

    fn note(&mut self, now: i64, missed: u32, delivered: bool) -> bool {
        if delivered {
            self.since = 0;
        } else if missed > 0 && self.since == 0 {
            self.since = now;
        }
        self.since > 0 && now - self.since >= Self::PATIENCE
    }
}

fn advance_cfr_slot(start_qpc: i64, last_slot: i64, feed_qpc: i64, fps: u32) -> (i64, i64, i64) {
    let fps_i = fps.max(1) as i128;
    let nominal_dur = (10_000_000_i128 / fps_i) as i64;
    let next_slot = last_slot.saturating_add(1).max(0);
    let expected_rel = ((next_slot as i128 * 10_000_000) / fps_i) as i64;
    let actual_rel = feed_qpc.saturating_sub(start_qpc).max(0);
    let slot = if actual_rel <= expected_rel.saturating_add((nominal_dur * 3) / 4) {
        next_slot
    } else {
        (((actual_rel as i128) * fps_i + 5_000_000) / 10_000_000).max(next_slot as i128) as i64
    };
    let rel_pts = ((slot as i128 * 10_000_000) / fps_i) as i64;
    let abs_pts = start_qpc.saturating_add(rel_pts);
    (slot, rel_pts, abs_pts)
}

#[derive(Default)]
struct Behind {
    since: i64,
    late: i64,
    encoder_busy: i64,
    slowest: i64,
}

impl Behind {
    fn note(&mut self, now: i64, took: i64, skipped: i64, encoder_busy: bool, fps: u32) -> Option<String> {
        const WINDOW: i64 = 50_000_000;
        if self.since == 0 {
            self.since = now;
        }
        self.late += skipped;
        self.encoder_busy += encoder_busy as i64;
        self.slowest = self.slowest.max(took);
        if now - self.since < WINDOW {
            return None;
        }
        let seen = std::mem::replace(self, Self { since: now, ..Self::default() });
        let (missing, wanted) = (seen.late + seen.encoder_busy, WINDOW / 10_000_000 * fps as i64);
        (missing * 50 >= wanted).then(|| {
            format!(
                "{missing} of {wanted} frames missing in 5 s: {} too late, {} waiting for the encoder, slowest frame {} ms",
                seen.late,
                seen.encoder_busy,
                seen.slowest / 10_000
            )
        })
    }
}

#[derive(Default)]
struct FrameClock {
    start_qpc: Option<i64>,
    base_rel: i64,
    slot: i64,
    fps: u32,
}

impl FrameClock {
    fn set_fps(&mut self, fps: u32) {
        if self.start_qpc.is_some() && self.fps != fps {
            let last_rel = self.slot * 10_000_000 / self.fps.max(1) as i64;
            self.base_rel += last_rel + 10_000_000 / fps.max(1) as i64;
            self.slot = -1;
        }
        self.fps = fps;
    }

    fn next(&mut self, feed_qpc: i64) -> (i64, i64, i64) {
        let Some(start) = self.start_qpc else {
            self.start_qpc = Some(feed_qpc);
            return (0, 0, feed_qpc);
        };
        let base = start + self.base_rel;
        let (slot, rel, abs) = advance_cfr_slot(base, self.slot, feed_qpc, self.fps);
        let skipped = slot - self.slot - 1;
        self.slot = slot;
        (skipped, self.base_rel + rel, abs)
    }
}

#[derive(Debug, Default)]
pub struct FpsControl {
    asked: u32,
    requested: u32,
    active: u32,
    fallback: u32,
    episode: Option<u64>,
    kept: bool,
    quiet_until: i64,
    second: i64,
    missed: u32,
    bad_seconds: u8,
    since: i64,
    clean_since: i64,
    wait: i64,
    next_try: i64,
}

impl FpsControl {
    const SECOND: i64 = 10_000_000;
    const SETTLE: i64 = 2 * Self::SECOND;
    const FIRST_WAIT: i64 = 15 * Self::SECOND;
    const LONGEST_WAIT: i64 = 300 * Self::SECOND;
    const FAILED_SOON: i64 = 30 * Self::SECOND;
    const RECOVERED: i64 = 120 * Self::SECOND;

    pub fn active_fps(&self) -> u32 {
        self.active
    }

    fn at_lowest(&self) -> bool {
        self.active == Self::below(self.requested, self.active)
    }

    fn below(requested: u32, active: u32) -> u32 {
        match (requested, active) {
            (_, 145..) => 144,
            (_, 121..) => 120,
            (90, 60) => 45,
            (61.., now) if now > 60 => 60,
            _ => active,
        }
    }

    pub fn asked_fps(&self) -> u32 {
        self.asked
    }

    pub fn opened(&mut self, asked: u32, requested: u32, now: i64) {
        self.asked = asked;
        if self.requested != requested {
            *self = Self { asked, requested, active: requested, ..Self::default() };
        }
        self.set_active(self.active, now);
        self.quiet_until = now + Self::SETTLE;
    }

    pub fn reset(&mut self) {
        *self = Self { asked: self.asked, requested: self.requested, active: self.requested, ..Self::default() };
    }

    pub fn retry(&mut self, now: i64) -> bool {
        let reduced = self.active != self.requested;
        if reduced {
            self.reset();
            self.set_active(self.requested, now);
        }
        reduced
    }

    pub fn keep(&mut self) -> bool {
        let reduced = self.active != self.requested;
        self.kept |= reduced;
        reduced
    }

    pub fn status(&self, now: i64, codec: VideoCodec, supports_h264: bool) -> Option<EncoderFpsStatus> {
        let episode = self.episode.filter(|_| self.active != self.requested)?;
        let left = (self.next_try - now).max(0) + Self::SECOND - 1;
        Some(EncoderFpsStatus {
            state: if self.kept { EncoderFpsState::Kept } else { EncoderFpsState::Reduced },
            episode,
            requested_fps: self.requested,
            active_fps: self.active,
            retry_in_secs: (!self.kept).then_some(((left / Self::SECOND) as u32).max(1)),
            codec,
            can_try_h264: codec != VideoCodec::H264 && supports_h264,
        })
    }

    fn set_active(&mut self, fps: u32, now: i64) {
        self.active = fps;
        (self.second, self.missed, self.bad_seconds) = (now, 0, 0);
        (self.since, self.clean_since) = (now, now);
    }

    fn slow_down(&mut self, now: i64) {
        let full = self.active == self.requested;
        if self.wait == 0 {
            self.wait = Self::FIRST_WAIT;
        } else if full && now - self.since < Self::FAILED_SOON {
            self.wait = (self.wait * 2).min(Self::LONGEST_WAIT);
        }
        let next = Self::below(self.requested, self.active);
        self.fallback = if full && self.fallback > 0 { self.fallback } else { next };
        self.episode.get_or_insert(now as u64);
        self.set_active(self.fallback, now);
        self.quiet_until = now + Self::SETTLE;
        self.next_try = now + self.wait;
    }

    pub fn note(&mut self, now: i64, missed: u32) -> Option<u32> {
        if self.requested <= 60 {
            return None;
        }
        if now < self.quiet_until {
            (self.second, self.missed) = (now, 0);
            return None;
        }
        self.missed += missed;
        if now - self.second < Self::SECOND {
            return None;
        }
        let bad = self.missed * 20 > self.active;
        self.bad_seconds = (self.bad_seconds << 1 | bad as u8) & 0b1_1111;
        (self.second, self.missed) = (now, 0);
        if bad {
            self.clean_since = now;
            self.next_try = now + self.wait;
        }
        let before = self.active;
        if self.bad_seconds.count_ones() >= 3 && !self.at_lowest() {
            self.slow_down(now);
        } else if self.active != self.requested {
            if !self.kept && now >= self.next_try {
                self.set_active(self.requested, now);
            }
        } else if now - self.clean_since >= Self::RECOVERED {
            (self.wait, self.fallback, self.episode) = (0, 0, None);
        }
        (self.active != before).then_some(before)
    }
}

pub type SharedFpsControl = Arc<Mutex<FpsControl>>;

struct KeyTimer {
    gop: u32,
    every: i64,
    last: i64,
    fed: u32,
}

impl KeyTimer {
    const LATE: u32 = 8;

    fn new(gop: u32, fps: u32, now: i64) -> Self {
        let every = gop as i64 * 10_000_000 / fps.max(1) as i64;
        Self { gop, every, last: now - every, fed: 0 }
    }

    fn force(&mut self, now: i64, asked: bool) -> bool {
        let missing = self.fed > self.gop + Self::LATE;
        let far_from_own = self.fed < self.gop - self.gop / 4;
        let force = asked || missing || (now - self.last >= self.every && far_from_own);
        if force {
            (self.last, self.fed) = (now, 0);
        }
        force
    }

    fn key_came_out(&mut self, now: i64, fed_since: usize) {
        (self.last, self.fed) = (now, fed_since as u32);
    }
}

fn gop_frames_for(fps: u32, gop_secs: u32) -> u32 {
    fps.min((fps / 2).max(60)).saturating_mul(gop_secs.max(1)).max(15)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Overload {
    pub reached_pixels_per_sec: u64,
    pub lasted_secs: u32,
}

#[derive(Default)]
struct Strain {
    since: i64,
    ticks: u32,
    missed: u32,
    bad: u32,
}

impl Strain {
    const WINDOW: i64 = 30_000_000;

    fn note(&mut self, now: i64, missed: u32) -> Option<(f64, u32)> {
        if self.since == 0 {
            self.since = now;
        }
        self.ticks += 1;
        self.missed += missed;
        if now - self.since < Self::WINDOW {
            return None;
        }
        let kept = (1.0 - self.missed as f64 / self.ticks as f64).clamp(0.1, 0.9);
        let bad = if self.missed * 20 >= self.ticks { self.bad + 1 } else { 0 };
        *self = Self { since: now, bad, ..Self::default() };
        (bad >= 3).then_some((kept, bad * (Self::WINDOW / 10_000_000) as u32))
    }
}

#[derive(Debug, PartialEq)]
enum StillPicture {
    Wait,
    ReopenWindow,
    UseMonitor,
}

#[derive(Default)]
struct StillWatch {
    empty: u32,
    frames: u32,
    reopened: u32,
}

impl StillWatch {
    fn frame(&mut self) {
        self.empty = 0;
        self.frames += 1;
        if self.frames >= 10 {
            self.reopened = 0;
        }
    }

    fn nothing(
        &mut self,
        fps: u32,
        seen_any: bool,
        in_front: impl Fn() -> bool,
        fills_monitor: impl Fn() -> bool,
    ) -> StillPicture {
        let second = fps.max(30);
        if seen_any && !in_front() {
            self.empty = 0;
            return StillPicture::Wait;
        }
        self.empty += 1;
        if !seen_any {
            return if self.empty >= second { StillPicture::UseMonitor } else { StillPicture::Wait };
        }
        if self.empty < second * 2 {
            return StillPicture::Wait;
        }
        let window_is_gone = self.reopened > 0 && self.frames == 0;
        if window_is_gone || fills_monitor() {
            return StillPicture::UseMonitor;
        }
        if self.empty < (second * 2) << self.reopened.min(5) {
            return StillPicture::Wait;
        }
        *self = Self { reopened: self.reopened + 1, ..Self::default() };
        StillPicture::ReopenWindow
    }
}

fn ask_to_hide_capture_border() {
    static ASKED: std::sync::Once = std::sync::Once::new();
    if !crate::win_ffi::is_packaged() {
        return;
    }
    ASKED.call_once(|| {
        let (done, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let access = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)
                .and_then(|request| request.get());
            let _ = done.send(access);
        });
        match answer.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(Ok(status)) => crate::log::info("capture", &format!("borderless access: {status:?}")),
            Ok(Err(e)) => crate::log::warn("capture", &format!("borderless access failed: {e}")),
            Err(_) => crate::log::warn("capture", "borderless access: no answer yet"),
        }
    });
}

struct WgcCapture {
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    winrt_device: IDirect3DDevice,
    pool_size: SizeInt32,
}

impl WgcCapture {
    fn open_for_monitor(device: &ID3D11Device, target_hmon: Option<HMONITOR>) -> Option<Self> {
        unsafe {
            if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
                return None;
            }
            let hmon = target_hmon
                .unwrap_or_else(|| MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY));
            if hmon.is_invalid() {
                return None;
            }
            let dxgi_dev: IDXGIDevice = device.cast().ok()?;
            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev).ok()?;
            let winrt_device: IDirect3DDevice = inspectable.cast().ok()?;
            let interop: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().ok()?;
            let item: GraphicsCaptureItem = interop.CreateForMonitor(hmon).ok()?;
            let size = item.Size().ok()?;
            if size.Width <= 0 || size.Height <= 0 {
                return None;
            }
            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                WGC_FRAME_POOL_SIZE,
                size,
            )
            .ok()?;
            let session = frame_pool.CreateCaptureSession(&item).ok()?;
            ask_to_hide_capture_border();
            let _ = session.SetIsBorderRequired(false);
            let _ = session.SetIsCursorCaptureEnabled(true);
            let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 0 });
            session.StartCapture().ok()?;

            Some(Self {
                _item: item,
                frame_pool,
                session,
                winrt_device,
                pool_size: size,
            })
        }
    }

    fn open_for_window(device: &ID3D11Device, target_hwnd: isize) -> Option<Self> {
        unsafe {
            if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
                return None;
            }
            let window = HWND(target_hwnd as *mut _);
            if !IsWindow(window).as_bool() {
                return None;
            }
            let dxgi_dev: IDXGIDevice = device.cast().ok()?;
            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev).ok()?;
            let winrt_device: IDirect3DDevice = inspectable.cast().ok()?;
            let interop: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().ok()?;
            let item: GraphicsCaptureItem = interop.CreateForWindow(window).ok()?;
            let size = item.Size().ok()?;
            if size.Width <= 0 || size.Height <= 0 {
                return None;
            }
            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                WGC_FRAME_POOL_SIZE,
                size,
            )
            .ok()?;
            let session = frame_pool.CreateCaptureSession(&item).ok()?;
            ask_to_hide_capture_border();
            let _ = session.SetIsBorderRequired(false);
            let _ = session.SetIsCursorCaptureEnabled(true);
            let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 0 });
            session.StartCapture().ok()?;
            Some(Self {
                _item: item,
                frame_pool,
                session,
                winrt_device,
                pool_size: size,
            })
        }
    }

    fn capture_latest<F>(&mut self, mut on_tex: F) -> (bool, Option<(u32, u32)>)
    where
        F: FnMut(&ID3D11Texture2D) -> bool,
    {
        let mut latest = None;
        while let Ok(f) = self.frame_pool.TryGetNextFrame() {
            if let Some(prev) = latest.replace(f) {
                let _ = prev.Close();
            }
        }
        let Some(frame) = latest else {
            return (false, None);
        };
        let new_sz = frame.ContentSize().ok();
        let tex = frame
            .Surface()
            .ok()
            .and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>().ok())
            .and_then(|acc| unsafe { acc.GetInterface::<ID3D11Texture2D>().ok() });
        let mut dims = None;
        let mut copied = false;
        if let Some(src_tex) = tex {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                src_tex.GetDesc(&mut desc);
            }
            dims = Some((desc.Width, desc.Height));
            copied = on_tex(&src_tex);
        }
        let _ = frame.Close();
        if let Some(cs) = new_sz {
            if cs != self.pool_size && cs.Width >= 320 && cs.Height >= 240 {
                let _ = self.frame_pool.Recreate(
                    &self.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    WGC_FRAME_POOL_SIZE,
                    cs,
                );
                self.pool_size = cs;
            }
        }
        (copied, dims)
    }
}

impl Drop for WgcCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
    }
}

struct SendTex(ID3D11Texture2D);
unsafe impl Send for SendTex {}

struct SendMft {
    mft: IMFTransform,
    ev_gen: Option<IMFMediaEventGenerator>,
    codec: VideoCodec,
    is_async: bool,
    param_sets: ParamSets,
    pkt_scratch: Vec<u8>,
}
unsafe impl Send for SendMft {}

struct EncodeJob {
    tex: SendTex,
    slot: Option<usize>,
    pool_epoch: u64,
    cfr_rel_pts: i64,
    abs_pts: i64,
    nominal_dur: i64,
}

pub struct GpuCapturePipeline {
    pub active_codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    in_width: u32,
    in_height: u32,
    pub fps: u32,
    target_hmon: Option<HMONITOR>,
    target_hwnd: Option<isize>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    _dxgi_manager: Option<IMFDXGIDeviceManager>,
    wgc: Option<WgcCapture>,
    duplication: Option<(IDXGIOutputDuplication, DXGI_MODE_ROTATION)>,
    upright_turner: Option<GpuUprightTurner>,
    has_encoder: bool,
    encoder_uses_nv12: bool,
    encoder_full_range: bool,
    job_tx: Option<mpsc::SyncSender<EncodeJob>>,
    pkt_rx: Option<mpsc::Receiver<EncodedPacket>>,
    encode_stop: Arc<AtomicBool>,
    encode_worker: Option<JoinHandle<()>>,
    slot_uses: Arc<SlotUses>,
    pool_epoch: Arc<std::sync::atomic::AtomicU64>,
    vp_device: Option<ID3D11VideoDevice>,
    vp_context: Option<ID3D11VideoContext>,
    vp_enum: Option<ID3D11VideoProcessorEnumerator>,
    vp: Option<ID3D11VideoProcessor>,
    vp_in_views: Vec<(isize, ID3D11VideoProcessorInputView)>,
    nv12_pool: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    last_nv12_tex: Option<(usize, ID3D11Texture2D)>,
    has_valid_nv12: bool,
    has_real_frame: bool,
    still_watch: StillWatch,
    last_bgra_tex: Option<ID3D11Texture2D>,
    dup_next_attempt_100ns: i64,
    dup_fail_ticks: u32,
    clock: FrameClock,
    lost_pictures: Arc<AtomicU32>,
    dropped_frames: u64,
    missing: [u32; 3],
    silent: SilentEncoder,
    behind: Behind,
    fps_control: Option<SharedFpsControl>,
    strain: Strain,
    encode_budget: u64,
    refused_size: Option<RefusedSize>,
    pub overload: Option<Overload>,
    native_mode: bool,
    stretch: bool,
    preset_size: (u32, u32),
    size_locked: bool,
    pub reinit_pending: bool,
    other_gpu: bool,
    pub asked_fps: u32,
    blind: BlindWatch,
    pub reinit_dims: Option<(u32, u32)>,
    pub hdr_active: bool,
    sharpen_strength: f32,
    sharpener: Option<GpuSharpener>,
    pub colors: ColorAdjust,
    color_adjuster: Option<GpuColorAdjuster>,
    pub keys: Option<(KeystrokeConfig, Option<Held>)>,
    keystroke_painter: Option<KeystrokePainter>,
    video_painter: Option<Option<VideoFramePainter>>,
    hdr_tonemapper: Option<GpuHdrToneMapper>,
    force_idr: Arc<AtomicBool>,
    pub screen_tap: Option<ScreenTap>,
}

type RefusedSize = ((u32, u32), (u32, u32));

fn size_after_refusal(wanted: (u32, u32), refused: Option<RefusedSize>) -> (u32, u32) {
    match refused {
        Some((asked, got)) if same_video_size(asked, wanted) => got,
        _ => wanted,
    }
}

fn is_portrait((w, h): (u32, u32)) -> bool {
    h > w
}

fn turned_like(preset: (u32, u32), source: (u32, u32)) -> (u32, u32) {
    if is_portrait(preset) == is_portrait(source) { preset } else { (preset.1, preset.0) }
}

fn stretched_to_16_9((w, h): (u32, u32)) -> (u32, u32) {
    let wide = (((h * 16 / 9) + 1) & !1, h);
    if is_portrait((w, h)) || w >= wide.0 || same_video_size((w, h), wide) {
        (w, h)
    } else {
        wide
    }
}

fn shrunk_size(
    native: bool,
    source: (u32, u32),
    video: (u32, u32),
    refused: Option<RefusedSize>,
) -> Option<(u32, u32)> {
    if native {
        (!same_video_size(source, video)).then_some(source)
    } else {
        refused.map(|(asked, _)| asked)
    }
}

pub fn probe_encode_budgets(hw: &HardwareInfo, cancelled: &dyn Fn() -> bool) -> EncodeBudgets {
    let _timer_guard = crate::win_ffi::TimerPeriodGuard::acquire_1ms();
    let mut budgets = EncodeBudgets::default();
    for codec in VideoCodec::ALL {
        if hw.is_codec_supported(codec) {
            budgets.set(codec, probe_codec_speed(hw, codec, cancelled));
        }
    }
    if cancelled() {
        return EncodeBudgets::default();
    }
    let mpix = |codec| budgets.get(codec) / 1_000_000;
    crate::log::info(
        "capture",
        &format!(
            "encoder speed: H.264 {}, HEVC {}, AV1 {} Mpix/s",
            mpix(VideoCodec::H264),
            mpix(VideoCodec::Hevc),
            mpix(VideoCodec::Av1)
        ),
    );
    budgets
}

fn probe_codec_speed(hw: &HardwareInfo, codec: VideoCodec, cancelled: &dyn Fn() -> bool) -> u64 {
    const WARM_UP_FRAMES: u32 = 20;
    const MEASURE: std::time::Duration = std::time::Duration::from_millis(800);
    const GIVE_UP: std::time::Duration = std::time::Duration::from_millis(2500);
    let timer = crate::win_ffi::HighResTimer::new();
    let mut best = 0_u64;
    let mut kept_up = false;
    for res in [Resolution::P1080, Resolution::K4, Resolution::P720] {
        if (res == Resolution::K4 && !kept_up) || (res == Resolution::P720 && best > 0) {
            continue;
        }
        if cancelled() {
            return 0;
        }
        let mut cfg = AppConfig {
            codec,
            encoder_preference: hw.native_encoder(),
            rate_control: RateControl::Cqp,
            cqp_qp: 22,
            resolution: res,
            capture_sharpen: crate::config::SharpenLevel::Off,
            ..AppConfig::default()
        };
        cfg.set_effective_fps(crate::config::MAX_FPS);
        let Some(mut pipe) = GpuCapturePipeline::open_inner(&cfg, hw, None, true, None, None)
            .filter(|p| p.has_encoder && p.active_codec == codec)
        else {
            continue;
        };
        let interval = std::time::Duration::from_nanos(1_000_000_000 / pipe.fps.max(1) as u64);
        let opened = std::time::Instant::now();
        let mut next = opened;
        let mut warm_up = 0_u32;
        let mut measuring: Option<std::time::Instant> = None;
        let mut frames = 0_u64;
        while opened.elapsed() < GIVE_UP && measuring.is_none_or(|from| from.elapsed() < MEASURE) {
            if cancelled() {
                return 0;
            }
            let got = pipe
                .capture_and_encode_frame()
                .iter()
                .filter(|p| p.track == PacketTrack::Video)
                .count();
            if measuring.is_some() {
                frames += got as u64;
            } else {
                warm_up += got as u32;
                if warm_up >= WARM_UP_FRAMES {
                    measuring = Some(std::time::Instant::now());
                }
            }
            next += interval;
            let now = std::time::Instant::now();
            if next > now {
                let rem = (next - now).as_nanos() as i64 / 100;
                if let Some(t) = timer.as_ref().filter(|_| rem > 2_500) {
                    t.wait_100ns(rem - 2_000);
                }
                while std::time::Instant::now() < next {
                    std::hint::spin_loop();
                }
            } else {
                next = now;
            }
        }
        let Some(from) = measuring else {
            continue;
        };
        let achieved = frames as f64 / from.elapsed().as_secs_f64().max(0.001);
        kept_up = achieved >= pipe.fps as f64 * 0.9;
        best = best.max((achieved * pipe.width as f64 * pipe.height as f64).round() as u64);
    }
    best
}

pub fn captured_monitor_hz(cfg: &AppConfig, target_hwnd: Option<isize>) -> u32 {
    target_monitor(cfg, target_hwnd).1.and_then(crate::win_ffi::monitor_refresh_hz).unwrap_or(0)
}

impl GpuCapturePipeline {
    pub fn open(cfg: &AppConfig, hw: &HardwareInfo) -> Option<Self> {
        Self::open_inner(cfg, hw, None, false, None, None)
    }

    pub fn open_with_target(
        cfg: &AppConfig,
        hw: &HardwareInfo,
        target_hwnd: Option<isize>,
    ) -> Option<Self> {
        Self::open_inner(cfg, hw, target_hwnd, false, None, None)
    }

    pub fn open_with_target_hint(
        cfg: &AppConfig,
        hw: &HardwareInfo,
        target_hwnd: Option<isize>,
        hint_in_dims: Option<(u32, u32)>,
        locked_size: Option<(u32, u32)>,
    ) -> Option<Self> {
        Self::open_inner(cfg, hw, target_hwnd, false, hint_in_dims, locked_size)
    }

    fn open_inner(
        cfg: &AppConfig,
        hw: &HardwareInfo,
        target_hwnd: Option<isize>,
        allow_upscale: bool,
        hint_in_dims: Option<(u32, u32)>,
        locked_size: Option<(u32, u32)>,
    ) -> Option<Self> {
        let open = |adapter: Option<&IDXGIAdapter1>, other_gpu| {
            Self::open_on(cfg, hw, target_hwnd, allow_upscale, hint_in_dims, locked_size, adapter, other_gpu)
        };
        let (gpus, monitor) = unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            ensure_mf_started();
            (real_gpus(), target_monitor(cfg, target_hwnd).1)
        };
        if gpus.len() < 2 {
            return open(None, false);
        }
        let seen: Vec<(i64, bool)> = gpus.iter().map(|g| (g.luid, g.shows(monitor))).collect();
        let shown_on = seen.iter().find(|g| g.1).map_or(seen[0].0, |g| g.0);
        let now = std::time::Instant::now();
        let worked = WORKING_GPU.lock().ok().and_then(|w| w.as_ref()?.luid_for(shown_on, now));
        let opened = gpu_order(&seen, worked).into_iter().filter_map(|n| {
            let gpu = &gpus[n];
            Some((gpu, open(gpu.adapter.as_ref(), gpu.luid != shown_on)?))
        });
        let ((gpu, pipeline), works) =
            best_opened(opened, |(_, p)| (p.has_encoder, p.wgc.is_some() || p.duplication.is_some()))?;
        if pipeline.has_encoder && pipeline.other_gpu {
            crate::log::warn("capture", &format!("the monitor's GPU cannot record, using {}", gpu.name));
        }
        if works && worked != Some(gpu.luid) {
            if let Ok(mut w) = WORKING_GPU.lock() {
                *w = Some(WorkingGpu { shown_on, luid: gpu.luid, since: now });
            }
        }
        Some(pipeline)
    }

    fn open_on(
        cfg: &AppConfig,
        hw: &HardwareInfo,
        target_hwnd: Option<isize>,
        allow_upscale: bool,
        hint_in_dims: Option<(u32, u32)>,
        locked_size: Option<(u32, u32)>,
        adapter: Option<&IDXGIAdapter1>,
        other_gpu: bool,
    ) -> Option<Self> {
        unsafe {
            let (desktop_mon, target_hmon) = target_monitor(cfg, target_hwnd);
            let matched_adapter = adapter
                .cloned()
                .or_else(|| find_adapter_for_monitor(target_hmon))
                .and_then(|a| a.cast::<IDXGIAdapter>().ok());
            let made = matched_adapter.as_ref().and_then(|a| create_video_device(Some(a)));
            let (device, context) = match made {
                Some(made) => made,
                None if adapter.is_some() => return None,
                None => create_video_device(None)?,
            };
            if let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() {
                let _ = dxgi_dev.SetGPUThreadPriority(0);
            }

            let mut reset_token = 0_u32;
            let mut dxgi_manager: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_manager).ok()?;
            let dxgi_manager = dxgi_manager?;
            dxgi_manager.ResetDevice(&device, reset_token).ok()?;
            let native_mode = cfg.resolution.is_native();
            let preset_dims = cfg.resolution.dimensions().unwrap_or((1920, 1080));
            let fallback_dims = if native_mode {
                target_hwnd
                    .and_then(crate::game_detector::window_client_or_monitor_size)
                    .or_else(|| {
                        desktop_mon.as_ref().map(|m| {
                            (
                                (m.rect.2 - m.rect.0).max(2) as u32,
                                (m.rect.3 - m.rect.1).max(2) as u32,
                            )
                        })
                    })
                    .unwrap_or((1920, 1080))
            } else {
                preset_dims
            };
            let hdr_active = detect_output_hdr(&device, target_hmon);
            let window_target =
                target_hwnd.filter(|h| crate::game_detector::capture_mode_token(Some(*h)) == 2);
            let window_capture = window_target.and_then(|h| WgcCapture::open_for_window(&device, h));
            let allow_dup_primary_fallback = target_hwnd.is_none() && cfg.desktop_monitor_index == 0;
            let duplication = if window_capture.is_some() || other_gpu {
                None
            } else {
                create_desktop_duplication_for_monitor(
                    &device,
                    target_hmon,
                    hdr_active,
                    allow_dup_primary_fallback,
                )
                .ok()
            };
            let wgc = if window_capture.is_some() {
                window_capture
            } else if duplication.is_none() {
                WgcCapture::open_for_monitor(&device, target_hmon)
            } else {
                None
            };
            let (in_w, in_h) = if let Some((hw_w, hw_h)) =
                hint_in_dims.filter(|&(w, h)| native_mode && w >= 320 && h >= 240)
            {
                (hw_w, hw_h)
            } else if let Some(w) = &wgc {
                let (pw, ph) = (w.pool_size.Width as u32, w.pool_size.Height as u32);
                if pw >= 320 && ph >= 240 {
                    (pw, ph)
                } else {
                    fallback_dims
                }
            } else if let Some((dup, _)) = &duplication {
                let desc = dup.GetDesc();
                let w = desc.ModeDesc.Width;
                let h = desc.ModeDesc.Height;
                if w > 0 && h > 0 {
                    (w, h)
                } else {
                    fallback_dims
                }
            } else {
                fallback_dims
            };
            let (in_w, in_h) = (in_w.max(2) & !1, in_h.max(2) & !1);
            let source = if cfg.stretch_to_16_9 { stretched_to_16_9((in_w, in_h)) } else { (in_w, in_h) };
            let (mut out_w, mut out_h) = if let Some(locked) = locked_size {
                locked
            } else if native_mode {
                Resolution::native_size_for(
                    source,
                    cfg.effective_fps(),
                    hw.encode_budget_for(choose_supported_codec(cfg.codec, hw)),
                )
            } else if allow_upscale {
                preset_dims
            } else {
                turned_like(preset_dims, (in_w, in_h))
            };
            crate::log::info(
                "capture",
                &format!(
                    "capture target mode={} hwnd={:?} in={}x{} out={}x{}",
                    if wgc.is_some() && duplication.is_none() && target_hwnd.is_some() {
                        2
                    } else if target_hwnd.is_some() {
                        1
                    } else {
                        0
                    },
                    target_hwnd,
                    in_w,
                    in_h,
                    out_w,
                    out_h
                ),
            );

            let mut dxgi_vendor_id = 0_u32;
            if let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() {
                if let Ok(adapter) = dxgi_dev.GetAdapter() {
                    if let Ok(desc) = adapter.GetDesc() {
                        dxgi_vendor_id = desc.VendorId;
                    }
                }
            }
            let asked_fps = cfg.effective_fps();
            let mut fps = asked_fps;
            let eco_active = is_eco_active(cfg, hw);
            let primary_codec = choose_supported_codec(cfg.codec, hw);
            let mut selected_encoder = None;
            let mut refused_size = None;
            let mut sizes = vec![(out_w, out_h)];
            if !allow_upscale {
                sizes.extend(Resolution::smaller_sizes((out_w, out_h)));
            }
            'sizes: for (try_w, try_h) in sizes {
                for candidate_codec in codec_fallback_chain(primary_codec, hw) {
                    let opened = rates_to_open(asked_fps).into_iter().find_map(|try_fps| {
                        create_hardware_encoder_mft_with_fallback(
                            candidate_codec,
                            try_w,
                            try_h,
                            try_fps,
                            cfg,
                            &dxgi_manager,
                            dxgi_vendor_id,
                            eco_active,
                        )
                        .map(|encoder| (try_fps, encoder))
                    });
                    if let Some((try_fps, (mft, nv12, is_async, eg, name, full_range))) = opened {
                        fps = try_fps;
                        if fps != asked_fps {
                            crate::log::warn(
                                "capture",
                                &format!("the encoder refused {asked_fps} fps, recording {fps} fps"),
                            );
                        }
                        let vendor = classify_vendor(dxgi_vendor_id);
                        let load = load_fps(vendor, try_w, try_h, fps);
                        let tuning = tuning_for(vendor, candidate_codec, cfg, full_range, load);
                        log_encoder_startup(
                            vendor,
                            dxgi_vendor_id,
                            &name,
                            true,
                            nv12_pool_size_for(try_w, try_h),
                            tuning.low_latency,
                            tuning.b_frames,
                            tuning.spatial_aq,
                            full_range,
                        );
                        if candidate_codec != primary_codec {
                            crate::log::warn(
                                "capture",
                                &format!(
                                    "encoder fallback: {} -> {} ({}x{}@{}fps)",
                                    primary_codec.short_name(),
                                    candidate_codec.short_name(),
                                    try_w,
                                    try_h,
                                    fps
                                ),
                            );
                        }
                        selected_encoder = Some((
                            candidate_codec,
                            Some(mft),
                            nv12,
                            is_async,
                            eg,
                            full_range,
                        ));
                        if (try_w, try_h) != (out_w, out_h) {
                            crate::log::warn(
                                "capture",
                                &format!("the encoder refused {out_w}x{out_h}, recording {try_w}x{try_h}"),
                            );
                            refused_size = Some(((out_w, out_h), (try_w, try_h)));
                            (out_w, out_h) = (try_w, try_h);
                        }
                        break 'sizes;
                    }
                }
            }
            let (chosen_codec, encoder, encoder_uses_nv12, is_async_mft, ev_gen, full_range) =
                selected_encoder.unwrap_or((primary_codec, None, true, false, None, true));

            if encoder.is_none() {
                log_encoder_missing(dxgi_vendor_id, out_w, out_h, primary_codec);
            }

            let mut vp_device = None;
            let mut vp_context = None;
            let mut vp_enum = None;
            let mut vp = None;
            let mut nv12_pool = Vec::new();

            if encoder.is_some() && (encoder_uses_nv12 || in_w != out_w || in_h != out_h) {
                if let (Ok(vdev), Ok(vctx)) = (
                    device.cast::<ID3D11VideoDevice>(),
                    context.cast::<ID3D11VideoContext>(),
                ) {
                    if let Ok((en, proc_inst, pool)) = create_nv12_video_processor(
                        &device,
                        &vdev,
                        &vctx,
                        in_w,
                        in_h,
                        out_w,
                        out_h,
                        fps,
                        encoder_uses_nv12,
                        full_range,
                    ) {
                        vp_device = Some(vdev);
                        vp_context = Some(vctx);
                        vp_enum = Some(en);
                        vp = Some(proc_inst);
                        nv12_pool = pool;
                    }
                }
            }

            let now_start = qpc_now_100ns();
            let param_sets = encoder
                .as_ref()
                .and_then(|mft| mft.GetOutputCurrentType(0).ok())
                .map(|mt| ParamSets::announced_by(&mt, chosen_codec))
                .unwrap_or_default();

            let slot_uses = Arc::new(SlotUses::default());
            let pool_epoch = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let encode_stop = Arc::new(AtomicBool::new(false));
            let force_idr = Arc::new(AtomicBool::new(false));
            let lost_pictures = Arc::new(AtomicU32::new(0));
            let has_encoder = encoder.is_some();
            let pool_len = if nv12_pool.is_empty() {
                4
            } else {
                nv12_pool_size_for(out_w, out_h)
            };
            let (job_tx, pkt_rx, encode_worker) = if let Some(mft) = encoder {
                let (jtx, jrx) = mpsc::sync_channel::<EncodeJob>(pool_len);
                let (ptx, prx) = mpsc::channel::<EncodedPacket>();
                let send_mft = SendMft {
                    mft,
                    ev_gen,
                    codec: chosen_codec,
                    is_async: is_async_mft,
                    param_sets,
                    pkt_scratch: Vec::with_capacity(256 * 1024),
                };
                let slots_ref = slot_uses.clone();
                let epoch_ref = pool_epoch.clone();
                let stop_ref = encode_stop.clone();
                let idr_ref = force_idr.clone();
                let lost_ref = lost_pictures.clone();
                let gop_frames = gop_frames_for(fps, cfg.gop_secs);
                let base_qp = encoder_qp(cfg);
                let is_cqp = cfg.rate_control == RateControl::Cqp;
                let cap_bps = scaled_cqp_cap_bps(out_w, out_h, fps, cfg);
                let handle = thread::spawn(move || {
                    run_encode_worker(
                        send_mft,
                        jrx,
                        ptx,
                        slots_ref,
                        epoch_ref,
                        stop_ref,
                        idr_ref,
                        lost_ref,
                        now_start,
                        pool_len,
                        gop_frames,
                        is_cqp,
                        base_qp,
                        cap_bps,
                        fps,
                    );
                });
                (Some(jtx), Some(prx), Some(handle))
            } else {
                (None, None, None)
            };

            if hdr_active {
                crate::log::info(
                    "capture",
                    "HDR display detected; GPU HDR-to-SDR tone mapping enabled when R16G16B16A16_FLOAT surface is active",
                );
            }

            Some(Self {
                active_codec: chosen_codec,
                width: out_w,
                height: out_h,
                in_width: in_w,
                in_height: in_h,
                fps,
                target_hmon,
                target_hwnd,
                device,
                context,
                _dxgi_manager: Some(dxgi_manager),
                wgc,
                duplication,
                upright_turner: None,
                has_encoder,
                encoder_uses_nv12,
                encoder_full_range: full_range,
                job_tx,
                pkt_rx,
                encode_stop,
                encode_worker,
                slot_uses,
                pool_epoch,
                vp_device,
                vp_context,
                vp_enum,
                vp,
                vp_in_views: Vec::with_capacity(8),
                nv12_pool,
                last_nv12_tex: None,
                has_valid_nv12: false,
                has_real_frame: false,
                still_watch: StillWatch::default(),
                last_bgra_tex: None,
                dup_next_attempt_100ns: 0,
                dup_fail_ticks: 0,
                clock: FrameClock::default(),
                lost_pictures,
                dropped_frames: 0,
                missing: [0; 3],
                silent: SilentEncoder::default(),
                behind: Behind::default(),
                fps_control: (!allow_upscale).then(|| {
                    let mut control = FpsControl::default();
                    control.opened(asked_fps, fps, now_start);
                    Arc::new(Mutex::new(control))
                }),
                strain: Strain::default(),
                encode_budget: hw.encode_budget_for(chosen_codec),
                refused_size,
                overload: None,
                native_mode,
                stretch: cfg.stretch_to_16_9,
                preset_size: preset_dims,
                size_locked: locked_size.is_some(),
                reinit_pending: false,
                reinit_dims: None,
                other_gpu,
                asked_fps,
                blind: BlindWatch::default(),
                hdr_active,
                sharpen_strength: if eco_active {
                    0.0
                } else {
                    cfg.capture_sharpen.strength()
                },
                sharpener: None,
                colors: cfg.colors,
                color_adjuster: None,
                keys: None,
                keystroke_painter: None,
                video_painter: None,
                hdr_tonemapper: None,
                force_idr,
                screen_tap: None,
            })
        }
    }

    pub fn shrunk_from(&self) -> Option<(u32, u32)> {
        let native = self.native_mode && !self.size_locked;
        shrunk_size(native, self.picture_source(), (self.width, self.height), self.refused_size)
    }

    fn picture_source(&self) -> (u32, u32) {
        let source = (self.in_width, self.in_height);
        if self.stretch { stretched_to_16_9(source) } else { source }
    }

    pub fn lock_size(&mut self, locked: bool) {
        let unlocked = self.size_locked && !locked;
        self.size_locked = locked;
        if unlocked && !self.reinit_pending {
            self.follow_source_size();
        }
    }

    fn follow_source_size(&mut self) {
        let wanted = if self.native_mode {
            Resolution::native_size_for(self.picture_source(), self.asked_fps, self.encode_budget)
        } else {
            turned_like(self.preset_size, (self.in_width, self.in_height))
        };
        let wanted = size_after_refusal(wanted, self.refused_size);
        self.reinit_pending = !same_video_size(wanted, (self.width, self.height));
        self.reinit_dims = self.reinit_pending.then_some((self.in_width, self.in_height));
    }

    pub fn has_hardware_encoder(&self) -> bool {
        self.has_encoder
    }

    pub fn share_fps_control(&mut self, control: SharedFpsControl) {
        if self.fps_control.is_some() {
            if let Ok(mut c) = control.lock() {
                c.opened(self.asked_fps, self.fps, qpc_now_100ns());
            }
            self.fps_control = Some(control);
        }
    }

    pub fn active_fps(&self) -> u32 {
        let control = self.fps_control.as_ref().and_then(|c| c.lock().ok());
        control.map_or(self.fps, |c| c.active_fps()).max(1)
    }

    pub fn request_force_idr(&self) {
        self.force_idr.store(true, Ordering::Release);
    }

    fn acquire_free_nv12_slot(&mut self, avoid_slot: Option<usize>) -> Option<usize> {
        if self.nv12_pool.is_empty() {
            return None;
        }
        let mut max = nv12_pool_size_for(self.width, self.height);
        for _ in 0..3 {
            match choose_nv12_slot(self.slot_uses.free(), avoid_slot, self.nv12_pool.len(), max) {
                SlotChoice::Use(slot) => {
                    self.slot_uses.take(slot);
                    return Some(slot);
                }
                SlotChoice::Grow => {
                    if !self.grow_nv12_pool() {
                        max = self.nv12_pool.len();
                    }
                }
                SlotChoice::None => break,
            }
        }
        None
    }

    fn grow_nv12_pool(&mut self) -> bool {
        let (Some(vdev), Some(venum)) = (&self.vp_device, &self.vp_enum) else {
            return false;
        };
        let surface = unsafe {
            create_nv12_surface(
                &self.device,
                vdev,
                venum,
                self.width,
                self.height,
                self.encoder_uses_nv12,
            )
        };
        match surface {
            Ok(surface) => {
                self.nv12_pool.push(surface);
                true
            }
            Err(_) => false,
        }
    }

    unsafe fn convert_bgra_to_nv12_slot(
        &mut self,
        src: &ID3D11Texture2D,
        nv_slot: usize,
    ) -> Option<ID3D11Texture2D> {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        src.GetDesc(&mut src_desc);
        let hdr_holder: Option<ID3D11Texture2D>;
        let sdr_src: &ID3D11Texture2D = if src_desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            let need_tm = self
                .hdr_tonemapper
                .as_ref()
                .map(|tm| tm.dimensions() != (src_desc.Width, src_desc.Height))
                .unwrap_or(true);
            if need_tm {
                self.hdr_tonemapper =
                    GpuHdrToneMapper::new(&self.device, src_desc.Width, src_desc.Height);
            }
            if let Some(tm) = &self.hdr_tonemapper {
                let mapped = tm.apply(&self.device, &self.context, src);
                hdr_holder = Some(mapped.clone());
                hdr_holder.as_ref().unwrap_or(src)
            } else {
                src
            }
        } else {
            src
        };
        if let Some(tap) = &mut self.screen_tap {
            tap.sample(&self.device, &self.context, sdr_src, qpc_now_100ns());
        }

        let target = self.nv12_pool[nv_slot].0.clone();
        let same_size =
            same_video_size((self.in_width, self.in_height), (self.width, self.height));
        let mut painter = self.take_video_painter();
        if same_size {
            if let Some(p) = &mut painter {
                let (x, y) = (placed(self.in_width, self.width), placed(self.in_height, self.height));
                let area = Area { from: (x.0, y.0), to: (x.1, y.1), size: (x.2, y.2) };
                let whole = area.size == (self.width, self.height);
                if p.draw_frame(sdr_src, &target, area, whole, (self.colors, self.sharpen_strength)) {
                    self.color_adjuster = None;
                    self.keys_on_video(painter, &target);
                    return Some(target);
                }
            }
        }

        let colored = adjust_colors(
            &mut self.color_adjuster,
            &self.device,
            &self.context,
            sdr_src,
            self.colors,
        );
        let sdr_src = colored.as_ref().unwrap_or(sdr_src);

        let vp_src_holder: Option<ID3D11Texture2D>;
        let vp_src: &ID3D11Texture2D =
            if self.sharpen_strength > 0.0 {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                sdr_src.GetDesc(&mut desc);
                let need_new = self
                    .sharpener
                    .as_ref()
                    .map(|s| s.dimensions() != (desc.Width, desc.Height))
                    .unwrap_or(true);
                if need_new {
                    self.sharpener = GpuSharpener::new(
                        &self.device,
                        desc.Width,
                        desc.Height,
                        self.sharpen_strength,
                    );
                }
                if let Some(sh) = &self.sharpener {
                    let out_tex = sh.apply(&self.device, &self.context, sdr_src);
                    vp_src_holder = Some(out_tex.clone());
                    vp_src_holder.as_ref().unwrap_or(sdr_src)
                } else {
                    sdr_src
                }
            } else {
                sdr_src
            };

        let with_keys = if painter.is_some() {
            None
        } else {
            draw_keystrokes(
                &mut self.keystroke_painter,
                &self.device,
                &self.context,
                vp_src,
                self.keys,
            )
        };
        let vp_src = with_keys.as_ref().unwrap_or(vp_src);

        let (vdev, venum) = (self.vp_device.as_ref()?, self.vp_enum.as_ref()?);
        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: windows::Win32::Graphics::Direct3D11::D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let mut iv = None;
        vdev.CreateVideoProcessorInputView(vp_src, venum, &in_desc, Some(&mut iv))
            .ok()?;
        let in_view = iv?;

        let (vctx, vproc) = (self.vp_context.as_ref()?, self.vp.as_ref()?);
        blt_bgra_to_nv12(vctx, vproc, &in_view, &self.nv12_pool[nv_slot].1).ok()?;
        self.keys_on_video(painter, &target);
        Some(target)
    }

    fn take_video_painter(&mut self) -> Option<VideoFramePainter> {
        if !self.encoder_uses_nv12 {
            self.video_painter = None;
            return None;
        }
        let (device, context, full_range) = (&self.device, &self.context, self.encoder_full_range);
        let painter = self
            .video_painter
            .get_or_insert_with(|| VideoFramePainter::new(device, context, full_range));
        painter.take()
    }

    fn keys_on_video(&mut self, painter: Option<VideoFramePainter>, video: &ID3D11Texture2D) {
        let Some(mut painter) = painter else {
            return;
        };
        let held = ready_keys(
            &mut self.keystroke_painter,
            &self.device,
            self.keys,
            (self.width, self.height),
        );
        if let Some(keys) = &mut self.keystroke_painter {
            keys.new_picture();
            if let Some(held) = held {
                if !keys.draw_on_video(&mut painter, &self.device, &self.context, video, held) {
                    return;
                }
            }
        }
        self.video_painter = Some(Some(painter));
    }

    fn keys_changed_on_video(&self) -> bool {
        let held = self.keys.and_then(|k| k.1);
        matches!(self.video_painter, Some(Some(_)))
            && self.keystroke_painter.as_ref().is_some_and(|keys| keys.changed(held))
    }

    fn keys_on_repeated_video(&mut self, video: &ID3D11Texture2D) {
        let held = self.keys.and_then(|k| k.1);
        if let (Some(Some(painter)), Some(keys)) = (&mut self.video_painter, &mut self.keystroke_painter) {
            keys.redraw_on_video(painter, &self.context, video, held);
        }
    }

    pub fn capture_and_encode_frame(&mut self) -> Vec<EncodedPacket> {
        let began = qpc_now_100ns();
        let mut out_pkts = Vec::new();
        if let Some(rx) = &self.pkt_rx {
            out_pkts.extend(rx.try_iter());
        }
        if !self.has_encoder {
            return out_pkts;
        }

        if let Some(tap) = &mut self.screen_tap {
            tap.collect(&self.context);
        }

        let fps = self.active_fps();
        self.clock.set_fps(fps);
        let nominal_dur = 10_000_000_i64 / fps as i64;

        unsafe {
            let mut got_new_frame = false;
            let mut observed_dims: Option<(u32, u32)> = None;
            let mut direct_nv12: Option<(usize, ID3D11Texture2D)> = None;

            if self.other_gpu && self.wgc.is_none() && qpc_now_100ns() >= self.dup_next_attempt_100ns {
                self.wgc = WgcCapture::open_for_monitor(&self.device, self.target_hmon);
                if self.wgc.is_none() {
                    self.note_dup_failure(qpc_now_100ns());
                }
            }
            if self.wgc.is_some() {
                let mut acquired_slot = self.acquire_free_nv12_slot(self.last_nv12_tex.as_ref().map(|(s, _)| *s));
                let mut wgc = self.wgc.take();
                if let Some(w) = &mut wgc {
                    let (copied, dims) = w.capture_latest(|src| {
                        let mut desc = D3D11_TEXTURE2D_DESC::default();
                        src.GetDesc(&mut desc);
                        if desc.Width < 320 || desc.Height < 240 {
                            return false;
                        }
                        if (desc.Width.max(2) & !1) != self.in_width
                            || (desc.Height.max(2) & !1) != self.in_height
                        {
                            self.rebuild_video_processor_for_input(desc.Width, desc.Height);
                            acquired_slot = self.acquire_free_nv12_slot(None);
                        }
                        if let Some(slot) = acquired_slot {
                            if let Some(nv_tex) = self.convert_bgra_to_nv12_slot(src, slot) {
                                direct_nv12 = Some((slot, nv_tex));
                                return true;
                            }
                        }
                        self.ensure_bgra_copy_texture(src);
                        if let Some(dst) = &self.last_bgra_tex {
                            self.context.CopyResource(dst, src);
                            true
                        } else {
                            false
                        }
                    });
                    got_new_frame = copied;
                    observed_dims = dims;
                }
                self.wgc = wgc;
                if got_new_frame {
                    self.has_real_frame = true;
                    self.still_watch.frame();
                } else {
                    let window = self.target_hwnd;
                    let other_gpu = self.other_gpu;
                    let next = self.still_watch.nothing(
                        fps,
                        self.has_real_frame,
                        || window.is_none_or(crate::game_detector::is_window_foreground),
                        || !other_gpu && window.is_none_or(crate::game_detector::fills_its_monitor),
                    );
                    if next == StillPicture::ReopenWindow {
                        self.wgc = None;
                        self.wgc = if other_gpu && window.is_none_or(crate::game_detector::fills_its_monitor) {
                            WgcCapture::open_for_monitor(&self.device, self.target_hmon)
                        } else {
                            window.and_then(|h| WgcCapture::open_for_window(&self.device, h))
                        };
                    }
                    if next == StillPicture::UseMonitor || self.wgc.is_none() {
                        if !other_gpu {
                            crate::log::warn(
                                "capture",
                                "WGC produced no frames; falling back to DXGI desktop duplication",
                            );
                        }
                        self.wgc = None;
                        self.still_watch = StillWatch::default();
                        self.dup_fail_ticks = 0;
                        self.dup_next_attempt_100ns = 0;
                    }
                }
                if let Some(h) = self.target_hwnd {
                    if !crate::game_detector::is_window_alive(h) {
                        self.reinit_pending = true;
                    }
                }
                if let (Some(slot), None) = (acquired_slot.take(), &direct_nv12) {
                    self.slot_uses.give_back(slot);
                }
            } else {
                if !self.other_gpu && self.duplication.is_none() && qpc_now_100ns() >= self.dup_next_attempt_100ns {
                    let allow_fallback = self.target_hwnd.is_none();
                    match create_desktop_duplication_for_monitor(
                        &self.device,
                        self.target_hmon,
                        self.hdr_active,
                        allow_fallback,
                    ) {
                        Ok(dup) => {
                            self.duplication = Some(dup);
                            self.dup_fail_ticks = 0;
                        }
                        Err(_) => {
                            self.note_dup_failure(qpc_now_100ns());
                        }
                    }
                }

                let wait_ms = if !self.has_real_frame {
                    25
                } else {
                    0
                };
                if let Some((dup, rotation)) = self.duplication.clone() {
                    let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
                    let mut desktop_res = None;
                    match dup.AcquireNextFrame(wait_ms, &mut frame_info, &mut desktop_res) {
                        Ok(()) => {
                            let updated = frame_info.LastPresentTime != 0
                                || frame_info.AccumulatedFrames > 0
                                || (!self.has_valid_nv12 && self.last_bgra_tex.is_none());
                            if updated {
                                if let Some(res) = desktop_res {
                                    if let Ok(scanout) = res.cast::<ID3D11Texture2D>() {
                                        let tex = GpuUprightTurner::turn(
                                            &mut self.upright_turner,
                                            &self.device,
                                            &self.context,
                                            &scanout,
                                            rotation,
                                        )
                                        .unwrap_or(scanout);
                                        let mut desc = D3D11_TEXTURE2D_DESC::default();
                                        tex.GetDesc(&mut desc);
                                        observed_dims = Some((desc.Width, desc.Height));
                                        if desc.Width > 0
                                            && desc.Height > 0
                                            && ((desc.Width.max(2) & !1) != self.in_width
                                                || (desc.Height.max(2) & !1) != self.in_height)
                                        {
                                            self.rebuild_video_processor_for_input(desc.Width, desc.Height);
                                        }
                                        let avoid = self.last_nv12_tex.as_ref().map(|(s, _)| *s);
                                        if let Some(slot) = self.acquire_free_nv12_slot(avoid) {
                                            if let Some(nv_tex) = self.convert_bgra_to_nv12_slot(&tex, slot) {
                                                direct_nv12 = Some((slot, nv_tex));
                                                got_new_frame = true;
                                            } else {
                                                self.slot_uses.give_back(slot);
                                            }
                                        }
                                        if !got_new_frame {
                                            self.ensure_bgra_copy_texture(&tex);
                                            if let Some(dst) = &self.last_bgra_tex {
                                                self.context.CopyResource(dst, &tex);
                                                got_new_frame = true;
                                            }
                                        }
                                    }
                                }
                            }
                            let _ = dup.ReleaseFrame();
                        }
                        Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                        Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                            self.duplication = None;
                            self.dup_fail_ticks = 0;
                            self.dup_next_attempt_100ns = qpc_now_100ns() + 500_000;
                            self.has_valid_nv12 = false;
                        }
                        Err(_) => {
                            self.duplication = None;
                            self.note_dup_failure(qpc_now_100ns());
                            self.has_valid_nv12 = false;
                        }
                    }
                }
            }

            if let Some((nw, nh)) = observed_dims {
                if nw >= 320
                    && nh >= 240
                    && ((nw & !1) != self.in_width || (nh & !1) != self.in_height)
                {
                    self.rebuild_video_processor_for_input(nw, nh);
                }
            }

            if got_new_frame {
                self.has_real_frame = true;
            }

            let sight = if self.other_gpu {
                self.blind.look(qpc_now_100ns(), self.wgc.is_some(), got_new_frame, self.has_real_frame)
            } else {
                Sight::Clear
            };
            if sight == Sight::Lost && !self.reinit_pending {
                crate::log::warn("capture", "the screen capture on the second GPU is gone for 5 s, opening it again");
                self.reinit_pending = true;
                self.reinit_dims = None;
                if let Ok(mut w) = WORKING_GPU.lock() {
                    *w = None;
                }
            }

            let prepared_tex: Option<(ID3D11Texture2D, Option<usize>)> = if sight != Sight::Clear {
                None
            } else if let Some((slot, tex)) = direct_nv12 {
                self.last_nv12_tex = Some((slot, tex.clone()));
                self.has_valid_nv12 = true;
                Some((tex, Some(slot)))
            } else if !self.has_valid_nv12 {
                if self.last_bgra_tex.is_none() {
                    self.create_fallback_vram_bgra_texture();
                }
                if !self.nv12_pool.is_empty() {
                    let avoid = self.last_nv12_tex.as_ref().map(|(s, _)| *s);
                    if let Some(slot) = self.acquire_free_nv12_slot(avoid) {
                        if let Some(src) = self.last_bgra_tex.clone() {
                            if let Some(nv_tex) = self.convert_bgra_to_nv12_slot(&src, slot) {
                                self.last_nv12_tex = Some((slot, nv_tex.clone()));
                                if self.has_real_frame {
                                    self.has_valid_nv12 = true;
                                }
                                Some((nv_tex, Some(slot)))
                            } else {
                                self.slot_uses.give_back(slot);
                                None
                            }
                        } else {
                            self.slot_uses.give_back(slot);
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    self.last_bgra_tex.clone().map(|t| (t, None))
                }
            } else if got_new_frame && !self.nv12_pool.is_empty() {
                let avoid = self.last_nv12_tex.as_ref().map(|(s, _)| *s);
                if let Some(slot) = self.acquire_free_nv12_slot(avoid) {
                    if let Some(src) = self.last_bgra_tex.clone() {
                        if let Some(nv_tex) = self.convert_bgra_to_nv12_slot(&src, slot) {
                            self.last_nv12_tex = Some((slot, nv_tex.clone()));
                            Some((nv_tex, Some(slot)))
                        } else {
                            self.slot_uses.give_back(slot);
                            None
                        }
                    } else {
                        self.slot_uses.give_back(slot);
                        None
                    }
                } else {
                    self.has_valid_nv12 = false;
                    None
                }
            } else if let Some((last_slot, tex)) = self.last_nv12_tex.clone() {
                if self.keys_changed_on_video() {
                    if let Some(slot) = self.acquire_free_nv12_slot(Some(last_slot)) {
                        let copy = self.nv12_pool[slot].0.clone();
                        self.context.CopyResource(&copy, &tex);
                        self.keys_on_repeated_video(&copy);
                        self.last_nv12_tex = Some((slot, copy.clone()));
                        Some((copy, Some(slot)))
                    } else {
                        None
                    }
                } else {
                    self.slot_uses.take(last_slot);
                    Some((tex, Some(last_slot)))
                }
            } else {
                self.last_bgra_tex.clone().map(|t| (t, None))
            };

            let no_room = sight == Sight::Clear && prepared_tex.is_none() && self.last_nv12_tex.is_some();
            let mut queue_full = false;
            let mut skipped = 0;
            if let Some((gpu_tex, used_slot)) = prepared_tex {
                let (late, cfr_rel_pts, abs_pts) = self.clock.next(qpc_now_100ns());
                skipped = late;

                if let Some(tx) = &self.job_tx {
                    let cur_epoch = self.pool_epoch.load(Ordering::Acquire);
                    let job = EncodeJob {
                        tex: SendTex(gpu_tex),
                        slot: used_slot,
                        pool_epoch: cur_epoch,
                        cfr_rel_pts,
                        abs_pts,
                        nominal_dur,
                    };
                    if tx.try_send(job).is_err() {
                        if let Some(s) = used_slot {
                            self.slot_uses.give_back(s);
                        }
                        queue_full = true;
                    }
                } else if let Some(s) = used_slot {
                    self.slot_uses.give_back(s);
                }
            }
            let now = qpc_now_100ns();
            let missing = [no_room as u32, queue_full as u32, self.lost_pictures.swap(0, Ordering::AcqRel)];
            let missed = missing.iter().sum();
            self.dropped_frames += missed as u64;
            self.note_missing(now, missing);
            if let Some(line) = self.behind.note(now, now - began, skipped, missed > 0, fps) {
                crate::log::warn("capture", &line);
            }
            let at_lowest = self.fps_control.as_ref().and_then(|c| c.lock().ok()).is_none_or(|c| c.at_lowest());
            if !at_lowest {
                self.strain = Strain::default();
            } else if let Some((kept, lasted_secs)) = self
                .strain
                .note(now, missed)
                .filter(|&(_, secs)| self.native_mode && (self.fps <= 60 || secs >= 30))
            {
                let rate = self.width as f64 * self.height as f64 * fps as f64 * kept;
                let smaller = Resolution::native_size_for(self.picture_source(), self.fps, rate as u64);
                if smaller != (self.width, self.height) {
                    self.overload = Some(Overload { reached_pixels_per_sec: rate as u64, lasted_secs });
                }
            }

            if let Some(rx) = &self.pkt_rx {
                out_pkts.extend(rx.try_iter());
            }
            if self.silent.note(now, missed, !out_pkts.is_empty()) && !self.reinit_pending {
                crate::log::warn("capture", "video encoder sent nothing for 5 s, opening it again");
                self.reinit_pending = true;
                self.reinit_dims = None;
            }
            out_pkts
        }
    }

    fn note_missing(&mut self, now: i64, missing: [u32; 3]) {
        for (total, new) in self.missing.iter_mut().zip(missing) {
            *total += new;
        }
        let Some(mut control) = self.fps_control.as_ref().and_then(|c| c.lock().ok()) else {
            return;
        };
        let Some(before) = control.note(now, missing.iter().sum()) else {
            return;
        };
        let [no_picture, queue_full, given_up] = std::mem::take(&mut self.missing);
        let after = control.active_fps();
        if after < before {
            crate::log::warn(
                "capture",
                &format!(
                    "video encoder cannot keep up at {before} fps, recording at {after} fps, next try in {} s: {no_picture} without a free picture, {queue_full} queue full, {given_up} given up",
                    (control.next_try - now) / FpsControl::SECOND
                ),
            );
        } else {
            crate::log::info("capture", &format!("trying {after} fps again after {before} fps"));
        }
    }

    fn note_dup_failure(&mut self, now_qpc: i64) {
        self.dup_fail_ticks = (self.dup_fail_ticks + 1).min(4);
        let delay_ms = (200_u64 << self.dup_fail_ticks.min(3)).min(1000);
        self.dup_next_attempt_100ns = now_qpc + (delay_ms as i64) * 10_000;
    }

    unsafe fn ensure_bgra_copy_texture(&mut self, src: &ID3D11Texture2D) {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        src.GetDesc(&mut desc);
        if let Some(cur) = &self.last_bgra_tex {
            let mut cur_desc = D3D11_TEXTURE2D_DESC::default();
            cur.GetDesc(&mut cur_desc);
            if cur_desc.Width == desc.Width
                && cur_desc.Height == desc.Height
                && cur_desc.Format == desc.Format
            {
                return;
            }
        }
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
        desc.CPUAccessFlags = 0;
        desc.MiscFlags = 0;
        let mut copy_tex: Option<ID3D11Texture2D> = None;
        if self.device.CreateTexture2D(&desc, None, Some(&mut copy_tex)).is_ok() {
            self.last_bgra_tex = copy_tex;
            self.vp_in_views.clear();
            self.has_valid_nv12 = false;
        }
    }

    pub fn wants_new_size(&self) -> bool {
        self.reinit_pending
            && (self.reinit_dims.is_none()
                || self.target_hwnd.is_none_or(|game| {
                    crate::game_detector::is_window_foreground(game)
                        || !crate::game_detector::is_window_alive(game)
                }))
    }

    unsafe fn rebuild_video_processor_for_input(&mut self, in_w: u32, in_h: u32) {
        let in_w = in_w.max(2) & !1;
        let in_h = in_h.max(2) & !1;
        self.in_width = in_w;
        self.in_height = in_h;
        self.vp_in_views.clear();
        self.has_valid_nv12 = false;
        if !self.size_locked {
            self.follow_source_size();
        }
        if !self.has_encoder {
            return;
        }
        if self.vp_device.is_none() {
            self.vp_device = self.device.cast::<ID3D11VideoDevice>().ok();
        }
        if self.vp_context.is_none() {
            self.vp_context = self.context.cast::<ID3D11VideoContext>().ok();
        }
        if let (Some(vdev), Some(vctx)) = (&self.vp_device, &self.vp_context) {
            if let Ok((en, proc_inst, pool)) = create_nv12_video_processor(
                &self.device,
                vdev,
                vctx,
                in_w,
                in_h,
                self.width,
                self.height,
                self.fps,
                self.encoder_uses_nv12,
                self.encoder_full_range,
            ) {
                self.vp_enum = Some(en);
                self.vp = Some(proc_inst);
                self.nv12_pool = pool;
                self.video_painter = None;
                self.last_nv12_tex = None;
                self.pool_epoch.fetch_add(1, Ordering::AcqRel);
                self.slot_uses.clear();
            }
        }
    }

    unsafe fn create_fallback_vram_bgra_texture(&mut self) {
        if self.last_bgra_tex.is_some() {
            return;
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: self.in_width.max(64),
            Height: self.in_height.max(64),
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        if self.device.CreateTexture2D(&desc, None, Some(&mut tex)).is_ok() {
            self.last_bgra_tex = tex;
            self.vp_in_views.clear();
            self.has_valid_nv12 = false;
        }
    }
}

impl Drop for GpuCapturePipeline {
    fn drop(&mut self) {
        self.encode_stop.store(true, Ordering::Release);
        drop(self.job_tx.take());
        if let Some(h) = self.encode_worker.take() {
            let _ = h.join();
        }
        drop(self.pkt_rx.take());
        self.wgc = None;
        self.duplication = None;
        self.vp_in_views.clear();
        self.last_nv12_tex = None;
        self.nv12_pool.clear();
        self.last_bgra_tex = None;
        self.vp_enum = None;
        self.vp = None;
        self.vp_context = None;
        self.vp_device = None;
        self.sharpener = None;
        self.hdr_tonemapper = None;
        self._dxgi_manager = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn run_encode_worker(
    mut send_mft: SendMft,
    job_rx: mpsc::Receiver<EncodeJob>,
    pkt_tx: mpsc::Sender<EncodedPacket>,
    slot_uses: Arc<SlotUses>,
    pool_epoch: Arc<std::sync::atomic::AtomicU64>,
    stop: Arc<AtomicBool>,
    force_idr: Arc<AtomicBool>,
    lost_pictures: Arc<AtomicU32>,
    initial_qpc: i64,
    pool_len: usize,
    gop_frames: u32,
    is_cqp: bool,
    base_qp: u32,
    cap_bps: u32,
    fps: u32,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);

        let wait_timer = HighResTimer::new();
        let codec_api = send_mft.mft.cast::<ICodecAPI>().ok();
        let mut need_input_count = 0_usize;
        let mut have_output_count = 0_usize;
        let mut in_flight: VecDeque<InFlight> = VecDeque::with_capacity(16);
        let mut start_qpc = initial_qpc;
        let mut started = false;
        let mut ema_pkt_bytes: f64 = 0.0;
        let mut key_timer = KeyTimer::new(gop_frames, fps, qpc_now_100ns());
        let mut cur_qp = base_qp;
        let mut last_qp_adjust = std::time::Instant::now();
        let mut window_bytes: u64 = 0;
        let mut window_frames: u32 = 0;
        let mut pkt_out_buf: Vec<EncodedPacket> = Vec::with_capacity(4);
        let mut last_input_error = None;

        let poll_async_events = |eg_opt: &Option<IMFMediaEventGenerator>,
                                 need_in: &mut usize,
                                 have_out: &mut usize| {
            if let Some(eg) = eg_opt {
                while let Ok(ev) = eg.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    if let Ok(t) = ev.GetType() {
                        if t == METransformNeedInput.0 as u32 {
                            *need_in += 1;
                        } else if t == METransformHaveOutput.0 as u32 {
                            *have_out += 1;
                        }
                    }
                }
            }
        };

        let release_slot = |slot: Option<usize>, job_epoch: u64| {
            if let Some(s) = slot {
                if job_epoch == pool_epoch.load(Ordering::Acquire) {
                    slot_uses.give_back(s);
                }
            }
        };

        let drain_and_release = |send_mft: &mut SendMft,
                                 start_qpc: i64,
                                 fallback_qpc: i64,
                                 nominal_dur: i64,
                                 in_flight: &mut VecDeque<InFlight>,
                                 have_out: Option<&mut usize>,
                                 pkt_tx: &mpsc::Sender<EncodedPacket>,
                                 ema_pkt_bytes: &mut f64,
                                 key_timer: &mut KeyTimer,
                                 _force_idr: &Arc<AtomicBool>,
                                 window_bytes: &mut u64,
                                 window_frames: &mut u32,
                                 out_pkts: &mut Vec<EncodedPacket>| {
            out_pkts.clear();
            drain_encoder_outputs(
                &send_mft.mft,
                send_mft.codec,
                start_qpc,
                fallback_qpc,
                nominal_dur,
                &mut send_mft.param_sets,
                &mut send_mft.pkt_scratch,
                in_flight,
                &mut |picture, skipped| {
                    release_slot(picture.slot, picture.pool_epoch);
                    lost_pictures.fetch_add(skipped as u32, Ordering::AcqRel);
                },
                have_out,
                out_pkts,
            );
            let mut fed_since = in_flight.len() + out_pkts.len();
            for pkt in out_pkts.drain(..) {
                fed_since -= 1;
                let sz = pkt.data.len() as u64;
                *window_bytes = window_bytes.saturating_add(sz);
                *window_frames = window_frames.saturating_add(1);
                if pkt.is_idr_keyframe {
                    key_timer.key_came_out(qpc_now_100ns(), fed_since);
                } else {
                    let sz_f = sz as f64;
                    *ema_pkt_bytes = if *ema_pkt_bytes <= 0.0 {
                        sz_f
                    } else {
                        (*ema_pkt_bytes * 0.90) + (sz_f * 0.10)
                    };
                }
                let _ = pkt_tx.send(pkt);
            }
        };

        let last_nominal_dur = 10_000_000_i64 / (fps.max(1) as i64);
        while !stop.load(Ordering::Acquire) {
            let job = if send_mft.is_async && !in_flight.is_empty() {
                loop {
                    if stop.load(Ordering::Acquire) {
                        break None;
                    }
                    poll_async_events(
                        &send_mft.ev_gen,
                        &mut need_input_count,
                        &mut have_output_count,
                    );
                    if have_output_count > 0 {
                        drain_and_release(
                            &mut send_mft,
                            start_qpc,
                            qpc_now_100ns(),
                            last_nominal_dur,
                            &mut in_flight,
                            Some(&mut have_output_count),
                            &pkt_tx,
                            &mut ema_pkt_bytes,
                            &mut key_timer,
                            &force_idr,
                            &mut window_bytes,
                            &mut window_frames,
                            &mut pkt_out_buf,
                        );
                        poll_async_events(
                            &send_mft.ev_gen,
                            &mut need_input_count,
                            &mut have_output_count,
                        );
                    }
                    match job_rx.recv_timeout(std::time::Duration::from_millis(1)) {
                        Ok(j) => break Some(j),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if in_flight.is_empty() {
                                break job_rx.recv().ok();
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                    }
                }
            } else {
                job_rx.recv().ok()
            };
            let Some(job) = job else {
                break;
            };
            if stop.load(Ordering::Acquire) {
                release_slot(job.slot, job.pool_epoch);
                break;
            }

            if send_mft.is_async {
                poll_async_events(&send_mft.ev_gen, &mut need_input_count, &mut have_output_count);
                if have_output_count > 0 {
                    drain_and_release(
                        &mut send_mft,
                        start_qpc,
                        qpc_now_100ns(),
                        job.nominal_dur,
                        &mut in_flight,
                        Some(&mut have_output_count),
                        &pkt_tx,
                        &mut ema_pkt_bytes,
                        &mut key_timer,
                        &force_idr,
                        &mut window_bytes,
                        &mut window_frames,
                        &mut pkt_out_buf,
                    );
                    poll_async_events(&send_mft.ev_gen, &mut need_input_count, &mut have_output_count);
                }
                if need_input_count == 0 {
                    let deadline = qpc_now_100ns() + LONGEST_INPUT_WAIT_100NS;
                    let mut wait_us = 100_u64;
                    while qpc_now_100ns() < deadline && !stop.load(Ordering::Acquire) {
                        poll_async_events(
                            &send_mft.ev_gen,
                            &mut need_input_count,
                            &mut have_output_count,
                        );
                        if have_output_count > 0 {
                            drain_and_release(
                                &mut send_mft,
                                start_qpc,
                                qpc_now_100ns(),
                                job.nominal_dur,
                                &mut in_flight,
                                Some(&mut have_output_count),
                                &pkt_tx,
                                &mut ema_pkt_bytes,
                                &mut key_timer,
                                &force_idr,
                                &mut window_bytes,
                                &mut window_frames,
                                &mut pkt_out_buf,
                            );
                            poll_async_events(
                                &send_mft.ev_gen,
                                &mut need_input_count,
                                &mut have_output_count,
                            );
                        }
                        if need_input_count > 0 {
                            break;
                        }
                        if let Some(t) = &wait_timer {
                            t.wait_100ns((wait_us * 10) as i64);
                        } else {
                            thread::sleep(std::time::Duration::from_micros(wait_us));
                        }
                        wait_us = (wait_us * 2).min(500);
                    }
                }
            }

            let mut submitted = false;
            let mut key_due = false;
            if !send_mft.is_async || need_input_count > 0 {
                let asked = force_idr.swap(false, Ordering::AcqRel);
                key_due = key_timer.force(qpc_now_100ns(), asked);
                if key_due {
                    if let Some(api) = &codec_api {
                        let _ = api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1_u32));
                    }
                }
                if is_cqp && last_qp_adjust.elapsed() >= std::time::Duration::from_millis(500) {
                    let elapsed_s = last_qp_adjust.elapsed().as_secs_f64().max(0.1);
                    let cur_bps = ((window_bytes as f64) * 8.0 / elapsed_s) as u64;
                    let target_qp = if in_flight.len() >= pool_len.saturating_sub(1)
                        || cur_bps > (cap_bps as u64 * 90) / 100
                    {
                        (base_qp + 2).min(32)
                    } else if window_frames >= (fps / 3).max(8)
                        && cur_bps < (cap_bps as u64 * 45) / 100
                        && in_flight.len() <= 2
                    {
                        base_qp.saturating_sub(1).max(base_qp.min(12))
                    } else {
                        base_qp
                    };
                    if target_qp != cur_qp {
                        cur_qp = target_qp;
                        if let Some(api) = &codec_api {
                            set_encoder_qp(api, cur_qp);
                        }
                    }
                    window_bytes = 0;
                    window_frames = 0;
                    last_qp_adjust = std::time::Instant::now();
                }
                if let Ok(buf) =
                    MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &job.tex.0, 0, false)
                {
                    if let Ok(len) = buf.GetMaxLength() {
                        let _ = buf.SetCurrentLength(len);
                    }
                    if let Ok(sample) = MFCreateSample() {
                        let _ = sample.AddBuffer(&buf);
                        let _ = sample.SetSampleTime(job.cfr_rel_pts);
                        let _ = sample.SetSampleDuration(job.nominal_dur);
                        let fed = send_mft.mft.ProcessInput(0, &sample, 0);
                        let error = fed.as_ref().err().map(|e| e.code());
                        if error.is_some() && error != last_input_error {
                            crate::log::warn("capture", &format!("video encoder refused a picture: {error:?}"));
                        }
                        last_input_error = error.or(last_input_error);
                        if fed.is_ok() {
                            submitted = true;
                            key_timer.fed += 1;
                            if !started {
                                start_qpc = job.abs_pts.saturating_sub(job.cfr_rel_pts);
                                started = true;
                            }
                            if send_mft.is_async {
                                need_input_count = need_input_count.saturating_sub(1);
                            }
                            in_flight.push_back(InFlight {
                                slot: job.slot,
                                pool_epoch: job.pool_epoch,
                                abs_pts: job.abs_pts,
                            });
                        } else if send_mft.is_async {
                            need_input_count = 0;
                        }
                    }
                }
            }
            if !submitted {
                force_idr.fetch_or(key_due, Ordering::AcqRel);
                lost_pictures.fetch_add(1, Ordering::AcqRel);
                release_slot(job.slot, job.pool_epoch);
            }

            if send_mft.is_async {
                poll_async_events(&send_mft.ev_gen, &mut need_input_count, &mut have_output_count);
            }
            let is_async = send_mft.is_async;
            if !is_async || have_output_count > 0 {
                drain_and_release(
                    &mut send_mft,
                    start_qpc,
                    qpc_now_100ns(),
                    job.nominal_dur,
                    &mut in_flight,
                    if is_async {
                        Some(&mut have_output_count)
                    } else {
                        None
                    },
                    &pkt_tx,
                    &mut ema_pkt_bytes,
                    &mut key_timer,
                    &force_idr,
                    &mut window_bytes,
                    &mut window_frames,
                    &mut pkt_out_buf,
                );
            }
        }

        for picture in in_flight.drain(..) {
            release_slot(picture.slot, picture.pool_epoch);
        }
        let _ = send_mft.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        if let Ok(shutdown) = send_mft.mft.cast::<IMFShutdown>() {
            let _ = shutdown.Shutdown();
        }
    }
}

fn codec_fallback_chain(primary: VideoCodec, hw: &HardwareInfo) -> Vec<VideoCodec> {
    let mut chain = Vec::with_capacity(3);
    chain.push(primary);
    if primary == VideoCodec::Av1 && hw.can_play_hevc() {
        chain.push(VideoCodec::Hevc);
    }
    if primary != VideoCodec::H264 {
        chain.push(VideoCodec::H264);
    }
    chain
}

fn target_monitor(
    cfg: &AppConfig,
    target_hwnd: Option<isize>,
) -> (Option<crate::win_ffi::MonitorInfo>, Option<HMONITOR>) {
    let desktop = if target_hwnd.is_none() {
        let monitors = crate::win_ffi::enumerate_monitors();
        monitors
            .iter()
            .find(|m| m.index == cfg.desktop_monitor_index)
            .or_else(|| monitors.iter().find(|m| m.is_primary))
            .or_else(|| monitors.first())
            .cloned()
    } else {
        None
    };
    let hmon = target_hwnd
        .and_then(crate::game_detector::monitor_for_hwnd)
        .or_else(|| desktop.as_ref().map(|m| HMONITOR(m.hmon_raw as *mut _)));
    (desktop, hmon)
}

unsafe fn find_adapter_for_monitor(target_hmon: Option<HMONITOR>) -> Option<IDXGIAdapter1> {
    let hmon = target_hmon?;
    let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
    for a_idx in 0..8_u32 {
        let Ok(adapter) = factory.EnumAdapters1(a_idx) else {
            break;
        };
        for o_idx in 0..8_u32 {
            let Ok(output) = adapter.EnumOutputs(o_idx) else {
                break;
            };
            if let Ok(desc) = output.GetDesc() {
                if desc.Monitor == hmon {
                    return Some(adapter);
                }
            }
        }
    }
    None
}

fn choose_supported_codec(requested: VideoCodec, hw: &HardwareInfo) -> VideoCodec {
    match requested {
        VideoCodec::Av1 if hw.supports_av1 => VideoCodec::Av1,
        VideoCodec::Av1 if hw.can_play_hevc() => VideoCodec::Hevc,
        VideoCodec::Hevc if hw.supports_hevc => VideoCodec::Hevc,
        VideoCodec::H264 => VideoCodec::H264,
        _ if hw.supports_h264 => VideoCodec::H264,
        _ => VideoCodec::H264,
    }
}

unsafe fn detect_output_hdr(device: &ID3D11Device, target_hmon: Option<HMONITOR>) -> bool {
    let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() else {
        return false;
    };
    let Ok(adapter) = dxgi_dev.GetAdapter() else {
        return false;
    };
    for idx in 0..8_u32 {
        let Ok(output) = adapter.EnumOutputs(idx) else {
            break;
        };
        if let Some(hmon) = target_hmon {
            if let Ok(d) = output.GetDesc() {
                if d.Monitor != hmon {
                    continue;
                }
            }
        }
        if let Ok(out6) = output.cast::<IDXGIOutput6>() {
            if let Ok(desc1) = out6.GetDesc1() {
                return desc1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                    || desc1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709;
            }
        }
        if target_hmon.is_none() {
            break;
        }
    }
    false
}

unsafe fn create_desktop_duplication_for_monitor(
    device: &ID3D11Device,
    target_hmon: Option<HMONITOR>,
    hdr_active: bool,
    allow_primary_fallback: bool,
) -> windows::core::Result<(IDXGIOutputDuplication, DXGI_MODE_ROTATION)> {
    let dxgi_dev: IDXGIDevice = device.cast()?;
    let adapter = dxgi_dev.GetAdapter()?;
    let try_dup = |output: &windows::Win32::Graphics::Dxgi::IDXGIOutput| -> windows::core::Result<IDXGIOutputDuplication> {
        if hdr_active {
            if let Ok(output5) = output.cast::<IDXGIOutput5>() {
                let fmts = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM];
                if let Ok(dup) = output5.DuplicateOutput1(device, 0, &fmts) {
                    return Ok(dup);
                }
            }
        }
        let output1: IDXGIOutput1 = output.cast()?;
        output1.DuplicateOutput(device)
    };
    let with_rotation = |dup: IDXGIOutputDuplication| {
        let rotation = dup.GetDesc().Rotation;
        if rotation.0 > 1 {
            let degrees = (rotation.0 - 1) * 90;
            crate::log::info("capture", &format!("monitor is rotated {degrees} degrees, turning the picture upright"));
        }
        (dup, rotation)
    };
    if let Some(hmon) = target_hmon {
        for idx in 0..8_u32 {
            let Ok(output) = adapter.EnumOutputs(idx) else {
                break;
            };
            if let Ok(desc) = output.GetDesc() {
                if desc.Monitor == hmon {
                    let dup = try_dup(&output);
                    if let Err(e) = &dup {
                        crate::log::warn("capture", &format!("DuplicateOutput failed for the target monitor: {e}"));
                    }
                    if let Ok(dup) = dup {
                        crate::log::info(
                            "capture",
                            &format!(
                                "duplicating monitor idx={idx} rect={}x{}",
                                desc.DesktopCoordinates.right - desc.DesktopCoordinates.left,
                                desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top
                            ),
                        );
                        return Ok(with_rotation(dup));
                    }
                }
            }
        }
        if !allow_primary_fallback {
            crate::log::warn(
                "capture",
                "target monitor cannot be duplicated on this GPU; refusing wrong-monitor fallback",
            );
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
        }
        crate::log::warn(
            "capture",
            "target monitor cannot be duplicated on this GPU; falling back to primary output 0",
        );
    }
    let output = adapter.EnumOutputs(0)?;
    if let Ok(desc) = output.GetDesc() {
        crate::log::info(
            "capture",
            &format!(
                "duplicating primary monitor idx=0 rect={}x{}",
                desc.DesktopCoordinates.right - desc.DesktopCoordinates.left,
                desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top
            ),
        );
    }
    try_dup(&output).map(with_rotation)
}

#[allow(clippy::too_many_arguments)]
type VideoProcessorBundle = (
    ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessor,
    Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
);

#[allow(clippy::too_many_arguments)]
unsafe fn create_nv12_video_processor(
    device: &ID3D11Device,
    vdev: &ID3D11VideoDevice,
    vctx: &ID3D11VideoContext,
    in_w: u32,
    in_h: u32,
    out_w: u32,
    out_h: u32,
    fps: u32,
    use_nv12: bool,
    full_range: bool,
) -> windows::core::Result<VideoProcessorBundle> {
    let scaling = !same_video_size((in_w, in_h), (out_w, out_h));
    let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: DXGI_RATIONAL { Numerator: fps, Denominator: 1 },
        InputWidth: in_w,
        InputHeight: in_h,
        OutputFrameRate: DXGI_RATIONAL { Numerator: fps, Denominator: 1 },
        OutputWidth: out_w,
        OutputHeight: out_h,
        Usage: if scaling {
            D3D11_VIDEO_USAGE_OPTIMAL_QUALITY
        } else {
            D3D11_VIDEO_USAGE_OPTIMAL_SPEED
        },
    };
    let enumerator = vdev.CreateVideoProcessorEnumerator(&content)?;
    let processor = vdev.CreateVideoProcessor(&enumerator, 0)?;

    let rect = |x: u32, y: u32, w: u32, h: u32| RECT {
        left: x as i32,
        top: y as i32,
        right: (x + w) as i32,
        bottom: (y + h) as i32,
    };
    let whole = rect(0, 0, out_w, out_h);
    let (src_rect, dst_rect) = if scaling {
        (rect(0, 0, in_w, in_h), whole)
    } else {
        let ((src_x, dst_x, w), (src_y, dst_y, h)) = (placed(in_w, out_w), placed(in_h, out_h));
        (rect(src_x, src_y, w, h), rect(dst_x, dst_y, w, h))
    };
    vctx.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src_rect));
    vctx.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst_rect));
    vctx.VideoProcessorSetOutputTargetRect(&processor, true, Some(&whole));

    let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        _bitfield: 1 | (1 << 2) | (2 << 4),
    };
    vctx.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);

    let out_nominal = if full_range { 2_u32 } else { 1_u32 };
    let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        _bitfield: 1 | (1 << 2) | (out_nominal << 4),
    };
    vctx.VideoProcessorSetOutputColorSpace(&processor, &out_cs);
    vctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
    let black = windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_COLOR {
        Anonymous: windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_COLOR_0 {
            RGBA: windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_COLOR_RGBA {
                R: 0.0,
                G: 0.0,
                B: 0.0,
                A: 1.0,
            },
        },
    };
    vctx.VideoProcessorSetOutputBackgroundColor(&processor, false, &black);
    if scaling {
        for filter in [
            D3D11_VIDEO_PROCESSOR_FILTER_NOISE_REDUCTION,
            D3D11_VIDEO_PROCESSOR_FILTER_EDGE_ENHANCEMENT,
            D3D11_VIDEO_PROCESSOR_FILTER_ANAMORPHIC_SCALING,
        ] {
            vctx.VideoProcessorSetStreamFilter(&processor, 0, filter, false, 0);
        }
    }

    let mut pool = Vec::with_capacity(nv12_pool_size_for(out_w, out_h));
    for _ in 0..NV12_POOL_START {
        pool.push(create_nv12_surface(device, vdev, &enumerator, out_w, out_h, use_nv12)?);
    }
    Ok((enumerator, processor, pool))
}

unsafe fn create_nv12_surface(
    device: &ID3D11Device,
    vdev: &ID3D11VideoDevice,
    enumerator: &ID3D11VideoProcessorEnumerator,
    out_w: u32,
    out_h: u32,
    use_nv12: bool,
) -> windows::core::Result<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)> {
    let mut tex_desc = D3D11_TEXTURE2D_DESC {
        Width: out_w,
        Height: out_h,
        MipLevels: 1,
        ArraySize: 1,
        Format: if use_nv12 {
            DXGI_FORMAT_NV12
        } else {
            DXGI_FORMAT_B8G8R8A8_UNORM
        },
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
            Texture2D: windows::Win32::Graphics::Direct3D11::D3D11_TEX2D_VPOV { MipSlice: 0 },
        },
    };
    let mut nv12_tex = None;
    if !use_nv12 || device.CreateTexture2D(&tex_desc, None, Some(&mut nv12_tex)).is_err() {
        tex_desc.BindFlags = D3D11_BIND_RENDER_TARGET.0 as u32;
        device.CreateTexture2D(&tex_desc, None, Some(&mut nv12_tex))?;
    }
    let tex: ID3D11Texture2D = nv12_tex
        .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    let mut out_view: Option<ID3D11VideoProcessorOutputView> = None;
    vdev.CreateVideoProcessorOutputView(&tex, enumerator, &out_desc, Some(&mut out_view))?;
    let view = out_view
        .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    Ok((tex, view))
}

const WINDOW_WOBBLE_PX: u32 = 8;

fn same_video_size(a: (u32, u32), b: (u32, u32)) -> bool {
    a.0.abs_diff(b.0) <= WINDOW_WOBBLE_PX && a.1.abs_diff(b.1) <= WINDOW_WOBBLE_PX
}

fn placed(input: u32, output: u32) -> (u32, u32, u32) {
    let shown = input.min(output);
    ((input - shown) / 2, ((output - shown) / 2) & !1, shown)
}

fn adjust_colors(
    adjuster: &mut Option<GpuColorAdjuster>,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    src: &ID3D11Texture2D,
    colors: ColorAdjust,
) -> Option<ID3D11Texture2D> {
    if colors.is_neutral() {
        *adjuster = None;
        return None;
    }
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { src.GetDesc(&mut desc) };
    if adjuster.as_ref().map(|a| a.dimensions()) != Some((desc.Width, desc.Height)) {
        *adjuster = GpuColorAdjuster::new(device, desc.Width, desc.Height);
    }
    adjuster
        .as_mut()
        .map(|a| a.apply(device, context, src, colors).clone())
}

unsafe fn blt_bgra_to_nv12(
    vctx: &ID3D11VideoContext,
    vp: &ID3D11VideoProcessor,
    in_view: &ID3D11VideoProcessorInputView,
    out_view: &ID3D11VideoProcessorOutputView,
) -> windows::core::Result<()> {
    let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
        Enable: true.into(),
        OutputIndex: 0,
        InputFrameOrField: 0,
        PastFrames: 0,
        FutureFrames: 0,
        ppPastSurfaces: std::ptr::null_mut(),
        pInputSurface: ManuallyDrop::new(Some(in_view.clone())),
        ppFutureSurfaces: std::ptr::null_mut(),
        ppPastSurfacesRight: std::ptr::null_mut(),
        pInputSurfaceRight: ManuallyDrop::new(None),
        ppFutureSurfacesRight: std::ptr::null_mut(),
    };
    let res = vctx.VideoProcessorBlt(vp, out_view, 0, std::slice::from_ref(&stream));
    ManuallyDrop::drop(&mut stream.pInputSurface);
    res
}

fn draw_keystrokes(
    painter: &mut Option<KeystrokePainter>,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    src: &ID3D11Texture2D,
    keys: Option<(KeystrokeConfig, Option<Held>)>,
) -> Option<ID3D11Texture2D> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { src.GetDesc(&mut desc) };
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
        return None;
    }
    let held = ready_keys(painter, device, keys, (desc.Width, desc.Height))?;
    painter.as_mut()?.draw(device, context, src, held)
}

fn ready_keys(
    painter: &mut Option<KeystrokePainter>,
    device: &ID3D11Device,
    keys: Option<(KeystrokeConfig, Option<Held>)>,
    frame: (u32, u32),
) -> Option<Held> {
    let Some((config, held)) = keys else {
        *painter = None;
        return None;
    };
    let held = held?;
    if !painter.as_ref().is_some_and(|p| p.fits(config, frame)) {
        *painter = KeystrokePainter::new(device, config, frame);
    }
    Some(held)
}

unsafe fn encoder_reports_full_range(mft: &IMFTransform) -> bool {
    for idx in 0..24_u32 {
        let Ok(mt) = mft.GetOutputAvailableType(0, idx) else {
            break;
        };
        let range = mt
            .GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE)
            .unwrap_or(MFNominalRange_16_235.0 as u32);
        if range == MFNominalRange_0_255.0 as u32 {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_hardware_encoder_mft_with_fallback(
    codec: VideoCodec,
    w: u32,
    h: u32,
    fps: u32,
    cfg: &AppConfig,
    dxgi_mgr: &IMFDXGIDeviceManager,
    dxgi_vendor_id: u32,
    eco_active: bool,
) -> Option<(
    IMFTransform,
    bool,
    bool,
    Option<IMFMediaEventGenerator>,
    String,
    bool,
)> {
    if let Some(res) = create_hardware_encoder_mft(
        codec,
        w,
        h,
        fps,
        cfg,
        dxgi_mgr,
        dxgi_vendor_id,
        eco_active,
        false,
    ) {
        return Some(res);
    }
    crate::log::warn(
        "capture",
        &format!(
            "retrying {} encoder without optional tuning attributes ({}x{}@{}fps)",
            codec.short_name(),
            w,
            h,
            fps
        ),
    );
    create_hardware_encoder_mft(
        codec,
        w,
        h,
        fps,
        cfg,
        dxgi_mgr,
        dxgi_vendor_id,
        eco_active,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_hardware_encoder_mft(
    codec: VideoCodec,
    w: u32,
    h: u32,
    fps: u32,
    cfg: &AppConfig,
    dxgi_mgr: &IMFDXGIDeviceManager,
    dxgi_vendor_id: u32,
    eco_active: bool,
    minimal_tuning: bool,
) -> Option<(
    IMFTransform,
    bool,
    bool,
    Option<IMFMediaEventGenerator>,
    String,
    bool,
)> {
    let vendor = classify_vendor(dxgi_vendor_id);
    let subtype = match codec {
        VideoCodec::Hevc => MFVideoFormat_HEVC,
        VideoCodec::Av1 => MF_VIDEO_FORMAT_AV1,
        VideoCodec::H264 => MFVideoFormat_H264,
    };

    let out_info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MF_MEDIATYPE_VIDEO,
        guidSubtype: subtype,
    };

    let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0_u32;
    MFTEnumEx(
        MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
        None,
        Some(&out_info),
        &mut activates,
        &mut count,
    )
    .ok()?;

    if count == 0 || activates.is_null() {
        if !activates.is_null() {
            CoTaskMemFree(Some(activates.cast()));
        }
        return None;
    }

    let mut preferred_candidates: Vec<(IMFActivate, String)> = Vec::new();
    let mut fallback_candidates: Vec<(IMFActivate, String)> = Vec::new();
    for i in 0..count as usize {
        if let Some(act) = (&*activates.add(i)).as_ref() {
            let attr_vendor = encoder_vendor_id(&activate_text(
                act,
                &windows::Win32::Media::MediaFoundation::MFT_ENUM_HARDWARE_VENDOR_ID_Attribute,
            ));
            let luid_matched = dxgi_vendor_id == 0 || attr_vendor == 0 || attr_vendor == dxgi_vendor_id;
            let friendly = activate_text(act, &windows::Win32::Media::MediaFoundation::MFT_FRIENDLY_NAME_Attribute)
                .to_ascii_lowercase();
            let matches_pref = match cfg.encoder_preference {
                EncoderPreference::Auto => match dxgi_vendor_id {
                    0x10DE => friendly.contains("nvidia") || friendly.contains("nvenc"),
                    0x1002 => friendly.contains("amd") || friendly.contains("amf"),
                    0x8086 => {
                        friendly.contains("intel")
                            || friendly.contains("quick sync")
                            || friendly.contains("qsv")
                    }
                    _ => true,
                },
                EncoderPreference::Nvenc => {
                    friendly.contains("nvidia") || friendly.contains("nvenc")
                }
                EncoderPreference::Amf => friendly.contains("amd") || friendly.contains("amf"),
                EncoderPreference::Qsv => {
                    friendly.contains("intel")
                        || friendly.contains("quick sync")
                        || friendly.contains("qsv")
                }
            };
            if luid_matched {
                if matches_pref {
                    preferred_candidates.push((act.clone(), friendly));
                } else {
                    fallback_candidates.push((act.clone(), friendly));
                }
            }
        }
        std::ptr::drop_in_place(activates.add(i));
    }
    CoTaskMemFree(Some(activates.cast()));
    preferred_candidates.extend(fallback_candidates);
    if preferred_candidates.is_empty() {
        return None;
    }

    for (act, mft_name) in preferred_candidates {
        let mft = match act.ActivateObject::<IMFTransform>() {
            Ok(mft) => mft,
            Err(e) => {
                crate::log::warn("capture", &format!("encoder {mft_name} did not start on {}: {e}", vendor.label()));
                continue;
            }
        };
        if let Some(res) = configure_hardware_encoder_mft(
            mft,
            mft_name,
            codec,
            subtype,
            w,
            h,
            fps,
            cfg,
            dxgi_mgr,
            vendor,
            eco_active,
            minimal_tuning,
        ) {
            return Some(res);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
unsafe fn configure_hardware_encoder_mft(
    mft: IMFTransform,
    mft_name: String,
    codec: VideoCodec,
    subtype: GUID,
    w: u32,
    h: u32,
    fps: u32,
    cfg: &AppConfig,
    dxgi_mgr: &IMFDXGIDeviceManager,
    vendor: GpuVendor,
    eco_active: bool,
    minimal_tuning: bool,
) -> Option<(
    IMFTransform,
    bool,
    bool,
    Option<IMFMediaEventGenerator>,
    String,
    bool,
)> {
    let mut is_async = false;
    if let Ok(attrs) = mft.GetAttributes() {
        if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
            let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
            is_async = true;
        }
        if !minimal_tuning {
            let _ = attrs.SetUINT32(
                &MF_LOW_LATENCY,
                u32::from(cfg.rate_control == RateControl::Cqp && !speed_comes_first(vendor, codec, load_fps(vendor, w, h, fps))),
            );
        }
    }

    let mgr_raw = dxgi_mgr.as_raw() as usize;
    if let Err(e) = mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr_raw) {
        crate::log::warn("capture", &format!("encoder {mft_name} refused the {} GPU: {e}", vendor.label()));
        return None;
    }

    let pre_full_range = encoder_reports_full_range(&mft);
    apply_codec_api_settings(
        &mft,
        codec,
        w,
        h,
        fps,
        cfg,
        vendor,
        pre_full_range,
        eco_active,
        minimal_tuning,
    );

    let out_mt = MFCreateMediaType().ok()?;
    out_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO).ok()?;
    out_mt.SetGUID(&MF_MT_SUBTYPE, &subtype).ok()?;
    out_mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(w, h)).ok()?;
    out_mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1)).ok()?;
    out_mt.SetUINT32(&MF_MT_INTERLACE_MODE, 2).ok()?;
    let target_mbps = if cfg.rate_control == RateControl::Cqp {
        scaled_cqp_cap_bps(w, h, fps, cfg) / 1_000_000
    } else {
        cfg.bitrate_mbps.clamp(5, 150)
    };
    out_mt
        .SetUINT32(&MF_MT_AVG_BITRATE, target_mbps.saturating_mul(1_000_000))
        .ok()?;
    let profile = match codec {
        VideoCodec::H264 => 100_u32,
        VideoCodec::Hevc => 1_u32,
        VideoCodec::Av1 => 0_u32,
    };
    let _ = out_mt.SetUINT32(&MF_MT_MPEG2_PROFILE, profile);
    let _ = out_mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1));
    let _ = out_mt.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
    let _ = out_mt.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
    let _ = out_mt.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
    let mut full_range = encoder_reports_full_range(&mft);
    let primary_range = if full_range {
        MFNominalRange_0_255.0 as u32
    } else {
        MFNominalRange_16_235.0 as u32
    };
    let _ = out_mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, primary_range);
    if let Err(err) = mft.SetOutputType(0, &out_mt, 0) {
        full_range = false;
        let _ = out_mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
        if mft.SetOutputType(0, &out_mt, 0).is_err() {
            let _ = out_mt.DeleteItem(&MF_MT_YUV_MATRIX);
            let _ = out_mt.DeleteItem(&MF_MT_VIDEO_PRIMARIES);
            let _ = out_mt.DeleteItem(&MF_MT_TRANSFER_FUNCTION);
            if mft.SetOutputType(0, &out_mt, 0).is_err() {
                let _ = out_mt.DeleteItem(&MF_MT_VIDEO_NOMINAL_RANGE);
                let _ = out_mt.DeleteItem(&MF_MT_MPEG2_PROFILE);
                let _ = out_mt.DeleteItem(&MF_MT_PIXEL_ASPECT_RATIO);
                if mft.SetOutputType(0, &out_mt, 0).is_err() {
                    let mut avail_ok = false;
                    for idx in 0..16_u32 {
                        let Ok(avail_mt) = mft.GetOutputAvailableType(0, idx) else {
                            break;
                        };
                        let _ = avail_mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(w, h));
                        let _ = avail_mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1));
                        let _ = avail_mt.SetUINT32(
                            &MF_MT_AVG_BITRATE,
                            target_mbps.saturating_mul(1_000_000),
                        );
                        if mft.SetOutputType(0, &avail_mt, 0).is_ok() {
                            if let Ok(r) = avail_mt.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) {
                                full_range = r == MFNominalRange_0_255.0 as u32;
                            }
                            avail_ok = true;
                            break;
                        }
                    }
                    if !avail_ok {
                        crate::log::warn(
                            "capture",
                            &format!(
                                "SetOutputType failed for {} ({}x{}@{}fps, minimal={minimal_tuning}): {err}",
                                codec.short_name(),
                                w,
                                h,
                                fps
                            ),
                        );
                        return None;
                    }
                }
            }
        }
    }

    let resolved_range = if full_range {
        MFNominalRange_0_255.0 as u32
    } else {
        MFNominalRange_16_235.0 as u32
    };
    let mut use_nv12 = true;
    let mut set_in_ok = false;
    for candidate in [MFVideoFormat_NV12, MFVideoFormat_ARGB32] {
        for stamped in [true, false] {
            let in_mt = MFCreateMediaType().ok()?;
            in_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO).ok()?;
            in_mt.SetGUID(&MF_MT_SUBTYPE, &candidate).ok()?;
            in_mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(w, h)).ok()?;
            in_mt.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1)).ok()?;
            in_mt.SetUINT32(&MF_MT_INTERLACE_MODE, 2).ok()?;
            let _ = in_mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1));
            if stamped {
                let _ = in_mt.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
                let _ = in_mt.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
                let _ = in_mt.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
                let _ = in_mt.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, resolved_range);
            }
            if mft.SetInputType(0, &in_mt, 0).is_ok() {
                use_nv12 = candidate == MFVideoFormat_NV12;
                set_in_ok = true;
                break;
            }
        }
        if set_in_ok {
            break;
        }
    }
    if !set_in_ok {
        for idx in 0..8_u32 {
            let Ok(avail_in) = mft.GetInputAvailableType(0, idx) else {
                break;
            };
            let Ok(sub) = avail_in.GetGUID(&MF_MT_SUBTYPE) else {
                continue;
            };
            if sub != MFVideoFormat_NV12 && sub != MFVideoFormat_ARGB32 {
                continue;
            }
            let _ = avail_in.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(w, h));
            let _ = avail_in.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1));
            if mft.SetInputType(0, &avail_in, 0).is_ok() {
                use_nv12 = sub == MFVideoFormat_NV12;
                set_in_ok = true;
                break;
            }
        }
    }
    if !set_in_ok {
        crate::log::warn(
            "capture",
            &format!(
                "SetInputType failed for {} ({}x{}@{}fps, minimal={minimal_tuning})",
                codec.short_name(),
                w,
                h,
                fps
            ),
        );
        return None;
    }

    apply_codec_api_settings(
        &mft,
        codec,
        w,
        h,
        fps,
        cfg,
        vendor,
        full_range,
        eco_active,
        minimal_tuning,
    );

    let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
    let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

    let ev_gen = if is_async {
        mft.cast::<IMFMediaEventGenerator>().ok()
    } else {
        None
    };

    Some((mft, use_nv12, is_async, ev_gen, mft_name, full_range))
}

const DEFAULT_B_FRAMES: u32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EncoderTuning {
    low_latency: bool,
    b_frames: u32,
    spatial_aq: bool,
    full_range_output: bool,
}

fn is_amd_h264(vendor: GpuVendor, codec: VideoCodec) -> bool {
    vendor == GpuVendor::Amd && codec == VideoCodec::H264
}

fn load_fps(vendor: GpuVendor, w: u32, h: u32, fps: u32) -> u32 {
    if vendor != GpuVendor::Amd {
        return fps;
    }
    let at_1080p = w as u64 * h as u64 * fps as u64 / (1920 * 1080);
    fps.max(at_1080p as u32)
}

fn speed_comes_first(vendor: GpuVendor, codec: VideoCodec, fps: u32) -> bool {
    fps >= 100 || (fps > 60 && is_amd_h264(vendor, codec))
}

fn quality_vs_speed_for(vendor: GpuVendor, codec: VideoCodec, fps: u32, eco_active: bool) -> u32 {
    if speed_comes_first(vendor, codec, fps) {
        10
    } else if eco_active {
        25
    } else if is_amd_h264(vendor, codec) {
        50
    } else {
        75
    }
}

fn tuning_for(
    vendor: GpuVendor,
    codec: VideoCodec,
    cfg: &AppConfig,
    full_range_output: bool,
    fps: u32,
) -> EncoderTuning {
    let quality_mode = cfg.rate_control == RateControl::Cqp;
    let b_frames = if vendor.allows_b_frames() && quality_mode {
        DEFAULT_B_FRAMES
    } else {
        0
    };
    EncoderTuning {
        low_latency: !speed_comes_first(vendor, codec, fps),
        b_frames,
        spatial_aq: quality_mode && vendor != GpuVendor::Amd && vendor != GpuVendor::Unknown,
        full_range_output,
    }
}

fn apply_optional_codec_value(api: &ICodecAPI, key: &GUID, value: u32) -> bool {
    unsafe { api.SetValue(key, &VARIANT::from(value)).is_ok() }
}

fn encoder_qp(cfg: &AppConfig) -> u32 {
    cfg.cqp_qp.saturating_sub(2).clamp(8, 32)
}

fn packed_qp(qp: u32) -> u64 {
    let (default, i, p, b) = (qp, qp.saturating_sub(2).max(1), qp, (qp + 1).min(51));
    default as u64 | (i as u64) << 16 | (p as u64) << 32 | (b as u64) << 48
}

unsafe fn set_encoder_qp(api: &ICodecAPI, qp: u32) {
    static REFUSED: Mutex<Option<u32>> = Mutex::new(None);
    let in_use = || {
        let value = api.GetValue(&CODECAPI_AVEncVideoEncodeQP).ok()?;
        u64::try_from(&value).ok().map(|v| (v & 0xFFFF) as u32)
    };
    let took = |value: VARIANT| {
        api.SetValue(&CODECAPI_AVEncVideoEncodeQP, &value).is_ok() && in_use().is_none_or(|used| used == qp)
    };
    if took(VARIANT::from(packed_qp(qp))) || took(VARIANT::from(qp as u64)) || took(VARIANT::from(qp)) {
        return;
    }
    if let Ok(mut refused) = REFUSED.lock() {
        if refused.replace(qp) != Some(qp) {
            crate::log::warn("capture", &format!("the encoder did not take quality {qp}, it uses {:?}", in_use()));
        }
    }
}

fn scaled_cqp_cap_bps(w: u32, h: u32, fps: u32, cfg: &AppConfig) -> u32 {
    let base_px = (w.max(640) as f64 * h.max(360) as f64) / (1920.0 * 1080.0);
    let fps_mul = (fps.max(30) as f64 / 60.0).clamp(0.55, 1.85) * (fps as f64 / 120.0).max(1.0).powf(0.6);
    let finer = 2.0_f64.powf(12_u32.saturating_sub(encoder_qp(cfg)) as f64 / 6.0);
    let mbps = ((60.0 * base_px.sqrt() * fps_mul).round().clamp(35.0, 220.0) * finer).round() as u32;
    mbps.max(cfg.bitrate_mbps.clamp(20, 180)).saturating_mul(1_000_000)
}

#[allow(clippy::too_many_arguments)]
unsafe fn apply_codec_api_settings(
    mft: &IMFTransform,
    codec: VideoCodec,
    w: u32,
    h: u32,
    fps: u32,
    cfg: &AppConfig,
    vendor: GpuVendor,
    full_range_output: bool,
    eco_active: bool,
    minimal_tuning: bool,
) {
    if let Ok(codec_api) = mft.cast::<ICodecAPI>() {
        let rc_mode = match cfg.rate_control {
            RateControl::Cqp => 3_u32,
            RateControl::Cbr => 0_u32,
        };
        let _ = codec_api.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(rc_mode));
        if cfg.rate_control == RateControl::Cqp {
            let qp = encoder_qp(cfg);
            let quality = (100_u32).saturating_sub(qp * 2).clamp(35, 95);
            let _ = codec_api.SetValue(&CODECAPI_AVEncCommonQuality, &VARIANT::from(quality));
            set_encoder_qp(&codec_api, qp);
            let cap_bps = scaled_cqp_cap_bps(w, h, fps, cfg);
            let _ = codec_api.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &VARIANT::from(cap_bps));
            if !minimal_tuning {
                let _ = codec_api.SetValue(&CODECAPI_AVEncCommonBufferSize, &VARIANT::from(cap_bps));
            }
        } else {
            let bps = cfg.bitrate_mbps.clamp(5, 150).saturating_mul(1_000_000);
            let _ = codec_api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bps));
            let _ = codec_api.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &VARIANT::from(bps));
            if !minimal_tuning {
                let _ = codec_api.SetValue(&CODECAPI_AVEncCommonBufferSize, &VARIANT::from(bps));
            }
        }
        let gop_frames = gop_frames_for(fps, cfg.gop_secs);
        let _ = codec_api.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(gop_frames));
        if !minimal_tuning {
            let load = load_fps(vendor, w, h, fps);
            let tuning = tuning_for(vendor, codec, cfg, full_range_output, load);
            let _ = codec_api.SetValue(
                &CODECAPI_AVLowLatencyMode,
                &VARIANT::from(tuning.low_latency),
            );
            let _ = codec_api.SetValue(
                &CODECAPI_AVEncMPVDefaultBPictureCount,
                &VARIANT::from(tuning.b_frames),
            );
            if codec == VideoCodec::H264 {
                let _ = codec_api.SetValue(&CODECAPI_AVEncH264CABACEnable, &VARIANT::from(true));
            }
            let _ = apply_optional_codec_value(
                &codec_api,
                &CODECAPI_AVENC_VIDEO_ENABLE_SPATIAL_AQ,
                u32::from(tuning.spatial_aq),
            );
            let _ = apply_optional_codec_value(
                &codec_api,
                &CODECAPI_AVENC_VIDEO_OUTPUT_COLOR_NOMINAL_RANGE,
                u32::from(tuning.full_range_output),
            );
            let qvs = quality_vs_speed_for(vendor, codec, load, eco_active);
            let _ = codec_api.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &VARIANT::from(qvs));
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn drain_encoder_outputs(
    mft: &IMFTransform,
    codec: VideoCodec,
    start_qpc: i64,
    fallback_abs_qpc: i64,
    fallback_dur: i64,
    param_sets: &mut ParamSets,
    pkt_scratch: &mut Vec<u8>,
    in_flight: &mut VecDeque<InFlight>,
    finish: &mut dyn FnMut(InFlight, bool),
    mut async_have_output: Option<&mut usize>,
    out: &mut Vec<EncodedPacket>,
) {
    let Ok(stream_info) = mft.GetOutputStreamInfo(0) else {
        return;
    };
    let mft_allocates = (stream_info.dwFlags & 0x0000_0100) != 0;

    let mut out_buf_sz = stream_info.cbSize.max(512 * 1024);
    const MAX_OUT_BUF_SZ: u32 = 32 * 1024 * 1024;
    let mut stream_change_retries = 0_u32;
    loop {
        if let Some(cnt) = async_have_output.as_ref() {
            if **cnt == 0 {
                break;
            }
        }

        let sample_opt = if mft_allocates {
            None
        } else {
            let Ok(s) = MFCreateSample() else { break };
            let Ok(b) = MFCreateMemoryBuffer(out_buf_sz) else { break };
            let _ = s.AddBuffer(&b);
            Some(s)
        };

        let mut out_buf = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample_opt),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0_u32;
        let res = mft.ProcessOutput(0, std::slice::from_mut(&mut out_buf), &mut status);

        if let Some(sample) = ManuallyDrop::into_inner(out_buf.pSample) {
            if res.is_ok() {
                let output_pts = sample.GetSampleTime().ok().filter(|rel| *rel >= 0).map(|rel| start_qpc + rel);
                let queued_pts = take_finished(in_flight, output_pts, finish).unwrap_or(fallback_abs_qpc);
                if let Some(pkt) = extract_packet_from_sample(
                    &sample,
                    codec,
                    start_qpc,
                    queued_pts,
                    fallback_dur,
                    param_sets,
                    pkt_scratch,
                ) {
                    out.push(pkt);
                }
            }
        }
        let _ = ManuallyDrop::into_inner(out_buf.pEvents);

        match res {
            Ok(()) => {
                if let Some(cnt) = async_have_output.as_deref_mut() {
                    *cnt = cnt.saturating_sub(1);
                }
                continue;
            }
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE && stream_change_retries < 4 => {
                stream_change_retries += 1;
                let prev_bitrate = mft
                    .GetOutputCurrentType(0)
                    .ok()
                    .and_then(|mt| mt.GetUINT32(&MF_MT_AVG_BITRATE).ok())
                    .filter(|&b| b > 0);
                if let Ok(out_mt) = mft.GetOutputAvailableType(0, 0) {
                    if let Some(bps) = prev_bitrate {
                        let _ = out_mt.SetUINT32(&MF_MT_AVG_BITRATE, bps);
                    }
                    if mft.SetOutputType(0, &out_mt, 0).is_ok() {
                        let new_mt = mft.GetOutputCurrentType(0).unwrap_or(out_mt);
                        let announced = ParamSets::announced_by(&new_mt, codec);
                        param_sets.renegotiated(announced);
                    }
                }
                continue;
            }
            Err(e) if e.code() == MF_E_BUFFERTOOSMALL && out_buf_sz < MAX_OUT_BUF_SZ => {
                out_buf_sz = out_buf_sz.saturating_mul(2).min(MAX_OUT_BUF_SZ);
                continue;
            }
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                if let Some(cnt) = async_have_output.as_deref_mut() {
                    *cnt = cnt.saturating_sub(1);
                }
                break;
            }
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                break;
            }
            Err(_) => break,
        }
    }
}

unsafe fn extract_packet_from_sample(
    sample: &IMFSample,
    codec: VideoCodec,
    start_qpc: i64,
    fallback_abs_qpc: i64,
    fallback_dur: i64,
    param_sets: &mut ParamSets,
    scratch: &mut Vec<u8>,
) -> Option<EncodedPacket> {
    let buf: IMFMediaBuffer = sample.ConvertToContiguousBuffer().ok()?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut cur_len = 0_u32;
    buf.Lock(&mut ptr, None, Some(&mut cur_len)).ok()?;
    scratch.clear();
    if !ptr.is_null() && cur_len > 0 {
        scratch.extend_from_slice(std::slice::from_raw_parts(ptr, cur_len as usize));
    }
    let _ = buf.Unlock();

    if scratch.is_empty() {
        return None;
    }

    let (has_param_sets, has_idr_nal) = inspect_annex_b_nals(scratch, codec);
    let present = if has_param_sets { param_set_nals(scratch, codec) } else { Vec::new() };
    param_sets.note_sent(scratch, &present);

    let av1_has_seq = codec == VideoCodec::Av1 && has_av1_sequence_header(scratch);
    let clean = (sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0)
        || has_idr_nal
        || av1_has_seq;
    if clean && !av1_has_seq {
        param_sets.complete(scratch, &present);
    }

    let abs_pts = match sample.GetSampleTime() {
        Ok(rel) if rel >= 0 => start_qpc + rel,
        _ => fallback_abs_qpc,
    };
    let dur = sample.GetSampleDuration().unwrap_or(fallback_dur).max(10_000);
    let data = scratch.as_slice().into();
    if scratch.capacity() > 4 * 1024 * 1024 && scratch.len() < 1024 * 1024 {
        scratch.clear();
        scratch.shrink_to(1024 * 1024);
    }

    Some(EncodedPacket {
        track: PacketTrack::Video,
        pts_100ns: abs_pts,
        dts_100ns: abs_pts,
        duration_100ns: dur,
        is_idr_keyframe: clean,
        data,
    })
}

fn has_av1_sequence_header(data: &[u8]) -> bool {
    let mut i = 0;
    while i < data.len() {
        let hdr = data[i];
        if (hdr & 0x80) != 0 {
            return false;
        }
        let obu_type = (hdr >> 3) & 0x0F;
        let has_ext = (hdr & 0x04) != 0;
        let has_size = (hdr & 0x02) != 0;
        if obu_type == 1 {
            return true;
        }
        let mut pos = i + 1 + usize::from(has_ext);
        if !has_size || pos >= data.len() {
            break;
        }
        let mut obu_size = 0_usize;
        let mut shift = 0_u32;
        let mut ok = false;
        for _ in 0..8 {
            if pos >= data.len() {
                break;
            }
            let byte = data[pos];
            pos += 1;
            obu_size |= ((byte & 0x7F) as usize) << shift;
            if (byte & 0x80) == 0 {
                ok = true;
                break;
            }
            shift += 7;
        }
        if !ok {
            break;
        }
        i = pos.saturating_add(obu_size);
    }
    false
}

fn inspect_annex_b_nals(data: &[u8], codec: VideoCodec) -> (bool, bool) {
    let mut has_param = false;
    let mut has_idr = false;
    let mut i = 0;
    while i + 3 < data.len() {
        let sc = if i + 3 < data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            4
        } else if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            3
        } else {
            i += 1;
            continue;
        };
        let hdr_idx = i + sc;
        if hdr_idx < data.len() {
            let b = data[hdr_idx];
            match codec {
                VideoCodec::H264 => {
                    let nt = b & 0x1F;
                    if nt == 7 || nt == 8 {
                        has_param = true;
                    } else if nt == 5 {
                        has_idr = true;
                    }
                }
                VideoCodec::Hevc => {
                    let nt = (b >> 1) & 0x3F;
                    if nt == 32 || nt == 33 || nt == 34 {
                        has_param = true;
                    } else if (19..=21).contains(&nt) {
                        has_idr = true;
                    }
                }
                VideoCodec::Av1 => {}
            }
        }
        i += sc;
    }
    (has_param, has_idr)
}

fn param_set_nals(data: &[u8], codec: VideoCodec) -> Vec<(usize, Range<usize>)> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 2 < data.len() {
        if i + 3 < data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1 {
            starts.push((i, 4));
            i += 4;
        } else if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (idx, &(pos, sc)) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).map_or(data.len(), |next| next.0);
        let Some(b) = data[..end].get(pos + sc) else { continue };
        let kind = match codec {
            VideoCodec::H264 => match b & 0x1F {
                7 => Some(1),
                8 => Some(2),
                _ => None,
            },
            VideoCodec::Hevc => ((b >> 1) & 0x3F).checked_sub(32).filter(|k| *k < 3).map(usize::from),
            VideoCodec::Av1 => None,
        };
        if let Some(kind) = kind {
            out.push((kind, pos..end));
        }
    }
    out
}

fn split_param_sets(data: &[u8], nals: &[(usize, Range<usize>)]) -> [Vec<u8>; 3] {
    let mut sets = <[Vec<u8>; 3]>::default();
    for (kind, range) in nals {
        sets[*kind].extend_from_slice(&data[range.clone()]);
    }
    sets
}

#[derive(Default)]
struct ParamSets {
    format: Option<(Option<GUID>, Option<u64>)>,
    announced: [Vec<u8>; 3],
    sent: [Vec<u8>; 3],
}

impl ParamSets {
    fn announced_as(header: Vec<u8>, codec: VideoCodec) -> Self {
        let announced = if codec == VideoCodec::Av1 {
            [header, Vec::new(), Vec::new()]
        } else {
            split_param_sets(&header, &param_set_nals(&header, codec))
        };
        Self { announced, ..Self::default() }
    }

    unsafe fn announced_by(mt: &IMFMediaType, codec: VideoCodec) -> Self {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len = 0_u32;
        let mut header = Vec::new();
        if mt.GetAllocatedBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut ptr, &mut len).is_ok() && !ptr.is_null() {
            header.extend_from_slice(std::slice::from_raw_parts(ptr, len as usize));
            CoTaskMemFree(Some(ptr.cast()));
        }
        let mut sets = Self::announced_as(header, codec);
        sets.format = Some(output_format(mt));
        sets
    }

    fn renegotiated(&mut self, new: Self) {
        let format_changed = self.format.is_some() && self.format != new.format;
        if format_changed {
            *self = new;
        } else {
            if self.format.is_none() {
                self.format = new.format;
            }
            if new.announced.iter().any(|set| !set.is_empty()) {
                self.announced = new.announced;
            }
        }
    }

    fn note_sent(&mut self, data: &[u8], present: &[(usize, Range<usize>)]) {
        for (known, sent) in self.sent.iter_mut().zip(split_param_sets(data, present)) {
            if !sent.is_empty() {
                *known = sent;
            }
        }
    }

    fn complete(&self, data: &mut Vec<u8>, present: &[(usize, Range<usize>)]) {
        let mut at = present.first().map_or(0, |(_, range)| range.start);
        let mut added = 0;
        for (kind, (sent, announced)) in self.sent.iter().zip(&self.announced).enumerate() {
            if let Some((_, range)) = present.iter().rfind(|(k, _)| *k == kind) {
                at = at.max(range.end);
                continue;
            }
            let set = if sent.is_empty() { announced } else { sent };
            if !set.is_empty() {
                data.splice(at + added..at + added, set.iter().copied());
                added += set.len();
            }
        }
    }
}

unsafe fn output_format(mt: &IMFMediaType) -> (Option<GUID>, Option<u64>) {
    (mt.GetGUID(&MF_MT_SUBTYPE).ok(), mt.GetUINT64(&MF_MT_FRAME_SIZE).ok())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::FrameRate;
    use windows::core::HRESULT;
    use windows::Win32::Foundation::{E_FAIL, S_OK};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
    use windows::Win32::Media::MediaFoundation::{
        IMFAttributes, IMFMediaEvent, IMFTransform_Impl, MFT_INPUT_STREAM_INFO, MFT_MESSAGE_TYPE,
        MFT_OUTPUT_STREAM_INFO,
    };

    #[test]
    fn cfr_slot_snaps_jitter_to_exact_120fps_and_preserves_sync_on_stall() {
        let start = 100_000_000_i64;
        let mut last_slot = 0_i64;
        let mut last_rel = 0_i64;
        for i in 1..120_i64 {
            let jitter = if i % 2 == 0 { 22_000 } else { -22_000 };
            let feed = start + ((i * 10_000_000) / 120) + jitter;
            let (slot, rel_pts, abs_pts) = advance_cfr_slot(start, last_slot, feed, 120);
            assert_eq!(slot, i, "jitter within 2.2ms must stay on slot {i}");
            assert_eq!(abs_pts - start, rel_pts);
            last_slot = slot;
            last_rel = rel_pts;
        }
        assert_eq!(last_rel, 9_916_666);

        let stall_feed = start + 10_000_000 + 166_666;
        let (slot_after_stall, _, _) = advance_cfr_slot(start, last_slot, stall_feed, 120);
        assert_eq!(slot_after_stall, 122);
    }

    #[test]
    fn picture_slots_are_added_only_when_all_are_busy() {
        assert_eq!(choose_nv12_slot(0b1111, Some(0), 4, 12), SlotChoice::Use(1));
        assert_eq!(choose_nv12_slot(0b0001, Some(0), 4, 12), SlotChoice::Grow);
        assert_eq!(choose_nv12_slot(0, None, 11, 12), SlotChoice::Grow);
        assert_eq!(choose_nv12_slot(0, None, 12, 12), SlotChoice::None);
        assert_eq!(choose_nv12_slot(0b1000, Some(3), 12, 12), SlotChoice::Use(3));
    }

    pub(crate) enum Step {
        Packet(Vec<u8>),
        Timed(i64, Vec<u8>),
        NewType(IMFMediaType, bool),
        NewTypeNoCurrent(IMFMediaType, bool),
    }

    #[windows::core::implement(IMFTransform)]
    pub(crate) struct FakeEncoder {
        steps: std::cell::RefCell<VecDeque<Step>>,
        current: std::cell::RefCell<Option<IMFMediaType>>,
        inputs: std::cell::RefCell<VecDeque<HRESULT>>,
    }

    impl FakeEncoder {
        pub(crate) fn transform(steps: Vec<Step>, current: IMFMediaType, inputs: &[HRESULT]) -> IMFTransform {
            Self {
                steps: std::cell::RefCell::new(steps.into()),
                current: std::cell::RefCell::new(Some(current)),
                inputs: std::cell::RefCell::new(inputs.iter().copied().collect()),
            }
            .into()
        }
    }

    type Answer<T> = windows::core::Result<T>;

    fn not_used<T>() -> Answer<T> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }

    #[allow(non_snake_case)]
    impl IMFTransform_Impl for FakeEncoder_Impl {
        fn GetStreamLimits(&self, _: *mut u32, _: *mut u32, _: *mut u32, _: *mut u32) -> Answer<()> {
            not_used()
        }
        fn GetStreamCount(&self, _: *mut u32, _: *mut u32) -> Answer<()> {
            not_used()
        }
        fn GetStreamIDs(&self, _: u32, _: *mut u32, _: u32, _: *mut u32) -> Answer<()> {
            not_used()
        }
        fn GetInputStreamInfo(&self, _: u32, _: *mut MFT_INPUT_STREAM_INFO) -> Answer<()> {
            not_used()
        }
        fn GetOutputStreamInfo(&self, _: u32) -> Answer<MFT_OUTPUT_STREAM_INFO> {
            Ok(MFT_OUTPUT_STREAM_INFO::default())
        }
        fn GetAttributes(&self) -> Answer<IMFAttributes> {
            not_used()
        }
        fn GetInputStreamAttributes(&self, _: u32) -> Answer<IMFAttributes> {
            not_used()
        }
        fn GetOutputStreamAttributes(&self, _: u32) -> Answer<IMFAttributes> {
            not_used()
        }
        fn DeleteInputStream(&self, _: u32) -> Answer<()> {
            not_used()
        }
        fn AddInputStreams(&self, _: u32, _: *const u32) -> Answer<()> {
            not_used()
        }
        fn GetInputAvailableType(&self, _: u32, _: u32) -> Answer<IMFMediaType> {
            not_used()
        }
        fn GetOutputAvailableType(&self, _: u32, _: u32) -> Answer<IMFMediaType> {
            match self.steps.borrow().front() {
                Some(Step::NewType(mt, _) | Step::NewTypeNoCurrent(mt, _)) => Ok(mt.clone()),
                _ => not_used(),
            }
        }
        fn SetInputType(&self, _: u32, _: Option<&IMFMediaType>, _: u32) -> Answer<()> {
            not_used()
        }
        fn SetOutputType(&self, _: u32, mt: Option<&IMFMediaType>, _: u32) -> Answer<()> {
            match self.steps.borrow_mut().pop_front() {
                Some(Step::NewType(_, true) | Step::NewTypeNoCurrent(_, true)) => {
                    *self.current.borrow_mut() = Some(mt.unwrap().clone());
                }
                _ => return Err(E_FAIL.into()),
            }
            Ok(())
        }
        fn GetInputCurrentType(&self, _: u32) -> Answer<IMFMediaType> {
            not_used()
        }
        fn GetOutputCurrentType(&self, _: u32) -> Answer<IMFMediaType> {
            self.current.borrow().clone().ok_or_else(|| E_FAIL.into())
        }
        fn GetInputStatus(&self, _: u32) -> Answer<u32> {
            not_used()
        }
        fn GetOutputStatus(&self) -> Answer<u32> {
            not_used()
        }
        fn SetOutputBounds(&self, _: i64, _: i64) -> Answer<()> {
            not_used()
        }
        fn ProcessEvent(&self, _: u32, _: Option<&IMFMediaEvent>) -> Answer<()> {
            not_used()
        }
        fn ProcessMessage(&self, _: MFT_MESSAGE_TYPE, _: usize) -> Answer<()> {
            Ok(())
        }
        fn ProcessInput(&self, _: u32, _: Option<&IMFSample>, _: u32) -> Answer<()> {
            self.inputs.borrow_mut().pop_front().unwrap_or(E_FAIL).ok()
        }
        fn ProcessOutput(&self, _: u32, _: u32, out: *mut MFT_OUTPUT_DATA_BUFFER, _: *mut u32) -> Answer<()> {
            let mut steps = self.steps.borrow_mut();
            match steps.front() {
                Some(Step::NewType(..)) => return Err(MF_E_TRANSFORM_STREAM_CHANGE.into()),
                Some(Step::NewTypeNoCurrent(..)) => {
                    *self.current.borrow_mut() = None;
                    return Err(MF_E_TRANSFORM_STREAM_CHANGE.into());
                }
                None => return Err(MF_E_TRANSFORM_NEED_MORE_INPUT.into()),
                Some(Step::Packet(_) | Step::Timed(..)) => {}
            }
            let (time, data) = match steps.pop_front() {
                Some(Step::Packet(data)) => (None, data),
                Some(Step::Timed(time, data)) => (Some(time), data),
                _ => unreachable!(),
            };
            unsafe {
                if let Some(time) = time {
                    (*out).pSample.as_ref().unwrap().SetSampleTime(time)?;
                }
                let buf = (*out).pSample.as_ref().unwrap().GetBufferByIndex(0)?;
                if (buf.GetMaxLength()? as usize) < data.len() {
                    return Err(MF_E_BUFFERTOOSMALL.into());
                }
                let mut ptr = std::ptr::null_mut();
                buf.Lock(&mut ptr, None, None)?;
                std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
                buf.Unlock()?;
                buf.SetCurrentLength(data.len() as u32)
            }
        }
    }

    pub(crate) fn output_type(height: u32, header: &[u8]) -> IMFMediaType {
        unsafe {
            let mt = MFCreateMediaType().unwrap();
            mt.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(1920, height)).unwrap();
            if !header.is_empty() {
                mt.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, header).unwrap();
            }
            mt
        }
    }

    fn drained(codec: VideoCodec, announced: &[u8], steps: Vec<Step>) -> Vec<Vec<u8>> {
        unsafe {
            let first = output_type(1080, announced);
            let mut param_sets = ParamSets::announced_by(&first, codec);
            let mft = FakeEncoder::transform(steps, first, &[]);
            let mut out = Vec::new();
            drain_encoder_outputs(
                &mft,
                codec,
                0,
                0,
                1,
                &mut param_sets,
                &mut Vec::new(),
                &mut VecDeque::new(),
                &mut |_, _| {},
                None,
                &mut out,
            );
            out.iter().map(|p| p.data.to_vec()).collect()
        }
    }

    fn nal(codec: VideoCodec, name: &str, version: u8) -> Vec<u8> {
        let header = match (codec, name) {
            (VideoCodec::H264, "vps") => return Vec::new(),
            (VideoCodec::H264, "sps") => 0x67,
            (VideoCodec::H264, "pps") => 0x68,
            (VideoCodec::H264, "key") => 0x65,
            (VideoCodec::H264, _) => 0x41,
            (_, "vps") => 0x40,
            (_, "sps") => 0x42,
            (_, "pps") => 0x44,
            (_, "key") => 0x26,
            _ => 0x02,
        };
        vec![0, 0, 0, 1, header, 1, version]
    }

    fn packet(codec: VideoCodec, nals: &[(&str, u8)]) -> Vec<u8> {
        nals.iter().flat_map(|&(name, version)| nal(codec, name, version)).collect()
    }

    #[test]
    fn a_key_frame_carries_the_parameter_sets_the_encoder_last_sent() {
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            let whole = |v| [("vps", v), ("sps", v), ("pps", v), ("key", 0)];
            let cases: [(&[(&str, u8)], &[(&str, u8)]); 13] = [
                (&[("key", 0)], &whole(9)),
                (&whole(1), &whole(1)),
                (&[("key", 0)], &whole(1)),
                (&[("sps", 2), ("delta", 0)], &[("sps", 2), ("delta", 0)]),
                (&[("key", 0)], &[("vps", 1), ("sps", 2), ("pps", 1), ("key", 0)]),
                (&[("pps", 3), ("delta", 0)], &[("pps", 3), ("delta", 0)]),
                (&[("key", 0)], &[("vps", 1), ("sps", 2), ("pps", 3), ("key", 0)]),
                (&[("pps", 4), ("key", 0)], &[("vps", 1), ("sps", 2), ("pps", 4), ("key", 0)]),
                (&[("sps", 5), ("key", 0)], &[("vps", 1), ("sps", 5), ("pps", 4), ("key", 0)]),
                (&[("vps", 6), ("pps", 6), ("key", 0)], &[("vps", 6), ("sps", 5), ("pps", 6), ("key", 0)]),
                (&[("vps", 7), ("key", 0)], &[("vps", 7), ("sps", 5), ("pps", 6), ("key", 0)]),
                (&[("delta", 0)], &[("delta", 0)]),
                (&[("key", 0)], &[("vps", 7), ("sps", 5), ("pps", 6), ("key", 0)]),
            ];
            let steps = cases.iter().map(|(sent, _)| Step::Packet(packet(codec, sent))).collect();
            let got = drained(codec, &packet(codec, &whole(9)[..3]), steps);
            assert_eq!(got.len(), cases.len());
            for (i, (got, (_, want))) in got.iter().zip(&cases).enumerate() {
                assert_eq!(*got, packet(codec, want), "{codec:?} packet {i}");
            }
        }
    }

    #[test]
    fn a_stream_change_only_drops_parameter_sets_of_another_format() {
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            let whole = |v| packet(codec, &[("vps", v), ("sps", v), ("pps", v), ("key", 0)]);
            let sets = |v| packet(codec, &[("vps", v), ("sps", v), ("pps", v)]);
            let key = || Step::Packet(packet(codec, &[("key", 0)]));
            let got = drained(
                codec,
                &sets(9),
                vec![
                    Step::Packet(whole(1)),
                    Step::NewType(output_type(1080, &sets(9)), true),
                    key(),
                    Step::NewType(output_type(720, &sets(8)), false),
                    key(),
                    Step::NewType(output_type(720, &sets(8)), true),
                    key(),
                    Step::Packet(whole(2)),
                    key(),
                    Step::NewType(output_type(1080, &[]), true),
                    key(),
                ],
            );
            let bare = packet(codec, &[("key", 0)]);
            assert_eq!(got, [whole(1), whole(1), whole(1), whole(8), whole(2), whole(2), bare], "{codec:?}");

            let no_cur = drained(
                codec,
                &sets(9),
                vec![
                    Step::Packet(whole(1)),
                    Step::NewTypeNoCurrent(output_type(1080, &sets(9)), true),
                    key(),
                    Step::NewTypeNoCurrent(output_type(720, &sets(8)), true),
                    key(),
                ],
            );
            assert_eq!(no_cur, [whole(1), whole(1), whole(8)], "{codec:?} missing current type");
        }
    }

    fn jobs(count: i64) -> Vec<EncodeJob> {
        unsafe {
            let mut device = None;
            D3D11CreateDevice(
                None,
                windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .unwrap();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: 64,
                Height: 64,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut tex = None;
            device.unwrap().CreateTexture2D(&desc, None, Some(&mut tex)).unwrap();
            let tex = tex.unwrap();
            (0..count)
                .map(|n| EncodeJob {
                    tex: SendTex(tex.clone()),
                    slot: Some(n as usize),
                    pool_epoch: 0,
                    cfr_rel_pts: n * 166_666,
                    abs_pts: n * 166_666,
                    nominal_dur: 166_666,
                })
                .collect()
        }
    }

    #[derive(Default)]
    struct WorkerRun {
        steps: Vec<Step>,
        ev_gen: Option<IMFMediaEventGenerator>,
        stop: Arc<AtomicBool>,
        slots: Arc<SlotUses>,
        lost: Arc<AtomicU32>,
        force_idr: Arc<AtomicBool>,
    }

    impl WorkerRun {
        fn feed(&self, job_tx: &mpsc::SyncSender<EncodeJob>, count: i64) {
            for job in jobs(count) {
                self.slots.take(job.slot.unwrap());
                assert!(job_tx.try_send(job).is_ok());
            }
        }

        fn run(self, job_rx: mpsc::Receiver<EncodeJob>, inputs: &[HRESULT]) -> Vec<EncodedPacket> {
            let send_mft = SendMft {
                mft: FakeEncoder::transform(self.steps, output_type(64, &[]), inputs),
                is_async: self.ev_gen.is_some(),
                ev_gen: self.ev_gen,
                codec: VideoCodec::H264,
                param_sets: ParamSets::default(),
                pkt_scratch: Vec::new(),
            };
            let (pkt_tx, pkt_rx) = mpsc::channel();
            run_encode_worker(
                send_mft,
                job_rx,
                pkt_tx,
                self.slots,
                Arc::default(),
                self.stop,
                self.force_idr,
                self.lost,
                0,
                4,
                120,
                false,
                17,
                30_000_000,
                60,
            );
            pkt_rx.iter().collect()
        }
    }

    fn run_worker(inputs: &[HRESULT], ev_gen: Option<IMFMediaEventGenerator>, stop: Arc<AtomicBool>) -> (bool, u32) {
        let run = WorkerRun { ev_gen, stop, ..Default::default() };
        let (lost, force_idr) = (run.lost.clone(), run.force_idr.clone());
        let (job_tx, job_rx) = mpsc::sync_channel(inputs.len());
        run.feed(&job_tx, inputs.len() as i64);
        drop(job_tx);
        run.run(job_rx, inputs);
        (force_idr.load(Ordering::Acquire), lost.load(Ordering::Acquire))
    }

    #[test]
    fn only_a_key_frame_that_did_not_reach_the_encoder_is_asked_for_again() {
        let run = |inputs: &[HRESULT]| run_worker(inputs, None, Arc::default());
        assert_eq!(run(&[E_FAIL]), (true, 1));
        assert_eq!(run(&[E_FAIL, E_FAIL]), (true, 2));
        assert_eq!(run(&[E_FAIL, S_OK]), (false, 1));
        assert_eq!(run(&[S_OK, E_FAIL]), (false, 1));
    }

    #[windows::core::implement(IMFMediaEventGenerator)]
    struct FakeEvents(windows::Win32::Media::MediaFoundation::IMFMediaEventQueue);

    #[allow(non_snake_case)]
    impl windows::Win32::Media::MediaFoundation::IMFMediaEventGenerator_Impl for FakeEvents_Impl {
        fn GetEvent(
            &self,
            flags: windows::Win32::Media::MediaFoundation::MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
        ) -> Answer<IMFMediaEvent> {
            unsafe { self.0.GetEvent(flags.0) }
        }
        fn BeginGetEvent(
            &self,
            _: Option<&windows::Win32::Media::MediaFoundation::IMFAsyncCallback>,
            _: Option<&windows::core::IUnknown>,
        ) -> Answer<()> {
            not_used()
        }
        fn EndGetEvent(&self, _: Option<&windows::Win32::Media::MediaFoundation::IMFAsyncResult>) -> Answer<IMFMediaEvent> {
            not_used()
        }
        fn QueueEvent(&self, _: u32, _: *const GUID, _: HRESULT, _: *const windows::core::PROPVARIANT) -> Answer<()> {
            not_used()
        }
    }

    #[test]
    fn a_picture_waits_for_a_late_encoder_but_not_forever_and_not_after_a_stop() {
        assert!(ensure_mf_started());
        let run = |asks_after: Option<u64>, stops_after: Option<u64>| unsafe {
            let queue = windows::Win32::Media::MediaFoundation::MFCreateEventQueue().unwrap();
            let events: IMFMediaEventGenerator = FakeEvents(queue.clone()).into();
            let stop = Arc::new(AtomicBool::new(false));
            let (stopper, queue) = (stop.clone(), SendQueue(queue));
            let helper = thread::spawn(move || {
                let queue = queue;
                if let Some(ms) = asks_after {
                    thread::sleep(std::time::Duration::from_millis(ms));
                    let kind = METransformNeedInput.0 as u32;
                    queue.0.QueueEventParamVar(kind, &GUID::zeroed(), S_OK, std::ptr::null()).unwrap();
                }
                if let Some(ms) = stops_after {
                    thread::sleep(std::time::Duration::from_millis(ms));
                    stopper.store(true, Ordering::Release);
                }
            });
            let began = std::time::Instant::now();
            let lost = run_worker(&[S_OK], Some(events), stop).1;
            helper.join().unwrap();
            (lost, began.elapsed().as_millis())
        };
        assert_eq!(run(Some(300), None).0, 0);
        let (lost, took) = run(None, None);
        assert!(lost == 1 && (900..10_000).contains(&took), "{lost} lost after {took} ms");
        assert!((0..5).any(|_| run(None, Some(100)).1 < 700));
    }

    #[test]
    fn a_stalled_encoder_keeps_its_pictures_until_they_really_come_out() {
        assert!(ensure_mf_started());
        unsafe {
            let queue = windows::Win32::Media::MediaFoundation::MFCreateEventQueue().unwrap();
            let picture = |n: i64| Step::Timed(n * 166_666, packet(VideoCodec::H264, &[("delta", 0)]));
            let run = WorkerRun {
                steps: vec![picture(0), picture(1)],
                ev_gen: Some(FakeEvents(queue.clone()).into()),
                ..Default::default()
            };
            let (job_tx, job_rx) = mpsc::sync_channel(3);
            run.feed(&job_tx, 3);
            let (slots, lost, queue) = (run.slots.clone(), run.lost.clone(), SendQueue(queue));
            let helper = thread::spawn(move || {
                let queue = queue;
                let send = |kind: i32| queue.0.QueueEventParamVar(kind as u32, &GUID::zeroed(), S_OK, std::ptr::null()).unwrap();
                let seen = |ms: u64, expected: (u32, u32)| {
                    thread::sleep(std::time::Duration::from_millis(ms));
                    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
                    loop {
                        let state = (slots.free() & 0b111, lost.load(Ordering::Acquire));
                        if state == expected || std::time::Instant::now() >= until {
                            return state;
                        }
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                };
                send(METransformNeedInput.0);
                send(METransformNeedInput.0);
                let mut states = vec![seen(1_500, (0b100, 1))];
                for expected in [(0b101, 1), (0b111, 1)] {
                    send(METransformHaveOutput.0);
                    states.push(seen(0, expected));
                }
                drop(job_tx);
                states
            });
            let packets = run.run(job_rx, &[S_OK, S_OK]);
            assert_eq!(helper.join().unwrap(), [(0b100, 1), (0b101, 1), (0b111, 1)]);
            assert_eq!(packets.iter().map(|p| p.pts_100ns).collect::<Vec<_>>(), [0, 166_666]);
        }
    }

    #[test]
    fn an_output_only_finishes_its_own_picture_and_the_skipped_ones_before_it() {
        let mut inside: VecDeque<InFlight> = (0..6)
            .map(|n| InFlight { slot: Some(n), pool_epoch: 0, abs_pts: 1_000_000 + n as i64 * 83_333 })
            .collect();
        let mut take = |at: Option<i64>| {
            let mut finished = Vec::new();
            let own = take_finished(&mut inside, at, &mut |p, skipped| finished.push((p.slot.unwrap(), skipped)));
            (own, finished)
        };
        assert_eq!(take(Some(900_000)), (None, vec![]));
        assert_eq!(take(Some(1_000_000)), (Some(1_000_000), vec![(0, false)]));
        assert_eq!(take(Some(1_000_000)), (None, vec![]));
        assert_eq!(take(Some(1_249_990)), (Some(1_249_999), vec![(1, true), (2, true), (3, false)]));
        assert_eq!(take(Some(9_000_000)), (None, vec![]));
        assert_eq!(take(Some(1_375_000)), (None, vec![]));
        assert_eq!(take(None), (Some(1_333_332), vec![(4, false)]));
        assert_eq!(take(Some(1_456_665)), (Some(1_416_665), vec![(5, false)]));
        assert_eq!(take(None), (None, vec![]));
    }

    #[test]
    fn an_encoder_that_stays_silent_is_opened_again() {
        let secs = |s: i64| s * 10_000_000;
        let mut silent = SilentEncoder::default();
        assert!(!silent.note(secs(1), 0, false) && !silent.note(secs(100), 1, false));
        assert!(!silent.note(secs(104), 1, false) && !silent.note(secs(104), 1, true));
        assert!(!silent.note(secs(110), 1, false) && !silent.note(secs(114), 0, false));
        assert!(silent.note(secs(115), 0, false));
    }

    #[test]
    fn an_encoder_that_refuses_every_picture_is_opened_again() {
        let mut silent = SilentEncoder::default();
        let reopened = (0..10).find(|second| {
            let (_, missed) = run_worker(&[E_FAIL; 3], None, Arc::default());
            assert_eq!(missed, 3);
            silent.note(second * 10_000_000 + 1, missed, false)
        });
        assert_eq!(reopened, Some(5));
    }

    struct SendQueue(windows::Win32::Media::MediaFoundation::IMFMediaEventQueue);
    unsafe impl Send for SendQueue {}

    #[test]
    fn automatic_eco_mode_looks_at_the_speed_of_the_chosen_codec() {
        let mut hw = HardwareInfo { supports_hevc: true, ..Default::default() };
        hw.set_encode_budgets(EncodeBudgets { h264: 250_000_000, hevc: 100_000_000, av1: 0 });
        let eco = |codec, hw: &HardwareInfo| is_eco_active(&AppConfig { codec, ..Default::default() }, hw);
        assert!(eco(VideoCodec::Hevc, &hw));
        assert_eq!(eco(VideoCodec::H264, &hw), eco(VideoCodec::H264, &HardwareInfo::default()));
    }

    #[test]
    fn the_highest_rate_comes_from_the_speed_of_the_chosen_codec() {
        use VideoCodec::*;
        let mut hw = HardwareInfo { supports_hevc: true, encode_budget_pixels_per_sec: 246_000_000, ..Default::default() };
        let most = |hw: &HardwareInfo, res, codec| hw.max_budget_fps_for(res, codec, (1920, 1080));
        assert_eq!([H264, Hevc].map(|codec| hw.encode_budget_for(codec)), [246_000_000; 2]);
        hw.set_encode_budgets(EncodeBudgets { h264: 250_000_000, hevc: 380_000_000, av1: 0 });
        assert_eq!(hw.encode_budget_pixels_per_sec, 380_000_000);
        assert_eq!([H264, Hevc, Av1].map(|codec| most(&hw, Resolution::P1080, codec)), [Some(120), Some(146), None]);
        assert_eq!([H264, Hevc].map(|codec| most(&hw, Resolution::P720, codec)), [Some(217), Some(240)]);
        assert_eq!(most(&hw, Resolution::Native, H264), Some(120));
        hw.set_encode_budgets(EncodeBudgets { h264: 247_800_000, hevc: 417_916_702, av1: 1_000_000_000 });
        assert_eq!([H264, Hevc, Av1].map(|codec| most(&hw, Resolution::P1080, codec)), [Some(120), Some(161), Some(240)]);
        hw.set_encode_budgets(EncodeBudgets { h264: 110 * 1920 * 1080, hevc: 380_000_000, av1: 0 });
        assert_eq!(most(&hw, Resolution::P1080, H264), Some(112));
        hw.set_encode_budgets(EncodeBudgets { h264: 250_000_000, hevc: 380_000_000, av1: 0 });
        hw.has_hevc_decoder = false;
        hw.set_encode_budgets(hw.encode_budgets);
        assert_eq!(hw.encode_budget_pixels_per_sec, 250_000_000);
        hw.limit_encode_budget(20_000_000);
        assert_eq!((hw.encode_budget_for(Hevc), most(&hw, Resolution::P1080, Hevc)), (20_000_000, Some(9)));
        assert_eq!(most(&HardwareInfo::default(), Resolution::P1080, H264), None);
    }

    #[test]
    fn the_chosen_quality_reaches_the_encoder() {
        let qp = |cqp_qp| encoder_qp(&AppConfig { cqp_qp, ..AppConfig::default() });
        assert_eq!([10, 11, 12, 13, 14, 19, 32].map(qp), [8, 9, 10, 11, 12, 17, 30]);
        assert_eq!(packed_qp(17), 17 | 15 << 16 | 17 << 32 | 18 << 48);
        assert_eq!(packed_qp(17) as u16, 17);
        let cap = |cqp_qp, w, h, fps| {
            scaled_cqp_cap_bps(w, h, fps, &AppConfig { cqp_qp, ..AppConfig::default() }) / 1_000_000
        };
        assert_eq!([14, 19, 28].map(|qp| cap(qp, 1920, 1080, 60)), [60; 3]);
        assert_eq!([30, 60, 120].map(|fps| cap(19, 1920, 1080, fps)), [35, 60, 111]);
        assert_eq!((cap(19, 1920, 1080, 240), cap(19, 3840, 2160, 240)), (168, 220));
        assert_eq!(cap(10, 1920, 1080, 60), 95);
    }

    #[test]
    fn a_custom_rate_steps_down_in_stages_and_keeps_key_frames_close() {
        let steps = |fps: u32| {
            let mut all = vec![fps];
            while FpsControl::below(fps, all[all.len() - 1]) != all[all.len() - 1] {
                all.push(FpsControl::below(fps, all[all.len() - 1]));
            }
            all
        };
        for fps in [240, 180, 165, 145] {
            assert_eq!(steps(fps), [fps, 144, 120, 60]);
            assert_eq!(rates_to_open(fps), [fps, 144, 120, 60]);
        }
        for fps in [144, 121] {
            assert_eq!(steps(fps), [fps, 120, 60]);
            assert_eq!(rates_to_open(fps), [fps, 120, 60]);
        }
        assert_eq!((steps(120), steps(90), steps(75)), (vec![120, 60], vec![90, 60, 45], vec![75, 60]));
        for fps in [15, 24, 50, 60] {
            assert_eq!(steps(fps), [fps]);
        }
        assert_eq!([15, 60, 90, 120].map(rates_to_open), [[15], [60], [90], [120]]);
        assert_eq!([15, 24, 60, 90, 120, 144, 240].map(|fps| gop_frames_for(fps, 2)), [30, 48, 120, 120, 120, 144, 240]);
        let mut control = FpsControl::default();
        control.opened(240, 240, 0);
        let rates: Vec<u32> = (3..19).filter_map(|s| control.note(s * FpsControl::SECOND, 100)).map(|_| 0).collect();
        assert_eq!((rates.len(), control.active_fps()), (3, 60));
    }

    #[test]
    fn the_monitors_gpu_comes_first_and_then_the_one_that_worked() {
        assert_eq!(gpu_order(&[(7, true)], None), [0]);
        assert_eq!(gpu_order(&[(7, false), (8, true)], None), [1, 0]);
        assert_eq!(gpu_order(&[(7, true), (8, false), (9, false)], None), [0, 1, 2]);
        assert_eq!(gpu_order(&[(7, true), (8, false), (9, false)], Some(9)), [2, 0, 1]);
        assert_eq!(gpu_order(&[(7, false), (8, false)], Some(5)), [0, 1]);
    }

    #[test]
    fn a_gpu_works_only_with_an_encoder_and_a_picture() {
        let best = |gpus: &[(bool, bool)]| {
            best_opened(gpus.iter().enumerate(), |g| *g.1).map(|((n, _), works)| (n, works))
        };
        assert_eq!(best(&[(false, true), (true, false)]), Some((1, false)));
        assert_eq!(best(&[(false, true), (true, false), (true, true)]), Some((2, true)));
        assert_eq!(best(&[(true, false), (true, false)]), Some((0, false)));
        assert_eq!(best(&[(true, false), (false, true)]), Some((0, false)));
        assert_eq!(best(&[(false, true), (false, false)]), Some((0, false)));
        assert_eq!(best(&[]), None);
        let mut tried = 0;
        best_opened([(true, true), (true, true)].iter().inspect(|_| tried += 1), |g| **g);
        assert_eq!(tried, 1);
    }

    #[test]
    fn a_second_gpu_without_a_picture_records_nothing() {
        let second = 10_000_000;
        let mut never = BlindWatch::default();
        for now in 0..600 {
            assert_eq!(never.look(now * second, now % 2 == 0, false, false), Sight::NothingYet);
        }
        let mut lost = BlindWatch::default();
        assert_eq!(lost.look(0, true, true, true), Sight::Clear);
        assert_eq!(lost.look(second, false, false, true), Sight::Clear);
        assert_eq!(lost.look(6 * second - 1, false, false, true), Sight::Clear);
        for now in 6..600 {
            assert_eq!(lost.look(now * second, false, false, true), Sight::Lost);
        }
        let mut back = BlindWatch::default();
        assert_eq!(back.look(second, false, false, true), Sight::Clear);
        assert_eq!(back.look(5 * second, true, true, true), Sight::Clear);
        assert_eq!(back.look(7 * second, false, false, true), Sight::Clear);
        assert_eq!(back.look(11 * second, false, false, true), Sight::Clear);
    }

    #[test]
    fn a_capture_that_opens_again_without_a_picture_is_still_lost() {
        let second = 10_000_000;
        let mut watch = BlindWatch::default();
        for now in 0..600 {
            assert_eq!(watch.look(now * second, true, now == 0, true), Sight::Clear, "a still screen");
        }
        assert_eq!(watch.look(600 * second, false, false, true), Sight::Clear);
        for now in 601..605 {
            assert_eq!(watch.look(now * second, now % 2 == 0, false, true), Sight::Clear);
        }
        for now in 605..700 {
            assert_eq!(watch.look(now * second, now % 2 == 0, false, true), Sight::Lost);
        }
        assert_eq!(watch.look(700 * second, true, true, true), Sight::Clear);
        assert_eq!(watch.look(900 * second, true, false, true), Sight::Clear);
    }

    #[test]
    fn the_monitors_gpu_gets_another_try_after_ten_minutes() {
        let since = std::time::Instant::now();
        let after = |secs| since + std::time::Duration::from_secs(secs);
        let working = WorkingGpu { shown_on: 7, luid: 8, since };
        assert_eq!(working.luid_for(7, after(599)), Some(8));
        assert_eq!(working.luid_for(7, after(600)), None);
        assert_eq!(working.luid_for(9, after(1)), None);
    }

    #[test]
    fn the_vendor_of_an_encoder_is_read_from_its_text() {
        for (text, id) in [
            ("VEN_8086", 0x8086),
            ("ven_10de", 0x10DE),
            (" VEN_1002 ", 0x1002),
            ("VEN_QCOM", 0),
            ("8086", 0),
            ("", 0),
            ("VEN_", 0),
            ("\u{e9}\u{e9}\u{e9}", 0),
        ] {
            assert_eq!(encoder_vendor_id(text), id, "{text:?}");
        }
    }

    #[test]
    fn the_shown_gpu_is_the_one_that_records() {
        let gpu = |name: &str, vendor_id, monitors: &[(isize, &str)]| Gpu {
            adapter: None,
            luid: 1,
            name: name.to_owned(),
            vendor_id,
            vram_mb: 128,
            monitors: monitors.iter().map(|m| (m.0, m.1.to_owned())).collect(),
        };
        let intel = gpu("Intel(R) UHD Graphics", 0x8086, &[(5, "1920x1080")]);
        let nvidia = gpu("NVIDIA GeForce MX330", 0x10DE, &[]);
        let mut info = HardwareInfo::default();
        info.name_gpu(&intel);
        assert_eq!((info.gpu_name.as_str(), info.encoder_backend.as_str()), ("Intel(R) UHD Graphics", "Intel QuickSync"));
        assert_eq!(info.native_encoder(), EncoderPreference::Qsv);
        assert_eq!(intel.describe(), "Intel(R) UHD Graphics, vendor 0x8086, 128 MB, 1920x1080");
        assert!(nvidia.describe().ends_with("no monitor"));
        let monitor = Some(HMONITOR(5 as *mut _));
        assert!(intel.shows(monitor) && !nvidia.shows(monitor) && !intel.shows(None));
    }

    #[test]
    fn high_fps_tuning_enables_pipelining_and_speed_preset() {
        let cfg = AppConfig::default();
        assert!(!tuning_for(GpuVendor::Amd, VideoCodec::Hevc, &cfg, false, 120).low_latency);
        assert!(tuning_for(GpuVendor::Amd, VideoCodec::Hevc, &cfg, false, 60).low_latency);
        let speed = |codec, fps| quality_vs_speed_for(GpuVendor::Amd, codec, fps, false);
        assert!(speed(VideoCodec::Hevc, 120) <= 15);
        assert_eq!((speed(VideoCodec::Hevc, 60), speed(VideoCodec::Hevc, 90)), (75, 75));
        assert_eq!((speed(VideoCodec::H264, 60), speed(VideoCodec::H264, 90)), (50, 10));
        assert!(!tuning_for(GpuVendor::Amd, VideoCodec::H264, &cfg, false, 90).low_latency);
        let eco = |fps| quality_vs_speed_for(GpuVendor::Amd, VideoCodec::H264, fps, true);
        assert_eq!((eco(60), eco(90)), (25, 10));
        assert_eq!(quality_vs_speed_for(GpuVendor::Nvidia, VideoCodec::H264, 90, false), 75);
        assert_eq!(nv12_pool_size_for(1920, 1080), 12);
    }

    #[test]
    #[ignore]
    fn live_closing_capture_frees_its_memory() {
        let hw = detect_hardware();
        let cfg = AppConfig {
            codec: if hw.supports_hevc {
                VideoCodec::Hevc
            } else {
                VideoCodec::H264
            },
            encoder_preference: hw.native_encoder(),
            fps: FrameRate::Fps60,
            ..AppConfig::default()
        };
        let committed = || crate::win_ffi::current_process_memory_stats().commit_mb;
        let mut after = Vec::new();
        for _ in 0..12 {
            let mut pipe = GpuCapturePipeline::open(&cfg, &hw).expect("capture did not open");
            for _ in 0..25 {
                let _ = pipe.capture_and_encode_frame();
                std::thread::sleep(std::time::Duration::from_millis(16));
            }
            drop(pipe);
            after.push(committed());
        }
        println!("committed MB after each close: {after:.0?}");
        assert!(after[11] - after[1] < 40.0);
    }

    #[test]
    #[ignore]
    fn live_native_picture_keeps_its_frame_rate_at_every_screen_size() {
        let mut hw = detect_hardware();
        hw.set_encode_budgets(probe_encode_budgets(&hw, &|| false));
        println!("budget {} Mpix/s", hw.encode_budget_pixels_per_sec / 1_000_000);
        let _timer_guard = crate::win_ffi::TimerPeriodGuard::acquire_1ms();
        crate::win_ffi::boost_current_thread_priority();
        let mut failed = Vec::new();
        for (size, fps) in [
            ((1920, 1080), FrameRate::Fps60),
            ((2560, 1440), FrameRate::Fps60),
            ((5120, 1440), FrameRate::Fps60),
        ] {
            let cfg = AppConfig {
                resolution: Resolution::Native,
                fps,
                ..AppConfig::default()
            };
            let mut hw = hw.clone();
            let mut pipe = GpuCapturePipeline::open_with_target_hint(&cfg, &hw, None, Some(size), None)
                .expect("capture did not open");
            let step = std::time::Duration::from_secs_f64(1.0 / pipe.fps as f64);
            let mut pts = Vec::new();
            let mut start = std::time::Instant::now();
            let mut next = start;
            while start.elapsed().as_secs_f32() < 11.0 {
                if let Some(Overload { reached_pixels_per_sec: rate, .. }) = pipe.overload.take() {
                    println!("  {}x{} was too much, reached {} Mpix/s", pipe.width, pipe.height, rate / 1_000_000);
                    hw.limit_encode_budget(rate);
                    drop(pipe);
                    pipe = GpuCapturePipeline::open_with_target_hint(&cfg, &hw, None, Some(size), None)
                        .expect("capture did not open");
                    pts.clear();
                    start = std::time::Instant::now();
                    next = start;
                }
                pts.extend(
                    pipe.capture_and_encode_frame()
                        .iter()
                        .filter(|p| p.track == PacketTrack::Video)
                        .map(|p| p.pts_100ns),
                );
                next += step;
                while std::time::Instant::now() < next {
                    std::thread::sleep(std::time::Duration::from_micros(500));
                }
            }
            let got = pts.len() as f64 / start.elapsed().as_secs_f64();
            let gap = pts.windows(2).map(|w| (w[1] - w[0]) / 10_000).max().unwrap_or(0);
            println!(
                "{}x{} {} fps: encoder={} video {}x{} at {} fps, got {got:.1} fps, longest gap {gap} ms, {} dropped",
                size.0,
                size.1,
                fps.as_u32(),
                pipe.has_encoder,
                pipe.width,
                pipe.height,
                pipe.fps,
                pipe.dropped_frames
            );
            if got < pipe.fps as f64 * 0.95 {
                failed.push((size, fps, got));
            }
        }
        assert!(failed.is_empty(), "too slow: {failed:?}");
    }

    #[test]
    #[ignore]
    fn live_a_recording_keeps_one_size_when_the_picture_changes() {
        let hw = detect_hardware();
        for (resolution, codec) in [
            (Resolution::Native, VideoCodec::H264),
            (Resolution::Native, VideoCodec::Hevc),
            (Resolution::P720, VideoCodec::Hevc),
        ] {
            let cfg = AppConfig { resolution, codec, stretch_to_16_9: true, ..AppConfig::default() };
            let locked = Some((1920, 1080));
            let mut packets = Vec::new();
            let record = |pipe: &mut GpuCapturePipeline, packets: &mut Vec<EncodedPacket>| {
                for _ in 0..40 {
                    packets.extend(pipe.capture_and_encode_frame());
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
            };
            for source in [(1920, 1080), (1280, 960)] {
                let mut pipe = GpuCapturePipeline::open_with_target_hint(&cfg, &hw, None, Some(source), locked)
                    .expect("capture did not open");
                assert_eq!((pipe.width, pipe.height), (1920, 1080));
                assert_eq!(pipe.shrunk_from(), None);
                record(&mut pipe, &mut packets);
                unsafe { pipe.rebuild_video_processor_for_input(1280, 960) };
                assert!(!pipe.wants_new_size());
                record(&mut pipe, &mut packets);
                unsafe { pipe.rebuild_video_processor_for_input(1280, 960) };
                pipe.lock_size(false);
                assert!(pipe.wants_new_size(), "{resolution:?} stays at the recording size");
            }
            let keys = packets.iter().filter(|p| p.is_idr_keyframe && p.track == PacketTrack::Video).count();
            assert!(keys >= 2, "{keys} keyframes");
            assert_eq!(crate::remuxer::split_on_format_change(&packets, codec).len(), 0, "{resolution:?} {codec:?}");
            assert_eq!(crate::remuxer::stream_dimensions(&packets, codec), locked);
        }
    }

    #[test]
    #[ignore]
    fn live_a_still_window_gives_a_picture_again_when_reopened() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_POPUP, WS_VISIBLE,
        };
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE,
                windows::core::w!("STATIC"),
                windows::core::w!("Rewind still window test"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                400,
                300,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .unwrap();
            let device = device.unwrap();
            let mut results = Vec::new();
            for _ in 0..3 {
                let began = std::time::Instant::now();
                let mut wgc = WgcCapture::open_for_window(&device, window.0 as isize).unwrap();
                let opened = began.elapsed();
                let mut frames = 0;
                while began.elapsed().as_millis() < 700 {
                    frames += wgc.capture_latest(|_| true).0 as u32;
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                results.push((opened, frames));
            }
            let _ = DestroyWindow(window);
            println!("opened in, pictures: {results:?}");
            assert!(results.iter().all(|r| (1..10).contains(&r.1)), "{results:?}");
        }
    }

    #[test]
    #[ignore]
    fn live_1080p120_steady_fps() {
        let hw = detect_hardware();
        let cfg = AppConfig {
            codec: if hw.supports_hevc {
                VideoCodec::Hevc
            } else {
                VideoCodec::H264
            },
            encoder_preference: hw.native_encoder(),
            rate_control: RateControl::Cqp,
            cqp_qp: 22,
            resolution: Resolution::P1080,
            fps: FrameRate::Fps120,
            capture_sharpen: crate::config::SharpenLevel::Off,
            ..AppConfig::default()
        };
        let mut pipe = GpuCapturePipeline::open_inner(&cfg, &hw, None, true, None, None)
            .expect("GpuCapturePipeline open failed");
        let _timer_guard = crate::win_ffi::TimerPeriodGuard::acquire_1ms();
        crate::win_ffi::boost_current_thread_priority();
        let timer = crate::win_ffi::HighResTimer::new();

        for _ in 0..12 {
            let _ = pipe.capture_and_encode_frame();
            std::thread::sleep(std::time::Duration::from_millis(8));
        }

        let mut pts_list: Vec<i64> = Vec::with_capacity(420);
        let mut origin = qpc_now_100ns();
        let mut count = 0_u64;
        let mut overshoot_ema = 2_000_i64;
        let interval = 10_000_000_i64 / 120;
        let run_start = std::time::Instant::now();
        while run_start.elapsed().as_secs_f32() < 3.0 {
            for p in pipe.capture_and_encode_frame() {
                if p.track == PacketTrack::Video {
                    pts_list.push(p.pts_100ns);
                }
            }
            count += 1;
            let now = qpc_now_100ns();
            let mut target = origin + (((count as i128) * 10_000_000) / 120) as i64;
            if target <= now - interval * 4 || target > now + interval * 4 {
                origin = now;
                count = 0;
                target = now;
            }
            let rem = target - qpc_now_100ns();
            let guard = overshoot_ema.clamp(800, 2_200);
            if rem > guard + 500 {
                let s = rem - guard;
                let before = qpc_now_100ns();
                if let Some(t) = &timer {
                    t.wait_100ns(s);
                } else {
                    std::thread::sleep(std::time::Duration::from_micros((s / 10) as u64));
                }
                let actual = qpc_now_100ns() - before;
                overshoot_ema = (overshoot_ema * 7 + (actual - s).clamp(0, 4_000)) / 8;
            }
            while qpc_now_100ns() < target {
                std::hint::spin_loop();
            }
        }
        let elapsed = run_start.elapsed().as_secs_f64();
        let achieved = pts_list.len() as f64 / elapsed;
        let mut drops = 0_usize;
        let mut max_gap_ms = 0.0_f64;
        for w in pts_list.windows(2) {
            let dt_ms = (w[1] - w[0]) as f64 / 10_000.0;
            if dt_ms > 12.0 {
                drops += 1;
            }
            if dt_ms > max_gap_ms {
                max_gap_ms = dt_ms;
            }
        }
        println!(
            "live_1080p120: frames={} elapsed={:.3}s achieved_fps={:.2} drops={} max_gap={:.2}ms internal_drops={}",
            pts_list.len(),
            elapsed,
            achieved,
            drops,
            max_gap_ms,
            pipe.dropped_frames
        );
        assert!(
            achieved >= 119.0,
            "expected >=119.0 fps, got {achieved:.2} fps (drops={drops})"
        );
    }

    #[test]
    fn amd_rdna3_vendor_tuning_and_codec_fallback_chain() {
        assert_eq!(classify_vendor(0x1002), GpuVendor::Amd);
        let cfg = AppConfig::default();
        let tuning = tuning_for(GpuVendor::Amd, VideoCodec::Hevc, &cfg, false, 60);
        assert_eq!(tuning.b_frames, 0);
        assert!(!tuning.spatial_aq);

        let hw_all = HardwareInfo {
            supports_av1: true,
            supports_hevc: true,
            supports_h264: true,
            ..HardwareInfo::default()
        };
        assert_eq!(
            codec_fallback_chain(VideoCodec::Av1, &hw_all),
            vec![VideoCodec::Av1, VideoCodec::Hevc, VideoCodec::H264]
        );
        assert_eq!(
            codec_fallback_chain(VideoCodec::Hevc, &hw_all),
            vec![VideoCodec::Hevc, VideoCodec::H264]
        );
        assert_eq!(
            codec_fallback_chain(VideoCodec::H264, &hw_all),
            vec![VideoCodec::H264]
        );
    }

    #[test]
    fn av1_obu_sequence_header_detected_as_keyframe() {
        // OBU_TEMPORAL_DELIMITER (type=2, has_size=1, size=0) followed by OBU_SEQUENCE_HEADER (type=1, has_size=1, size=2)
        let kf = [0x12, 0x00, 0x0A, 0x02, 0x00, 0x00];
        assert!(has_av1_sequence_header(&kf));
        // OBU_FRAME (type=6, has_size=1, size=2) without sequence header
        let non_kf = [0x32, 0x02, 0x00, 0x00];
        assert!(!has_av1_sequence_header(&non_kf));
    }

    struct Bench {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        vdev: ID3D11VideoDevice,
        vctx: ID3D11VideoContext,
        venum: ID3D11VideoProcessorEnumerator,
        vp: ID3D11VideoProcessor,
        pool: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
        size: u32,
    }

    impl Bench {
        fn new(size: u32) -> Option<Self> {
            Self::from_height(size, size)
        }

        fn from_height(in_h: u32, size: u32) -> Option<Self> {
            unsafe {
                let (mut device, mut context) = (None, None);
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .ok()?;
                let (device, context) = (device?, context?);
                let vdev: ID3D11VideoDevice = device.cast().ok()?;
                let vctx: ID3D11VideoContext = context.cast().ok()?;
                let (venum, vp, pool) = create_nv12_video_processor(
                    &device, &vdev, &vctx, size, in_h, size, size, 60, true, false,
                )
                .ok()?;
                Some(Self { device, context, vdev, vctx, venum, vp, pool, size })
            }
        }

        fn solid(&self, bgra: [u8; 4]) -> ID3D11Texture2D {
            self.texture(self.size, &bgra.repeat((self.size * self.size) as usize))
        }

        fn texture(&self, height: u32, pixels: &[u8]) -> ID3D11Texture2D {
            self.texture_of((self.size, height), DXGI_FORMAT_B8G8R8A8_UNORM, pixels)
        }

        fn texture_of(&self, (width, height): (u32, u32), format: DXGI_FORMAT, pixels: &[u8]) -> ID3D11Texture2D {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let data = windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: pixels.len() as u32 / height,
                SysMemSlicePitch: 0,
            };
            let mut texture = None;
            unsafe { self.device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) }.unwrap();
            texture.unwrap()
        }

        fn convert(&self, src: &ID3D11Texture2D) -> [u8; 3] {
            let half = self.size as usize / 2;
            self.convert_at(src, &[(half, half)])[0]
        }

        fn convert_at(
            &self,
            src: &ID3D11Texture2D,
            spots: &[(usize, usize)],
        ) -> Vec<[u8; 3]> {
            unsafe {
                let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                let mut view = None;
                self.vdev
                    .CreateVideoProcessorInputView(src, &self.venum, &in_desc, Some(&mut view))
                    .unwrap();
                blt_bgra_to_nv12(&self.vctx, &self.vp, &view.unwrap(), &self.pool[0].1).unwrap();
            }
            self.read(spots)
        }

        fn read(&self, spots: &[(usize, usize)]) -> Vec<[u8; 3]> {
            self.mapped(&self.pool[0].0, |at| {
                let yuv = |&(x, y): &(usize, usize)| {
                    let chroma = self.size as usize + y / 2;
                    [at(x, y), at(x & !1, chroma), at((x & !1) + 1, chroma)]
                };
                spots.iter().map(yuv).collect()
            })
        }

        fn mapped<T>(&self, texture: &ID3D11Texture2D, read: impl FnOnce(&dyn Fn(usize, usize) -> u8) -> T) -> T {
            use windows::Win32::Graphics::Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_USAGE_STAGING,
            };
            unsafe {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                texture.GetDesc(&mut desc);
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                let mut staging: Option<ID3D11Texture2D> = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut staging)).unwrap();
                let staging = staging.unwrap();
                self.context.CopyResource(&staging, texture);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
                let pitch = mapped.RowPitch as usize;
                let out = read(&|x, y| *(mapped.pData as *const u8).add(y * pitch + x));
                self.context.Unmap(&staging, 0);
                out
            }
        }
    }

    #[test]
    fn neutral_colors_leave_frames_alone_and_each_slider_changes_them() {
        let Some(b) = Bench::new(256) else {
            return;
        };
        let mut adjuster = None;
        let mut run = |bgra: [u8; 4], colors: ColorAdjust| {
            let src = b.solid(bgra);
            let out = adjust_colors(&mut adjuster, &b.device, &b.context, &src, colors);
            assert_eq!(out.is_none(), colors.is_neutral());
            b.convert(out.as_ref().unwrap_or(&src))
        };
        let zero = ColorAdjust::default();
        let (grey, red) = ([120, 120, 120, 255], [40, 40, 200, 255]);
        let (old_grey, old_red) = (b.convert(&b.solid(grey)), b.convert(&b.solid(red)));
        assert_eq!((run(grey, zero), run(red, zero)), (old_grey, old_red));

        let bright = run(grey, ColorAdjust { brightness: 40, ..zero });
        assert!(bright[0].abs_diff(old_grey[0] + 44) <= 1, "{bright:?} {old_grey:?}");
        let flat = run(red, ColorAdjust { contrast: -100, ..zero });
        assert!(flat[0].abs_diff(126) <= 1 && flat[1].abs_diff(128) <= 1, "{flat:?}");
        let pale = run(red, ColorAdjust { saturation: -100, ..zero });
        assert!(pale[0].abs_diff(old_red[0]) <= 1, "{pale:?} {old_red:?}");
        assert!(pale[1].abs_diff(128) <= 1 && pale[2].abs_diff(128) <= 1, "{pale:?}");
        let turned = run(red, ColorAdjust { hue: 90, ..zero });
        assert!(turned[2] < old_red[2] - 20, "{turned:?} {old_red:?}");

        assert_eq!(run(red, zero), old_red);
    }

    #[test]
    fn a_window_that_changes_by_a_few_pixels_keeps_the_video_size() {
        let full = (1920, 1080);
        assert!(same_video_size((1920, 1078), full) && same_video_size(full, (1920, 1078)));
        assert!(same_video_size(full, full));
        for other in [(1280, 720), (1920, 1040), (1902, 1080), (2560, 1440)] {
            assert!(!same_video_size(other, full), "{other:?}");
        }
        assert_eq!(placed(1078, 1080), (0, 0, 1078));
        assert_eq!(placed(1080, 1078), (1, 0, 1078));
        assert_eq!(placed(1081, 1080), (0, 0, 1080));
        assert_eq!(placed(1074, 1080), (0, 2, 1074));
    }

    #[test]
    fn a_picture_two_rows_shorter_stays_sharp_and_in_place() {
        let (Some(same), Some(short)) = (Bench::new(1080), Bench::from_height(1078, 1080)) else {
            return;
        };
        let stripes = |b: &Bench, height: u32| {
            let row = |y: u32| [if y.is_multiple_of(2) { 230 } else { 20 }; 4].repeat(1080);
            b.texture(height, &(0..height).flat_map(row).collect::<Vec<_>>())
        };
        let rows: Vec<(usize, usize)> = (0..1078).step_by(7).map(|y| (500, y)).collect();
        let luma = |b: &Bench, height: u32, spots: &[(usize, usize)]| {
            let yuv = b.convert_at(&stripes(b, height), spots);
            yuv.iter().map(|p| p[0]).collect::<Vec<_>>()
        };
        assert_eq!(luma(&short, 1078, &rows), luma(&same, 1080, &rows));
        assert_eq!(luma(&short, 1078, &[(500, 1078), (500, 1079)]), [16, 16]);
    }

    #[test]
    fn frames_that_go_missing_are_counted_and_reported_once() {
        let mut behind = Behind::default();
        let secs = |s: f64| (s * 1e7) as i64;
        for n in 0..590 {
            assert_eq!(behind.note(secs(n as f64 / 120.0), secs(0.001), 0, false, 120), None);
        }
        behind.note(secs(4.95), secs(0.2), 40, false, 120);
        behind.note(secs(4.96), secs(0.001), 0, true, 120);
        let line = behind.note(secs(5.1), secs(0.001), 0, false, 120).unwrap();
        assert!(line.contains("41 of 600") && line.contains("1 waiting for the encoder"), "{line}");
        assert!(line.contains("200 ms"), "{line}");
        assert_eq!(behind.note(secs(10.3), secs(0.001), 0, false, 120), None);
    }

    #[test]
    fn an_encoder_that_stays_too_slow_is_reported_but_a_short_hiccup_is_not() {
        let run = |strain: &mut Strain, from: i64, to: i64, busy_every: i64| {
            (from * 60..to * 60)
                .filter_map(|n| strain.note(n * 10_000_000 / 60, (busy_every > 0 && n % busy_every == 0) as u32))
                .collect::<Vec<_>>()
        };
        let mut strain = Strain::default();
        assert!(run(&mut strain, 1, 30, 0).is_empty());
        assert!(run(&mut strain, 30, 33, 4).is_empty());
        assert!(run(&mut strain, 33, 60, 30).is_empty());
        let kept = run(&mut strain, 60, 75, 16);
        assert!(!kept.is_empty() && kept[0] == (0.9, 9), "{kept:?}");
        let mut strain = Strain::default();
        let kept = run(&mut strain, 60, 75, 4);
        assert!(!kept.is_empty() && (kept[0].0 - 0.75).abs() < 0.03, "{kept:?}");
        assert!(kept.last().unwrap().1 >= 12, "{kept:?}");
        let mut strain = Strain::default();
        let kept = run(&mut strain, 60, 95, 1);
        assert!(kept.iter().all(|k| k.0 == 0.1) && kept.last().unwrap().1 >= 30, "{kept:?}");
    }

    #[test]
    fn a_still_window_is_never_swapped_for_the_whole_monitor() {
        let mut watch = StillWatch::default();
        let mut reopened = Vec::new();
        watch.frame();
        for tick in 0..60 * 600 {
            match watch.nothing(60, true, || true, || false) {
                StillPicture::Wait => {}
                StillPicture::ReopenWindow => {
                    reopened.push(tick / 60);
                    watch.frame();
                }
                StillPicture::UseMonitor => panic!("whole monitor after {tick} ticks"),
            }
        }
        assert!((3..20).contains(&reopened.len()), "{reopened:?}");
    }

    #[test]
    fn a_window_that_gives_no_picture_at_all_falls_back_to_the_monitor() {
        let run = |watch: &mut StillWatch, seen: bool, front: bool, fills: bool| {
            (0..60 * 20)
                .map(|_| watch.nothing(60, seen, || front, || fills))
                .filter(|next| *next != StillPicture::Wait)
                .take(2)
                .collect::<Vec<_>>()
        };
        let new = StillWatch::default;
        assert_eq!(run(&mut new(), false, true, false)[0], StillPicture::UseMonitor);
        assert_eq!(run(&mut new(), true, true, true)[0], StillPicture::UseMonitor);
        let dead = run(&mut new(), true, true, false);
        assert_eq!(dead, [StillPicture::ReopenWindow, StillPicture::UseMonitor]);
        assert!(run(&mut new(), true, false, true).is_empty());
    }

    #[test]
    fn a_size_the_encoder_refused_is_not_asked_for_again() {
        let refused = Some(((3840, 2160), (2560, 1440)));
        assert_eq!(size_after_refusal((3840, 2160), refused), (2560, 1440));
        assert_eq!(size_after_refusal((1920, 1080), refused), (1920, 1080));
        assert_eq!(size_after_refusal((3840, 2160), None), (3840, 2160));
    }

    #[test]
    fn a_picture_that_waits_twice_keeps_its_slot_until_both_are_encoded() {
        let uses = SlotUses::default();
        uses.take(0);
        uses.take(0);
        assert_eq!(uses.free() & 0b11, 0b10);
        uses.give_back(0);
        assert_eq!(choose_nv12_slot(uses.free(), None, 1, 1), SlotChoice::None);
        uses.give_back(0);
        uses.give_back(0);
        assert_eq!(choose_nv12_slot(uses.free(), None, 1, 1), SlotChoice::Use(0));
        uses.take(0);
        assert_eq!(uses.free() & 1, 0);
    }

    fn key_frames_of(fps: u32, gop_secs: u32, every_nth: i64, own_gop: bool, secs: i64) -> Vec<i64> {
        let gop = gop_frames_for(fps, gop_secs);
        let mut timer = KeyTimer::new(gop, fps, 0);
        let mut inside: VecDeque<(i64, bool)> = VecDeque::new();
        let (mut since_key, mut keys) = (0, Vec::new());
        for n in (0..secs * fps as i64).filter(|n| n % every_nth == 0) {
            let now = n * 10_000_000 / fps as i64 + (n * 7919 % 13) * 9_000;
            let waiting = 2 + (n / 97 % 4) as usize;
            while inside.len() > waiting {
                if inside.pop_front().is_some_and(|f| f.1) {
                    timer.key_came_out(now, inside.len());
                }
            }
            let is_key = timer.force(now, false) || (own_gop && since_key >= gop);
            since_key = if is_key { 1 } else { since_key + 1 };
            timer.fed += 1;
            inside.push_back((n, is_key));
            if is_key {
                keys.push(n);
            }
        }
        keys
    }

    #[test]
    fn key_frames_come_once_and_never_in_pairs() {
        for (fps, gop) in [(30, 60), (60, 120), (90, 120), (120, 120)] {
            assert_eq!(gop_frames_for(fps, 2), gop);
            let keys = key_frames_of(fps, 2, 1, true, 60);
            assert_eq!(keys[0], 0);
            assert!(keys.windows(2).all(|k| k[1] - k[0] == gop as i64), "{fps} fps: {keys:?}");
            let forced = key_frames_of(fps, 2, 1, false, 60);
            assert!(
                forced.windows(2).all(|k| (gop as i64..gop as i64 + 16).contains(&(k[1] - k[0]))),
                "{fps} fps without its own key frames: {forced:?}"
            );
        }
        let halved = key_frames_of(120, 2, 2, true, 60);
        assert!(halved.windows(2).all(|k| (115..=135).contains(&(k[1] - k[0]))), "{halved:?}");
        let mut timer = KeyTimer::new(120, 120, 0);
        assert!(timer.force(0, false) && !timer.force(1, false) && timer.force(2, true));
    }

    struct Load(FpsControl, i64);

    impl Load {
        fn new(fps: u32) -> Self {
            let mut control = FpsControl::default();
            control.opened(fps, fps, 0);
            Self(control, 0)
        }

        fn run(&mut self, secs: i64, holds: u32) -> Vec<(i64, u32)> {
            let mut changes = Vec::new();
            for tenth in 0..secs as u32 * 10 {
                self.1 += 1_000_000;
                let short = self.0.active_fps().saturating_sub(holds);
                let missed = short * (tenth % 10 + 1) / 10 - short * (tenth % 10) / 10;
                if self.0.note(self.1, missed).is_some() {
                    changes.push((self.1 / 10_000_000, self.0.active_fps()));
                }
            }
            changes
        }

        fn status(&self) -> Option<EncoderFpsStatus> {
            self.0.status(self.1, VideoCodec::Hevc, true)
        }
    }

    #[test]
    fn an_encoder_that_cannot_hold_the_rate_steps_down_and_is_tried_again() {
        let mut load = Load::new(90);
        assert_eq!(load.run(100, 90), []);
        assert_eq!(load.status(), None);
        assert_eq!(load.run(5, 70), [(102, 60)]);
        let first = load.status().unwrap();
        assert_eq!((first.state, first.requested_fps, first.active_fps), (EncoderFpsState::Reduced, 90, 60));
        assert!(first.can_try_h264 && first.retry_in_secs == Some(13), "{first:?}");
        assert_eq!(load.0.status(load.1 * 2, VideoCodec::Hevc, true).unwrap().retry_in_secs, Some(1));
        assert_eq!(load.run(25, 90), [(118, 90)]);
        assert_eq!(load.status(), None);
        load.run(100, 90);
        assert_eq!(load.run(5, 70).len(), 1);
        let again = load.status().unwrap();
        assert_eq!((again.episode, again.active_fps), (first.episode, 60));
        load.run(200, 90);
        load.run(5, 70);
        let later = load.status().unwrap();
        assert_ne!(later.episode, first.episode);
        assert!(later.retry_in_secs <= Some(15));
    }

    #[test]
    fn failed_tries_wait_longer_each_time_and_keep_the_rate_that_worked() {
        let mut load = Load::new(90);
        let changes = load.run(1500, 50);
        assert_eq!(changes[..2].iter().map(|c| c.1).collect::<Vec<_>>(), [60, 45]);
        let episode = load.0.episode;
        assert!(changes[2..].iter().all(|c| c.1 != 60), "{changes:?}");
        let tries: Vec<i64> = changes.iter().filter(|c| c.1 == 90).map(|c| c.0).collect();
        let gaps: Vec<i64> = tries.windows(2).map(|t| t[1] - t[0]).collect();
        for (gap, wait) in gaps.iter().zip([30, 60, 120, 240, 300, 300]) {
            assert!((wait..=wait + 5).contains(gap), "{gaps:?}");
        }
        assert!(gaps.len() >= 6 && episode == load.0.episode, "{gaps:?}");
        assert_eq!(Load::new(120).run(60, 40).iter().map(|c| c.1).min(), Some(60));
    }

    #[test]
    fn short_trouble_and_low_rates_never_change_the_rate() {
        for fps in [30, 60] {
            assert_eq!(Load::new(fps).run(100, 10), []);
        }
        let mut load = Load::new(120);
        assert_eq!(load.run(2, 0), []);
        for _ in 0..20 {
            assert_eq!(load.run(1, 40), []);
            assert_eq!(load.run(5, 120), []);
        }
        assert_eq!(load.run(30, 114), []);
    }

    #[test]
    fn the_user_can_try_again_or_keep_the_lower_rate() {
        let mut load = Load::new(90);
        assert!(!load.0.retry(0) && !load.0.keep());
        load.run(20, 50);
        let first = load.status().unwrap();
        assert!(load.0.keep());
        assert_eq!(load.run(2000, 90), []);
        let kept = load.status().unwrap();
        assert_eq!((kept.state, kept.episode, kept.retry_in_secs), (EncoderFpsState::Kept, first.episode, None));
        assert!(load.0.retry(load.1));
        assert_eq!((load.0.active_fps(), load.status()), (90, None));
        load.run(4, 50);
        let second = load.status().unwrap();
        assert!(second.episode != first.episode && second.state == EncoderFpsState::Reduced);
        load.0.opened(90, 90, load.1);
        assert_eq!(load.status().unwrap().episode, second.episode);
        load.0.opened(120, 120, load.1);
        assert_eq!((load.0.active_fps(), load.status()), (120, None));
    }

    #[test]
    fn the_clock_follows_the_active_rate_without_gaps_or_steps_back() {
        let mut clock = FrameClock::default();
        let (mut feed, mut rel) = (5_000_000, Vec::new());
        for (n, (fps, frames)) in [(90, 180), (60, 120), (45, 90), (90, 180)].into_iter().enumerate() {
            clock.set_fps(fps);
            for _ in 0..frames {
                feed += if rel.is_empty() { 0 } else { 10_000_000 / fps as i64 };
                let (skipped, at, abs) = clock.next(feed);
                assert_eq!((skipped, abs), (0, 5_000_000 + at), "part {n}");
                assert!((abs - feed).abs() < 400, "part {n}: {}", abs - feed);
                rel.push(at);
            }
        }
        assert!(rel.windows(2).all(|r| (111_110..=222_224).contains(&(r[1] - r[0]))), "{rel:?}");
        assert!((rel.last().unwrap() - 80_000_000).abs() < 120_000);
        assert_eq!(clock.next(feed + 5_000_000).0, 44);
    }

    #[test]
    fn the_direct_picture_looks_like_the_video_processor_picture() {
        let Some(b) = Bench::new(256) else {
            return;
        };
        let mut painter = VideoFramePainter::new(&b.device, &b.context, false).unwrap();
        let pixels: Vec<u8> = (0..256 * 256_u32)
            .flat_map(|i| {
                let (x, y) = (i % 256, i / 256);
                let wave = |f: f32, p: f32| ((x as f32 * f + y as f32 * 0.07 + p).sin() * 110.0 + 128.0) as u8;
                if y < 128 { [wave(0.05, 0.0), wave(0.08, 2.0), wave(0.03, 4.0), 255] }
                else if (x / 8 + y / 8) % 2 == 0 { [30, 40, 220, 255] } else { [210, 200, 40, 255] }
            })
            .collect();
        let src = b.texture(256, &pixels);
        let spots: Vec<(usize, usize)> = (0..256).step_by(2).flat_map(|y| (0..256).step_by(2).map(move |x| (x, y))).collect();
        let whole = Area { from: (0, 0), to: (0, 0), size: (256, 256) };
        let look = ColorAdjust { brightness: 10, contrast: 20, saturation: 30, hue: 15 };
        for (colors, strength) in [(ColorAdjust::default(), 0.0), (look, 0.0), (ColorAdjust::default(), 0.72)] {
            let mut adjuster = None;
            let adjusted = adjust_colors(&mut adjuster, &b.device, &b.context, &src, colors);
            let sharpener = GpuSharpener::new(&b.device, 256, 256, strength);
            let adjusted = adjusted.as_ref().unwrap_or(&src);
            let sharp = sharpener.as_ref().map_or(adjusted, |s| s.apply(&b.device, &b.context, adjusted));
            let old = b.convert_at(sharp, &spots);
            if strength > 0.0 {
                let soft = b.convert_at(&src, &spots);
                assert!(old.iter().zip(&soft).any(|(a, b)| a[0].abs_diff(b[0]) > 15));
            }
            assert!(painter.draw_frame(&src, &b.pool[0].0, whole, true, (colors, strength)));
            let new = b.read(&spots);
            let mixed: Vec<[f32; 2]> = b.mapped(sharp, |at| {
                spots.iter().map(|&(x, y)| {
                    let (mut sum, mut total) = ([0.0_f32; 3], 0.0);
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let bgr = [0, 1, 2].map(|i| at((x + dx) * 4 + i, y + dy) as f32 / 255.0);
                        let weight = bgr[0].max(bgr[1]).max(bgr[2]) + 0.25;
                        total += weight;
                        for i in 0..3 {
                            sum[i] += bgr[i] * weight;
                        }
                    }
                    let [blue, green, red] = sum.map(|c| c / total);
                    let y = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
                    [128.0 + 224.0 * (blue - y) / 1.8556, 128.0 + 224.0 * (red - y) / 1.5748]
                }).collect()
            });
            for (((old, new), mixed), spot) in old.iter().zip(&new).zip(&mixed).zip(&spots) {
                assert!(old[0].abs_diff(new[0]) <= 2, "{spot:?} {old:?} {new:?}");
                for i in 0..2 {
                    assert!((new[i + 1] as f32 - mixed[i]).abs() <= 2.0, "{spot:?} {new:?} {mixed:?}");
                }
            }
        }
    }

    #[test]
    fn a_bright_line_with_a_black_outline_keeps_its_color_on_both_edges() {
        let Some(b) = Bench::new(256) else {
            return;
        };
        let mut painter = VideoFramePainter::new(&b.device, &b.context, false).unwrap();
        let whole = Area { from: (0, 0), to: (0, 0), size: (256, 256) };
        for upright in [true, false] {
            for (start, width) in [(100, 2), (100, 3), (101, 2), (101, 3)] {
                let line = start..start + width;
                let pixels: Vec<u8> = (0..256 * 256_u32)
                    .flat_map(|i| {
                        let across = if upright { i % 256 } else { i / 256 };
                        if line.contains(&across) { [255, 255, 0, 255] }
                        else if (start - 1..=start + width).contains(&across) { [0, 0, 0, 255] }
                        else { [140, 140, 140, 255] }
                    })
                    .collect();
                let src = b.texture(256, &pixels);
                assert!(painter.draw_frame(&src, &b.pool[0].0, whole, true, (ColorAdjust::default(), 0.0)));
                let spots: Vec<(usize, usize)> =
                    line.map(|at| if upright { (at as usize, 60) } else { (60, at as usize) }).collect();
                for (yuv, spot) in b.read(&spots).iter().zip(&spots) {
                    let red = (yuv[0] as f32 - 16.0) / 219.0 + 1.5748 * (yuv[2] as f32 - 128.0) / 224.0;
                    assert!(red < 0.2, "{spot:?} of a line at {start}, {width} wide: red {red:.2}");
                }
            }
        }
    }

    fn scanout_of(upright: &[u8], (w, h): (usize, usize), texel: usize, turns: i32) -> Vec<u8> {
        let (raw_w, raw_h) = if turns % 2 == 0 { (w, h) } else { (h, w) };
        let mut raw = Vec::with_capacity(upright.len());
        for y in 0..raw_h {
            for x in 0..raw_w {
                let (to_x, to_y) = match turns {
                    0 => (x, y),
                    1 => (raw_h - 1 - y, x),
                    2 => (raw_w - 1 - x, raw_h - 1 - y),
                    _ => (y, raw_w - 1 - x),
                };
                let at = (to_y * w + to_x) * texel;
                raw.extend_from_slice(&upright[at..at + texel]);
            }
        }
        raw
    }

    #[test]
    fn a_rotated_monitor_is_turned_upright_pixel_for_pixel() {
        let Some(b) = Bench::new(64) else {
            return;
        };
        let (w, h) = (70_usize, 38_usize);
        let bgra: Vec<u8> = (0..w * h).flat_map(|i| [(i % w) as u8, (i / w) as u8, 200, 255]).collect();
        let half: Vec<u8> = (0..w * h)
            .flat_map(|i| [0x3000 + (i % w) as u16, 0x4400 + (i / w) as u16, 0x3C00, 0x3C00])
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut turner = None;
        for (format, texel, upright) in
            [(DXGI_FORMAT_B8G8R8A8_UNORM, 4, &bgra), (DXGI_FORMAT_R16G16B16A16_FLOAT, 8, &half)]
        {
            for turns in [1, 2, 3] {
                let raw_size = if turns == 2 { (w, h) } else { (h, w) };
                let raw = scanout_of(upright, (w, h), texel, turns);
                let scanout = b.texture_of((raw_size.0 as u32, raw_size.1 as u32), format, &raw);
                let rotation = DXGI_MODE_ROTATION(turns + 1);
                let mut turn = || GpuUprightTurner::turn(&mut turner, &b.device, &b.context, &scanout, rotation);
                let (turned, again) = (turn().unwrap(), turn().unwrap());
                assert_eq!(turned, again, "the same picture size keeps its texture");
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe { turned.GetDesc(&mut desc) };
                assert_eq!((desc.Width as usize, desc.Height as usize, desc.Format), (w, h, format));
                let seen: Vec<u8> = b.mapped(&turned, |at| {
                    (0..h).flat_map(|y| (0..w * texel).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect()
                });
                assert!(seen == *upright, "{} degrees, {format:?}", turns * 90);
            }
        }
    }

    #[test]
    fn the_corners_of_a_rotated_monitor_match_the_microsoft_sample() {
        let Some(b) = Bench::new(64) else {
            return;
        };
        let mut scanout = vec![0_u8; 48 * 20 * 4];
        for (corner, at) in [(1, 0), (2, 47), (3, 19 * 48), (4, 19 * 48 + 47)] {
            scanout[at * 4] = corner;
        }
        let scanout = b.texture_of((48, 20), DXGI_FORMAT_B8G8R8A8_UNORM, &scanout);
        for (rotation, (w, h), corners) in [
            (2, (20, 48), [3, 1, 4, 2]),
            (3, (48, 20), [4, 3, 2, 1]),
            (4, (20, 48), [2, 4, 1, 3]),
        ] {
            let rotation = DXGI_MODE_ROTATION(rotation);
            let turned = GpuUprightTurner::turn(&mut None, &b.device, &b.context, &scanout, rotation).unwrap();
            let seen = b.mapped(&turned, |at| {
                [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)].map(|(x, y): (usize, usize)| at(x * 4, y))
            });
            assert_eq!(seen, corners, "{rotation:?}");
        }
    }

    #[test]
    fn a_monitor_that_is_not_rotated_costs_nothing() {
        let Some(b) = Bench::new(64) else {
            return;
        };
        let src = b.solid([10, 20, 30, 255]);
        let mut turner = None;
        let turn = |turner: &mut Option<GpuUprightTurner>, rotation| {
            GpuUprightTurner::turn(turner, &b.device, &b.context, &src, DXGI_MODE_ROTATION(rotation))
        };
        for upright in [0, 1] {
            assert!(turn(&mut turner, upright).is_none() && turner.is_none());
            assert!(turn(&mut turner, 3).is_some() && turner.is_some());
            assert!(turn(&mut turner, upright).is_none() && turner.is_none(), "turned back frees its texture");
        }
    }

    #[test]
    fn a_turned_picture_goes_through_every_later_step() {
        let Some(b) = Bench::new(256) else {
            return;
        };
        let pixels: Vec<u8> = (0..256 * 256_u32)
            .flat_map(|i| if i % 256 < 100 && i / 256 < 60 { [30, 40, 220, 255] } else { [210, 200, 40, 255] })
            .collect();
        let half: Vec<u8> = (0..256 * 256_u32)
            .flat_map(|i| if i % 256 < 100 && i / 256 < 60 { [0x4400_u16, 0, 0, 0x3C00] } else { [0, 0, 0x3C00, 0x3C00] })
            .flat_map(u16::to_le_bytes)
            .collect();
        let spots = [(20, 20), (230, 20), (20, 230), (230, 230)];
        let whole = Area { from: (0, 0), to: (0, 0), size: (256, 256) };
        let mut painter = VideoFramePainter::new(&b.device, &b.context, false).unwrap();
        for (format, texel, upright) in
            [(DXGI_FORMAT_B8G8R8A8_UNORM, 4, &pixels), (DXGI_FORMAT_R16G16B16A16_FLOAT, 8, &half)]
        {
            for turns in [1, 2, 3] {
                let mut look = |texture: &ID3D11Texture2D| {
                    let mapper = GpuHdrToneMapper::new(&b.device, 256, 256).unwrap();
                    let sdr = mapper.apply(&b.device, &b.context, texture);
                    let processed = b.convert_at(sdr, &spots);
                    assert!(painter.draw_frame(sdr, &b.pool[0].0, whole, true, (ColorAdjust::default(), 0.72)));
                    (processed, b.read(&spots))
                };
                let raw = b.texture_of((256, 256), format, &scanout_of(upright, (256, 256), texel, turns));
                let rotation = DXGI_MODE_ROTATION(turns + 1);
                let turned = GpuUprightTurner::turn(&mut None, &b.device, &b.context, &raw, rotation).unwrap();
                let wanted = look(&b.texture_of((256, 256), format, upright));
                assert_ne!(wanted.0[0], wanted.0[1]);
                assert_eq!(look(&turned), wanted);
                assert_ne!(look(&raw), wanted);
            }
        }
    }

    #[test]
    fn a_4_3_picture_is_stretched_to_16_9_and_a_wide_one_is_left_alone() {
        for (source, video) in [
            ((1440, 1080), (1920, 1080)),
            ((1280, 960), (1706, 960)),
            ((1024, 768), (1366, 768)),
            ((1280, 1024), (1820, 1024)),
            ((1920, 1200), (2134, 1200)),
        ] {
            assert_eq!(stretched_to_16_9(source), video, "{source:?}");
        }
        for same in [(1920, 1080), (1918, 1078), (1366, 768), (3440, 1440), (2560, 1080), (1080, 1920)] {
            assert_eq!(stretched_to_16_9(same), same);
        }
    }

    #[test]
    fn a_4_3_picture_fills_the_whole_16_9_frame() {
        let Some(b) = Bench::new(256) else {
            return;
        };
        let row = |x: u32| if x < 96 { [20, 20, 20, 255] } else { [230, 230, 230, 255] };
        let source = b.texture_of((192, 144), DXGI_FORMAT_B8G8R8A8_UNORM, &(0..192).flat_map(row).collect::<Vec<u8>>().repeat(144));
        unsafe {
            let (venum, vp, pool) = create_nv12_video_processor(
                &b.device, &b.vdev, &b.vctx, 192, 144, 256, 144, 60, true, false,
            )
            .unwrap();
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let mut view = None;
            b.vdev.CreateVideoProcessorInputView(&source, &venum, &desc, Some(&mut view)).unwrap();
            blt_bgra_to_nv12(&b.vctx, &vp, &view.unwrap(), &pool[0].1).unwrap();
            let luma = b.mapped(&pool[0].0, |at| [2, 120, 136, 253].map(|x| at(x, 72)));
            assert!(luma[0] < 60 && luma[1] < 60 && luma[2] > 180 && luma[3] > 180, "{luma:?}");
        }
    }

    #[test]
    fn a_portrait_monitor_records_a_portrait_video() {
        let out = turned_like;
        assert_eq!(out((1920, 1080), (1920, 1080)), (1920, 1080));
        assert_eq!(out((1920, 1080), (1080, 1920)), (1080, 1920));
        assert_eq!(out((1280, 720), (1440, 2560)), (720, 1280));
        assert_eq!(out((3840, 2160), (1440, 2560)), (2160, 3840));
        assert_eq!(out((1920, 1080), (3440, 1440)), (1920, 1080));
    }

    #[test]
    fn a_preset_records_its_own_size_even_from_a_smaller_picture() {
        for source in [(1920, 1080), (1600, 900), (800, 450), (3440, 1440)] {
            for res in [Resolution::P720, Resolution::P1080, Resolution::P1440, Resolution::K4] {
                let preset = res.dimensions().unwrap();
                assert_eq!(turned_like(preset, source), preset, "{source:?}");
            }
        }
        let (full, uhd) = ((1920, 1080), (3840, 2160));
        assert_eq!(shrunk_size(false, full, uhd, None), None);
        assert_eq!(shrunk_size(false, full, (2560, 1440), Some((uhd, (2560, 1440)))), Some(uhd));
        assert_eq!(shrunk_size(true, uhd, full, None), Some(uhd));
        assert_eq!(shrunk_size(true, full, full, None), None);
    }

    #[test]
    fn a_large_picture_gets_the_fast_amd_settings_at_a_low_frame_rate() {
        let qvs = |vendor, codec, (w, h), fps| {
            quality_vs_speed_for(vendor, codec, load_fps(vendor, w, h, fps), false)
        };
        let (hd, full, qhd, uhd) = ((1280, 720), (1920, 1080), (2560, 1440), (3840, 2160));
        for codec in [VideoCodec::H264, VideoCodec::Hevc] {
            assert_eq!(qvs(GpuVendor::Amd, codec, uhd, 30), 10);
            assert_eq!(qvs(GpuVendor::Amd, codec, qhd, 60), 10);
            for size in [hd, full] {
                for fps in [30, 60, 90, 120] {
                    assert_eq!(qvs(GpuVendor::Amd, codec, size, fps), quality_vs_speed_for(GpuVendor::Amd, codec, fps, false));
                }
            }
            for vendor in [GpuVendor::Nvidia, GpuVendor::Intel] {
                assert_eq!(qvs(vendor, codec, uhd, 30), 75);
                assert_eq!(qvs(vendor, codec, qhd, 60), 75);
            }
        }
        assert_eq!(qvs(GpuVendor::Amd, VideoCodec::H264, (1928, 1088), 60), 50);
    }

    #[test]
    fn keys_on_the_video_frame_look_the_same_and_follow_a_still_picture() {
        use crate::config::ControllerLabelStyle;
        use crate::overlay::controller::ControllerState;
        use crate::overlay::keystrokes::PadView;
        let Some(b) = Bench::new(1080) else {
            return;
        };
        let src = b.solid([60, 180, 40, 255]);
        let video = &b.pool[0].0;
        let config = KeystrokeConfig { enabled: true, opacity: 80, ..KeystrokeConfig::default() };
        let spots: Vec<(usize, usize)> =
            (830..1070).step_by(2).flat_map(|y| (16..460).step_by(2).map(move |x| (x, y))).collect();
        let worst = |a: &[[u8; 3]], b: &[[u8; 3]]| {
            a.iter().flatten().zip(b.iter().flatten()).map(|(a, b)| a.abs_diff(*b)).max()
        };
        let mut old = None;
        let mut before = |held: u32| {
            let out = draw_keystrokes(&mut old, &b.device, &b.context, &src, Some((config, Some(Held::Keys(held)))));
            b.convert_at(&out.unwrap(), &spots)
        };
        let (idle, w_down) = (before(0), before(1 << 8));
        let clean = b.convert_at(&src, &spots);

        let mut painter = VideoFramePainter::new(&b.device, &b.context, false).unwrap();
        let mut keys = KeystrokePainter::new(&b.device, config, (1080, 1080)).unwrap();
        assert!(keys.draw_on_video(&mut painter, &b.device, &b.context, video, Held::Keys(1 << 8)));
        let pressed = b.read(&spots);
        assert!(worst(&pressed, &w_down) <= Some(2), "{:?}", worst(&pressed, &w_down));
        keys.redraw_on_video(&mut painter, &b.context, video, Some(Held::Keys(0)));
        let released = b.read(&spots);
        assert!(worst(&released, &idle) <= Some(2), "{:?}", worst(&released, &idle));
        keys.redraw_on_video(&mut painter, &b.context, video, None);
        assert_eq!(b.read(&spots), clean);

        let style = ControllerLabelStyle::Ps5;
        let state = ControllerState { buttons: ControllerState::SOUTH, lx: 1.0, ..Default::default() };
        let pad = Held::Pad(PadView::new(&state, style));
        let resting = Held::Pad(PadView::new(&ControllerState::default(), style));
        let mut other = None;
        let mut straight = |held: Held| {
            let out = draw_keystrokes(&mut other, &b.device, &b.context, &src, Some((config, Some(held))));
            b.convert_at(&out.unwrap(), &spots)
        };
        let (pad_used, pad_idle) = (straight(pad), straight(resting));
        assert_ne!(pad_used, pad_idle);
        assert_eq!(b.convert_at(&src, &spots), clean);
        assert!(keys.draw_on_video(&mut painter, &b.device, &b.context, video, Held::Keys(0)));
        for (held, wanted) in [(pad, &pad_used), (resting, &pad_idle), (Held::Keys(0), &idle)] {
            assert!(keys.changed(Some(held)));
            keys.redraw_on_video(&mut painter, &b.context, video, Some(held));
            assert!(!keys.changed(Some(held)));
            assert!(worst(&b.read(&spots), wanted) <= Some(2), "{held:?}");
        }
    }

    #[test]
    fn pressed_keys_show_in_their_corner_and_nowhere_else() {
        let Some(b) = Bench::new(1080) else {
            return;
        };
        let src = b.solid([60, 180, 40, 255]);
        let mut painter = None;
        let config = KeystrokeConfig { enabled: true, opacity: 100, ..KeystrokeConfig::default() };
        let mut run = |keys: Option<(KeystrokeConfig, Option<Held>)>, spots: &[(usize, usize)]| {
            let out = draw_keystrokes(&mut painter, &b.device, &b.context, &src, keys);
            assert_eq!(out.is_some(), keys.is_some_and(|k| k.1.is_some()));
            assert_eq!(painter.is_some(), keys.is_some());
            b.convert_at(out.as_ref().unwrap_or(&src), spots)
        };
        let elsewhere = [(540, 540), (1000, 40), (30, 40), (1000, 1000), (470, 1000)];
        let no_mouse = KeystrokeConfig { mouse: false, ..config };
        let big = KeystrokeConfig { scale: 200, ..config };
        let clean = run(None, &elsewhere);
        let (w_key, s_key, left_mouse) = ((123, 915), (123, 959), (358, 902));
        let idle = run(Some((config, Some(Held::Keys(0)))), &[w_key, s_key, left_mouse]);
        let w_down = run(Some((config, Some(Held::Keys(1 << 8)))), &[w_key, s_key]);
        assert!(idle[0][0] < 90 && idle[1][0] < 90, "{idle:?}");
        assert!(w_down[0][0] > 200, "{w_down:?}");
        assert_eq!(w_down[1], idle[1]);
        let clicked = run(Some((config, Some(Held::Keys(1 << 26)))), &[w_key, s_key, left_mouse]);
        assert!(idle[2][0] < 90 && clicked[2][0] > 200, "{idle:?} {clicked:?}");
        assert_eq!(clicked[..2], idle[..2]);
        assert_eq!(run(Some((config, Some(Held::Keys(1 << 8)))), &elsewhere), clean);
        assert_eq!(run(Some((config, None)), &[w_key]), vec![clean[0]]);
        assert_eq!(run(Some((no_mouse, Some(Held::Keys(0)))), &[left_mouse]), vec![clean[0]]);
        assert_ne!(run(Some((big, Some(Held::Keys(0)))), &[(470, 1000)]), vec![clean[0]]);
        assert_eq!(run(None, &[w_key]), vec![clean[0]]);
    }

    #[test]
    fn hardware_info_tracks_hevc_playback_and_defaults_old_json_to_true() {
        let old = serde_json::json!({
            "gpu_name": "RX 580",
            "vendor_id": 4098,
            "encoder_backend": "AMD AMF",
            "vram_mb": 8192,
            "supports_hevc": true,
            "supports_av1": false,
            "supports_h264": true
        });
        let parsed: HardwareInfo = serde_json::from_value(old).unwrap();
        assert!(parsed.has_hevc_decoder);
        assert!(parsed.can_play_hevc());
        let no_dec = HardwareInfo { supports_hevc: true, has_hevc_decoder: false, ..Default::default() };
        assert!(no_dec.is_codec_supported(VideoCodec::Hevc));
        assert!(!no_dec.can_play_hevc());
        assert_eq!(codec_fallback_chain(VideoCodec::Av1, &no_dec), vec![VideoCodec::Av1, VideoCodec::H264]);
        assert_eq!(choose_supported_codec(VideoCodec::Av1, &no_dec), VideoCodec::H264);
        assert_eq!(choose_supported_codec(VideoCodec::Hevc, &no_dec), VideoCodec::Hevc);
    }
}
