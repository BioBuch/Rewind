use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11UnorderedAccessView, D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_TEX2D_SRV,
    D3D11_UAV_DIMENSION_TEXTURE2D, D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8_UNORM,
};

use crate::config::ColorAdjust;
use crate::enhance::compile_shader;

const SHARED_HLSL: &str = r#"
Texture2D<float4> Picture : register(t0);
Texture2D<float> LumaUnder : register(t1);
Texture2D<float2> ChromaUnder : register(t2);
RWTexture2D<unorm float> Luma : register(u0);
RWTexture2D<unorm float2> Chroma : register(u1);

cbuffer Look : register(b0)
{
    float4 Rows[3];
    int2 From;
    int2 To;
    uint2 Blocks;
    float Black;
    float LumaSpan;
    float ChromaSpan;
    float Strength;
    float2 Unused;
};

static const float3 WEIGHTS = float3(0.2126f, 0.7152f, 0.0722f);
static const float MIDDLE = 128.0f / 255.0f;
static const int2 SPOTS[4] = { int2(0, 0), int2(0, 1), int2(1, 0), int2(1, 1) };
"#;

const PLAIN_HLSL: &str = r#"
float3 look(int2 at)
{
    return Picture.Load(int3(at, 0)).rgb;
}
"#;

const SHARP_HLSL: &str = r#"
static const int2 AROUND[4] = { int2(0, -1), int2(0, 1), int2(-1, 0), int2(1, 0) };

float3 look(int2 at)
{
    int2 last = From + int2(Blocks) * 2 - 1;
    float3 here = Picture.Load(int3(at, 0)).rgb;
    float low = dot(here, WEIGHTS);
    float high = low;
    float3 near = 0.0f;
    for (uint i = 0; i < 4; i++)
    {
        float3 c = Picture.Load(int3(clamp(at + AROUND[i], From, last), 0)).rgb;
        float y = dot(c, WEIGHTS);
        low = min(low, y);
        high = max(high, y);
        near += c;
    }
    float room = sqrt(saturate(min(low, 1.0f - high) / max(high, 1e-5f)));
    float weight = -room / lerp(8.0f, 5.0f, saturate(Strength));
    return saturate((here + near * weight) / (1.0f + 4.0f * weight));
}
"#;

const FRAME_HLSL: &str = r#"
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= Blocks)) return;
    int2 block = int2(id.xy) * 2;
    float3 rgb[4];
    for (uint i = 0; i < 4; i++)
    {
        float4 c = float4(look(From + block + SPOTS[i]), 1.0f);
        rgb[i] = saturate(float3(dot(Rows[0], c), dot(Rows[1], c), dot(Rows[2], c)));
        Luma[To + block + SPOTS[i]] = Black + LumaSpan * dot(rgb[i], WEIGHTS);
    }
    float4 mixed = 0.0f;
    for (uint n = 0; n < 4; n++)
    {
        float weight = max(rgb[n].r, max(rgb[n].g, rgb[n].b)) + 0.25f;
        mixed += float4(rgb[n] * weight, weight);
    }
    float3 average = mixed.rgb / mixed.w;
    float y = dot(average, WEIGHTS);
    float2 color = float2((average.b - y) / 1.8556f, (average.r - y) / 1.5748f);
    Chroma[To / 2 + int2(id.xy)] = MIDDLE + ChromaSpan * color;
}
"#;

const KEYS_HLSL: &str = r#"
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= Blocks)) return;
    int2 block = int2(id.xy) * 2;
    float cover[4];
    float4 color = 0.0f;
    for (uint i = 0; i < 4; i++)
    {
        int2 at = block + SPOTS[i];
        float4 key = Picture.Load(int3(at, 0));
        cover[i] = key.a;
        if (i < 2) color += float4(key.rgb * key.a, key.a);
        Luma[To + at] = lerp(LumaUnder.Load(int3(at, 0)), Black + LumaSpan * dot(key.rgb, WEIGHTS), key.a);
    }
    float left = (cover[0] + cover[1]) / 2.0f;
    float3 rgb = color.rgb / max(color.a, 1e-5f);
    float y = dot(rgb, WEIGHTS);
    float2 tint = MIDDLE + ChromaSpan * float2((rgb.b - y) / 1.8556f, (rgb.r - y) / 1.5748f);
    Chroma[To / 2 + int2(id.xy)] = lerp(ChromaUnder.Load(int3(id.xy, 0)), tint, left);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Look {
    rows: [[f32; 4]; 3],
    from: [u32; 2],
    to: [u32; 2],
    blocks: [u32; 2],
    black: f32,
    luma_span: f32,
    chroma_span: f32,
    strength: f32,
    unused: [f32; 2],
}

#[derive(Clone, Copy)]
pub struct Area {
    pub from: (u32, u32),
    pub to: (u32, u32),
    pub size: (u32, u32),
}

struct Pass {
    shader: ID3D11ComputeShader,
    look: ID3D11Buffer,
    sent: Option<Look>,
}

impl Pass {
    fn new(device: &ID3D11Device, hlsl: &str) -> Option<Self> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<Look>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut look = None;
        unsafe { device.CreateBuffer(&desc, None, Some(&mut look)) }.ok()?;
        let shader = compile_shader(device, &format!("{SHARED_HLSL}{hlsl}"))?;
        Some(Self { shader, look: look?, sent: None })
    }
}

pub fn plane_view(
    device: &ID3D11Device,
    video: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Option<ID3D11ShaderResourceView> {
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 },
        },
    };
    let mut view = None;
    unsafe { device.CreateShaderResourceView(video, Some(&desc), Some(&mut view)) }.ok()?;
    view
}

type Planes = [Option<ID3D11UnorderedAccessView>; 2];

#[derive(Clone, Copy)]
enum Kind {
    Plain,
    Sharp(f32),
    Keys,
}

pub struct VideoFramePainter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    full_range: bool,
    plain: Pass,
    sharp: Option<Pass>,
    keys: Pass,
    planes: Vec<(isize, Planes)>,
}

impl VideoFramePainter {
    pub fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        full_range: bool,
    ) -> Option<Self> {
        Some(Self {
            device: device.clone(),
            context: context.clone(),
            full_range,
            plain: Pass::new(device, &format!("{PLAIN_HLSL}{FRAME_HLSL}"))?,
            sharp: None,
            keys: Pass::new(device, KEYS_HLSL)?,
            planes: Vec::new(),
        })
    }

    fn planes_of(&mut self, video: &ID3D11Texture2D) -> Option<Planes> {
        let id = video.as_raw() as isize;
        if let Some((_, planes)) = self.planes.iter().find(|(known, _)| *known == id) {
            return Some(planes.clone());
        }
        let plane = |format: DXGI_FORMAT| {
            let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let mut view = None;
            unsafe { self.device.CreateUnorderedAccessView(video, Some(&desc), Some(&mut view)) }.ok()?;
            view
        };
        let planes = [Some(plane(DXGI_FORMAT_R8_UNORM)?), Some(plane(DXGI_FORMAT_R8G8_UNORM)?)];
        self.planes.push((id, planes.clone()));
        Some(planes)
    }

    pub fn draw_frame(
        &mut self,
        source: &ID3D11Texture2D,
        video: &ID3D11Texture2D,
        area: Area,
        whole: bool,
        (colors, strength): (ColorAdjust, f32),
    ) -> bool {
        if strength > 0.0 && self.sharp.is_none() {
            self.sharp = Pass::new(&self.device, &format!("{SHARP_HLSL}{FRAME_HLSL}"));
        }
        let mut view = None;
        let made = unsafe { self.device.CreateShaderResourceView(source, None, Some(&mut view)) };
        let (Ok(()), Some(planes)) = (made, self.planes_of(video)) else {
            return false;
        };
        if let (false, [Some(luma), Some(chroma)]) = (whole, &planes) {
            let black = if self.full_range { 0.0 } else { 16.0 / 255.0 };
            unsafe {
                self.context.ClearUnorderedAccessViewFloat(luma, &[black; 4]);
                self.context.ClearUnorderedAccessViewFloat(chroma, &[128.0 / 255.0; 4]);
            }
        }
        let kind = if strength > 0.0 { Kind::Sharp(strength) } else { Kind::Plain };
        self.run(kind, &[view], &planes, area, colors.matrix());
        true
    }

    pub fn draw_keys(
        &mut self,
        keys: &ID3D11ShaderResourceView,
        under: &[ID3D11ShaderResourceView; 2],
        video: &ID3D11Texture2D,
        corner: (u32, u32),
        size: (u32, u32),
    ) -> bool {
        let Some(planes) = self.planes_of(video) else {
            return false;
        };
        let pictures = [keys, &under[0], &under[1]].map(|v| Some(v.clone()));
        let area = Area { from: (0, 0), to: corner, size };
        self.run(Kind::Keys, &pictures, &planes, area, [[0.0; 4]; 3]);
        true
    }

    fn run(
        &mut self,
        kind: Kind,
        pictures: &[Option<ID3D11ShaderResourceView>],
        planes: &Planes,
        area: Area,
        rows: [[f32; 4]; 3],
    ) {
        let (black, luma_span, chroma_span) = if self.full_range {
            (0.0, 1.0, 1.0)
        } else {
            (16.0 / 255.0, 219.0 / 255.0, 224.0 / 255.0)
        };
        let strength = if let Kind::Sharp(strength) = kind { strength } else { 0.0 };
        let blocks = [area.size.0 / 2, area.size.1 / 2];
        let look = Look {
            rows,
            from: area.from.into(),
            to: area.to.into(),
            blocks,
            black,
            luma_span,
            chroma_span,
            strength,
            unused: [0.0; 2],
        };
        let pass = match (kind, &mut self.sharp) {
            (Kind::Keys, _) => &mut self.keys,
            (Kind::Sharp(_), Some(sharp)) => sharp,
            _ => &mut self.plain,
        };
        let context = &self.context;
        unsafe {
            if pass.sent != Some(look) {
                context.UpdateSubresource(&pass.look, 0, None, (&raw const look).cast(), 0, 0);
                pass.sent = Some(look);
            }
            context.CSSetShader(&pass.shader, None);
            context.CSSetConstantBuffers(0, Some(&[Some(pass.look.clone())]));
            context.CSSetShaderResources(0, Some(pictures));
            context.CSSetUnorderedAccessViews(0, 2, Some(planes.as_ptr()), None);
            context.Dispatch(blocks[0].div_ceil(8), blocks[1].div_ceil(8), 1);

            let none: Planes = [None, None];
            context.CSSetUnorderedAccessViews(0, 2, Some(none.as_ptr()), None);
            context.CSSetShaderResources(0, Some(&[None, None, None]));
        }
    }
}
