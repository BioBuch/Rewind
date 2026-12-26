use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use eframe::egui_wgpu::{self, wgpu};
use rewind::player::Nv12Frame;

use crate::gl_interop::{
    can_upload_nv12_layout, compute_nv12_plane_layout, nv12_uv_clamp_bounds, Nv12PlaneLayout,
};

const NV12_WGSL: &str = r#"
struct Nv12Uniforms {
    size: vec2<f32>,
    uv_scale: vec2<f32>,
    y_bounds: vec4<f32>,
    uv_bounds: vec4<f32>,
    radius: f32,
    matrix: u32,
    range: u32,
    is_srgb: u32,
};

@group(0) @binding(0) var<uniform> u: Nv12Uniforms;
@group(0) @binding(1) var t_y: texture_2d<f32>;
@group(0) @binding(2) var t_uv: texture_2d<f32>;
@group(0) @binding(3) var s_y: sampler;
@group(0) @binding(4) var s_uv: sampler;

struct VertexOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VertexOut {
    let x = select(-1.0, 3.0, vi == 1u);
    let y = select(-1.0, 3.0, vi == 2u);
    var out: VertexOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn linear_from_gamma_rgb(srgb: vec3<f32>) -> vec3<f32> {
    let cutoff = srgb < vec3<f32>(0.04045);
    let lower = srgb / vec3<f32>(12.92);
    let higher = pow((srgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let y_uv = clamp(in.uv, u.y_bounds.xy, u.y_bounds.zw);
    let c_uv = clamp(in.uv * u.uv_scale, u.uv_bounds.xy, u.uv_bounds.zw);
    var y = textureSample(t_y, s_y, y_uv).r;
    var uv = textureSample(t_uv, s_uv, c_uv).rg - vec2<f32>(0.5, 0.5);
    if u.range != 2u {
        y = (y - 16.0 / 255.0) * (255.0 / 219.0);
        uv = uv * (255.0 / 224.0);
    }
    var rgb: vec3<f32>;
    if u.matrix != 0u {
        rgb = vec3<f32>(
            y + 1.5748 * uv.y,
            y - 0.1873 * uv.x - 0.4681 * uv.y,
            y + 1.8556 * uv.x
        );
    } else {
        rgb = vec3<f32>(
            y + 1.4020 * uv.y,
            y - 0.3441 * uv.x - 0.7141 * uv.y,
            y + 1.7720 * uv.x
        );
    }
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    var alpha = 1.0;
    if u.radius > 0.5 {
        let p = (in.uv - vec2<f32>(0.5, 0.5)) * u.size;
        let q = abs(p) - (u.size * 0.5 - vec2<f32>(u.radius, u.radius));
        let d = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - u.radius;
        alpha = 1.0 - smoothstep(-0.75, 0.75, d);
    }
    if u.is_srgb != 0u {
        rgb = linear_from_gamma_rgb(rgb);
    }
    return vec4<f32>(rgb, alpha);
}
"#;

#[derive(Clone, Copy)]
struct Nv12Uniforms {
    size: [f32; 2],
    uv_scale: [f32; 2],
    y_bounds: [f32; 4],
    uv_bounds: [f32; 4],
    radius: f32,
    matrix: u32,
    range: u32,
    is_srgb: u32,
}

impl Nv12Uniforms {
    fn to_bytes(self) -> [u8; 64] {
        let mut out = [0_u8; 64];
        let mut off = 0;
        let mut push = |b: [u8; 4]| {
            out[off..off + 4].copy_from_slice(&b);
            off += 4;
        };
        for v in self.size {
            push(v.to_ne_bytes());
        }
        for v in self.uv_scale {
            push(v.to_ne_bytes());
        }
        for v in self.y_bounds {
            push(v.to_ne_bytes());
        }
        for v in self.uv_bounds {
            push(v.to_ne_bytes());
        }
        push(self.radius.to_ne_bytes());
        push(self.matrix.to_ne_bytes());
        push(self.range.to_ne_bytes());
        push(self.is_srgb.to_ne_bytes());
        out
    }
}

struct Nv12Textures {
    y_tex: wgpu::Texture,
    uv_tex: wgpu::Texture,
    bg_linear: wgpu::BindGroup,
    bg_nearest: wgpu::BindGroup,
    tex_w: u32,
    tex_h: u32,
    uploaded_seq: u64,
    uploaded_ptr: usize,
}

struct Nv12WgpuState {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    sampler_linear: wgpu::Sampler,
    sampler_nearest: wgpu::Sampler,
    is_srgb: bool,
    textures: Option<Nv12Textures>,
    ready_to_draw: bool,
}

impl Nv12WgpuState {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rewind_nv12_wgsl"),
            source: wgpu::ShaderSource::Wgsl(NV12_WGSL.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rewind_nv12_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rewind_nv12_pl"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rewind_nv12_pipe"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview: None,
            cache: None,
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rewind_nv12_uniforms"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rewind_nv12_linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rewind_nv12_nearest"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        Self {
            pipeline,
            bind_group_layout,
            uniform_buf,
            sampler_linear,
            sampler_nearest,
            is_srgb: target_format.is_srgb(),
            textures: None,
            ready_to_draw: false,
        }
    }

    fn upload_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Nv12Frame,
        layout: &Nv12PlaneLayout,
        vp_w: f32,
        vp_h: f32,
        radius_px: f32,
    ) {
        let data_ptr = frame.data.as_ptr() as usize;
        let need_realloc = self
            .textures
            .as_ref()
            .is_none_or(|t| t.tex_w != layout.w || t.tex_h != layout.h);
        if need_realloc {
            let y_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rewind_nv12_y"),
                size: wgpu::Extent3d {
                    width: layout.w,
                    height: layout.h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let uv_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rewind_nv12_uv"),
                size: wgpu::Extent3d {
                    width: layout.uv_w,
                    height: layout.uv_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rg8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let y_view = y_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let uv_view = uv_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let make_bg = |y_sampler: &wgpu::Sampler, label: &str| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &self.bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.uniform_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&y_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&uv_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(y_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                        },
                    ],
                })
            };
            let bg_linear = make_bg(&self.sampler_linear, "rewind_nv12_bg_linear");
            let bg_nearest = make_bg(&self.sampler_nearest, "rewind_nv12_bg_nearest");
            self.textures = Some(Nv12Textures {
                y_tex,
                uv_tex,
                bg_linear,
                bg_nearest,
                tex_w: layout.w,
                tex_h: layout.h,
                uploaded_seq: u64::MAX,
                uploaded_ptr: 0,
            });
        }

        let Some(tex) = self.textures.as_mut() else {
            self.ready_to_draw = false;
            return;
        };
        if need_realloc || tex.uploaded_seq != frame.seq || tex.uploaded_ptr != data_ptr {
            let y_slice = &frame.data[layout.y_off..layout.y_bytes];
            queue.write_texture(
                wgpu::ImageCopyTexture {
                    texture: &tex.y_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                y_slice,
                wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(layout.stride),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: layout.w,
                    height: layout.h,
                    depth_or_array_layers: 1,
                },
            );
            let uv_slice = &frame.data[layout.y_bytes + layout.uv_off..layout.y_bytes + layout.uv_bytes];
            queue.write_texture(
                wgpu::ImageCopyTexture {
                    texture: &tex.uv_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                uv_slice,
                wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(layout.stride),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: layout.uv_w,
                    height: layout.uv_h,
                    depth_or_array_layers: 1,
                },
            );
            tex.uploaded_seq = frame.seq;
            tex.uploaded_ptr = data_ptr;
        }

        let (y_bounds, uv_bounds, uv_scale) = nv12_uv_clamp_bounds(layout.w, layout.h);
        let uniforms = Nv12Uniforms {
            size: [vp_w.max(1.0), vp_h.max(1.0)],
            uv_scale,
            y_bounds,
            uv_bounds,
            radius: radius_px,
            matrix: frame.yuv_matrix_bit,
            range: frame.nominal_range,
            is_srgb: u32::from(self.is_srgb),
        };
        queue.write_buffer(&self.uniform_buf, 0, &uniforms.to_bytes());
        self.ready_to_draw = true;
    }

    fn release_textures(&mut self) {
        self.textures = None;
        self.ready_to_draw = false;
    }
}

static WGPU_ACTIVE: AtomicBool = AtomicBool::new(false);
static WGPU_MAX_TEX_DIM: AtomicU32 = AtomicU32::new(8192);

pub fn is_active() -> bool {
    WGPU_ACTIVE.load(Ordering::Acquire)
}

pub fn reset_inactive() {
    WGPU_ACTIVE.store(false, Ordering::Release);
}

pub fn init(render_state: &egui_wgpu::RenderState) {
    let info = render_state.adapter.get_info();
    let max_tex = render_state.device.limits().max_texture_dimension_2d;
    WGPU_MAX_TEX_DIM.store(max_tex, Ordering::Release);
    let state = Nv12WgpuState::new(&render_state.device, render_state.target_format);
    render_state.renderer.write().callback_resources.insert(state);
    WGPU_ACTIVE.store(true, Ordering::Release);
    rewind::log::info(
        "wgpu_nv12",
        &format!(
            "NV12 wgpu ready (backend={:?}, device_type={:?}, vendor=0x{:04X}, device=0x{:04X}, format={:?}, max_tex={})",
            info.backend, info.device_type, info.vendor, info.device, render_state.target_format, max_tex
        ),
    );
}

pub fn release_textures(render_state: &egui_wgpu::RenderState) {
    let mut renderer = render_state.renderer.write();
    if let Some(state) = renderer.callback_resources.get_mut::<Nv12WgpuState>() {
        state.release_textures();
    }
}

pub fn can_upload_nv12_wgpu(frame: &Nv12Frame, max_tex: u32) -> bool {
    let Some(layout) = compute_nv12_plane_layout(frame) else {
        return false;
    };
    if !can_upload_nv12_layout(&layout) {
        return false;
    }
    layout.w <= max_tex
        && layout.h <= max_tex
        && layout.stride >= layout.w
        && layout.stride >= layout.uv_w.saturating_mul(2)
}

pub fn nv12_gpu_available() -> bool {
    if is_active() {
        true
    } else {
        crate::gl_interop::nv12_gl_available()
    }
}

pub fn can_upload_nv12(frame: &Nv12Frame) -> bool {
    if is_active() {
        can_upload_nv12_wgpu(frame, WGPU_MAX_TEX_DIM.load(Ordering::Acquire))
    } else {
        crate::gl_interop::can_upload_nv12_frame(frame)
    }
}

struct Nv12WgpuCallback {
    rect: egui::Rect,
    frame: Nv12Frame,
    nearest: bool,
    radius_px: f32,
}

impl egui_wgpu::CallbackTrait for Nv12WgpuCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(state) = callback_resources.get_mut::<Nv12WgpuState>() else {
            return Vec::new();
        };
        let max_tex = device.limits().max_texture_dimension_2d;
        let Some(layout) = compute_nv12_plane_layout(&self.frame).filter(|l| {
            can_upload_nv12_layout(l)
                && l.w <= max_tex
                && l.h <= max_tex
                && l.stride >= l.w
                && l.stride >= l.uv_w.saturating_mul(2)
        }) else {
            state.ready_to_draw = false;
            return Vec::new();
        };
        let info = egui::PaintCallbackInfo {
            viewport: self.rect,
            clip_rect: self.rect,
            pixels_per_point: screen_descriptor.pixels_per_point,
            screen_size_px: screen_descriptor.size_in_pixels,
        };
        let vp = info.viewport_in_pixels();
        state.upload_frame(
            device,
            queue,
            &self.frame,
            &layout,
            vp.width_px.max(1) as f32,
            vp.height_px.max(1) as f32,
            self.radius_px,
        );
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(state) = callback_resources.get::<Nv12WgpuState>() else {
            return;
        };
        if !state.ready_to_draw {
            return;
        }
        let Some(tex) = state.textures.as_ref() else {
            return;
        };
        let bg = if self.nearest {
            &tex.bg_nearest
        } else {
            &tex.bg_linear
        };
        render_pass.set_pipeline(&state.pipeline);
        render_pass.set_bind_group(0, bg, &[]);
        render_pass.draw(0..3, 0..1);
    }
}

pub fn paint_nv12_callback(
    rect: egui::Rect,
    frame: Nv12Frame,
    nearest: bool,
    radius_px: f32,
    ctx: egui::Context,
) -> egui::PaintCallback {
    if is_active() {
        egui_wgpu::Callback::new_paint_callback(
            rect,
            Nv12WgpuCallback {
                rect,
                frame,
                nearest,
                radius_px,
            },
        )
    } else {
        egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                if !crate::gl_interop::paint_nv12_frame(
                    painter.gl(),
                    &info,
                    &frame,
                    nearest,
                    radius_px,
                ) {
                    ctx.request_repaint();
                }
            })),
        }
    }
}

const DX12_GUARD_FILE: &str = ".dx12_init_guard";

fn dx12_failed_starts(app_dir: &Path, version: &str) -> u32 {
    let text = std::fs::read_to_string(app_dir.join(DX12_GUARD_FILE)).unwrap_or_default();
    match text.trim().split_once(' ') {
        Some((v, n)) if v == version => n.parse().unwrap_or(0),
        _ => 0,
    }
}

pub fn dx12_marked_crashed(app_dir: &Path, version: &str) -> bool {
    dx12_failed_starts(app_dir, version) >= 2
}

pub fn mark_dx12_starting(app_dir: &Path, version: &str) {
    let starts = dx12_failed_starts(app_dir, version).saturating_add(1);
    let _ = std::fs::create_dir_all(app_dir);
    let _ = std::fs::write(app_dir.join(DX12_GUARD_FILE), format!("{version} {starts}"));
}

pub fn clear_dx12_guard(app_dir: &Path) {
    let _ = std::fs::remove_file(app_dir.join(DX12_GUARD_FILE));
}

#[cfg(target_os = "windows")]
fn primary_dxgi_adapter_ids() -> Option<(u32, u32)> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let adapter = factory.EnumAdapters1(0).ok()?;
        let desc = adapter.GetDesc1().ok()?;
        Some((desc.VendorId, desc.DeviceId))
    }
}

#[cfg(not(target_os = "windows"))]
fn primary_dxgi_adapter_ids() -> Option<(u32, u32)> {
    None
}

pub fn select_power_preference(
    primary_ids: Option<(u32, u32)>,
    adapters: &[(u32, u32, wgpu::DeviceType)],
) -> wgpu::PowerPreference {
    if let Some((pv, pd)) = primary_ids {
        if adapters
            .iter()
            .any(|&(v, d, ty)| v == pv && d == pd && ty == wgpu::DeviceType::IntegratedGpu)
        {
            return wgpu::PowerPreference::LowPower;
        }
    }
    wgpu::PowerPreference::HighPerformance
}

pub fn probe_wgpu_backend(backend: wgpu::Backends) -> Option<wgpu::PowerPreference> {
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: backend,
        ..Default::default()
    });
    let hw: Vec<(u32, u32, wgpu::DeviceType)> = inst
        .enumerate_adapters(backend)
        .into_iter()
        .map(|a| {
            let i = a.get_info();
            (i.vendor, i.device, i.device_type)
        })
        .filter(|&(_, _, ty)| {
            matches!(
                ty,
                wgpu::DeviceType::DiscreteGpu
                    | wgpu::DeviceType::IntegratedGpu
                    | wgpu::DeviceType::VirtualGpu
            )
        })
        .collect();
    if hw.is_empty() {
        return None;
    }
    Some(select_power_preference(primary_dxgi_adapter_ids(), &hw))
}

pub fn candidate_wgpu_backends(forced_env: Option<wgpu::Backends>) -> Vec<wgpu::Backends> {
    match forced_env {
        Some(forced) => vec![forced],
        None => vec![wgpu::Backends::DX12],
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eframe::egui_wgpu::wgpu;
    use rewind::player::Nv12Frame;

    use super::{can_upload_nv12_wgpu, compute_nv12_plane_layout, Nv12WgpuState};

    fn render_nv12_readback(
        backend: wgpu::Backends,
        format: wgpu::TextureFormat,
        frame: &Nv12Frame,
        radius_px: f32,
    ) -> Option<Vec<[u8; 4]>> {
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: backend,
            ..Default::default()
        });
        let adapters = inst.enumerate_adapters(backend);
        let adapter = adapters
            .iter()
            .find(|a| a.get_info().device_type != wgpu::DeviceType::Cpu)
            .or_else(|| adapters.first())?;
        let (device, queue) = pollster_block(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("nv12_test_dev"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        ))
        .ok()?;
        let layout = compute_nv12_plane_layout(frame)?;
        let mut state = Nv12WgpuState::new(&device, format);
        let w = layout.w;
        let h = layout.h;
        state.upload_frame(&device, &queue, frame, &layout, w as f32, h as f32, radius_px);

        let rt = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nv12_test_rt"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = rt.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nv12_test_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&state.pipeline);
            pass.set_bind_group(0, &state.textures.as_ref()?.bg_linear, &[]);
            pass.draw(0..3, 0..1);
        }
        let padded_bpr = (w * 4).div_ceil(256) * 256;
        let read_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12_test_read"),
            size: (padded_bpr * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            rt.as_image_copy(),
            wgpu::ImageCopyBuffer {
                buffer: &read_buf,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let sub = queue.submit(Some(encoder.finish()));
        let slice = read_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device.poll(wgpu::Maintain::WaitForSubmissionIndex(sub));
        rx.recv().ok()?.ok()?;
        let data = slice.get_mapped_range();
        let mut pixels = Vec::with_capacity((w * h) as usize);
        let bgra = matches!(
            format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        for row in 0..h as usize {
            let base = row * padded_bpr as usize;
            for col in 0..w as usize {
                let p = base + col * 4;
                let px = if bgra {
                    [data[p + 2], data[p + 1], data[p], data[p + 3]]
                } else {
                    [data[p], data[p + 1], data[p + 2], data[p + 3]]
                };
                pixels.push(px);
            }
        }
        drop(data);
        read_buf.unmap();
        Some(pixels)
    }

    fn pollster_block<F: std::future::Future>(fut: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        fn noop(_: *const ()) {}
        fn clone(p: *const ()) -> RawWaker {
            RawWaker::new(p, &VTABLE)
        }
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut fut = std::pin::pin!(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(val) => return val,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    #[test]
    fn nv12_wgpu_upload_guard_enforces_max_tex_and_layout() {
        let ok = Nv12Frame {
            width: 1366,
            height: 768,
            stride: 1376,
            coded_height: 768,
            crop_x: 0,
            crop_y: 0,
            yuv_matrix_bit: 1,
            nominal_range: 1,
            data: Arc::new(vec![128_u8; 1376 * 768 * 3 / 2]),
            seq: 1,
        };
        assert!(can_upload_nv12_wgpu(&ok, 8192));
        assert!(!can_upload_nv12_wgpu(&ok, 1024));
    }

    #[test]
    fn nv12_wgpu_shader_matches_full_and_limited_range_orientation_and_corners() {
        let make_frame = |y_top: u8, y_bot: u8, range: u32, matrix: u32| {
            let (w, h, stride) = (64_u32, 64_u32, 64_usize);
            let mut data = vec![128_u8; stride * h as usize * 3 / 2];
            for row in 0..h as usize {
                let y = if row < (h as usize) / 2 { y_top } else { y_bot };
                data[row * stride..(row + 1) * stride].fill(y);
            }
            Nv12Frame {
                width: w,
                height: h,
                stride: stride as u32,
                coded_height: h,
                crop_x: 0,
                crop_y: 0,
                yuv_matrix_bit: matrix,
                nominal_range: range,
                data: Arc::new(data),
                seq: 1,
            }
        };

        let mut tested = 0;
        for format in [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Bgra8UnormSrgb,
        ] {
            let full = make_frame(80, 200, 2, 1);
            let Some(px_full) = render_nv12_readback(wgpu::Backends::DX12, format, &full, 12.0) else {
                continue;
            };
            tested += 1;
            let top_mid = px_full[16 * 64 + 32];
            let bot_mid = px_full[48 * 64 + 32];
            let corner = px_full[0];
            assert!(
                (top_mid[0] as i32 - 80).abs() <= 1
                    && (top_mid[1] as i32 - 80).abs() <= 1
                    && (top_mid[2] as i32 - 80).abs() <= 1
                    && top_mid[3] == 255,
                "DX12 {format:?} full top_mid={top_mid:?}"
            );
            assert!(
                (bot_mid[0] as i32 - 200).abs() <= 1 && bot_mid[3] == 255,
                "DX12 {format:?} orientation/full bot_mid={bot_mid:?}"
            );
            assert_eq!(corner[3], 0, "DX12 {format:?} rounded corner={corner:?}");

            let lim = make_frame(80, 80, 1, 1);
            let px_lim = render_nv12_readback(wgpu::Backends::DX12, format, &lim, 0.0).unwrap();
            let mid = px_lim[32 * 64 + 32];
            assert!(
                (mid[0] as i32 - 75).abs() <= 1 && mid[3] == 255,
                "DX12 {format:?} limited mid={mid:?}"
            );
        }
        assert_eq!(tested, 2, "expected DX12 shader readback on both formats");
    }

    #[test]
    fn nv12_wgpu_non16_stride_and_crop_match_cpu_fallback() {
        let (w, h, stride, coded_h) = (138_u32, 76_u32, 144_usize, 80_usize);
        let (crop_x, crop_y) = (2_u32, 2_u32);
        let mut data = vec![0_u8; stride * coded_h * 3 / 2];
        for row in 0..h as usize {
            for col in 0..w as usize {
                let y = ((row * 3 + col) % 200 + 20) as u8;
                data[(row + crop_y as usize) * stride + (col + crop_x as usize)] = y;
            }
        }
        let uv_base = stride * coded_h;
        for row in 0..(h as usize / 2) {
            for col in 0..(w as usize / 2) {
                let off = uv_base + (row + crop_y as usize / 2) * stride + (crop_x as usize) + col * 2;
                data[off] = 110;
                data[off + 1] = 150;
            }
        }
        let frame = Nv12Frame {
            width: w,
            height: h,
            stride: stride as u32,
            coded_height: coded_h as u32,
            crop_x,
            crop_y,
            yuv_matrix_bit: 1,
            nominal_range: 1,
            data: Arc::new(data),
            seq: 7,
        };
        let cpu = crate::gl_interop::nv12_to_color_image_into(&frame, Vec::new()).unwrap();
        let gpu = render_nv12_readback(wgpu::Backends::DX12, wgpu::TextureFormat::Bgra8Unorm, &frame, 0.0)
            .expect("DX12 readback");
        for &(row, col) in &[(4_usize, 10_usize), (37, 68), (70, 128)] {
            let c = cpu.pixels[row * w as usize + col];
            let g = gpu[row * w as usize + col];
            assert!(
                (g[0] as i32 - c.r() as i32).abs() <= 2
                    && (g[1] as i32 - c.g() as i32).abs() <= 2
                    && (g[2] as i32 - c.b() as i32).abs() <= 2,
                "DX12 at ({row},{col}): gpu={g:?} cpu=({}, {}, {})",
                c.r(),
                c.g(),
                c.b()
            );
        }
    }

    #[test]
    fn candidate_wgpu_backends_uses_dx12_by_default_and_respects_env() {
        assert_eq!(
            super::candidate_wgpu_backends(Some(wgpu::Backends::VULKAN)),
            vec![wgpu::Backends::VULKAN]
        );
        assert_eq!(
            super::candidate_wgpu_backends(None),
            vec![wgpu::Backends::DX12]
        );
    }

    #[test]
    fn select_power_preference_follows_primary_display_adapter() {
        let hybrid = [
            (0x10DE, 0x28E0, wgpu::DeviceType::DiscreteGpu),
            (0x8086, 0x46A6, wgpu::DeviceType::IntegratedGpu),
        ];
        assert_eq!(
            super::select_power_preference(Some((0x8086, 0x46A6)), &hybrid),
            wgpu::PowerPreference::LowPower
        );
        assert_eq!(
            super::select_power_preference(Some((0x10DE, 0x28E0)), &hybrid),
            wgpu::PowerPreference::HighPerformance
        );
        assert_eq!(
            super::select_power_preference(None, &hybrid),
            wgpu::PowerPreference::HighPerformance
        );
    }

    #[test]
    fn dx12_crash_guard_roundtrips_and_resets_on_new_version() {
        let dir = std::env::temp_dir().join(format!(
            "rewind_dx12_guard_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!super::dx12_marked_crashed(&dir, "2.0.1"));
        super::mark_dx12_starting(&dir, "2.0.1");
        assert!(!super::dx12_marked_crashed(&dir, "2.0.1"));
        super::mark_dx12_starting(&dir, "2.0.1");
        assert!(super::dx12_marked_crashed(&dir, "2.0.1"));
        assert!(!super::dx12_marked_crashed(&dir, "2.0.2"));
        super::clear_dx12_guard(&dir);
        assert!(!super::dx12_marked_crashed(&dir, "2.0.1"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
