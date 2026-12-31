use std::cmp::Reverse;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{s, w, PCWSTR};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetPreparsedData, HidP_GetCaps, HIDP_CAPS, HIDP_STATUS_SUCCESS,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, GENERIC_READ, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICEINFO,
    RIDI_DEVICENAME, RID_DEVICE_INFO, RIM_TYPEHID,
};

use crate::win_ffi::to_wide_null;

const STICK_DEADZONE: f32 = 0.2;
const TRIGGER_DEADZONE: f32 = 0.1;
const RESCAN: Duration = Duration::from_secs(2);
const UNUSED: Duration = Duration::from_secs(2);
const BUSY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControllerKind {
    #[default]
    Xbox,
    PlayStation,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ControllerState {
    pub kind: ControllerKind,
    pub is_ps4: bool,
    pub buttons: u16,
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    pub lt: f32,
    pub rt: f32,
    pub last_input: Option<Instant>,
}

impl ControllerState {
    pub const SOUTH: u16 = 1 << 0;
    pub const EAST: u16 = 1 << 1;
    pub const WEST: u16 = 1 << 2;
    pub const NORTH: u16 = 1 << 3;
    pub const LB: u16 = 1 << 4;
    pub const RB: u16 = 1 << 5;
    pub const L3: u16 = 1 << 6;
    pub const R3: u16 = 1 << 7;
    pub const UP: u16 = 1 << 8;
    pub const DOWN: u16 = 1 << 9;
    pub const LEFT: u16 = 1 << 10;
    pub const RIGHT: u16 = 1 << 11;
    pub const START: u16 = 1 << 12;
    pub const BACK: u16 = 1 << 13;

    pub fn pressed(&self, buttons: u16) -> bool {
        self.buttons & buttons != 0
    }

    pub fn used_within(&self, time: Duration) -> bool {
        self.last_input.is_some_and(|at| at.elapsed() < time)
    }

    fn differs_from(&self, old: &Self) -> bool {
        let axes = |s: &Self| [s.lx, s.ly, s.rx, s.ry, s.lt, s.rt];
        self.buttons != old.buttons
            || axes(self).iter().zip(axes(old)).any(|(new, old)| (new - old).abs() > 0.02)
    }
}

fn stick(x: f32, y: f32) -> (f32, f32) {
    let length = x.hypot(y);
    if length <= STICK_DEADZONE {
        return (0.0, 0.0);
    }
    let scale = ((length - STICK_DEADZONE) / (1.0 - STICK_DEADZONE)).min(1.0) / length;
    (x * scale, y * scale)
}

fn trigger(raw: u8) -> f32 {
    ((raw as f32 / 255.0 - TRIGGER_DEADZONE) / (1.0 - TRIGGER_DEADZONE)).max(0.0)
}

fn mapped(pairs: &[(bool, u16)]) -> u16 {
    pairs.iter().filter(|p| p.0).fold(0, |all, p| all | p.1)
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct XInputPad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    left: [i16; 2],
    right: [i16; 2],
}

#[repr(C)]
#[derive(Default)]
struct XInputState {
    packet: u32,
    pad: XInputPad,
}

type XInputGetState = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

fn load_xinput() -> Option<XInputGetState> {
    [w!("xinput1_4.dll"), w!("xinput9_1_0.dll")].into_iter().find_map(|dll| unsafe {
        let module = LoadLibraryExW(dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let found = GetProcAddress(module, s!("XInputGetState"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, XInputGetState>(found))
    })
}

fn from_xinput(pad: XInputPad) -> ControllerState {
    type S = ControllerState;
    let axis = |v: i16| (v as f32 / 32767.0).max(-1.0);
    let (lx, ly) = stick(axis(pad.left[0]), axis(pad.left[1]));
    let (rx, ry) = stick(axis(pad.right[0]), axis(pad.right[1]));
    let on = |bit: u16| pad.buttons & bit != 0;
    let buttons = mapped(&[
        (on(0x0001), S::UP),
        (on(0x0002), S::DOWN),
        (on(0x0004), S::LEFT),
        (on(0x0008), S::RIGHT),
        (on(0x0010), S::START),
        (on(0x0020), S::BACK),
        (on(0x0040), S::L3),
        (on(0x0080), S::R3),
        (on(0x0100), S::LB),
        (on(0x0200), S::RB),
        (on(0x1000), S::SOUTH),
        (on(0x2000), S::EAST),
        (on(0x4000), S::WEST),
        (on(0x8000), S::NORTH),
    ]);
    let (lt, rt) = (trigger(pad.left_trigger), trigger(pad.right_trigger));
    ControllerState { buttons, lx, ly, rx, ry, lt, rt, ..ControllerState::default() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SonyModel {
    DualShock4,
    DualShock4Dongle,
    DualSense,
}

fn sony_model(vendor: u32, product: u32) -> Option<SonyModel> {
    match (vendor, product) {
        (0x054C, 0x05C4 | 0x09CC) => Some(SonyModel::DualShock4),
        (0x054C, 0x0BA0) => Some(SonyModel::DualShock4Dongle),
        (0x054C, 0x0CE6 | 0x0DF2) => Some(SonyModel::DualSense),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SonyReport {
    State(ControllerState),
    Away,
}

fn parse_sony(model: SonyModel, bluetooth: bool, report: &[u8]) -> Option<SonyReport> {
    type S = ControllerState;
    let id = *report.first()?;
    if model == SonyModel::DualShock4Dongle && report.get(31).is_some_and(|status| status & 0x04 != 0) {
        return Some(SonyReport::Away);
    }
    let (start, triggers_first) = match (model, bluetooth, id) {
        (SonyModel::DualSense, false, 0x01) => (1, true),
        (SonyModel::DualSense, true, 0x31) => (2, true),
        (SonyModel::DualShock4, true, 0x11) => (3, false),
        (_, _, 0x01) => (1, false),
        _ => return None,
    };
    let data = report.get(start..)?;
    let [x, y, rx, ry] = *data.first_chunk::<4>()?;
    let (triggers, held) = if triggers_first {
        (data.get(4..6)?, data.get(7..9)?)
    } else {
        (data.get(7..9)?, data.get(4..6)?)
    };
    let axis = |v: u8| (v as f32 - 127.5) / 127.5;
    let (lx, ly) = stick(axis(x), -axis(y));
    let (rx, ry) = stick(axis(rx), -axis(ry));
    let hat = held[0] & 0x0F;
    let on = |byte: usize, bit: u8| held[byte] & bit != 0;
    let buttons = mapped(&[
        (matches!(hat, 7 | 0 | 1), S::UP),
        (matches!(hat, 1..=3), S::RIGHT),
        (matches!(hat, 3..=5), S::DOWN),
        (matches!(hat, 5..=7), S::LEFT),
        (on(0, 0x10), S::WEST),
        (on(0, 0x20), S::SOUTH),
        (on(0, 0x40), S::EAST),
        (on(0, 0x80), S::NORTH),
        (on(1, 0x01), S::LB),
        (on(1, 0x02), S::RB),
        (on(1, 0x10), S::BACK),
        (on(1, 0x20), S::START),
        (on(1, 0x40), S::L3),
        (on(1, 0x80), S::R3),
    ]);
    let (lt, rt) = (trigger(triggers[0]), trigger(triggers[1]));
    let (kind, is_ps4) = (ControllerKind::PlayStation, model != SonyModel::DualSense);
    Some(SonyReport::State(S { kind, is_ps4, buttons, lx, ly, rx, ry, lt, rt, last_input: None }))
}

struct SonyPad {
    id: u32,
    path: String,
    model: SonyModel,
    bluetooth: bool,
    file: HANDLE,
    report: Box<[u8]>,
    pending: Box<OVERLAPPED>,
    reading: bool,
    state: Option<ControllerState>,
}

impl SonyPad {
    fn open(id: u32, path: String, model: SonyModel) -> Option<Self> {
        let wide = to_wide_null(&path);
        unsafe {
            let file = CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .ok()?;
            let mut caps = HIDP_CAPS::default();
            let mut description = PHIDP_PREPARSED_DATA::default();
            if HidD_GetPreparsedData(file, &mut description).as_bool() {
                if HidP_GetCaps(description, &mut caps) != HIDP_STATUS_SUCCESS {
                    caps.InputReportByteLength = 0;
                }
                let _ = HidD_FreePreparsedData(description);
            }
            let length = caps.InputReportByteLength as usize;
            if length < 10 {
                let _ = CloseHandle(file);
                return None;
            }
            Some(Self {
                id,
                path,
                model,
                bluetooth: length != 64,
                file,
                report: vec![0; length].into_boxed_slice(),
                pending: Box::default(),
                reading: false,
                state: None,
            })
        }
    }

    fn read_latest(&mut self, now: Instant) -> bool {
        for _ in 0..64 {
            unsafe {
                if !self.reading {
                    *self.pending = OVERLAPPED::default();
                    let started = ReadFile(self.file, Some(&mut self.report), None, Some(&mut *self.pending));
                    if started.is_err_and(|e| e.code() != ERROR_IO_PENDING.to_hresult()) {
                        return false;
                    }
                    self.reading = true;
                }
                let mut length = 0;
                match GetOverlappedResult(self.file, &*self.pending, &mut length, false) {
                    Ok(()) => self.reading = false,
                    Err(e) if e.code() == ERROR_IO_INCOMPLETE.to_hresult() => return true,
                    Err(_) => {
                        self.reading = false;
                        return false;
                    }
                }
                let read = &self.report[..(length as usize).min(self.report.len())];
                match parse_sony(self.model, self.bluetooth, read) {
                    Some(SonyReport::State(state)) => self.state = Some(noted(self.state, state, now)),
                    Some(SonyReport::Away) => self.state = None,
                    None => {}
                }
            }
        }
        true
    }
}

impl Drop for SonyPad {
    fn drop(&mut self) {
        unsafe {
            if self.reading {
                let _ = CancelIoEx(self.file, Some(&*self.pending));
                let _ = GetOverlappedResult(self.file, &*self.pending, &mut 0, true);
            }
            let _ = CloseHandle(self.file);
        }
    }
}

fn noted(old: Option<ControllerState>, mut new: ControllerState, now: Instant) -> ControllerState {
    let old = old.unwrap_or_default();
    let used = new.buttons != 0 || new.differs_from(&old);
    new.last_input = if used { Some(now) } else { old.last_input };
    if !used {
        (new.lx, new.ly, new.rx, new.ry) = (old.lx, old.ly, old.rx, old.ry);
        (new.lt, new.rt) = (old.lt, old.rt);
    }
    new
}

fn sony_devices() -> Vec<(String, SonyModel)> {
    let mut found = Vec::new();
    unsafe {
        let entry = size_of::<RAWINPUTDEVICELIST>() as u32;
        let mut count = 0;
        GetRawInputDeviceList(None, &mut count, entry);
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize + 8];
        count = list.len() as u32;
        let listed = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, entry);
        if listed == u32::MAX {
            return found;
        }
        for device in list.iter().take(listed as usize).filter(|d| d.dwType == RIM_TYPEHID) {
            let mut size = size_of::<RID_DEVICE_INFO>() as u32;
            let mut info = RID_DEVICE_INFO { cbSize: size, ..Default::default() };
            let into = Some((&mut info as *mut RID_DEVICE_INFO).cast());
            let read = GetRawInputDeviceInfoW(device.hDevice, RIDI_DEVICEINFO, into, &mut size);
            if read == u32::MAX || read == 0 {
                continue;
            }
            let hid = info.Anonymous.hid;
            let Some(model) = sony_model(hid.dwVendorId, hid.dwProductId) else {
                continue;
            };
            if (hid.usUsagePage, hid.usUsage) != (0x01, 0x05) {
                continue;
            }
            let mut path = [0_u16; 512];
            let mut length = path.len() as u32;
            let into = Some(path.as_mut_ptr().cast());
            let read = GetRawInputDeviceInfoW(device.hDevice, RIDI_DEVICENAME, into, &mut length);
            if read != u32::MAX {
                let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
                found.push((String::from_utf16_lossy(&path[..end]), model));
            }
        }
    }
    found
}

fn choose(current: Option<u32>, pads: &[(u32, ControllerState)], now: Instant) -> Option<usize> {
    let sony = |s: &ControllerState| s.kind == ControllerKind::PlayStation;
    let busy = |s: &ControllerState| s.last_input.is_some_and(|at| now.saturating_duration_since(at) < BUSY);
    let kept = pads.iter().position(|(id, _)| Some(*id) == current);
    let sony_busy = pads.iter().any(|(_, s)| sony(s) && busy(s));
    if let Some(i) = kept.filter(|&i| busy(&pads[i].1) && (sony(&pads[i].1) || !sony_busy)) {
        return Some(i);
    }
    let picked = pads
        .iter()
        .enumerate()
        .filter(|(_, (_, s))| busy(s))
        .max_by_key(|(i, (_, s))| (sony(s), s.last_input, Reverse(*i)))
        .map(|(i, _)| i);
    picked.or(kept).or((!pads.is_empty()).then_some(0))
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct JoyInfoEx {
    size: u32,
    flags: u32,
    x: u32,
    y: u32,
    z: u32,
    r: u32,
    u: u32,
    v: u32,
    buttons: u32,
    button_number: u32,
    pov: u32,
    reserved1: u32,
    reserved2: u32,
}

#[repr(C)]
struct JoyCapsW {
    mid: u16,
    pid: u16,
    pname: [u16; 32],
    xmin: u32,
    xmax: u32,
    ymin: u32,
    ymax: u32,
    zmin: u32,
    zmax: u32,
    num_buttons: u32,
    period_min: u32,
    period_max: u32,
    rmin: u32,
    rmax: u32,
    umin: u32,
    umax: u32,
    vmin: u32,
    vmax: u32,
    caps: u32,
    max_axes: u32,
    num_axes: u32,
    max_buttons: u32,
    reg_key: [u16; 32],
    oem_vxd: [u16; 260],
}

type JoyGetPosEx = unsafe extern "system" fn(u32, *mut JoyInfoEx) -> u32;
type JoyGetDevCapsW = unsafe extern "system" fn(usize, *mut JoyCapsW, u32) -> u32;

fn load_winmm_joy() -> Option<(JoyGetPosEx, JoyGetDevCapsW)> {
    unsafe {
        let module = LoadLibraryExW(w!("winmm.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let pos = GetProcAddress(module, s!("joyGetPosEx"))?;
        let caps = GetProcAddress(module, s!("joyGetDevCapsW"))?;
        Some((
            std::mem::transmute::<unsafe extern "system" fn() -> isize, JoyGetPosEx>(pos),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, JoyGetDevCapsW>(caps),
        ))
    }
}

fn from_joy(info: JoyInfoEx, num_buttons: u32) -> ControllerState {
    type S = ControllerState;
    let axis = |v: u32| ((v as f32 - 32767.5) / 32767.5).clamp(-1.0, 1.0);
    let (lx, ly) = stick(axis(info.x), -axis(info.y));
    let (rx, ry) = stick(axis(info.z), -axis(info.r));
    let lt = trigger((info.u >> 8).min(255) as u8);
    let rt = trigger((info.v >> 8).min(255) as u8);
    let on = |bit: u32| info.buttons & (1_u32 << bit) != 0;
    let pov = info.pov;
    let pov_active = pov < 36_000;
    let pov_up = pov_active && (pov <= 4_500 || pov >= 31_500);
    let pov_right = pov_active && (4_500..=13_500).contains(&pov);
    let pov_down = pov_active && (13_500..=22_500).contains(&pov);
    let pov_left = pov_active && (22_500..=31_500).contains(&pov);
    let buttons = if num_buttons >= 14 {
        mapped(&[
            (pov_up, S::UP),
            (pov_down, S::DOWN),
            (pov_left, S::LEFT),
            (pov_right, S::RIGHT),
            (on(0), S::SOUTH),
            (on(1), S::EAST),
            (on(3), S::WEST),
            (on(4), S::NORTH),
            (on(6), S::LB),
            (on(7), S::RB),
            (on(10), S::BACK),
            (on(11), S::START),
            (on(13), S::L3),
            (on(14), S::R3),
        ])
    } else {
        mapped(&[
            (pov_up, S::UP),
            (pov_down, S::DOWN),
            (pov_left, S::LEFT),
            (pov_right, S::RIGHT),
            (on(0), S::SOUTH),
            (on(1), S::EAST),
            (on(2), S::WEST),
            (on(3), S::NORTH),
            (on(4), S::LB),
            (on(5), S::RB),
            (on(6), S::BACK),
            (on(7), S::START),
            (on(8), S::L3),
            (on(9), S::R3),
        ])
    };
    ControllerState {
        kind: ControllerKind::Xbox,
        is_ps4: false,
        buttons,
        lx,
        ly,
        rx,
        ry,
        lt,
        rt,
        last_input: None,
    }
}

pub struct ControllerReader {
    xinput: Option<XInputGetState>,
    winmm: Option<(JoyGetPosEx, JoyGetDevCapsW)>,
    slots: [Option<ControllerState>; 4],
    joy_slots: [Option<(u16, u32, ControllerState)>; 4],
    sony: Vec<SonyPad>,
    next_id: u32,
    next_scan: Option<Instant>,
    current: Option<u32>,
}

impl Default for ControllerReader {
    fn default() -> Self {
        Self::new()
    }
}

impl ControllerReader {
    pub fn new() -> Self {
        Self {
            xinput: load_xinput(),
            winmm: load_winmm_joy(),
            slots: [None; 4],
            joy_slots: [None; 4],
            sony: Vec::new(),
            next_id: 8,
            next_scan: None,
            current: None,
        }
    }

    pub fn poll(&mut self) -> Option<ControllerState> {
        let now = Instant::now();
        let scan = self.next_scan.is_none_or(|at| now >= at);
        if scan {
            self.next_scan = Some(now + RESCAN);
            for (path, model) in sony_devices() {
                if self.sony.iter().all(|pad| pad.path != path) {
                    self.sony.extend(SonyPad::open(self.next_id, path, model));
                    self.next_id += 1;
                }
            }
        }
        if let Some(get_state) = self.xinput {
            for (slot, state) in self.slots.iter_mut().enumerate() {
                if state.is_none() && !scan {
                    continue;
                }
                let mut read = XInputState::default();
                let connected = unsafe { get_state(slot as u32, &mut read) } == 0;
                *state = connected.then(|| noted(*state, from_xinput(read.pad), now));
            }
        }
        let any_xinput = self.slots.iter().any(Option::is_some);
        if any_xinput {
            self.joy_slots = [None; 4];
        } else if let Some((get_pos, get_caps)) = self.winmm {
            for (slot, entry) in self.joy_slots.iter_mut().enumerate() {
                if entry.is_none() && !scan {
                    continue;
                }
                let mut info = JoyInfoEx {
                    size: std::mem::size_of::<JoyInfoEx>() as u32,
                    flags: 0x00FF,
                    ..JoyInfoEx::default()
                };
                if unsafe { get_pos(slot as u32, &mut info) } != 0 {
                    *entry = None;
                    continue;
                }
                let (mid, num_buttons) = match *entry {
                    Some((m, b, _)) => (m, b),
                    None => {
                        let mut caps: JoyCapsW = unsafe { std::mem::zeroed() };
                        let ok = unsafe {
                            get_caps(slot, &mut caps, std::mem::size_of::<JoyCapsW>() as u32)
                        } == 0;
                        if ok { (caps.mid, caps.num_buttons) } else { (0, 10) }
                    }
                };
                if mid == 0x054C {
                    *entry = None;
                    continue;
                }
                let prev = entry.map(|(_, _, s)| s);
                *entry = Some((mid, num_buttons, noted(prev, from_joy(info, num_buttons), now)));
            }
        }
        self.sony.retain_mut(|pad| pad.read_latest(now));

        let xbox = self.slots.iter().enumerate().filter_map(|(i, s)| Some((i as u32, (*s)?)));
        let joy = self
            .joy_slots
            .iter()
            .enumerate()
            .filter_map(|(i, e)| Some((4 + i as u32, (*e)?.2)));
        let sony = self.sony.iter().filter_map(|pad| Some((pad.id, pad.state?)));
        let pads: Vec<(u32, ControllerState)> = xbox.chain(joy).chain(sony).collect();
        let picked = choose(self.current, &pads, now).map(|i| pads[i]);
        self.current = picked.map(|p| p.0);
        picked.map(|p| p.1)
    }
}

type HotkeyReader = Box<dyn FnMut(Option<ControllerState>) + Send>;

struct Shared {
    hotkeys: Option<HotkeyReader>,
    asked: Option<Instant>,
    running: bool,
    state: Option<ControllerState>,
    prev_buttons: u16,
    pressed_latch: u16,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    hotkeys: None,
    asked: None,
    running: false,
    state: None,
    prev_buttons: 0,
    pressed_latch: 0,
    wake: None,
});

pub fn register_wake_callback(cb: impl Fn() + Send + Sync + 'static) {
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    shared.wake = Some(Arc::new(cb));
}

fn update_shared_latch(shared: &mut Shared, state: Option<ControllerState>) -> bool {
    let changed = match (shared.state, state) {
        (None, None) => false,
        (Some(a), Some(b)) => a.differs_from(&b) || a.kind != b.kind || a.is_ps4 != b.is_ps4,
        _ => true,
    };
    let buttons = state.map_or(0, |s| s.buttons);
    shared.pressed_latch |= buttons & !shared.prev_buttons;
    shared.prev_buttons = buttons;
    shared.state = state;
    changed
}

pub fn poll_active_controller() -> Option<ControllerState> {
    poll_active_controller_with_rising().map(|(s, _)| s)
}

pub fn poll_active_controller_with_rising() -> Option<(ControllerState, u16)> {
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    shared.asked = Some(Instant::now());
    start_reader(&mut shared);
    let rising = std::mem::take(&mut shared.pressed_latch);
    shared.state.map(|s| (s, rising))
}

pub fn listen_for_hotkeys(handler: Option<HotkeyReader>) {
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(previous) = shared.hotkeys.as_mut() {
        previous(None);
    }
    shared.hotkeys = handler;
    if shared.hotkeys.is_some() {
        start_reader(&mut shared);
    }
}

fn start_reader(shared: &mut Shared) {
    if !shared.running {
        let started = std::thread::Builder::new()
            .name("controller".to_owned())
            .spawn(read_while_wanted);
        shared.running = started.is_ok();
    }
}

fn read_while_wanted() {
    let mut reader = ControllerReader::new();
    let mut last_device = None;
    loop {
        let state = reader.poll();
        let (wake, idle) = {
            let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
            let idle = shared.asked.is_none_or(|at| at.elapsed() > UNUSED);
            if idle && shared.hotkeys.is_none() {
                shared.running = false;
                shared.state = None;
                shared.prev_buttons = 0;
                shared.pressed_latch = 0;
                return;
            }
            let changed = update_shared_latch(&mut shared, state);
            if let Some(call) = shared.hotkeys.as_mut() {
                if reader.current != last_device {
                    call(None);
                }
                last_device = reader.current;
                call(state);
            }
            (if changed { shared.wake.clone() } else { None }, idle)
        };
        if let Some(cb) = wake {
            cb();
        }
        std::thread::sleep(Duration::from_millis(if state.is_none() {
            100
        } else if idle {
            8
        } else {
            4
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type S = ControllerState;

    fn report(length: usize, head: &[u8]) -> Vec<u8> {
        let mut data = head.to_vec();
        data.resize(length, 0);
        data
    }

    fn state(model: SonyModel, bluetooth: bool, data: &[u8]) -> ControllerState {
        match parse_sony(model, bluetooth, data) {
            Some(SonyReport::State(state)) => state,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_playstation_connection_reads_the_same() {
        use SonyModel::{DualSense, DualShock4, DualShock4Dongle};
        let old = [0xFF, 0x80, 0x80, 0x00, 0x21, 0x51, 0x00, 0xFF, 0x8C];
        let new = [0xFF, 0x80, 0x80, 0x00, 0xFF, 0x8C, 0x07, 0x21, 0x51, 0x00];
        let with = |head: &[u8], body: &[u8]| [head, body].concat();
        for (model, bluetooth, data) in [
            (DualShock4, false, report(64, &with(&[0x01], &old))),
            (DualShock4Dongle, false, report(64, &with(&[0x01], &old))),
            (DualShock4, true, report(547, &with(&[0x11, 0xC0, 0x00], &old))),
            (DualShock4, true, with(&[0x01], &old)),
            (DualSense, false, report(64, &with(&[0x01], &new))),
            (DualSense, true, report(78, &with(&[0x31, 0x10], &new))),
            (DualSense, true, report(78, &with(&[0x01], &old))),
        ] {
            let got = state(model, bluetooth, &data);
            assert_eq!((got.kind, got.is_ps4), (ControllerKind::PlayStation, model != DualSense));
            assert_eq!(got.buttons, S::SOUTH | S::UP | S::RIGHT | S::LB | S::BACK | S::L3, "{model:?} {bluetooth}");
            assert!(got.lx > 0.99 && got.ly.abs() < 0.01, "{got:?}");
            assert!(got.rx.abs() < 0.01 && got.ry > 0.99, "up must be positive: {got:?}");
            assert!(got.lt == 1.0 && (0.4..0.6).contains(&got.rt), "{got:?}");
        }
    }

    #[test]
    fn each_playstation_button_has_its_own_place() {
        let read = |first: u8, second: u8| {
            let data = report(64, &[0x01, 0x80, 0x80, 0x80, 0x80, first, second]);
            state(SonyModel::DualShock4, false, &data).buttons
        };
        assert_eq!(read(0x08, 0), 0);
        let hats = [S::UP, S::UP | S::RIGHT, S::RIGHT, S::RIGHT | S::DOWN, S::DOWN, S::DOWN | S::LEFT, S::LEFT, S::LEFT | S::UP];
        for (hat, wanted) in hats.into_iter().enumerate() {
            assert_eq!(read(hat as u8, 0), wanted, "{hat}");
        }
        for (bit, wanted) in [(0x18, S::WEST), (0x28, S::SOUTH), (0x48, S::EAST), (0x88, S::NORTH)] {
            assert_eq!(read(bit, 0), wanted);
        }
        for (bit, wanted) in [
            (0x01, S::LB), (0x02, S::RB), (0x04, 0), (0x08, 0),
            (0x10, S::BACK), (0x20, S::START), (0x40, S::L3), (0x80, S::R3),
        ] {
            assert_eq!(read(0x08, bit), wanted);
        }
    }

    #[test]
    fn a_short_or_unknown_report_is_ignored() {
        for model in [SonyModel::DualShock4, SonyModel::DualShock4Dongle, SonyModel::DualSense] {
            for bluetooth in [false, true] {
                for id in 0..=255 {
                    for length in 0..12 {
                        let data = report(length, &[id][..length.min(1)]);
                        let read = parse_sony(model, bluetooth, &data);
                        assert!(read.is_none() || length >= 10, "{model:?} {id} {length}");
                    }
                }
                assert_eq!(parse_sony(model, bluetooth, &report(78, &[0x05])), None);
            }
        }
        let mut dongle = report(64, &[0x01]);
        dongle[31] = 0x04;
        assert_eq!(parse_sony(SonyModel::DualShock4Dongle, false, &dongle), Some(SonyReport::Away));
        for (product, model) in [
            (0x05C4, SonyModel::DualShock4), (0x09CC, SonyModel::DualShock4), (0x0BA0, SonyModel::DualShock4Dongle),
            (0x0CE6, SonyModel::DualSense), (0x0DF2, SonyModel::DualSense),
        ] {
            assert_eq!(sony_model(0x054C, product), Some(model));
            assert_eq!(sony_model(0x045E, product), None);
        }
    }

    #[test]
    fn an_xbox_controller_is_read_through_windows() {
        assert_eq!((size_of::<XInputPad>(), size_of::<XInputState>()), (12, 16));
        let all = from_xinput(XInputPad { buttons: 0xF3FF, ..Default::default() });
        assert_eq!(all.buttons, (1 << 14) - 1);
        for (bit, wanted) in [(0x1000, S::SOUTH), (0x2000, S::EAST), (0x4000, S::WEST), (0x8000, S::NORTH), (0x0001, S::UP), (0x0040, S::L3)] {
            assert_eq!(from_xinput(XInputPad { buttons: bit, ..Default::default() }).buttons, wanted);
        }
        let pad = XInputPad { left_trigger: 255, right_trigger: 20, left: [-32768, 0], right: [3000, 32767], ..Default::default() };
        let got = from_xinput(pad);
        assert_eq!((got.lx, got.ly, got.lt, got.rt), (-1.0, 0.0, 1.0, 0.0));
        assert!(got.ry > 0.99 && got.kind == ControllerKind::Xbox);
    }

    #[test]
    fn a_resting_stick_is_still_and_a_pushed_one_reaches_the_edge() {
        assert_eq!(stick(0.1, -0.15), (0.0, 0.0));
        assert_eq!(stick(0.0, 1.0), (0.0, 1.0));
        let (x, _) = stick(STICK_DEADZONE + 0.01, 0.0);
        assert!(x > 0.0 && x < 0.02, "the stick jumps when it leaves the middle: {x}");
        for step in 0..360 {
            let (sin, cos) = (step as f32).to_radians().sin_cos();
            let (x, y) = stick(cos * 1.3, sin * 1.3);
            assert!((x.hypot(y) - 1.0).abs() < 0.001);
        }
        assert_eq!((trigger(0), trigger(25), trigger(255)), (0.0, 0.0, 1.0));
    }

    #[test]
    fn a_worn_stick_does_not_count_as_playing() {
        let start = Instant::now();
        let drift = S { lx: 0.1, ..S::default() };
        let first = noted(Some(drift), drift, start);
        assert_eq!(first.last_input, None);
        let later = start + Duration::from_secs(1);
        assert_eq!(noted(Some(first), S { lx: 0.11, ..first }, later).last_input, None);
        let slow = (0..20).fold(first, |s, i| noted(Some(s), S { lx: 0.1 + i as f32 * 0.005, ..s }, later));
        assert_eq!(slow.last_input, Some(later), "a slow push was never seen");
        let held = S { buttons: S::SOUTH, ..first };
        assert_eq!(noted(Some(held), held, later).last_input, Some(later));
    }

    #[test]
    fn the_controller_in_use_is_shown_and_a_copy_of_it_never_flickers() {
        let start = Instant::now() + Duration::from_secs(100);
        let used = |kind, ago_ms: Option<u64>| S {
            kind,
            last_input: ago_ms.map(|ms| start - Duration::from_millis(ms)),
            ..S::default()
        };
        let (xbox, sony) = (ControllerKind::Xbox, ControllerKind::PlayStation);
        let pick = |current, pads: &[(u32, ControllerState)]| choose(current, pads, start).map(|i| pads[i].0);
        assert_eq!(pick(None, &[]), None);
        assert_eq!(pick(None, &[(0, used(xbox, None)), (1, used(xbox, None))]), Some(0));
        assert_eq!(pick(Some(0), &[(0, used(xbox, Some(5000))), (1, used(xbox, Some(5)))]), Some(1));
        assert_eq!(pick(Some(0), &[(0, used(xbox, Some(900))), (1, used(xbox, Some(5)))]), Some(0));
        assert_eq!(pick(Some(1), &[(0, used(xbox, None)), (1, used(xbox, Some(9000)))]), Some(1));
        assert_eq!(pick(Some(7), &[(0, used(xbox, Some(9000)))]), Some(0));
        for ago in [0, 4, 500] {
            let both = [(0, used(xbox, Some(0))), (4, used(sony, Some(ago)))];
            assert_eq!([pick(Some(0), &both), pick(Some(4), &both), pick(None, &both)], [Some(4); 3]);
        }
        let resting = [(0, used(xbox, Some(0))), (4, used(sony, Some(60_000)))];
        assert_eq!(pick(Some(4), &resting), Some(0));
    }

    #[test]
    fn reading_works_with_or_without_a_controller() {
        assert!(load_xinput().is_some());
        let mut reader = ControllerReader::new();
        for _ in 0..3 {
            let _ = reader.poll();
        }
        let _ = poll_active_controller();
        assert!(SHARED.lock().unwrap().running);
    }

    #[test]
    fn short_press_and_release_between_polls_is_latched() {
        let mut shared = Shared {
            hotkeys: None,
            asked: Some(Instant::now()),
            running: true,
            state: None,
            prev_buttons: 0,
            pressed_latch: 0,
            wake: None,
        };
        let idle = S::default();
        let pressed = S { buttons: S::SOUTH, ..S::default() };
        update_shared_latch(&mut shared, Some(idle));
        update_shared_latch(&mut shared, Some(pressed));
        update_shared_latch(&mut shared, Some(idle));
        assert_eq!(shared.state.map(|s| s.buttons), Some(0));
        assert_eq!(shared.pressed_latch, S::SOUTH);
        let taken = std::mem::take(&mut shared.pressed_latch);
        assert_eq!(taken, S::SOUTH);
        assert_eq!(shared.pressed_latch, 0);
    }

    #[test]
    fn xbox_bluetooth_le_and_generic_joy_pads_are_parsed_cleanly() {
        assert_eq!(std::mem::size_of::<JoyInfoEx>(), 52);
        assert_eq!(std::mem::size_of::<JoyCapsW>(), 728);
        assert!(load_winmm_joy().is_some());

        let ble = from_joy(
            JoyInfoEx {
                x: 65535,
                y: 0,
                z: 32767,
                r: 65535,
                u: 65535,
                v: 32768,
                buttons: (1 << 0) | (1 << 3) | (1 << 6) | (1 << 11) | (1 << 13),
                pov: 4500,
                ..JoyInfoEx::default()
            },
            15,
        );
        assert_eq!(
            ble.buttons,
            S::SOUTH | S::WEST | S::LB | S::START | S::L3 | S::UP | S::RIGHT
        );
        assert!(ble.lx > 0.7 && ble.ly > 0.7 && ble.lx.hypot(ble.ly) > 0.99 && ble.ry < -0.99);
        assert!(ble.lt > 0.99 && ble.rt > 0.4);

        let generic = from_joy(
            JoyInfoEx {
                x: 32767,
                y: 32767,
                z: 32767,
                r: 32767,
                buttons: (1 << 2) | (1 << 3) | (1 << 5) | (1 << 9),
                pov: 65535,
                ..JoyInfoEx::default()
            },
            10,
        );
        assert_eq!(generic.buttons, S::WEST | S::NORTH | S::RB | S::R3);
        assert_eq!((generic.lx, generic.ly, generic.lt, generic.rt), (0.0, 0.0, 0.0, 0.0));
    }
}
