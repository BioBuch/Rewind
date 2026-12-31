use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::{Arc, Mutex, OnceLock};

use windows::core::{implement, Interface, GUID, HRESULT, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, waveInGetDevCapsW,
    waveInGetNumDevs, waveOutClose, waveOutGetDevCapsW, waveOutGetNumDevs, waveOutOpen,
    waveOutGetPosition, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader, waveOutWrite,
    ActivateAudioInterfaceAsync, AudioSessionStateActive, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, EDataFlow, ERole, PlaySoundW, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    CALLBACK_NULL, HWAVEOUT, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, SND_ASYNC, SND_MEMORY, SND_NODEFAULT,
    SND_SYNC, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX, WAVEHDR, WAVEINCAPSW,
    WAVEOUTCAPSW,
    WAVE_FORMAT_PCM, WHDR_DONE,
};
use windows::Win32::Media::{MMTIME, TIME_BYTES};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IAgileObject,
    IAgileObject_Impl, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject};

use crate::config::{AppConfig, CustomAudioTrack, MAX_CUSTOM_AUDIO_TRACKS};
use crate::game_detector::build_process_tree_roots;
use crate::push_to_talk::PUSH_TO_TALK;

#[link(name = "winmm")]
extern "system" {
    fn waveInMessage(hwi: usize, umsg: u32, dw1: usize, dw2: usize) -> u32;
    fn waveOutMessage(hwo: usize, umsg: u32, dw1: usize, dw2: usize) -> u32;
}
const DRV_QUERYFUNCTIONINSTANCEID: u32 = 0x0811;
const DRV_QUERYFUNCTIONINSTANCEIDSIZE: u32 = 0x0812;

use crate::ring_buffer::{EncodedPacket, PacketTrack};
use crate::win_ffi::{from_wide_slice, qpc_now_100ns, unix_now_secs};

pub fn audio_diag_log_path() -> std::path::PathBuf {
    crate::config::AppConfig::app_data_dir().join("audio_diag.log")
}

pub fn log_audio_diag(msg: &str) {
    crate::log::append_rotating(
        &audio_diag_log_path(),
        128 * 1024,
        &format!("[{}] {}\n", unix_now_secs(), msg),
    );
}

pub fn enumerate_output_devices() -> Vec<String> {
    let mut out = vec!["Default System Output".to_owned()];
    unsafe {
        let count = waveOutGetNumDevs();
        for idx in 0..count {
            let mut caps = WAVEOUTCAPSW::default();
            if waveOutGetDevCapsW(
                idx as usize,
                &mut caps,
                std::mem::size_of::<WAVEOUTCAPSW>() as u32,
            ) == 0
            {
                let pname = caps.szPname;
                let name = from_wide_slice(&pname).trim().to_owned();
                if !name.is_empty() && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

pub fn enumerate_input_devices() -> Vec<String> {
    let mut out = vec!["Default Input Device".to_owned()];
    unsafe {
        let count = waveInGetNumDevs();
        for idx in 0..count {
            let mut caps = WAVEINCAPSW::default();
            if waveInGetDevCapsW(
                idx as usize,
                &mut caps,
                std::mem::size_of::<WAVEINCAPSW>() as u32,
            ) == 0
            {
                let pname = caps.szPname;
                let name = from_wide_slice(&pname).trim().to_owned();
                if !name.is_empty() && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

pub(crate) fn pcm_48k_format(channels: u16) -> WAVEFORMATEX {
    let ch = channels.max(1);
    let block_align = ch * 2;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: ch,
        nSamplesPerSec: 48_000,
        nAvgBytesPerSec: 48_000 * (block_align as u32),
        nBlockAlign: block_align,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

fn f32_48k_stereo_format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT_TAG,
        nChannels: 2,
        nSamplesPerSec: 48_000,
        nAvgBytesPerSec: 48_000 * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

#[repr(C)]
struct RawBlobPropVariant {
    vt: u16,
    w1: u16,
    w2: u16,
    w3: u16,
    cb_size: u32,
    pad: u32,
    blob_ptr: *mut u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveAudioSession {
    pub root_pid: u32,
    pub exe_name: String,
    pub active: bool,
    pub ancestors: Vec<u32>,
}

pub fn enumerate_active_audio_sessions() -> Vec<ActiveAudioSession> {
    unsafe {
        let com_guard = ComInitGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            drop(com_guard);
            return Vec::new();
        };
        let dev = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .or_else(|_| enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia))
            .ok();
        let Some(dev) = dev else {
            drop(com_guard);
            return Vec::new();
        };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            drop(com_guard);
            return Vec::new();
        };
        let Ok(session_enum) = mgr.GetSessionEnumerator() else {
            drop(com_guard);
            return Vec::new();
        };
        let Ok(count) = session_enum.GetCount() else {
            drop(com_guard);
            return Vec::new();
        };
        let self_pid = std::process::id();
        let mut raw: Vec<(u32, bool)> = Vec::with_capacity(count as usize);
        let mut pids: Vec<u32> = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(ctrl) = session_enum.GetSession(i) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(pid) = ctrl2.GetProcessId() else {
                continue;
            };
            if pid == 0 || pid == self_pid {
                continue;
            }
            let active = ctrl
                .GetState()
                .map(|st| st == AudioSessionStateActive)
                .unwrap_or(false);
            raw.push((pid, active));
            if !pids.contains(&pid) {
                pids.push(pid);
            }
        }
        let resolved = build_process_tree_roots(&pids);
        let mut out = Vec::with_capacity(raw.len());
        for (pid, active) in raw {
            if let Some((_, exe_name, root_pid, ancestors)) = resolved.iter().find(|r| r.0 == pid) {
                out.push(ActiveAudioSession {
                    root_pid: *root_pid,
                    exe_name: exe_name.clone(),
                    active,
                    ancestors: ancestors.clone(),
                });
            }
        }
        drop(com_guard);
        out
    }
}

fn is_self_audio_exe(exe: &str) -> bool {
    exe.eq_ignore_ascii_case("rewind.exe") || exe.eq_ignore_ascii_case("rewind-daemon.exe")
}

pub fn enumerate_active_audio_apps() -> Vec<String> {
    let sessions = enumerate_active_audio_sessions();
    let mut apps: Vec<String> = Vec::with_capacity(sessions.len());
    for s in sessions {
        if !is_self_audio_exe(&s.exe_name)
            && !apps.iter().any(|a| a.eq_ignore_ascii_case(&s.exe_name))
        {
            apps.push(s.exe_name);
        }
    }
    apps.sort_by_key(|a| a.to_ascii_lowercase());
    apps
}

struct SendAudioClient(Option<IAudioClient>);
unsafe impl Send for SendAudioClient {}

struct EventHandleGuard(HANDLE);
unsafe impl Send for EventHandleGuard {}
unsafe impl Sync for EventHandleGuard {}
impl Drop for EventHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct LoopbackActivateHandler {
    event: Arc<EventHandleGuard>,
    result: Arc<Mutex<SendAudioClient>>,
}

impl IAgileObject_Impl for LoopbackActivateHandler_Impl {}

impl IActivateAudioInterfaceCompletionHandler_Impl for LoopbackActivateHandler_Impl {
    fn ActivateCompleted(
        &self,
        activateoperation: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        if let Some(op) = activateoperation {
            unsafe {
                let mut hr = HRESULT(0);
                let mut unk = None;
                if op.GetActivateResult(&mut hr, &mut unk).is_ok() && hr.is_ok() {
                    if let Some(u) = unk {
                        if let Ok(client) = u.cast::<IAudioClient>() {
                            if let Ok(mut g) = self.result.lock() {
                                g.0 = Some(client);
                            }
                        }
                    }
                }
            }
        }
        unsafe {
            let _ = SetEvent(self.event.0);
        }
        Ok(())
    }
}

unsafe fn resolve_wavein_endpoint_id(device_hint: &str) -> Option<Vec<u16>> {
    let hint = device_hint.trim().to_ascii_lowercase();
    let count = waveInGetNumDevs();
    let mut best_idx: Option<u32> = None;
    let mut mic_fallback_idx: Option<u32> = None;

    for idx in 0..count {
        let mut caps = WAVEINCAPSW::default();
        if waveInGetDevCapsW(
            idx as usize,
            &mut caps,
            std::mem::size_of::<WAVEINCAPSW>() as u32,
        ) == 0
        {
            let pname = caps.szPname;
            let name = from_wide_slice(&pname).trim().to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            if mic_fallback_idx.is_none() && name.contains("microphone") {
                mic_fallback_idx = Some(idx);
            }
            if !hint.is_empty() && hint != "default input device"
                && (name == hint || name.contains(&hint) || hint.contains(&name)) {
                    best_idx = Some(idx);
                    break;
                }
        }
    }

    let chosen = if hint.is_empty() || hint == "default input device" {
        mic_fallback_idx?
    } else {
        best_idx?
    };
    let mut cb_bytes: u32 = 0;
    if waveInMessage(
        chosen as usize,
        DRV_QUERYFUNCTIONINSTANCEIDSIZE,
        (&mut cb_bytes as *mut u32) as usize,
        0,
    ) != 0
        || cb_bytes < 2
    {
        return None;
    }
    let wchar_len = (cb_bytes as usize).div_ceil(2);
    let mut buf = vec![0_u16; wchar_len.max(1)];
    if waveInMessage(
        chosen as usize,
        DRV_QUERYFUNCTIONINSTANCEID,
        buf.as_mut_ptr() as usize,
        buf.len() * 2,
    ) != 0
    {
        return None;
    }
    if *buf.last().unwrap_or(&1) != 0 {
        buf.push(0);
    }
    Some(buf)
}

unsafe fn resolve_waveout_endpoint_id(device_hint: &str) -> Option<Vec<u16>> {
    let hint = device_hint.trim().to_ascii_lowercase();
    if hint.is_empty() || hint == "default system output" {
        return None;
    }
    let count = waveOutGetNumDevs();
    let mut best_idx: Option<u32> = None;
    for idx in 0..count {
        let mut caps = WAVEOUTCAPSW::default();
        if waveOutGetDevCapsW(
            idx as usize,
            &mut caps,
            std::mem::size_of::<WAVEOUTCAPSW>() as u32,
        ) == 0
        {
            let pname = caps.szPname;
            let name = from_wide_slice(&pname).trim().to_ascii_lowercase();
            if !name.is_empty() && (name == hint || name.contains(&hint) || hint.contains(&name)) {
                best_idx = Some(idx);
                break;
            }
        }
    }
    let chosen = best_idx?;
    let mut cb_bytes: u32 = 0;
    if waveOutMessage(
        chosen as usize,
        DRV_QUERYFUNCTIONINSTANCEIDSIZE,
        (&mut cb_bytes as *mut u32) as usize,
        0,
    ) != 0
        || cb_bytes < 2
    {
        return None;
    }
    let wchar_len = (cb_bytes as usize).div_ceil(2);
    let mut buf = vec![0_u16; wchar_len.max(1)];
    if waveOutMessage(
        chosen as usize,
        DRV_QUERYFUNCTIONINSTANCEID,
        buf.as_mut_ptr() as usize,
        buf.len() * 2,
    ) != 0
    {
        return None;
    }
    if *buf.last().unwrap_or(&1) != 0 {
        buf.push(0);
    }
    Some(buf)
}

#[derive(Debug, Clone, Copy)]
struct CaptureFormat {
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    is_float: bool,
}

impl CaptureFormat {
    const fn pcm_48k(channels: u16) -> Self {
        Self {
            channels,
            sample_rate: 48_000,
            bits_per_sample: 16,
            is_float: false,
        }
    }
}

const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;

unsafe fn parse_wave_format(fmt: *const WAVEFORMATEX) -> Option<CaptureFormat> {
    if fmt.is_null() {
        return None;
    }
    let wf = &*fmt;
    let tag = wf.wFormatTag;
    let channels = wf.nChannels.max(1);
    let sample_rate = wf.nSamplesPerSec.max(8_000);
    let bits_per_sample = wf.wBitsPerSample.max(8);
    let is_float = if tag == WAVE_FORMAT_IEEE_FLOAT_TAG {
        true
    } else if tag == WAVE_FORMAT_EXTENSIBLE_TAG && wf.cbSize >= 22 {
        let sub_ptr = (fmt as *const u8).add(24) as *const GUID;
        let sub = std::ptr::read_unaligned(sub_ptr);
        sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
    } else {
        false
    };
    Some(CaptureFormat {
        channels,
        sample_rate,
        bits_per_sample,
        is_float,
    })
}

struct ComInitGuard(bool);

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

#[derive(Default)]
struct StreamResampler {
    phase_num: u64,
    prev_sample: [f32; 2],
    lp_state: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum MicMirrorMode {
    #[default]
    Stereo,
    LeftToRight,
    RightToLeft,
}

#[derive(Default)]
struct MicChannelMirror {
    mode: MicMirrorMode,
    pending_mode: MicMirrorMode,
    pending_streak: u8,
    blend_l_to_r: f32,
    blend_r_to_l: f32,
}

impl MicChannelMirror {
    fn step_toward(cur: f32, target: f32, step: f32) -> f32 {
        if cur < target {
            (cur + step).min(target)
        } else if cur > target {
            (cur - step).max(target)
        } else {
            cur
        }
    }

    fn note_candidate(&mut self, want: MicMirrorMode, threshold: u8) {
        if self.pending_mode == want {
            self.pending_streak = self.pending_streak.saturating_add(1);
        } else {
            self.pending_mode = want;
            self.pending_streak = 1;
        }
        if self.pending_streak >= threshold {
            self.mode = want;
            self.pending_streak = 0;
        }
    }

    fn update_mode(&mut self, peak_l: i32, peak_r: i32) {
        const ACTIVE_PEAK: i32 = 320;
        const ONE_SIDED_RATIO: i32 = 16;
        const STEREO_RETURN_RATIO: i32 = 8;
        const ENTER_STREAK: u8 = 3;
        const EXIT_STREAK: u8 = 5;

        if peak_l < ACTIVE_PEAK && peak_r < ACTIVE_PEAK {
            self.pending_streak = 0;
            return;
        }

        if peak_l >= ACTIVE_PEAK && peak_r.saturating_mul(ONE_SIDED_RATIO) <= peak_l {
            if self.mode == MicMirrorMode::LeftToRight {
                self.pending_streak = 0;
            } else if peak_r == 0 && self.mode == MicMirrorMode::Stereo {
                self.mode = MicMirrorMode::LeftToRight;
                self.pending_streak = 0;
            } else {
                self.note_candidate(MicMirrorMode::LeftToRight, ENTER_STREAK);
            }
            return;
        }

        if peak_r >= ACTIVE_PEAK && peak_l.saturating_mul(ONE_SIDED_RATIO) <= peak_r {
            if self.mode == MicMirrorMode::RightToLeft {
                self.pending_streak = 0;
            } else if peak_l == 0 && self.mode == MicMirrorMode::Stereo {
                self.mode = MicMirrorMode::RightToLeft;
                self.pending_streak = 0;
            } else {
                self.note_candidate(MicMirrorMode::RightToLeft, ENTER_STREAK);
            }
            return;
        }

        match self.mode {
            MicMirrorMode::Stereo => {
                self.pending_streak = 0;
            }
            MicMirrorMode::LeftToRight => {
                if peak_r >= ACTIVE_PEAK && peak_r.saturating_mul(STEREO_RETURN_RATIO) > peak_l {
                    self.note_candidate(MicMirrorMode::Stereo, EXIT_STREAK);
                } else {
                    self.pending_streak = 0;
                }
            }
            MicMirrorMode::RightToLeft => {
                if peak_l >= ACTIVE_PEAK && peak_l.saturating_mul(STEREO_RETURN_RATIO) > peak_r {
                    self.note_candidate(MicMirrorMode::Stereo, EXIT_STREAK);
                } else {
                    self.pending_streak = 0;
                }
            }
        }
    }

    fn process(&mut self, out: &mut [u8]) {
        const WINDOW_BYTES: usize = 480 * 4;
        const RAMP_STEP: f32 = 1.0 / 1920.0;

        for chunk in out.chunks_mut(WINDOW_BYTES) {
            let mut peak_l = 0_i32;
            let mut peak_r = 0_i32;
            for stereo in chunk.as_chunks::<4>().0 {
                peak_l = peak_l.max(i32::from(i16::from_le_bytes([stereo[0], stereo[1]])).abs());
                peak_r = peak_r.max(i32::from(i16::from_le_bytes([stereo[2], stereo[3]])).abs());
            }
            self.update_mode(peak_l, peak_r);

            let target_lr = if self.mode == MicMirrorMode::LeftToRight { 1.0 } else { 0.0 };
            let target_rl = if self.mode == MicMirrorMode::RightToLeft { 1.0 } else { 0.0 };

            if self.blend_l_to_r == 0.0
                && target_lr == 0.0
                && self.blend_r_to_l == 0.0
                && target_rl == 0.0
            {
                continue;
            }
            if self.blend_l_to_r == 1.0 && target_lr == 1.0 && self.blend_r_to_l == 0.0 {
                for stereo in chunk.as_chunks_mut::<4>().0 {
                    stereo[2] = stereo[0];
                    stereo[3] = stereo[1];
                }
                continue;
            }
            if self.blend_r_to_l == 1.0 && target_rl == 1.0 && self.blend_l_to_r == 0.0 {
                for stereo in chunk.as_chunks_mut::<4>().0 {
                    stereo[0] = stereo[2];
                    stereo[1] = stereo[3];
                }
                continue;
            }

            for stereo in chunk.as_chunks_mut::<4>().0 {
                self.blend_l_to_r = Self::step_toward(self.blend_l_to_r, target_lr, RAMP_STEP);
                self.blend_r_to_l = Self::step_toward(self.blend_r_to_l, target_rl, RAMP_STEP);
                let l = f32::from(i16::from_le_bytes([stereo[0], stereo[1]]));
                let r = f32::from(i16::from_le_bytes([stereo[2], stereo[3]]));
                let out_l = (l * (1.0 - self.blend_r_to_l) + r * self.blend_r_to_l)
                    .round()
                    .clamp(-32768.0, 32767.0) as i16;
                let out_r = (r * (1.0 - self.blend_l_to_r) + l * self.blend_l_to_r)
                    .round()
                    .clamp(-32768.0, 32767.0) as i16;
                let lb = out_l.to_le_bytes();
                let rb = out_r.to_le_bytes();
                stereo[0] = lb[0];
                stereo[1] = lb[1];
                stereo[2] = rb[0];
                stereo[3] = rb[1];
            }
        }
    }
}

unsafe fn endpoint_id(dev: &IMMDevice) -> Option<String> {
    let id = dev.GetId().ok()?;
    if id.is_null() {
        return None;
    }
    let text = id.to_string().ok();
    CoTaskMemFree(Some(id.0.cast()));
    text
}

fn default_endpoint_id(flow: EDataFlow, role: ERole) -> Option<String> {
    unsafe {
        let _com = ComInitGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        endpoint_id(&enumerator.GetDefaultAudioEndpoint(flow, role).ok()?)
    }
}

fn default_switched(opened_with: Option<&str>, current: impl FnOnce() -> Option<String>) -> bool {
    opened_with.is_some_and(|old| current().is_some_and(|now| now != old))
}

fn sound_state(frames: u64, peak: i32) -> &'static str {
    match (frames, peak) {
        (0, _) => "no packets",
        (_, 0) => "silent",
        _ => "sound",
    }
}

pub struct WasapiTrackStream {
    audio_client: std::mem::ManuallyDrop<IAudioClient>,
    capture_client: std::mem::ManuallyDrop<IAudioCaptureClient>,
    track: PacketTrack,
    fmt: CaptureFormat,
    last_packet_qpc: i64,
    pub device_lost: bool,
    com_initialized: bool,
    event_handle: Option<HANDLE>,
    scratch_pcm: Vec<u8>,
    pending_pcm: Vec<u8>,
    resampler: StreamResampler,
    mic_mirror: MicChannelMirror,
    diag_frames_total: u64,
    diag_frames_silent: u64,
    diag_peak_pcm: i32,
    diag_last_log: std::time::Instant,
    diag_state: &'static str,
    default_at_open: Option<String>,
}

impl WasapiTrackStream {
    pub fn event_handle(&self) -> Option<HANDLE> {
        self.event_handle
    }

    pub fn open_process_loopback(
        target_pid: u32,
        include_tree: bool,
        track: PacketTrack,
    ) -> Option<Self> {
        if target_pid == 0 {
            return None;
        }
        unsafe {
            let mut com_guard = ComInitGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
            let Ok(done_event) = CreateEventW(None, false, false, None) else {
                return None;
            };
            let done_event = Arc::new(EventHandleGuard(done_event));
            let result_slot: Arc<Mutex<SendAudioClient>> =
                Arc::new(Mutex::new(SendAudioClient(None)));
            let handler_impl = LoopbackActivateHandler {
                event: done_event.clone(),
                result: result_slot.clone(),
            };
            let handler: IActivateAudioInterfaceCompletionHandler = handler_impl.into();
            let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
                ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                    ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                        TargetProcessId: target_pid,
                        ProcessLoopbackMode: if include_tree {
                            PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
                        } else {
                            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                        },
                    },
                },
            };
            let pv = RawBlobPropVariant {
                vt: 65,
                w1: 0,
                w2: 0,
                w3: 0,
                cb_size: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                pad: 0,
                blob_ptr: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS).cast(),
            };
            let op_res = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some((&pv as *const RawBlobPropVariant).cast::<PROPVARIANT>()),
                &handler,
            );
            let Ok(op) = op_res else {
                log_audio_diag(&format!(
                    "process_loopback ActivateAudioInterfaceAsync failed pid={target_pid} include={include_tree}"
                ));
                return None;
            };
            let wait_res = WaitForSingleObject(done_event.0, 3_000);
            drop(op);
            if wait_res != WAIT_OBJECT_0 {
                log_audio_diag(&format!(
                    "process_loopback activation timeout pid={target_pid} include={include_tree}"
                ));
                return None;
            }
            let Some(client) = result_slot.lock().ok().and_then(|mut g| g.0.take()) else {
                log_audio_diag(&format!(
                    "process_loopback activation returned no IAudioClient pid={target_pid} include={include_tree}"
                ));
                return None;
            };

            let fmt = f32_48k_stereo_format();
            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            let init_res = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &fmt, None);
            if let Err(e) = init_res {
                log_audio_diag(&format!(
                    "process_loopback Initialize failed pid={target_pid} include={include_tree} err={e}"
                ));
                return None;
            }
            let Ok(audio_event) = CreateEventW(None, false, false, None) else {
                return None;
            };
            if let Err(e) = client.SetEventHandle(audio_event) {
                let _ = CloseHandle(audio_event);
                log_audio_diag(&format!(
                    "process_loopback SetEventHandle failed pid={target_pid} err={e}"
                ));
                return None;
            }
            let Ok(capture_client) = client.GetService::<IAudioCaptureClient>() else {
                let _ = CloseHandle(audio_event);
                return None;
            };
            if let Err(e) = client.Start() {
                let _ = CloseHandle(audio_event);
                log_audio_diag(&format!(
                    "process_loopback Start failed pid={target_pid} err={e}"
                ));
                return None;
            }
            let com_init = com_guard.0;
            com_guard.0 = false;
            log_audio_diag(&format!(
                "process_loopback active pid={target_pid} include={include_tree} track={track:?}"
            ));
            Some(Self {
                audio_client: std::mem::ManuallyDrop::new(client),
                capture_client: std::mem::ManuallyDrop::new(capture_client),
                track,
                fmt: CaptureFormat {
                    channels: 2,
                    sample_rate: 48_000,
                    bits_per_sample: 32,
                    is_float: true,
                },
                last_packet_qpc: 0,
                device_lost: false,
                com_initialized: com_init,
                event_handle: Some(audio_event),
                scratch_pcm: Vec::with_capacity(65_536),
                pending_pcm: Vec::with_capacity(65_536),
                resampler: StreamResampler::default(),
                mic_mirror: MicChannelMirror::default(),
                diag_frames_total: 0,
                diag_frames_silent: 0,
                diag_peak_pcm: 0,
                diag_last_log: std::time::Instant::now(),
                diag_state: "",
                default_at_open: None,
            })
        }
    }

    unsafe fn try_init_loopback_device(dev: &IMMDevice, role_label: &str) -> Option<Self> {
        let dev_id = endpoint_id(dev).unwrap_or_else(|| "<unknown>".to_owned());

        if let Ok(client) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) {
            if let Ok(mix_fmt) = client.GetMixFormat() {
                let parsed = parse_wave_format(mix_fmt);
                let init_res = client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    2_000_000,
                    0,
                    mix_fmt,
                    None,
                );
                CoTaskMemFree(Some(mix_fmt.cast()));
                log_audio_diag(&format!(
                    "loopback native init role={role_label} id={dev_id} fmt={parsed:?} res={init_res:?}"
                ));
                if init_res.is_ok() {
                    if let Some(cap_fmt) = parsed {
                        if let Ok(capture_client) = client.GetService::<IAudioCaptureClient>() {
                            if client.Start().is_ok() {
                                return Some(Self {
                                    audio_client: std::mem::ManuallyDrop::new(client),
                                    capture_client: std::mem::ManuallyDrop::new(capture_client),
                                    track: PacketTrack::GameAudio,
                                    fmt: cap_fmt,
                                    last_packet_qpc: 0,
                                    device_lost: false,
                                    com_initialized: false,
                                    event_handle: None,
                                    scratch_pcm: Vec::with_capacity(65_536),
                                    pending_pcm: Vec::with_capacity(65_536),
                resampler: StreamResampler::default(),
                                    mic_mirror: MicChannelMirror::default(),
                                    diag_frames_total: 0,
                                    diag_frames_silent: 0,
                                    diag_peak_pcm: 0,
                                    diag_last_log: std::time::Instant::now(),
                                    diag_state: "",
                                    default_at_open: None,
                                });
                            }
                        }
                    }
                }
            }
        }

        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
        let fmt = pcm_48k_format(2);
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let fb_res = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &fmt, None);
        log_audio_diag(&format!(
            "loopback autoconvert init role={role_label} id={dev_id} res={fb_res:?}"
        ));
        fb_res.ok()?;
        let capture_client: IAudioCaptureClient = client.GetService().ok()?;
        client.Start().ok()?;

        Some(Self {
            audio_client: std::mem::ManuallyDrop::new(client),
            capture_client: std::mem::ManuallyDrop::new(capture_client),
            track: PacketTrack::GameAudio,
            fmt: CaptureFormat::pcm_48k(2),
            last_packet_qpc: 0,
            device_lost: false,
            com_initialized: false,
            event_handle: None,
            scratch_pcm: Vec::with_capacity(65_536),
            pending_pcm: Vec::with_capacity(65_536),
            resampler: StreamResampler::default(),
            mic_mirror: MicChannelMirror::default(),
            diag_frames_total: 0,
            diag_frames_silent: 0,
            diag_peak_pcm: 0,
            diag_last_log: std::time::Instant::now(),
            diag_state: "",
            default_at_open: None,
        })
    }

    pub fn open_loopback(device_hint: &str) -> Option<Self> {
        unsafe {
            let mut com_guard = ComInitGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let trimmed = device_hint.trim();
            log_audio_diag(&format!(
                "open_loopback hint=\"{trimmed}\" outputs={:?}",
                enumerate_output_devices()
            ));
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("Default System Output") {
                if let Some(dev) = resolve_waveout_endpoint_id(trimmed)
                    .and_then(|id| enumerator.GetDevice(PCWSTR(id.as_ptr())).ok())
                {
                    if let Some(mut stream) = Self::try_init_loopback_device(&dev, "hint") {
                        stream.com_initialized = com_guard.0;
                        com_guard.0 = false;
                        return Some(stream);
                    }
                } else {
                    log_audio_diag(&format!("open_loopback hint \"{trimmed}\" failed waveOut resolution"));
                }
            }
            let default_id = default_endpoint_id(eRender, eConsole).unwrap_or_default();
            for (role, label) in [
                (eConsole, "eConsole"),
                (eMultimedia, "eMultimedia"),
                (eCommunications, "eCommunications"),
            ] {
                if let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, role) {
                    if let Some(mut stream) = Self::try_init_loopback_device(&dev, label) {
                        stream.default_at_open = Some(default_id);
                        stream.com_initialized = com_guard.0;
                        com_guard.0 = false;
                        return Some(stream);
                    }
                }
            }
            None
        }
    }

    pub fn open_microphone(device_hint: &str) -> Option<Self> {
        unsafe {
            let mut com_guard = ComInitGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let trimmed = device_hint.trim();
            let dev: Option<IMMDevice> = if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("Default Input Device") {
                resolve_wavein_endpoint_id(trimmed)
                    .and_then(|id| enumerator.GetDevice(PCWSTR(id.as_ptr())).ok())
            } else {
                None
            };
            let default_id = default_endpoint_id(eCapture, eMultimedia).unwrap_or_default();
            let mut uses_default = dev.is_none();
            let dev = dev
                .or_else(|| enumerator.GetDefaultAudioEndpoint(eCapture, eMultimedia).ok())
                .or_else(|| enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications).ok())
                .or_else(|| {
                    resolve_wavein_endpoint_id("Microphone")
                        .and_then(|id| enumerator.GetDevice(PCWSTR(id.as_ptr())).ok())
                })?;

            let mut active_dev = dev.clone();
            let mut client: IAudioClient = active_dev.Activate(CLSCTX_ALL, None).ok().or_else(|| {
                let fallback = resolve_wavein_endpoint_id("Microphone")
                    .and_then(|id| enumerator.GetDevice(PCWSTR(id.as_ptr())).ok())?;
                let c = fallback.Activate(CLSCTX_ALL, None).ok()?;
                active_dev = fallback;
                uses_default = true;
                Some(c)
            })?;

            let mut native_ch = 2_u16;
            if let Ok(mix_fmt) = client.GetMixFormat() {
                if !mix_fmt.is_null() {
                    native_ch = (*mix_fmt).nChannels.max(1);
                    CoTaskMemFree(Some(mix_fmt.cast()));
                }
            }

            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            let first_ch = if native_ch == 1 { 1 } else { 2 };
            let second_ch = if first_ch == 1 { 2 } else { 1 };

            let mut chosen_ch = first_ch;
            if client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    2_000_000,
                    0,
                    &pcm_48k_format(first_ch),
                    None,
                )
                .is_err()
            {
                client = active_dev.Activate(CLSCTX_ALL, None).ok()?;
                client
                    .Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        flags,
                        2_000_000,
                        0,
                        &pcm_48k_format(second_ch),
                        None,
                    )
                    .ok()?;
                chosen_ch = second_ch;
            }

            let capture_client: IAudioCaptureClient = client.GetService().ok()?;
            client.Start().ok()?;

            Some(Self {
                audio_client: std::mem::ManuallyDrop::new(client),
                capture_client: std::mem::ManuallyDrop::new(capture_client),
                track: PacketTrack::MicAudio,
                fmt: CaptureFormat::pcm_48k(chosen_ch),
                last_packet_qpc: 0,
                device_lost: false,
                com_initialized: {
                    let v = com_guard.0;
                    com_guard.0 = false;
                    v
                },
                event_handle: None,
                scratch_pcm: Vec::with_capacity(65_536),
                pending_pcm: Vec::with_capacity(65_536),
                resampler: StreamResampler::default(),
                mic_mirror: MicChannelMirror::default(),
                diag_frames_total: 0,
                diag_frames_silent: 0,
                diag_peak_pcm: 0,
                diag_last_log: std::time::Instant::now(),
                diag_state: "",
                default_at_open: uses_default.then_some(default_id),
            })
        }
    }

    pub fn drain_packets(&mut self, volume_pct: u32, muted: bool) -> Vec<EncodedPacket> {
        unsafe {
            match self.capture_client.GetNextPacketSize() {
                Ok(0) => {
                    if !self.device_lost
                        && self.diag_last_log.elapsed() < std::time::Duration::from_secs(10)
                    {
                        return Vec::new();
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    self.device_lost = true;
                    return Vec::new();
                }
            }
        }

        let mut raw_chunks: Vec<(Vec<u8>, i64)> = Vec::new();
        let gain = if muted { 0.0 } else { (volume_pct.min(100) as f32) / 100.0 };
        let fmt = self.fmt;
        let ch = fmt.channels.max(1) as usize;

        unsafe {
            loop {
                let Ok(pkt_frames) = self.capture_client.GetNextPacketSize() else {
                    self.device_lost = true;
                    break;
                };
                if pkt_frames == 0 {
                    break;
                }
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames = 0_u32;
                let mut flags = 0_u32;
                if self
                    .capture_client
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                    .is_err()
                {
                    self.device_lost = true;
                    break;
                }

                if muted {
                    let _ = self.capture_client.ReleaseBuffer(num_frames);
                    continue;
                }

                let frames = num_frames as usize;
                let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null();
                let (pcm, out_frames) = if frames == 0 {
                    (Vec::new(), 0)
                } else if silent {
                    let out_f = if fmt.sample_rate == 48_000 {
                        frames
                    } else {
                        ((frames as u64 * 48_000 + (fmt.sample_rate as u64 / 2))
                            / fmt.sample_rate.max(1) as u64)
                            .max(1) as usize
                    };
                    (vec![0_u8; out_f * 4], out_f)
                } else if fmt.sample_rate == 48_000 && !fmt.is_float && fmt.bits_per_sample == 16 && (ch == 1 || ch == 2) {
                    let out = if ch == 1 {
                        let src_bytes = std::slice::from_raw_parts(data_ptr, frames * 2);
                        let mut out = Vec::with_capacity(frames * 4);
                        for s_bytes in src_bytes.as_chunks::<2>().0 {
                            let raw = i16::from_le_bytes([s_bytes[0], s_bytes[1]]);
                            let scaled = ((raw as f32) * gain).clamp(-32768.0, 32767.0) as i16;
                            let b = scaled.to_le_bytes();
                            out.extend_from_slice(&b);
                            out.extend_from_slice(&b);
                        }
                        out
                    } else {
                        let src_bytes = std::slice::from_raw_parts(data_ptr, frames * 4);
                        let mut out = Vec::with_capacity(frames * 4);
                        for frame in src_bytes.as_chunks::<4>().0 {
                            let l_raw = i16::from_le_bytes([frame[0], frame[1]]);
                            let r_raw = i16::from_le_bytes([frame[2], frame[3]]);
                            let l = ((l_raw as f32) * gain).clamp(-32768.0, 32767.0) as i16;
                            let r = ((r_raw as f32) * gain).clamp(-32768.0, 32767.0) as i16;
                            out.extend_from_slice(&l.to_le_bytes());
                            out.extend_from_slice(&r.to_le_bytes());
                        }
                        if self.track == PacketTrack::MicAudio {
                            self.mic_mirror.process(&mut out);
                        }
                        out
                    };
                    (out, frames)
                } else if fmt.sample_rate == 48_000
                    && fmt.is_float
                    && fmt.bits_per_sample == 32
                    && (ch == 1 || ch == 2)
                {
                    let src_bytes =
                        std::slice::from_raw_parts(data_ptr, frames * 4 * ch);
                    let mut out = convert_48k_float_stereo_i16(src_bytes, ch, gain);
                    if self.track == PacketTrack::MicAudio && ch == 2 {
                        self.mic_mirror.process(&mut out);
                    }
                    (out, frames)
                } else {
                    let bytes_per_sample = (fmt.bits_per_sample as usize / 8).max(1);
                    let frame_bytes = ch * bytes_per_sample;
                    let src_bytes = std::slice::from_raw_parts(data_ptr, frames * frame_bytes);
                    let mut out = convert_raw_to_48k_stereo_i16(src_bytes, fmt, gain, &mut self.resampler);
                    if self.track == PacketTrack::MicAudio && ch >= 2 {
                        self.mic_mirror.process(&mut out);
                    }
                    let out_f = out.len() / 4;
                    (out, out_f)
                };

                let _ = self.capture_client.ReleaseBuffer(num_frames);

                if !pcm.is_empty() && out_frames > 0 {
                    self.diag_frames_total += out_frames as u64;
                    if silent {
                        self.diag_frames_silent += out_frames as u64;
                    } else {
                        for pair in pcm.as_chunks::<2>().0 {
                            let s = i16::from_le_bytes([pair[0], pair[1]]) as i32;
                            self.diag_peak_pcm = self.diag_peak_pcm.max(s.abs());
                        }
                    }
                    let dur_100ns = (((out_frames as i64) * 10_000_000 + 24_000) / 48_000).max(1);
                    raw_chunks.push((pcm, dur_100ns));
                }
            }
        }

        if self.device_lost || self.diag_last_log.elapsed() >= std::time::Duration::from_secs(10) {
            if self.diag_frames_total > 0 || self.device_lost {
                log_audio_diag(&format!(
                    "stream {:?}: frames={} silent_flag={} peak_i16={} device_lost={}",
                    self.track,
                    self.diag_frames_total,
                    self.diag_frames_silent,
                    self.diag_peak_pcm,
                    self.device_lost
                ));
            }
            self.diag_frames_total = 0;
            self.diag_frames_silent = 0;
            self.diag_peak_pcm = 0;
            self.diag_last_log = std::time::Instant::now();
        }

        if muted {
            self.last_packet_qpc = 0;
            return Vec::new();
        }

        let mut packets = Vec::with_capacity(raw_chunks.len());
        if !raw_chunks.is_empty() {
            let total_dur_100ns: i64 = raw_chunks.iter().map(|(_, d)| *d).sum();
            let now = qpc_now_100ns();
            let ideal_start = (now - total_dur_100ns).max(0);
            if self.last_packet_qpc == 0
                || ideal_start > self.last_packet_qpc + 400_000
            {
                self.last_packet_qpc = ideal_start;
            }
            for (pcm, dur_100ns) in raw_chunks {
                let pts = self.last_packet_qpc;
                packets.push(EncodedPacket {
                    track: self.track,
                    pts_100ns: pts,
                    dts_100ns: pts,
                    duration_100ns: dur_100ns,
                    is_idr_keyframe: false,
                    data: pcm.into(),
                });
                self.last_packet_qpc += dur_100ns;
            }
        }

        packets
    }

    fn log_sound_state(&mut self) {
        if self.diag_last_log.elapsed() < std::time::Duration::from_secs(30) {
            return;
        }
        let state = sound_state(self.diag_frames_total, self.diag_peak_pcm);
        if state != self.diag_state {
            log_audio_diag(&format!(
                "stream {:?}: {state} in the last 30 s, frames={} silent_flag={} peak_i16={}",
                self.track, self.diag_frames_total, self.diag_frames_silent, self.diag_peak_pcm
            ));
            self.diag_state = state;
        }
        self.diag_frames_total = 0;
        self.diag_frames_silent = 0;
        self.diag_peak_pcm = 0;
        self.diag_last_log = std::time::Instant::now();
    }

    pub fn drain_pcm_raw(&mut self, volume_pct: u32, muted: bool) -> &[u8] {
        self.log_sound_state();
        self.scratch_pcm.clear();
        unsafe {
            match self.capture_client.GetNextPacketSize() {
                Ok(0) => return &self.scratch_pcm,
                Ok(_) => {}
                Err(_) => {
                    self.device_lost = true;
                    return &self.scratch_pcm;
                }
            }
        }
        let gain = if muted { 0.0 } else { (volume_pct.min(100) as f32) / 100.0 };
        let fmt = self.fmt;
        let ch = fmt.channels.max(1) as usize;
        let start_len = self.scratch_pcm.len();
        unsafe {
            loop {
                let Ok(pkt_frames) = self.capture_client.GetNextPacketSize() else {
                    self.device_lost = true;
                    break;
                };
                if pkt_frames == 0 {
                    break;
                }
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames = 0_u32;
                let mut flags = 0_u32;
                if self
                    .capture_client
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                    .is_err()
                {
                    self.device_lost = true;
                    break;
                }
                if muted || num_frames == 0 {
                    let _ = self.capture_client.ReleaseBuffer(num_frames);
                    continue;
                }
                let frames = num_frames as usize;
                let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null();
                self.diag_frames_total += num_frames as u64;
                if silent {
                    self.diag_frames_silent += num_frames as u64;
                    let out_f = if fmt.sample_rate == 48_000 {
                        frames
                    } else {
                        ((frames as u64 * 48_000 + (fmt.sample_rate as u64 / 2))
                            / fmt.sample_rate.max(1) as u64)
                            .max(1) as usize
                    };
                    self.scratch_pcm.resize(self.scratch_pcm.len() + out_f * 4, 0);
                } else if fmt.sample_rate == 48_000
                    && fmt.is_float
                    && fmt.bits_per_sample == 32
                    && (ch == 1 || ch == 2)
                {
                    let src_bytes = std::slice::from_raw_parts(data_ptr, frames * 4 * ch);
                    let chunk = convert_48k_float_stereo_i16(src_bytes, ch, gain);
                    self.scratch_pcm.extend_from_slice(&chunk);
                } else {
                    let bytes_per_sample = (fmt.bits_per_sample as usize / 8).max(1);
                    let frame_bytes = ch * bytes_per_sample;
                    let src_bytes = std::slice::from_raw_parts(data_ptr, frames * frame_bytes);
                    let chunk = convert_raw_to_48k_stereo_i16(src_bytes, fmt, gain, &mut self.resampler);
                    self.scratch_pcm.extend_from_slice(&chunk);
                }
                let _ = self.capture_client.ReleaseBuffer(num_frames);
            }
        }
        if self.track == PacketTrack::MicAudio && ch >= 2 && self.scratch_pcm.len() > start_len {
            let slice = &mut self.scratch_pcm[start_len..];
            self.mic_mirror.process(slice);
        }
        let samples = self.scratch_pcm.as_chunks::<2>().0.iter();
        let peak = samples.map(|v| (i16::from_le_bytes(*v) as i32).abs()).max();
        self.diag_peak_pcm = self.diag_peak_pcm.max(peak.unwrap_or(0));
        &self.scratch_pcm
    }
}

fn read_sample_norm(bytes: &[u8], bits: u16, is_float: bool) -> f32 {
    if is_float && bits == 32 && bytes.len() >= 4 {
        let v = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
    } else if !is_float && bits == 16 && bytes.len() >= 2 {
        (i16::from_le_bytes([bytes[0], bytes[1]]) as f32) / 32768.0
    } else if !is_float && bits == 24 && bytes.len() >= 3 {
        let v = ((bytes[2] as i8 as i32) << 16) | ((bytes[1] as i32) << 8) | (bytes[0] as i32);
        (v as f32) / 8_388_608.0
    } else if !is_float && bits == 32 && bytes.len() >= 4 {
        (i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32) / 2_147_483_648.0
    } else {
        0.0
    }
}

fn convert_48k_float_stereo_i16(src_bytes: &[u8], ch: usize, gain: f32) -> Vec<u8> {
    let ch = ch.max(1);
    let frame_bytes = ch * 4;
    let frames = src_bytes.len() / frame_bytes;
    let mut out = Vec::with_capacity(frames * 4);
    for frame in src_bytes.chunks_exact(frame_bytes) {
        let l = read_sample_norm(&frame[0..4], 32, true) * gain;
        let r = if ch >= 2 {
            read_sample_norm(&frame[4..8], 32, true) * gain
        } else {
            l
        };
        let li = (l * 32767.0).clamp(-32768.0, 32767.0) as i16;
        let ri = (r * 32767.0).clamp(-32768.0, 32767.0) as i16;
        out.extend_from_slice(&li.to_le_bytes());
        out.extend_from_slice(&ri.to_le_bytes());
    }
    out
}

fn convert_raw_to_48k_stereo_i16(
    src_bytes: &[u8],
    fmt: CaptureFormat,
    gain: f32,
    resampler: &mut StreamResampler,
) -> Vec<u8> {
    let ch = fmt.channels.max(1) as usize;
    let bps = (fmt.bits_per_sample as usize / 8).max(1);
    let frame_bytes = ch * bps;
    let in_frames = src_bytes.len() / frame_bytes;
    if in_frames == 0 {
        return Vec::new();
    }

    let mut stereo_f32: Vec<[f32; 2]> = Vec::with_capacity(in_frames);
    for frame in src_bytes.chunks_exact(frame_bytes) {
        let l = read_sample_norm(&frame[0..bps], fmt.bits_per_sample, fmt.is_float);
        let r = if ch >= 2 {
            read_sample_norm(&frame[bps..bps * 2], fmt.bits_per_sample, fmt.is_float)
        } else {
            l
        };
        let (dl, dr) = if ch >= 6 {
            let fc = read_sample_norm(&frame[bps * 2..bps * 3], fmt.bits_per_sample, fmt.is_float);
            let sl = read_sample_norm(&frame[bps * 4..bps * 5], fmt.bits_per_sample, fmt.is_float);
            let sr = read_sample_norm(&frame[bps * 5..bps * 6], fmt.bits_per_sample, fmt.is_float);
            let (wl, wr) = if ch >= 8 {
                (
                    read_sample_norm(&frame[bps * 6..bps * 7], fmt.bits_per_sample, fmt.is_float),
                    read_sample_norm(&frame[bps * 7..bps * 8], fmt.bits_per_sample, fmt.is_float),
                )
            } else {
                (0.0, 0.0)
            };
            (
                (l + fc * 0.707 + (sl + wl) * 0.5).clamp(-1.0, 1.0),
                (r + fc * 0.707 + (sr + wr) * 0.5).clamp(-1.0, 1.0),
            )
        } else {
            (l, r)
        };
        stereo_f32.push([dl * gain, dr * gain]);
    }

    if fmt.sample_rate == 48_000 {
        let mut out = Vec::with_capacity(in_frames * 4);
        for [l, r] in stereo_f32 {
            let li = (l * 32767.0).clamp(-32768.0, 32767.0) as i16;
            let ri = (r * 32767.0).clamp(-32768.0, 32767.0) as i16;
            out.extend_from_slice(&li.to_le_bytes());
            out.extend_from_slice(&ri.to_le_bytes());
        }
        return out;
    }

    let in_rate = fmt.sample_rate.max(1) as f32;
    let rc_dt = (2.0 * std::f32::consts::PI * 20_000.0) / in_rate;
    let alpha = rc_dt / (1.0 + rc_dt);
    for s in &mut stereo_f32 {
        resampler.lp_state[0] += alpha * (s[0] - resampler.lp_state[0]);
        resampler.lp_state[1] += alpha * (s[1] - resampler.lp_state[1]);
        s[0] = resampler.lp_state[0];
        s[1] = resampler.lp_state[1];
    }

    let in_rate_u64 = fmt.sample_rate.max(1) as u64;
    let block_span = (in_frames as u64) * 48_000;
    let est_out = block_span
        .saturating_sub(resampler.phase_num)
        .div_ceil(in_rate_u64) as usize;
    let mut out = Vec::with_capacity(est_out * 4);
    while resampler.phase_num < block_span {
        let k = (resampler.phase_num / 48_000) as usize;
        let frac = ((resampler.phase_num % 48_000) as f32) / 48_000.0;
        let s0 = if k == 0 {
            resampler.prev_sample
        } else {
            stereo_f32[k - 1]
        };
        let s1 = stereo_f32[k];
        let l = s0[0] + (s1[0] - s0[0]) * frac;
        let r = s0[1] + (s1[1] - s0[1]) * frac;
        let li = (l * 32767.0).clamp(-32768.0, 32767.0) as i16;
        let ri = (r * 32767.0).clamp(-32768.0, 32767.0) as i16;
        out.extend_from_slice(&li.to_le_bytes());
        out.extend_from_slice(&ri.to_le_bytes());
        resampler.phase_num += in_rate_u64;
    }
    resampler.phase_num -= block_span;
    resampler.prev_sample = stereo_f32[in_frames - 1];
    out
}

impl Drop for WasapiTrackStream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.audio_client.Stop();
            if let Some(ev) = self.event_handle.take() {
                let _ = CloseHandle(ev);
            }
            std::mem::ManuallyDrop::drop(&mut self.capture_client);
            std::mem::ManuallyDrop::drop(&mut self.audio_client);
            if self.com_initialized {
                CoUninitialize();
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameAudioRoute {
    SystemLoopback,
    ExcludeSingleTree(u32),
    IncludeTrees(Vec<u32>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackPlan {
    pub game_route: GameAudioRoute,
    pub voice_trees: Vec<u32>,
    pub music_trees: Vec<u32>,
    pub custom_trees: Vec<Vec<u32>>,
}

pub fn exe_matches_entry(exe_name: &str, entry: &str) -> bool {
    let e = entry.trim();
    if e.is_empty() {
        return false;
    }
    if exe_name.eq_ignore_ascii_case(e) {
        return true;
    }
    let a = exe_name.strip_suffix(".exe").or_else(|| exe_name.strip_suffix(".EXE")).unwrap_or(exe_name);
    let b = e.strip_suffix(".exe").or_else(|| e.strip_suffix(".EXE")).unwrap_or(e);
    a.eq_ignore_ascii_case(b)
}

fn claim_trees(sessions: &[ActiveAudioSession], app: &str, claimed: &mut Vec<u32>) -> Vec<u32> {
    let mut trees: Vec<u32> = Vec::new();
    for s in sessions {
        if exe_matches_entry(&s.exe_name, app) && !claimed.contains(&s.root_pid) {
            claimed.push(s.root_pid);
            trees.push(s.root_pid);
        }
    }
    trees.sort_unstable();
    trees
}

#[allow(clippy::too_many_arguments)]
pub fn plan_loopback_routing(
    sessions: &[ActiveAudioSession],
    excluded_apps: &[String],
    voice_comms_app: &str,
    multi_track: bool,
    voice_enabled: bool,
    music_app: &str,
    music_enabled: bool,
    custom_tracks: &[CustomAudioTrack],
) -> LoopbackPlan {
    let mut claimed: Vec<u32> = Vec::new();
    let mut claim = |app: &str, enabled: bool| {
        if multi_track && enabled {
            claim_trees(sessions, app, &mut claimed)
        } else {
            Vec::new()
        }
    };
    let voice_trees = claim(voice_comms_app, voice_enabled);
    let music_trees = claim(music_app, music_enabled && !music_app.trim().eq_ignore_ascii_case("None"));
    let custom_trees: Vec<Vec<u32>> = custom_tracks
        .iter()
        .take(MAX_CUSTOM_AUDIO_TRACKS)
        .map(|t| claim(t.target_app().unwrap_or_default(), t.enabled))
        .collect();

    let mut excluded_roots: Vec<u32> = Vec::new();
    for s in sessions {
        let is_excluded = excluded_apps.iter().any(|ex| exe_matches_entry(&s.exe_name, ex))
            || claimed.contains(&s.root_pid);
        if is_excluded && !excluded_roots.contains(&s.root_pid) {
            excluded_roots.push(s.root_pid);
        }
    }
    excluded_roots.sort_unstable();

    let game_route = if excluded_roots.is_empty() {
        GameAudioRoute::SystemLoopback
    } else if excluded_roots.len() == 1 {
        GameAudioRoute::ExcludeSingleTree(excluded_roots[0])
    } else {
        let open: Vec<&ActiveAudioSession> = sessions
            .iter()
            .filter(|s| {
                !excluded_roots.contains(&s.root_pid)
                    && !s.ancestors.iter().any(|a| claimed.contains(a))
                    && !s.exe_name.eq_ignore_ascii_case("explorer.exe")
            })
            .collect();
        let mut include_roots: Vec<u32> = open
            .iter()
            .filter(|s| !open.iter().any(|other| s.ancestors.contains(&other.root_pid)))
            .map(|s| s.root_pid)
            .collect();
        include_roots.sort_unstable();
        include_roots.dedup();
        GameAudioRoute::IncludeTrees(include_roots)
    };

    LoopbackPlan {
        game_route,
        voice_trees,
        music_trees,
        custom_trees,
    }
}

pub struct AudioCaptureManager {
    game_streams: Vec<WasapiTrackStream>,
    voice_streams: Vec<WasapiTrackStream>,
    music_streams: Vec<WasapiTrackStream>,
    custom_streams: [Vec<WasapiTrackStream>; MAX_CUSTOM_AUDIO_TRACKS],
    mic_stream: Option<WasapiTrackStream>,
    active_plan: Option<LoopbackPlan>,
    active_game_device: String,
    active_mic_device: String,
    game_qpc: i64,
    voice_qpc: i64,
    music_qpc: i64,
    custom_qpcs: [i64; MAX_CUSTOM_AUDIO_TRACKS],
    mic_qpc: i64,
    mix_accum: Vec<i32>,
    mix_out: Vec<u8>,
    last_rebind: std::time::Instant,
    last_session_scan: std::time::Instant,
    last_cfg_sig: u64,
    cached_apps: Vec<String>,
    event_handles: Vec<HANDLE>,
    handles_dirty: bool,
    pub audio_fallback_warned: bool,
}

impl Default for AudioCaptureManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioCaptureManager {
    pub fn new() -> Self {
        Self {
            game_streams: Vec::with_capacity(4),
            voice_streams: Vec::with_capacity(2),
            music_streams: Vec::with_capacity(2),
            custom_streams: Default::default(),
            mic_stream: None,
            active_plan: None,
            active_game_device: String::new(),
            active_mic_device: String::new(),
            game_qpc: 0,
            voice_qpc: 0,
            music_qpc: 0,
            custom_qpcs: [0; MAX_CUSTOM_AUDIO_TRACKS],
            mic_qpc: 0,
            mix_accum: Vec::new(),
            mix_out: Vec::new(),
            last_rebind: std::time::Instant::now() - std::time::Duration::from_secs(5),
            last_session_scan: std::time::Instant::now() - std::time::Duration::from_secs(5),
            last_cfg_sig: 0,
            cached_apps: Vec::new(),
            event_handles: Vec::new(),
            handles_dirty: true,
            audio_fallback_warned: false,
        }
    }

    pub fn active_audio_apps(&self) -> &[String] {
        &self.cached_apps
    }

    pub fn clear(&mut self) {
        self.game_streams.clear();
        self.game_streams.shrink_to_fit();
        self.voice_streams.clear();
        self.voice_streams.shrink_to_fit();
        self.music_streams.clear();
        self.music_streams.shrink_to_fit();
        self.custom_streams = Default::default();
        self.mic_stream = None;
        self.active_plan = None;
        self.active_game_device.clear();
        self.active_game_device.shrink_to_fit();
        self.active_mic_device.clear();
        self.active_mic_device.shrink_to_fit();
        self.cached_apps.clear();
        self.cached_apps.shrink_to_fit();
        self.mix_accum.clear();
        self.mix_accum.shrink_to_fit();
        self.mix_out.clear();
        self.mix_out.shrink_to_fit();
        self.game_qpc = 0;
        self.voice_qpc = 0;
        self.music_qpc = 0;
        self.custom_qpcs = [0; MAX_CUSTOM_AUDIO_TRACKS];
        self.mic_qpc = 0;
        self.last_cfg_sig = 0;
        self.event_handles.clear();
        self.event_handles.shrink_to_fit();
        self.handles_dirty = true;
    }

    fn routing_cfg_sig(cfg: &AppConfig) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        cfg.game_audio_device.hash(&mut h);
        cfg.mic_device.hash(&mut h);
        cfg.mic_enabled.hash(&mut h);
        cfg.separate_audio_tracks.hash(&mut h);
        cfg.voice_track_enabled.hash(&mut h);
        cfg.voice_comms_app.hash(&mut h);
        cfg.music_track_enabled.hash(&mut h);
        cfg.music_app.hash(&mut h);
        for track in &cfg.custom_audio_tracks {
            (track.enabled, &track.app).hash(&mut h);
        }
        cfg.excluded_apps.hash(&mut h);
        h.finish()
    }

    pub fn refresh_and_rebind(&mut self, cfg: &AppConfig, force: bool) -> bool {
        let cfg_sig = Self::routing_cfg_sig(cfg);
        let any_lost = self.game_streams.iter().any(|s| s.device_lost)
            || self.voice_streams.iter().any(|s| s.device_lost)
            || self.music_streams.iter().any(|s| s.device_lost)
            || self.custom_streams.iter().flatten().any(|s| s.device_lost)
            || self.mic_stream.as_ref().is_some_and(|s| s.device_lost);
        let scan_due = force
            || self.active_plan.is_none()
            || cfg_sig != self.last_cfg_sig
            || any_lost
            || self.last_session_scan.elapsed() >= std::time::Duration::from_millis(3000);
        if !scan_due {
            return false;
        }
        self.handles_dirty = true;
        self.last_cfg_sig = cfg_sig;
        let sessions = enumerate_active_audio_sessions();
        let mut apps: Vec<String> = Vec::with_capacity(sessions.len());
        for s in &sessions {
            if !is_self_audio_exe(&s.exe_name)
                && !apps.iter().any(|a| a.eq_ignore_ascii_case(&s.exe_name))
            {
                apps.push(s.exe_name.clone());
            }
        }
        apps.sort_by_key(|a| a.to_ascii_lowercase());
        self.cached_apps = apps;
        self.last_session_scan = std::time::Instant::now();

        let plan = plan_loopback_routing(
            &sessions,
            &cfg.excluded_apps,
            &cfg.voice_comms_app,
            cfg.separate_audio_tracks,
            cfg.voice_track_enabled,
            &cfg.music_app,
            cfg.music_track_enabled,
            &cfg.custom_audio_tracks,
        );

        let game_lost = self.game_streams.iter().any(|s| s.device_lost);
        let voice_lost = self.voice_streams.iter().any(|s| s.device_lost);
        let music_lost = self.music_streams.iter().any(|s| s.device_lost);
        let mic_lost = self.mic_stream.as_ref().is_some_and(|s| s.device_lost);
        let retry_due = self.last_rebind.elapsed() >= std::time::Duration::from_secs(2);

        let game_plan_changed = self
            .active_plan
            .as_ref()
            .is_none_or(|p| p.game_route != plan.game_route)
            || self.active_game_device != cfg.game_audio_device;
        let game_default = self.game_streams.iter().find_map(|s| s.default_at_open.as_deref());
        let game_switched = default_switched(game_default, || default_endpoint_id(eRender, eConsole));
        if game_switched {
            log_audio_diag("Windows default output changed; reopening system loopback");
        }
        if game_plan_changed || game_switched || game_lost || (self.game_streams.is_empty() && retry_due) {
            self.game_streams.clear();
            match &plan.game_route {
                GameAudioRoute::SystemLoopback => {
                    if let Some(s) = WasapiTrackStream::open_loopback(&cfg.game_audio_device) {
                        self.game_streams.push(s);
                    }
                }
                GameAudioRoute::ExcludeSingleTree(pid) => {
                    if let Some(s) = WasapiTrackStream::open_process_loopback(
                        *pid,
                        false,
                        PacketTrack::GameAudio,
                    ) {
                        self.game_streams.push(s);
                    } else {
                        log_audio_diag(&format!(
                            "ExcludeSingleTree({pid}) failed; falling back to system loopback"
                        ));
                        if let Some(s) = WasapiTrackStream::open_loopback(&cfg.game_audio_device) {
                            self.game_streams.push(s);
                            self.audio_fallback_warned = true;
                        }
                    }
                }
                GameAudioRoute::IncludeTrees(pids) => {
                    for &pid in pids {
                        if let Some(s) = WasapiTrackStream::open_process_loopback(
                            pid,
                            true,
                            PacketTrack::GameAudio,
                        ) {
                            self.game_streams.push(s);
                        }
                    }
                    if self.game_streams.is_empty() && !pids.is_empty() {
                        log_audio_diag(
                            "IncludeTrees failed for all target pids; falling back to system loopback",
                        );
                        if let Some(s) = WasapiTrackStream::open_loopback(&cfg.game_audio_device) {
                            self.game_streams.push(s);
                            self.audio_fallback_warned = true;
                        }
                    }
                }
            }
            self.active_game_device = cfg.game_audio_device.clone();
            self.last_rebind = std::time::Instant::now();
        }

        let voice_plan_changed = self
            .active_plan
            .as_ref()
            .is_none_or(|p| p.voice_trees != plan.voice_trees);
        if voice_plan_changed || voice_lost || (!plan.voice_trees.is_empty() && self.voice_streams.is_empty() && retry_due) {
            self.voice_streams.clear();
            for &pid in &plan.voice_trees {
                if let Some(s) = WasapiTrackStream::open_process_loopback(
                    pid,
                    true,
                    PacketTrack::VoiceAudio,
                ) {
                    self.voice_streams.push(s);
                }
            }
            self.last_rebind = std::time::Instant::now();
        }

        let music_plan_changed = self
            .active_plan
            .as_ref()
            .is_none_or(|p| p.music_trees != plan.music_trees);
        if music_plan_changed || music_lost || (!plan.music_trees.is_empty() && self.music_streams.is_empty() && retry_due) {
            self.music_streams.clear();
            for &pid in &plan.music_trees {
                if let Some(s) = WasapiTrackStream::open_process_loopback(
                    pid,
                    true,
                    PacketTrack::MusicAudio,
                ) {
                    self.music_streams.push(s);
                }
            }
            self.last_rebind = std::time::Instant::now();
        }

        for (slot, streams) in self.custom_streams.iter_mut().enumerate() {
            let trees = plan.custom_trees.get(slot).map_or(&[][..], Vec::as_slice);
            let old_plan = self.active_plan.as_ref().and_then(|p| p.custom_trees.get(slot));
            let changed = old_plan.map_or(&[][..], Vec::as_slice) != trees;
            let lost = streams.iter().any(|s| s.device_lost);
            if changed || lost || (!trees.is_empty() && streams.is_empty() && retry_due) {
                let track = PacketTrack::CustomAudio(slot as u8);
                streams.clear();
                streams.extend(
                    trees.iter().filter_map(|&pid| WasapiTrackStream::open_process_loopback(pid, true, track)),
                );
                self.last_rebind = std::time::Instant::now();
            }
        }

        if !cfg.mic_enabled {
            if self.mic_stream.is_some() {
                self.mic_stream = None;
                self.active_mic_device.clear();
                self.handles_dirty = true;
            }
        } else {
            let mic_changed = self.active_mic_device != cfg.mic_device;
            let mic_default = self.mic_stream.as_ref().and_then(|s| s.default_at_open.as_deref());
            let mic_switched = default_switched(mic_default, || default_endpoint_id(eCapture, eMultimedia));
            if mic_switched {
                log_audio_diag("Windows default input changed; reopening microphone");
            }
            if mic_changed || mic_switched || mic_lost || (self.mic_stream.is_none() && retry_due) {
                self.mic_stream = WasapiTrackStream::open_microphone(&cfg.mic_device);
                self.active_mic_device = cfg.mic_device.clone();
                self.last_rebind = std::time::Instant::now();
            }
        }

        self.active_plan = Some(plan);
        any_lost
    }

    pub fn wait_for_audio_event(&mut self, timeout_ms: u32) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        const MAX_WAIT: usize = 64;
        if self.handles_dirty {
            self.handles_dirty = false;
            self.event_handles.clear();
            for s in self
                .game_streams
                .iter()
                .chain(self.voice_streams.iter())
                .chain(self.music_streams.iter())
                .chain(self.custom_streams.iter().flatten())
            {
                if let Some(h) = s.event_handle() {
                    self.event_handles.push(h);
                }
            }
            if let Some(h) = self.mic_stream.as_ref().and_then(|m| m.event_handle()) {
                self.event_handles.push(h);
            }
        }
        let handles = &self.event_handles;
        static LAST_HANDLE_COUNT: AtomicUsize = AtomicUsize::new(usize::MAX);
        if LAST_HANDLE_COUNT.swap(handles.len(), Ordering::Relaxed) != handles.len() {
            log_audio_diag(&format!("audio wait handles={}", handles.len()));
        }
        if handles.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(timeout_ms.min(12) as u64));
            return;
        }
        if handles.len() <= MAX_WAIT {
            unsafe {
                let _ = WaitForMultipleObjects(handles, false, timeout_ms);
            }
            return;
        }
        let chunks = handles.len().div_ceil(MAX_WAIT).max(1) as u32;
        let per_chunk_ms = (timeout_ms / chunks).max(1);
        for chunk in handles.chunks(MAX_WAIT) {
            let res = unsafe { WaitForMultipleObjects(chunk, false, per_chunk_ms) };
            if res.0 < chunk.len() as u32 {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mix_and_emit_track(
        streams: &mut [WasapiTrackStream],
        track: PacketTrack,
        volume_pct: u32,
        muted: bool,
        qpc_cursor: &mut i64,
        now_qpc: i64,
        accum: &mut Vec<i32>,
        out_buf: &mut Vec<u8>,
        packets: &mut Vec<EncodedPacket>,
    ) {
        if muted {
            for s in streams.iter_mut() {
                let _ = s.drain_pcm_raw(0, true);
                s.pending_pcm.clear();
            }
            *qpc_cursor = 0;
            return;
        }
        if streams.is_empty() {
            return;
        }
        if streams.len() == 1 {
            streams[0].pending_pcm.clear();
            let pcm = streams[0].drain_pcm_raw(volume_pct, false);
            Self::push_paced_pcm(track, pcm, qpc_cursor, now_qpc, packets);
            return;
        }

        for s in streams.iter_mut() {
            let n = s.drain_pcm_raw(volume_pct, false).len();
            if n > 0 {
                s.pending_pcm.extend_from_slice(&s.scratch_pcm[..n]);
                if s.pending_pcm.len() > 38_400 {
                    let drop_bytes = (s.pending_pcm.len() - 38_400) & !3;
                    if drop_bytes > 0 {
                        s.pending_pcm.drain(..drop_bytes);
                    }
                }
            }
        }
        let min_len = streams.iter().map(|s| s.pending_pcm.len()).min().unwrap_or(0) & !3;
        let max_len = streams.iter().map(|s| s.pending_pcm.len()).max().unwrap_or(0) & !3;
        let emit_bytes = if min_len > 0 {
            min_len
        } else if max_len >= 5_760 {
            (max_len - 1_920) & !3
        } else {
            0
        };
        if emit_bytes == 0 {
            Self::push_paced_pcm(track, &[], qpc_cursor, now_qpc, packets);
            return;
        }
        let sample_count = emit_bytes / 2;
        if accum.len() < sample_count {
            accum.resize(sample_count, 0);
        }
        accum[..sample_count].fill(0);
        for s in streams.iter_mut() {
            let take = s.pending_pcm.len().min(emit_bytes) & !3;
            if take > 0 {
                for (idx, chunk) in s.pending_pcm[..take].as_chunks::<2>().0.iter().enumerate() {
                    accum[idx] += i16::from_le_bytes([chunk[0], chunk[1]]) as i32;
                }
                s.pending_pcm.drain(..take);
            }
        }
        if out_buf.len() < emit_bytes {
            out_buf.resize(emit_bytes, 0);
        }
        for (idx, dst) in out_buf[..emit_bytes].as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let clamped = accum[idx].clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            let b = clamped.to_le_bytes();
            dst[0] = b[0];
            dst[1] = b[1];
        }
        Self::push_paced_pcm(track, &out_buf[..emit_bytes], qpc_cursor, now_qpc, packets);
    }

    fn push_paced_pcm(
        track: PacketTrack,
        pcm: &[u8],
        qpc_cursor: &mut i64,
        now_qpc: i64,
        packets: &mut Vec<EncodedPacket>,
    ) {
        if !pcm.is_empty() {
            let frames = pcm.len() / 4;
            let dur_100ns = (((frames as i64) * 10_000_000 + 24_000) / 48_000).max(1);
            let ideal_start = (now_qpc - dur_100ns).max(0);
            if *qpc_cursor == 0 || ideal_start > *qpc_cursor + 400_000 {
                *qpc_cursor = ideal_start;
            } else if *qpc_cursor > now_qpc + 500_000 {
                return;
            }
            let pts = *qpc_cursor;
            packets.push(EncodedPacket {
                track,
                pts_100ns: pts,
                dts_100ns: pts,
                duration_100ns: dur_100ns,
                is_idr_keyframe: false,
                data: pcm.into(),
            });
            *qpc_cursor += dur_100ns;
        } else if *qpc_cursor > 0 && now_qpc > *qpc_cursor + 1_200_000 {
            let gap = (now_qpc - 400_000 - *qpc_cursor).clamp(0, 400_000);
            let sil_frames = (((gap as i128) * 48_000) / 10_000_000) as usize;
            if sil_frames >= 48 {
                let dur_100ns = (((sil_frames as i64) * 10_000_000 + 24_000) / 48_000).max(1);
                let pts = *qpc_cursor;
                packets.push(EncodedPacket {
                    track,
                    pts_100ns: pts,
                    dts_100ns: pts,
                    duration_100ns: dur_100ns,
                    is_idr_keyframe: false,
                    data: vec![0_u8; sil_frames * 4].into(),
                });
                *qpc_cursor += dur_100ns;
            }
        }
    }

    pub fn drain_all(&mut self, cfg: &AppConfig, now_qpc: i64) -> Vec<EncodedPacket> {
        let mut packets = Vec::with_capacity(6 + cfg.custom_audio_tracks.len());
        Self::mix_and_emit_track(
            &mut self.game_streams,
            PacketTrack::GameAudio,
            cfg.game_audio_volume,
            false,
            &mut self.game_qpc,
            now_qpc,
            &mut self.mix_accum,
            &mut self.mix_out,
            &mut packets,
        );
        if cfg.separate_audio_tracks && cfg.voice_track_enabled && !self.voice_streams.is_empty() {
            Self::mix_and_emit_track(
                &mut self.voice_streams,
                PacketTrack::VoiceAudio,
                cfg.voice_audio_volume,
                false,
                &mut self.voice_qpc,
                now_qpc,
                &mut self.mix_accum,
                &mut self.mix_out,
                &mut packets,
            );
        }
        if cfg.separate_audio_tracks && cfg.music_track_enabled && !self.music_streams.is_empty() {
            Self::mix_and_emit_track(
                &mut self.music_streams,
                PacketTrack::MusicAudio,
                cfg.music_audio_volume,
                false,
                &mut self.music_qpc,
                now_qpc,
                &mut self.mix_accum,
                &mut self.mix_out,
                &mut packets,
            );
        }
        if cfg.separate_audio_tracks {
            let slots = self.custom_streams.iter_mut().zip(&mut self.custom_qpcs);
            for (slot, ((streams, qpc), track)) in slots.zip(&cfg.custom_audio_tracks).enumerate() {
                if track.enabled {
                    Self::mix_and_emit_track(
                        streams,
                        PacketTrack::CustomAudio(slot as u8),
                        track.volume,
                        false,
                        qpc,
                        now_qpc,
                        &mut self.mix_accum,
                        &mut self.mix_out,
                        &mut packets,
                    );
                }
            }
        }
        if let Some(ma) = &mut self.mic_stream {
            let volume = PUSH_TO_TALK.mic_volume(cfg, now_qpc);
            let pcm = ma.drain_pcm_raw(volume, !cfg.mic_enabled);
            if !cfg.mic_enabled {
                self.mic_qpc = 0;
            } else {
                Self::push_paced_pcm(
                    PacketTrack::MicAudio,
                    pcm,
                    &mut self.mic_qpc,
                    now_qpc,
                    &mut packets,
                );
            }
        }
        packets
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundCueKind {
    Clip,
    RecordStart,
    RecordStop,
    MicUnmute,
    MicMute,
    Bookmark,
    ToggleReplay,
}

pub fn play_sound_cue(kind: SoundCueKind, custom_path: &str, volume_pct: u32) {
    let vol = volume_pct.min(100);
    if vol == 0 {
        return;
    }
    let path = custom_path.trim().to_owned();
    std::thread::spawn(move || {
        let wav = if !path.is_empty() && std::path::Path::new(&path).is_file() {
            decode_custom_sound_wav(&path, vol)
        } else {
            None
        }
        .unwrap_or_else(|| {
            let mut raw = match kind {
                SoundCueKind::Clip => build_clip_chime_wav(),
                SoundCueKind::RecordStart => build_two_tone_wav(523.25, 783.99),
                SoundCueKind::RecordStop => build_two_tone_wav(783.99, 523.25),
                SoundCueKind::MicUnmute => build_two_tone_wav(440.0, 659.25),
                SoundCueKind::MicMute => build_two_tone_wav(659.25, 440.0),
                SoundCueKind::Bookmark => build_two_tone_wav(698.46, 987.77),
                SoundCueKind::ToggleReplay => build_two_tone_wav(523.25, 659.25),
            };
            if raw.len() > 44 && vol < 100 {
                scale_pcm16_in_place(&mut raw[44..], vol);
            }
            raw
        });
        unsafe {
            let _ = PlaySoundW(
                PCWSTR(wav.as_ptr().cast()),
                None,
                SND_MEMORY | SND_SYNC | SND_NODEFAULT,
            );
        }
    });
}

fn scale_pcm16_in_place(pcm: &mut [u8], volume_pct: u32) {
    let gain = volume_pct.min(100) as f32 / 100.0;
    for chunk in pcm.as_chunks_mut::<2>().0 {
        let s = i16::from_le_bytes(*chunk) as f32;
        let scaled = (s * gain).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        *chunk = scaled.to_le_bytes();
    }
}

fn build_pcm_wav_header(sample_rate: u32, channels: u16, data_bytes: u32) -> [u8; 44] {
    let mut hdr = [0_u8; 44];
    let block_align = channels * 2;
    let byte_rate = sample_rate * block_align as u32;
    hdr[0..4].copy_from_slice(b"RIFF");
    hdr[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    hdr[8..12].copy_from_slice(b"WAVE");
    hdr[12..16].copy_from_slice(b"fmt ");
    hdr[16..20].copy_from_slice(&16_u32.to_le_bytes());
    hdr[20..22].copy_from_slice(&1_u16.to_le_bytes());
    hdr[22..24].copy_from_slice(&channels.to_le_bytes());
    hdr[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    hdr[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    hdr[32..34].copy_from_slice(&block_align.to_le_bytes());
    hdr[34..36].copy_from_slice(&16_u16.to_le_bytes());
    hdr[36..40].copy_from_slice(b"data");
    hdr[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    hdr
}

fn decode_custom_sound_wav(path: &str, volume_pct: u32) -> Option<Vec<u8>> {
    use windows::Win32::Media::MediaFoundation::{
        IMFMediaType, IMFSample, IMFSourceReader, MFAudioFormat_PCM, MFCreateMediaType,
        MFCreateSourceReaderFromURL, MFShutdown, MFStartup, MF_MT_AUDIO_BITS_PER_SAMPLE,
        MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
        MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_VERSION, MFSTARTUP_LITE,
    };

    const MF_MEDIATYPE_AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);
    const MAX_PCM_BYTES: usize = 48_000 * 4 * 5;
    unsafe {
        let hr_com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let did_com = hr_com.is_ok();
        let did_mf = MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok();
        let res = (|| -> Option<Vec<u8>> {
            if !did_mf {
                return None;
            }
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let reader: IMFSourceReader =
                MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None).ok()?;
            let out_mt: IMFMediaType = MFCreateMediaType().ok()?;
            out_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_AUDIO).ok()?;
            out_mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok()?;
            reader
                .SetCurrentMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, None, &out_mt)
                .ok()?;

            let mut wav = vec![0_u8; 44];
            let stream_idx = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
            loop {
                let mut flags = 0_u32;
                let mut sample_opt: Option<IMFSample> = None;
                if reader
                    .ReadSample(stream_idx, 0, None, Some(&mut flags), None, Some(&mut sample_opt))
                    .is_err()
                {
                    break;
                }
                if (flags & 0x02) != 0 {
                    break;
                }
                let Some(sample) = sample_opt else {
                    continue;
                };
                if let Ok(buf) = sample.ConvertToContiguousBuffer() {
                    let mut ptr: *mut u8 = std::ptr::null_mut();
                    let mut len = 0_u32;
                    if buf.Lock(&mut ptr, None, Some(&mut len)).is_ok() && !ptr.is_null() && len > 0
                    {
                        let room = MAX_PCM_BYTES.saturating_sub(wav.len() - 44);
                        let take = (len as usize).min(room) & !1;
                        if take > 0 {
                            let slice = std::slice::from_raw_parts(ptr, take);
                            wav.extend_from_slice(slice);
                        }
                        let _ = buf.Unlock();
                    }
                }
                if wav.len() - 44 >= MAX_PCM_BYTES {
                    break;
                }
            }
            let data_bytes = (wav.len() - 44) as u32;
            if data_bytes == 0 {
                return None;
            }
            if volume_pct < 100 {
                scale_pcm16_in_place(&mut wav[44..], volume_pct);
            }
            let hdr = build_pcm_wav_header(48_000, 2, data_bytes);
            wav[..44].copy_from_slice(&hdr);
            Some(wav)
        })();
        if did_mf {
            let _ = MFShutdown();
        }
        if did_com {
            CoUninitialize();
        }
        res
    }
}

pub fn play_clip_chime() {
    static CHIME_WAV: OnceLock<Vec<u8>> = OnceLock::new();
    play_cached_wav(&CHIME_WAV, build_clip_chime_wav);
}

pub fn play_record_start_chime() {
    static REC_START_WAV: OnceLock<Vec<u8>> = OnceLock::new();
    play_cached_wav(&REC_START_WAV, || build_two_tone_wav(523.25, 783.99));
}

pub fn play_record_stop_chime() {
    static REC_STOP_WAV: OnceLock<Vec<u8>> = OnceLock::new();
    play_cached_wav(&REC_STOP_WAV, || build_two_tone_wav(783.99, 523.25));
}

pub fn play_mic_unmute_chime() {
    static MIC_UNMUTE_WAV: OnceLock<Vec<u8>> = OnceLock::new();
    play_cached_wav(&MIC_UNMUTE_WAV, || build_two_tone_wav(440.0, 659.25));
}

pub fn play_mic_mute_chime() {
    static MIC_MUTE_WAV: OnceLock<Vec<u8>> = OnceLock::new();
    play_cached_wav(&MIC_MUTE_WAV, || build_two_tone_wav(659.25, 440.0));
}

fn play_cached_wav(cell: &OnceLock<Vec<u8>>, build: fn() -> Vec<u8>) {
    let wav = cell.get_or_init(build);
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr().cast()),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

fn build_clip_chime_wav() -> Vec<u8> {
    build_two_tone_wav(587.33, 880.0)
}

fn build_two_tone_wav(f1: f32, f2: f32) -> Vec<u8> {
    let sample_rate = 48_000_usize;
    let total_samples = (sample_rate * 230) / 1000;
    let data_bytes = (total_samples * 4) as u32;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);

    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16_u32.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&2_u16.to_le_bytes());
    buf.extend_from_slice(&(sample_rate as u32).to_le_bytes());
    buf.extend_from_slice(&((sample_rate * 4) as u32).to_le_bytes());
    buf.extend_from_slice(&4_u16.to_le_bytes());
    buf.extend_from_slice(&16_u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());

    let split = (sample_rate * 85) / 1000;
    for i in 0..total_samples {
        let t = i as f32 / sample_rate as f32;
        let note1_env = {
            let env_a = (t / 0.008).min(1.0);
            let env_d = (-t * 16.0).exp();
            env_a * env_d
        };
        let note2 = if i >= split {
            let t2 = (i - split) as f32 / sample_rate as f32;
            let env_a = (t2 / 0.008).min(1.0);
            let env_d = (-t2 * 14.0).exp();
            ((TAU * f2 * t2).sin() * 0.72 + (TAU * (f2 * 1.5) * t2).sin() * 0.28)
                * env_a
                * env_d
        } else {
            0.0
        };
        let note1 = ((TAU * f1 * t).sin() * 0.75 + (TAU * (f1 * 2.0) * t).sin() * 0.25)
            * note1_env;
        let mixed = ((note1 * 0.45 + note2 * 0.65) * 0.34).clamp(-0.95, 0.95);
        let s = (mixed * 32767.0) as i16;
        let bytes = s.to_le_bytes();
        buf.extend_from_slice(&bytes);
        buf.extend_from_slice(&bytes);
    }
    buf
}

struct QueuedWaveChunk {
    _data: Box<[u8]>,
    hdr: Box<WAVEHDR>,
}

pub struct PcmWaveOutPlayer {
    hwo: HWAVEOUT,
    queue: VecDeque<QueuedWaveChunk>,
}

unsafe impl Send for PcmWaveOutPlayer {}

impl PcmWaveOutPlayer {
    pub fn open() -> Option<Self> {
        let fmt = pcm_48k_format(2);
        let mut hwo = HWAVEOUT::default();
        let res = unsafe {
            waveOutOpen(
                Some(&mut hwo),
                u32::MAX,
                &fmt,
                0,
                0,
                CALLBACK_NULL,
            )
        };
        if res != 0 {
            return None;
        }
        Some(Self {
            hwo,
            queue: VecDeque::new(),
        })
    }

    pub fn push_pcm(&mut self, pcm: Vec<u8>) {
        if pcm.is_empty() {
            return;
        }
        self.reclaim_finished();
        let mut data = pcm.into_boxed_slice();
        let mut hdr = Box::new(WAVEHDR {
            lpData: windows::core::PSTR(data.as_mut_ptr()),
            dwBufferLength: data.len() as u32,
            ..Default::default()
        });
        unsafe {
            let sz = std::mem::size_of::<WAVEHDR>() as u32;
            if waveOutPrepareHeader(self.hwo, hdr.as_mut(), sz) == 0 {
                if waveOutWrite(self.hwo, hdr.as_mut(), sz) == 0 {
                    self.queue.push_back(QueuedWaveChunk { _data: data, hdr });
                } else {
                    let _ = waveOutUnprepareHeader(self.hwo, hdr.as_mut(), sz);
                }
            }
        }
    }

    pub fn reset(&mut self) {
        unsafe {
            let _ = waveOutReset(self.hwo);
            let sz = std::mem::size_of::<WAVEHDR>() as u32;
            while let Some(mut chunk) = self.queue.pop_front() {
                let _ = waveOutUnprepareHeader(self.hwo, chunk.hdr.as_mut(), sz);
            }
        }
    }

    pub fn played_bytes(&self) -> Option<u64> {
        let mut mmt = MMTIME {
            wType: TIME_BYTES,
            ..Default::default()
        };
        let sz = std::mem::size_of::<MMTIME>() as u32;
        let res = unsafe { waveOutGetPosition(self.hwo, &mut mmt, sz) };
        if res == 0 && mmt.wType == TIME_BYTES {
            Some(unsafe { mmt.u.cb } as u64)
        } else {
            None
        }
    }

    fn reclaim_finished(&mut self) {
        let sz = std::mem::size_of::<WAVEHDR>() as u32;
        while let Some(front) = self.queue.front() {
            if (front.hdr.dwFlags & WHDR_DONE) == 0 {
                break;
            }
            if let Some(mut chunk) = self.queue.pop_front() {
                unsafe {
                    let _ = waveOutUnprepareHeader(self.hwo, chunk.hdr.as_mut(), sz);
                }
            }
        }
    }
}

impl Drop for PcmWaveOutPlayer {
    fn drop(&mut self) {
        self.reset();
        unsafe {
            let _ = waveOutClose(self.hwo);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_channel_of_a_surround_device_is_in_the_clip() {
        for (channels, side) in [(6_usize, [4, 5]), (8, [4, 5]), (8, [6, 7])] {
            for (ear, channel) in side.into_iter().enumerate() {
                let mut frame = vec![0.0_f32; channels];
                frame[channel] = 0.5;
                let raw: Vec<u8> = frame.iter().flat_map(|s| s.to_le_bytes()).collect();
                let fmt = CaptureFormat {
                    channels: channels as u16,
                    sample_rate: 48_000,
                    bits_per_sample: 32,
                    is_float: true,
                };
                let out = convert_raw_to_48k_stereo_i16(&raw, fmt, 1.0, &mut StreamResampler::default());
                let heard = [0, 2].map(|at| i16::from_le_bytes([out[at], out[at + 1]]));
                assert!(heard[ear] > 8_000 && heard[1 - ear] == 0, "{channels} ch, channel {channel}: {heard:?}");
            }
        }
    }

    #[test]
    fn a_stream_on_the_windows_default_reopens_only_when_the_default_moves() {
        let switched = |opened: Option<&str>, now: Option<&str>| default_switched(opened, || now.map(str::to_owned));
        assert!(switched(Some("speakers"), Some("headset")));
        assert!(!switched(Some("speakers"), Some("speakers")));
        assert!(!switched(Some("speakers"), None));
        assert!(switched(Some(""), Some("headset")));
        assert!(!default_switched(None, || panic!("a chosen device or app does not follow the default")));
    }

    #[test]
    fn the_sound_log_tells_silence_from_missing_sound() {
        assert_eq!(sound_state(0, 0), "no packets");
        assert_eq!(sound_state(480, 0), "silent");
        assert_eq!(sound_state(480, 900), "sound");
    }

    #[test]
    fn scale_pcm16_in_place_scales_and_clamps_cleanly() {
        let mut pcm = [
            1000_i16.to_le_bytes(),
            (-2000_i16).to_le_bytes(),
        ]
        .concat();
        scale_pcm16_in_place(&mut pcm, 50);
        assert_eq!(i16::from_le_bytes([pcm[0], pcm[1]]), 500);
        assert_eq!(i16::from_le_bytes([pcm[2], pcm[3]]), -1000);

        scale_pcm16_in_place(&mut pcm, 0);
        assert_eq!(i16::from_le_bytes([pcm[0], pcm[1]]), 0);
        assert_eq!(i16::from_le_bytes([pcm[2], pcm[3]]), 0);
    }

    #[test]
    fn a_closed_push_to_talk_gate_records_silence_of_the_same_length() {
        let talk = AppConfig {
            mic_volume: 80,
            mic_input_mode: crate::config::MicInputMode::PushToTalk,
            hotkey_push_to_talk: "None".to_owned(),
            ..AppConfig::default()
        };
        let voice: Vec<u8> = (0..960).flat_map(|i| ((i as f32 * 0.1).sin() * 0.5).to_le_bytes()).collect();
        let record = |cfg: &AppConfig| {
            let gain = PUSH_TO_TALK.mic_volume(cfg, qpc_now_100ns()) as f32 / 100.0;
            let slow = CaptureFormat { sample_rate: 44_100, channels: 1, bits_per_sample: 32, is_float: true };
            let resampled = convert_raw_to_48k_stereo_i16(&voice, slow, gain, &mut StreamResampler::default());
            (convert_48k_float_stereo_i16(&voice, 1, gain), resampled)
        };
        let closed = record(&talk);
        let open = record(&AppConfig { mic_input_mode: crate::config::MicInputMode::OpenMic, ..talk.clone() });
        assert_eq!((closed.0.len(), closed.1.len()), (open.0.len(), open.1.len()));
        assert!(closed.0.iter().chain(&closed.1).all(|b| *b == 0));
        assert!(open.0.iter().any(|b| *b != 0) && open.1.iter().any(|b| *b != 0));

        let mut packets = Vec::new();
        let mut cursor = 0;
        for (i, pcm) in [&open.0, &closed.0, &open.0].into_iter().enumerate() {
            let now = 100_000_000 + i as i64 * 200_000;
            AudioCaptureManager::push_paced_pcm(PacketTrack::MicAudio, pcm, &mut cursor, now, &mut packets);
        }
        assert_eq!(packets.len(), 3, "the microphone track has no hole while the gate is closed");
        assert!(packets.windows(2).all(|p| p[1].pts_100ns == p[0].pts_100ns + p[0].duration_100ns));

        let sig = AudioCaptureManager::routing_cfg_sig(&talk);
        assert_eq!(sig, AudioCaptureManager::routing_cfg_sig(&AppConfig { hotkey_push_to_talk: "V".to_owned(), ..talk }));
    }

    #[test]
    fn decode_custom_sound_wav_returns_none_for_missing_file() {
        assert!(decode_custom_sound_wav("C:\\__missing_rewind_sound__.wav", 80).is_none());
    }

    #[test]
    fn audio_capture_manager_clear_releases_mix_buffers() {
        let mut mgr = AudioCaptureManager::new();
        assert_eq!(mgr.mix_accum.capacity(), 0);
        assert_eq!(mgr.mix_out.capacity(), 0);
        mgr.mix_accum.resize(32_768, 1);
        mgr.mix_out.resize(65_536, 2);
        assert!(mgr.mix_accum.capacity() >= 32_768);
        assert!(mgr.mix_out.capacity() >= 65_536);
        mgr.clear();
        assert_eq!(mgr.mix_accum.capacity(), 0);
        assert_eq!(mgr.mix_out.capacity(), 0);
    }

    #[test]
    fn sound_after_a_quiet_spell_starts_when_it_was_heard() {
        const MS: i64 = 10_000;
        let start = 1_000_000 * MS;
        for quiet_ms in [50_i64, 90, 130, 170, 1_000, 5_000] {
            let mut cursor = 0;
            let mut packets = Vec::new();
            let pcm = [1_u8; 1920];
            let mut now = start;
            for _ in 0..50 {
                now += 10 * MS;
                AudioCaptureManager::push_paced_pcm(PacketTrack::GameAudio, &pcm, &mut cursor, now, &mut packets);
            }
            for _ in 0..quiet_ms / 10 {
                now += 10 * MS;
                AudioCaptureManager::push_paced_pcm(PacketTrack::GameAudio, &[], &mut cursor, now, &mut packets);
            }
            now += 10 * MS;
            AudioCaptureManager::push_paced_pcm(PacketTrack::GameAudio, &pcm, &mut cursor, now, &mut packets);
            let heard = now - 10 * MS;
            let early_ms = (heard - packets.last().unwrap().pts_100ns) / MS;
            assert!(early_ms.abs() <= 40, "{quiet_ms} ms quiet: {early_ms} ms early");
        }
    }

    fn session(root_pid: u32, exe_name: &str) -> ActiveAudioSession {
        child_session(root_pid, exe_name, &[])
    }

    fn child_session(root_pid: u32, exe_name: &str, ancestors: &[u32]) -> ActiveAudioSession {
        ActiveAudioSession { root_pid, exe_name: exe_name.to_owned(), active: true, ancestors: ancestors.to_vec() }
    }

    fn custom(app: &str) -> CustomAudioTrack {
        CustomAudioTrack { app: app.to_owned(), ..Default::default() }
    }

    #[test]
    fn every_app_is_captured_by_one_track_only() {
        let sessions = [
            session(10, "game.exe"),
            session(20, "Discord.exe"),
            session(30, "Spotify.exe"),
            session(41, "chrome.exe"),
            session(40, "Chrome.exe"),
            session(30, "SpotifyHelper.exe"),
            session(50, "obs64.exe"),
        ];
        let plan = |multi_track, voice, music, tracks: &[CustomAudioTrack]| {
            plan_loopback_routing(&sessions, &[], "Discord.exe", multi_track, voice, "Spotify.exe", music, tracks)
        };

        let tracks = [custom("chrome"), custom(" CHROME.EXE "), custom("Discord.exe"), custom("SpotifyHelper.exe")];
        let p = plan(true, true, true, &tracks);
        assert_eq!((p.voice_trees, p.music_trees), (vec![20], vec![30]));
        assert_eq!(p.custom_trees, [vec![40, 41], vec![], vec![], vec![]]);
        assert_eq!(p.game_route, GameAudioRoute::IncludeTrees(vec![10, 50]));

        let p = plan(true, false, false, &tracks);
        assert_eq!(p.custom_trees, [vec![40, 41], vec![], vec![20], vec![30]]);
        assert_eq!(p.game_route, GameAudioRoute::IncludeTrees(vec![10, 50]));

        let quiet = CustomAudioTrack { volume: 0, ..custom("obs64.exe") };
        let off = CustomAudioTrack { enabled: false, ..custom("chrome.exe") };
        let p = plan(true, false, false, &[off.clone(), custom(""), custom("none"), quiet]);
        assert_eq!(p.custom_trees, [vec![], vec![], vec![], vec![50]]);
        assert_eq!(p.game_route, GameAudioRoute::ExcludeSingleTree(50));

        let p = plan(false, true, true, &tracks);
        assert!(p.voice_trees.is_empty() && p.music_trees.is_empty() && p.custom_trees.iter().all(Vec::is_empty));
        assert_eq!(p.game_route, GameAudioRoute::SystemLoopback);

        let five = [off.clone(), off.clone(), off.clone(), off, custom("obs64.exe")];
        let p = plan(true, false, false, &five);
        assert_eq!(p.custom_trees.len(), MAX_CUSTOM_AUDIO_TRACKS);
        assert_eq!(p.game_route, GameAudioRoute::SystemLoopback);
    }

    #[test]
    fn a_helper_of_a_tracked_app_is_not_captured_again_as_game_audio() {
        let route = |sessions: &[ActiveAudioSession], excluded: &[&str], tracks: &[CustomAudioTrack]| {
            let excluded: Vec<String> = excluded.iter().map(|e| (*e).to_owned()).collect();
            plan_loopback_routing(sessions, &excluded, "Discord.exe", true, true, "spotifast.exe", true, tracks).game_route
        };
        let (game, voice) = (session(10, "game.exe"), session(20, "Discord.exe"));
        let helper = child_session(31, "soloist.exe", &[30, 5]);

        let before = [game.clone(), voice.clone(), session(60, "other.exe"), helper.clone()];
        assert_eq!(route(&before, &["other.exe"], &[]), GameAudioRoute::IncludeTrees(vec![10, 31]));
        let after = [&before[..], &[session(30, "spotifast.exe")]].concat();
        assert_eq!(route(&after, &["other.exe"], &[]), GameAudioRoute::IncludeTrees(vec![10]));

        let in_call = child_session(21, "activity.exe", &[20]);
        let in_custom = child_session(41, "tab.exe", &[40]);
        let sessions = [game.clone(), voice.clone(), session(40, "browser.exe"), in_call, in_custom];
        assert_eq!(route(&sessions, &[], &[custom("browser.exe")]), GameAudioRoute::IncludeTrees(vec![10]));

        let from_excluded = child_session(11, "game2.exe", &[70]);
        let sessions = [session(70, "steam.exe"), voice, from_excluded];
        assert_eq!(route(&sessions, &["steam.exe"], &[]), GameAudioRoute::IncludeTrees(vec![11]));
    }

    #[test]
    fn a_game_started_by_a_captured_launcher_is_heard_once() {
        let sessions = [
            session(5, "Explorer.EXE"),
            child_session(20, "Discord.exe", &[5]),
            child_session(30, "Spotify.exe", &[5]),
            child_session(70, "steam.exe", &[5]),
            child_session(10, "game.exe", &[70, 5]),
            child_session(80, "alone.exe", &[5]),
        ];
        let plan = plan_loopback_routing(&sessions, &[], "Discord.exe", true, true, "Spotify.exe", true, &[]);
        assert_eq!(plan.game_route, GameAudioRoute::IncludeTrees(vec![70, 80]));
    }

    #[test]
    fn only_a_custom_tracks_app_or_switch_changes_the_routing() {
        let sig = |tracks: &[CustomAudioTrack]| {
            AudioCaptureManager::routing_cfg_sig(&AppConfig {
                custom_audio_tracks: tracks.to_vec(),
                ..AppConfig::default()
            })
        };
        let base = sig(&[custom("a.exe")]);
        let renamed = CustomAudioTrack { name: "A".to_owned(), volume: 3, ..custom("a.exe") };
        assert_eq!(base, sig(&[renamed]));
        assert_ne!(base, sig(&[custom("b.exe")]));
        assert_ne!(base, sig(&[CustomAudioTrack { enabled: false, ..custom("a.exe") }]));
        assert_ne!(base, sig(&[]));
        assert_ne!(base, sig(&[custom("a.exe"), custom("")]));
    }

    fn make_stereo_packet(phase_start: usize, frames: usize, amp_l: f32, amp_r: f32) -> Vec<u8> {
        let mut out = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let t = (phase_start + i) as f32 * 2.0 * std::f32::consts::PI * 220.0 / 48_000.0;
            let l = (t.sin() * amp_l).round().clamp(-32768.0, 32767.0) as i16;
            let r = ((t * 1.5).cos() * amp_r).round().clamp(-32768.0, 32767.0) as i16;
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
        out
    }

    #[test]
    fn mic_mirror_does_not_click_when_noise_suppression_gates_empty_channel() {
        let mut mirror = MicChannelMirror::default();
        let mut all_r = Vec::new();
        let mut all_l = Vec::new();
        for pkt in 0..40 {
            let residual_r = if pkt % 2 == 0 { 0.0 } else { 40.0 };
            let mut pcm = make_stereo_packet(pkt * 480, 480, 12_000.0, residual_r);
            mirror.process(&mut pcm);
            for stereo in pcm.as_chunks::<4>().0 {
                all_l.push(i16::from_le_bytes([stereo[0], stereo[1]]));
                all_r.push(i16::from_le_bytes([stereo[2], stereo[3]]));
            }
        }
        assert_eq!(mirror.mode, MicMirrorMode::LeftToRight);
        let max_step_r = all_r
            .windows(2)
            .map(|w| (i32::from(w[1]) - i32::from(w[0])).abs())
            .max()
            .unwrap_or(0);
        assert!(max_step_r < 500, "unexpected click step on mirrored R: {max_step_r}");
        let tail_start = 10 * 480;
        assert_eq!(&all_l[tail_start..], &all_r[tail_start..]);
    }

    #[test]
    fn mic_mirror_centers_one_sided_mic_with_analog_noise_floor() {
        let mut mirror = MicChannelMirror::default();
        let mut last = Vec::new();
        for pkt in 0..15 {
            let mut pcm = make_stereo_packet(pkt * 480, 480, 11_000.0, 12.0);
            mirror.process(&mut pcm);
            last = pcm;
        }
        assert_eq!(mirror.mode, MicMirrorMode::LeftToRight);
        for stereo in last.as_chunks::<4>().0 {
            assert_eq!(stereo[0..2], stereo[2..4]);
        }
    }

    #[test]
    fn mic_mirror_keeps_true_stereo_untouched_and_crossfades_on_stereo_return() {
        let mut stereo_mirror = MicChannelMirror::default();
        let mut pcm = make_stereo_packet(0, 480 * 10, 10_000.0, 6_000.0);
        let orig = pcm.clone();
        stereo_mirror.process(&mut pcm);
        assert_eq!(stereo_mirror.mode, MicMirrorMode::Stereo);
        assert_eq!(pcm, orig);

        let mut transition = MicChannelMirror::default();
        let mut prev_r = 0_i16;
        let mut max_step = 0_i32;
        for pkt in 0..30 {
            let amp_r = if pkt < 10 { 0.0 } else { 8_000.0 };
            let mut buf = make_stereo_packet(pkt * 480, 480, 10_000.0, amp_r);
            transition.process(&mut buf);
            for stereo in buf.as_chunks::<4>().0 {
                let r = i16::from_le_bytes([stereo[2], stereo[3]]);
                if pkt > 0 {
                    max_step = max_step.max((i32::from(r) - i32::from(prev_r)).abs());
                }
                prev_r = r;
            }
        }
        assert_eq!(transition.mode, MicMirrorMode::Stereo);
        assert!(max_step < 700, "unexpected transition click: {max_step}");
    }
}
