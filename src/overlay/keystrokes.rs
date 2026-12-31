use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use image::imageops::{resize, FilterType};
use image::RgbaImage;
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

use super::controller::{poll_active_controller, ControllerKind, ControllerState};
use super::win32_toast::{compute_toast_rect, RaiiDib};
use crate::config::{ControllerLabelStyle, KeystrokeConfig, KeystrokeInputMode, OverlayPosition};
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

fn keys_units(mouse: bool) -> (f32, f32) {
    (if mouse { UNITS.0 } else { KEYBOARD_ONLY }, UNITS.1)
}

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

pub fn watch(game: Option<isize>, config: KeystrokeConfig) -> Option<Held> {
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
    Some(shown_input(held, config))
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadView {
    skin: u8,
    buttons: u16,
    sticks: [[i8; 2]; 2],
    triggers: [u8; 2],
}

const STICK_STEPS: f32 = 48.0;
const TRIGGER_STEPS: f32 = 64.0;
const LEFT_STICK: u8 = 6;
const RIGHT_STICK: u8 = 7;
const LEFT_TRIGGER: u8 = 14;
const RIGHT_TRIGGER: u8 = 15;

impl PadView {
    pub fn new(state: &ControllerState, labels: ControllerLabelStyle) -> Self {
        let steps = |v: f32| (v * STICK_STEPS).round() as i8;
        Self {
            skin: match labels {
                ControllerLabelStyle::Auto if state.kind == ControllerKind::Xbox => 0,
                ControllerLabelStyle::Auto => 1 + u8::from(state.is_ps4),
                ControllerLabelStyle::Xbox => 0,
                ControllerLabelStyle::Ps5 => 1,
                ControllerLabelStyle::Ps4 => 2,
                ControllerLabelStyle::Generic => 3,
            },
            buttons: state.buttons,
            sticks: [[steps(state.lx), steps(state.ly)], [steps(state.rx), steps(state.ry)]],
            triggers: [state.lt, state.rt].map(|v| (v * TRIGGER_STEPS).round() as u8),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Keys(u32),
    Pad(PadView),
}

impl Held {
    fn layer(self) -> usize {
        match self {
            Self::Keys(_) => 0,
            Self::Pad(pad) => 1 + usize::from(pad.skin),
        }
    }

    fn changed_from(self, old: Self) -> u32 {
        match (self, old) {
            (Self::Keys(new), Self::Keys(old)) => new ^ old,
            (Self::Pad(new), Self::Pad(old)) if new.skin == old.skin => {
                let moved = |now: bool, part: u8| u32::from(now) << part;
                (new.buttons ^ old.buttons) as u32
                    | moved(new.sticks[0] != old.sticks[0], LEFT_STICK)
                    | moved(new.sticks[1] != old.sticks[1], RIGHT_STICK)
                    | moved(new.triggers[0] != old.triggers[0], LEFT_TRIGGER)
                    | moved(new.triggers[1] != old.triggers[1], RIGHT_TRIGGER)
            }
            _ => u32::MAX,
        }
    }
}

struct AutoSwitch {
    on_pad: bool,
    keys_used: Option<Instant>,
}

static AUTO: Mutex<AutoSwitch> = Mutex::new(AutoSwitch { on_pad: false, keys_used: None });
const SETTLED: Duration = Duration::from_millis(400);

impl AutoSwitch {
    fn next(&mut self, keys: u32, pad: Option<&ControllerState>, now: Instant) -> bool {
        if keys != 0 {
            self.keys_used = Some(now);
        }
        let recent = |at: Option<Instant>| at.is_some_and(|at| now.saturating_duration_since(at) < SETTLED);
        let on_pad = match (recent(self.keys_used), recent(pad.and_then(|p| p.last_input))) {
            (true, false) => false,
            (false, true) => true,
            _ => self.on_pad,
        };
        self.on_pad = on_pad && pad.is_some();
        self.on_pad
    }
}

fn shown_input(keys: u32, config: KeystrokeConfig) -> Held {
    if config.input_mode == KeystrokeInputMode::KeyboardMouse {
        return Held::Keys(keys);
    }
    let pad = poll_active_controller();
    let mut auto = AUTO.lock().unwrap_or_else(|e| e.into_inner());
    if config.input_mode == KeystrokeInputMode::Auto && !auto.next(keys, pad.as_ref(), Instant::now()) {
        return Held::Keys(keys);
    }
    Held::Pad(PadView::new(&pad.unwrap_or_default(), config.controller_labels))
}

struct Picture {
    config: KeystrokeConfig,
    corner: [u32; 2],
    size: (u32, u32),
    unit: f32,
    layers: [Option<Layer>; 1 + SKIN_COUNT],
    held: Option<Held>,
    shown: Vec<u8>,
}

fn even(v: f32) -> u32 {
    (v.ceil() as u32 + 1) & !1
}

impl Picture {
    fn new(config: KeystrokeConfig, frame: (u32, u32)) -> Option<Self> {
        let scale = frame.1.min(frame.0) as f32 / 1080.0;
        let margin = (config.margin.min(200) as f32 * scale) as i32 & !1;
        let keys = keys_units(config.mouse);
        let units = match config.input_mode {
            KeystrokeInputMode::KeyboardMouse => keys,
            KeystrokeInputMode::Controller => PAD_UNITS,
            KeystrokeInputMode::Auto => (keys.0.max(PAD_UNITS.0), keys.1.max(PAD_UNITS.1)),
        };
        let room = |side: u32| side as f32 - 2.0 * margin as f32 - 2.0;
        let unit = (KEY_PX * config.scale.clamp(50, 200) as f32 / 100.0 * scale)
            .min(room(frame.0) / units.0)
            .min(room(frame.1) / units.1);
        let unit = if unit < 16.0 { unit } else { unit.floor() };
        if unit < 3.0 {
            return None;
        }
        let size = (even(units.0 * unit), even(units.1 * unit));
        let bounds = RECT { left: 0, top: 0, right: frame.0 as i32, bottom: frame.1 as i32 };
        let spot = compute_toast_rect(bounds, size.0 as i32, size.1 as i32, margin, config.position);
        let corner = [spot.left as u32 & !1, spot.top as u32 & !1];
        let shown = vec![0; (size.0 * size.1 * 4) as usize];
        Some(Self { config, corner, size, unit, layers: Default::default(), held: None, shown })
    }

    fn draw_layer(&self, held: Held) -> Option<Layer> {
        let units = match held {
            Held::Keys(_) => keys_units(self.config.mouse),
            Held::Pad(pad) => SKINS[usize::from(pad.skin)].units(),
        };
        let (right, bottom) = match self.config.position {
            OverlayPosition::TopLeft => (false, false),
            OverlayPosition::TopRight => (true, false),
            OverlayPosition::BottomLeft => (false, true),
            OverlayPosition::BottomRight => (true, true),
        };
        let spare = |anchored: bool, all: u32, used: f32| {
            if anchored { all.saturating_sub(even(used * self.unit)) } else { 0 }
        };
        let origin = (spare(right, self.size.0, units.0), spare(bottom, self.size.1, units.1));
        let mut layer = Layer::new(self.size, origin, self.unit, self.config.opacity);
        match held {
            Held::Keys(_) => draw_keys(&mut layer, shown_keys(self.config.mouse))?,
            Held::Pad(pad) => draw_pad(&mut layer, usize::from(pad.skin)),
        }
        Some(layer)
    }

    fn show(&mut self, held: Held) -> Option<Area> {
        if self.held == Some(held) {
            return None;
        }
        let index = held.layer();
        if self.layers[index].is_none() {
            self.layers[index] = self.draw_layer(held);
        }
        let layer = self.layers[index].as_ref()?;
        let changed = self.held.map_or(u32::MAX, |old| held.changed_from(old));
        self.held = Some(held);
        if changed == u32::MAX {
            self.shown.copy_from_slice(&layer.up);
            layer.paint(&mut self.shown, held, changed);
            return Some([0, 0, self.size.0, self.size.1]);
        }
        layer.paint(&mut self.shown, held, changed)
    }
}

fn preview_input(config: KeystrokeConfig) -> Held {
    if config.input_mode != KeystrokeInputMode::Controller {
        return Held::Keys(bit_of(0x57) | bit_of(0x01));
    }
    let buttons = ControllerState::SOUTH;
    let state = ControllerState { buttons, lx: 0.5, ly: 0.8, rt: 0.6, ..ControllerState::default() };
    Held::Pad(PadView::new(&state, config.controller_labels))
}

pub fn preview(config: KeystrokeConfig, frame: (u32, u32)) -> Option<Vec<u8>> {
    const FINE: u32 = 4;
    let mut picture = Picture::new(config, (frame.0 * FINE, frame.1 * FINE))?;
    picture.show(preview_input(config))?;
    let mut sums = vec![[0_u32; 4]; (frame.0 * frame.1) as usize];
    for (i, pixel) in picture.shown.as_chunks::<4>().0.iter().enumerate() {
        let x = picture.corner[0] + i as u32 % picture.size.0;
        let y = picture.corner[1] + i as u32 / picture.size.0;
        let alpha = pixel[3] as u32;
        let sum = &mut sums[(y / FINE * frame.0 + x / FINE) as usize];
        for (sum, shade) in sum.iter_mut().zip([pixel[2], pixel[1], pixel[0], 255]) {
            *sum += shade as u32 * alpha / 255;
        }
    }
    Some(sums.iter().flatten().map(|sum| (sum / (FINE * FINE)) as u8).collect())
}

pub struct KeystrokePainter {
    frame: (u32, u32),
    picture: Picture,
    keys: ID3D11Texture2D,
    keys_view: ID3D11ShaderResourceView,
    under: Option<Under>,
    drawn: Option<Held>,
    blend: Option<Blend>,
}

struct Under {
    video: ID3D11Texture2D,
    planes: [ID3D11ShaderResourceView; 2],
}

impl Under {
    fn new(device: &ID3D11Device, size: (u32, u32)) -> Option<Self> {
        let video = texture(device, size, DXGI_FORMAT_NV12, READABLE)?;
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
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }.ok()?;
    texture
}

const READABLE: u32 = D3D11_BIND_SHADER_RESOURCE.0 as u32;

impl Blend {
    fn new(device: &ID3D11Device, picture: &Picture, frame: (u32, u32)) -> Option<Self> {
        let bind = READABLE | D3D11_BIND_UNORDERED_ACCESS.0 as u32;
        let result = texture(device, frame, DXGI_FORMAT_B8G8R8A8_UNORM, bind)?;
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
        let keys = texture(device, picture.size, DXGI_FORMAT_B8G8R8A8_UNORM, READABLE)?;
        let mut keys_view = None;
        unsafe { device.CreateShaderResourceView(&keys, None, Some(&mut keys_view)) }.ok()?;
        Some(Self {
            frame,
            picture,
            keys,
            keys_view: keys_view?,
            under: None,
            drawn: None,
            blend: None,
        })
    }

    pub fn fits(&self, config: KeystrokeConfig, frame: (u32, u32)) -> bool {
        self.picture.config == config && self.frame == frame
    }

    fn show(&mut self, context: &ID3D11DeviceContext, held: Held) {
        let Some([left, top, right, bottom]) = self.picture.show(held) else {
            return;
        };
        let row = self.picture.size.0 * 4;
        let area = D3D11_BOX { left, top, front: 0, right, bottom, back: 1 };
        let pixels = &self.picture.shown[(top * row + left * 4) as usize..];
        unsafe {
            context.UpdateSubresource(&self.keys, 0, Some(&area), pixels.as_ptr().cast(), row, 0);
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
        held: Held,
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

    pub fn changed(&self, held: Option<Held>) -> bool {
        self.drawn.is_some() && self.drawn != held
    }

    pub fn redraw_on_video(
        &mut self,
        painter: &mut VideoFramePainter,
        context: &ID3D11DeviceContext,
        video: &ID3D11Texture2D,
        held: Option<Held>,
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
        held: Held,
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
        held: Held,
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

fn draw_labels(layer: &mut Layer, words: impl Iterator<Item = (&'static str, [Point; 4])>) -> Option<()> {
    let (size, origin, unit) = (layer.size, layer.origin, layer.unit);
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
        let fonts = [font(unit * 0.5), font(unit * 0.34), font(unit * 0.26)];
        let _ = SetBkMode(dib.dc, TRANSPARENT);
        let _ = SetTextColor(dib.dc, COLORREF(0x00FF_FFFF));
        for (label, shape) in words.filter(|w| !w.0.is_empty()) {
            let old = SelectObject(dib.dc, HGDIOBJ(fonts[label.len().min(3) - 1].0));
            let mut text = to_wide_null(label);
            let len = text.len() - 1;
            let px = |v: f32, from: u32| (v * unit).round() as i32 + from as i32;
            let [_, (right, top), (_, bottom), (left, _)] = shape;
            let mut rect = RECT {
                left: px(left, origin.0),
                top: px(top, origin.1),
                right: px(right, origin.0),
                bottom: px(bottom, origin.1),
            };
            let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
            let _ = DrawTextW(dib.dc, &mut text[..len], &mut rect, format);
            let _ = SelectObject(dib.dc, old);
        }
        let _ = GdiFlush();
        for font in fonts {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
        let pixels = std::slice::from_raw_parts(bits, (size.0 * size.1 * 4) as usize);
        layer.labels = pixels.iter().skip(1).step_by(4).copied().collect();
        Some(())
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

fn distance_to(shape: &[Point], p: Point) -> f32 {
    let mut nearest = f32::MAX;
    let mut inside = false;
    for i in 0..shape.len() {
        let (a, b) = (shape[i], shape[(i + 1) % shape.len()]);
        let (ex, ey, wx, wy) = (b.0 - a.0, b.1 - a.1, p.0 - a.0, p.1 - a.1);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey).max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
        nearest = nearest.min((wx - ex * t).hypot(wy - ey * t));
        inside ^= (a.1 > p.1) != (b.1 > p.1) && wx < ex * wy / ey;
    }
    if inside { -nearest } else { nearest }
}

type Area = [u32; 4];

struct Layer {
    size: (u32, u32),
    origin: (u32, u32),
    unit: f32,
    opacity: f32,
    stroke: f32,
    owner: Vec<u8>,
    up: Vec<u8>,
    down: Vec<u8>,
    labels: Vec<u8>,
    areas: [Area; 32],
    pad: Option<PadArt>,
}

fn joined(a: Area, b: Area) -> Area {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

impl Layer {
    fn new(size: (u32, u32), origin: (u32, u32), unit: f32, opacity: u32) -> Self {
        let count = (size.0 * size.1) as usize;
        Self {
            size,
            origin,
            unit,
            opacity: opacity.clamp(20, 100) as f32 / 100.0,
            stroke: (unit * 0.045).max(1.0),
            owner: vec![NOBODY; count],
            up: vec![0; count * 4],
            down: vec![0; count * 4],
            labels: vec![0; count],
            areas: [[0; 4]; 32],
            pad: None,
        }
    }

    fn area_of(&self, corners: &[Point]) -> Area {
        let reach = |pick: fn(&Point) -> f32, origin: u32, limit: u32| {
            let ends = corners.iter().map(|p| pick(p) * self.unit);
            let low = ends.clone().fold(f32::MAX, f32::min).floor().max(0.0) as u32;
            let high = ends.fold(0.0, f32::max).ceil() as u32;
            ((low + origin).min(limit), (high + origin).min(limit))
        };
        let (left, right) = reach(|p| p.0, self.origin.0, self.size.0);
        let (top, bottom) = reach(|p| p.1, self.origin.1, self.size.1);
        [left, top, right, bottom]
    }

    fn pixels(&self, [left, top, right, bottom]: Area) -> impl Iterator<Item = (usize, Point)> {
        let (width, origin) = (self.size.0, self.origin);
        (top..bottom).flat_map(move |y| {
            (left..right).map(move |x| {
                let at = ((x - origin.0) as f32 + 0.5, (y - origin.1) as f32 + 0.5);
                ((y * width + x) as usize, at)
            })
        })
    }

    fn stamp(&mut self, key: Option<u8>, corners: &[Point], distance: impl Fn(Point) -> f32) {
        let area = self.area_of(corners);
        if let Some(key) = key {
            self.areas[key as usize] = area;
        }
        for (i, at) in self.pixels(area) {
            let distance = distance(at);
            let outer = (0.5 - distance).clamp(0.0, 1.0);
            if outer <= 0.0 {
                continue;
            }
            let inner = (0.5 - distance - self.stroke).clamp(0.0, 1.0);
            let label = self.labels[i] as f32 / 255.0 * inner;
            if let Some(key) = key {
                self.owner[i] = key;
            }
            for (out, fill, fill_alpha, ink) in
                [(&mut self.up, 8.0, 0.62, 245.0), (&mut self.down, 245.0, 0.96, 12.0)]
            {
                let (line, back) = ((outer - inner) * 0.95, inner * fill_alpha);
                let alpha = line + back;
                let shade = (245.0 * line + fill * back) / alpha.max(0.001);
                let shade = shade + (ink - shade) * label;
                let alpha = alpha + (1.0 - alpha) * label;
                let grey = shade.round() as u8;
                let clear = (alpha * self.opacity * 255.0).round() as u8;
                out[i * 4..i * 4 + 4].copy_from_slice(&[grey, grey, grey, clear]);
            }
        }
    }

    fn paint(&self, shown: &mut [u8], held: Held, changed: u32) -> Option<Area> {
        let mut painted: Option<Area> = None;
        for part in (0..32_u8).filter(|part| changed & (1 << part) != 0) {
            let area = self.areas[part as usize];
            if area[0] >= area[2] || area[1] >= area[3] {
                continue;
            }
            painted = Some(painted.map_or(area, |all| joined(all, area)));
            let lit;
            let (mut full, mut cap) = (area[2] - self.origin.0, None);
            match held {
                Held::Keys(keys) => lit = keys & (1 << part) != 0,
                Held::Pad(pad) if part >= LEFT_TRIGGER => {
                    let pulled = pad.triggers[usize::from(part == RIGHT_TRIGGER)] as f32 / TRIGGER_STEPS;
                    lit = pulled > 0.0;
                    full = area[0] - self.origin.0 + ((area[2] - area[0]) as f32 * pulled).round() as u32;
                }
                Held::Pad(pad) => {
                    lit = pad.buttons & (1 << part) != 0;
                    if part == LEFT_STICK || part == RIGHT_STICK {
                        let side = usize::from(part == RIGHT_STICK);
                        cap = self.pad.as_ref().map(|art| {
                            let [x, y] = pad.sticks[side].map(|v| (v as f32 / STICK_STEPS * art.travel).round());
                            let middle = art.sticks[side];
                            let from = if lit { &self.down } else { &art.whole };
                            (art, from, (middle.0 + x, middle.1 - y), x as isize - y as isize * self.size.0 as isize)
                        });
                    }
                }
            }
            for (i, at) in self.pixels(area) {
                if self.owner[i] != part {
                    continue;
                }
                let from = if lit && cap.is_none() && at.0 < full as f32 { &self.down } else { &self.up };
                let pixel = i * 4..i * 4 + 4;
                shown[pixel.clone()].copy_from_slice(&from[pixel.clone()]);
                let Some((art, from, middle, moved)) = cap else {
                    continue;
                };
                let edge = (at.0 - middle.0).hypot(at.1 - middle.1) - art.cap;
                let under = &mut shown[pixel];
                if lit {
                    lay_over(under, art.glow, halo(edge, art.reach), self.opacity);
                }
                let cover = (0.5 - edge).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let source = (i as isize - moved) as usize * 4;
                    for (under, over) in under.iter_mut().zip(&from[source..source + 4]) {
                        *under = (*under as f32 + (*over as f32 - *under as f32) * cover).round() as u8;
                    }
                }
            }
        }
        painted
    }
}

const ART_WIDTH: f32 = 360.0;
const PAD_UNITS: (f32, f32) = (7.0, 5.35);
const ART_UNIT: f32 = PAD_UNITS.0 / ART_WIDTH;
const HALO: f32 = 5.0;

struct Skin {
    art: &'static [u8],
    height: f32,
    above: f32,
    glow: [f32; 3],
    face: [Point; 4],
    face_radius: f32,
    dpad: Point,
    arm: [f32; 4],
    back: Shape,
    start: Shape,
    bumper: &'static [Point],
    trigger: &'static [Point],
    sticks: [Point; 2],
    cap: f32,
    travel: f32,
    well: f32,
}

#[derive(Clone)]
enum Shape {
    Pill(Point, Point, f32),
    Outline(Vec<Point>),
}

impl Shape {
    fn distance(&self, p: Point) -> f32 {
        match self {
            Self::Pill(a, b, radius) => distance_to(&[*a, *b], p).abs() - radius,
            Self::Outline(points) => distance_to(points, p),
        }
    }

    fn corners(&self, reach: f32) -> [Point; 2] {
        let (points, reach) = match self {
            Self::Pill(a, b, radius) => (&[*a, *b][..], reach + radius),
            Self::Outline(points) => (&points[..], reach),
        };
        let (low, high) = points.iter().fold(((f32::MAX, f32::MAX), (0.0_f32, 0.0_f32)), |(low, high), p| {
            ((low.0.min(p.0), low.1.min(p.1)), (high.0.max(p.0), high.1.max(p.1)))
        });
        [(low.0 - reach, low.1 - reach), (high.0 + reach, high.1 + reach)]
    }
}

const TRIGGER_BAR: Shape = Shape::Pill((53.0, -9.0), (91.0, -9.0), 5.5);
const XBOX_GLOW: [f32; 3] = [60.0, 190.0, 20.0];
const SONY_GLOW: [f32; 3] = [255.0, 130.0, 30.0];
const GENERIC_GLOW: [f32; 3] = [20.0, 150.0, 255.0];

const SKIN_COUNT: usize = 4;

static SKINS: [Skin; SKIN_COUNT] = [
    Skin {
        art: include_bytes!("../../assets/controllers/xbox.png"),
        height: 275.0,
        above: 0.0,
        glow: XBOX_GLOW,
        face: [(268.5, 117.2), (291.5, 93.3), (245.7, 93.3), (269.0, 69.8)],
        face_radius: 11.8,
        dpad: (136.3, 152.5),
        arm: [9.2, 24.5, 9.2, 0.0],
        back: Shape::Pill((155.6, 93.3), (155.6, 93.3), 8.3),
        start: Shape::Pill((205.3, 93.3), (205.3, 93.3), 8.3),
        bumper: &[(64.0, 52.0), (73.0, 37.0), (88.0, 29.0), (119.0, 21.0), (124.0, 23.5), (131.0, 32.0), (100.0, 35.0), (82.0, 41.0)],
        trigger: &[(71.5, 32.0), (77.0, 13.0), (90.0, 7.0), (110.0, 3.0), (118.0, 17.0), (95.0, 22.0)],
        sticks: [(93.2, 92.7), (226.2, 147.0)],
        cap: 20.0,
        travel: 9.0,
        well: 19.3,
    },
    Skin {
        art: include_bytes!("../../assets/controllers/ps5.png"),
        height: 245.0,
        above: 16.0,
        glow: SONY_GLOW,
        face: [(289.6, 96.0), (314.6, 71.0), (264.5, 71.0), (289.6, 46.0)],
        face_radius: 12.3,
        dpad: (70.3, 71.0),
        arm: [10.0, 29.0, 14.0, 4.5],
        back: Shape::Pill((96.4, 30.7), (98.2, 37.5), 5.0),
        start: Shape::Pill((263.4, 30.7), (261.6, 37.5), 5.0),
        bumper: &[(46.0, 19.0), (47.0, 14.0), (62.0, 7.0), (80.0, 4.0), (92.0, 5.5), (95.0, 12.0), (80.0, 13.5)],
        trigger: &[],
        sticks: [(123.7, 121.2), (235.9, 121.2)],
        cap: 18.5,
        travel: 9.0,
        well: 17.8,
    },
    Skin {
        art: include_bytes!("../../assets/controllers/ps4.png"),
        height: 237.0,
        above: 16.0,
        glow: SONY_GLOW,
        face: [(289.0, 99.0), (314.0, 74.0), (264.2, 74.0), (289.0, 49.0)],
        face_radius: 12.3,
        dpad: (71.0, 74.0),
        arm: [10.0, 29.0, 14.0, 4.5],
        back: Shape::Pill((110.0, 33.3), (110.0, 43.0), 5.8),
        start: Shape::Pill((250.0, 33.3), (250.0, 43.0), 5.8),
        bumper: &[(49.0, 14.0), (51.0, 10.0), (68.0, 4.5), (85.0, 5.0), (96.0, 10.0), (97.0, 15.0), (73.0, 12.0)],
        trigger: &[],
        sticks: [(124.3, 124.2), (235.7, 124.2)],
        cap: 18.5,
        travel: 9.0,
        well: 17.8,
    },
    Skin {
        art: include_bytes!("../../assets/controllers/generic.png"),
        height: 245.0,
        above: 16.0,
        glow: GENERIC_GLOW,
        face: [(280.0, 102.5), (305.8, 77.0), (254.2, 77.0), (280.0, 51.5)],
        face_radius: 12.0,
        dpad: (79.0, 77.0),
        arm: [8.8, 28.0, 8.8, 0.0],
        back: Shape::Pill((146.8, 77.2), (156.4, 77.2), 4.8),
        start: Shape::Pill((207.0, 77.0), (207.0, 77.0), 7.3),
        bumper: &[(48.0, 29.0), (50.0, 20.0), (70.0, 9.0), (95.0, 4.5), (103.0, 5.0), (113.0, 12.0), (95.0, 13.0), (70.0, 20.0)],
        trigger: &[],
        sticks: [(130.2, 132.0), (229.5, 132.0)],
        cap: 22.5,
        travel: 8.0,
        well: 27.0,
    },
];

impl Skin {
    fn units(&self) -> (f32, f32) {
        (PAD_UNITS.0, (self.above + self.height) * ART_UNIT)
    }

    fn parts(&self) -> Vec<(u8, Shape)> {
        let [wide, long, narrows, tip] = self.arm;
        let up = [
            (-wide, 3.0 - long),
            (3.0 - wide, -long),
            (wide - 3.0, -long),
            (wide, 3.0 - long),
            (wide, -narrows),
            (0.0, -tip),
            (-wide, -narrows),
        ];
        let arm = |turn: fn(Point) -> Point| {
            let place = |p| (self.dpad.0 + turn(p).0, self.dpad.1 + turn(p).1);
            Shape::Outline(up.map(place).to_vec())
        };
        let right = |shape: &Shape| {
            let flip = |p: Point| (ART_WIDTH - p.0, p.1);
            match shape {
                Shape::Pill(a, b, radius) => Shape::Pill(flip(*a), flip(*b), *radius),
                Shape::Outline(points) => Shape::Outline(points.iter().copied().map(flip).collect()),
            }
        };
        let bumper = Shape::Outline(self.bumper.to_vec());
        let trigger = if self.trigger.is_empty() { TRIGGER_BAR } else { Shape::Outline(self.trigger.to_vec()) };
        let mut parts = vec![
            (4, bumper.clone()),
            (5, right(&bumper)),
            (LEFT_TRIGGER, trigger.clone()),
            (RIGHT_TRIGGER, right(&trigger)),
            (8, arm(|p| p)),
            (9, arm(|p| (-p.0, -p.1))),
            (10, arm(|p| (p.1, -p.0))),
            (11, arm(|p| (-p.1, p.0))),
            (12, self.start.clone()),
            (13, self.back.clone()),
        ];
        parts.extend((0..4).zip(self.face).map(|(part, at)| (part, Shape::Pill(at, at, self.face_radius))));
        parts
    }
}

fn picture_of(skin: usize) -> &'static RgbaImage {
    static PICTURES: [OnceLock<RgbaImage>; SKIN_COUNT] = [const { OnceLock::new() }; SKIN_COUNT];
    PICTURES[skin].get_or_init(|| {
        let mut picture = image::load_from_memory(SKINS[skin].art).map(|p| p.into_rgba8()).unwrap_or_default();
        for pixel in picture.pixels_mut() {
            let alpha = pixel[3] as u32;
            for shade in &mut pixel.0[..3] {
                *shade = (*shade as u32 * alpha / 255) as u8;
            }
        }
        picture
    })
}

struct PadArt {
    whole: Vec<u8>,
    glow: [f32; 3],
    sticks: [Point; 2],
    cap: f32,
    travel: f32,
    reach: f32,
}

fn halo(distance: f32, reach: f32) -> f32 {
    0.7 * (1.0 - distance.max(0.0) / reach).max(0.0).powi(2)
}

fn lay_over(pixel: &mut [u8], color: [f32; 3], cover: f32, opacity: f32) {
    if cover <= 0.0 {
        return;
    }
    let (over, under) = (cover * opacity, pixel[3] as f32 / 255.0 * (1.0 - cover));
    let alpha = over + under;
    for (shade, color) in pixel.iter_mut().zip(color) {
        *shade = ((color * over + *shade as f32 * under) / alpha).round() as u8;
    }
    pixel[3] = (alpha * 255.0).round() as u8;
}

fn draw_pad(layer: &mut Layer, index: usize) {
    let skin = &SKINS[index];
    let (scale, opacity) = (layer.unit * ART_UNIT, layer.opacity);
    let above = (skin.above * scale).round();
    let place = |p: Point| (p.0 * scale, p.1 * scale + above);
    let on_art = |p: Point| (p.0 / scale, (p.1 - above) / scale);
    let area = |layer: &Layer, corners: [Point; 2]| layer.area_of(&corners.map(|p| (p.0 * ART_UNIT, p.1 * ART_UNIT + above / layer.unit)));

    let whole = |v: f32| (v * scale).round().max(1.0) as u32;
    let picture = resize(picture_of(index), whole(ART_WIDTH), whole(skin.height), FilterType::CatmullRom);
    for (x, y, pixel) in picture.enumerate_pixels() {
        let (x, y) = (x + layer.origin.0, y + layer.origin.1 + above as u32);
        if x < layer.size.0 && y < layer.size.1 && pixel[3] > 0 {
            let i = (y * layer.size.0 + x) as usize * 4;
            let shade = |c: usize| (pixel[c] as u32 * 255 / pixel[3] as u32).min(255) as u8;
            let clear = (pixel[3] as f32 * opacity).round() as u8;
            layer.up[i..i + 4].copy_from_slice(&[shade(2), shade(1), shade(0), clear]);
        }
    }

    let parts = skin.parts();
    if skin.trigger.is_empty() {
        for (_, bar) in parts.iter().filter(|p| p.0 >= LEFT_TRIGGER) {
            for (i, at) in layer.pixels(area(layer, bar.corners(1.0))) {
                let distance = bar.distance(on_art(at)) * scale;
                let pixel = &mut layer.up[i * 4..i * 4 + 4];
                lay_over(pixel, [235.0; 3], (0.5 - distance).clamp(0.0, 1.0), opacity);
                lay_over(pixel, [20.0; 3], (0.5 - distance - 1.6 * scale).clamp(0.0, 1.0), opacity);
            }
        }
    }
    layer.down.copy_from_slice(&layer.up);

    let mut nearest = vec![f32::MAX; layer.owner.len()];
    let stick = |side: usize| (LEFT_STICK + side as u8, Shape::Pill(skin.sticks[side], skin.sticks[side], skin.cap));
    for (part, shape) in parts.into_iter().chain([stick(0), stick(1)]) {
        let moves = if matches!(part, LEFT_STICK | RIGHT_STICK) { skin.travel } else { 0.0 };
        let area = area(layer, shape.corners(HALO + moves));
        layer.areas[part as usize] = area;
        let spots: Vec<(usize, f32)> =
            layer.pixels(area).map(|(i, at)| (i, shape.distance(on_art(at)))).filter(|s| s.1 < HALO + moves).collect();
        let luma = |i: usize| layer.up[i * 4..i * 4 + 3].iter().map(|v| *v as u32).sum::<u32>() / 3;
        let (sum, count) = spots.iter().filter(|s| s.1 < -2.5).fold((0, 0), |(sum, n), s| (sum + luma(s.0), n + 1));
        let light = sum > 110 * count;
        for (i, distance) in spots {
            if distance - moves >= nearest[i] {
                continue;
            }
            nearest[i] = distance - moves;
            layer.owner[i] = part;
            let art = &layer.up[i * 4..i * 4 + 3];
            let (low, high) = art.iter().fold((255, 0), |(low, high), v| (low.min(*v), high.max(*v)));
            let (ink, strength) = if light { (10.0, 255 - low) } else { (255.0, high) };
            let strength = ((strength as f32 - 60.0) / 130.0).clamp(0.0, 1.0);
            let color = skin.glow.map(|glow| glow + (ink - glow) * strength);
            let pixel = &mut layer.down[i * 4..i * 4 + 4];
            pixel.copy_from_slice(&layer.up[i * 4..i * 4 + 4]);
            lay_over(pixel, skin.glow, halo(distance * scale, HALO * scale), opacity);
            lay_over(pixel, color, (0.5 - distance * scale).clamp(0.0, 1.0), opacity);
        }
    }

    let pad = PadArt {
        whole: layer.up.clone(),
        glow: skin.glow,
        sticks: skin.sticks.map(place),
        cap: skin.cap * scale,
        travel: skin.travel * scale,
        reach: HALO * scale,
    };
    for middle in pad.sticks {
        let x = (middle.0 + skin.well * scale) as u32 + layer.origin.0;
        let y = middle.1 as u32 + layer.origin.1;
        let i = (y * layer.size.0 + x) as usize * 4;
        let color = [pad.whole[i], pad.whole[i + 1], pad.whole[i + 2]].map(f32::from);
        let corners = [(middle.0 - pad.cap - 1.0, middle.1 - pad.cap - 1.0), (middle.0 + pad.cap + 1.0, middle.1 + pad.cap + 1.0)];
        for (i, at) in layer.pixels(layer.area_of(&corners.map(|p| (p.0 / layer.unit, p.1 / layer.unit)))) {
            let edge = (at.0 - middle.0).hypot(at.1 - middle.1) - pad.cap;
            lay_over(&mut layer.up[i * 4..i * 4 + 4], color, (0.5 - edge).clamp(0.0, 1.0), opacity);
        }
    }
    layer.pad = Some(pad);
}

fn draw_keys(layer: &mut Layer, keys: &[Key]) -> Option<()> {
    draw_labels(layer, keys.iter().map(|k| (k.label, k.shape)))?;
    let unit = layer.unit;
    let gap = (unit * 0.045).max(1.0);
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
        layer.stamp(key, shape, |at| {
            let mut distance = distance_to(&body.0, at) - body.1;
            for (hole, round) in holes.iter().flatten() {
                distance = distance.max(gap * 1.5 - (distance_to(hole, at) - round));
            }
            distance
        });
    }
    Some(())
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

        let keyboard = KeystrokeConfig {
            mouse: false,
            input_mode: KeystrokeInputMode::KeyboardMouse,
            ..KeystrokeConfig::default()
        };
        assert_eq!(watch(None, keyboard), None);
        note_key(0x57, 0x11, true);
        assert_eq!(HELD.load(Ordering::Acquire), 0);
        let everywhere = KeystrokeConfig { desktop: true, ..keyboard };
        assert_eq!(watch(Some(1), everywhere), None);
        assert_eq!(watch(None, everywhere), Some(Held::Keys(0)));
        note_key(0x57, 0x11, true);
        assert_eq!(HELD.load(Ordering::Acquire), bit_of(0x57));
        let both = bit_of(0x57) | bit_of(0x10);
        assert_eq!(still_held(both, |vk| vk == 0x10), bit_of(0x10));
        assert_eq!(watch(None, keyboard), None);
        assert_eq!((WATCHED.load(Ordering::Acquire), HELD.load(Ordering::Acquire)), (0, 0));
    }

    fn drawn(config: KeystrokeConfig, held: Held) -> Picture {
        let mut picture = Picture::new(config, (1920, 1080)).unwrap();
        assert!(picture.show(held).is_some());
        picture
    }

    fn pad(state: ControllerState, labels: ControllerLabelStyle) -> Held {
        Held::Pad(PadView::new(&state, labels))
    }

    fn pad_only() -> KeystrokeConfig {
        KeystrokeConfig { input_mode: KeystrokeInputMode::Controller, ..KeystrokeConfig::default() }
    }

    fn at(picture: &Picture, x: f32, y: f32) -> [u8; 4] {
        let layer = picture.layers.iter().flatten().next().unwrap();
        let px = |v: f32, from: u32| (v * ART_UNIT * picture.unit) as u32 + from;
        let i = px(y, layer.origin.1) * picture.size.0 + px(x, layer.origin.0);
        picture.shown[i as usize * 4..][..4].try_into().unwrap()
    }

    fn near_glow(pixel: [u8; 4], glow: [f32; 3]) -> bool {
        pixel.iter().zip(glow).all(|(v, glow)| (*v as f32 - glow).abs() < 40.0)
    }

    #[test]
    fn every_controller_picture_lights_the_part_that_is_used() {
        use ControllerLabelStyle::{Auto, Generic, Ps4, Ps5, Xbox};
        type S = ControllerState;
        let idle = S::default();
        for (index, style) in [Xbox, Ps5, Ps4, Generic].into_iter().enumerate() {
            let skin = &SKINS[index];
            assert_eq!(picture_of(index).dimensions(), (360, skin.height as u32));
            let look = |state| drawn(pad_only(), pad(state, style));
            let rest = look(idle);
            let ([s, e, w, n], (dx, dy)) = (skin.face, skin.dpad);
            let edge = |p: Point| if matches!(style, Ps5 | Ps4) && p != s { p } else { (p.0, p.1 + 8.8) };
            let middle = |shape: &[Point]| {
                let sum = shape.iter().fold((0.0, 0.0), |sum, p| (sum.0 + p.0, sum.1 + p.1));
                (sum.0 / shape.len() as f32, sum.1 / shape.len() as f32)
            };
            let bumper = middle(skin.bumper);
            let inner = |shape: &Shape| match shape {
                Shape::Pill(a, _, radius) => (a.0, a.1 + radius * 0.72),
                Shape::Outline(_) => unreachable!(),
            };
            let spots = [
                (S::SOUTH, edge(s)),
                (S::EAST, edge(e)),
                (S::WEST, edge(w)),
                (S::NORTH, edge(n)),
                (S::LB, bumper),
                (S::RB, (360.0 - bumper.0, bumper.1)),
                (S::UP, (dx, dy - 18.0)),
                (S::DOWN, (dx, dy + 18.0)),
                (S::LEFT, (dx - 18.0, dy)),
                (S::RIGHT, (dx + 18.0, dy)),
                (S::START, inner(&skin.start)),
                (S::BACK, inner(&skin.back)),
                (S::L3, skin.sticks[0]),
                (S::R3, skin.sticks[1]),
            ];
            let glows = |picture: &Picture, p: Point| near_glow(at(picture, p.0, p.1 + skin.above), skin.glow);
            for (button, _) in spots {
                let pressed = look(S { buttons: button, ..idle });
                for (other, p) in spots {
                    assert!(!glows(&rest, p), "{style:?} {other}");
                    assert_eq!(glows(&pressed, p), other == button, "{style:?} {button} {other}");
                }
            }
            let used = look(S { lx: 1.0, ry: 1.0, lt: 0.5, rt: 1.0, ..idle });
            let bright = |picture: &Picture, p: Point| at(picture, p.0, p.1 + skin.above)[1] > 200;
            let [left, right] = skin.sticks;
            let far = skin.cap * 0.6 + skin.travel;
            let behind = (left.0 - skin.cap * 0.75, left.1);
            assert!(bright(&rest, behind) && !bright(&used, behind), "{style:?}");
            assert!(bright(&used, (left.0 + far - 4.0, left.1)) && bright(&used, (right.0, right.1 - far + 4.0)));
            let trigger = |along: f32| if skin.trigger.is_empty() { (48.0 + 48.0 * along, -9.0) } else { (76.0 + 38.0 * along, 25.0 - 15.0 * along) };
            let mirrored = |p: Point| (360.0 - p.0, p.1);
            assert!(glows(&used, trigger(0.15)) && !glows(&used, trigger(0.85)), "{style:?}");
            assert!(glows(&used, mirrored(trigger(0.15))) && glows(&used, mirrored(trigger(0.85))), "{style:?}");
            assert!(!glows(&rest, trigger(0.15)) && !glows(&rest, mirrored(trigger(0.85))));
        }
        let look = |state, style| drawn(pad_only(), pad(state, style)).shown;
        let ps5 = S { kind: ControllerKind::PlayStation, ..idle };
        for (state, style) in [(idle, Xbox), (ps5, Ps5), (S { is_ps4: true, ..ps5 }, Ps4)] {
            assert!(look(state, Auto) == look(idle, style));
            assert!(look(state, Generic) != look(state, Auto));
        }
    }

    #[test]
    fn only_a_visible_change_repaints_and_the_result_is_always_exact() {
        let config = KeystrokeConfig::default();
        let idle = ControllerState::default();
        let style = ControllerLabelStyle::Auto;
        let mut picture = drawn(config, pad(idle, style));
        let whole = [0, 0, picture.size.0, picture.size.1];
        let noise = ControllerState { lx: 0.004, last_input: Some(Instant::now()), ..idle };
        assert_eq!(picture.show(pad(noise, style)), None);
        let sony = ControllerState { kind: ControllerKind::PlayStation, ..idle };
        let steps = [
            (pad(ControllerState { lx: 0.5, ly: -0.5, ..idle }, style), false),
            (pad(ControllerState { lx: -0.5, rt: 0.7, buttons: ControllerState::L3, ..idle }, style), false),
            (pad(ControllerState { rt: 0.2, buttons: ControllerState::NORTH, ..idle }, style), false),
            (pad(idle, style), false),
            (pad(sony, style), true),
            (Held::Keys(1 << 8), true),
            (Held::Keys(1 << 9), false),
            (pad(idle, style), true),
        ];
        for (held, everything) in steps {
            let before = picture.shown.clone();
            let area = picture.show(held).unwrap();
            assert_eq!(area == whole, everything, "{held:?}");
            assert_eq!(picture.show(held), None);
            assert!(picture.shown == drawn(config, held).shown, "{held:?} left something behind");
            for (i, (old, new)) in before.chunks(4).zip(picture.shown.chunks(4)).enumerate() {
                let (x, y) = (i as u32 % picture.size.0, i as u32 / picture.size.0);
                let inside = (area[0]..area[2]).contains(&x) && (area[1]..area[3]).contains(&y);
                assert!(old == new || inside, "{held:?} changed {x},{y} outside {area:?}");
            }
        }
    }

    #[test]
    fn every_size_place_and_opacity_draws_inside_the_frame() {
        use OverlayPosition::{BottomLeft, BottomRight, TopLeft, TopRight};
        for input_mode in KeystrokeInputMode::ALL {
            for position in [TopLeft, TopRight, BottomLeft, BottomRight] {
                for (scale, opacity) in [(50, 20), (100, 90), (200, 100)] {
                    for frame in [(320, 240), (1080, 1920), (1280, 720), (3440, 1440)] {
                        let config = KeystrokeConfig { position, scale, opacity, input_mode, mouse: false, ..KeystrokeConfig::default() };
                        let mut picture = Picture::new(config, frame).unwrap();
                        assert!(picture.corner[0] + picture.size.0 <= frame.0);
                        assert!(picture.corner[1] + picture.size.1 <= frame.1);
                        for held in [Held::Keys(1), pad(ControllerState::default(), ControllerLabelStyle::Ps5)] {
                            if matches!((input_mode, held), (KeystrokeInputMode::KeyboardMouse, Held::Pad(_)) | (KeystrokeInputMode::Controller, Held::Keys(_))) {
                                continue;
                            }
                            picture.show(held).unwrap();
                            let strongest = picture.shown.iter().skip(3).step_by(4).max().unwrap();
                            assert!(*strongest as u32 <= (opacity * 255).div_ceil(100) && *strongest > 0);
                            let (w, h) = (picture.size.0 as usize, picture.size.1 as usize);
                            let seen = |x: usize, y: usize| picture.shown[(y * w + x) * 4 + 3] > 0;
                            let near = (picture.unit * 0.3) as usize + 4;
                            let column = if matches!(position, TopLeft | BottomLeft) { 0..near } else { w - near..w };
                            let row = if matches!(position, TopLeft | TopRight) { 0..near } else { h - near..h };
                            assert!(column.clone().any(|x| (0..h).any(|y| seen(x, y))), "{config:?} {frame:?}");
                            assert!(row.clone().any(|y| (0..w).any(|x| seen(x, y))), "{config:?} {frame:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn automatic_follows_the_input_in_use_without_flickering() {
        let start = Instant::now() + Duration::from_secs(10);
        let ms = |v: u64| start + Duration::from_millis(v);
        let used = |v: u64| ControllerState { last_input: Some(ms(v)), ..ControllerState::default() };
        let mut auto = AutoSwitch { on_pad: false, keys_used: None };
        assert!(!auto.next(0, None, ms(0)));
        assert!(!auto.next(0, Some(&ControllerState::default()), ms(1)));
        assert!(auto.next(0, Some(&used(2)), ms(2)));
        assert!(auto.next(0, Some(&used(2)), ms(60_000)));
        assert!(!auto.next(1, Some(&used(2)), ms(60_001)));
        for now in 60_002..62_000 {
            assert!(!auto.next(1, Some(&used(now)), ms(now)), "both in use must not switch");
        }
        assert!(!auto.next(0, Some(&used(62_100)), ms(62_100)));
        assert!(auto.next(0, Some(&used(62_500)), ms(62_500)));
        assert!(auto.next(1, Some(&used(62_600)), ms(62_600)));
        assert!(!auto.next(0, None, ms(62_700)), "an unplugged controller stayed on the video");
    }

    #[test]
    fn previews_follow_the_chosen_input_and_buttons() {
        let look = |input_mode, controller_labels| {
            let config = KeystrokeConfig { input_mode, controller_labels, ..KeystrokeConfig::default() };
            preview(config, (320, 180)).unwrap()
        };
        use ControllerLabelStyle::{Auto, Generic, Ps4, Ps5, Xbox};
        let keys = look(KeystrokeInputMode::KeyboardMouse, Auto);
        let xbox = look(KeystrokeInputMode::Controller, Xbox);
        let sony = look(KeystrokeInputMode::Controller, Ps5);
        assert!(keys == look(KeystrokeInputMode::Auto, Ps4));
        assert!(xbox == look(KeystrokeInputMode::Controller, Auto));
        let others = [Ps4, Generic].map(|style| look(KeystrokeInputMode::Controller, style));
        assert!(keys != xbox && xbox != sony && others[0] != sony && others[1] != others[0]);
        for picture in [keys, xbox, sony] {
            assert_eq!(picture.len(), 320 * 180 * 4);
            assert!(picture.chunks(4).all(|p| p[..3].iter().all(|v| *v <= p[3])) && picture.iter().any(|p| *p > 100));
        }
    }
}
