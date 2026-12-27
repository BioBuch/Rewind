use std::ffi::CString;
use std::mem::size_of;

use windows::core::PCSTR;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11UnorderedAccessView, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS,
    D3D11_BUFFER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_IMMUTABLE,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION,
    DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270, DXGI_MODE_ROTATION_ROTATE90,
    DXGI_SAMPLE_DESC,
};

use crate::config::ColorAdjust;

const CAS_HLSL: &str = r#"
Texture2D<float4> SrcTex : register(t0);
RWTexture2D<float4> DstTex : register(u0);

cbuffer Params : register(b0)
{
    float Strength;
    uint Width;
    uint Height;
    float _Pad;
};

float luma(float3 c)
{
    return dot(c, float3(0.2126f, 0.7152f, 0.0722f));
}

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= Width || id.y >= Height)
        return;

    int2 p = int2(id.xy);
    int2 maxP = int2(int(Width) - 1, int(Height) - 1);

    float4 c4 = SrcTex.Load(int3(p, 0));
    float3 c = c4.rgb;
    float3 n = SrcTex.Load(int3(clamp(p + int2(0, -1), int2(0, 0), maxP), 0)).rgb;
    float3 s = SrcTex.Load(int3(clamp(p + int2(0,  1), int2(0, 0), maxP), 0)).rgb;
    float3 w = SrcTex.Load(int3(clamp(p + int2(-1, 0), int2(0, 0), maxP), 0)).rgb;
    float3 e = SrcTex.Load(int3(clamp(p + int2( 1, 0), int2(0, 0), maxP), 0)).rgb;

    float lc = luma(c);
    float ln = luma(n);
    float ls = luma(s);
    float lw = luma(w);
    float le = luma(e);

    float minL = min(lc, min(min(ln, ls), min(lw, le)));
    float maxL = max(lc, max(max(ln, ls), max(lw, le)));

    float dMin = minL;
    float dMax = 1.0f - maxL;
    float amp = saturate(min(dMin, dMax) / max(maxL, 1e-5f));
    amp = sqrt(amp);

    float peak = -1.0f / lerp(8.0f, 5.0f, saturate(Strength));
    float weight = amp * peak;
    float invSum = 1.0f / (1.0f + 4.0f * weight);

    float3 outRgb = saturate((c + (n + s + w + e) * weight) * invSum);
    DstTex[id.xy] = float4(outRgb, c4.a);
}
"#;

#[repr(C)]
struct CasParams {
    strength: f32,
    width: u32,
    height: u32,
    _pad: f32,
}

const HDR_TONEMAP_HLSL: &str = r#"
cbuffer HdrParams : register(b0) {
    uint2 imgSize;
    float sdrWhiteScale;
    float pad0;
};
Texture2D<float4> srcTex : register(t0);
RWTexture2D<unorm float4> dstTex : register(u0);

float3 aces_filmic(float3 x) {
    float a = 2.51;
    float b = 0.03;
    float c = 2.43;
    float d = 0.59;
    float e = 0.14;
    return saturate((x * (a * x + b)) / (x * (c * x + d) + e));
}

float linear_to_srgb_ch(float c) {
    c = saturate(c);
    return (c <= 0.0031308) ? (c * 12.92) : (1.055 * pow(c, 1.0 / 2.4) - 0.055);
}

[numthreads(16, 16, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= imgSize.x || tid.y >= imgSize.y) return;
    float3 hdr = max(srcTex.Load(int3(tid.xy, 0)).rgb, 0.0);
    float3 scaled = hdr * sdrWhiteScale;
    float3 mapped = aces_filmic(scaled * 0.92);
    float3 srgb = float3(
        linear_to_srgb_ch(mapped.r),
        linear_to_srgb_ch(mapped.g),
        linear_to_srgb_ch(mapped.b)
    );
    dstTex[tid.xy] = float4(srgb, 1.0);
}
"#;

pub struct GpuSharpener {
    width: u32,
    height: u32,
    cs: ID3D11ComputeShader,
    out_tex: ID3D11Texture2D,
    out_uav: ID3D11UnorderedAccessView,
    cb: ID3D11Buffer,
}

impl GpuSharpener {
    pub fn new(device: &ID3D11Device, width: u32, height: u32, strength: f32) -> Option<Self> {
        if width == 0 || height == 0 || strength <= 0.0 {
            return None;
        }
        unsafe {
            let mut blob: Option<ID3DBlob> = None;
            let mut err_blob: Option<ID3DBlob> = None;
            let entry = b"main\0";
            let target = b"cs_5_0\0";
            if D3DCompile(
                CAS_HLSL.as_ptr() as *const _,
                CAS_HLSL.len(),
                PCSTR::null(),
                None,
                None,
                PCSTR(entry.as_ptr()),
                PCSTR(target.as_ptr()),
                1 << 15,
                0,
                &mut blob,
                Some(&mut err_blob),
            )
            .is_err()
            {
                return None;
            }
            let blob = blob?;
            let bytecode = std::slice::from_raw_parts(
                blob.GetBufferPointer() as *const u8,
                blob.GetBufferSize(),
            );
            let mut cs = None;
            device.CreateComputeShader(bytecode, None, Some(&mut cs)).ok()?;
            let cs = cs?;

            let out_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut out_tex = None;
            device.CreateTexture2D(&out_desc, None, Some(&mut out_tex)).ok()?;
            let out_tex = out_tex?;
            let mut out_uav = None;
            device
                .CreateUnorderedAccessView(&out_tex, None, Some(&mut out_uav))
                .ok()?;
            let out_uav = out_uav?;

            let params = CasParams {
                strength,
                width,
                height,
                _pad: 0.0,
            };
            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<CasParams>() as u32,
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let init = D3D11_SUBRESOURCE_DATA {
                pSysMem: (&params as *const CasParams) as *const _,
                SysMemPitch: 0,
                SysMemSlicePitch: 0,
            };
            let mut cb = None;
            device
                .CreateBuffer(&cb_desc, Some(&init), Some(&mut cb))
                .ok()?;
            let cb = cb?;

            Some(Self {
                width,
                height,
                cs,
                out_tex,
                out_uav,
                cb,
            })
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn apply<'a>(
        &'a self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &'a ID3D11Texture2D,
    ) -> &'a ID3D11Texture2D {
        unsafe {
            let mut view: Option<ID3D11ShaderResourceView> = None;
            if device
                .CreateShaderResourceView(src, None, Some(&mut view))
                .is_err()
            {
                return src;
            }
            let Some(srv) = view else {
                return src;
            };

            context.CSSetShader(&self.cs, None);
            let srvs = [Some(srv)];
            let uavs = [Some(self.out_uav.clone())];
            let cbs = [Some(self.cb.clone())];
            context.CSSetShaderResources(0, Some(&srvs));
            context.CSSetUnorderedAccessViews(0, 1, Some(uavs.as_ptr()), None);
            context.CSSetConstantBuffers(0, Some(&cbs));
            context.Dispatch(self.width.div_ceil(16), self.height.div_ceil(16), 1);

            let null_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
            let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            context.CSSetShaderResources(0, Some(&null_srv));
            context.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
            &self.out_tex
        }
    }
}

const COLOR_HLSL: &str = r#"
Texture2D<float4> SrcTex : register(t0);
RWTexture2D<unorm float4> DstTex : register(u0);

cbuffer Params : register(b0)
{
    float4 Rows[3];
};

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    float4 c = float4(SrcTex.Load(int3(id.xy, 0)).rgb, 1.0f);
    DstTex[id.xy] = float4(saturate(float3(dot(Rows[0], c), dot(Rows[1], c), dot(Rows[2], c))), 1.0f);
}
"#;

pub(crate) fn compile_hlsl(hlsl: &str, entry: &str, target: &str) -> Option<Vec<u8>> {
    let (entry, target) = (CString::new(entry).ok()?, CString::new(target).ok()?);
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        D3DCompile(
            hlsl.as_ptr() as *const _,
            hlsl.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr().cast()),
            PCSTR(target.as_ptr().cast()),
            1 << 15,
            0,
            &mut blob,
            None,
        )
        .ok()?;
        let blob = blob?;
        let code = blob.GetBufferPointer() as *const u8;
        Some(std::slice::from_raw_parts(code, blob.GetBufferSize()).to_vec())
    }
}

pub(crate) fn compile_shader(device: &ID3D11Device, hlsl: &str) -> Option<ID3D11ComputeShader> {
    let bytecode = compile_hlsl(hlsl, "main", "cs_5_0")?;
    let mut cs = None;
    unsafe { device.CreateComputeShader(&bytecode, None, Some(&mut cs)) }.ok()?;
    cs
}

const TURN_HLSL: &str = r#"
Texture2D<float4> SrcTex : register(t0);
RWTexture2D<float4> DstTex : register(u0);

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint2 size;
    DstTex.GetDimensions(size.x, size.y);
    uint2 p = id.xy;
    if (p.x >= size.x || p.y >= size.y)
        return;
    uint2 last = size - 1;
    DstTex[p] = SrcTex.Load(int3(SCANOUT_XY, 0));
}
"#;

fn scanout_xy(rotation: DXGI_MODE_ROTATION) -> Option<&'static str> {
    match rotation {
        DXGI_MODE_ROTATION_ROTATE90 => Some("p.y, last.x - p.x"),
        DXGI_MODE_ROTATION_ROTATE180 => Some("last.x - p.x, last.y - p.y"),
        DXGI_MODE_ROTATION_ROTATE270 => Some("last.y - p.y, p.x"),
        _ => None,
    }
}

pub struct GpuUprightTurner {
    made_for: (u32, u32, DXGI_FORMAT, DXGI_MODE_ROTATION),
    size: (u32, u32),
    cs: ID3D11ComputeShader,
    out_tex: ID3D11Texture2D,
    out_uav: ID3D11UnorderedAccessView,
}

impl GpuUprightTurner {
    fn new(
        device: &ID3D11Device,
        made_for: (u32, u32, DXGI_FORMAT, DXGI_MODE_ROTATION),
        scanout_xy: &str,
    ) -> Option<Self> {
        let (width, height, format, rotation) = made_for;
        let size = if rotation == DXGI_MODE_ROTATION_ROTATE180 { (width, height) } else { (height, width) };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let (mut out_tex, mut out_uav) = (None, None);
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut out_tex)).ok()?;
            device
                .CreateUnorderedAccessView(out_tex.as_ref()?, None, Some(&mut out_uav))
                .ok()?;
        }
        Some(Self {
            made_for,
            size,
            cs: compile_shader(device, &TURN_HLSL.replace("SCANOUT_XY", scanout_xy))?,
            out_tex: out_tex?,
            out_uav: out_uav?,
        })
    }

    pub fn turn(
        turner: &mut Option<Self>,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        scanout: &ID3D11Texture2D,
        rotation: DXGI_MODE_ROTATION,
    ) -> Option<ID3D11Texture2D> {
        let Some(scanout_xy) = scanout_xy(rotation) else {
            *turner = None;
            return None;
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { scanout.GetDesc(&mut desc) };
        let wanted = (desc.Width, desc.Height, desc.Format, rotation);
        if turner.as_ref().is_none_or(|t| t.made_for != wanted) {
            *turner = Self::new(device, wanted, scanout_xy);
        }
        let turner = turner.as_ref()?;
        let mut view: Option<ID3D11ShaderResourceView> = None;
        unsafe {
            device.CreateShaderResourceView(scanout, None, Some(&mut view)).ok()?;
            context.CSSetShader(&turner.cs, None);
            context.CSSetShaderResources(0, Some(&[view]));
            let uavs = [Some(turner.out_uav.clone())];
            context.CSSetUnorderedAccessViews(0, 1, Some(uavs.as_ptr()), None);
            context.Dispatch(turner.size.0.div_ceil(16), turner.size.1.div_ceil(16), 1);

            let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            context.CSSetShaderResources(0, Some(&[None]));
            context.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
        }
        Some(turner.out_tex.clone())
    }
}

pub struct GpuColorAdjuster {
    width: u32,
    height: u32,
    current: ColorAdjust,
    cs: ID3D11ComputeShader,
    out_tex: ID3D11Texture2D,
    out_uav: ID3D11UnorderedAccessView,
    cb: ID3D11Buffer,
}

impl GpuColorAdjuster {
    pub fn new(device: &ID3D11Device, width: u32, height: u32) -> Option<Self> {
        unsafe {
            let out_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut out_tex = None;
            device.CreateTexture2D(&out_desc, None, Some(&mut out_tex)).ok()?;
            let out_tex = out_tex?;
            let mut out_uav = None;
            device
                .CreateUnorderedAccessView(&out_tex, None, Some(&mut out_uav))
                .ok()?;

            let current = ColorAdjust::default();
            let rows = current.matrix();
            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<[[f32; 4]; 3]>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let init = D3D11_SUBRESOURCE_DATA {
                pSysMem: rows.as_ptr() as *const _,
                SysMemPitch: 0,
                SysMemSlicePitch: 0,
            };
            let mut cb = None;
            device
                .CreateBuffer(&cb_desc, Some(&init), Some(&mut cb))
                .ok()?;

            Some(Self {
                width,
                height,
                current,
                cs: compile_shader(device, COLOR_HLSL)?,
                out_tex,
                out_uav: out_uav?,
                cb: cb?,
            })
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn apply<'a>(
        &'a mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &'a ID3D11Texture2D,
        colors: ColorAdjust,
    ) -> &'a ID3D11Texture2D {
        unsafe {
            let mut view: Option<ID3D11ShaderResourceView> = None;
            let _ = device.CreateShaderResourceView(src, None, Some(&mut view));
            if view.is_none() {
                return src;
            }
            if self.current != colors {
                self.current = colors;
                let rows = colors.matrix();
                context.UpdateSubresource(&self.cb, 0, None, rows.as_ptr() as *const _, 0, 0);
            }
            context.CSSetShader(&self.cs, None);
            context.CSSetShaderResources(0, Some(&[view]));
            let uavs = [Some(self.out_uav.clone())];
            context.CSSetUnorderedAccessViews(0, 1, Some(uavs.as_ptr()), None);
            context.CSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            context.Dispatch(self.width.div_ceil(16), self.height.div_ceil(16), 1);

            let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            context.CSSetShaderResources(0, Some(&[None]));
            context.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
            &self.out_tex
        }
    }
}

pub struct GpuHdrToneMapper {
    width: u32,
    height: u32,
    cs: ID3D11ComputeShader,
    out_tex: ID3D11Texture2D,
    out_uav: ID3D11UnorderedAccessView,
    cb: ID3D11Buffer,
}

impl GpuHdrToneMapper {
    pub fn new(device: &ID3D11Device, width: u32, height: u32) -> Option<Self> {
        if width < 2 || height < 2 {
            return None;
        }
        unsafe {
            let mut blob: Option<ID3DBlob> = None;
            let entry = b"main\0";
            let target = b"cs_5_0\0";
            if D3DCompile(
                HDR_TONEMAP_HLSL.as_ptr() as *const _,
                HDR_TONEMAP_HLSL.len(),
                None,
                None,
                None,
                PCSTR(entry.as_ptr()),
                PCSTR(target.as_ptr()),
                1 << 11,
                0,
                &mut blob,
                None,
            )
            .is_err()
            {
                return None;
            }
            let blob = blob?;
            let bc = std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize());
            let mut cs: Option<ID3D11ComputeShader> = None;
            device.CreateComputeShader(bc, None, Some(&mut cs)).ok()?;
            let cs = cs?;

            let tex_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_UNORDERED_ACCESS.0
                    | D3D11_BIND_SHADER_RESOURCE.0
                    | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut out_tex: Option<ID3D11Texture2D> = None;
            device.CreateTexture2D(&tex_desc, None, Some(&mut out_tex)).ok()?;
            let out_tex = out_tex?;

            let mut out_uav: Option<ID3D11UnorderedAccessView> = None;
            device
                .CreateUnorderedAccessView(&out_tex, None, Some(&mut out_uav))
                .ok()?;
            let out_uav = out_uav?;

            #[repr(C)]
            struct Params {
                w: u32,
                h: u32,
                sdr_white_scale: f32,
                pad: f32,
            }
            let params = Params {
                w: width,
                h: height,
                sdr_white_scale: 1.0 / 2.5,
                pad: 0.0,
            };
            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Params>() as u32,
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let cb_data = D3D11_SUBRESOURCE_DATA {
                pSysMem: &params as *const _ as *const _,
                SysMemPitch: 0,
                SysMemSlicePitch: 0,
            };
            let mut cb: Option<ID3D11Buffer> = None;
            device
                .CreateBuffer(&cb_desc, Some(&cb_data), Some(&mut cb))
                .ok()?;
            let cb = cb?;

            Some(Self {
                width,
                height,
                cs,
                out_tex,
                out_uav,
                cb,
            })
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn apply<'a>(
        &'a self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &'a ID3D11Texture2D,
    ) -> &'a ID3D11Texture2D {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut desc);
            if desc.Format != DXGI_FORMAT_R16G16B16A16_FLOAT {
                return src;
            }
            let mut view: Option<ID3D11ShaderResourceView> = None;
            if device
                .CreateShaderResourceView(src, None, Some(&mut view))
                .is_err()
            {
                return src;
            }
            let Some(srv) = view else {
                return src;
            };

            context.CSSetShader(&self.cs, None);
            let srvs = [Some(srv)];
            let uavs = [Some(self.out_uav.clone())];
            let cbs = [Some(self.cb.clone())];
            context.CSSetShaderResources(0, Some(&srvs));
            context.CSSetUnorderedAccessViews(0, 1, Some(uavs.as_ptr()), None);
            context.CSSetConstantBuffers(0, Some(&cbs));
            context.Dispatch(self.width.div_ceil(16), self.height.div_ceil(16), 1);

            let null_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
            let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            context.CSSetShaderResources(0, Some(&null_srv));
            context.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
            &self.out_tex
        }
    }
}
