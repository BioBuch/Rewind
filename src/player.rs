use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::mem::ManuallyDrop;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use egui::{Color32, ColorImage};
use image::{imageops::FilterType, ImageBuffer, Rgb, Rgba};
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE_OPAQUE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_FILTER_ANAMORPHIC_SCALING,
    D3D11_VIDEO_PROCESSOR_FILTER_EDGE_ENHANCEMENT, D3D11_VIDEO_PROCESSOR_FILTER_NOISE_REDUCTION,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
    D3D11_VIDEO_USAGE_PLAYBACK_NORMAL, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaType, IMFSample,
    IMFSourceReader, MFAudioFormat_PCM, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MFCreateMediaType, MFCreateSourceReaderFromURL, MFShutdown, MFStartup, MFVideoArea,
    MFVideoFormat_NV12, MFVideoFormat_RGB32, MFSTARTUP_NOSOCKET,
    MF_LOW_LATENCY, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_GEOMETRIC_APERTURE,
    MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_MT_YUV_MATRIX, MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_D3D_MANAGER,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_AUDIO_STREAM,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::audio::PcmWaveOutPlayer;
use crate::win_ffi::{to_wide_null, MappedFile};

const MF_MEDIATYPE_VIDEO: GUID = GUID::from_u128(0x73646976_0000_0010_8000_00aa00389b71);
const MF_MEDIATYPE_AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);
const MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS: GUID =
    GUID::from_u128(0xa634a91c_822b_41b9_a494_4de4643612b0);

#[repr(C)]
struct RawI64PropVariant {
    vt: u16,
    w1: u16,
    w2: u16,
    w3: u16,
    val: i64,
    _pad: u64,
}

pub(crate) fn is_hidden_frame(sample: &IMFSample) -> bool {
    unsafe { sample.GetSampleDuration() }.is_ok_and(|d| (1..1_000).contains(&d))
}

fn unpack_u32_pair(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32)
}

static NEXT_DXVA_DEV_GEN: AtomicU64 = AtomicU64::new(1);
static NEXT_DXVA_RING_GEN: AtomicU64 = AtomicU64::new(1);

#[allow(dead_code)]
struct SendDxTex(ID3D11Texture2D);
unsafe impl Send for SendDxTex {}
unsafe impl Sync for SendDxTex {}

#[allow(dead_code)]
struct SendDxDev(ID3D11Device);
unsafe impl Send for SendDxDev {}
unsafe impl Sync for SendDxDev {}

struct SharedDxvaDevice {
    device_gen: u64,
    adapter_vendor_id: u32,
    device: ID3D11Device,
    device_keep: Arc<SendDxDev>,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
}

unsafe impl Send for SharedDxvaDevice {}

static SHARED_DXVA_DEV: OnceLock<Mutex<Option<SharedDxvaDevice>>> = OnceLock::new();
static DX_INTEROP_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn dx_interop_lock() -> std::sync::MutexGuard<'static, ()> {
    DX_INTEROP_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
pub struct ZeroCopyFrame {
    pub device_gen: u64,
    pub ring_gen: u64,
    pub adapter_vendor_id: u32,
    pub device_raw: usize,
    pub tex_raw: usize,
    pub ring_tex_raws: [usize; 10],
    pub slot_idx: usize,
    pub width: u32,
    pub height: u32,
    pub is_bgra: bool,
    displayed_slot: Arc<AtomicUsize>,
    _keep_dev: Arc<SendDxDev>,
    _keep_ring: Arc<[SendDxTex; 10]>,
}

impl ZeroCopyFrame {
    pub fn mark_displayed(&self) {
        self.displayed_slot.store(self.slot_idx, Ordering::Release);
    }
}

#[derive(Clone)]
pub struct Nv12Frame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub coded_height: u32,
    pub crop_x: u32,
    pub crop_y: u32,
    pub yuv_matrix_bit: u32,
    pub nominal_range: u32,
    pub data: Arc<Vec<u8>>,
    pub seq: u64,
}

enum BlitResult {
    Image(ColorImage),
    ZeroCopy(ZeroCopyFrame),
    Nv12(Nv12Frame),
}

struct BlitPipeline {
    in_w: u32,
    in_h: u32,
    crop_x: u32,
    crop_y: u32,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    yuv_matrix_bit: u32,
    nominal_range: u32,
    output_is_bgra: bool,
    ring_gen: u64,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    rt_ring: [ID3D11Texture2D; 10],
    rt_ring_keep: Arc<[SendDxTex; 10]>,
    ring_tex_raws: [usize; 10],
    out_views: [ID3D11VideoProcessorOutputView; 10],
    staging_ring: [ID3D11Texture2D; 2],
    rt_idx: usize,
    stg_idx: usize,
    staging_primed: bool,
    staging_pts: f32,
    displayed_slot: Arc<AtomicUsize>,
    in_views: Vec<((isize, u32), ID3D11VideoProcessorInputView)>,
}

struct DxvaVideoBlitter {
    device_gen: u64,
    adapter_vendor_id: u32,
    device: ID3D11Device,
    device_keep: Arc<SendDxDev>,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    dxgi_manager: IMFDXGIDeviceManager,
    pipeline: Option<BlitPipeline>,
}

impl DxvaVideoBlitter {
    fn new() -> Option<Self> {
        unsafe {
            let shared_mu = SHARED_DXVA_DEV.get_or_init(|| Mutex::new(None));
            let (device_gen, adapter_vendor_id, device, device_keep, context, video_device, video_context) = {
                let mut guard = shared_mu.lock().ok()?;
                let reuse = guard
                    .as_ref()
                    .is_some_and(|d| d.device.GetDeviceRemovedReason().is_ok());
                if !reuse {
                    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
                    let mut dev: Option<ID3D11Device> = None;
                    let mut ctx: Option<ID3D11DeviceContext> = None;
                    D3D11CreateDevice(
                        None,
                        D3D_DRIVER_TYPE_HARDWARE,
                        None,
                        D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&levels),
                        D3D11_SDK_VERSION,
                        Some(&mut dev),
                        None,
                        Some(&mut ctx),
                    )
                    .ok()?;

                    let device = dev?;
                    let context = ctx?;
                    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                        let _ = mt.SetMultithreadProtected(true);
                    }
                    let mut adapter_vendor_id = 0_u32;
                    if let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() {
                        let _ = dxgi_dev.SetGPUThreadPriority(0);
                        if let Ok(adapter) = dxgi_dev.GetAdapter() {
                            if let Ok(desc) = adapter.GetDesc() {
                                adapter_vendor_id = desc.VendorId;
                            }
                        }
                    }
                    let video_device: ID3D11VideoDevice = device.cast().ok()?;
                    let video_context: ID3D11VideoContext = context.cast().ok()?;
                    let device_gen = NEXT_DXVA_DEV_GEN.fetch_add(1, Ordering::Relaxed);
                    let device_keep = Arc::new(SendDxDev(device.clone()));
                    *guard = Some(SharedDxvaDevice {
                        device_gen,
                        adapter_vendor_id,
                        device,
                        device_keep,
                        context,
                        video_device,
                        video_context,
                    });
                }
                let d = guard.as_ref()?;
                (
                    d.device_gen,
                    d.adapter_vendor_id,
                    d.device.clone(),
                    d.device_keep.clone(),
                    d.context.clone(),
                    d.video_device.clone(),
                    d.video_context.clone(),
                )
            };

            let mut reset_token = 0_u32;
            let mut mgr: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr).ok()?;
            let dxgi_manager = mgr?;
            dxgi_manager.ResetDevice(&device, reset_token).ok()?;

            Some(Self {
                device_gen,
                adapter_vendor_id,
                device,
                device_keep,
                context,
                video_device,
                video_context,
                dxgi_manager,
                pipeline: None,
            })
        }
    }

#[allow(clippy::too_many_arguments)]
    unsafe fn ensure_pipeline(
        &mut self,
        in_w: u32,
        in_h: u32,
        crop_x: u32,
        crop_y: u32,
        src_w: u32,
        src_h: u32,
        out_w: u32,
        out_h: u32,
        fps: u32,
        yuv_matrix_bit: u32,
        nominal_range: u32,
    ) -> Option<&mut BlitPipeline> {
        let rebuild = match &self.pipeline {
            Some(p) => {
                p.in_w != in_w
                    || p.in_h != in_h
                    || p.crop_x != crop_x
                    || p.crop_y != crop_y
                    || p.src_w != src_w
                    || p.src_h != src_h
                    || p.out_w != out_w
                    || p.out_h != out_h
                    || p.yuv_matrix_bit != yuv_matrix_bit
                    || p.nominal_range != nominal_range
            }
            None => true,
        };
        if rebuild {
            self.pipeline = None;
            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: fps.max(1),
                    Denominator: 1,
                },
                InputWidth: in_w,
                InputHeight: in_h,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: fps.max(1),
                    Denominator: 1,
                },
                OutputWidth: out_w,
                OutputHeight: out_h,
                Usage: if src_w == out_w && src_h == out_h {
                    D3D11_VIDEO_USAGE_PLAYBACK_NORMAL
                } else {
                    D3D11_VIDEO_USAGE_OPTIMAL_QUALITY
                },
            };
            let enumerator = self
                .video_device
                .CreateVideoProcessorEnumerator(&content)
                .ok()?;
            let processor = self.video_device.CreateVideoProcessor(&enumerator, 0).ok()?;

            let sx = crop_x.min(in_w.saturating_sub(src_w));
            let sy = crop_y.min(in_h.saturating_sub(src_h));
            let src_rect = RECT {
                left: sx as i32,
                top: sy as i32,
                right: (sx + src_w).min(in_w) as i32,
                bottom: (sy + src_h).min(in_h) as i32,
            };
            let dst_rect = RECT {
                left: 0,
                top: 0,
                right: out_w as i32,
                bottom: out_h as i32,
            };
            self.video_context
                .VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src_rect));
            self.video_context
                .VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst_rect));
            self.video_context
                .VideoProcessorSetOutputTargetRect(&processor, true, Some(&dst_rect));
            self.video_context.VideoProcessorSetOutputAlphaFillMode(
                &processor,
                D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE_OPAQUE,
                0,
            );

            let stream_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (yuv_matrix_bit << 2) | (nominal_range << 4),
            };
            let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (2 << 4),
            };
            self.video_context
                .VideoProcessorSetStreamColorSpace(&processor, 0, &stream_cs);
            self.video_context
                .VideoProcessorSetOutputColorSpace(&processor, &out_cs);
            self.video_context
                .VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            for filter in [
                D3D11_VIDEO_PROCESSOR_FILTER_NOISE_REDUCTION,
                D3D11_VIDEO_PROCESSOR_FILTER_EDGE_ENHANCEMENT,
                D3D11_VIDEO_PROCESSOR_FILTER_ANAMORPHIC_SCALING,
            ] {
                self.video_context
                    .VideoProcessorSetStreamFilter(&processor, 0, filter, false, 0);
            }

            let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };

            let mut chosen = None;
            for (fmt, is_bgra) in [
                (DXGI_FORMAT_R8G8B8A8_UNORM, false),
                (DXGI_FORMAT_B8G8R8A8_UNORM, true),
            ] {
                let rt_desc = D3D11_TEXTURE2D_DESC {
                    Width: out_w,
                    Height: out_h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: fmt,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut rts = Vec::with_capacity(10);
                let mut ovs = Vec::with_capacity(10);
                let mut stgs = Vec::with_capacity(2);
                let stg_desc = D3D11_TEXTURE2D_DESC {
                    Width: out_w,
                    Height: out_h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: fmt,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut ok = true;
                for i in 0..10 {
                    let mut rt_opt = None;
                    let mut ov_opt = None;
                    if self
                        .device
                        .CreateTexture2D(&rt_desc, None, Some(&mut rt_opt))
                        .is_err()
                        || rt_opt.is_none()
                    {
                        ok = false;
                        break;
                    }
                    let rt_tex = rt_opt.unwrap();
                    if self
                        .video_device
                        .CreateVideoProcessorOutputView(&rt_tex, &enumerator, &out_desc, Some(&mut ov_opt))
                        .is_err()
                        || ov_opt.is_none()
                    {
                        ok = false;
                        break;
                    }
                    if i < 2 {
                        let mut stg_opt = None;
                        if self
                            .device
                            .CreateTexture2D(&stg_desc, None, Some(&mut stg_opt))
                            .is_err()
                            || stg_opt.is_none()
                        {
                            ok = false;
                            break;
                        }
                        stgs.push(stg_opt.unwrap());
                    }
                    rts.push(rt_tex);
                    ovs.push(ov_opt.unwrap());
                }
                if ok {
                    let rt_ring: [ID3D11Texture2D; 10] = rts.try_into().ok()?;
                    let out_views: [ID3D11VideoProcessorOutputView; 10] = ovs.try_into().ok()?;
                    let staging_ring: [ID3D11Texture2D; 2] = stgs.try_into().ok()?;
                    chosen = Some((rt_ring, out_views, staging_ring, is_bgra));
                    break;
                }
            }
            let (rt_ring, out_views, staging_ring, output_is_bgra) = chosen?;
            let ring_tex_raws: [usize; 10] =
                std::array::from_fn(|i| rt_ring[i].as_raw() as usize);
            let rt_ring_keep: Arc<[SendDxTex; 10]> =
                Arc::new(std::array::from_fn(|i| SendDxTex(rt_ring[i].clone())));
            let ring_gen = NEXT_DXVA_RING_GEN.fetch_add(1, Ordering::Relaxed);
            self.pipeline = Some(BlitPipeline {
                in_w,
                in_h,
                crop_x,
                crop_y,
                src_w,
                src_h,
                out_w,
                out_h,
                yuv_matrix_bit,
                nominal_range,
                output_is_bgra,
                ring_gen,
                enumerator,
                processor,
                rt_ring,
                rt_ring_keep,
                ring_tex_raws,
                out_views,
                staging_ring,
                rt_idx: 0,
                stg_idx: 0,
                staging_primed: false,
                staging_pts: 0.0,
                displayed_slot: Arc::new(AtomicUsize::new(usize::MAX)),
                in_views: Vec::with_capacity(16),
            });
        }
        self.pipeline.as_mut()
    }

    unsafe fn flush_pending(&mut self) {
        if let Some(p) = &mut self.pipeline {
            p.in_views.clear();
            p.staging_primed = false;
        }
    }

#[allow(clippy::too_many_arguments)]
    unsafe fn sample_to_frame(
        &mut self,
        sample: &IMFSample,
        pts: f32,
        crop_x: u32,
        crop_y: u32,
        src_w: u32,
        src_h: u32,
        out_w: u32,
        out_h: u32,
        fps: u32,
        yuv_matrix_bit: u32,
        nominal_range: u32,
        pool: &FrameBufferPool,
        zero_copy: bool,
        flush_sync: bool,
    ) -> Option<(f32, BlitResult)> {
        let buf = sample.GetBufferByIndex(0).ok()?;
        let dxgi_buf: IMFDXGIBuffer = buf.cast().ok()?;
        let mut raw: *mut std::ffi::c_void = std::ptr::null_mut();
        dxgi_buf
            .GetResource(&ID3D11Texture2D::IID, &mut raw)
            .ok()?;
        if raw.is_null() {
            return None;
        }
        let src_tex = ID3D11Texture2D::from_raw(raw);
        let subresource = dxgi_buf.GetSubresourceIndex().unwrap_or(0);

        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        src_tex.GetDesc(&mut src_desc);
        let in_w = src_desc.Width.max(crop_x + src_w);
        let in_h = src_desc.Height.max(crop_y + src_h);

        let tex_key = (src_tex.as_raw() as isize, subresource);
        let (
            vp,
            enumerator,
            out_view,
            rt_tex,
            ring_gen,
            ring_tex_raws,
            rt_ring_keep,
            rcur,
            displayed_slot,
            staging_cur,
            staging_prev,
            was_primed,
            prev_pts,
            is_bgra,
            cached_iv,
        ) = {
            let p = self.ensure_pipeline(
                in_w,
                in_h,
                crop_x,
                crop_y,
                src_w,
                src_h,
                out_w,
                out_h,
                fps,
                yuv_matrix_bit,
                nominal_range,
            )?;
            let iv = p
                .in_views
                .iter()
                .find(|(k, _)| *k == tex_key)
                .map(|(_, v)| v.clone());
            if zero_copy && p.rt_idx == p.displayed_slot.load(Ordering::Acquire) {
                p.rt_idx = (p.rt_idx + 1) % 10;
            }
            let rcur = p.rt_idx;
            let scur = p.stg_idx;
            (
                p.processor.clone(),
                p.enumerator.clone(),
                p.out_views[rcur].clone(),
                p.rt_ring[rcur].clone(),
                p.ring_gen,
                p.ring_tex_raws,
                p.rt_ring_keep.clone(),
                rcur,
                p.displayed_slot.clone(),
                p.staging_ring[scur].clone(),
                p.staging_ring[1 - scur].clone(),
                p.staging_primed,
                p.staging_pts,
                p.output_is_bgra,
                iv,
            )
        };

        let in_view = if let Some(iv) = cached_iv {
            iv
        } else {
            let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: subresource,
                    },
                },
            };
            let mut iv_opt = None;
            self.video_device
                .CreateVideoProcessorInputView(&src_tex, &enumerator, &in_desc, Some(&mut iv_opt))
                .ok()?;
            let iv = iv_opt?;
            if let Some(p) = &mut self.pipeline {
                if p.in_views.len() >= 64 {
                    p.in_views.remove(0);
                }
                p.in_views.push((tex_key, iv.clone()));
            }
            iv
        };

        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            OutputIndex: 0,
            InputFrameOrField: 0,
            PastFrames: 0,
            FutureFrames: 0,
            ppPastSurfaces: std::ptr::null_mut(),
            pInputSurface: ManuallyDrop::new(Some(in_view)),
            ppFutureSurfaces: std::ptr::null_mut(),
            ppPastSurfacesRight: std::ptr::null_mut(),
            pInputSurfaceRight: ManuallyDrop::new(None),
            ppFutureSurfacesRight: std::ptr::null_mut(),
        };
        let _interop_guard = zero_copy.then(dx_interop_lock);
        let blt_res =
            self.video_context
                .VideoProcessorBlt(&vp, &out_view, 0, std::slice::from_ref(&stream));
        ManuallyDrop::drop(&mut stream.pInputSurface);
        drop(src_tex);
        blt_res.ok()?;

        if zero_copy {
            self.context.Flush();
            drop(_interop_guard);
            if let Some(p) = &mut self.pipeline {
                p.rt_idx = (p.rt_idx + 1) % 10;
            }
            let zc = ZeroCopyFrame {
                device_gen: self.device_gen,
                ring_gen,
                adapter_vendor_id: self.adapter_vendor_id,
                device_raw: self.device.as_raw() as usize,
                tex_raw: rt_tex.as_raw() as usize,
                ring_tex_raws,
                slot_idx: rcur,
                width: out_w,
                height: out_h,
                is_bgra,
                displayed_slot,
                _keep_dev: self.device_keep.clone(),
                _keep_ring: rt_ring_keep,
            };
            return Some((pts, BlitResult::ZeroCopy(zc)));
        }

        self.context.CopyResource(&staging_cur, &rt_tex);
        if let Some(p) = &mut self.pipeline {
            p.rt_idx = (p.rt_idx + 1) % 10;
            p.stg_idx = 1 - p.stg_idx;
            if flush_sync {
                p.staging_primed = false;
            } else {
                p.staging_primed = true;
                p.staging_pts = pts;
            }
        }
        if !flush_sync && !was_primed {
            return None;
        }
        let (out_pts, map_tex) = if !flush_sync && was_primed {
            (prev_pts, &staging_prev)
        } else {
            (pts, &staging_cur)
        };

        self.map_staging_to_frame(map_tex, out_w, out_h, is_bgra, pool)
            .map(|res| (out_pts, res))
    }

    unsafe fn flush_staging(
        &mut self,
        out_w: u32,
        out_h: u32,
        pool: &FrameBufferPool,
    ) -> Option<(f32, BlitResult)> {
        let p = self.pipeline.as_mut()?;
        if !p.staging_primed {
            return None;
        }
        p.staging_primed = false;
        let map_tex = p.staging_ring[1 - p.stg_idx].clone();
        let pts = p.staging_pts;
        let is_bgra = p.output_is_bgra;
        self.map_staging_to_frame(&map_tex, out_w, out_h, is_bgra, pool)
            .map(|res| (pts, res))
    }

    unsafe fn map_staging_to_frame(
        &self,
        map_tex: &ID3D11Texture2D,
        out_w: u32,
        out_h: u32,
        is_bgra: bool,
        pool: &FrameBufferPool,
    ) -> Option<BlitResult> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.context
            .Map(map_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .ok()?;

        let wu = out_w as usize;
        let hu = out_h as usize;
        let pitch = mapped.RowPitch as usize;
        let ok = if !mapped.pData.is_null() && wu <= 16384 && hu <= 16384 && pitch >= wu * 4 {
            let mut pixels = pool.take(wu * hu);
            let base = mapped.pData as *const u8;
            for y in 0..hu {
                let row = std::slice::from_raw_parts(base.add(y * pitch), wu * 4);
                let dst = &mut pixels[y * wu..(y + 1) * wu];
                if is_bgra {
                    for (px, out) in row.as_chunks::<4>().0.iter().zip(dst.iter_mut()) {
                        *out = Color32::from_rgb(px[2], px[1], px[0]);
                    }
                } else {
                    std::ptr::copy_nonoverlapping(
                        row.as_ptr(),
                        dst.as_mut_ptr() as *mut u8,
                        wu * 4,
                    );
                }
            }
            self.context.Unmap(map_tex, 0);
            Some(BlitResult::Image(ColorImage {
                size: [wu, hu],
                pixels,
            }))
        } else {
            self.context.Unmap(map_tex, 0);
            None
        };
        ok
    }
}

unsafe fn read_display_crop_from_mt(mt: &IMFMediaType) -> Option<(u32, u32, u32, u32)> {
    let area_size = std::mem::size_of::<MFVideoArea>();
    for key in [&MF_MT_MINIMUM_DISPLAY_APERTURE, &MF_MT_GEOMETRIC_APERTURE] {
        let mut buf = [0_u8; 32];
        if area_size <= buf.len() {
            let mut got = 0_u32;
            if mt.GetBlob(key, &mut buf[..area_size], Some(&mut got)).is_ok()
                && got as usize == area_size
            {
                let area: MFVideoArea = std::ptr::read_unaligned(buf.as_ptr() as *const MFVideoArea);
                if area.Area.cx > 0 && area.Area.cy > 0 {
                    return Some((
                        area.OffsetX.value.max(0) as u32,
                        area.OffsetY.value.max(0) as u32,
                        area.Area.cx as u32,
                        area.Area.cy as u32,
                    ));
                }
            }
        }
    }
    None
}

unsafe fn read_native_dims(reader: &IMFSourceReader, stream_idx: u32) -> Option<(u32, u32)> {
    let nat_mt = reader.GetNativeMediaType(stream_idx, 0).ok()?;
    if let Some((_, _, aw, ah)) = read_display_crop_from_mt(&nat_mt) {
        return Some((aw, ah));
    }
    let packed = nat_mt.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
    let (w, h) = unpack_u32_pair(packed);
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

struct HwVideoReader {
    reader: ManuallyDrop<IMFSourceReader>,
    blitter: Option<DxvaVideoBlitter>,
    container_dims: Option<(u32, u32)>,
    width: u32,
    height: u32,
    coded_height: u32,
    crop_x: u32,
    crop_y: u32,
    stride: u32,
    fps_num: u32,
    yuv_matrix_bit: u32,
    nominal_range: u32,
    is_nv12: bool,
    emit_nv12: bool,
    nv12_seq: u64,
    com_ok: bool,
    target_dims: Option<(u32, u32)>,
    zero_copy: bool,
    last_read: Option<Instant>,
}

enum ReadFrameResult {
    Frame(f32, BlitResult),
    Eof,
    TimedOut,
    Error,
}

impl HwVideoReader {
    fn open(path: &Path, initial_zero_copy: bool) -> Result<Self, String> {
        Self::open_tuned(path, initial_zero_copy, false)
    }

    fn open_software(path: &Path, low_latency: bool) -> Option<Self> {
        Self::open_tuned(path, false, low_latency)
            .ok()
            .filter(|r| r.blitter.is_none())
    }

    fn open_tuned(
        path: &Path,
        initial_zero_copy: bool,
        low_latency: bool,
    ) -> Result<Self, String> {
        if !path.exists() {
            return Err("Video file does not exist".to_owned());
        }
        unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                if com_ok {
                    windows::Win32::System::Com::CoUninitialize();
                }
                return Err(format!("MFStartup: {e}"));
            }

            let wide = to_wide_null(&path.to_string_lossy());
            let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

            let sw_nv12_attempt = if !initial_zero_copy {
                (|| -> Option<Self> {
                    let mut attrs: Option<IMFAttributes> = None;
                    MFCreateAttributes(&mut attrs, 2).ok()?;
                    let attrs = attrs?;
                    let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0);
                    if low_latency {
                        let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
                    }

                    let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs).ok()?;
                    let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                    reader.SetStreamSelection(stream_idx, true).ok()?;
                    let container_dims = read_native_dims(&reader, stream_idx);

                    let nv12_mt = MFCreateMediaType().ok()?;
                    nv12_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO).ok()?;
                    nv12_mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).ok()?;
                    reader.SetCurrentMediaType(stream_idx, None, &nv12_mt).ok()?;

                    let mut me = Self {
                        reader: ManuallyDrop::new(reader),
                        blitter: None,
                        container_dims,
                        width: 1280,
                        height: 720,
                        coded_height: 720,
                        crop_x: 0,
                        crop_y: 0,
                        stride: 1280,
                        fps_num: 60,
                        yuv_matrix_bit: 1,
                        nominal_range: 1,
                        is_nv12: true,
                        emit_nv12: true,
                        nv12_seq: 0,
                        com_ok,
                        target_dims: None,
                        zero_copy: false,
                        last_read: None,
                    };
                    me.refresh_media_type();
                    Some(me)
                })()
            } else {
                None
            };
            if let Some(me) = sw_nv12_attempt {
                return Ok(me);
            }

            let dxva_attempt = (|| -> Option<Self> {
                let blitter = DxvaVideoBlitter::new()?;
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 2).ok()?;
                let attrs = attrs?;
                attrs
                    .SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &blitter.dxgi_manager)
                    .ok()?;
                let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);

                let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs).ok()?;
                let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                reader.SetStreamSelection(stream_idx, true).ok()?;
                let container_dims = read_native_dims(&reader, stream_idx);

                let nv12_mt = MFCreateMediaType().ok()?;
                nv12_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO).ok()?;
                nv12_mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).ok()?;
                reader.SetCurrentMediaType(stream_idx, None, &nv12_mt).ok()?;

                let mut me = Self {
                    reader: ManuallyDrop::new(reader),
                    blitter: Some(blitter),
                    container_dims,
                    width: 1280,
                    height: 720,
                    coded_height: 720,
                    crop_x: 0,
                    crop_y: 0,
                    stride: 1280,
                    fps_num: 60,
                    yuv_matrix_bit: 1,
                    nominal_range: 1,
                    is_nv12: true,
                    emit_nv12: false,
                    nv12_seq: 0,
                    com_ok,
                    target_dims: None,
                    zero_copy: initial_zero_copy,
                    last_read: None,
                };
                me.refresh_media_type();
                Some(me)
            })();

            if let Some(me) = dxva_attempt {
                return Ok(me);
            }

            let sw_attempt = (|| -> Result<Self, String> {
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 1).map_err(|e| e.to_string())?;
                let attrs = attrs.ok_or_else(|| "Missing IMFAttributes".to_owned())?;
                let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);

                let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs)
                    .map_err(|e| format!("MFCreateSourceReaderFromURL: {e}"))?;
                let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                reader
                    .SetStreamSelection(stream_idx, true)
                    .map_err(|e| format!("SetStreamSelection: {e}"))?;
                let container_dims = read_native_dims(&reader, stream_idx);

                let nv12_mt = MFCreateMediaType().map_err(|e| e.to_string())?;
                nv12_mt
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO)
                    .map_err(|e| e.to_string())?;
                nv12_mt
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                    .map_err(|e| e.to_string())?;
                let is_nv12 = reader.SetCurrentMediaType(stream_idx, None, &nv12_mt).is_ok();
                if !is_nv12 {
                    drop(reader);
                    let mut attrs2: Option<IMFAttributes> = None;
                    MFCreateAttributes(&mut attrs2, 2).map_err(|e| e.to_string())?;
                    let attrs2 = attrs2.ok_or_else(|| "Missing IMFAttributes".to_owned())?;
                    let _ = attrs2.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
                    let _ = attrs2.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
                    let reader2 = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs2)
                        .map_err(|e| e.to_string())?;
                    let _ =
                        reader2.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                    reader2
                        .SetStreamSelection(stream_idx, true)
                        .map_err(|e| e.to_string())?;
                    let rgb_mt = MFCreateMediaType().map_err(|e| e.to_string())?;
                    rgb_mt
                        .SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO)
                        .map_err(|e| e.to_string())?;
                    rgb_mt
                        .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                        .map_err(|e| e.to_string())?;
                    reader2
                        .SetCurrentMediaType(stream_idx, None, &rgb_mt)
                        .map_err(|e| format!("SetCurrentMediaType RGB32: {e}"))?;
                    let mut me = Self {
                        reader: ManuallyDrop::new(reader2),
                        blitter: None,
                        container_dims,
                        width: 1280,
                        height: 720,
                        coded_height: 720,
                        crop_x: 0,
                        crop_y: 0,
                        stride: 1280,
                        fps_num: 60,
                        yuv_matrix_bit: 1,
                        nominal_range: 1,
                        is_nv12: false,
                        emit_nv12: false,
                        nv12_seq: 0,
                        com_ok,
                        target_dims: None,
                        zero_copy: false,
                        last_read: None,
                    };
                    me.refresh_media_type();
                    return Ok(me);
                }
                let mut me = Self {
                    reader: ManuallyDrop::new(reader),
                    blitter: None,
                    container_dims,
                    width: 1280,
                    height: 720,
                    coded_height: 720,
                    crop_x: 0,
                    crop_y: 0,
                    stride: 1280,
                    fps_num: 60,
                    yuv_matrix_bit: 1,
                    nominal_range: 1,
                    is_nv12: true,
                    emit_nv12: true,
                    nv12_seq: 0,
                    com_ok,
                    target_dims: None,
                    zero_copy: false,
                    last_read: None,
                };
                me.refresh_media_type();
                Ok(me)
            })();

            if sw_attempt.is_err() {
                let _ = MFShutdown();
                if com_ok {
                    windows::Win32::System::Com::CoUninitialize();
                }
            }
            sw_attempt
        }
    }

    unsafe fn refresh_media_type(&mut self) {
        let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        if let Ok(cur_mt) = self.reader.GetCurrentMediaType(stream_idx) {
            let packed = cur_mt
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .unwrap_or(((1280_u64) << 32) | 720);
            let (coded_w, coded_h) = unpack_u32_pair(packed);
            self.coded_height = coded_h.max(2);
            if let Some((cx, cy, aw, ah)) = read_display_crop_from_mt(&cur_mt) {
                self.crop_x = cx;
                self.crop_y = cy;
                self.width = aw.min(coded_w).max(2);
                self.height = ah.min(coded_h).max(2);
            } else if let Some((cw, ch)) = self.container_dims {
                self.crop_x = 0;
                self.crop_y = 0;
                self.width = if cw > 0 && cw <= coded_w { cw } else { coded_w }.max(2);
                self.height = if ch > 0 && ch <= coded_h { ch } else { coded_h }.max(2);
            } else {
                self.crop_x = 0;
                self.crop_y = 0;
                self.width = coded_w.max(2);
                self.height = coded_h.max(2);
            }
            let raw_stride = cur_mt
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .unwrap_or(coded_w.max(self.width)) as i32;
            self.stride = raw_stride.unsigned_abs().max(coded_w).max(self.width).max(2);
            let fps_packed = cur_mt
                .GetUINT64(&MF_MT_FRAME_RATE)
                .unwrap_or(((60_u64) << 32) | 1);
            let (num, den) = unpack_u32_pair(fps_packed);
            if num > 0 && den > 0 {
                self.fps_num = (num / den).clamp(15, 1000);
            }
            self.yuv_matrix_bit = match cur_mt.GetUINT32(&MF_MT_YUV_MATRIX) {
                Ok(2) => 0,
                _ => 1,
            };
            self.nominal_range = match cur_mt.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) {
                Ok(1) => 2,
                _ => 1,
            };
        }
    }

    fn set_target_dims(&mut self, w: u32, h: u32) {
        if w >= 64 && h >= 64 && self.width > 0 && self.height > 0 {
            let cw = w.min(self.width).max(64) & !1;
            let ch = h.min(self.height).max(64) & !1;
            self.target_dims = Some((cw, ch));
        }
    }

    fn effective_out_dims(&self) -> (u32, u32) {
        if self.zero_copy {
            return (self.width, self.height);
        }
        if let Some((tw, th)) = self.target_dims {
            if tw > 0 && th > 0 && self.width > 0 && self.height > 0 {
                let scale = (tw as f64 / self.width as f64)
                    .min(th as f64 / self.height as f64)
                    .min(1.0);
                let ow = (((self.width as f64 * scale).round() as u32).max(64) & !1).min(self.width);
                let oh = (((self.height as f64 * scale).round() as u32).max(64) & !1).min(self.height);
                return (ow, oh);
            }
        }
        (self.width, self.height)
    }

    fn seek(&mut self, secs: f32) {
        if let Some(blitter) = &mut self.blitter {
            unsafe {
                blitter.flush_pending();
            }
        }
        let pos_100ns = (secs.max(0.0) * 10_000_000.0) as i64;
        let pv = RawI64PropVariant {
            vt: 20,
            w1: 0,
            w2: 0,
            w3: 0,
            val: pos_100ns,
            _pad: 0,
        };
        unsafe {
            let _ = self.reader.SetCurrentPosition(
                &GUID::zeroed(),
                &pv as *const _ as *const windows::core::PROPVARIANT,
            );
        }
    }

    fn decode_sample(
        &mut self,
        sample: &IMFSample,
        pts: f32,
        pool: &FrameBufferPool,
        flush_sync: bool,
    ) -> Option<(f32, BlitResult)> {
        let (out_w, out_h) = self.effective_out_dims();
        unsafe {
            if let Some(blitter) = &mut self.blitter {
                if let Some(res) = blitter.sample_to_frame(
                    sample,
                    pts,
                    self.crop_x,
                    self.crop_y,
                    self.width,
                    self.height,
                    out_w,
                    out_h,
                    self.fps_num,
                    self.yuv_matrix_bit,
                    self.nominal_range,
                    pool,
                    self.zero_copy,
                    flush_sync,
                ) {
                    return Some(res);
                }
                if !flush_sync {
                    return None;
                }
            }

            let Ok(buf): Result<IMFMediaBuffer, _> = sample.ConvertToContiguousBuffer() else {
                return None;
            };
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut len = 0_u32;
            if buf.Lock(&mut ptr, None, Some(&mut len)).is_err() {
                return None;
            }
            let out = if !ptr.is_null() && len > 0 {
                let raw = std::slice::from_raw_parts(ptr, len as usize);
                if self.is_nv12 {
                    let stride_u = (self.stride as usize)
                        .max(self.width.saturating_add(self.crop_x) as usize)
                        .max(1);
                    let vis_h = self.height.saturating_add(self.crop_y) as usize;
                    let coded_h = if (self.coded_height as usize) > vis_h {
                        self.coded_height as usize
                    } else {
                        ((raw.len() * 2) / (3 * stride_u)).max(vis_h)
                    };
                    let need = stride_u
                        .checked_mul(coded_h)
                        .and_then(|v| v.checked_mul(3))
                        .map(|v| v / 2);
                    if self.width <= 16384
                        && self.height <= 16384
                        && need.is_some_and(|n| raw.len() >= n)
                    {
                        if self.emit_nv12 {
                            let need_n = need.unwrap();
                            self.nv12_seq = self.nv12_seq.wrapping_add(1);
                            let mut bytes = Vec::with_capacity(need_n);
                            bytes.extend_from_slice(&raw[..need_n]);
                            Some(BlitResult::Nv12(Nv12Frame {
                                width: self.width,
                                height: self.height,
                                stride: stride_u as u32,
                                coded_height: coded_h as u32,
                                crop_x: self.crop_x,
                                crop_y: self.crop_y,
                                yuv_matrix_bit: self.yuv_matrix_bit,
                                nominal_range: self.nominal_range,
                                data: Arc::new(bytes),
                                seq: self.nv12_seq,
                            }))
                        } else {
                            Some(BlitResult::Image(nv12_to_full_color_image(
                                raw,
                                stride_u as u32,
                                coded_h as u32,
                                self.crop_x,
                                self.crop_y,
                                self.width,
                                self.height,
                                self.nominal_range,
                                pool,
                            )))
                        }
                    } else {
                        None
                    }
                } else {
                    let byte_stride = (self.stride as usize)
                        .max((self.width.saturating_add(self.crop_x) as usize).saturating_mul(4));
                    let expected = byte_stride
                        .checked_mul(self.height.saturating_add(self.crop_y) as usize);
                    if self.width <= 16384
                        && self.height <= 16384
                        && expected.is_some_and(|exp| raw.len() >= exp)
                    {
                        let exp = expected.unwrap_or(0);
                        Some(BlitResult::Image(bgra_to_full_color_image(
                            &raw[..exp],
                            self.crop_x,
                            self.crop_y,
                            self.width,
                            self.height,
                            byte_stride,
                            pool,
                        )))
                    } else {
                        None
                    }
                }
            } else {
                None
            };
            let _ = buf.Unlock();
            out.map(|res| (pts, res))
        }
    }

    fn read_next_frame_paced(
        &mut self,
        pool: &FrameBufferPool,
        min_pts: f32,
        max_wall: Duration,
        cancel: &AtomicBool,
    ) -> ReadFrameResult {
        let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let deadline = Instant::now() + max_wall;
        let mut last_skipped: Option<(f32, IMFSample)> = None;
        let mut null_samples = 0_u32;
        unsafe {
            for step in 0..240 {
                if cancel.load(Ordering::Acquire) {
                    return ReadFrameResult::Eof;
                }
                if step > 0 && Instant::now() >= deadline {
                    if let Some((pts, s)) = last_skipped.take() {
                        if let Some((out_pts, res)) = self.decode_sample(&s, pts, pool, true) {
                            return ReadFrameResult::Frame(out_pts, res);
                        }
                    }
                    return ReadFrameResult::TimedOut;
                }
                self.last_read = Some(Instant::now());
                let mut flags = 0_u32;
                let mut ts_100ns = 0_i64;
                let mut sample: Option<IMFSample> = None;
                if self
                    .reader
                    .ReadSample(
                        stream_idx,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut ts_100ns),
                        Some(&mut sample),
                    )
                    .is_err()
                {
                    if let Some((pts, s)) = last_skipped.take() {
                        if let Some((out_pts, res)) = self.decode_sample(&s, pts, pool, false) {
                            return ReadFrameResult::Frame(out_pts, res);
                        }
                    }
                    return ReadFrameResult::Error;
                }
                if (flags & 0x10) != 0 {
                    self.refresh_media_type();
                }
                if (flags & 0x02) != 0 {
                    if let Some((pts, s)) = last_skipped.take() {
                        if let Some((out_pts, res)) = self.decode_sample(&s, pts, pool, true) {
                            return ReadFrameResult::Frame(out_pts, res);
                        }
                    }
                    let (ow, oh) = self.effective_out_dims();
                    if let Some(blitter) = &mut self.blitter {
                        if let Some((out_pts, res)) = blitter.flush_staging(ow, oh, pool) {
                            return ReadFrameResult::Frame(out_pts, res);
                        }
                    }
                    return ReadFrameResult::Eof;
                }
                let Some(s) = sample else {
                    null_samples += 1;
                    if null_samples >= 12 {
                        if let Some((pts, s)) = last_skipped.take() {
                            if let Some((out_pts, res)) = self.decode_sample(&s, pts, pool, true) {
                                return ReadFrameResult::Frame(out_pts, res);
                            }
                        }
                        return ReadFrameResult::TimedOut;
                    }
                    continue;
                };
                null_samples = 0;
                if is_hidden_frame(&s) {
                    continue;
                }
                let pts = ((ts_100ns as f32) / 10_000_000.0).max(0.0);
                if min_pts > 0.0 && pts < min_pts {
                    last_skipped = Some((pts, s));
                    continue;
                }
                if let Some((out_pts, res)) = self.decode_sample(&s, pts, pool, false) {
                    return ReadFrameResult::Frame(out_pts, res);
                }
            }
            if let Some((pts, s)) = last_skipped.take() {
                if let Some((out_pts, res)) = self.decode_sample(&s, pts, pool, true) {
                    return ReadFrameResult::Frame(out_pts, res);
                }
            }
        }
        ReadFrameResult::TimedOut
    }

    fn seek_and_land(
        &mut self,
        target_secs: f32,
        exact: bool,
        pool: &FrameBufferPool,
        cancel: &AtomicBool,
        (seek_seq, seq): (&AtomicU64, u64),
        mut preview: Option<&mut dyn FnMut(BlitResult)>,
    ) -> Option<(f32, BlitResult)> {
        let given_up = |can_stop: bool| {
            cancel.load(Ordering::Acquire)
                || (can_stop && exact && seek_seq.load(Ordering::Acquire) != seq)
        };
        if given_up(preview.is_none()) {
            return None;
        }
        self.seek(target_secs);
        let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let threshold = (target_secs - 0.025).max(0.0);
        let mut last_sample: Option<(f32, IMFSample)> = None;

        unsafe {
            for _ in 0..MAX_LANDING_READS {
                if given_up(preview.is_none()) {
                    return None;
                }
                self.last_read = Some(Instant::now());
                let mut flags = 0_u32;
                let mut ts_100ns = 0_i64;
                let mut sample: Option<IMFSample> = None;
                if self
                    .reader
                    .ReadSample(
                        stream_idx,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut ts_100ns),
                        Some(&mut sample),
                    )
                    .is_err()
                {
                    break;
                }
                if (flags & 0x10) != 0 {
                    self.refresh_media_type();
                }
                if (flags & 0x02) != 0 {
                    break;
                }
                if let Some(s) = sample.filter(|s| !is_hidden_frame(s)) {
                    let pts = ((ts_100ns as f32) / 10_000_000.0).max(0.0);
                    if !exact || pts >= threshold {
                        if let Some(res) = self.decode_sample(&s, pts, pool, true) {
                            return Some(res);
                        }
                    } else if let Some(show) = preview.take() {
                        if let Some((_, frame)) = self.decode_sample(&s, pts, pool, true) {
                            show(frame);
                        }
                    }
                    last_sample = Some((pts, s));
                }
            }
            if let Some((pts, s)) = last_sample {
                return self.decode_sample(&s, pts, pool, true);
            }
        }
        None
    }

    fn idle_for(&self, time: Duration) -> bool {
        self.last_read.is_none_or(|t| t.elapsed() >= time)
    }
}

const MAX_LANDING_READS: usize = 6_000;
const READER_SETTLE_TIME: Duration = Duration::from_millis(200);
const SPARE_READER_LIFE: Duration = Duration::from_secs(5);

fn use_rested_reader(
    video: &mut HwVideoReader,
    resting: &mut Option<HwVideoReader>,
    path: &Path,
    given_up: impl Fn() -> bool,
) {
    if video.blitter.is_some() || video.idle_for(READER_SETTLE_TIME) {
        return;
    }
    if resting.is_none() {
        *resting = HwVideoReader::open_software(path, false);
    }
    if let Some(other) = resting {
        other.nv12_seq = video.nv12_seq;
        std::mem::swap(video, other);
    }
    while !video.idle_for(READER_SETTLE_TIME) && !given_up() {
        thread::sleep(Duration::from_millis(2));
    }
}

impl Drop for HwVideoReader {
    fn drop(&mut self) {
        unsafe {
            ManuallyDrop::drop(&mut self.reader);
            self.blitter = None;
            let _ = MFShutdown();
            if self.com_ok {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

const MAX_SOUND_IN_RAM: usize = 128 * 1024 * 1024;

enum SoundData {
    Ram(Vec<u8>),
    Disk(MappedFile, #[allow(dead_code)] File),
}

pub struct Sound {
    data: SoundData,
    pub(crate) complete: bool,
}

impl std::ops::Deref for Sound {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match &self.data {
            SoundData::Ram(pcm) => pcm,
            SoundData::Disk(pcm, _) => pcm,
        }
    }
}

pub(crate) struct SoundWriter {
    ram: Vec<u8>,
    ram_limit: usize,
    disk: Option<BufWriter<File>>,
}

impl SoundWriter {
    pub(crate) fn new(expected_bytes: usize) -> Self {
        Self::with_ram_limit(expected_bytes, MAX_SOUND_IN_RAM)
    }

    fn with_ram_limit(expected_bytes: usize, ram_limit: usize) -> Self {
        let mut ram = Vec::new();
        let _ = ram.try_reserve_exact(expected_bytes.min(ram_limit));
        Self { ram, ram_limit, disk: None }
    }

    pub(crate) fn push(&mut self, pcm: &[u8]) -> std::io::Result<()> {
        if let Some(disk) = &mut self.disk {
            return disk.write_all(pcm);
        }
        if self.ram.len() + pcm.len() <= self.ram_limit {
            self.ram.extend_from_slice(pcm);
            return Ok(());
        }
        let mut disk = BufWriter::with_capacity(1024 * 1024, open_temporary_file()?);
        disk.write_all(&self.ram)?;
        disk.write_all(pcm)?;
        self.ram = Vec::new();
        self.disk = Some(disk);
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Sound, String> {
        let data = match self.disk {
            None => SoundData::Ram(self.ram),
            Some(disk) => {
                let file = disk.into_inner().map_err(|e| format!("write sound: {e}"))?;
                SoundData::Disk(MappedFile::of_file(&file)?, file)
            }
        };
        Ok(Sound { data, complete: true })
    }
}

fn open_temporary_file() -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!("rewind_sound_{}_{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .attributes(FILE_ATTRIBUTE_TEMPORARY.0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(std::env::temp_dir().join(name))
}

pub(crate) fn decode_single_audio_stream_window(
    path: &Path,
    stream_idx: u32,
    start_secs: f32,
    end_secs: f32,
    bounded_end: bool,
    cancel: &AtomicBool,
) -> Option<Sound> {
    decode_single_audio_stream_window_paced(
        path,
        stream_idx,
        start_secs,
        end_secs,
        bounded_end,
        0,
        cancel,
    )
}

fn decode_single_audio_stream_window_paced(
    path: &Path,
    stream_idx: u32,
    start_secs: f32,
    end_secs: f32,
    bounded_end: bool,
    yield_every: u32,
    cancel: &AtomicBool,
) -> Option<Sound> {
    unsafe {
        let wide = to_wide_null(&path.to_string_lossy());
        let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None).ok()?;
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
        reader.SetStreamSelection(stream_idx, true).ok()?;

        if !configure_audio_pcm_stream_idx(&reader, stream_idx) {
            return None;
        }

        let start_100ns = (start_secs.max(0.0) as f64 * 10_000_000.0).round() as i64;
        let end_100ns = (end_secs.max(start_secs) as f64 * 10_000_000.0).round() as i64;
        if start_secs > 0.01 {
            let pv = RawI64PropVariant {
                vt: 20,
                w1: 0,
                w2: 0,
                w3: 0,
                val: start_100ns,
                _pad: 0,
            };
            let _ = reader.SetCurrentPosition(
                &GUID::zeroed(),
                &pv as *const _ as *const windows::core::PROPVARIANT,
            );
        }

        let span_hint = if bounded_end {
            (end_secs - start_secs).max(1.0) + 1.0
        } else {
            end_secs.max(1.0)
        };
        let mut out = SoundWriter::new((span_hint * 48_000.0 * 4.0) as usize);

        let mut read_count = 0_u32;
        let mut complete = true;
        loop {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            if yield_every > 0 {
                read_count = read_count.wrapping_add(1);
                if read_count.is_multiple_of(yield_every) {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            let mut flags = 0_u32;
            let mut ts = 0_i64;
            let mut sample: Option<IMFSample> = None;
            if reader
                .ReadSample(
                    stream_idx,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                )
                .is_err()
            {
                break;
            }
            if (flags & 0x02) != 0 {
                break;
            }
            if bounded_end && ts > end_100ns {
                break;
            }
            if start_secs > 0.01 && ts < start_100ns {
                continue;
            }
            let Some(s) = sample else {
                continue;
            };
            let Ok(buf) = s.ConvertToContiguousBuffer() else {
                continue;
            };
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut len = 0_u32;
            if buf.Lock(&mut ptr, None, Some(&mut len)).is_err() {
                continue;
            }
            let pushed = if !ptr.is_null() && len > 0 {
                out.push(std::slice::from_raw_parts(ptr, len as usize))
            } else {
                Ok(())
            };
            let _ = buf.Unlock();
            if let Err(e) = pushed {
                crate::log::warn("player", &format!("no room for the sound of a long clip: {e}"));
                complete = false;
                break;
            }
        }
        let mut sound = out.finish().map_err(|e| crate::log::warn("player", &e)).ok()?;
        sound.complete = complete;
        Some(sound)
    }
}

#[derive(Debug, Clone)]
pub struct AudioTrackInfo {
    pub track_idx: usize,
    pub label: String,
    pub peaks: Vec<f32>,
}

struct PreloadedAudioTrack {
    info: AudioTrackInfo,
    pcm: Sound,
}

fn compute_waveform_peaks(pcm: &[u8], buckets: usize) -> Vec<f32> {
    let n = buckets.max(1);
    let total_frames = pcm.len() / 4;

    if total_frames == 0 {
        return vec![0.05; n];
    }
    let mut out = Vec::with_capacity(n);
    for b in 0..n {
        let f_start = (b * total_frames) / n;
        let f_end = (((b + 1) * total_frames) / n).max(f_start + 1).min(total_frames);
        let step = ((f_end - f_start) / 64).max(1);
        let mut peak = 0_i32;
        let mut fi = f_start;
        while fi < f_end {
            let off = fi * 4;
            let l = i16::from_le_bytes([pcm[off], pcm[off + 1]]) as i32;
            let r = i16::from_le_bytes([pcm[off + 2], pcm[off + 3]]) as i32;
            peak = peak.max(l.abs()).max(r.abs());
            fi += step;
        }
        out.push((peak as f32 / 32768.0).clamp(0.05, 1.0));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn mix_tracks_slice(
    tracks: &[PreloadedAudioTrack],
    muted_tracks: &[usize],
    track_volumes: &[(usize, f32)],
    audio_mute_ranges: &[(usize, f32, f32)],
    start_byte: usize,
    end_byte: usize,
    master_gain: f32,
    accum: &mut Vec<i32>,
) -> Vec<u8> {
    let byte_len = end_byte.saturating_sub(start_byte) & !3;
    if byte_len == 0 || tracks.is_empty() || master_gain <= 0.001 {
        return vec![0_u8; byte_len];
    }
    let sample_count = byte_len / 2;
    if accum.len() < sample_count {
        accum.resize(sample_count, 0);
    }
    let acc = &mut accum[..sample_count];
    acc.fill(0);
    let chunk_start_sec = (start_byte as f32) / (48_000.0 * 4.0);
    for tr in tracks {
        if muted_tracks.contains(&tr.info.track_idx) || tr.pcm.is_empty() || start_byte >= tr.pcm.len() {
            continue;
        }
        let tr_vol = track_volumes
            .iter()
            .find(|&&(idx, _)| idx == tr.info.track_idx)
            .map(|&(_, v)| v.clamp(0.0, 2.0))
            .unwrap_or(1.0);
        if tr_vol <= 0.001 {
            continue;
        }
        let avail = (tr.pcm.len() - start_byte).min(byte_len) & !3;
        if avail == 0 {
            continue;
        }
        let has_mute_win = audio_mute_ranges
            .iter()
            .any(|&(ti, _, _)| ti == tr.info.track_idx);
        if !has_mute_win {
            let unity = (tr_vol - 1.0).abs() < 0.001;
            for (si, pair) in tr.pcm[start_byte..start_byte + avail]
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
            {
                let raw = i16::from_le_bytes([pair[0], pair[1]]) as i32;
                acc[si] += if unity { raw } else { (raw as f32 * tr_vol) as i32 };
            }
        } else {
            let frames = avail / 4;
            for fi in 0..frames {
                let t = chunk_start_sec + (fi as f32 / 48_000.0);
                if audio_mute_ranges
                    .iter()
                    .any(|&(ti, ms, me)| ti == tr.info.track_idx && t >= ms.min(me) && t < ms.max(me))
                {
                    continue;
                }
                let o = start_byte + fi * 4;
                let l = i16::from_le_bytes([tr.pcm[o], tr.pcm[o + 1]]) as f32 * tr_vol;
                let r = i16::from_le_bytes([tr.pcm[o + 2], tr.pcm[o + 3]]) as f32 * tr_vol;
                acc[fi * 2] += l as i32;
                acc[fi * 2 + 1] += r as i32;
            }
        }
    }
    let mut out = vec![0_u8; byte_len];
    for (si, dst) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let s = ((acc[si] as f32) * master_gain).clamp(-32_768.0, 32_767.0) as i16;
        let b = s.to_le_bytes();
        dst[0] = b[0];
        dst[1] = b[1];
    }
    out
}

pub fn decode_audio_tracks_for_export(path: &Path, dur_hint: f32) -> Vec<(String, Sound)> {
    let cancel = AtomicBool::new(false);
    preload_audio_tracks(path, dur_hint, &cancel)
        .into_iter()
        .map(|t| (t.info.label, t.pcm))
        .collect()
}

fn probe_audio_track_specs(path: &Path, cancel: &AtomicBool) -> Vec<(usize, u32, String)> {
    if !path.exists() || cancel.load(Ordering::Acquire) {
        return Vec::new();
    }
    let mp4_names = crate::remuxer::probe_mp4_audio_track_names(path);
    let has_master = mp4_names.len() >= 2
        && mp4_names
            .first()
            .is_some_and(|n| crate::remuxer::is_mix_track_name(n));
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_err() {
            if com_ok {
                windows::Win32::System::Com::CoUninitialize();
            }
            return Vec::new();
        }
        let mut audio_indices: Vec<u32> = Vec::new();
        {
            let wide = to_wide_null(&path.to_string_lossy());
            if let Ok(reader) = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None) {
                for idx in 0..8_u32 {
                    if let Ok(mt) = reader.GetNativeMediaType(idx, 0) {
                        if mt.GetGUID(&MF_MT_MAJOR_TYPE).ok() == Some(MF_MEDIATYPE_AUDIO) {
                            audio_indices.push(idx);
                        }
                    }
                }
            }
        }
        let _ = MFShutdown();
        if com_ok {
            windows::Win32::System::Com::CoUninitialize();
        }
        if audio_indices.is_empty() {
            audio_indices.push(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32);
        } else if audio_indices.len() > 1 {
            audio_indices.reverse();
        }

        let start_skip = if has_master && audio_indices.len() >= 2 { 1 } else { 0 };
        let stem_count = audio_indices.len().saturating_sub(start_skip);
        let multi = stem_count > 1;
        audio_indices
            .into_iter()
            .skip(start_skip)
            .enumerate()
            .map(|(ord, aud_idx)| {
                let probed_name = mp4_names
                    .get(ord + start_skip)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty());
                let label = if let Some(name) = probed_name {
                    if name.eq_ignore_ascii_case("Rewind Audio") {
                        if !multi {
                            "Audio".to_owned()
                        } else if ord == 0 {
                            "Game Audio".to_owned()
                        } else if ord == 1 {
                            "Mic".to_owned()
                        } else {
                            format!("Audio {}", ord + 1)
                        }
                    } else {
                        name.to_owned()
                    }
                } else if !multi {
                    "Audio".to_owned()
                } else if ord == 0 {
                    "Game Audio".to_owned()
                } else if ord == 1 {
                    "Mic".to_owned()
                } else {
                    format!("Audio {}", ord + 1)
                };
                (ord, aud_idx, label)
            })
            .collect()
    }
}

fn decode_audio_tracks_from_specs(
    path: &Path,
    track_specs: &[(usize, u32, String)],
    dur_hint: f32,
    max_secs: Option<f32>,
    sequential_low_prio: bool,
    cancel: &AtomicBool,
) -> Vec<PreloadedAudioTrack> {
    if track_specs.is_empty() || cancel.load(Ordering::Acquire) {
        return Vec::new();
    }
    let (end_secs, bounded) = match max_secs {
        Some(limit) => (limit, true),
        None => (dur_hint.max(1.0) + 1.0, false),
    };
    if sequential_low_prio {
        unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_err() {
                if com_ok {
                    windows::Win32::System::Com::CoUninitialize();
                }
                return Vec::new();
            }
            let mut out = Vec::with_capacity(track_specs.len());
            for &(ord, aud_idx, ref label) in track_specs {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                if let Some(track_pcm) = decode_single_audio_stream_window_paced(
                    path, aud_idx, 0.0, end_secs, bounded, 64, cancel,
                ) {
                    if cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let peaks = compute_waveform_peaks(&track_pcm, 128);
                    out.push(PreloadedAudioTrack {
                        info: AudioTrackInfo {
                            track_idx: ord,
                            label: label.clone(),
                            peaks,
                        },
                        pcm: track_pcm,
                    });
                }
            }
            let _ = MFShutdown();
            if com_ok {
                windows::Win32::System::Com::CoUninitialize();
            }
            return out;
        }
    }
    unsafe {
        let mut decoded: Vec<Option<PreloadedAudioTrack>> =
            (0..track_specs.len()).map(|_| None).collect();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(track_specs.len());
            for &(ord, aud_idx, ref label) in track_specs {
                let lbl = label.clone();
                handles.push(scope.spawn(move || {
                    if cancel.load(Ordering::Acquire) {
                        return (ord, None);
                    }
                    let _ = windows::Win32::System::Threading::SetThreadPriority(
                        windows::Win32::System::Threading::GetCurrentThread(),
                        windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
                    );
                    let t_com = windows::Win32::System::Com::CoInitializeEx(
                        None,
                        windows::Win32::System::Com::COINIT_MULTITHREADED,
                    )
                    .is_ok();
                    let t_mf = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok();
                    let res = decode_single_audio_stream_window_paced(
                        path, aud_idx, 0.0, end_secs, bounded, 0, cancel,
                    )
                    .map(|track_pcm| {
                        let peaks = compute_waveform_peaks(&track_pcm, 128);
                        PreloadedAudioTrack {
                            info: AudioTrackInfo {
                                track_idx: ord,
                                label: lbl,
                                peaks,
                            },
                            pcm: track_pcm,
                        }
                    });
                    if t_mf {
                        let _ = MFShutdown();
                    }
                    if t_com {
                        windows::Win32::System::Com::CoUninitialize();
                    }
                    (ord, res)
                }));
            }
            for h in handles {
                if let Ok((ord, Some(track))) = h.join() {
                    if let Some(slot) = decoded.get_mut(ord) {
                        *slot = Some(track);
                    }
                }
            }
        });
        decoded.into_iter().flatten().collect()
    }
}

fn preload_audio_tracks(path: &Path, dur_hint: f32, cancel: &AtomicBool) -> Vec<PreloadedAudioTrack> {
    let specs = probe_audio_track_specs(path, cancel);
    decode_audio_tracks_from_specs(path, &specs, dur_hint, None, false, cancel)
}

struct SyncMfReader {
    reader: ManuallyDrop<IMFSourceReader>,
    container_dims: Option<(u32, u32)>,
    width: u32,
    height: u32,
    coded_height: u32,
    crop_x: u32,
    crop_y: u32,
    stride: u32,
    nominal_range: u32,
    is_nv12: bool,
    com_ok: bool,
}

impl SyncMfReader {
    fn open(path: &Path) -> Result<Self, String> {
        Self::open_tuned(path, false)
    }

    fn open_tuned(path: &Path, low_latency: bool) -> Result<Self, String> {
        if !path.exists() {
            return Err("Video file does not exist".to_owned());
        }
        unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                if com_ok {
                    windows::Win32::System::Com::CoUninitialize();
                }
                return Err(format!("MFStartup: {e}"));
            }

            let wide = to_wide_null(&path.to_string_lossy());
            let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

            let nv12_attempt = (|| -> Option<Self> {
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 2).ok()?;
                let attrs = attrs?;
                let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
                if low_latency {
                    let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
                }

                let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs).ok()?;
                let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                let _ = reader.SetStreamSelection(stream_idx, true);
                let container_dims = read_native_dims(&reader, stream_idx);
                let nv12_mt = MFCreateMediaType().ok()?;
                nv12_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO).ok()?;
                nv12_mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).ok()?;
                reader.SetCurrentMediaType(stream_idx, None, &nv12_mt).ok()?;

                let cur_mt = reader.GetCurrentMediaType(stream_idx).ok()?;
                let packed = cur_mt
                    .GetUINT64(&MF_MT_FRAME_SIZE)
                    .unwrap_or(((1280_u64) << 32) | 720);
                let (coded_w, coded_h) = unpack_u32_pair(packed);
                let (crop_x, crop_y, width, height) =
                    if let Some((cx, cy, aw, ah)) = read_display_crop_from_mt(&cur_mt) {
                        (cx, cy, aw.min(coded_w).max(2), ah.min(coded_h).max(2))
                    } else if let Some((cw, ch)) = container_dims {
                        (
                            0,
                            0,
                            if cw > 0 && cw <= coded_w { cw } else { coded_w }.max(2),
                            if ch > 0 && ch <= coded_h { ch } else { coded_h }.max(2),
                        )
                    } else {
                        (0, 0, coded_w.max(2), coded_h.max(2))
                    };
                let raw_stride = cur_mt.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(coded_w.max(width)) as i32;
                let stride = raw_stride.unsigned_abs().max(coded_w).max(width).max(2);
                let nominal_range = match cur_mt.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) {
                    Ok(1) => 2,
                    _ => 1,
                };
                Some(Self {
                    reader: ManuallyDrop::new(reader),
                    container_dims,
                    width,
                    height,
                    coded_height: coded_h.max(height),
                    crop_x,
                    crop_y,
                    stride,
                    nominal_range,
                    is_nv12: true,
                    com_ok,
                })
            })();

            if let Some(me) = nv12_attempt {
                return Ok(me);
            }

            let res = (|| -> Result<Self, String> {
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 2).map_err(|e| format!("MFCreateAttributes: {e}"))?;
                let attrs = attrs.ok_or_else(|| "Missing IMFAttributes".to_owned())?;
                let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
                let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);

                let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs)
                    .map_err(|e| format!("MFCreateSourceReaderFromURL: {e}"))?;
                let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                let _ = reader.SetStreamSelection(stream_idx, true);
                let container_dims = read_native_dims(&reader, stream_idx);
                let rgb_mt = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType: {e}"))?;
                rgb_mt
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_VIDEO)
                    .map_err(|e| e.to_string())?;
                rgb_mt
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                    .map_err(|e| e.to_string())?;
                reader
                    .SetCurrentMediaType(stream_idx, None, &rgb_mt)
                    .map_err(|e| format!("SetCurrentMediaType RGB32: {e}"))?;

                let cur_mt = reader
                    .GetCurrentMediaType(stream_idx)
                    .map_err(|e| format!("GetCurrentMediaType: {e}"))?;
                let packed = cur_mt
                    .GetUINT64(&MF_MT_FRAME_SIZE)
                    .unwrap_or(((1280_u64) << 32) | 720);
                let (coded_w, coded_h) = unpack_u32_pair(packed);
                let (crop_x, crop_y, w, h) =
                    if let Some((cx, cy, aw, ah)) = read_display_crop_from_mt(&cur_mt) {
                        (cx, cy, aw.min(coded_w).max(2), ah.min(coded_h).max(2))
                    } else if let Some((cw, ch)) = container_dims {
                        (
                            0,
                            0,
                            if cw > 0 && cw <= coded_w { cw } else { coded_w }.max(2),
                            if ch > 0 && ch <= coded_h { ch } else { coded_h }.max(2),
                        )
                    } else {
                        (0, 0, coded_w.max(2), coded_h.max(2))
                    };
                let raw_stride = cur_mt
                    .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                    .unwrap_or(coded_w.saturating_mul(4)) as i32;
                let stride = raw_stride.unsigned_abs().max(w.saturating_mul(4)).max(4);
                Ok(Self {
                    reader: ManuallyDrop::new(reader),
                    container_dims,
                    width: w,
                    height: h,
                    coded_height: coded_h.max(h),
                    crop_x,
                    crop_y,
                    stride,
                    nominal_range: 1,
                    is_nv12: false,
                    com_ok,
                })
            })();

            if res.is_err() {
                let _ = MFShutdown();
                if com_ok {
                    windows::Win32::System::Com::CoUninitialize();
                }
            }
            res
        }
    }

    fn seek(&mut self, secs: f32) {
        let pos_100ns = (secs.max(0.0) * 10_000_000.0) as i64;
        let pv = RawI64PropVariant {
            vt: 20,
            w1: 0,
            w2: 0,
            w3: 0,
            val: pos_100ns,
            _pad: 0,
        };
        unsafe {
            let _ = self.reader.SetCurrentPosition(
                &GUID::zeroed(),
                &pv as *const _ as *const windows::core::PROPVARIANT,
            );
        }
    }

    #[allow(clippy::type_complexity)]
    fn read_video_frame_rgba(&mut self, max_w: u32) -> Result<Option<(u32, u32, Vec<u8>, f32)>, ()> {
        self.read_video_frame_rgba_paced(max_w, f32::NEG_INFINITY, 8)
    }

    #[allow(clippy::type_complexity)]
    fn read_video_frame_rgba_paced(
        &mut self,
        max_w: u32,
        min_pts: f32,
        max_steps: u32,
    ) -> Result<Option<(u32, u32, Vec<u8>, f32)>, ()> {
        let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        unsafe {
            let mut steps = 0;
            while steps < max_steps {
                let mut flags = 0_u32;
                let mut ts_100ns = 0_i64;
                let mut sample: Option<IMFSample> = None;
                if self
                    .reader
                    .ReadSample(
                        stream_idx,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut ts_100ns),
                        Some(&mut sample),
                    )
                    .is_err()
                {
                    return Err(());
                }
                if (flags & 0x10) != 0 {
                    if let Ok(cur_mt) = self.reader.GetCurrentMediaType(stream_idx) {
                        if let Ok(packed) = cur_mt.GetUINT64(&MF_MT_FRAME_SIZE) {
                            let (coded_w, coded_h) = unpack_u32_pair(packed);
                            self.coded_height = coded_h.max(2);
                            let (crop_x, crop_y, w, h) =
                                if let Some((cx, cy, aw, ah)) = read_display_crop_from_mt(&cur_mt) {
                                    (cx, cy, aw.min(coded_w).max(2), ah.min(coded_h).max(2))
                                } else if let Some((cw, ch)) = self.container_dims {
                                    (
                                        0,
                                        0,
                                        if cw > 0 && cw <= coded_w { cw } else { coded_w }.max(2),
                                        if ch > 0 && ch <= coded_h { ch } else { coded_h }.max(2),
                                    )
                                } else {
                                    (0, 0, coded_w.max(2), coded_h.max(2))
                                };
                            self.crop_x = crop_x;
                            self.crop_y = crop_y;
                            self.width = w;
                            self.height = h;
                            self.coded_height = self.coded_height.max(self.height);
                            if let Ok(st) = cur_mt.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
                                let signed = st as i32;
                                let min_st = if self.is_nv12 {
                                    coded_w.max(self.width)
                                } else {
                                    self.width.saturating_mul(4)
                                };
                                self.stride = signed.unsigned_abs().max(min_st);
                            }
                            self.nominal_range = match cur_mt.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) {
                                Ok(1) => 2,
                                _ => 1,
                            };
                        }
                    }
                }
                if (flags & 0x02) != 0 {
                    return Ok(None);
                }
                if sample.as_ref().is_some_and(is_hidden_frame) {
                    continue;
                }
                steps += 1;
                if let Some(s) = sample {
                    let pts = (ts_100ns as f32) / 10_000_000.0;
                    if pts < min_pts {
                        continue;
                    }
                    let Ok(buf): Result<IMFMediaBuffer, _> = s.ConvertToContiguousBuffer() else {
                        continue;
                    };
                    let mut ptr: *mut u8 = std::ptr::null_mut();
                    let mut len = 0_u32;
                    if buf.Lock(&mut ptr, None, Some(&mut len)).is_err() {
                        continue;
                    }
                    let out = if !ptr.is_null() && len > 0 {
                        let raw = std::slice::from_raw_parts(ptr, len as usize);
                        if self.is_nv12 {
                            let need = (self.stride as usize)
                                .checked_mul(self.coded_height as usize)
                                .and_then(|v| v.checked_mul(3))
                                .map(|v| v / 2);
                            if self.width <= 16384
                                && self.height <= 16384
                                && need.is_some_and(|n| raw.len() >= n)
                            {
                                Some(nv12_to_display_rgba(
                                    raw,
                                    self.stride,
                                    self.coded_height,
                                    self.crop_x,
                                    self.crop_y,
                                    self.width,
                                    self.height,
                                    self.nominal_range,
                                    max_w,
                                ))
                            } else {
                                None
                            }
                        } else {
                            let byte_stride = (self.stride as usize)
                                .max((self.width.saturating_add(self.crop_x) as usize).saturating_mul(4));
                            let expected = byte_stride
                                .checked_mul(self.height.saturating_add(self.crop_y) as usize);
                            if self.width <= 16384
                                && self.height <= 16384
                                && expected.is_some_and(|exp| raw.len() >= exp)
                            {
                                let exp = expected.unwrap_or(0);
                                Some(bgra_to_display_rgba(
                                    &raw[..exp],
                                    self.crop_x,
                                    self.crop_y,
                                    self.width,
                                    self.height,
                                    byte_stride,
                                    max_w,
                                ))
                            } else {
                                None
                            }
                        }
                    } else {
                        None
                    };
                    let _ = buf.Unlock();
                    if let Some((dw, dh, rgba)) = out {
                        return Ok(Some((dw, dh, rgba, pts)));
                    }
                }
            }
        }
        Err(())
    }
}

impl Drop for SyncMfReader {
    fn drop(&mut self) {
        unsafe {
            ManuallyDrop::drop(&mut self.reader);
            let _ = MFShutdown();
            if self.com_ok {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

const BG_VIDEO_UPLOAD_MS: u128 = 84;

fn bg_video_blur_frame(w: u32, h: u32, rgba: Vec<u8>, blur_px: u32) -> (u32, u32, Vec<u8>) {
    if blur_px == 0 || w < 4 || h < 4 {
        return (w, h, rgba);
    }
    let Some(buf) = image::RgbaImage::from_raw(w, h, rgba) else {
        return (w, h, Vec::new());
    };
    let small = image::imageops::resize(
        &buf,
        (w / 2).max(2),
        (h / 2).max(2),
        image::imageops::FilterType::Triangle,
    );
    let blurred = image::imageops::blur(&small, (blur_px as f32) * 0.45 * 0.5);
    let out = image::imageops::resize(&blurred, w, h, image::imageops::FilterType::Triangle);
    (w, h, out.into_raw())
}

type BgVideoSlot = Arc<Mutex<Option<(u64, u32, u32, Vec<u8>)>>>;

pub struct BgVideoDecoder {
    slot: BgVideoSlot,
    pause: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl BgVideoDecoder {
    pub fn open(path: &Path, max_w: u32, blur_px: u32) -> Result<Self, String> {
        if !path.exists() {
            return Err("Video file does not exist".to_owned());
        }
        let path_owned = path.to_path_buf();
        let slot = Arc::new(Mutex::new(None));
        let pause = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let slot_w = slot.clone();
        let pause_w = pause.clone();
        let cancel_w = cancel.clone();
        let alive_w = alive.clone();
        let worker = thread::spawn(move || {
            let Ok(mut reader) = SyncMfReader::open(&path_owned) else {
                alive_w.store(false, Ordering::Release);
                return;
            };
            let mut seq = 0_u64;
            let mut fails = 0_u32;
            let mut loops = 0_u32;
            let mut base_pts: Option<f32> = None;
            let mut base_wall = std::time::Instant::now();
            let mut next_pts = f32::NEG_INFINITY;
            let mut last_upload = std::time::Instant::now()
                .checked_sub(Duration::from_millis(BG_VIDEO_UPLOAD_MS as u64))
                .unwrap_or_else(std::time::Instant::now);
            loop {
                if cancel_w.load(Ordering::Acquire) {
                    break;
                }
                if pause_w.load(Ordering::Acquire) {
                    base_pts = None;
                    next_pts = f32::NEG_INFINITY;
                    thread::sleep(std::time::Duration::from_millis(15));
                    continue;
                }
                let busy = slot_w.lock().map(|g| g.is_some()).unwrap_or(true);
                if busy {
                    thread::sleep(std::time::Duration::from_millis(15));
                    continue;
                }
                match reader.read_video_frame_rgba_paced(max_w, next_pts, 16) {
                    Ok(Some((w, h, rgba, pts))) => {
                        fails = 0;
                        loops = 0;
                        if base_pts.is_none() || pts < base_pts.unwrap_or(pts) {
                            base_pts = Some(pts);
                            base_wall = std::time::Instant::now();
                        }
                        let rel = (pts - base_pts.unwrap_or(pts)).max(0.0);
                        let target = base_wall + std::time::Duration::from_secs_f32(rel);
                        let now = std::time::Instant::now();
                        if target > now {
                            let wait = target - now;
                            if wait > std::time::Duration::from_secs(2) {
                                base_pts = Some(pts);
                                base_wall = now;
                            } else {
                                while !cancel_w.load(Ordering::Acquire)
                                    && !pause_w.load(Ordering::Acquire)
                                {
                                    let cur = std::time::Instant::now();
                                    if cur >= target {
                                        break;
                                    }
                                    thread::sleep(
                                        (target - cur).min(std::time::Duration::from_millis(15)),
                                    );
                                }
                            }
                        }
                        if cancel_w.load(Ordering::Acquire) {
                            break;
                        }
                        if pause_w.load(Ordering::Acquire) {
                            base_pts = None;
                            next_pts = f32::NEG_INFINITY;
                            continue;
                        }
                        next_pts = pts + (BG_VIDEO_UPLOAD_MS as f32 / 1000.0);
                        if last_upload.elapsed().as_millis() >= BG_VIDEO_UPLOAD_MS {
                            let (w2, h2, rgba2) = bg_video_blur_frame(w, h, rgba, blur_px);
                            seq = seq.wrapping_add(1);
                            if let Ok(mut g) = slot_w.lock() {
                                *g = Some((seq, w2, h2, rgba2));
                            }
                            last_upload = std::time::Instant::now();
                        }
                    }
                    Ok(None) => {
                        loops = loops.saturating_add(1);
                        if loops > 6 {
                            break;
                        }
                        reader.seek(0.0);
                        base_pts = None;
                        next_pts = f32::NEG_INFINITY;
                        if loops > 2 {
                            thread::sleep(std::time::Duration::from_millis(250));
                        }
                    }
                    Err(()) => {
                        fails = fails.saturating_add(1);
                        if fails > 4 {
                            break;
                        }
                        reader.seek(0.0);
                        base_pts = None;
                        next_pts = f32::NEG_INFINITY;
                        thread::sleep(std::time::Duration::from_millis(200));
                    }
                }
            }
            alive_w.store(false, Ordering::Release);
        });
        Ok(Self {
            slot,
            pause,
            cancel,
            alive,
            worker: Some(worker),
        })
    }

    pub fn take_frame(&self) -> Option<(u64, u32, u32, Vec<u8>)> {
        self.slot.lock().ok().and_then(|mut g| g.take())
    }

    pub fn set_paused(&self, paused: bool) {
        self.pause.store(paused, Ordering::Release);
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
}

impl Drop for BgVideoDecoder {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.worker.take();
    }
}

#[derive(Clone, Copy)]
struct SeekRequest {
    secs: f32,
    seq: u64,
    exact: bool,
}

enum PlayerCmd {
    SetPlaying(bool),
    Seek(SeekRequest),
    SetGain(f32),
    SetTargetDims(u32, u32),
    SetZeroCopy(bool),
    SetTrackVolumes(Vec<(usize, f32)>),
    SetSpeed(f32),
    SetEditState {
        muted_tracks: Vec<usize>,
        audio_mute_ranges: Vec<(usize, f32, f32)>,
        cut_ranges: Vec<(f32, f32)>,
    },
    Stop,
}

struct DecodedFrame {
    pts: f32,
    frame: BlitResult,
}

struct PlayerShared {
    latest_frame: Option<ColorImage>,
    latest_zc: Option<ZeroCopyFrame>,
    latest_nv12: Option<Nv12Frame>,
    warmup_zc: Option<ZeroCopyFrame>,
    frame_seq: u64,
    pos_secs: f32,
    asked_seek: u64,
    done_seek: u64,
    native_dims: (u32, u32),
    preload_ready: bool,
    preload_progress: f32,
    audio_tracks: Vec<AudioTrackInfo>,
    audio_pending: bool,
}

impl PlayerShared {
    fn set_pos(&mut self, secs: f32) {
        if self.asked_seek == self.done_seek {
            self.pos_secs = secs;
        }
    }

    fn seek_here(&self) -> SeekRequest {
        SeekRequest {
            secs: self.pos_secs,
            seq: self.done_seek,
            exact: true,
        }
    }
}

struct FramePoolInner {
    pixel_len: usize,
    free: Vec<Vec<Color32>>,
    cap: usize,
}

#[derive(Clone)]
struct FrameBufferPool {
    inner: Arc<Mutex<FramePoolInner>>,
}

fn commit_color_pages(buf: &mut [Color32]) {
    if buf.is_empty() {
        return;
    }
    let stride = (4096 / std::mem::size_of::<Color32>()).max(1);
    let ptr = buf.as_mut_ptr();
    let len = buf.len();
    let mut i = 0_usize;
    while i < len {
        unsafe {
            std::ptr::write_volatile(ptr.add(i), Color32::BLACK);
        }
        i += stride;
    }
    unsafe {
        std::ptr::write_volatile(ptr.add(len - 1), Color32::BLACK);
    }
}

impl FrameBufferPool {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FramePoolInner {
                pixel_len: 0,
                free: Vec::new(),
                cap: 0,
            })),
        }
    }

    fn preallocate(&self, pixel_len: usize, count: usize) {
        if pixel_len == 0 || count == 0 {
            return;
        }
        let mut allocated = Vec::with_capacity(count);
        for _ in 0..count {
            let mut v = Vec::new();
            if v.try_reserve_exact(pixel_len).is_ok() {
                v.resize(pixel_len, Color32::BLACK);
                commit_color_pages(&mut v);
                allocated.push(v);
            } else {
                break;
            }
        }
        if let Ok(mut g) = self.inner.lock() {
            g.pixel_len = pixel_len;
            g.cap = count.max(4);
            g.free = allocated;
        }
    }

    fn set_pixel_len(&self, pixel_len: usize, cap: usize) {
        if let Ok(mut g) = self.inner.lock() {
            g.pixel_len = pixel_len;
            g.cap = cap.max(4);
        }
    }

    fn take(&self, pixel_len: usize) -> Vec<Color32> {
        if let Ok(mut g) = self.inner.lock() {
            while let Some(mut v) = g.free.pop() {
                if v.capacity() >= pixel_len {
                    if v.len() != pixel_len {
                        v.resize(pixel_len, Color32::BLACK);
                    }
                    return v;
                }
            }
        }
        let mut v = vec![Color32::BLACK; pixel_len];
        commit_color_pages(&mut v);
        v
    }

    fn recycle(&self, buf: Vec<Color32>) {
        if buf.capacity() == 0 {
            return;
        }
        if let Ok(mut g) = self.inner.lock() {
            if (g.pixel_len == 0 || buf.capacity() >= g.pixel_len) && g.free.len() < g.cap {
                g.free.push(buf);
            }
        }
    }

    fn recycle_image(&self, img: ColorImage) {
        self.recycle(img.pixels);
    }
}

pub struct VideoDecoder {
    cmd_tx: Sender<PlayerCmd>,
    shared: Arc<Mutex<PlayerShared>>,
    cancel: Arc<AtomicBool>,
    gl_warmed: Arc<AtomicBool>,
    unfocused: Arc<AtomicBool>,
    repaint_pending: Arc<AtomicBool>,
    seek_seq: Arc<AtomicU64>,
    last_playing: AtomicBool,
    last_gain_bits: AtomicU32,
    last_speed_bits: AtomicU32,
    pool: FrameBufferPool,
    worker: Option<JoinHandle<()>>,
}

impl VideoDecoder {
    pub fn open(path: &Path, duration_hint_secs: f32) -> Result<Self, String> {
        Self::open_with_ctx(path, duration_hint_secs, None, false)
    }

    pub fn open_with_ctx(
        path: &Path,
        duration_hint_secs: f32,
        ctx: Option<egui::Context>,
        initial_zero_copy: bool,
    ) -> Result<Self, String> {
        if !path.exists() {
            return Err("Video file does not exist".to_owned());
        }
        let dur_hint = if duration_hint_secs > 0.0 {
            duration_hint_secs
        } else {
            30.0
        };
        let path_owned = path.to_path_buf();
        let (cmd_tx, cmd_rx) = mpsc::channel::<PlayerCmd>();
        let shared = Arc::new(Mutex::new(PlayerShared {
            latest_frame: None,
            latest_zc: None,
            latest_nv12: None,
            warmup_zc: None,
            frame_seq: 0,
            pos_secs: 0.0,
            asked_seek: 0,
            done_seek: 0,
            native_dims: (0, 0),
            preload_ready: false,
            preload_progress: 0.0,
            audio_tracks: Vec::new(),
            audio_pending: false,
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let gl_warmed = Arc::new(AtomicBool::new(false));
        let unfocused = Arc::new(AtomicBool::new(false));
        let repaint_pending = Arc::new(AtomicBool::new(false));
        let seek_seq = Arc::new(AtomicU64::new(0));
        let pool = FrameBufferPool::new();
        let shared_w = shared.clone();
        let cancel_w = cancel.clone();
        let gl_warmed_w = gl_warmed.clone();
        let unfocused_w = unfocused.clone();
        let repaint_pending_w = repaint_pending.clone();
        let seek_seq_w = seek_seq.clone();
        let pool_w = pool.clone();
        let worker = thread::spawn(move || {
            run_player_worker(
                path_owned,
                dur_hint,
                cmd_rx,
                shared_w,
                cancel_w,
                gl_warmed_w,
                unfocused_w,
                repaint_pending_w,
                seek_seq_w,
                pool_w,
                ctx,
                initial_zero_copy,
            )
        });
        Ok(Self {
            cmd_tx,
            shared,
            cancel,
            gl_warmed,
            unfocused,
            repaint_pending,
            seek_seq,
            last_playing: AtomicBool::new(true),
            last_gain_bits: AtomicU32::new(0.85_f32.to_bits()),
            last_speed_bits: AtomicU32::new(1.0_f32.to_bits()),
            pool,
            worker: Some(worker),
        })
    }

    pub fn gl_warmed_flag(&self) -> Arc<AtomicBool> {
        self.gl_warmed.clone()
    }

    pub fn set_unfocused(&self, unfocused: bool) {
        self.unfocused.store(unfocused, Ordering::Release);
    }

    pub fn take_warmup_zero_copy(&self) -> Option<ZeroCopyFrame> {
        self.shared.lock().ok()?.warmup_zc.take()
    }

    pub fn recycle_frame_pixels(&self, pixels: Vec<Color32>) {
        self.pool.recycle(pixels);
    }

    pub fn set_playing(&self, playing: bool) {
        if self.last_playing.swap(playing, Ordering::AcqRel) != playing {
            let _ = self.cmd_tx.send(PlayerCmd::SetPlaying(playing));
        }
    }

    pub fn seek(&self, secs: f32) {
        self.request_seek(secs, true);
    }

    pub fn scrub(&self, secs: f32) {
        self.request_seek(secs, false);
    }

    fn request_seek(&self, secs: f32, exact: bool) {
        let secs = secs.max(0.0);
        let Ok(mut g) = self.shared.lock() else {
            return;
        };
        g.asked_seek += 1;
        g.pos_secs = secs;
        let seq = g.asked_seek;
        self.seek_seq.store(seq, Ordering::Release);
        let _ = self.cmd_tx.send(PlayerCmd::Seek(SeekRequest { secs, seq, exact }));
    }

    pub fn set_audio_gain(&self, gain: f32) {
        let clamped = gain.clamp(0.0, 1.0);
        let prev = f32::from_bits(self.last_gain_bits.swap(clamped.to_bits(), Ordering::AcqRel));
        if (prev - clamped).abs() > 0.0005 {
            let _ = self.cmd_tx.send(PlayerCmd::SetGain(clamped));
        }
    }

    pub fn set_speed(&self, speed: f32) {
        let speed = crate::stretch::clip_speed(speed);
        if self.last_speed_bits.swap(speed.to_bits(), Ordering::AcqRel) != speed.to_bits() {
            let _ = self.cmd_tx.send(PlayerCmd::SetSpeed(speed));
        }
    }

    pub fn set_edit_state(
        &self,
        muted_tracks: Vec<usize>,
        audio_mute_ranges: Vec<(usize, f32, f32)>,
        cut_ranges: Vec<(f32, f32)>,
    ) {
        let _ = self.cmd_tx.send(PlayerCmd::SetEditState {
            muted_tracks,
            audio_mute_ranges,
            cut_ranges,
        });
    }

    pub fn set_track_volumes(&self, volumes: Vec<(usize, f32)>) {
        let _ = self.cmd_tx.send(PlayerCmd::SetTrackVolumes(volumes));
    }

    pub fn set_target_dims(&self, w: u32, h: u32) {
        let _ = self.cmd_tx.send(PlayerCmd::SetTargetDims(w, h));
    }

    pub fn set_zero_copy(&self, enabled: bool) {
        let _ = self.cmd_tx.send(PlayerCmd::SetZeroCopy(enabled));
    }

    pub fn take_latest_zero_copy(&self, last_seq: &mut u64) -> Option<ZeroCopyFrame> {
        let mut guard = self.shared.lock().ok()?;
        self.repaint_pending.store(false, Ordering::Release);
        if guard.frame_seq > *last_seq && guard.latest_zc.is_some() {
            *last_seq = guard.frame_seq;
            guard.latest_frame = None;
            guard.latest_zc.take()
        } else {
            None
        }
    }

    pub fn audio_tracks(&self) -> Vec<AudioTrackInfo> {
        self.shared
            .lock()
            .map(|g| g.audio_tracks.clone())
            .unwrap_or_default()
    }

    pub fn audio_pending(&self) -> bool {
        self.shared.lock().is_ok_and(|g| g.audio_pending)
    }

    pub fn preload_progress(&self) -> (bool, f32) {
        self.shared
            .lock()
            .map(|g| (g.preload_ready, g.preload_progress))
            .unwrap_or((true, 1.0))
    }

    pub fn take_latest_frame(&self, last_seq: &mut u64) -> Option<ColorImage> {
        let mut guard = self.shared.lock().ok()?;
        self.repaint_pending.store(false, Ordering::Release);
        if guard.frame_seq > *last_seq && guard.latest_frame.is_some() {
            *last_seq = guard.frame_seq;
            guard.latest_frame.take()
        } else {
            None
        }
    }

    pub fn take_latest_nv12(&self, last_seq: &mut u64) -> Option<Nv12Frame> {
        let mut guard = self.shared.lock().ok()?;
        self.repaint_pending.store(false, Ordering::Release);
        if guard.frame_seq > *last_seq && guard.latest_nv12.is_some() {
            *last_seq = guard.frame_seq;
            guard.latest_frame = None;
            guard.latest_zc = None;
            guard.latest_nv12.take()
        } else {
            None
        }
    }

    pub fn current_pos_secs(&self) -> f32 {
        self.shared.lock().map(|g| g.pos_secs).unwrap_or(0.0)
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(PlayerCmd::Stop);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn buffer_capacity_for_dims(w: u32, h: u32) -> usize {
    buffer_capacity_for_mode(w, h, false)
}

fn buffer_capacity_for_mode(w: u32, h: u32, is_nv12: bool) -> usize {
    let budget_bytes: usize = if is_nv12 {
        48 * 1024 * 1024
    } else {
        64 * 1024 * 1024
    };
    let px = (w.max(1) as usize).saturating_mul(h.max(1) as usize);
    let bytes_per_frame = if is_nv12 {
        (px.saturating_mul(3) / 2).max(1)
    } else {
        px.saturating_mul(4).max(1)
    };
    (budget_bytes / bytes_per_frame).clamp(4, 8)
}

#[inline]
fn monotonic_playback_pos(
    raw_target: f32,
    last_presented_pts: f32,
    last_reported_pos: f32,
    total_dur: f32,
) -> f32 {
    raw_target
        .max(last_presented_pts)
        .max(last_reported_pos)
        .clamp(0.0, total_dur.max(0.0))
}

#[inline]
fn should_catchup_seek(behind_secs: f32, since_last_catchup: Duration) -> bool {
    behind_secs > 0.75 && since_last_catchup >= Duration::from_millis(1000)
}

fn push_frame_to_shared(
    shared: &Arc<Mutex<PlayerShared>>,
    frame: BlitResult,
    pos_secs: Option<f32>,
    pool: &FrameBufferPool,
    ctx: Option<&egui::Context>,
    repaint_pending: &AtomicBool,
) {
    let mut should_repaint = false;
    let displaced = if let Ok(mut g) = shared.lock() {
        let prev = match frame {
            BlitResult::Image(img) => {
                g.latest_zc = None;
                g.latest_nv12 = None;
                g.latest_frame.replace(img)
            }
            BlitResult::ZeroCopy(zc) => {
                g.latest_nv12 = None;
                g.latest_zc = Some(zc);
                g.latest_frame.take()
            }
            BlitResult::Nv12(nv12) => {
                g.latest_zc = None;
                g.latest_nv12 = Some(nv12);
                g.latest_frame.take()
            }
        };
        g.frame_seq += 1;
        if let Some(pos) = pos_secs {
            g.set_pos(pos);
        }
        if ctx.is_some() && !repaint_pending.swap(true, Ordering::AcqRel) {
            should_repaint = true;
        }
        prev
    } else {
        None
    };
    if let Some(old) = displaced {
        pool.recycle_image(old);
    }
    if should_repaint {
        if let Some(c) = ctx {
            c.request_repaint();
        }
    }
}

fn drain_queue_to_pool(queue: &mut VecDeque<DecodedFrame>, pool: &FrameBufferPool) {
    while let Some(f) = queue.pop_front() {
        if let BlitResult::Image(img) = f.frame {
            pool.recycle_image(img);
        }
    }
}

const MAX_CONSECUTIVE_DECODE_ERRORS: u32 = 8;

fn catchup_seek_target_secs(kf: f32) -> f32 {
    (kf + 0.005).max(0.0)
}

fn should_mark_eof_on_decode_error(consecutive_errors: u32) -> bool {
    consecutive_errors >= MAX_CONSECUTIVE_DECODE_ERRORS
}

#[allow(clippy::too_many_arguments)]
fn run_player_worker(
    path: std::path::PathBuf,
    dur_hint: f32,
    cmd_rx: Receiver<PlayerCmd>,
    shared: Arc<Mutex<PlayerShared>>,
    cancel: Arc<AtomicBool>,
    gl_warmed: Arc<AtomicBool>,
    unfocused: Arc<AtomicBool>,
    repaint_pending: Arc<AtomicBool>,
    seek_seq: Arc<AtomicU64>,
    pool: FrameBufferPool,
    ctx: Option<egui::Context>,
    initial_zero_copy: bool,
) {
    const AUDIO_STAGE1_SECS: f32 = 10.0;
    const CARD_PICTURES_PER_SEC: f32 = 125.0;
    let audio_path = path.clone();
    let audio_cancel = cancel.clone();
    let (stage1_tx, stage1_rx) =
        mpsc::channel::<(Vec<PreloadedAudioTrack>, Option<PcmWaveOutPlayer>, bool)>();
    let (stage2_tx, stage2_rx) = mpsc::channel::<Vec<PreloadedAudioTrack>>();
    let audio_thread = thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Threading::SetThreadPriority(
                windows::Win32::System::Threading::GetCurrentThread(),
                windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
            );
        }
        let specs = probe_audio_track_specs(&audio_path, &audio_cancel);
        if specs.is_empty() || audio_cancel.load(Ordering::Acquire) {
            let _ = stage1_tx.send((Vec::new(), None, false));
            return;
        }
        let need_stage2 = dur_hint > AUDIO_STAGE1_SECS + 1.0;
        let stage1_tracks = decode_audio_tracks_from_specs(
            &audio_path,
            &specs,
            dur_hint,
            need_stage2.then_some(AUDIO_STAGE1_SECS),
            false,
            &audio_cancel,
        );
        let wo = if !stage1_tracks.is_empty() && !audio_cancel.load(Ordering::Acquire) {
            PcmWaveOutPlayer::open()
        } else {
            None
        };
        let has_more =
            need_stage2 && !stage1_tracks.is_empty() && !audio_cancel.load(Ordering::Acquire);
        let _ = stage1_tx.send((stage1_tracks, wo, has_more));
        if !has_more {
            return;
        }
        for _ in 0..8 {
            if audio_cancel.load(Ordering::Acquire) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        unsafe {
            let _ = windows::Win32::System::Threading::SetThreadPriority(
                windows::Win32::System::Threading::GetCurrentThread(),
                windows::Win32::System::Threading::THREAD_PRIORITY_LOWEST,
            );
        }
        let full_tracks = decode_audio_tracks_from_specs(
            &audio_path,
            &specs,
            dur_hint,
            None,
            true,
            &audio_cancel,
        );
        if !audio_cancel.load(Ordering::Acquire) && !full_tracks.is_empty() {
            let _ = stage2_tx.send(full_tracks);
        }
    });

    let Ok(mut video) = HwVideoReader::open(&path, initial_zero_copy) else {
        let _ = audio_thread.join();
        if let Ok(mut g) = shared.lock() {
            g.preload_ready = true;
            g.preload_progress = 1.0;
        }
        return;
    };

    if let Ok(mut g) = shared.lock() {
        g.native_dims = (video.width, video.height);
    }

    let mut spare: Option<HwVideoReader> = None;
    let mut spare_tried = false;
    let mut playing = true;
    let mut scrub_hold = false;
    let mut audio_gain = 0.85_f32;
    let mut speed = 1.0_f32;
    let mut stretcher: Option<crate::stretch::Stretcher> = None;
    let mut pending_seek: Option<SeekRequest> = None;
    let mut muted_tracks: Vec<usize> = Vec::new();
    let mut track_volumes: Vec<(usize, f32)> = Vec::new();
    let mut audio_mute_ranges: Vec<(usize, f32, f32)> = Vec::new();
    let mut cut_ranges: Vec<(f32, f32)> = Vec::new();
    let mut abort_early = false;

    while let Ok(cmd) = cmd_rx.try_recv() {
        match cmd {
            PlayerCmd::Stop => {
                abort_early = true;
                break;
            }
            PlayerCmd::SetPlaying(p) => playing = p,
            PlayerCmd::Seek(s) => pending_seek = Some(s),
            PlayerCmd::SetGain(g) => audio_gain = g,
            PlayerCmd::SetTargetDims(w, h) => video.set_target_dims(w, h),
            PlayerCmd::SetZeroCopy(zc) => video.zero_copy = zc,
            PlayerCmd::SetTrackVolumes(tv) => track_volumes = tv,
            PlayerCmd::SetSpeed(s) => speed = s,
            PlayerCmd::SetEditState {
                muted_tracks: mt,
                audio_mute_ranges: amr,
                cut_ranges: cr,
            } => {
                muted_tracks = mt;
                audio_mute_ranges = amr;
                cut_ranges = cr;
            }
        }
    }
    if abort_early {
        drop(video);
        let _ = audio_thread.join();
        return;
    }

    let mut buffer_cap = if video.zero_copy {
        6
    } else {
        buffer_capacity_for_mode(video.width, video.height, video.emit_nv12)
    };
    if !video.zero_copy && !video.emit_nv12 {
        let frame_pixels = (video.width as usize).saturating_mul(video.height as usize);
        pool.preallocate(frame_pixels, buffer_cap);
    }
    let mut queue: VecDeque<DecodedFrame> = VecDeque::with_capacity(buffer_cap + 2);
    let mut eof = false;
    let mut max_seen_pts = 0.0_f32;
    let mut warmup_published = false;
    let keyframe_pts = crate::remuxer::probe_mp4_keyframe_times(&path);
    let mut display_hz = crate::win_ffi::display_refresh_hz();
    let mut min_blit_interval = 1.0 / ((display_hz.max(30) as f32) * 1.15);
    let mut last_hz_check = Instant::now();

    let initial_preload = if video.zero_copy { 6 } else { buffer_cap.min(6) };
    for i in 0..initial_preload {
        if cancel.load(Ordering::Acquire) {
            abort_early = true;
            break;
        }
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                PlayerCmd::Stop => {
                    abort_early = true;
                    break;
                }
                PlayerCmd::SetPlaying(p) => playing = p,
                PlayerCmd::Seek(s) => pending_seek = Some(s),
                PlayerCmd::SetGain(g) => audio_gain = g,
                PlayerCmd::SetTargetDims(w, h) => video.set_target_dims(w, h),
                PlayerCmd::SetZeroCopy(zc) => video.zero_copy = zc,
                PlayerCmd::SetTrackVolumes(tv) => track_volumes = tv,
                PlayerCmd::SetSpeed(s) => speed = s,
                PlayerCmd::SetEditState {
                    muted_tracks: mt,
                    audio_mute_ranges: amr,
                    cut_ranges: cr,
                } => {
                    muted_tracks = mt;
                    audio_mute_ranges = amr;
                    cut_ranges = cr;
                }
            }
        }
        if abort_early {
            break;
        }
        let preload_min_pts = queue
            .back()
            .map(|f| f.pts + min_blit_interval)
            .unwrap_or(0.0);
        match video.read_next_frame_paced(
            &pool,
            preload_min_pts,
            Duration::from_millis(28),
            &cancel,
        ) {
            ReadFrameResult::Frame(pts, frame) => {
                max_seen_pts = max_seen_pts.max(pts);
                queue.push_back(DecodedFrame { pts, frame });
                let prog = (((i + 1) as f32 / initial_preload.max(1) as f32) * 0.75).clamp(0.0, 0.75);
                if let Ok(mut g) = shared.lock() {
                    g.preload_progress = prog;
                }
            }
            ReadFrameResult::TimedOut => continue,
            ReadFrameResult::Eof | ReadFrameResult::Error => {
                eof = true;
                break;
            }
        }
    }

    if abort_early {
        drain_queue_to_pool(&mut queue, &pool);
        drop(video);
        let _ = audio_thread.join();
        return;
    }

    if video.zero_copy {
        if let Some(DecodedFrame {
            frame: BlitResult::ZeroCopy(ref zc),
            ..
        }) = queue.front()
        {
            if let Ok(mut g) = shared.lock() {
                g.warmup_zc = Some(zc.clone());
            }
            warmup_published = true;
            if let Some(c) = &ctx {
                c.request_repaint();
            }
        }
    }

    let mut track_pcms: Vec<PreloadedAudioTrack> = Vec::new();
    let mut wave_out: Option<PcmWaveOutPlayer> = None;
    let mut max_audio_bytes: usize = 0;
    let mut mix_accum: Vec<i32> = vec![0_i32; 4096];
    let mut stage1_done = false;
    let mut stage2_pending = false;
    let gate_start = Instant::now();

    loop {
        if cancel.load(Ordering::Acquire) {
            abort_early = true;
            break;
        }
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                PlayerCmd::Stop => {
                    abort_early = true;
                    break;
                }
                PlayerCmd::SetPlaying(p) => playing = p,
                PlayerCmd::Seek(s) => pending_seek = Some(s),
                PlayerCmd::SetGain(g) => audio_gain = g,
                PlayerCmd::SetTargetDims(w, h) => video.set_target_dims(w, h),
                PlayerCmd::SetZeroCopy(zc) => {
                    if video.zero_copy != zc {
                        video.zero_copy = zc;
                        drain_queue_to_pool(&mut queue, &pool);
                        let (ow, oh) = video.effective_out_dims();
                        buffer_cap = if zc { 6 } else { buffer_capacity_for_dims(ow, oh) };
                        if !zc {
                            pool.preallocate((ow as usize).saturating_mul(oh as usize), buffer_cap);
                            pending_seek = pending_seek.or(shared.lock().map(|g| g.seek_here()).ok());
                        }
                    }
                }
                PlayerCmd::SetTrackVolumes(tv) => track_volumes = tv,
                PlayerCmd::SetSpeed(s) => speed = s,
                PlayerCmd::SetEditState {
                    muted_tracks: mt,
                    audio_mute_ranges: amr,
                    cut_ranges: cr,
                } => {
                    muted_tracks = mt;
                    audio_mute_ranges = amr;
                    cut_ranges = cr;
                }
            }
        }
        if abort_early {
            break;
        }
        if !stage1_done {
            match stage1_rx.try_recv() {
                Ok((tracks, wo, has_more)) => {
                    stage1_done = true;
                    stage2_pending = has_more;
                    if !tracks.is_empty() {
                        if let Ok(mut g) = shared.lock() {
                            g.audio_tracks = tracks.iter().map(|t| t.info.clone()).collect();
                        }
                        max_audio_bytes =
                            tracks.iter().map(|t| t.pcm.len()).max().unwrap_or(0) & !3;
                        track_pcms = tracks;
                        wave_out = wo;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    stage1_done = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let gl_ok = !video.zero_copy
            || !warmup_published
            || gl_warmed.load(Ordering::Acquire)
            || gate_start.elapsed() >= Duration::from_millis(250);
        let audio_ok = stage1_done || gate_start.elapsed() >= Duration::from_millis(300);
        if gl_ok && audio_ok {
            break;
        }
        thread::sleep(Duration::from_millis(4));
    }

    if abort_early {
        drain_queue_to_pool(&mut queue, &pool);
        drop(video);
        let _ = audio_thread.join();
        return;
    }

    let mut stage1_pending = !stage1_done;
    let audio_dur = track_pcms
        .iter()
        .map(|t| (t.pcm.len() as f32) / (48_000.0 * 4.0))
        .fold(0.0_f32, f32::max);
    let mut total_dur = dur_hint.max(max_seen_pts).max(audio_dur).max(0.1);

    if pending_seek.is_some() {
        drain_queue_to_pool(&mut queue, &pool);
    } else if let Some(first) = queue.pop_front() {
        push_frame_to_shared(&shared, first.frame, Some(0.0), &pool, ctx.as_ref(), &repaint_pending);
    }

    if let Ok(mut g) = shared.lock() {
        g.warmup_zc = None;
        g.audio_pending = stage1_pending;
        g.preload_progress = 1.0;
        g.preload_ready = true;
    }
    if let Some(c) = &ctx {
        c.request_repaint();
    }

    let start_pos = shared.lock().map(|g| g.pos_secs).unwrap_or(0.0);
    let mut audio_cursor = (((start_pos * 48_000.0) as usize) * 4).min(max_audio_bytes) & !3;
    let mut audio_anchor_bytes: usize = audio_cursor;
    let mut play_anchor: Option<(Instant, f32)> = if playing {
        Some((Instant::now(), start_pos))
    } else {
        None
    };
    let mut timer_guard = if playing {
        Some(crate::win_ffi::TimerPeriodGuard::acquire_1ms())
    } else {
        None
    };
    let wait_timer = crate::win_ffi::HighResTimer::new();

    let mut last_seek_at: Option<Instant> = None;
    let mut last_av_sync_at = Instant::now();
    let mut last_presented_pts: f32 = start_pos;
    let mut last_reported_pos: f32 = start_pos;
    let mut last_video_pts: f32 = queue.back().map(|f| f.pts).unwrap_or(start_pos);
    let mut last_catchup_seek_at = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    let mut last_catchup_kf: Option<f32> = None;
    let mut decode_errors = 0_u32;
    let mut empty_loops = 0_u32;
    let mut resting: Option<HwVideoReader> = None;
    let mut scrubber: Option<HwVideoReader> = None;

    loop {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        for spare_reader in [&mut resting, &mut scrubber] {
            if spare_reader.as_ref().is_some_and(|r| r.idle_for(SPARE_READER_LIFE)) {
                *spare_reader = None;
            }
        }

        if stage1_pending {
            match stage1_rx.try_recv() {
                Ok((tracks, wo, has_more)) => {
                    stage1_pending = false;
                    stage2_pending = has_more;
                    if !tracks.is_empty() {
                        if let Ok(mut g) = shared.lock() {
                            g.audio_tracks = tracks.iter().map(|t| t.info.clone()).collect();
                        }
                        let adur = tracks
                            .iter()
                            .map(|t| (t.pcm.len() as f32) / (48_000.0 * 4.0))
                            .fold(0.0_f32, f32::max);
                        total_dur = total_dur.max(adur);
                        max_audio_bytes =
                            tracks.iter().map(|t| t.pcm.len()).max().unwrap_or(0) & !3;
                        track_pcms = tracks;
                        wave_out = wo;
                        let cur = play_anchor
                            .map(|(inst, origin_pts)| {
                                (origin_pts + inst.elapsed().as_secs_f32() * speed).clamp(0.0, total_dur)
                            })
                            .unwrap_or_else(|| shared.lock().map(|g| g.pos_secs).unwrap_or(0.0));
                        audio_cursor = (((cur * 48_000.0) as usize) * 4).min(max_audio_bytes) & !3;
                        audio_anchor_bytes = audio_cursor;
                        last_av_sync_at = Instant::now();
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    stage1_pending = false;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if !stage1_pending {
                if let Ok(mut g) = shared.lock() {
                    g.audio_pending = false;
                }
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            }
        }

        if stage2_pending {
            match stage2_rx.try_recv() {
                Ok(full_tracks) => {
                    stage2_pending = false;
                    if !full_tracks.is_empty() {
                        let old_max_bytes = max_audio_bytes;
                        if let Ok(mut g) = shared.lock() {
                            g.audio_tracks = full_tracks.iter().map(|t| t.info.clone()).collect();
                        }
                        let adur = full_tracks
                            .iter()
                            .map(|t| (t.pcm.len() as f32) / (48_000.0 * 4.0))
                            .fold(0.0_f32, f32::max);
                        total_dur = total_dur.max(adur);
                        max_audio_bytes =
                            full_tracks.iter().map(|t| t.pcm.len()).max().unwrap_or(0) & !3;
                        track_pcms = full_tracks;
                        let cur = play_anchor
                            .map(|(inst, origin_pts)| {
                                (origin_pts + inst.elapsed().as_secs_f32() * speed).clamp(0.0, total_dur)
                            })
                            .unwrap_or_else(|| shared.lock().map(|g| g.pos_secs).unwrap_or(0.0));
                        let cur_bytes = (((cur * 48_000.0) as usize) * 4).min(max_audio_bytes) & !3;
                        if cur_bytes >= old_max_bytes.saturating_sub(19_200) {
                            if let Some(wo) = &mut wave_out {
                                wo.reset();
                            }
                            audio_cursor = cur_bytes;
                            audio_anchor_bytes = cur_bytes;
                            last_av_sync_at = Instant::now();
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    stage2_pending = false;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        let mut seek_req: Option<SeekRequest> = pending_seek.take();
        let mut stop = false;
        let mut edit_dirty = false;

        let mut mute_flushed = false;
        let handle_cmd = |cmd: PlayerCmd,
                              playing: &mut bool,
                              scrub_hold: &mut bool,
                              audio_gain: &mut f32,
                              speed: &mut f32,
                              seek_req: &mut Option<SeekRequest>,
                              stop: &mut bool,
                              mute_flushed: &mut bool,
                              edit_dirty: &mut bool,
                              muted_tracks: &mut Vec<usize>,
                              track_volumes: &mut Vec<(usize, f32)>,
                              audio_mute_ranges: &mut Vec<(usize, f32, f32)>,
                              cut_ranges: &mut Vec<(f32, f32)>,
                              wave_out: &mut Option<PcmWaveOutPlayer>,
                              play_anchor: &mut Option<(Instant, f32)>,
                              timer_guard: &mut Option<crate::win_ffi::TimerPeriodGuard>,
                              video: &mut HwVideoReader,
                              buffer_cap: &mut usize,
                              queue: &mut VecDeque<DecodedFrame>,
                              shared: &Arc<Mutex<PlayerShared>>,
                              total_dur: f32| {
            match cmd {
                PlayerCmd::Stop => *stop = true,
                PlayerCmd::SetPlaying(p) => {
                    if *playing != p {
                        *playing = p;
                        if !p {
                            *timer_guard = None;
                            if let Some(wo) = wave_out {
                                wo.reset();
                            }
                            if let Some((inst, origin_pts)) = *play_anchor {
                                let cur =
                                    (origin_pts + inst.elapsed().as_secs_f32() * *speed).clamp(0.0, total_dur);
                                if let Ok(mut g) = shared.lock() {
                                    g.set_pos(cur);
                                }
                            }
                            *play_anchor = None;
                        } else {
                            *timer_guard = Some(crate::win_ffi::TimerPeriodGuard::acquire_1ms());
                            let cur = shared.lock().map(|g| g.pos_secs).unwrap_or(0.0);
                            *play_anchor = Some((Instant::now(), cur));
                            *mute_flushed = true;
                            if std::mem::take(scrub_hold) {
                                let mut here = seek_req
                                    .take()
                                    .or_else(|| shared.lock().ok().map(|g| g.seek_here()));
                                if let Some(ask) = &mut here {
                                    ask.exact = true;
                                }
                                *seek_req = here;
                            }
                        }
                    }
                }
                PlayerCmd::Seek(ask) => {
                    *scrub_hold = !ask.exact;
                    *seek_req = Some(ask);
                }
                PlayerCmd::SetTargetDims(w, h) => {
                    video.set_target_dims(w, h);
                    if !video.zero_copy {
                        let (ow, oh) = video.effective_out_dims();
                        *buffer_cap = buffer_capacity_for_dims(ow, oh);
                        pool.set_pixel_len((ow as usize).saturating_mul(oh as usize), *buffer_cap);
                    }
                }
                PlayerCmd::SetZeroCopy(zc) => {
                    if video.zero_copy != zc {
                        video.zero_copy = zc;
                        drain_queue_to_pool(queue, &pool);
                        let (ow, oh) = video.effective_out_dims();
                        *buffer_cap = if zc { 6 } else { buffer_capacity_for_dims(ow, oh) };
                        if !zc {
                            pool.preallocate((ow as usize).saturating_mul(oh as usize), *buffer_cap);
                        }
                        if seek_req.is_none() {
                            let cur = play_anchor
                                .map(|(inst, origin_pts)| {
                                    (origin_pts + inst.elapsed().as_secs_f32() * *speed).clamp(0.0, total_dur)
                                })
                                .unwrap_or_else(|| shared.lock().map(|g| g.pos_secs).unwrap_or(0.0));
                            *seek_req = shared
                                .lock()
                                .ok()
                                .map(|g| SeekRequest { secs: cur, exact: !*scrub_hold, ..g.seek_here() });
                        }
                    }
                }
                PlayerCmd::SetGain(g) => {
                    if *audio_gain > 0.001 && g <= 0.001 {
                        if let Some(wo) = wave_out {
                            wo.reset();
                        }
                        *mute_flushed = true;
                    }
                    *audio_gain = g;
                }
                PlayerCmd::SetSpeed(s) => {
                    if let Some((inst, origin_pts)) = *play_anchor {
                        let cur = (origin_pts + inst.elapsed().as_secs_f32() * *speed).clamp(0.0, total_dur);
                        *play_anchor = Some((Instant::now(), cur));
                    }
                    *speed = s;
                    if let Some(wo) = wave_out {
                        wo.reset();
                    }
                    *mute_flushed = true;
                }
                PlayerCmd::SetTrackVolumes(tv) => {
                    *track_volumes = tv;
                    if let Some(wo) = wave_out {
                        wo.reset();
                    }
                    *mute_flushed = true;
                }
                PlayerCmd::SetEditState {
                    muted_tracks: mt,
                    audio_mute_ranges: amr,
                    cut_ranges: cr,
                } => {
                    *muted_tracks = mt;
                    *audio_mute_ranges = amr;
                    *cut_ranges = cr;
                    if let Some(wo) = wave_out {
                        wo.reset();
                    }
                    *edit_dirty = true;
                    *mute_flushed = true;
                }
            }
        };

        macro_rules! apply_cmd {
            ($c:expr) => {
                handle_cmd(
                    $c,
                    &mut playing,
                    &mut scrub_hold,
                    &mut audio_gain,
                    &mut speed,
                    &mut seek_req,
                    &mut stop,
                    &mut mute_flushed,
                    &mut edit_dirty,
                    &mut muted_tracks,
                    &mut track_volumes,
                    &mut audio_mute_ranges,
                    &mut cut_ranges,
                    &mut wave_out,
                    &mut play_anchor,
                    &mut timer_guard,
                    &mut video,
                    &mut buffer_cap,
                    &mut queue,
                    &shared,
                    total_dur,
                )
            };
        }

        if (!playing || scrub_hold) && seek_req.is_none() {
            let wants_frames = !eof && !scrub_hold && queue.len() < buffer_cap;
            let prefill_ready = last_seek_at.is_none_or(|t| t.elapsed() >= Duration::from_millis(80));
            if wants_frames && prefill_ready {
                while let Ok(c) = cmd_rx.try_recv() {
                    apply_cmd!(c);
                }
                if !stop && seek_req.is_none() && !playing && !edit_dirty {
                    let paused_min_pts = queue
                        .back()
                        .map(|f| f.pts + min_blit_interval)
                        .unwrap_or(0.0);
                    match video.read_next_frame_paced(
                        &pool,
                        paused_min_pts,
                        Duration::from_millis(40),
                        &cancel,
                    ) {
                        ReadFrameResult::Frame(pts, frame) => {
                            decode_errors = 0;
                            total_dur = total_dur.max(pts);
                            let ordered_pts = pts.max(last_video_pts);
                            last_video_pts = ordered_pts;
                            queue.push_back(DecodedFrame { pts: ordered_pts, frame });
                        }
                        ReadFrameResult::TimedOut => {}
                        ReadFrameResult::Eof => eof = true,
                        ReadFrameResult::Error => {
                            decode_errors = decode_errors.saturating_add(1);
                            if decode_errors == 1 {
                                crate::log::warn("player", "transient video frame decode error; retrying");
                            }
                            if should_mark_eof_on_decode_error(decode_errors) {
                                eof = true;
                            } else {
                                thread::sleep(Duration::from_millis(8));
                            }
                        }
                    }
                    continue;
                }
            } else if wants_frames {
                match cmd_rx.recv_timeout(Duration::from_millis(80)) {
                    Ok(c) => apply_cmd!(c),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else if stage1_pending || stage2_pending || resting.is_some() || scrubber.is_some() {
                match cmd_rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(c) => apply_cmd!(c),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match cmd_rx.recv() {
                    Ok(c) => apply_cmd!(c),
                    Err(_) => break,
                }
            }
        }

        while let Ok(c) = cmd_rx.try_recv() {
            apply_cmd!(c);
        }
        if stop {
            break;
        }
        let _ = edit_dirty;
        if mute_flushed {
            stretcher = None;
            let cur = play_anchor
                .map(|(inst, origin_pts)| (origin_pts + inst.elapsed().as_secs_f32() * speed).clamp(0.0, total_dur))
                .unwrap_or_else(|| shared.lock().map(|g| g.pos_secs).unwrap_or(0.0));
            audio_cursor = (((cur * 48_000.0) as usize) * 4).min(max_audio_bytes) & !3;
            audio_anchor_bytes = audio_cursor;
            last_presented_pts = cur;
            last_av_sync_at = Instant::now();
        }

        let on_card = video.fps_num as f32 * speed <= CARD_PICTURES_PER_SEC;
        if on_card != video.blitter.is_some() && (!on_card || seek_req.is_some()) {
            if !spare_tried && !on_card {
                spare_tried = true;
                spare = HwVideoReader::open_software(&path, false);
            }
            if let Some(other) = &mut spare {
                std::mem::swap(&mut video, other);
                drain_queue_to_pool(&mut queue, &pool);
                buffer_cap = if on_card {
                    6
                } else {
                    buffer_capacity_for_mode(video.width, video.height, video.emit_nv12)
                };
                seek_req = seek_req.or_else(|| {
                    let here = shared.lock().ok()?.seek_here();
                    let secs = play_anchor
                        .map(|(inst, origin_pts)| origin_pts + inst.elapsed().as_secs_f32() * speed)
                        .unwrap_or(here.secs);
                    Some(SeekRequest { secs, exact: !scrub_hold, ..here })
                });
            }
        }

        if let Some(ask) = seek_req {
            let t = ask.secs.clamp(0.0, total_dur);
            if let Some(wo) = &mut wave_out {
                wo.reset();
            }
            drain_queue_to_pool(&mut queue, &pool);
            eof = false;
            decode_errors = 0;
            last_seek_at = Some(Instant::now());
            let mut show = |frame| {
                push_frame_to_shared(&shared, frame, None, &pool, ctx.as_ref(), &repaint_pending);
            };
            let ticket = (seek_seq.as_ref(), ask.seq);
            if video.blitter.is_none() && scrubber.is_none() {
                scrubber = HwVideoReader::open_software(&path, true);
            }
            let landed = if let Some(quick) = scrubber.as_mut().filter(|_| video.blitter.is_none()) {
                quick.nv12_seq = video.nv12_seq;
                let nearest = quick.seek_and_land(t, false, &pool, &cancel, ticket, None);
                video.nv12_seq = quick.nv12_seq;
                if ask.exact {
                    if let Some((_, frame)) = nearest {
                        show(frame);
                    }
                    use_rested_reader(&mut video, &mut resting, &path, || {
                        cancel.load(Ordering::Acquire) || seek_seq.load(Ordering::Acquire) != ask.seq
                    });
                    video.seek_and_land(t, true, &pool, &cancel, ticket, None)
                } else {
                    nearest
                }
            } else {
                video.seek_and_land(t, ask.exact, &pool, &cancel, ticket, Some(&mut show))
            };
            if let Ok(mut g) = shared.lock() {
                g.done_seek = ask.seq;
                g.set_pos(t);
            }
            let synced_t = t;
            let vid_pts = if let Some((pts, frame)) = landed {
                push_frame_to_shared(&shared, frame, None, &pool, ctx.as_ref(), &repaint_pending);
                pts.clamp(0.0, total_dur)
            } else {
                t
            };
            audio_cursor = (((synced_t * 48_000.0) as usize) * 4).min(max_audio_bytes) & !3;
            audio_anchor_bytes = audio_cursor;
            last_presented_pts = synced_t;
            last_reported_pos = synced_t;
            last_video_pts = vid_pts;
            last_catchup_kf = None;
            last_av_sync_at = Instant::now();
            if playing && !scrub_hold {
                for _ in 0..3 {
                    if cancel.load(Ordering::Acquire) || seek_seq.load(Ordering::Acquire) != ask.seq {
                        break;
                    }
                    match video.read_next_frame_paced(&pool, 0.0, Duration::from_millis(12), &cancel) {
                        ReadFrameResult::Frame(pts, frame) => {
                            total_dur = total_dur.max(pts);
                            let ordered_pts = pts.max(last_video_pts);
                            last_video_pts = ordered_pts;
                            queue.push_back(DecodedFrame { pts: ordered_pts, frame });
                        }
                        ReadFrameResult::Eof => {
                            eof = true;
                            break;
                        }
                        ReadFrameResult::TimedOut | ReadFrameResult::Error => break,
                    }
                }
            }
            play_anchor = if playing && !scrub_hold {
                Some((Instant::now(), synced_t))
            } else {
                None
            };
            continue;
        }

        if !playing || scrub_hold {
            continue;
        }

        if play_anchor.is_none() {
            let cur = shared.lock().map(|g| g.pos_secs).unwrap_or(0.0);
            audio_anchor_bytes = (((cur * 48_000.0) as usize) * 4).min(max_audio_bytes) & !3;
            audio_cursor = audio_anchor_bytes;
            last_presented_pts = cur;
            last_reported_pos = cur;
            last_av_sync_at = Instant::now();
            play_anchor = Some((Instant::now(), cur));
        }

        let Some((origin_inst, mut origin_pts)) = play_anchor else {
            continue;
        };
        let mut target_pts = monotonic_playback_pos(
            origin_pts + origin_inst.elapsed().as_secs_f32() * speed,
            last_presented_pts,
            last_reported_pos,
            total_dur,
        );
        if audio_gain > 0.001
            && max_audio_bytes > 0
            && audio_cursor < max_audio_bytes
            && origin_inst.elapsed() >= Duration::from_millis(500)
            && last_av_sync_at.elapsed() >= Duration::from_millis(250)
        {
            last_av_sync_at = Instant::now();
            if let Some(wo) = &wave_out {
                if let Some(played) = wo.played_bytes() {
                    if played > 0 {
                        let audio_pts =
                            (audio_anchor_bytes as f32 + played as f32 * speed) / (48_000.0 * 4.0);
                        let drift = audio_pts - (origin_pts + origin_inst.elapsed().as_secs_f32() * speed);
                        if drift.abs() > 0.025 && drift.abs() < 0.75 {
                            origin_pts += (drift * 0.25).clamp(-0.010, 0.010);
                            play_anchor = Some((origin_inst, origin_pts));
                            target_pts = monotonic_playback_pos(
                                origin_pts + origin_inst.elapsed().as_secs_f32() * speed,
                                last_presented_pts,
                                last_reported_pos,
                                total_dur,
                            );
                        }
                    }
                }
            }
        }
        if let Some(&(_, ce)) = cut_ranges
            .iter()
            .find(|&&(cs, ce)| target_pts >= cs && target_pts < ce - 0.03)
        {
            let t = ce.clamp(0.0, total_dur);
            if let Some(wo) = &mut wave_out {
                wo.reset();
            }
            audio_cursor = (((t * 48_000.0) as usize) * 4).min(max_audio_bytes) & !3;
            audio_anchor_bytes = audio_cursor;
            drain_queue_to_pool(&mut queue, &pool);
            eof = false;
            decode_errors = 0;
            use_rested_reader(&mut video, &mut resting, &path, || cancel.load(Ordering::Acquire));
            let done = shared.lock().map(|g| g.done_seek).unwrap_or(0);
            let landed =
                video.seek_and_land(t, true, &pool, &cancel, (seek_seq.as_ref(), done), None);
            if let Some((_pts, frame)) = landed {
                push_frame_to_shared(&shared, frame, Some(t), &pool, ctx.as_ref(), &repaint_pending);
            } else if let Ok(mut g) = shared.lock() {
                g.set_pos(t);
            }
            last_presented_pts = t;
            last_reported_pos = t;
            last_video_pts = t;
            last_catchup_kf = None;
            last_av_sync_at = Instant::now();
            play_anchor = Some((Instant::now(), t));
            continue;
        }
        if target_pts >= total_dur || (eof && queue.is_empty()) {
            if let Some(wo) = &mut wave_out {
                wo.reset();
            }
            audio_cursor = 0;
            audio_anchor_bytes = 0;
            drain_queue_to_pool(&mut queue, &pool);
            eof = false;
            decode_errors = 0;
            use_rested_reader(&mut video, &mut resting, &path, || cancel.load(Ordering::Acquire));
            let done = shared.lock().map(|g| g.done_seek).unwrap_or(0);
            let landed =
                video.seek_and_land(0.0, true, &pool, &cancel, (seek_seq.as_ref(), done), None);
            if let Some((_pts, frame)) = landed {
                empty_loops = 0;
                push_frame_to_shared(&shared, frame, Some(0.0), &pool, ctx.as_ref(), &repaint_pending);
            } else {
                empty_loops = empty_loops.saturating_add(1);
                if let Ok(mut g) = shared.lock() {
                    g.set_pos(0.0);
                }
                if empty_loops >= 3 {
                    playing = false;
                    timer_guard = None;
                    play_anchor = None;
                    continue;
                }
            }
            last_presented_pts = 0.0;
            last_reported_pos = 0.0;
            last_video_pts = 0.0;
            last_catchup_kf = None;
            last_av_sync_at = Instant::now();
            play_anchor = Some((Instant::now(), 0.0));
            continue;
        }

        let present_cutoff = target_pts + 0.004;
        let mut presented: Option<DecodedFrame> = None;
        while let Some(front) = queue.front() {
            if front.pts <= present_cutoff {
                let Some(next_frame) = queue.pop_front() else {
                    break;
                };
                if let Some(prev) = presented.replace(next_frame) {
                    if let BlitResult::Image(img) = prev.frame {
                        pool.recycle_image(img);
                    }
                }
            } else {
                break;
            }
        }
        if let Some(frame) = presented {
            last_presented_pts = target_pts;
            last_reported_pos = target_pts;
            push_frame_to_shared(&shared, frame.frame, Some(target_pts), &pool, ctx.as_ref(), &repaint_pending);
        } else if let Ok(mut g) = shared.lock() {
            last_reported_pos = target_pts;
            g.set_pos(target_pts);
        }

        if let Some(wo) = &mut wave_out {
            if max_audio_bytes > 0 {
                let want_bytes =
                    ((((target_pts + 0.120 * speed) * 48_000.0) as usize) * 4).min(max_audio_bytes) & !3;
                let chunk_bytes: usize = 7680;
                while speed != 1.0 && audio_cursor < want_bytes {
                    let mut stretch = stretcher
                        .take()
                        .filter(|s| s.position() * 4 == audio_cursor)
                        .unwrap_or_else(|| crate::stretch::Stretcher::new(audio_cursor / 4, speed));
                    wo.push_pcm(stretch.next(|part| {
                        mix_tracks_slice(
                            &track_pcms,
                            &muted_tracks,
                            &track_volumes,
                            &audio_mute_ranges,
                            part.start * 4,
                            part.end * 4,
                            audio_gain,
                            &mut mix_accum,
                        )
                    }));
                    audio_cursor = stretch.position() * 4;
                    stretcher = Some(stretch);
                }
                while speed == 1.0 && audio_cursor + chunk_bytes <= want_bytes {
                    let chunk = mix_tracks_slice(
                        &track_pcms,
                        &muted_tracks,
                        &track_volumes,
                        &audio_mute_ranges,
                        audio_cursor,
                        audio_cursor + chunk_bytes,
                        audio_gain,
                        &mut mix_accum,
                    );
                    wo.push_pcm(chunk);
                    audio_cursor += chunk_bytes;
                }
                if speed == 1.0 && want_bytes == max_audio_bytes && audio_cursor < want_bytes {
                    let chunk = mix_tracks_slice(
                        &track_pcms,
                        &muted_tracks,
                        &track_volumes,
                        &audio_mute_ranges,
                        audio_cursor,
                        want_bytes,
                        audio_gain,
                        &mut mix_accum,
                    );
                    wo.push_pcm(chunk);
                    audio_cursor = want_bytes;
                }
            }
        }

        if last_hz_check.elapsed() >= Duration::from_secs(2) {
            last_hz_check = Instant::now();
            let hz = crate::win_ffi::display_refresh_hz();
            if hz != display_hz {
                display_hz = hz;
            }
        }
        let eff_hz = if unfocused.load(Ordering::Acquire) {
            display_hz.min(60)
        } else {
            display_hz
        };
        min_blit_interval = if video.fps_num as f32 * speed > (eff_hz.max(30) + 5) as f32 {
            speed / ((eff_hz.max(30) as f32) * 1.15)
        } else {
            0.0
        };

        if !eof && queue.len() < buffer_cap {
            let now_pts = origin_pts + origin_inst.elapsed().as_secs_f32() * speed;
            let tail_pts = queue.back().map(|f| f.pts).unwrap_or(last_video_pts);
            let behind = now_pts - tail_pts;
            if should_catchup_seek(behind, last_catchup_seek_at.elapsed()) && !keyframe_pts.is_empty() {
                let kf_opt = keyframe_pts
                    .iter()
                    .copied()
                    .rev()
                    .find(|&kf| kf > tail_pts + 0.35 && kf <= now_pts + 0.06);
                if let Some(kf) = kf_opt {
                    if last_catchup_kf.is_none_or(|prev| (prev - kf).abs() > 0.01) {
                        drain_queue_to_pool(&mut queue, &pool);
                        use_rested_reader(&mut video, &mut resting, &path, || cancel.load(Ordering::Acquire));
                        video.seek(catchup_seek_target_secs(kf));
                        last_video_pts = (kf - min_blit_interval).max(0.0);
                        last_catchup_kf = Some(kf);
                        last_catchup_seek_at = Instant::now();
                    }
                }
            }
            let low_water = (buffer_cap / 2).max(2);
            let burst = if queue.len() < low_water {
                (buffer_cap - queue.len()).min(4)
            } else {
                1
            };
            let refill_deadline = Instant::now() + Duration::from_millis(12);
            for step in 0..burst {
                if cancel.load(Ordering::Acquire) || (step > 0 && Instant::now() >= refill_deadline) {
                    break;
                }
                let prev_pts = queue.back().map(|f| f.pts).unwrap_or(last_video_pts);
                let min_pts = if min_blit_interval > 0.0 && (prev_pts > 0.0 || !queue.is_empty()) {
                    prev_pts + min_blit_interval
                } else {
                    0.0
                };
                match video.read_next_frame_paced(
                    &pool,
                    min_pts,
                    Duration::from_millis(10),
                    &cancel,
                ) {
                    ReadFrameResult::Frame(pts, frame) => {
                        decode_errors = 0;
                        empty_loops = 0;
                        total_dur = total_dur.max(pts);
                        let ordered_pts = pts.max(last_video_pts);
                        last_video_pts = ordered_pts;
                        queue.push_back(DecodedFrame { pts: ordered_pts, frame });
                    }
                    ReadFrameResult::TimedOut => break,
                    ReadFrameResult::Eof => {
                        eof = true;
                        break;
                    }
                    ReadFrameResult::Error => {
                        decode_errors = decode_errors.saturating_add(1);
                        if decode_errors == 1 {
                            crate::log::warn("player", "transient video frame decode error; retrying");
                        }
                        if should_mark_eof_on_decode_error(decode_errors) {
                            eof = true;
                        } else {
                            thread::sleep(Duration::from_millis(8));
                        }
                        break;
                    }
                }
            }
        }

        if let Some(front) = queue.front() {
            let now_pts = monotonic_playback_pos(
                origin_pts + origin_inst.elapsed().as_secs_f32() * speed,
                last_presented_pts,
                last_reported_pos,
                total_dur,
            );
            if front.pts <= now_pts + 0.004 {
                let mut popped: Option<DecodedFrame> = None;
                while let Some(f) = queue.front() {
                    if f.pts <= now_pts + 0.004 {
                        let Some(next_frame) = queue.pop_front() else {
                            break;
                        };
                        if let Some(prev) = popped.replace(next_frame) {
                            if let BlitResult::Image(img) = prev.frame {
                                pool.recycle_image(img);
                            }
                        }
                    } else {
                        break;
                    }
                }
                if let Some(frame) = popped {
                    last_presented_pts = now_pts;
                    last_reported_pos = now_pts;
                    push_frame_to_shared(&shared, frame.frame, Some(now_pts), &pool, ctx.as_ref(), &repaint_pending);
                }
                continue;
            }
        }

        if queue.len() >= buffer_cap || eof {
            let wait_100ns = queue
                .front()
                .map(|f| {
                    let now_pts = origin_pts + origin_inst.elapsed().as_secs_f32() * speed;
                    (((f.pts - now_pts) / speed * 10_000_000.0).clamp(5_000.0, 40_000.0)) as i64
                })
                .unwrap_or(20_000);
            if let Some(t) = &wait_timer {
                t.wait_100ns(wait_100ns);
            } else {
                thread::sleep(Duration::from_micros((wait_100ns / 10) as u64));
            }
        }
    }

    drop(video);
    let _ = audio_thread.join();
}

#[inline]
fn nv12_sample_uv_bilinear(
    uv_plane: &[u8],
    stride_u: usize,
    cw: usize,
    ch: usize,
    x: usize,
    y: usize,
) -> (i32, i32) {
    let x0 = (x >> 1).min(cw.saturating_sub(1));
    let x1 = (x0 + 1).min(cw.saturating_sub(1));
    let y0 = (y >> 1).min(ch.saturating_sub(1));
    let y1 = (y0 + 1).min(ch.saturating_sub(1));
    let wx = (x & 1) as i32;
    let wy = (y & 1) as i32;
    let w00 = (2 - wx) * (2 - wy);
    let w10 = wx * (2 - wy);
    let w01 = (2 - wx) * wy;
    let w11 = wx * wy;
    let r0 = y0 * stride_u;
    let r1 = y1 * stride_u;
    let p00 = r0 + x0 * 2;
    let p10 = r0 + x1 * 2;
    let p01 = r1 + x0 * 2;
    let p11 = r1 + x1 * 2;
    let u = (uv_plane[p00] as i32 * w00
        + uv_plane[p10] as i32 * w10
        + uv_plane[p01] as i32 * w01
        + uv_plane[p11] as i32 * w11
        + 2)
        >> 2;
    let v = (uv_plane[p00 + 1] as i32 * w00
        + uv_plane[p10 + 1] as i32 * w10
        + uv_plane[p01 + 1] as i32 * w01
        + uv_plane[p11 + 1] as i32 * w11
        + 2)
        >> 2;
    (u, v)
}

#[inline]
fn bt709_yuv_to_rgb(y_val: i32, u_val: i32, v_val: i32, full_range: bool) -> (u8, u8, u8) {
    let d = u_val - 128;
    let e = v_val - 128;
    if full_range {
        let r = ((256 * y_val + 403 * e + 128) >> 8).clamp(0, 255) as u8;
        let g = ((256 * y_val - 48 * d - 120 * e + 128) >> 8).clamp(0, 255) as u8;
        let b = ((256 * y_val + 475 * d + 128) >> 8).clamp(0, 255) as u8;
        (r, g, b)
    } else {
        let c = y_val - 16;
        let r = ((298 * c + 459 * e + 128) >> 8).clamp(0, 255) as u8;
        let g = ((298 * c - 55 * d - 136 * e + 128) >> 8).clamp(0, 255) as u8;
        let b = ((298 * c + 541 * d + 128) >> 8).clamp(0, 255) as u8;
        (r, g, b)
    }
}

#[allow(clippy::too_many_arguments)]
fn nv12_to_full_color_image(
    raw: &[u8],
    stride: u32,
    coded_h: u32,
    crop_x: u32,
    crop_y: u32,
    src_w: u32,
    src_h: u32,
    nominal_range: u32,
    pool: &FrameBufferPool,
) -> ColorImage {
    let stride_u = (stride as usize)
        .max(src_w.saturating_add(crop_x) as usize)
        .max(1);
    let vis_h = src_h.saturating_add(crop_y) as usize;
    let plane_h = if (coded_h as usize) > vis_h {
        coded_h as usize
    } else {
        ((raw.len() * 2) / (3 * stride_u)).max(vis_h)
    };
    let uv_base = stride_u * plane_h;
    let cx = (crop_x as usize).min(stride_u.saturating_sub(src_w as usize));
    let cy = (crop_y as usize).min(plane_h.saturating_sub(src_h as usize));
    let wu = src_w as usize;
    let hu = src_h as usize;
    let cw = wu.div_ceil(2);
    let ch = hu.div_ceil(2);
    let mut pixels = pool.take(wu * hu);
    let len = raw.len();
    let full_range = nominal_range == 2;
    let uv_off = (cy / 2) * stride_u + (cx & !1);
    let uv_plane = if uv_base + uv_off < len {
        &raw[uv_base + uv_off..]
    } else {
        &[]
    };
    let max_uv_need = ch.saturating_sub(1) * stride_u + cw.saturating_mul(2);

    for y in 0..hu {
        let y_row = (cy + y) * stride_u + cx;
        let dst_row = &mut pixels[y * wu..(y + 1) * wu];
        if y_row + wu > len || uv_plane.len() < max_uv_need {
            dst_row.fill(Color32::BLACK);
            continue;
        }
        for x in 0..wu {
            let y_val = raw[y_row + x] as i32;
            let (u_val, v_val) = nv12_sample_uv_bilinear(uv_plane, stride_u, cw, ch, x, y);
            let (r, g, b) = bt709_yuv_to_rgb(y_val, u_val, v_val, full_range);
            dst_row[x] = Color32::from_rgb(r, g, b);
        }
    }

    ColorImage {
        size: [wu, hu],
        pixels,
    }
}

fn bgra_to_full_color_image(
    bgra: &[u8],
    crop_x: u32,
    crop_y: u32,
    src_w: u32,
    src_h: u32,
    byte_stride: usize,
    pool: &FrameBufferPool,
) -> ColorImage {
    let wu = src_w as usize;
    let hu = src_h as usize;
    let cx = crop_x as usize;
    let cy = crop_y as usize;
    let stride = byte_stride.max((wu + cx) * 4);
    let mut pixels = pool.take(wu * hu);
    for y in 0..hu {
        let row_off = (cy + y) * stride + cx * 4;
        let src_row = &bgra[row_off..(row_off + wu * 4)];
        let dst_row = &mut pixels[y * wu..(y + 1) * wu];
        for (px, out) in src_row.as_chunks::<4>().0.iter().zip(dst_row.iter_mut()) {
            *out = Color32::from_rgb(px[2], px[1], px[0]);
        }
    }
    ColorImage {
        size: [wu, hu],
        pixels,
    }
}

#[allow(clippy::too_many_arguments)]
fn nv12_to_display_rgba(
    nv12: &[u8],
    stride: u32,
    coded_h: u32,
    crop_x: u32,
    crop_y: u32,
    src_w: u32,
    src_h: u32,
    nominal_range: u32,
    max_w: u32,
) -> (u32, u32, Vec<u8>) {
    let stride_u = (stride as usize)
        .max(src_w.saturating_add(crop_x) as usize)
        .max(1);
    let vis_h = src_h.saturating_add(crop_y) as usize;
    let plane_h = if (coded_h as usize) > vis_h {
        coded_h as usize
    } else {
        ((nv12.len() * 2) / (3 * stride_u)).max(vis_h)
    };
    let uv_base = stride_u * plane_h;
    let cx = (crop_x as usize).min(stride_u.saturating_sub(src_w as usize));
    let cy = (crop_y as usize).min(plane_h.saturating_sub(src_h as usize));
    let cw = (src_w as usize).div_ceil(2);
    let ch = (src_h as usize).div_ceil(2);
    let full_range = nominal_range == 2;
    let uv_off = (cy / 2) * stride_u + (cx & !1);
    let uv_plane = if uv_base + uv_off < nv12.len() {
        &nv12[uv_base + uv_off..]
    } else {
        &[]
    };
    let max_uv_need = ch.saturating_sub(1) * stride_u + cw.saturating_mul(2);

    let step = (src_w as usize).div_ceil((max_w as usize).max(1)).max(1);
    let dst_w = ((src_w as usize) / step).max(1);
    let dst_h = ((src_h as usize) / step).max(1);
    let mut rgba = vec![0_u8; dst_w * dst_h * 4];
    let len = nv12.len();

    for y in 0..dst_h {
        let sy = y * step;
        let y_row = (cy + sy) * stride_u + cx;
        let dst_row = &mut rgba[(y * dst_w * 4)..((y + 1) * dst_w * 4)];
        if y_row + (dst_w - 1) * step >= len || uv_plane.len() < max_uv_need {
            for px in dst_row.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            continue;
        }
        for x in 0..dst_w {
            let sx = x * step;
            let y_val = nv12[y_row + sx] as i32;
            let (u_val, v_val) = nv12_sample_uv_bilinear(uv_plane, stride_u, cw, ch, sx, sy);
            let (r, g, b) = bt709_yuv_to_rgb(y_val, u_val, v_val, full_range);

            let dp = x * 4;
            dst_row[dp] = r;
            dst_row[dp + 1] = g;
            dst_row[dp + 2] = b;
            dst_row[dp + 3] = 255;
        }
    }

    (dst_w as u32, dst_h as u32, rgba)
}

fn bgra_to_display_rgba(
    bgra: &[u8],
    crop_x: u32,
    crop_y: u32,
    src_w: u32,
    src_h: u32,
    src_byte_stride: usize,
    max_w: u32,
) -> (u32, u32, Vec<u8>) {
    let cx = crop_x as usize;
    let cy = crop_y as usize;
    let stride = src_byte_stride.max(((src_w as usize) + cx) * 4);
    let step = (src_w as usize).div_ceil((max_w as usize).max(1)).max(1);
    if step > 1 && (src_w as usize) >= step && (src_h as usize) >= step {
        let dst_w = (src_w as usize) / step;
        let dst_h = (src_h as usize) / step;
        let mut rgba = vec![0_u8; dst_w * dst_h * 4];
        for y in 0..dst_h {
            let row_off = (cy + y * step) * stride + cx * 4;
            let src_row = &bgra[row_off..(row_off + (src_w as usize) * 4)];
            let dst_row = &mut rgba[(y * dst_w * 4)..((y + 1) * dst_w * 4)];
            for x in 0..dst_w {
                let sp = x * step * 4;
                let dp = x * 4;
                dst_row[dp] = src_row[sp + 2];
                dst_row[dp + 1] = src_row[sp + 1];
                dst_row[dp + 2] = src_row[sp];
                dst_row[dp + 3] = 255;
            }
        }
        (dst_w as u32, dst_h as u32, rgba)
    } else {
        let w = src_w as usize;
        let h = src_h as usize;
        let mut rgba = vec![0_u8; w * h * 4];
        for y in 0..h {
            let row_off = (cy + y) * stride + cx * 4;
            let src_row = &bgra[row_off..(row_off + w * 4)];
            let dst_row = &mut rgba[(y * w * 4)..((y + 1) * w * 4)];
            for (src, dst) in src_row.as_chunks::<4>().0.iter().zip(dst_row.as_chunks_mut::<4>().0) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
        }
        (src_w, src_h, rgba)
    }
}

pub fn extract_mp4_thumbnail_jpg(
    video_path: &Path,
    thumb_path: &Path,
    seek_secs: f32,
) -> Result<(), String> {
    let mut mf = SyncMfReader::open(video_path)?;
    if seek_secs > 0.05 {
        mf.seek(seek_secs);
    }
    let (w, h, rgba, _) = mf
        .read_video_frame_rgba(1280)
        .ok()
        .flatten()
        .ok_or_else(|| "Failed to decode frame for thumbnail".to_owned())?;

    let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_raw(w, h, rgba).ok_or_else(|| "Invalid RGBA buffer".to_owned())?;
    let resized = image::imageops::resize(&img, 640, 360, FilterType::CatmullRom);
    let mut rgb = ImageBuffer::<Rgb<u8>, Vec<u8>>::new(resized.width(), resized.height());
    for (x, y, px) in resized.enumerate_pixels() {
        rgb.put_pixel(x, y, Rgb([px[0], px[1], px[2]]));
    }
    if let Some(parent) = thumb_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = std::fs::File::create(thumb_path).map_err(|e| format!("create jpg: {e}"))?;
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 92);
    enc.encode_image(&rgb).map_err(|e| format!("save jpg: {e}"))
}

unsafe fn configure_audio_pcm_stream_idx(reader: &IMFSourceReader, audio_idx: u32) -> bool {
    let Ok(pcm_mt) = MFCreateMediaType() else {
        return false;
    };
    let _ = pcm_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_AUDIO);
    let _ = pcm_mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM);
    let _ = pcm_mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
    let _ = pcm_mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000);
    let _ = pcm_mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2);
    reader.SetCurrentMediaType(audio_idx, None, &pcm_mt).is_ok()
}

type HoverPreviewReq = Arc<(Mutex<Option<(u32, f32)>>, Condvar)>;

pub struct HoverPreviewDecoder {
    req: HoverPreviewReq,
    out: Arc<Mutex<Option<(u32, ColorImage)>>>,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl HoverPreviewDecoder {
    pub fn open(path: &Path, ctx: Option<egui::Context>) -> Option<Self> {
        if !path.exists() {
            return None;
        }
        let path_owned = path.to_path_buf();
        let req = Arc::new((Mutex::new(None), Condvar::new()));
        let out = Arc::new(Mutex::new(None));
        let cancel = Arc::new(AtomicBool::new(false));
        let req_w = req.clone();
        let out_w = out.clone();
        let cancel_w = cancel.clone();
        let worker = thread::spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Threading::SetThreadPriority(
                    windows::Win32::System::Threading::GetCurrentThread(),
                    windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
                );
            }
            let Ok(mut reader) = SyncMfReader::open_tuned(&path_owned, true) else {
                return;
            };
            loop {
                let target = {
                    let (lk, cv) = &*req_w;
                    let mut guard = match lk.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    while guard.is_none() && !cancel_w.load(Ordering::Acquire) {
                        guard = match cv.wait(guard) {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                    }
                    if cancel_w.load(Ordering::Acquire) {
                        break;
                    }
                    guard.take()
                };
                let Some((bucket, secs)) = target else {
                    continue;
                };
                reader.seek(secs);
                if cancel_w.load(Ordering::Acquire)
                    || req_w.0.lock().map(|g| g.is_some()).unwrap_or(false)
                {
                    continue;
                }
                if let Ok(Some((w, h, rgba, _pts))) = reader.read_video_frame_rgba(160) {
                    if w > 1 && h > 1 && rgba.len() >= (w as usize * h as usize * 4) {
                        let img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                        if let Ok(mut g) = out_w.lock() {
                            *g = Some((bucket, img));
                        }
                        if let Some(c) = &ctx {
                            c.request_repaint();
                        }
                    }
                }
            }
        });
        Some(Self {
            req,
            out,
            cancel,
            worker: Some(worker),
        })
    }

    pub fn request(&self, bucket: u32, secs: f32) {
        let (lk, cv) = &*self.req;
        if let Ok(mut g) = lk.lock() {
            *g = Some((bucket, secs.max(0.0)));
            cv.notify_one();
        }
    }

    pub fn take_ready(&self) -> Option<(u32, ColorImage)> {
        self.out.lock().ok().and_then(|mut g| g.take())
    }
}

impl Drop for HoverPreviewDecoder {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.req.1.notify_all();
        let _ = self.worker.take();
    }
}

pub struct PreviewPlaybackDecoder {
    out: Arc<Mutex<Option<(u64, u32, u32, Vec<u8>)>>>,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl PreviewPlaybackDecoder {
    pub fn open(path: &Path, max_w: u32, ctx: Option<egui::Context>) -> Option<Self> {
        if !path.exists() {
            return None;
        }
        let path_owned = path.to_path_buf();
        let out = Arc::new(Mutex::new(None));
        let cancel = Arc::new(AtomicBool::new(false));
        let out_w = out.clone();
        let cancel_w = cancel.clone();
        let worker = thread::spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Threading::SetThreadPriority(
                    windows::Win32::System::Threading::GetCurrentThread(),
                    windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
                );
            }
            let Ok(mut reader) = SyncMfReader::open(&path_owned) else {
                return;
            };
            let mut seq = 0_u64;
            while !cancel_w.load(Ordering::Acquire) {
                reader.seek(0.0);
                let mut start = std::time::Instant::now();
                let mut base_pts: Option<f32> = None;
                let mut next_emit = 0.0_f32;
                let mut emitted = false;
                loop {
                    if cancel_w.load(Ordering::Acquire) {
                        return;
                    }
                    let min_pts = base_pts
                        .map(|b| b + next_emit - 0.0001)
                        .unwrap_or(f32::NEG_INFINITY);
                    match reader.read_video_frame_rgba_paced(max_w, min_pts, 64) {
                        Ok(Some((w, h, rgba, pts))) => {
                            let base = match base_pts {
                                Some(b) => b,
                                None => {
                                    start = std::time::Instant::now();
                                    base_pts = Some(pts);
                                    pts
                                }
                            };
                            let rel = (pts - base).max(0.0);
                            next_emit = rel + 1.0 / 30.0;
                            let target = start + Duration::from_secs_f32(rel);
                            while !cancel_w.load(Ordering::Acquire) {
                                let now = std::time::Instant::now();
                                if now >= target {
                                    break;
                                }
                                let remain = target - now;
                                thread::sleep(remain.min(Duration::from_millis(8)));
                            }
                            if cancel_w.load(Ordering::Acquire) {
                                return;
                            }
                            if w > 1 && h > 1 && rgba.len() >= (w as usize * h as usize * 4) {
                                seq = seq.wrapping_add(1);
                                if let Ok(mut g) = out_w.lock() {
                                    *g = Some((seq, w, h, rgba));
                                }
                                emitted = true;
                                if let Some(c) = &ctx {
                                    c.request_repaint();
                                }
                            }
                        }
                        Ok(None) | Err(()) => break,
                    }
                }
                if !emitted {
                    break;
                }
            }
        });
        Some(Self {
            out,
            cancel,
            worker: Some(worker),
        })
    }

    pub fn take_latest(&self) -> Option<(u64, u32, u32, Vec<u8>)> {
        self.out.lock().ok().and_then(|mut g| g.take())
    }
}

impl Drop for PreviewPlaybackDecoder {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.worker.take();
    }
}

pub fn extract_filmstrip_stream(
    path: &Path,
    duration_secs: f32,
    count: usize,
    max_w: u32,
    mut on_frame: impl FnMut(u32, u32, Vec<u8>) -> bool,
) {
    if !path.exists() || duration_secs <= 0.05 {
        return;
    }
    let count = count.clamp(1, 24);
    let Ok(mut reader) = SyncMfReader::open(path) else {
        return;
    };
    if duration_secs <= 12.0 {
        reader.seek(0.0);
        for i in 0..count {
            let t = duration_secs * (i as f32 + 0.5) / count as f32;
            let got = reader
                .read_video_frame_rgba_paced(max_w, t - 0.04, 240)
                .ok()
                .flatten()
                .or_else(|| {
                    reader.seek(t);
                    reader.read_video_frame_rgba_paced(max_w, t - 0.08, 24).ok().flatten()
                });
            if let Some((w, h, rgba, _)) = got {
                if w > 1 && h > 1 && rgba.len() >= w as usize * h as usize * 4 && !on_frame(w, h, rgba) {
                    return;
                }
            }
        }
        return;
    }
    for i in 0..count {
        let t = duration_secs * (i as f32 + 0.5) / count as f32;
        reader.seek(t);
        let got = reader
            .read_video_frame_rgba_paced(max_w, t - 0.12, 32)
            .ok()
            .flatten()
            .or_else(|| reader.read_video_frame_rgba(max_w).ok().flatten());
        if let Some((w, h, rgba, _)) = got {
            if w > 1 && h > 1 && rgba.len() >= w as usize * h as usize * 4 && !on_frame(w, h, rgba) {
                return;
            }
        }
    }
}

pub fn extract_filmstrip(
    path: &Path,
    duration_secs: f32,
    count: usize,
    max_w: u32,
) -> Vec<(u32, u32, Vec<u8>)> {
    let mut frames = Vec::new();
    extract_filmstrip_stream(path, duration_secs, count, max_w, |w, h, rgba| {
        frames.push((w, h, rgba));
        true
    });
    frames
}

pub struct PreviewAudioPlayer {
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl PreviewAudioPlayer {
    pub fn start(path: &Path, duration_secs: f32) -> Option<Self> {
        if !path.exists() || duration_secs <= 0.05 {
            return None;
        }
        let path_owned = path.to_path_buf();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_w = cancel.clone();
        let dur = duration_secs.max(0.2);
        let worker = thread::spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Threading::SetThreadPriority(
                    windows::Win32::System::Threading::GetCurrentThread(),
                    windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
                );
            }
            let specs = probe_audio_track_specs(&path_owned, &cancel_w);
            let Some(&(_ord, aud_idx, _)) = specs.first() else {
                return;
            };
            let bytes_per_sec = 192_000_u64;
            let chunk_bytes = 48_000_usize;
            let lead_bytes = 96_000_u64;
            let end_100ns = (dur as f64 * 10_000_000.0).round() as i64;
            unsafe {
                let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_err() {
                    if com_ok {
                        windows::Win32::System::Com::CoUninitialize();
                    }
                    return;
                }
                let wide = to_wide_null(&path_owned.to_string_lossy());
                if let Ok(reader) = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None) {
                    let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                    if reader.SetStreamSelection(aud_idx, true).is_ok()
                        && configure_audio_pcm_stream_idx(&reader, aud_idx)
                    {
                        if let Some(mut wave) = PcmWaveOutPlayer::open() {
                            let mut buf_acc: Vec<u8> = Vec::with_capacity(chunk_bytes + 16384);
                            let mut pushed_total = 0_u64;
                            'outer: loop {
                                if cancel_w.load(Ordering::Acquire) {
                                    break;
                                }
                                let pv = RawI64PropVariant {
                                    vt: 20,
                                    w1: 0,
                                    w2: 0,
                                    w3: 0,
                                    val: 0,
                                    _pad: 0,
                                };
                                let _ = reader.SetCurrentPosition(
                                    &GUID::zeroed(),
                                    &pv as *const _ as *const windows::core::PROPVARIANT,
                                );
                                buf_acc.clear();
                                let mut emitted = false;
                                loop {
                                    if cancel_w.load(Ordering::Acquire) {
                                        break 'outer;
                                    }
                                    let mut flags = 0_u32;
                                    let mut ts = 0_i64;
                                    let mut sample: Option<IMFSample> = None;
                                    if reader
                                        .ReadSample(
                                            aud_idx,
                                            0,
                                            None,
                                            Some(&mut flags),
                                            Some(&mut ts),
                                            Some(&mut sample),
                                        )
                                        .is_err()
                                    {
                                        break;
                                    }
                                    if (flags & 0x02) != 0 || ts > end_100ns {
                                        break;
                                    }
                                    let Some(s) = sample else {
                                        continue;
                                    };
                                    let Ok(mb) = s.ConvertToContiguousBuffer() else {
                                        continue;
                                    };
                                    let mut ptr: *mut u8 = std::ptr::null_mut();
                                    let mut len = 0_u32;
                                    if mb.Lock(&mut ptr, None, Some(&mut len)).is_ok() {
                                        if !ptr.is_null() && len > 0 {
                                            buf_acc.extend_from_slice(std::slice::from_raw_parts(
                                                ptr,
                                                len as usize,
                                            ));
                                        }
                                        let _ = mb.Unlock();
                                    }
                                    if buf_acc.len() >= chunk_bytes {
                                        let take = buf_acc.len() & !3;
                                        if take >= 4 {
                                            let chunk: Vec<u8> = buf_acc.drain(..take).collect();
                                            pushed_total += chunk.len() as u64;
                                            wave.push_pcm(chunk);
                                            emitted = true;
                                            let target = pushed_total.saturating_sub(lead_bytes);
                                            while !cancel_w.load(Ordering::Acquire) {
                                                let played =
                                                    wave.played_bytes().unwrap_or(pushed_total);
                                                if played + bytes_per_sec / 10 >= target {
                                                    break;
                                                }
                                                thread::sleep(Duration::from_millis(12));
                                            }
                                        }
                                    }
                                }
                                let rem = buf_acc.len() & !3;
                                if rem >= 4 && !cancel_w.load(Ordering::Acquire) {
                                    let chunk: Vec<u8> = buf_acc.drain(..rem).collect();
                                    pushed_total += chunk.len() as u64;
                                    wave.push_pcm(chunk);
                                    emitted = true;
                                }
                                if !emitted {
                                    break;
                                }
                                while !cancel_w.load(Ordering::Acquire) {
                                    let played = wave.played_bytes().unwrap_or(pushed_total);
                                    if played + bytes_per_sec / 8 >= pushed_total {
                                        break;
                                    }
                                    thread::sleep(Duration::from_millis(12));
                                }
                            }
                            wave.reset();
                        }
                    }
                    drop(reader);
                }
                let _ = MFShutdown();
                if com_ok {
                    windows::Win32::System::Com::CoUninitialize();
                }
            }
        });
        Some(Self {
            cancel,
            worker: Some(worker),
        })
    }
}

impl Drop for PreviewAudioPlayer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.worker.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_sound_moves_to_a_file_that_goes_away_with_it() {
        let parts: Vec<Vec<u8>> = (0..9_u8).map(|i| vec![i; 700 + i as usize]).collect();
        let whole = parts.concat();
        for limit in [0, 1_000, whole.len() - 1, whole.len()] {
            let mut out = SoundWriter::with_ram_limit(whole.len(), limit);
            for part in &parts {
                out.push(part).unwrap();
            }
            let sound = out.finish().unwrap();
            assert_eq!(matches!(sound.data, SoundData::Disk(..)), limit < whole.len());
            assert!(sound[..] == whole[..], "limit {limit}");
        }
        let mine = format!("rewind_sound_{}_", std::process::id());
        let left = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(&mine))
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn player_recovery_helpers_behave_as_expected() {
        assert!((catchup_seek_target_secs(0.0) - 0.005).abs() < 1e-6);
        assert!((catchup_seek_target_secs(2.0) - 2.005).abs() < 1e-6);
        assert!((catchup_seek_target_secs(-1.0) - 0.0).abs() < 1e-6);
        for n in 0..MAX_CONSECUTIVE_DECODE_ERRORS {
            assert!(!should_mark_eof_on_decode_error(n));
        }
        assert!(should_mark_eof_on_decode_error(MAX_CONSECUTIVE_DECODE_ERRORS));
        assert!(should_mark_eof_on_decode_error(MAX_CONSECUTIVE_DECODE_ERRORS + 3));
    }

    #[test]
    #[ignore]
    fn live_playback_concurrent_with_1080p120_capture() {
        let user_profile = std::env::var("USERPROFILE").expect("USERPROFILE unset");
        let desktop_dir = std::path::PathBuf::from(user_profile)
            .join("Videos")
            .join("Rewind")
            .join("Desktop");
        let preferred = desktop_dir.join("Desktop_1797273500_527_1.mp4");
        let clip_path = if preferred.exists() {
            preferred
        } else {
            std::fs::read_dir(&desktop_dir)
                .expect("Desktop clips dir missing")
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .find(|p| {
                    p.extension().is_some_and(|ext| ext == "mp4")
                        && std::fs::metadata(p).map(|m| m.len() > 10_000_000).unwrap_or(false)
                })
                .expect("No >=10MB mp4 clip found in Desktop folder")
        };

        let hw = crate::capture::detect_hardware();
        let cfg = crate::config::AppConfig {
            codec: if hw.supports_hevc {
                crate::config::VideoCodec::Hevc
            } else {
                crate::config::VideoCodec::H264
            },
            encoder_preference: hw.native_encoder(),
            rate_control: crate::config::RateControl::Cqp,
            cqp_qp: 20,
            resolution: crate::config::Resolution::P1080,
            fps: crate::config::FrameRate::Fps120,
            capture_sharpen: crate::config::SharpenLevel::Off,
            ..crate::config::AppConfig::default()
        };

        let cap_stop = Arc::new(AtomicBool::new(false));
        let cap_stop_w = cap_stop.clone();
        let (cap_ready_tx, cap_ready_rx) = mpsc::channel::<()>();
        let cap_thread = thread::spawn(move || {
            let mut pipe = crate::capture::GpuCapturePipeline::open(&cfg, &hw)
                .expect("GpuCapturePipeline::open failed");
            let _timer_guard = crate::win_ffi::TimerPeriodGuard::acquire_1ms();
            crate::win_ffi::boost_current_thread_priority();
            let timer = crate::win_ffi::HighResTimer::new();

            for _ in 0..12 {
                let _ = pipe.capture_and_encode_frame();
                thread::sleep(Duration::from_millis(8));
            }
            let _ = cap_ready_tx.send(());

            let mut pts_list: Vec<i64> = Vec::with_capacity(640);
            let mut origin = Instant::now();
            let mut count = 0_u64;
            let interval = Duration::from_nanos(1_000_000_000 / 120);
            let run_start = Instant::now();
            while !cap_stop_w.load(Ordering::Acquire) {
                for p in pipe.capture_and_encode_frame() {
                    if p.track == crate::ring_buffer::PacketTrack::Video {
                        pts_list.push(p.pts_100ns);
                    }
                }
                count += 1;
                let target = origin + interval.saturating_mul(count as u32);
                let now = Instant::now();
                if now > target + interval.saturating_mul(4) {
                    origin = now;
                    count = 0;
                    continue;
                }
                if target > now {
                    let rem = target - now;
                    if rem > Duration::from_micros(300) {
                        let s = rem - Duration::from_micros(200);
                        if let Some(t) = &timer {
                            t.wait_100ns((s.as_nanos() / 100) as i64);
                        } else {
                            thread::sleep(s);
                        }
                    }
                    while Instant::now() < target {
                        std::hint::spin_loop();
                    }
                }
            }
            let elapsed = run_start.elapsed().as_secs_f64();
            let achieved = pts_list.len() as f64 / elapsed;
            let mut drops = 0_usize;
            for w in pts_list.windows(2) {
                let dt_ms = (w[1] - w[0]) as f64 / 10_000.0;
                if dt_ms > 12.0 {
                    drops += 1;
                }
            }
            (pts_list.len(), elapsed, achieved, drops)
        });

        cap_ready_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("capture worker failed to start");

        let dec = VideoDecoder::open_with_ctx(&clip_path, 60.0, None, true)
            .expect("VideoDecoder::open_with_ctx failed");
        dec.set_audio_gain(0.0);
        dec.set_playing(true);

        let preload_start = Instant::now();
        while !dec.preload_progress().0 {
            assert!(
                preload_start.elapsed() < Duration::from_secs(5),
                "decoder preload timed out"
            );
            thread::sleep(Duration::from_millis(10));
        }

        let mut seq = 0_u64;
        let mut frames = 0_usize;
        let mut last_frame_at = Instant::now();
        let mut max_gap_ms = 0_u128;
        let play_start = Instant::now();
        while play_start.elapsed() < Duration::from_secs(3) {
            let got_zc = dec.take_latest_zero_copy(&mut seq).is_some();
            let got_img = dec.take_latest_frame(&mut seq).is_some();
            if got_zc || got_img {
                frames += 1;
                let gap = last_frame_at.elapsed().as_millis();
                if gap > max_gap_ms {
                    max_gap_ms = gap;
                }
                last_frame_at = Instant::now();
            }
            thread::sleep(Duration::from_millis(4));
        }
        let pos_secs = dec.current_pos_secs();
        drop(dec);

        cap_stop.store(true, Ordering::Release);
        let (cap_frames, cap_elapsed, cap_fps, cap_drops) =
            cap_thread.join().expect("capture thread panicked");

        println!(
            "live_concurrent: cap_frames={cap_frames} cap_elapsed={cap_elapsed:.3}s cap_fps={cap_fps:.2} cap_drops={cap_drops} | play_frames={frames} max_gap_ms={max_gap_ms} pos_secs={pos_secs:.2}"
        );
        assert!(
            cap_fps >= 119.0 && cap_drops == 0,
            "capture regressed: fps={cap_fps:.2} drops={cap_drops}"
        );
        assert!(
            frames >= 90 && max_gap_ms <= 250 && pos_secs >= 2.0,
            "playback stalled: frames={frames} max_gap_ms={max_gap_ms} pos_secs={pos_secs:.2}"
        );
    }

    #[test]
    fn nv12_to_full_color_image_ignores_1088_and_crop_padding() {
        let w = 16_u32;
        let h = 10_u32;
        let coded_h = 16_u32;
        let stride = 24_u32;
        let crop_x = 4_u32;
        let crop_y = 4_u32;
        let mut raw = vec![0_u8; stride as usize * coded_h as usize * 3 / 2];
        for y in crop_y as usize..(crop_y + h) as usize {
            let off = y * stride as usize + crop_x as usize;
            raw[off..off + w as usize].fill(200);
        }
        let uv_base = stride as usize * coded_h as usize;
        for y in (crop_y as usize / 2)..(crop_y as usize / 2 + h as usize / 2) {
            let off = uv_base + y * stride as usize + (crop_x as usize & !1);
            raw[off..off + w as usize].fill(128);
        }
        let pool = FrameBufferPool::new();
        let img = nv12_to_full_color_image(&raw, stride, h, crop_x, crop_y, w, h, 2, &pool);
        assert_eq!(img.size, [w as usize, h as usize]);
        for px in &img.pixels {
            assert_eq!(px.r(), 200);
            assert_eq!(px.g(), 200);
            assert_eq!(px.b(), 200);
        }
    }

    #[test]
    fn nv12_to_display_rgba_and_bgra_ignore_crop_padding() {
        let w = 16_u32;
        let h = 10_u32;
        let coded_h = 16_u32;
        let stride = 24_u32;
        let crop_x = 4_u32;
        let crop_y = 4_u32;
        let mut raw = vec![0_u8; stride as usize * coded_h as usize * 3 / 2];
        for y in crop_y as usize..(crop_y + h) as usize {
            let off = y * stride as usize + crop_x as usize;
            raw[off..off + w as usize].fill(180);
        }
        let uv_base = stride as usize * coded_h as usize;
        for y in (crop_y as usize / 2)..(crop_y as usize / 2 + h as usize / 2) {
            let off = uv_base + y * stride as usize + (crop_x as usize & !1);
            raw[off..off + w as usize].fill(128);
        }
        let (dw, dh, rgba) = nv12_to_display_rgba(&raw, stride, h, crop_x, crop_y, w, h, 2, 1920);
        assert_eq!((dw, dh), (w, h));
        for px in rgba.as_chunks::<4>().0 {
            assert_eq!((px[0], px[1], px[2]), (180, 180, 180));
        }

        let byte_stride = (w as usize + crop_x as usize + 4) * 4;
        let mut bgra = vec![0_u8; byte_stride * (h as usize + crop_y as usize + 2)];
        for y in 0..bgra.len() / 4 {
            bgra[y * 4 + 1] = 255;
        }
        for y in crop_y as usize..(crop_y + h) as usize {
            for x in crop_x as usize..(crop_x + w) as usize {
                let p = y * byte_stride + x * 4;
                bgra[p] = 90;
                bgra[p + 1] = 90;
                bgra[p + 2] = 90;
                bgra[p + 3] = 255;
            }
        }
        let pool = FrameBufferPool::new();
        let img = bgra_to_full_color_image(&bgra, crop_x, crop_y, w, h, byte_stride, &pool);
        for px in &img.pixels {
            assert_eq!((px.r(), px.g(), px.b()), (90, 90, 90));
        }
    }

    #[test]
    fn monotonic_playback_pos_never_jitters_backward() {
        let mut last_reported = 1.0_f32;
        let last_presented = 0.98_f32;
        let p1 = monotonic_playback_pos(0.992, last_presented, last_reported, 30.0);
        assert!(p1 >= last_reported, "p1={p1} < last_reported={last_reported}");
        last_reported = p1;

        let p2 = monotonic_playback_pos(1.033, last_presented, last_reported, 30.0);
        assert!(p2 > last_reported);
        last_reported = p2;

        let p3 = monotonic_playback_pos(1.020, last_presented, last_reported, 30.0);
        assert_eq!(p3, last_reported);

        let p_end = monotonic_playback_pos(31.5, 29.9, last_reported, 30.0);
        assert_eq!(p_end, 30.0);
    }

    #[test]
    fn frame_queue_headroom_and_catchup_hysteresis() {
        for &(w, h) in &[(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)] {
            let cap_nv12 = buffer_capacity_for_mode(w, h, true);
            let cap_rgba = buffer_capacity_for_mode(w, h, false);
            assert!((4..=8).contains(&cap_nv12), "{w}x{h} nv12 cap={cap_nv12}");
            assert!((4..=8).contains(&cap_rgba), "{w}x{h} rgba cap={cap_rgba}");
        }
        assert!(!should_catchup_seek(0.25, Duration::from_secs(5)));
        assert!(!should_catchup_seek(0.90, Duration::from_millis(500)));
        assert!(should_catchup_seek(0.90, Duration::from_millis(1000)));
    }

    #[test]
    fn an_older_seek_never_moves_the_position() {
        let mut shared = PlayerShared {
            latest_frame: None,
            latest_zc: None,
            latest_nv12: None,
            warmup_zc: None,
            frame_seq: 0,
            pos_secs: 9.0,
            asked_seek: 2,
            done_seek: 1,
            native_dims: (0, 0),
            preload_ready: true,
            preload_progress: 1.0,
            audio_tracks: Vec::new(),
            audio_pending: false,
        };
        shared.set_pos(12.008);
        assert_eq!(shared.pos_secs, 9.0);
        shared.done_seek = 2;
        shared.set_pos(9.5);
        assert_eq!(shared.pos_secs, 9.5);
    }

    #[test]
    #[ignore]
    fn live_scrubbing_holds_and_seeks_land_exactly() {
        let clip = std::env::var("REWIND_TEST_CLIP").expect("REWIND_TEST_CLIP unset");
        let dec = VideoDecoder::open(Path::new(&clip), 12.0).expect("open clip");
        dec.set_audio_gain(0.0);
        let mut seq = 0_u64;
        let mut new_picture = || {
            dec.take_latest_nv12(&mut seq).is_some() || dec.take_latest_frame(&mut seq).is_some()
        };
        let starts_after = |t: f32| {
            let from = Instant::now();
            while dec.current_pos_secs() <= t {
                assert!(from.elapsed() < Duration::from_secs(4), "no playback after {t}");
                thread::sleep(Duration::from_millis(2));
            }
            assert!(dec.current_pos_secs() < t + 0.2);
        };
        thread::sleep(Duration::from_millis(1500));
        for round in 0..3 {
            let mut last = Instant::now();
            for i in 0..60 {
                let t = 5.0 + 4.0 * (i as f32 * 0.35 + round as f32).sin();
                dec.scrub(t);
                dec.set_playing(round != 1);
                let from = Instant::now();
                while from.elapsed() < Duration::from_millis(50) {
                    if new_picture() {
                        last = Instant::now();
                    }
                    assert_eq!(dec.current_pos_secs(), t);
                    assert!(last.elapsed() < Duration::from_millis(700), "scrubbing froze");
                    thread::sleep(Duration::from_millis(1));
                }
            }
            let held = dec.current_pos_secs();
            thread::sleep(Duration::from_millis(400));
            assert_eq!(dec.current_pos_secs(), held);
            if round == 2 {
                dec.set_playing(false);
                dec.set_playing(true);
                starts_after(held);
            } else {
                dec.seek(3.7);
                dec.set_playing(true);
                starts_after(3.7);
            }
            thread::sleep(Duration::from_millis(500));
        }
    }
}
