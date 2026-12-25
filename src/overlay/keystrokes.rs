use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11UnorderedAccessView, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS,
    D3D11_BOX, D3D11_BUFFER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_IMMUTABLE,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R8G8_UNORM,
    DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, DrawTextW, GdiFlush, SelectObject, SetBkMode, SetTextColor,
    ANTIALIASED_QUALITY, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HGDIOBJ, TRANSPARENT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, MapVirtualKeyW, MAPVK_VSC_TO_VK};

use super::win32_toast::{compute_toast_rect, RaiiDib};
use crate::config::KeystrokeConfig;
use crate::enhance::compile_shader;
use crate::game_detector::is_window_foreground;
use crate::nv12::{plane_view, VideoFramePainter};
use crate::win_ffi::to_wide_null;

type Point = (f32, f32);

struct Key {
    label: &'static str,
    vk: u32,
    shape: [Point; 4],
}

const SLANT: f32 = 0.2;

const fn key(label: &'static str, vk: u32, col: f32, row: f32, w: f32) -> Key {
    let shape = [(col + SLANT, row), (col + w + SLANT, row), (col + w, row + 1.0), (col, row + 1.0)];
    Key { label, vk, shape }
}

const fn on_mouse(corners: [Point; 4]) -> [Point; 4] {
    let mut shape = corners;
    let mut i = 0;
    while i < 4 {
        shape[i] = (corners[i].0 + 6.9, corners[i].1 + 0.5);
        i += 1;
    }
    shape
}

const fn button(vk: u32, corners: [Point; 4]) -> Key {
    Key { label: "", vk, shape: on_mouse(corners) }
}

const GRAVE: u32 = 0xC0;
const GRAVE_SCAN: u16 = 0x29;
const MOUSE_BUTTONS: usize = 5;

static KEYS: [Key; 31] = [
    key("~", GRAVE, 0.0, 0.0, 1.0),
    key("1", 0x31, 1.0, 0.0, 1.0),
    key("2", 0x32, 2.0, 0.0, 1.0),
    key("3", 0x33, 3.0, 0.0, 1.0),
    key("4", 0x34, 4.0, 0.0, 1.0),
    key("5", 0x35, 5.0, 0.0, 1.0),
    key("TAB", 0x09, 0.0, 1.0, 1.0),
    key("Q", 0x51, 1.0, 1.0, 1.0),
    key("W", 0x57, 2.0, 1.0, 1.0),
    key("E", 0x45, 3.0, 1.0, 1.0),
    key("R", 0x52, 4.0, 1.0, 1.0),
    key("T", 0x54, 5.0, 1.0, 1.0),
    key("A", 0x41, 1.0, 2.0, 1.0),
    key("S", 0x53, 2.0, 2.0, 1.0),
    key("D", 0x44, 3.0, 2.0, 1.0),
    key("F", 0x46, 4.0, 2.0, 1.0),
    key("G", 0x47, 5.0, 2.0, 1.0),
    key("SHIFT", 0x10, 0.0, 3.0, 1.0),
    key("Z", 0x5A, 1.0, 3.0, 1.0),
    key("X", 0x58, 2.0, 3.0, 1.0),
    key("C", 0x43, 3.0, 3.0, 1.0),
    key("V", 0x56, 4.0, 3.0, 1.0),
    key("B", 0x42, 5.0, 3.0, 1.0),
    key("CTRL", 0x11, 0.0, 4.0, 1.0),
    key("ALT", 0x12, 2.0, 4.0, 1.0),
    key("", 0x20, 3.0, 4.0, 3.0),
    button(0x01, [(0.35, 0.0), (1.4, 0.0), (1.4, 1.7), (0.0, 1.7)]),
    button(0x02, [(1.4, 0.0), (2.45, 0.0), (2.8, 1.7), (1.4, 1.7)]),
    button(0x04, [(1.15, 0.62), (1.65, 0.62), (1.65, 1.66), (1.15, 1.66)]),
    button(0x06, [(0.0, 1.92), (0.44, 1.92), (0.55, 2.6), (0.11, 2.6)]),
    button(0x05, [(0.12, 2.6), (0.55, 2.6), (0.66, 3.28), (0.23, 3.28)]),
];
const MOUSE_BODY: [Point; 4] = on_mouse([(0.0, 1.7), (2.8, 1.7), (2.4, 4.0), (0.4, 4.0)]);
const UNITS: (f32, f32) = (9.7, 5.0);
const KEYBOARD_ONLY: f32 = 6.2;
const KEY_PX: f32 = 44.0;

fn shown_keys(mouse: bool) -> &'static [Key] {
    if mouse { &KEYS } else { &KEYS[..KEYS.len() - MOUSE_BUTTONS] }
}

static HELD: AtomicU32 = AtomicU32::new(0);
static WATCHED: AtomicIsize = AtomicIsize::new(0);
const DESKTOP: isize = -1;

fn bit_of(vk: u32) -> u32 {
    KEYS.iter().position(|k| k.vk == vk).map_or(0, |i| 1 << i)
}

pub fn note_key(vk: u32, scan: u16, down: bool) {
    if in_front(WATCHED.load(Ordering::Acquire)) {
        set_held(by_place(vk, scan), down);
    }
}

fn by_place(vk: u32, scan: u16) -> u32 {
    match (vk, scan) {
        (_, GRAVE_SCAN) => GRAVE,
        (GRAVE, _) => 0,
        _ => vk,
    }
}

fn in_front(source: isize) -> bool {
    source == DESKTOP || is_window_foreground(source)
}

fn is_down(vk: u32) -> bool {
    unsafe {
        let vk = if vk == GRAVE { MapVirtualKeyW(GRAVE_SCAN as u32, MAPVK_VSC_TO_VK) } else { vk };
        GetAsyncKeyState(vk as i32) < 0
    }
}

fn still_held(held: u32, is_down: impl Fn(u32) -> bool) -> u32 {
    let lifted = |k: &&Key| held & bit_of(k.vk) != 0 && !is_down(k.vk);
    KEYS.iter().filter(lifted).fold(held, |held, k| held & !bit_of(k.vk))
}

fn set_held(vk: u32, down: bool) {
    let bit = bit_of(vk);
    if down {
        HELD.fetch_or(bit, Ordering::AcqRel);
    } else {
        HELD.fetch_and(!bit, Ordering::AcqRel);
    }
}

pub fn watch(game: Option<isize>, config: KeystrokeConfig) -> Option<u32> {
    let source = game.or(config.desktop.then_some(DESKTOP));
    let Some(source) = source.filter(|s| in_front(*s)) else {
        stop();
        return None;
    };
    if WATCHED.swap(source, Ordering::AcqRel) != source {
        HELD.store(0, Ordering::Release);
    }
    let mut held = HELD.load(Ordering::Acquire);
    if source == DESKTOP && held != 0 {
        let lifted = held & !still_held(held, is_down);
        held = HELD.fetch_and(!lifted, Ordering::AcqRel) & !lifted;
    }
    if config.mouse {
        for button in KEYS[KEYS.len() - MOUSE_BUTTONS..].iter().filter(|k| is_down(k.vk)) {
            held |= bit_of(button.vk);
        }
    }
    Some(held)
}

pub fn stop() {
    if WATCHED.load(Ordering::Acquire) != 0 {
        WATCHED.store(0, Ordering::Release);
        HELD.store(0, Ordering::Release);
    }
}

const BLEND_HLSL: &str = r#"
Texture2D<float4> Frame : register(t0);
Texture2D<float4> Keys : register(t1);
RWTexture2D<unorm float4> Result : register(u0);

cbuffer Place : register(b0)
{
    uint2 Corner;
    uint2 Size;
};

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= Size)) return;
    uint2 at = Corner + id.xy;
    float4 key = Keys.Load(int3(id.xy, 0));
    Result[at] = float4(lerp(Frame.Load(int3(at, 0)).rgb, key.rgb, key.a), 1.0f);
}
"#;

struct Picture {
    corner: [u32; 2],
    size: (u32, u32),
    owner: Vec<u8>,
    up: Vec<u8>,
    down: Vec<u8>,
}

impl Picture {
    fn new(config: KeystrokeConfig, frame: (u32, u32)) -> Option<Self> {
        let scale = frame.1.min(frame.0) as f32 / 1080.0;
        let margin = (config.margin.min(200) as f32 * scale) as i32 & !1;
        let units = (if config.mouse { UNITS.0 } else { KEYBOARD_ONLY }, UNITS.1);
        let room = |side: u32| side as f32 - 2.0 * margin as f32 - 2.0;
        let unit = (KEY_PX * config.scale.clamp(50, 200) as f32 / 100.0 * scale)
            .min(room(frame.0) / units.0)
            .min(room(frame.1) / units.1);
        let unit = if unit < 16.0 { unit } else { unit.floor() };
        if unit < 3.0 {
            return None;
        }
        let even = |v: f32| (v.ceil() as u32 + 1) & !1;
        let size = (even(units.0 * unit), even(units.1 * unit));
        let bounds = RECT { left: 0, top: 0, right: frame.0 as i32, bottom: frame.1 as i32 };
        let spot = compute_toast_rect(bounds, size.0 as i32, size.1 as i32, margin, config.position);
        let corner = [spot.left as u32 & !1, spot.top as u32 & !1];
        let keys = shown_keys(config.mouse);
        let labels = draw_labels(keys, size, unit)?;
        let opacity = config.opacity.clamp(20, 100) as f32 / 100.0;
        let (up, down, owner) = draw_keys(keys, size, unit, &labels, opacity);
        Some(Self { corner, size, owner, up, down })
    }
}

pub fn preview(config: KeystrokeConfig, frame: (u32, u32)) -> Option<Vec<u8>> {
    const FINE: u32 = 4;
    let picture = Picture::new(config, (frame.0 * FINE, frame.1 * FINE))?;
    let pressed = bit_of(0x57) | bit_of(0x01);
    let mut sums = vec![[0_u32; 2]; (frame.0 * frame.1) as usize];
    for (i, owner) in picture.owner.iter().enumerate() {
        let x = picture.corner[0] + i as u32 % picture.size.0;
        let y = picture.corner[1] + i as u32 / picture.size.0;
        let down = *owner != NOBODY && pressed & (1 << owner) != 0;
        let from = if down { &picture.down } else { &picture.up };
        let (shade, alpha) = (from[i * 4] as u32, from[i * 4 + 3] as u32);
        let sum = &mut sums[(y / FINE * frame.0 + x / FINE) as usize];
        sum[0] += shade * alpha / 255;
        sum[1] += alpha;
    }
    let mean = |sum: u32| (sum / (FINE * FINE)) as u8;
    Some(sums.iter().flat_map(|s| [mean(s[0]), mean(s[0]), mean(s[0]), mean(s[1])]).collect())
}

pub struct KeystrokePainter {
    config: KeystrokeConfig,
    frame: (u32, u32),
    held: u32,
    picture: Picture,
    shown: Vec<u8>,
    keys: ID3D11Texture2D,
    keys_view: ID3D11ShaderResourceView,
    under: Option<Under>,
    drawn: Option<u32>,
    blend: Option<Blend>,
}

struct Under {
    video: ID3D11Texture2D,
    planes: [ID3D11ShaderResourceView; 2],
}

impl Under {
    fn new(device: &ID3D11Device, size: (u32, u32)) -> Option<Self> {
        let video = texture(device, size, DXGI_FORMAT_NV12, READABLE, None)?;
        let plane = |format| plane_view(device, &video, format);
        let planes = [plane(DXGI_FORMAT_R8_UNORM)?, plane(DXGI_FORMAT_R8G8_UNORM)?];
        Some(Self { video, planes })
    }
}

struct Blend {
    shader: ID3D11ComputeShader,
    place: ID3D11Buffer,
    result: ID3D11Texture2D,
    result_view: ID3D11UnorderedAccessView,
}

fn texture(
    device: &ID3D11Device,
    size: (u32, u32),
    format: DXGI_FORMAT,
    bind: u32,
    pixels: Option<&[u8]>,
) -> Option<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let data = pixels.map(|p| D3D11_SUBRESOURCE_DATA {
        pSysMem: p.as_ptr().cast(),
        SysMemPitch: size.0 * 4,
        SysMemSlicePitch: 0,
    });
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe {
        device.CreateTexture2D(&desc, data.as_ref().map(|d| d as *const _), Some(&mut texture))
    }
    .ok()?;
    texture
}

const READABLE: u32 = D3D11_BIND_SHADER_RESOURCE.0 as u32;

impl Blend {
    fn new(device: &ID3D11Device, picture: &Picture, frame: (u32, u32)) -> Option<Self> {
        let bind = READABLE | D3D11_BIND_UNORDERED_ACCESS.0 as u32;
        let result = texture(device, frame, DXGI_FORMAT_B8G8R8A8_UNORM, bind, None)?;
        let (mut result_view, mut place) = (None, None);
        let numbers = [picture.corner[0], picture.corner[1], picture.size.0, picture.size.1];
        let place_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(&numbers) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let place_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: numbers.as_ptr().cast(),
            ..Default::default()
        };
        unsafe {
            device.CreateUnorderedAccessView(&result, None, Some(&mut result_view)).ok()?;
            device.CreateBuffer(&place_desc, Some(&place_data), Some(&mut place)).ok()?;
        }
        Some(Self {
            shader: compile_shader(device, BLEND_HLSL)?,
            place: place?,
            result,
            result_view: result_view?,
        })
    }
}

impl KeystrokePainter {
    pub fn new(device: &ID3D11Device, config: KeystrokeConfig, frame: (u32, u32)) -> Option<Self> {
        let picture = Picture::new(config, frame)?;
        let format = DXGI_FORMAT_B8G8R8A8_UNORM;
        let keys = texture(device, picture.size, format, READABLE, Some(&picture.up))?;
        let mut keys_view = None;
        unsafe { device.CreateShaderResourceView(&keys, None, Some(&mut keys_view)) }.ok()?;
        Some(Self {
            config,
            frame,
            held: 0,
            shown: picture.up.clone(),
            picture,
            keys,
            keys_view: keys_view?,
            under: None,
            drawn: None,
            blend: None,
        })
    }

    pub fn fits(&self, config: KeystrokeConfig, frame: (u32, u32)) -> bool {
        self.config == config && self.frame == frame
    }

    fn show(&mut self, context: &ID3D11DeviceContext, held: u32) {
        let changed = self.held ^ held;
        if changed == 0 {
            return;
        }
        self.held = held;
        for (i, owner) in self.picture.owner.iter().enumerate() {
            if *owner == NOBODY || changed & (1 << owner) == 0 {
                continue;
            }
            let from = if held & (1 << owner) != 0 { &self.picture.down } else { &self.picture.up };
            let pixel = i * 4..i * 4 + 4;
            self.shown[pixel.clone()].copy_from_slice(&from[pixel]);
        }
        let row = self.picture.size.0 * 4;
        unsafe {
            context.UpdateSubresource(&self.keys, 0, None, self.shown.as_ptr().cast(), row, 0);
        }
    }

    fn area(&self) -> D3D11_BOX {
        let ([left, top], (width, height)) = (self.picture.corner, self.picture.size);
        D3D11_BOX { left, top, front: 0, right: left + width, bottom: top + height, back: 1 }
    }

    pub fn draw_on_video(
        &mut self,
        painter: &mut VideoFramePainter,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        video: &ID3D11Texture2D,
        held: u32,
    ) -> bool {
        if self.under.is_none() {
            self.under = Under::new(device, self.picture.size);
        }
        let Some(under) = &self.under else {
            return false;
        };
        unsafe {
            context.CopySubresourceRegion(&under.video, 0, 0, 0, 0, video, 0, Some(&self.area()));
        }
        self.paint(painter, context, video, held)
    }

    pub fn changed(&self, held: Option<u32>) -> bool {
        self.drawn.is_some() && self.drawn != held
    }

    pub fn redraw_on_video(
        &mut self,
        painter: &mut VideoFramePainter,
        context: &ID3D11DeviceContext,
        video: &ID3D11Texture2D,
        held: Option<u32>,
    ) {
        let (true, Some(under)) = (self.changed(held), &self.under) else {
            return;
        };
        let [left, top] = self.picture.corner;
        unsafe { context.CopySubresourceRegion(video, 0, left, top, 0, &under.video, 0, None) };
        match held {
            Some(held) => _ = self.paint(painter, context, video, held),
            None => self.drawn = None,
        }
    }

    pub fn new_picture(&mut self) {
        self.drawn = None;
    }

    fn paint(
        &mut self,
        painter: &mut VideoFramePainter,
        context: &ID3D11DeviceContext,
        video: &ID3D11Texture2D,
        held: u32,
    ) -> bool {
        self.show(context, held);
        let Some(under) = &self.under else {
            return false;
        };
        let corner = self.picture.corner.into();
        let done =
            painter.draw_keys(&self.keys_view, &under.planes, video, corner, self.picture.size);
        self.drawn = done.then_some(held);
        done
    }

    pub fn draw(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        held: u32,
    ) -> Option<ID3D11Texture2D> {
        self.show(context, held);
        if self.blend.is_none() {
            self.blend = Blend::new(device, &self.picture, self.frame);
        }
        let blend = self.blend.as_ref()?;
        unsafe {
            let mut frame_view = None;
            device.CreateShaderResourceView(src, None, Some(&mut frame_view)).ok()?;
            context.CopyResource(&blend.result, src);
            context.CSSetShader(&blend.shader, None);
            context.CSSetShaderResources(0, Some(&[frame_view, Some(self.keys_view.clone())]));
            let results = [Some(blend.result_view.clone())];
            context.CSSetUnorderedAccessViews(0, 1, Some(results.as_ptr()), None);
            context.CSSetConstantBuffers(0, Some(&[Some(blend.place.clone())]));
            context.Dispatch(self.picture.size.0.div_ceil(8), self.picture.size.1.div_ceil(8), 1);

            let none: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            context.CSSetShaderResources(0, Some(&[None, None]));
            context.CSSetUnorderedAccessViews(0, 1, Some(none.as_ptr()), None);
        }
        Some(blend.result.clone())
    }
}

fn draw_labels(keys: &[Key], size: (u32, u32), unit: f32) -> Option<Vec<u8>> {
    let (dib, bits) = RaiiDib::new(size.0 as i32, size.1 as i32)?;
    let face = to_wide_null("Segoe UI");
    unsafe {
        let font = |height: f32| {
            CreateFontW(
                -(height.round() as i32),
                0,
                0,
                0,
                600,
                1,
                0,
                0,
                0,
                0,
                0,
                ANTIALIASED_QUALITY.0 as u32,
                0,
                PCWSTR(face.as_ptr()),
            )
        };
        let fonts = [font(unit * 0.5), font(unit * 0.26)];
        let _ = SetBkMode(dib.dc, TRANSPARENT);
        let _ = SetTextColor(dib.dc, COLORREF(0x00FF_FFFF));
        for k in keys.iter().filter(|k| !k.label.is_empty()) {
            let old = SelectObject(dib.dc, HGDIOBJ(fonts[usize::from(k.label.len() > 1)].0));
            let mut text = to_wide_null(k.label);
            let len = text.len() - 1;
            let px = |v: f32| (v * unit).round() as i32;
            let [_, (right, top), (_, bottom), (left, _)] = k.shape;
            let mut rect = RECT { left: px(left), top: px(top), right: px(right), bottom: px(bottom) };
            let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
            let _ = DrawTextW(dib.dc, &mut text[..len], &mut rect, format);
            let _ = SelectObject(dib.dc, old);
        }
        let _ = GdiFlush();
        for font in fonts {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
        let pixels = std::slice::from_raw_parts(bits, (size.0 * size.1 * 4) as usize);
        Some(pixels.iter().skip(1).step_by(4).copied().collect())
    }
}

const NOBODY: u8 = u8::MAX;

fn inset(shape: &[Point; 4], by: f32) -> [Point; 4] {
    let line = |i: usize| {
        let (a, b) = (shape[i % 4], shape[(i + 1) % 4]);
        let (x, y) = (b.0 - a.0, b.1 - a.1);
        let length = x.hypot(y);
        let (nx, ny) = (-y / length, x / length);
        (nx, ny, nx * a.0 + ny * a.1 + by)
    };
    std::array::from_fn(|i| {
        let ((ax, ay, a), (bx, by, b)) = (line(i + 3), line(i));
        let det = ax * by - ay * bx;
        ((a * by - ay * b) / det, (ax * b - a * bx) / det)
    })
}

fn distance_to(shape: &[Point; 4], p: Point) -> f32 {
    let mut nearest = f32::MAX;
    let mut inside = true;
    for i in 0..4 {
        let (a, b) = (shape[i], shape[(i + 1) % 4]);
        let (ex, ey, wx, wy) = (b.0 - a.0, b.1 - a.1, p.0 - a.0, p.1 - a.1);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        nearest = nearest.min((wx - ex * t).hypot(wy - ey * t));
        inside &= ex * wy - ey * wx >= 0.0;
    }
    if inside { -nearest } else { nearest }
}

fn draw_keys(
    keys: &[Key],
    size: (u32, u32),
    unit: f32,
    labels: &[u8],
    opacity: f32,
) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let count = (size.0 * size.1) as usize;
    let (mut up, mut down) = (vec![0_u8; count * 4], vec![0_u8; count * 4]);
    let mut owner = vec![NOBODY; count];
    let gap = (unit * 0.045).max(1.0);
    let stroke = (unit * 0.045).max(1.0);
    let rounded = |shape: &[Point; 4], round: f32| {
        let pixels = shape.map(|(x, y)| (x * unit, y * unit));
        (inset(&pixels, gap + round), round)
    };
    let hole = |vk: u32, round: f32| {
        let of = keys.iter().find(|k| k.vk == vk);
        of.map(|k| rounded(&k.shape, unit * round))
    };
    let wheel = [hole(0x04, 0.18), None];
    let sides = [hole(0x05, 0.06), hole(0x06, 0.06)];
    let body = (keys.len() == KEYS.len()).then_some(&MOUSE_BODY);
    for (index, shape) in keys.iter().map(|k| &k.shape).chain(body).enumerate() {
        let vk = keys.get(index).map(|k| k.vk);
        let key = vk.map(|_| index as u8);
        let (round, holes) = match vk {
            Some(0x01 | 0x02) => (0.12, wheel),
            Some(0x04) => (0.18, [None; 2]),
            Some(0x05 | 0x06) => (0.06, [None; 2]),
            None => (0.12, sides),
            _ => (0.12, [None; 2]),
        };
        let body = rounded(shape, unit * round);
        let reach = |pick: fn(&Point) -> f32, limit: u32| {
            let ends = shape.iter().map(|p| pick(p) * unit);
            let low = ends.clone().fold(f32::MAX, f32::min).floor().max(0.0) as u32;
            low..(ends.fold(0.0, f32::max).ceil() as u32).min(limit)
        };
        for y in reach(|p| p.1, size.1) {
            for x in reach(|p| p.0, size.0) {
                let at = (x as f32 + 0.5, y as f32 + 0.5);
                let mut distance = distance_to(&body.0, at) - body.1;
                for (hole, round) in holes.iter().flatten() {
                    distance = distance.max(gap * 1.5 - (distance_to(hole, at) - round));
                }
                let outer = (0.5 - distance).clamp(0.0, 1.0);
                if outer <= 0.0 {
                    continue;
                }
                let inner = (0.5 - distance - stroke).clamp(0.0, 1.0);
                let i = (y * size.0 + x) as usize;
                let label = labels[i] as f32 / 255.0 * inner;
                if let Some(key) = key {
                    owner[i] = key;
                }
                for (out, fill, fill_alpha, ink) in
                    [(&mut up, 8.0, 0.62, 245.0), (&mut down, 245.0, 0.96, 12.0)]
                {
                    let (line, back) = ((outer - inner) * 0.95, inner * fill_alpha);
                    let alpha = line + back;
                    let shade = (245.0 * line + fill * back) / alpha.max(0.001);
                    let shade = shade + (ink - shade) * label;
                    let alpha = alpha + (1.0 - alpha) * label;
                    let grey = shade.round() as u8;
                    let clear = (alpha * opacity * 255.0).round() as u8;
                    out[i * 4..i * 4 + 4].copy_from_slice(&[grey, grey, grey, clear]);
                }
            }
        }
    }
    (up, down, owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_fixed_keys_are_ever_noted_and_only_for_a_watched_game() {
        stop();
        note_key(0x57, 0x11, true);
        assert_eq!(HELD.load(Ordering::Acquire), 0);
        for vk in 0..256 {
            set_held(vk, true);
        }
        assert_eq!(HELD.load(Ordering::Acquire).count_ones(), 31);
        for vk in 0..256 {
            set_held(vk, false);
        }
        for vk in [0x36, 0x48, 0x59, 0x0D, 0x08, 0x14] {
            assert_eq!(bit_of(vk), 0);
        }
        assert_eq!([by_place(0xDC, 0x29), by_place(0xC0, 0x27), by_place(0x57, 0x11)], [GRAVE, 0, 0x57]);
        set_held(0x57, true);
        assert_eq!(HELD.load(Ordering::Acquire), bit_of(0x57));
        WATCHED.store(1, Ordering::Release);
        assert_eq!(watch(Some(1), KeystrokeConfig::default()), None);
        assert_eq!((WATCHED.load(Ordering::Acquire), HELD.load(Ordering::Acquire)), (0, 0));

        let keyboard = KeystrokeConfig { mouse: false, ..KeystrokeConfig::default() };
        assert_eq!(watch(None, keyboard), None);
        note_key(0x57, 0x11, true);
        assert_eq!(HELD.load(Ordering::Acquire), 0);
        let everywhere = KeystrokeConfig { desktop: true, ..keyboard };
        assert_eq!(watch(Some(1), everywhere), None);
        assert_eq!(watch(None, everywhere), Some(0));
        note_key(0x57, 0x11, true);
        assert_eq!(HELD.load(Ordering::Acquire), bit_of(0x57));
        let both = bit_of(0x57) | bit_of(0x10);
        assert_eq!(still_held(both, |vk| vk == 0x10), bit_of(0x10));
        assert_eq!(watch(None, keyboard), None);
        assert_eq!((WATCHED.load(Ordering::Acquire), HELD.load(Ordering::Acquire)), (0, 0));
    }
}
