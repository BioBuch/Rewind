use std::fs::File;
use std::mem::ManuallyDrop;
use std::path::Path;
use std::sync::Arc;

use windows::core::{Interface, Result, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaType, IMFSample, IMFSourceReader,
    IMFTransform, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video,
    MFSampleExtension_CleanPoint, MFTEnumEx,
    MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
    CODECAPI_AVDecNumWorkerThreads, CODECAPI_AVLowLatencyMode, MFT_CATEGORY_VIDEO_DECODER,
    MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_FRIENDLY_NAME_Attribute,
    MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};
use windows::Win32::System::Com::CoTaskMemFree;

use super::sound::read_all_at;
use super::{
    append_sample_bytes, new_sample, nv12_frame, read_layout, seek_reader, DxvaVideoBlitter, FrameLayout,
    Nv12Frame, Nv12Pool,
};
use crate::remuxer::Mp4Track;
use crate::win_ffi::to_wide_null;

const JUMP: i64 = 1_000_000_000_000;
const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

struct Packet {
    sample: IMFSample,
    pts: i64,
    is_key: bool,
}

pub(super) struct Index {
    tracks: Arc<Vec<Mp4Track>>,
    track: usize,
    keys: Vec<(i64, usize)>,
    shown: Vec<i64>,
    pub end: i64,
}

impl Index {
    pub(super) fn new(tracks: Arc<Vec<Mp4Track>>) -> Option<Self> {
        let track = tracks.iter().position(|t| t.is_video)?;
        let packets = &tracks[track].packets;
        let mut keys: Vec<_> = packets.iter().enumerate().filter(|(_, p)| p.is_key).map(|(i, p)| (p.pts, i)).collect();
        let mut shown: Vec<i64> = packets.iter().filter(|p| !p.hidden()).map(|p| p.pts).collect();
        keys.sort_unstable();
        shown.sort_unstable();
        let end = packets.iter().filter(|p| !p.hidden()).map(|p| p.pts + p.duration).max()?;
        (!keys.is_empty()).then_some(Self { tracks, track, keys, shown, end })
    }

    fn track(&self) -> &Mp4Track {
        &self.tracks[self.track]
    }

    pub(super) fn key_at(&self, pts: i64) -> usize {
        self.keys.partition_point(|k| k.0 <= pts).saturating_sub(1)
    }

    pub(super) fn key_pts(&self, key: usize) -> Option<i64> {
        self.keys.get(key).map(|k| k.0)
    }

    pub(super) fn pictures_per_sec(&self) -> f64 {
        self.shown.len() as f64 * 10_000_000.0 / self.end.max(1) as f64
    }

    pub(super) fn is_shown(&self, pts: i64) -> bool {
        self.shown.binary_search(&pts).is_ok()
    }

    pub(super) fn shown_from(&self, key: usize) -> i64 {
        let from = self.shown.partition_point(|p| *p < self.keys[key].0);
        self.shown[from.min(self.shown.len() - 1)]
    }

    pub(super) fn frame_at(&self, pts: i64) -> i64 {
        self.shown[self.shown.partition_point(|p| *p <= pts).saturating_sub(1)]
    }
}

enum Packets {
    Table { file: File, index: Arc<Index>, next: usize, buf: Vec<u8> },
    Reader { reader: IMFSourceReader, frame_time: i64 },
}

impl Packets {
    fn jump(&mut self, to: i64) {
        match self {
            Packets::Table { index, next, .. } => *next = index.keys[index.key_at(to)].1,
            Packets::Reader { reader, .. } => seek_reader(reader, to),
        }
    }

    fn read(&mut self) -> Result<Option<Packet>> {
        match self {
            Packets::Table { file, index, next, buf } => {
                let track = index.track();
                let Some(p) = track.packets.get(*next) else {
                    return Ok(None);
                };
                *next += 1;
                let head = if p.is_key { track.config.len() } else { 0 };
                buf.clear();
                buf.extend_from_slice(&track.config[..head]);
                buf.resize(head + p.size as usize, 0);
                read_all_at(file, &mut buf[head..], p.offset)?;
                length_prefixed_to_annex_b(buf, head, track.nal_len);
                Ok(Some(Packet { sample: new_sample(buf, p.pts)?, pts: p.pts, is_key: p.is_key }))
            }
            Packets::Reader { reader, .. } => loop {
                let (mut flags, mut pts, mut sample) = (0_u32, 0_i64, None::<IMFSample>);
                unsafe {
                    reader.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut pts), Some(&mut sample))?;
                }
                if flags & 0x02 != 0 {
                    return Ok(None);
                }
                if let Some(sample) = sample {
                    let is_key = unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) }.unwrap_or(0) != 0;
                    return Ok(Some(Packet { sample, pts, is_key }));
                }
            },
        }
    }
}

fn length_prefixed_to_annex_b(buf: &mut Vec<u8>, head: usize, nal_len: usize) {
    if nal_len != 4 {
        let body = buf.split_off(head);
        let mut rest = &body[..];
        while rest.len() > nal_len {
            let len = rest[..nal_len].iter().fold(0, |n, b| n << 8 | *b as usize);
            let end = (nal_len + len).min(rest.len());
            buf.extend_from_slice(&[0, 0, 0, 1]);
            buf.extend_from_slice(&rest[nal_len..end]);
            rest = &rest[end..];
        }
        return;
    }
    let mut at = head;
    while let Some(mark) = buf.get_mut(at..at + 4) {
        let len = u32::from_be_bytes([mark[0], mark[1], mark[2], mark[3]]) as usize;
        mark.copy_from_slice(&[0, 0, 0, 1]);
        at += 4 + len;
    }
}

fn starts_with_hevc_idr(bytes: &[u8]) -> bool {
    let mut at = 0;
    while at + 4 < bytes.len() {
        if bytes[at..at + 3] == [0, 0, 1] {
            let kind = bytes[at + 3] >> 1 & 63;
            if kind < 32 {
                return kind == 19 || kind == 20;
            }
            at += 3;
        }
        at += 1;
    }
    false
}

fn is_from_microsoft(name: &str) -> bool {
    name.starts_with("Microsoft") || name.starts_with("HEVCVideoExtension")
}

unsafe fn software_decoders(subtype: GUID) -> Vec<(String, IMFActivate)> {
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: subtype };
    let (mut list, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
    let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER;
    if MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, flags, Some(&input), None, &mut list, &mut count).is_err() {
        return Vec::new();
    }
    let all = (0..count as usize).filter_map(|i| std::ptr::read(list.add(i)));
    let mut all: Vec<_> = all.map(|a| (friendly_name(&a), a)).collect();
    CoTaskMemFree(Some(list as *const _));
    all.sort_by_key(|(name, _)| !is_from_microsoft(name));
    all
}

unsafe fn friendly_name(decoder: &IMFActivate) -> String {
    let (mut text, mut len) = (PWSTR::null(), 0);
    if decoder.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut text, &mut len).is_err() {
        return String::new();
    }
    let name = String::from_utf16_lossy(text.as_wide());
    CoTaskMemFree(Some(text.0 as *const _));
    name
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Role {
    Play,
    Card,
    KeyFrames,
}

pub(super) enum Step {
    Picture(i64),
    Fed,
    End,
}

pub(super) struct DirectVideo {
    pub(super) name: String,
    decoder: IMFTransform,
    packets: Packets,
    layout: FrameLayout,
    dims: Option<(u32, u32)>,
    is_hevc: bool,
    own_samples: bool,
    out_bytes: u32,
    spare: Option<IMFSample>,
    held: Option<IMFSample>,
    base: i64,
    first: Option<Packet>,
    drained: bool,
    fed_key: i64,
    card: Option<IMFDXGIDeviceManager>,
}

unsafe impl Send for DirectVideo {}

impl DirectVideo {
    pub(super) fn open(path: &Path, index: Option<&Arc<Index>>, role: Role) -> Option<Self> {
        let (mut packets, input, dims, is_hevc) = match index {
            Some(index) => open_table(path, index)?,
            None => open_reader(path)?,
        };
        let subtype = if is_hevc { MFVideoFormat_HEVC } else { MFVideoFormat_H264 };
        for (name, found) in unsafe { software_decoders(subtype) } {
            let Ok(decoder) = (unsafe { found.ActivateObject() }) else {
                continue;
            };
            let mut me = Self {
                name,
                decoder,
                packets,
                layout: FrameLayout::default(),
                dims,
                is_hevc,
                own_samples: false,
                out_bytes: 0,
                spare: None,
                held: None,
                base: 0,
                first: None,
                drained: false,
                fed_key: 0,
                card: None,
            };
            if unsafe { me.start(&input, role) }.is_ok() {
                return Some(me);
            }
            packets = me.packets;
        }
        None
    }

    unsafe fn start(&mut self, input: &IMFMediaType, role: Role) -> Result<()> {
        if role == Role::Card {
            let card = DxvaVideoBlitter::new().ok_or(E_FAIL)?.dxgi_manager;
            self.decoder.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, card.as_raw() as usize)?;
            self.card = Some(card);
        }
        if let Ok(set) = self.decoder.GetAttributes() {
            let small = self.dims.is_none_or(|(w, h)| w as u64 * h as u64 <= 1920 * 1088);
            if role == Role::KeyFrames {
                let _ = set.SetUINT32(&CODECAPI_AVLowLatencyMode, 1);
            } else if role == Role::Play && small {
                let threads = crate::win_ffi::logical_cpu_count().clamp(1, 12) as u32;
                let _ = set.SetUINT32(&CODECAPI_AVDecNumWorkerThreads, threads);
            }
        }
        self.decoder.SetInputType(0, input, 0)?;
        self.choose_output()?;
        self.decoder.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        self.decoder.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
    }

    pub(super) fn codec(&self) -> &'static str {
        if self.is_hevc { "hevc" } else { "h264" }
    }

    pub(super) fn is_on_card(&self) -> bool {
        self.card.is_some()
    }

    unsafe fn choose_output(&mut self) -> Result<()> {
        for i in 0.. {
            let output = self.decoder.GetOutputAvailableType(0, i)?;
            if output.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                self.decoder.SetOutputType(0, &output, 0)?;
                self.layout = read_layout(&output, self.dims);
                break;
            }
        }
        let info = self.decoder.GetOutputStreamInfo(0)?;
        let owns = MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
        self.own_samples = info.dwFlags & owns as u32 != 0;
        self.out_bytes = info.cbSize;
        self.spare = None;
        Ok(())
    }

    pub(super) fn frame_time(&self) -> Option<i64> {
        match &self.packets {
            Packets::Table { .. } => None,
            Packets::Reader { frame_time, .. } => Some(*frame_time),
        }
    }

    pub(super) fn dims(&self) -> (u32, u32) {
        self.dims.unwrap_or((self.layout.width, self.layout.height))
    }

    pub(super) fn fed_key(&self) -> i64 {
        self.fed_key
    }

    pub(super) fn jump(&mut self, to: i64) -> Result<i64> {
        self.base += JUMP;
        self.held = None;
        self.first = None;
        self.fed_key = to;
        self.packets.jump(to);
        let Some(packet) = self.packets.read()? else {
            return Ok(to);
        };
        let mut idr = false;
        if self.is_hevc && !self.drained {
            append_sample_bytes(&packet.sample, |b| idr = starts_with_hevc_idr(b));
        }
        if !idr {
            unsafe { self.decoder.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0) }?;
            self.base = 0;
        }
        self.drained = false;
        self.fed_key = packet.pts;
        self.first = Some(packet);
        Ok(self.fed_key)
    }

    unsafe fn feed(&mut self, packet: &Packet) -> Result<()> {
        if packet.is_key {
            self.fed_key = self.fed_key.max(packet.pts);
        }
        packet.sample.SetSampleTime(self.base + packet.pts)?;
        self.decoder.ProcessInput(0, &packet.sample, 0)
    }

    fn next_packet(&mut self) -> Result<Option<Packet>> {
        match self.first.take() {
            Some(p) => Ok(Some(p)),
            None => self.packets.read(),
        }
    }

    unsafe fn pull(&mut self) -> Result<Option<i64>> {
        loop {
            let give = if self.own_samples {
                None
            } else {
                let spare = self.spare.take().or_else(|| self.held.take());
                let sample = match spare {
                    Some(s) => s,
                    None => new_sample(&vec![0; self.out_bytes as usize], 0)?,
                };
                sample.GetBufferByIndex(0)?.SetCurrentLength(0)?;
                sample.DeleteAllItems()?;
                Some(sample)
            };
            let mut out = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(give), ..Default::default() }];
            let mut status = 0;
            let done = self.decoder.ProcessOutput(0, &mut out, &mut status);
            let sample = ManuallyDrop::take(&mut out[0].pSample);
            ManuallyDrop::drop(&mut out[0].pEvents);
            match done {
                Ok(()) => {
                    let Some(sample) = sample else {
                        return Ok(None);
                    };
                    if self.card.is_some() {
                        sample.GetBufferByIndex(0)?.cast::<IMFDXGIBuffer>()?;
                    }
                    let pts = sample.GetSampleTime()? - self.base;
                    if pts > -JUMP / 2 {
                        self.held = Some(sample);
                        return Ok(Some(pts));
                    }
                    self.spare = (!self.own_samples).then_some(sample);
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.choose_output()?,
                Err(e) => {
                    self.spare = sample.filter(|_| !self.own_samples);
                    return if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT { Ok(None) } else { Err(e) };
                }
            }
        }
    }

    pub(super) fn step(&mut self) -> Result<Step> {
        unsafe {
            if let Some(pts) = self.pull()? {
                return Ok(Step::Picture(pts));
            }
            if self.drained {
                return Ok(Step::End);
            }
            if let Some(packet) = self.next_packet()? {
                self.feed(&packet)?;
                return Ok(Step::Fed);
            }
            self.decoder.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
            self.drained = true;
            Ok(Step::Fed)
        }
    }

    pub(super) fn only_key_picture(&mut self) -> Result<bool> {
        let Some(packet) = self.next_packet()? else {
            return Ok(false);
        };
        unsafe {
            self.feed(&packet)?;
            self.decoder.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
            self.drained = true;
            Ok(self.pull()?.is_some())
        }
    }

    pub(super) fn picture(&self, pool: &mut Nv12Pool) -> Option<Nv12Frame> {
        let mut frame = None;
        append_sample_bytes(self.held.as_ref()?, |raw| frame = nv12_frame(raw, &self.layout, pool));
        frame
    }
}

fn open_table(path: &Path, index: &Arc<Index>) -> Option<(Packets, IMFMediaType, Option<(u32, u32)>, bool)> {
    let track = index.track();
    let is_hevc = match &track.fourcc {
        b"hvc1" | b"hev1" => true,
        b"avc1" | b"avc3" => false,
        _ => return None,
    };
    if track.nal_len == 0 || track.width == 0 || track.height == 0 {
        return None;
    }
    let fps = index.pictures_per_sec().round().clamp(1.0, 1000.0) as u64;
    let input = unsafe {
        let input = MFCreateMediaType().ok()?;
        let subtype = if is_hevc { MFVideoFormat_HEVC } else { MFVideoFormat_H264 };
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
        input.SetGUID(&MF_MT_SUBTYPE, &subtype).ok()?;
        input.SetUINT64(&MF_MT_FRAME_SIZE, (track.width as u64) << 32 | track.height as u64).ok()?;
        input.SetUINT64(&MF_MT_FRAME_RATE, fps << 32 | 1).ok()?;
        input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).ok()?;
        if !track.config.is_empty() {
            input.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &track.config).ok()?;
        }
        input
    };
    let packets = Packets::Table { file: File::open(path).ok()?, index: index.clone(), next: 0, buf: Vec::new() };
    Some((packets, input, Some((track.width, track.height)), is_hevc))
}

fn open_reader(path: &Path) -> Option<(Packets, IMFMediaType, Option<(u32, u32)>, bool)> {
    unsafe {
        let wide = to_wide_null(&path.to_string_lossy());
        let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None).ok()?;
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
        reader.SetStreamSelection(FIRST_VIDEO, true).ok()?;
        let input = reader.GetNativeMediaType(FIRST_VIDEO, 0).ok()?;
        let subtype = input.GetGUID(&MF_MT_SUBTYPE).ok()?;
        let is_hevc = subtype == MFVideoFormat_HEVC;
        if !is_hevc && subtype != MFVideoFormat_H264 {
            return None;
        }
        let dims = super::read_native_dims(&reader, FIRST_VIDEO);
        let rate = input.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(60 << 32 | 1);
        let (num, den) = super::unpack_u32_pair(rate);
        let frame_time = den.max(1) as i64 * 10_000_000 / num.max(1) as i64;
        Some((Packets::Reader { reader, frame_time }, input.cast().ok()?, dims, is_hevc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remuxer::Mp4Packet;

    #[test]
    fn length_prefixes_of_any_size_become_start_codes() {
        for nal_len in 1..=4_usize {
            let mut buf = vec![9, 9];
            for nal in [&[1_u8, 2, 3][..], &[4]] {
                buf.extend_from_slice(&(nal.len() as u32).to_be_bytes()[4 - nal_len..]);
                buf.extend_from_slice(nal);
            }
            length_prefixed_to_annex_b(&mut buf, 2, nal_len);
            assert_eq!(buf, [9, 9, 0, 0, 0, 1, 1, 2, 3, 0, 0, 0, 1, 4]);
            let mut damaged = vec![0xFF; 11];
            length_prefixed_to_annex_b(&mut damaged, 3, nal_len);
        }
    }

    #[test]
    fn microsoft_decoders_come_first_and_keep_their_order() {
        let mut names = ["Other HEVC", "HEVCVideoExtension", "", "Microsoft H264 Video Decoder MFT"];
        names.sort_by_key(|name| !is_from_microsoft(name));
        assert_eq!(names, ["HEVCVideoExtension", "Microsoft H264 Video Decoder MFT", "Other HEVC", ""]);
    }

    #[test]
    fn only_idr_pictures_allow_a_jump_without_a_flush() {
        let with = |kind: u8| [0, 0, 0, 1, 32 << 1, 1, 7, 0, 0, 1, 35 << 1, 1, 0, 0, 1, kind << 1, 1, 5, 5];
        assert!(starts_with_hevc_idr(&with(19)) && starts_with_hevc_idr(&with(20)));
        assert!(!starts_with_hevc_idr(&with(21)) && !starts_with_hevc_idr(&with(1)));
        assert!(!starts_with_hevc_idr(&[0, 0, 1]) && !starts_with_hevc_idr(&[]));
    }

    #[test]
    fn a_time_finds_the_picture_on_screen_and_its_key_frame() {
        let packet = |pts, duration, is_key| Mp4Packet { offset: 0, size: 0, pts, duration, is_key };
        let packets = vec![
            packet(0, 111, true),
            packet(111, 100_000, false),
            packet(300_111, 100_000, false),
            packet(100_111, 100_000, false),
            packet(200_111, 100_000, false),
            packet(400_111, 100_000, true),
        ];
        let track = Mp4Track {
            is_video: true,
            fourcc: *b"hvc1",
            width: 2,
            height: 2,
            config: Vec::new(),
            nal_len: 4,
            edit_start: 0.0,
            packets,
        };
        let index = Index::new(Arc::new(vec![track])).unwrap();
        assert_eq!(index.end, 500_111);
        assert_eq!([0, 111, 200_110, 200_111, 399_000, 9_000_000].map(|t| index.frame_at(t)), [111, 111, 100_111, 200_111, 300_111, 400_111]);
        assert_eq!([0, 111, 400_111].map(|t| index.is_shown(t)), [false, true, true]);
        assert_eq!([0, 1].map(|key| index.shown_from(key)), [111, 400_111]);
        assert_eq!([0, 400_110, 400_111].map(|t| index.key_pts(index.key_at(t))), [Some(0), Some(0), Some(400_111)]);
    }
}
