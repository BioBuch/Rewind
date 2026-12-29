use std::fs::File;
use std::mem::ManuallyDrop;
use std::ops::Range;
use std::os::windows::fs::FileExt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioClock, IAudioRenderClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
};
use windows::Win32::Media::MediaFoundation::{
    IMFSample, IMFSourceReader, IMFTransform, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Audio, MFT_MESSAGE_COMMAND_FLUSH,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AAC_PAYLOAD_TYPE, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_MT_USER_DATA, MF_SOURCE_READER_ALL_STREAMS,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, SetEvent,
    WaitForSingleObject, INFINITE,
};

use super::{append_sample_bytes, new_sample, seek_reader, Sound, SoundWriter};
use crate::remuxer::Mp4Track;
use crate::stretch::Stretcher;
use crate::win_ffi::{qpc_now_100ns, to_wide_null};

const RATE: i64 = 48_000;
const LEAD_FRAMES: usize = 3_840;
const KEPT_FRAMES: usize = 48_000;
const PREROLL_PACKETS: usize = 3;
const DEVICE_CHECK: Duration = Duration::from_secs(1);
const AAC_DECODER: GUID = GUID::from_u128(0x32d186a7_218f_4c75_8876_dd77273a8999);
const AAC_OUTPUT_BYTES: u32 = 49_152;

#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct Mix {
    pub muted_tracks: Vec<usize>,
    pub mute_ranges: Vec<(usize, f32, f32)>,
    pub volumes: Vec<(usize, f32)>,
}

impl Mix {
    fn volume_of(&self, track: usize) -> f32 {
        if self.muted_tracks.contains(&track) {
            return 0.0;
        }
        let set = self.volumes.iter().find(|(i, _)| *i == track);
        set.map_or(1.0, |(_, v)| v.clamp(0.0, 2.0))
    }

    fn add_track(&self, track: usize, pcm: &[[i16; 2]], start: i64, sums: &mut [[i32; 2]]) {
        let volume = self.volume_of(track);
        if volume <= 0.001 {
            return;
        }
        let at = |secs: f32| (secs as f64 * RATE as f64).ceil() as i64;
        let quiet: Vec<(i64, i64)> = self
            .mute_ranges
            .iter()
            .filter(|(i, ..)| *i == track)
            .map(|&(_, a, b)| (at(a.min(b)), at(a.max(b))))
            .collect();
        for (i, (sum, s)) in sums.iter_mut().zip(pcm).enumerate() {
            let now = start + i as i64;
            if quiet.iter().any(|&(a, b)| (a..b).contains(&now)) {
                continue;
            }
            sum[0] += (s[0] as f32 * volume) as i32;
            sum[1] += (s[1] as f32 * volume) as i32;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Output {
    Opening,
    Ready,
    Missing,
}

struct ClockState {
    ticket: u64,
    base: f64,
    since: i64,
    speed: f64,
    running: bool,
    asked_to_run: Option<i64>,
    warm: bool,
    last: f64,
    output: Output,
    gain: f32,
    mix: Arc<Mix>,
    stop: bool,
}

impl ClockState {
    fn now(&mut self, qpc: i64) -> f64 {
        const DEVICE_PATIENCE: i64 = 10_000_000;
        if let (false, Some(asked)) = (self.running, self.asked_to_run) {
            let given_up = asked + DEVICE_PATIENCE;
            if qpc >= given_up {
                self.since = given_up;
                self.running = true;
            }
        }
        if self.running {
            let passed = (qpc - self.since) as f64 / 10_000_000.0;
            self.last = self.last.max(self.base + passed * self.speed);
        }
        self.last
    }

    fn cue(&mut self, at: f64, speed: f32, warm: bool) {
        self.ticket += 1;
        self.base = at;
        self.last = at;
        self.speed = speed as f64;
        self.running = false;
        self.asked_to_run = None;
        self.warm = warm;
    }

    fn go(&mut self, qpc: i64) {
        if self.asked_to_run.is_some() {
            return;
        }
        self.asked_to_run = Some(qpc);
        if self.output == Output::Missing {
            self.since = qpc;
            self.running = true;
        }
    }

    fn heard(&mut self, ticket: u64, at: f64, qpc: i64) {
        if ticket == self.ticket && self.asked_to_run.is_some() {
            self.base = at;
            self.since = qpc;
            self.running = true;
        }
    }

    fn lost_output(&mut self, qpc: i64) {
        self.output = Output::Missing;
        if self.asked_to_run.is_some() && !self.running {
            self.since = qpc;
            self.running = true;
        }
    }
}

struct Wake(HANDLE);
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}

impl Drop for Wake {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub(super) struct Clock {
    state: Mutex<ClockState>,
    wake: Wake,
}

impl Clock {
    pub(super) fn new() -> Result<Self, String> {
        let wake = unsafe { CreateEventW(None, false, false, None) };
        Ok(Self {
            state: Mutex::new(ClockState {
                ticket: 0,
                base: 0.0,
                since: 0,
                speed: 1.0,
                running: false,
                asked_to_run: None,
                warm: false,
                last: 0.0,
                output: Output::Opening,
                gain: 0.85,
                mix: Arc::default(),
                stop: false,
            }),
            wake: Wake(wake.map_err(|e| format!("sound event: {e}"))?),
        })
    }

    fn state(&self) -> MutexGuard<'_, ClockState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change<R>(&self, f: impl FnOnce(&mut ClockState) -> R) -> R {
        let r = f(&mut self.state());
        unsafe {
            let _ = SetEvent(self.wake.0);
        }
        r
    }

    pub(super) fn now(&self) -> f64 {
        self.state().now(qpc_now_100ns())
    }

    pub(super) fn has_sound(&self) -> bool {
        self.state().output == Output::Ready
    }

    pub(super) fn cue(&self, at: f64, speed: f32, warm: bool) {
        self.change(|s| s.cue(at, speed, warm));
    }

    pub(super) fn go(&self) {
        self.change(|s| s.go(qpc_now_100ns()));
    }

    pub(super) fn set_gain(&self, gain: f32) {
        if self.state().gain != gain {
            self.change(|s| s.gain = gain);
        }
    }

    pub(super) fn set_mix(&self, change: impl FnOnce(&mut Mix)) {
        let old = self.state().mix.clone();
        let mut mix = Mix::clone(&old);
        change(&mut mix);
        if mix != *old {
            self.change(|s| s.mix = Arc::new(mix));
        }
    }

    pub(super) fn no_sound(&self) {
        self.state().lost_output(qpc_now_100ns());
    }

    pub(super) fn stop(&self) {
        self.change(|s| s.stop = true);
    }
}

pub(super) struct Voice {
    source: VoiceSource,
    shift: i64,
    from: i64,
    end: i64,
    pcm: Vec<[i16; 2]>,
    whole: Arc<OnceLock<(i64, Sound)>>,
}

enum VoiceSource {
    Aac { decoder: IMFTransform, file: File, tracks: Arc<Vec<Mp4Track>>, track: usize, next: usize, buf: Vec<u8> },
    Reader { reader: IMFSourceReader, stream: u32, seeked: bool },
}

fn frame_of(time_100ns: i64) -> i64 {
    (time_100ns * 3 + 312) / 625
}

fn plain_aac_channels(config: &[u8]) -> Option<u32> {
    let bits = u16::from_be_bytes([*config.first()?, *config.get(1)?]);
    let (kind, rate, channels) = (bits >> 11, bits >> 7 & 15, bits >> 3 & 15);
    (kind == 2 && rate == 3 && (1..=2).contains(&channels)).then_some(channels as u32)
}

fn open_aac_decoder(config: &[u8]) -> Option<IMFTransform> {
    let channels = plain_aac_channels(config)?;
    unsafe {
        let decoder: IMFTransform = CoCreateInstance(&AAC_DECODER, None, CLSCTX_INPROC_SERVER).ok()?;
        let input = MFCreateMediaType().ok()?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC).ok()?;
        input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32).ok()?;
        input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels).ok()?;
        input.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok()?;
        input.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0).ok()?;
        let user_data = [&[0_u8; 12][..], config].concat();
        input.SetBlob(&MF_MT_USER_DATA, &user_data).ok()?;
        decoder.SetInputType(0, &input, 0).ok()?;
        for i in 0.. {
            let output = decoder.GetOutputAvailableType(0, i).ok()?;
            if output.GetGUID(&MF_MT_SUBTYPE).ok()? == MFAudioFormat_PCM
                && output.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok()? == 2
                && output.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).ok()? == 16
            {
                decoder.SetOutputType(0, &output, 0).ok()?;
                break;
            }
        }
        decoder.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).ok()?;
        decoder.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).ok()?;
        Some(decoder)
    }
}

impl Voice {
    pub(super) fn open(
        path: &Path,
        tracks: &Arc<Vec<Mp4Track>>,
        from_last: usize,
        stream: u32,
    ) -> Option<Self> {
        let sounds: Vec<usize> = (0..tracks.len()).filter(|i| !tracks[*i].is_video).collect();
        let track = sounds.len().checked_sub(from_last).and_then(|i| sounds.get(i)).copied();
        let video_edit = tracks.iter().find(|t| t.is_video).map_or(0.0, |t| t.edit_start);
        let shift = track.map_or(0.0, |i| video_edit - tracks[i].edit_start);
        let direct = track.and_then(|i| {
            Some(VoiceSource::Aac {
                decoder: open_aac_decoder(&tracks[i].config)?,
                file: File::open(path).ok()?,
                tracks: tracks.clone(),
                track: i,
                next: 0,
                buf: Vec::new(),
            })
        });
        let source = match direct {
            Some(s) => s,
            None => unsafe {
                let wide = to_wide_null(&path.to_string_lossy());
                let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None).ok()?;
                let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                reader.SetStreamSelection(stream, true).ok()?;
                if !super::configure_audio_pcm_stream_idx(&reader, stream) {
                    return None;
                }
                VoiceSource::Reader { reader, stream, seeked: true }
            },
        };
        Some(Self {
            source,
            shift: (shift * RATE as f64).round() as i64,
            from: 0,
            end: i64::MAX,
            pcm: Vec::new(),
            whole: Arc::default(),
        })
    }

    pub(super) fn blocks(mut self, whole: &OnceLock<(i64, Sound)>, stop: impl Fn() -> bool) -> Option<Vec<u16>> {
        let keep = matches!(self.source, VoiceSource::Reader { .. });
        let (mut kept, mut blocks) = (SoundWriter::new(0), Vec::new());
        while self.more() {
            if stop() {
                return None;
            }
            let loudest = |part: &[[i16; 2]]| part.iter().flatten().map(|v| v.unsigned_abs()).max();
            blocks.extend(self.pcm.chunks(1024).filter_map(loudest));
            if keep {
                let bytes: Vec<u8> = self.pcm.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
                kept.push(&bytes).ok()?;
            }
            self.pcm.clear();
        }
        if keep {
            let _ = whole.set((self.from, kept.finish().ok()?));
        }
        Some(blocks)
    }

    pub(super) fn whole(&self) -> Arc<OnceLock<(i64, Sound)>> {
        self.whole.clone()
    }

    fn jump(&mut self, frame: i64) {
        self.pcm.clear();
        self.end = i64::MAX;
        match &mut self.source {
            VoiceSource::Aac { decoder, tracks, track, next, .. } => {
                let packets = &tracks[*track].packets;
                let holder = packets.partition_point(|p| frame_of(p.pts) <= frame);
                *next = holder.saturating_sub(1 + PREROLL_PACKETS);
                self.from = packets.get(*next).map_or(frame, |p| frame_of(p.pts));
                unsafe {
                    let _ = decoder.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                }
            }
            VoiceSource::Reader { reader, seeked, .. } => {
                let early = frame - 1024 * PREROLL_PACKETS as i64;
                seek_reader(reader, early.max(0) * 625 / 3);
                self.from = early.max(0);
                *seeked = true;
            }
        }
    }

    fn more(&mut self) -> bool {
        match &mut self.source {
            VoiceSource::Aac { decoder, file, tracks, track, next, buf } => unsafe {
                let Some(p) = tracks[*track].packets.get(*next) else {
                    return false;
                };
                *next += 1;
                buf.resize(p.size as usize, 0);
                if read_all_at(file, buf, p.offset).is_err() {
                    return false;
                }
                if new_sample(buf, p.pts).and_then(|s| decoder.ProcessInput(0, &s, 0)).is_err() {
                    return true;
                }
                while let Some(sample) = next_aac_output(decoder) {
                    append_sample_bytes(&sample, |b| push_frames(&mut self.pcm, b));
                }
                true
            },
            VoiceSource::Reader { reader, stream, seeked } => unsafe {
                let (mut flags, mut time, mut sample) = (0_u32, 0_i64, None::<IMFSample>);
                let read = reader.ReadSample(
                    *stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                );
                if read.is_err() || flags & 0x03 != 0 {
                    return false;
                }
                if let Some(s) = sample {
                    if std::mem::take(seeked) {
                        self.from = frame_of(time);
                    }
                    append_sample_bytes(&s, |b| push_frames(&mut self.pcm, b));
                }
                true
            },
        }
    }

    fn read(&mut self, part: Range<i64>, out: &mut [[i16; 2]]) {
        out.fill([0; 2]);
        let (start, end) = (part.start - self.shift, part.end - self.shift);
        if let Some((from, sound)) = self.whole.get() {
            let first = (from - start).clamp(0, out.len() as i64) as usize;
            let have = sound.get((start - from).max(0) as usize * 4..).unwrap_or_default();
            for (o, b) in out[first..].iter_mut().zip(have.as_chunks::<4>().0) {
                *o = stereo_frame(b);
            }
            return;
        }
        let held = self.from + self.pcm.len() as i64;
        if start < self.from || (start > held + RATE / 4 && start < self.end) {
            self.jump(start);
        }
        while self.from + (self.pcm.len() as i64) < end.min(self.end) {
            if !self.more() {
                self.end = self.from + self.pcm.len() as i64;
            }
        }
        let first = (self.from - start).clamp(0, out.len() as i64) as usize;
        let skip = (start - self.from).max(0) as usize;
        if let Some(have) = self.pcm.get(skip..) {
            for (o, s) in out[first..].iter_mut().zip(have) {
                *o = *s;
            }
        }
        if self.pcm.len() > 2 * KEPT_FRAMES {
            let old = (self.pcm.len() - KEPT_FRAMES).min(skip);
            self.pcm.drain(..old);
            self.from += old as i64;
        }
    }
}

fn stereo_frame(b: &[u8; 4]) -> [i16; 2] {
    [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])]
}

fn push_frames(pcm: &mut Vec<[i16; 2]>, bytes: &[u8]) {
    pcm.extend(bytes.as_chunks::<4>().0.iter().map(stereo_frame));
}

pub(super) fn read_all_at(file: &File, mut buf: &mut [u8], mut at: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let n = file.seek_read(buf, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        at += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

unsafe fn next_aac_output(decoder: &IMFTransform) -> Option<IMFSample> {
    let sample = new_sample(&[0; AAC_OUTPUT_BYTES as usize], 0).ok()?;
    let _ = sample.GetBufferByIndex(0).and_then(|b| b.SetCurrentLength(0));
    let mut out = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(Some(sample)), ..Default::default() }];
    let mut status = 0;
    let done = decoder.ProcessOutput(0, &mut out, &mut status);
    let sample = ManuallyDrop::take(&mut out[0].pSample);
    ManuallyDrop::drop(&mut out[0].pEvents);
    match done {
        Ok(()) => sample,
        Err(e) => {
            if e.code() != MF_E_TRANSFORM_NEED_MORE_INPUT {
                crate::log::warn("player", &format!("sound decoder: {e}"));
            }
            None
        }
    }
}

struct Mixer {
    voices: Vec<(usize, Voice)>,
    part: Vec<[i16; 2]>,
    sums: Vec<[i32; 2]>,
}

impl Mixer {
    fn bytes(&mut self, range: Range<i64>, mix: &Mix) -> Vec<u8> {
        let len = (range.end - range.start) as usize;
        self.sums.clear();
        self.sums.resize(len, [0; 2]);
        self.part.resize(len, [0; 2]);
        for (track, voice) in &mut self.voices {
            if mix.volume_of(*track) > 0.001 {
                voice.read(range.clone(), &mut self.part);
                mix.add_track(*track, &self.part, range.start, &mut self.sums);
            }
        }
        let limit = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        self.sums.iter().flatten().flat_map(|v| limit(*v).to_le_bytes()).collect()
    }
}

type Outcome<T> = Result<T, (&'static str, windows::core::Error)>;

fn call<T>(name: &'static str, result: windows::core::Result<T>) -> Outcome<T> {
    result.map_err(|e| (name, e))
}

fn scale_pcm16(pcm: &mut [u8], from: f32, to: f32) {
    let samples = pcm.as_chunks_mut::<2>().0;
    let frames = (samples.len() / 2) as f32;
    for (n, sample) in samples.iter_mut().enumerate() {
        let gain = from + (to - from) * ((n / 2 + 1) as f32 / frames);
        *sample = ((i16::from_le_bytes(*sample) as f32 * gain) as i16).to_le_bytes();
    }
}

struct Device {
    client: IAudioClient,
    render: IAudioRenderClient,
    clock: IAudioClock,
    ticks_per_sec: f64,
    room: usize,
    id: Vec<u16>,
    opened: Instant,
}

unsafe fn default_device() -> windows::core::Result<(windows::Win32::Media::Audio::IMMDevice, Vec<u16>)> {
    let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
    let id = device.GetId()?;
    let name = id.as_wide().to_vec();
    CoTaskMemFree(Some(id.0 as *const _));
    Ok((device, name))
}

impl Device {
    fn open(wake: HANDLE) -> windows::core::Result<Self> {
        unsafe {
            let (device, id) = default_device()?;
            let start = |buffer| -> windows::core::Result<IAudioClient> {
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    buffer,
                    0,
                    &crate::audio::pcm_48k_format(2),
                    None,
                )?;
                Ok(client)
            };
            let client = start(1_000_000).or_else(|_| start(0))?;
            client.SetEventHandle(wake)?;
            let clock: IAudioClock = client.GetService()?;
            if let Ok(mix) = client.GetMixFormat() {
                let (rate, channels) = ((*mix).nSamplesPerSec, (*mix).nChannels);
                CoTaskMemFree(Some(mix as *const _));
                crate::log::info("player", &format!("sound device rate={rate} channels={channels}"));
            }
            Ok(Self {
                render: client.GetService()?,
                ticks_per_sec: clock.GetFrequency()?.max(1) as f64,
                room: (client.GetBufferSize()? as usize).min(LEAD_FRAMES),
                clock,
                client,
                id,
                opened: Instant::now(),
            })
        }
    }

    fn is_default(&self) -> bool {
        unsafe { default_device() }.is_ok_and(|(_, id)| id == self.id)
    }

    fn free(&self) -> Outcome<usize> {
        let waiting = call("GetCurrentPadding", unsafe { self.client.GetCurrentPadding() })?;
        Ok(self.room.saturating_sub(waiting as usize))
    }

    fn write(&self, pcm: &[u8]) -> Outcome<()> {
        unsafe {
            let frames = (pcm.len() / 4) as u32;
            let to = call("GetBuffer", self.render.GetBuffer(frames))?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr(), to, pcm.len());
            call("ReleaseBuffer", self.render.ReleaseBuffer(frames, 0))
        }
    }

    fn silence(&self) -> Outcome<()> {
        unsafe {
            call("Stop", self.client.Stop())?;
            call("Reset", self.client.Reset())
        }
    }

    fn played(&self) -> Outcome<Option<(f64, i64)>> {
        let (mut ticks, mut qpc) = (0, 0);
        call("GetPosition", unsafe { self.clock.GetPosition(&mut ticks, Some(&mut qpc)) })?;
        Ok((ticks > 0).then_some((ticks as f64 / self.ticks_per_sec, qpc as i64)))
    }
}

struct Feed {
    ticket: u64,
    start: f64,
    cursor: i64,
    speed: f32,
    stretch: Option<Stretcher>,
    ready: Vec<u8>,
    gain: Option<f32>,
    started: bool,
    moving: bool,
}

impl Feed {
    fn new(ticket: u64, start: f64, speed: f32) -> Self {
        let cursor = (start * RATE as f64).round() as i64;
        Self {
            ticket,
            start,
            cursor,
            speed,
            stretch: (speed != 1.0).then(|| Stretcher::new(cursor.max(0) as usize, speed)),
            ready: Vec::new(),
            gain: None,
            started: false,
            moving: false,
        }
    }

    fn fill(&mut self, device: &Device, mixer: &mut Mixer, plan: &Plan) -> Outcome<()> {
        let want = device.free()? * 4;
        while self.ready.len() < want {
            let part = match &mut self.stretch {
                Some(s) => s.next(|r| mixer.bytes(r.start as i64..r.end as i64, &plan.mix)),
                None => {
                    let end = self.cursor + ((want - self.ready.len()) / 4) as i64;
                    let part = mixer.bytes(self.cursor..end, &plan.mix);
                    self.cursor = end;
                    part
                }
            };
            self.ready.extend(part);
        }
        if want > 0 {
            let before = self.gain.replace(plan.gain).unwrap_or(plan.gain);
            scale_pcm16(&mut self.ready[..want], before, plan.gain);
            device.write(&self.ready[..want])?;
            self.ready.drain(..want);
        }
        Ok(())
    }

    fn play(&mut self, clock: &Clock, device: &Device, mixer: &mut Mixer, plan: &Plan) -> Outcome<()> {
        if plan.active || plan.warm {
            self.fill(device, mixer, plan)?;
        }
        if plan.active && !self.started {
            call("Start", unsafe { device.client.Start() })?;
            self.started = true;
        }
        if self.started {
            if let Some((secs, qpc)) = device.played()? {
                self.moving = true;
                clock.state().heard(self.ticket, self.start + secs * self.speed as f64, qpc);
            }
        }
        Ok(())
    }
}

struct Plan {
    ticket: u64,
    base: f64,
    speed: f32,
    gain: f32,
    mix: Arc<Mix>,
    active: bool,
    already_running: bool,
    warm: bool,
}

struct ProAudio(Option<HANDLE>);

impl ProAudio {
    fn start() -> Self {
        Self(unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut 0) }.ok())
    }
}

impl Drop for ProAudio {
    fn drop(&mut self) {
        if let Some(task) = self.0 {
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(task);
            }
        }
    }
}

pub(super) fn run(clock: &Clock, voices: Vec<(usize, Voice)>) {
    let _task = ProAudio::start();
    let mut mixer = Mixer { voices, part: Vec::new(), sums: Vec::new() };
    let mut device: Option<Device> = None;
    let mut last_look: Option<Instant> = None;
    let mut last_lost = None;
    let mut feed = Feed::new(u64::MAX, 0.0, 1.0);
    loop {
        let plan = {
            let s = clock.state();
            if s.stop {
                return;
            }
            Plan {
                ticket: s.ticket,
                base: s.base,
                speed: s.speed as f32,
                gain: s.gain,
                mix: s.mix.clone(),
                active: s.asked_to_run.is_some(),
                already_running: s.running,
                warm: s.warm,
            }
        };
        let mut fresh = plan.ticket != feed.ticket;
        let look = last_look.is_none_or(|t| t.elapsed() >= DEVICE_CHECK);
        if look && plan.active && device.as_ref().is_some_and(|d| !d.is_default()) {
            device = None;
        }
        if look && (device.is_none() || plan.active) {
            last_look = Some(Instant::now());
        }
        if look && device.is_none() {
            match Device::open(clock.wake.0) {
                Ok(d) => {
                    device = Some(d);
                    clock.state().output = Output::Ready;
                    fresh = true;
                }
                Err(e) => {
                    if clock.state().output != Output::Missing {
                        crate::log::warn("player", &format!("no sound device: {e}"));
                    }
                    clock.no_sound();
                }
            }
        }
        if fresh {
            let start = if plan.already_running { clock.now() + 0.02 * plan.speed as f64 } else { plan.base };
            feed = Feed::new(plan.ticket, start, plan.speed);
        }
        if let Some(d) = &device {
            let silenced = if fresh { d.silence() } else { Ok(()) };
            if let Err((name, e)) = silenced.and_then(|()| feed.play(clock, d, &mut mixer, &plan)) {
                if last_lost.replace((name, e.code())) != Some((name, e.code())) {
                    crate::log::warn("player", &format!("sound device lost in {name}: {e}"));
                }
                if d.opened.elapsed() >= DEVICE_CHECK {
                    last_look = None;
                }
                device = None;
                clock.no_sound();
                continue;
            }
        }
        let wait = match (&device, plan.active) {
            (_, false) => INFINITE,
            (None, true) => DEVICE_CHECK.as_millis() as u32,
            (Some(_), true) if !feed.moving => 1,
            (Some(_), true) => 500,
        };
        let woke = unsafe { WaitForSingleObject(clock.wake.0, wait) };
        if woke == WAIT_TIMEOUT && feed.moving && device.is_some() {
            crate::log::warn("player", "sound device stopped answering");
            device = None;
            last_look = None;
            clock.no_sound();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(output: Output) -> ClockState {
        ClockState {
            ticket: 0,
            base: 0.0,
            since: 0,
            speed: 1.0,
            running: false,
            asked_to_run: None,
            warm: false,
            last: 0.0,
            output,
            gain: 1.0,
            mix: Arc::default(),
            stop: false,
        }
    }

    const SEC: i64 = 10_000_000;

    #[test]
    fn an_error_of_the_sound_device_names_the_call() {
        let refused = windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG);
        assert_eq!(call::<()>("GetBuffer", Err(refused)).unwrap_err().0, "GetBuffer");
    }

    #[test]
    fn the_volume_moves_without_a_jump_and_comes_back_after_mute() {
        let scaled = |sound: [i16; 8], from, to| {
            let mut pcm: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
            scale_pcm16(&mut pcm, from, to);
            pcm.as_chunks::<2>().0.iter().map(|s| i16::from_le_bytes(*s)).collect::<Vec<_>>()
        };
        let loudest = [i16::MAX, i16::MIN, 1, -1, 0, 1_000, -1_000, 7];
        assert_eq!(scaled(loudest, 1.0, 1.0), loudest);
        assert_eq!(scaled([1_000; 8], 0.5, 0.5), [500; 8]);
        assert_eq!(scaled([1_000; 8], 1.0, 0.0), [750, 750, 500, 500, 250, 250, 0, 0]);
        assert_eq!(scaled([1_000; 8], 0.0, 0.0), [0; 8]);
        assert_eq!(scaled([1_000; 8], 0.0, 1.0), [250, 250, 500, 500, 750, 750, 1_000, 1_000]);
        assert_eq!(scaled([1_000; 8], 1.0, 1.0), [1_000; 8]);
    }

    #[test]
    fn the_clock_stands_still_until_the_sound_moves() {
        let mut c = state(Output::Ready);
        c.cue(5.0, 2.0, true);
        assert_eq!(c.now(SEC), 5.0);
        c.go(SEC);
        assert_eq!(c.now(SEC + SEC / 2), 5.0);
        c.heard(c.ticket - 1, 90.0, SEC + SEC / 2);
        assert_eq!(c.now(SEC + SEC / 2), 5.0);
        c.heard(c.ticket, 5.0, SEC + SEC / 2);
        assert_eq!(c.now(2 * SEC), 6.0);
        c.heard(c.ticket, 5.9, 2 * SEC);
        assert_eq!(c.now(2 * SEC), 6.0);
        assert!((c.now(3 * SEC) - 7.9).abs() < 1e-9);
        c.cue(1.0, 1.0, false);
        c.heard(c.ticket, 1.2, 3 * SEC);
        assert_eq!(c.now(9 * SEC), 1.0);
    }

    #[test]
    fn the_clock_runs_on_without_a_sound_device() {
        let mut c = state(Output::Missing);
        c.cue(3.0, 0.5, true);
        c.go(SEC);
        assert_eq!(c.now(3 * SEC), 4.0);

        let mut c = state(Output::Ready);
        c.cue(3.0, 1.0, true);
        c.go(SEC);
        c.lost_output(2 * SEC);
        assert_eq!(c.now(3 * SEC), 4.0);

        let mut c = state(Output::Opening);
        c.go(SEC);
        assert_eq!(c.now(SEC + SEC / 2), 0.0);
        assert_eq!(c.now(4 * SEC), 2.0);

        let mut c = state(Output::Ready);
        c.go(0);
        c.heard(0, 0.0, 0);
        c.lost_output(SEC);
        assert_eq!(c.now(2 * SEC), 2.0);
    }

    #[test]
    fn the_mix_follows_volumes_mutes_and_mute_ranges() {
        let mix = Mix {
            muted_tracks: vec![1],
            mute_ranges: vec![(0, 2.0 / 48_000.0, 4.0 / 48_000.0)],
            volumes: vec![(0, 0.5), (2, 9.0)],
        };
        let pcm = [[1000, -1000]; 6];
        let mut sums = [[0; 2]; 6];
        for track in 0..4 {
            mix.add_track(track, &pcm, 0, &mut sums);
        }
        assert_eq!(sums.map(|s| s[0]), [3500, 3500, 3000, 3000, 3500, 3500]);
        assert_eq!(sums[0][1], -3500);
    }

    #[test]
    fn a_jump_inside_a_track_gives_the_same_sound_as_playing_up_to_it() {
        use crate::ring_buffer::{EncodedPacket, PacketTrack};
        let _media = crate::player::MediaSession::start();
        let packet = |track, start: i64, length: i64, data: Vec<u8>| EncodedPacket {
            track,
            pts_100ns: start,
            dts_100ns: start,
            duration_100ns: length,
            is_idr_keyframe: track == PacketTrack::Video,
            data: data.into(),
        };
        let sweep = |level: f64| -> Vec<u8> {
            let wave = |i: i64| {
                let t = i as f64 / RATE as f64;
                ((t * (300.0 + 400.0 * t) * std::f64::consts::TAU).sin() * level) as i16
            };
            (0..4 * RATE).flat_map(|i| [wave(i).to_le_bytes(); 2].concat()).collect()
        };
        let picture = vec![
            0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, 0x9A, 0x74, 0x05, 0x01, 0xE8, 0x80, 0, 0, 0, 1,
            0x68, 0xCE, 0x3C, 0x80, 0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21, 0xA0,
        ];
        let mut packets: Vec<_> =
            (0..8).map(|i| packet(PacketTrack::Video, i * SEC / 2, SEC / 2, picture.clone())).collect();
        packets.push(packet(PacketTrack::GameAudio, 0, 4 * SEC, sweep(8_000.0)));
        packets.push(packet(PacketTrack::MicAudio, 0, 4 * SEC, sweep(2_000.0)));
        let path = std::env::temp_dir().join(format!("rewind_voice_{}.mp4", std::process::id()));
        crate::remuxer::mux_packets_to_mp4(&path, &packets, 640, 360, 2, crate::config::VideoCodec::H264, true, &[])
            .unwrap();
        let tracks = Arc::new(crate::remuxer::read_mp4_tracks(&path).unwrap());
        let stop = std::sync::atomic::AtomicBool::new(false);
        let specs = crate::player::probe_audio_track_specs(&path, &stop);
        assert_eq!(specs.len(), 2);
        for ((ord, stream, _), level) in specs.iter().zip([8_000, 2_000]) {
            let no_table = Arc::default();
            let open = |tracks| Voice::open(&path, tracks, specs.len() - ord, *stream).unwrap();
            let mut played = vec![[0; 2]; 4 * RATE as usize];
            let mut voice = open(&tracks);
            for (i, part) in played.chunks_mut(960).enumerate() {
                voice.read(i as i64 * 960..(i as i64 + 1) * 960, part);
            }
            let loudest = played[24_000..].iter().map(|s| s[0].abs() as i32).max().unwrap();
            assert!((loudest - level).abs() < level / 4, "track {ord}: {loudest}");
            let mut by_table = open(&tracks);
            let mut by_reader = open(&no_table);
            let mut from_memory = open(&no_table);
            assert!(open(&no_table).blocks(&from_memory.whole, || false).is_some());
            assert!(from_memory.whole.get().is_some());
            for at in [100_000, 7, 150_001, 60_000, 60_960, 1_024, 185_000] {
                for voice in [&mut by_table, &mut by_reader, &mut from_memory] {
                    let mut part = vec![[0; 2]; 3_000];
                    voice.read(at..at + 3_000, &mut part);
                    let wanted = &played[at as usize..][..3_000];
                    let off = part.iter().zip(wanted).map(|(a, b)| (a[0] as i32 - b[0] as i32).abs()).max();
                    assert!(off.unwrap() < 40, "track {ord} at {at}: {off:?}");
                }
            }
            let mut past = vec![[9; 2]; 960];
            by_table.read(5 * RATE..5 * RATE + 960, &mut past);
            assert_eq!(past, vec![[0; 2]; 960]);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn only_plain_48k_aac_is_decoded_directly() {
        assert_eq!(plain_aac_channels(&[0x11, 0x90]), Some(2));
        assert_eq!(plain_aac_channels(&[0x11, 0x88]), Some(1));
        assert_eq!(plain_aac_channels(&[0x12, 0x10]), None);
        assert_eq!(plain_aac_channels(&[0x2B, 0x11, 0x88]), None);
        assert_eq!(plain_aac_channels(&[0x11]), None);
        assert_eq!([0, 213_333, 426_667, SEC].map(frame_of), [0, 1024, 2048, 48_000]);
    }

    #[test]
    fn a_clip_with_ten_streams_plays_and_edits_every_track() {
        use crate::remuxer::tests::{all_stems_clip, assert_levels, STEM_NAMES};
        use crate::remuxer::{edit_mp4_lossless, probe_mp4_audio_track_names, read_mp4_tracks, ClipEditSpec};
        let _media = crate::player::MediaSession::start();
        let dir = std::env::temp_dir().join(format!("rewind_ten_streams_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("clip.mp4");
        all_stems_clip(&src, crate::config::ContainerFormat::Mp4, true);
        let only = |wanted: usize, level: f64| std::array::from_fn(|i| if i == wanted { level } else { 0.0 });
        let read = |mut voice: Voice| -> Vec<u8> {
            let mut sound = vec![[0; 2]; 4 * RATE as usize];
            for (i, part) in sound.chunks_mut(960).enumerate() {
                voice.read(i as i64 * 960..(i as i64 + 1) * 960, part);
            }
            sound.iter().flatten().flat_map(|v| v.to_le_bytes()).collect()
        };
        let mix_of = |path: &Path| {
            let tracks = Arc::new(read_mp4_tracks(path).unwrap());
            let sounds = tracks.iter().filter(|t| !t.is_video).count();
            read(Voice::open(path, &tracks, sounds, u32::MAX).unwrap())
        };

        let tracks = Arc::new(read_mp4_tracks(&src).unwrap());
        assert_eq!(tracks.len(), 10);
        assert_eq!(probe_mp4_audio_track_names(&src)[1..], STEM_NAMES);
        assert_levels(&mix_of(&src), 48_000, [1.0; 8], "mix");
        let stop = std::sync::atomic::AtomicBool::new(false);
        let specs = crate::player::probe_audio_track_specs(&src, &stop);
        assert_eq!(specs.iter().map(|s| s.2.as_str()).collect::<Vec<_>>(), STEM_NAMES);
        for (ord, stream, name) in &specs {
            for table in [tracks.clone(), Arc::default()] {
                let voice = Voice::open(&src, &table, specs.len() - ord, *stream).unwrap();
                assert_levels(&read(voice), 48_000, only(*ord, 1.0), name);
            }
        }

        let out = dir.join("edited.mp4");
        let spec = ClipEditSpec {
            end_secs: 4.0,
            track_volumes: &[(4, 0.5), (7, 1.5)],
            muted_audio_tracks: &[5],
            audio_mute_ranges: &[(6, 0.0, 2.0)],
            speed: 1.0,
            ..Default::default()
        };
        edit_mp4_lossless(&src, &out, &spec).unwrap();
        let kept: Vec<usize> = (0..8).filter(|i| *i != 5).collect();
        let names: Vec<&str> = kept.iter().map(|&i| STEM_NAMES[i]).collect();
        assert_eq!(probe_mp4_audio_track_names(&out)[1..], names);
        let stems = crate::player::decode_audio_tracks_for_export(&out, 4.0);
        assert_eq!(stems.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), names);
        let after = [1.0, 1.0, 1.0, 1.0, 0.5, 0.0, 1.0, 1.5];
        let mut before = after;
        before[6] = 0.0;
        for ((_, pcm), &i) in stems.iter().zip(&kept) {
            assert_levels(pcm, 24_000, only(i, before[i]), STEM_NAMES[i]);
            assert_levels(pcm, 120_000, only(i, after[i]), STEM_NAMES[i]);
        }
        let mix = mix_of(&out);
        assert_levels(&mix, 24_000, before, "edited mix, first half");
        assert_levels(&mix, 120_000, after, "edited mix, second half");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
