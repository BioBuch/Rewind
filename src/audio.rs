use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::OnceLock;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, waveInGetDevCapsW,
    waveInGetNumDevs, waveOutClose, waveOutGetDevCapsW, waveOutGetNumDevs, waveOutOpen,
    waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader, waveOutWrite, IAudioCaptureClient,
    IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, PlaySoundW,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, CALLBACK_NULL, HWAVEOUT,
    SND_ASYNC, SND_MEMORY, SND_NODEFAULT, WAVEFORMATEX, WAVEHDR, WAVEINCAPSW, WAVEOUTCAPSW,
    WAVE_FORMAT_PCM, WHDR_DONE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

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
    use std::io::Write;
    let path = audio_diag_log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 128 * 1024 {
            let old = path.with_extension("log.old");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(&path, &old);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "[{}] {}", unix_now_secs(), msg);
    }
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

fn pcm_48k_format(channels: u16) -> WAVEFORMATEX {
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
            if !hint.is_empty() && hint != "default input device" {
                if name == hint || name.contains(&hint) || hint.contains(&name) {
                    best_idx = Some(idx);
                    break;
                }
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
    let wchar_len = ((cb_bytes as usize) + 1) / 2;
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

pub struct WasapiTrackStream {
    audio_client: IAudioClient,
    capture_client: IAudioCaptureClient,
    track: PacketTrack,
    fmt: CaptureFormat,
    last_packet_qpc: i64,
    pub device_lost: bool,
    com_initialized: bool,
    diag_frames_total: u64,
    diag_frames_silent: u64,
    diag_peak_pcm: i32,
    diag_last_log: std::time::Instant,
}

impl WasapiTrackStream {
    pub fn open_system_loopback_fallback() -> Option<Self> {
        Self::open_loopback("Default System Output")
    }

    unsafe fn try_init_loopback_device(dev: &IMMDevice, role_label: &str) -> Option<Self> {
        let dev_id = dev
            .GetId()
            .ok()
            .map(|pw| {
                let mut len = 0;
                while *pw.0.add(len) != 0 {
                    len += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(pw.0, len));
                CoTaskMemFree(Some(pw.0.cast()));
                s
            })
            .unwrap_or_else(|| "<unknown>".to_owned());

        // 1) Primary: native endpoint mix format without AUTOCONVERTPCM.
        //    Many Win11 24H2/26H2, spatial, and headset drivers accept AUTOCONVERTPCM
        //    on Initialize() but emit only silent loopback buffers.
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
                                    audio_client: client,
                                    capture_client,
                                    track: PacketTrack::GameAudio,
                                    fmt: cap_fmt,
                                    last_packet_qpc: 0,
                                    device_lost: false,
                                    com_initialized: false,
                                    diag_frames_total: 0,
                                    diag_frames_silent: 0,
                                    diag_peak_pcm: 0,
                                    diag_last_log: std::time::Instant::now(),
                                });
                            }
                        }
                    }
                }
            }
        }

        // 2) Fallback: 48kHz stereo PCM16 with WASAPI autoconvert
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
            audio_client: client,
            capture_client,
            track: PacketTrack::GameAudio,
            fmt: CaptureFormat::pcm_48k(2),
            last_packet_qpc: 0,
            device_lost: false,
            com_initialized: false,
            diag_frames_total: 0,
            diag_frames_silent: 0,
            diag_peak_pcm: 0,
            diag_last_log: std::time::Instant::now(),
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
            for (role, label) in [
                (eConsole, "eConsole"),
                (eMultimedia, "eMultimedia"),
                (eCommunications, "eCommunications"),
            ] {
                if let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, role) {
                    if let Some(mut stream) = Self::try_init_loopback_device(&dev, label) {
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
            let dev = dev
                .or_else(|| enumerator.GetDefaultAudioEndpoint(eCapture, eMultimedia).ok())
                .or_else(|| enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications).ok())
                .or_else(|| {
                    resolve_wavein_endpoint_id("Microphone")
                        .and_then(|id| enumerator.GetDevice(PCWSTR(id.as_ptr())).ok())
                })?;

            let mut client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok().or_else(|| {
                let fallback = resolve_wavein_endpoint_id("Microphone")
                    .and_then(|id| enumerator.GetDevice(PCWSTR(id.as_ptr())).ok())?;
                fallback.Activate(CLSCTX_ALL, None).ok()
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
                client = dev.Activate(CLSCTX_ALL, None).ok()?;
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
                audio_client: client,
                capture_client,
                track: PacketTrack::MicAudio,
                fmt: CaptureFormat::pcm_48k(chosen_ch),
                last_packet_qpc: 0,
                device_lost: false,
                com_initialized: {
                    let v = com_guard.0;
                    com_guard.0 = false;
                    v
                },
                diag_frames_total: 0,
                diag_frames_silent: 0,
                diag_peak_pcm: 0,
                diag_last_log: std::time::Instant::now(),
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
                        for s_bytes in src_bytes.chunks_exact(2) {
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
                        let mut peak_l = 0_i32;
                        let mut peak_r = 0_i32;
                        for frame in src_bytes.chunks_exact(4) {
                            let l_raw = i16::from_le_bytes([frame[0], frame[1]]);
                            let r_raw = i16::from_le_bytes([frame[2], frame[3]]);
                            let l = ((l_raw as f32) * gain).clamp(-32768.0, 32767.0) as i16;
                            let r = ((r_raw as f32) * gain).clamp(-32768.0, 32767.0) as i16;
                            peak_l = peak_l.max((l as i32).abs());
                            peak_r = peak_r.max((r as i32).abs());
                            out.extend_from_slice(&l.to_le_bytes());
                            out.extend_from_slice(&r.to_le_bytes());
                        }
                        if self.track == PacketTrack::MicAudio {
                            if peak_l > 64 && peak_r == 0 {
                                for stereo in out.chunks_exact_mut(4) {
                                    stereo[2] = stereo[0];
                                    stereo[3] = stereo[1];
                                }
                            } else if peak_r > 64 && peak_l == 0 {
                                for stereo in out.chunks_exact_mut(4) {
                                    stereo[0] = stereo[2];
                                    stereo[1] = stereo[3];
                                }
                            }
                        }
                        out
                    };
                    (out, frames)
                } else {
                    let bytes_per_sample = (fmt.bits_per_sample as usize / 8).max(1);
                    let frame_bytes = ch * bytes_per_sample;
                    let src_bytes = std::slice::from_raw_parts(data_ptr, frames * frame_bytes);
                    let out = convert_raw_to_48k_stereo_i16(src_bytes, fmt, gain);
                    let out_f = out.len() / 4;
                    (out, out_f)
                };

                let _ = self.capture_client.ReleaseBuffer(num_frames);

                if !pcm.is_empty() && out_frames > 0 {
                    self.diag_frames_total += out_frames as u64;
                    if silent {
                        self.diag_frames_silent += out_frames as u64;
                    } else {
                        for pair in pcm.chunks_exact(2) {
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
                    data: pcm,
                });
                self.last_packet_qpc += dur_100ns;
            }
        }

        packets
    }
}

fn read_sample_norm(bytes: &[u8], bits: u16, is_float: bool) -> f32 {
    if is_float && bits == 32 && bytes.len() >= 4 {
        f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).clamp(-1.0, 1.0)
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

fn convert_raw_to_48k_stereo_i16(src_bytes: &[u8], fmt: CaptureFormat, gain: f32) -> Vec<u8> {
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
            (
                (l + fc * 0.707 + sl * 0.5).clamp(-1.0, 1.0),
                (r + fc * 0.707 + sr * 0.5).clamp(-1.0, 1.0),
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

    let out_frames = ((in_frames as u64 * 48_000 + (fmt.sample_rate as u64 / 2))
        / fmt.sample_rate.max(1) as u64)
        .max(1) as usize;
    let mut out = Vec::with_capacity(out_frames * 4);
    let step = (fmt.sample_rate as f64) / 48_000.0;
    let max_idx = in_frames.saturating_sub(1);
    for i in 0..out_frames {
        let pos = (i as f64) * step;
        let idx0 = (pos.floor() as usize).min(max_idx);
        let idx1 = (idx0 + 1).min(max_idx);
        let frac = (pos - (idx0 as f64)).clamp(0.0, 1.0) as f32;
        let l = stereo_f32[idx0][0] + (stereo_f32[idx1][0] - stereo_f32[idx0][0]) * frac;
        let r = stereo_f32[idx0][1] + (stereo_f32[idx1][1] - stereo_f32[idx0][1]) * frac;
        let li = (l * 32767.0).clamp(-32768.0, 32767.0) as i16;
        let ri = (r * 32767.0).clamp(-32768.0, 32767.0) as i16;
        out.extend_from_slice(&li.to_le_bytes());
        out.extend_from_slice(&ri.to_le_bytes());
    }
    out
}

impl Drop for WasapiTrackStream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.audio_client.Stop();
            if self.com_initialized {
                CoUninitialize();
            }
        }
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
    fn enumerates_real_audio_endpoints() {
        let outputs = enumerate_output_devices();
        let inputs = enumerate_input_devices();
        assert!(!outputs.is_empty());
        assert!(!inputs.is_empty());
        assert_eq!(outputs[0], "Default System Output");
        assert_eq!(inputs[0], "Default Input Device");
    }

    #[test]
    fn clip_chime_wav_is_valid_riff() {
        let wav = build_clip_chime_wav();
        assert!(wav.len() > 44);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
    }

    #[test]
    fn opens_configured_microphone_and_drains_stereo_pcm() {
        let inputs = enumerate_input_devices();
        let physical = inputs
            .iter()
            .find(|n| n.contains("TONOR") || n.contains("Microphone"))
            .cloned();
        let hint = physical
            .clone()
            .unwrap_or_else(|| "Default Input Device".to_owned());
        let stream = WasapiTrackStream::open_microphone(&hint);
        if physical.is_some() {
            assert!(
                stream.is_some(),
                "Expected physical microphone '{hint}' to open cleanly via WASAPI"
            );
        }
        if let Some(mut s) = stream {
            std::thread::sleep(std::time::Duration::from_millis(70));
            let pkts = s.drain_packets(100, false);
            assert!(!pkts.is_empty());
            for p in &pkts {
                assert_eq!(p.track, PacketTrack::MicAudio);
                assert_eq!(p.data.len() % 4, 0);
            }
        }
    }

    #[test]
    fn opens_system_loopback_and_drains_stereo_pcm() {
        let mut s = WasapiTrackStream::open_loopback("Default System Output")
            .expect("Expected default system loopback to open");
        std::thread::sleep(std::time::Duration::from_millis(60));
        let pkts = s.drain_packets(100, false);
        assert!(!pkts.is_empty());
        for p in &pkts {
            assert_eq!(p.track, PacketTrack::GameAudio);
            assert_eq!(p.data.len() % 4, 0);
        }
    }

    #[test]
    fn converts_44100_float_surround_to_48k_stereo_pcm() {
        let fmt = CaptureFormat {
            channels: 6,
            sample_rate: 44_100,
            bits_per_sample: 32,
            is_float: true,
        };
        let mut raw = Vec::new();
        for _ in 0..441 {
            for ch in 0..6 {
                let v: f32 = if ch == 0 { 0.5 } else { 0.0 };
                raw.extend_from_slice(&v.to_le_bytes());
            }
        }
        let out = convert_raw_to_48k_stereo_i16(&raw, fmt, 1.0);
        assert_eq!(out.len(), 480 * 4);
        let l0 = i16::from_le_bytes([out[0], out[1]]);
        assert!(l0 > 15_000);
    }
}
