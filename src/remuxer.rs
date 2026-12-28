use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::mem::ManuallyDrop;
use std::ops::Range;
use std::path::Path;

use windows::core::GUID;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFSample, IMFTransform, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFShutdown, MFStartup, MFTEnumEx, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFT_CATEGORY_AUDIO_ENCODER, MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_ENUM_FLAG_SYNCMFT, MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER, MFT_REGISTER_TYPE_INFO,
    MFSTARTUP_NOSOCKET, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AAC_PAYLOAD_TYPE,
    MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_USER_DATA, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

use crate::config::{
    clean_track_name, fallback_track_name, ContainerFormat, VideoCodec, MAX_CUSTOM_AUDIO_TRACKS,
};
use crate::player::SoundWriter;
use crate::ring_buffer::{EncodedPacket, PacketTrack};

const MF_MEDIATYPE_AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);
pub const MIX_TRACK_NAME: &str = "Rewind Mix";
pub(crate) const UNNAMED_TRACK_NAME: &str = "Rewind Audio";
const MIC_STEM: usize = 3;
const BUILT_IN_STEMS: [(PacketTrack, &str, u32); 4] = [
    (PacketTrack::GameAudio, "Game Audio", 24_000),
    (PacketTrack::VoiceAudio, "Voice", 16_000),
    (PacketTrack::MusicAudio, "Music", 16_000),
    (PacketTrack::MicAudio, "Microphone", 16_000),
];
const CUSTOM_STEM_BYTES_PER_SEC: u32 = 16_000;

pub fn is_mix_track_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("Master Mix") || name.eq_ignore_ascii_case(MIX_TRACK_NAME)
}

#[derive(Debug, Clone)]
pub struct Mp4Metadata {
    pub duration_secs: f32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub track_count: usize,
}

#[derive(Debug, Clone)]
struct MuxedSample {
    offset: u64,
    size: u32,
    duration_ticks: u32,
    cts_offset: i32,
    is_sync: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn mux_packets_to_file(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    container: ContainerFormat,
    separate_audio_tracks: bool,
    custom_track_names: &[String],
) -> Result<(), String> {
    let vpath = crate::win_ffi::verbatim_path(path);
    if let Some(parent) = vpath.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            if e.raw_os_error() == Some(206) || path.as_os_str().len() >= 240 {
                "path too long — choose a shorter clips folder".to_owned()
            } else {
                format!("create_dir_all failed: {e}")
            }
        })?;
    }
    let res = match container {
        ContainerFormat::Mp4 => mux_packets_to_mp4(
            &vpath,
            packets,
            width,
            height,
            fps,
            codec,
            separate_audio_tracks,
            custom_track_names,
        ),
        ContainerFormat::Mkv => mux_packets_to_mkv(
            &vpath,
            packets,
            width,
            height,
            fps,
            codec,
            separate_audio_tracks,
            custom_track_names,
        ),
    };
    res.map_err(|e| {
        if path.as_os_str().len() >= 240 && e.contains("206") {
            "path too long — choose a shorter clips folder".to_owned()
        } else {
            e
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub fn mux_packets_to_mp4(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    separate_audio_tracks: bool,
    custom_track_names: &[String],
) -> Result<(), String> {
    let mut video_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::Video)
        .collect();
    if video_pkts.is_empty() {
        return Err("No video packets in snapshot".to_owned());
    }
    video_pkts.sort_by_key(|p| p.pts_100ns);
    let (v_start, total_frames) = video_timeline_span(&video_pkts);
    let stems = sound_stems(packets, custom_track_names, v_start, total_frames);
    let layers: Vec<&dyn PcmSource> = stems.iter().map(|s| &s.pcm as &dyn PcmSource).collect();
    let master_pcm = TimelineMix::new(&layers);

    let mut sps_list: Vec<Vec<u8>> = Vec::new();
    let mut pps_list: Vec<Vec<u8>> = Vec::new();
    let mut vps_list: Vec<Vec<u8>> = Vec::new();

    let video_timescale = 90_000_u32;
    let _default_frame_ticks = (video_timescale / fps.max(1)).max(1);

struct RemuxTmpGuard(Option<std::path::PathBuf>);
impl Drop for RemuxTmpGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

    let tmp_path = path.with_extension("mp4.tmp");
    let mut tmp_guard = RemuxTmpGuard(Some(tmp_path.clone()));
    let mut f = BufWriter::with_capacity(
        256 * 1024,
        File::create(&tmp_path).map_err(|e| format!("create tmp mp4: {e}"))?,
    );

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"isom");
    ftyp.extend_from_slice(&512_u32.to_be_bytes());
    ftyp.extend_from_slice(b"isomiso2avc1mp41");
    write_box(&mut f, *b"ftyp", &ftyp).map_err(|e| format!("write ftyp: {e}"))?;

    let mdat_pos = begin_mdat(&mut f)?;
    let mut write_pos = f.stream_position().map_err(|e| e.to_string())?;

    let mut vid_samples = Vec::with_capacity(video_pkts.len());
    let mut vid_total_ticks: u64 = 0;
    let mut prev_vid_ticks: u64 = 0;
    for (idx, vp) in video_pkts.iter().enumerate() {
        let next_end_rel_100ns = if idx + 1 < video_pkts.len() {
            (video_pkts[idx + 1].pts_100ns - v_start).max(0) as u64
        } else {
            ((vp.pts_100ns - v_start).max(0) + vp.duration_100ns.max(50_000)) as u64
        };
        let target_ticks =
            ((next_end_rel_100ns as u128 * video_timescale as u128 + 5_000_000) / 10_000_000) as u64;
        let ticks = target_ticks
            .saturating_sub(prev_vid_ticks)
            .max(1)
            .min(u32::MAX as u64) as u32;

        let mut mp4_sample = Vec::with_capacity(vp.data.len() + 16);
        let mut is_sync = vp.is_idr_keyframe;

        if codec == VideoCodec::Av1 {
            mp4_sample.extend_from_slice(&vp.data);
        } else {
            let nals = split_annex_b_nals(&vp.data);
            if nals.is_empty() {
                mp4_sample.extend_from_slice(&(vp.data.len() as u32).to_be_bytes());
                mp4_sample.extend_from_slice(&vp.data);
            } else {
                for nal in nals {
                    if nal.is_empty() {
                        continue;
                    }
                    match codec {
                        VideoCodec::H264 => {
                            let nal_type = nal[0] & 0x1F;
                            if nal_type == 7 {
                                if sps_list.is_empty() {
                                    sps_list.push(nal.to_vec());
                                }
                            } else if nal_type == 8 {
                                if pps_list.is_empty() {
                                    pps_list.push(nal.to_vec());
                                }
                            } else {
                                if nal_type == 5 {
                                    is_sync = true;
                                }
                                mp4_sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                                mp4_sample.extend_from_slice(nal);
                            }
                        }
                        VideoCodec::Hevc => {
                            let nal_type = (nal[0] >> 1) & 0x3F;
                            if nal_type == 32 {
                                if vps_list.is_empty() {
                                    vps_list.push(nal.to_vec());
                                }
                            } else if nal_type == 33 {
                                if sps_list.is_empty() {
                                    sps_list.push(nal.to_vec());
                                }
                            } else if nal_type == 34 {
                                if pps_list.is_empty() {
                                    pps_list.push(nal.to_vec());
                                }
                            } else {
                                if (19..=21).contains(&nal_type) {
                                    is_sync = true;
                                }
                                mp4_sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                                mp4_sample.extend_from_slice(nal);
                            }
                        }
                        VideoCodec::Av1 => {}
                    }
                }
            }
        }

        if !mp4_sample.is_empty() {
            prev_vid_ticks += ticks as u64;
            let off = write_pos;
            f.write_all(&mp4_sample).map_err(|e| e.to_string())?;
            write_pos += mp4_sample.len() as u64;
            vid_samples.push(MuxedSample {
                offset: off,
                size: mp4_sample.len() as u32,
                duration_ticks: ticks,
                cts_offset: 0,
                is_sync,
            });
            vid_total_ticks += ticks as u64;
        }
    }

    if vid_samples.is_empty() {
        return Err("Video packets produced zero MP4 samples".to_owned());
    }

    let audio_timescale = 48_000_u32;
    struct MuxedAudioTrack {
        name: String,
        samples: Vec<MuxedSample>,
        total_ticks: u64,
        stsd: Vec<u8>,
        enabled: bool,
        alternate_group: u16,
    }
    let mut audio_tracks_out: Vec<MuxedAudioTrack> = Vec::new();
    if master_pcm.byte_len() > 0 {
        let (samples, total_ticks, stsd) = write_encoded_audio_pcm_bitrate(&mut f, &master_pcm, 24_000)?;
        if !samples.is_empty() {
            audio_tracks_out.push(MuxedAudioTrack {
                name: MIX_TRACK_NAME.to_owned(),
                samples,
                total_ticks,
                stsd,
                enabled: true,
                alternate_group: 0,
            });
        }
    }
    if separate_audio_tracks {
        for SoundStem { name, pcm, bytes_per_sec } in stems {
            if pcm.byte_len() > 0 {
                let (samples, total_ticks, stsd) = write_encoded_audio_pcm_bitrate(&mut f, &pcm, bytes_per_sec)?;
                if !samples.is_empty() {
                    audio_tracks_out.push(MuxedAudioTrack {
                        name,
                        samples,
                        total_ticks,
                        stsd,
                        enabled: false,
                        alternate_group: 1,
                    });
                }
            }
        }
    }

    finish_mdat(&mut f, mdat_pos)?;

    let movie_timescale = 1000_u32;
    let movie_dur_ms = ((vid_total_ticks * movie_timescale as u64) / video_timescale as u64).max(1) as u32;

    let mut moov_body = Vec::new();
    let next_track_id = 2 + audio_tracks_out.len() as u32;
    moov_body.extend_from_slice(&build_mvhd(movie_timescale, movie_dur_ms, next_track_id));

    let v_stsd = build_video_stsd(codec, width, height, &vps_list, &sps_list, &pps_list, true);
    moov_body.extend_from_slice(&build_video_trak(
        1,
        movie_dur_ms,
        video_timescale,
        vid_total_ticks,
        width,
        height,
        &v_stsd,
        &vid_samples,
    ));

    for (idx, tr) in audio_tracks_out.iter().enumerate() {
        let dur_ms = ((tr.total_ticks * movie_timescale as u64) / audio_timescale as u64).max(1) as u32;
        moov_body.extend_from_slice(&build_audio_trak(
            (idx + 2) as u32,
            dur_ms,
            audio_timescale,
            tr.total_ticks,
            &tr.stsd,
            &tr.samples,
            tr.name.as_bytes(),
            tr.enabled,
            tr.alternate_group,
        ));
    }

    write_box(&mut f, *b"moov", &moov_body).map_err(|e| format!("write moov: {e}"))?;
    f.flush().map_err(|e| e.to_string())?;
    drop(f);

    if path.exists() {
        return Err(format!("Output file already exists: {}", path.display()));
    }
    fs::rename(&tmp_path, path).map_err(|e| format!("rename mp4: {e}"))?;
    tmp_guard.0 = None;
    Ok(())
}

struct SoundStem<'a> {
    name: String,
    pcm: TrackTimeline<'a>,
    bytes_per_sec: u32,
}

fn sound_stems<'a>(
    packets: &'a [EncodedPacket],
    custom_track_names: &[String],
    v_start: i64,
    total_frames: usize,
) -> Vec<SoundStem<'a>> {
    let built_in = BUILT_IN_STEMS.map(|(track, name, bytes_per_sec)| (track, name.to_owned(), bytes_per_sec));
    let custom = (0..MAX_CUSTOM_AUDIO_TRACKS).map(|slot| {
        let name = custom_track_label(custom_track_names, slot);
        (PacketTrack::CustomAudio(slot as u8), name, CUSTOM_STEM_BYTES_PER_SEC)
    });
    built_in
        .into_iter()
        .chain(custom)
        .map(|(track, name, bytes_per_sec)| SoundStem {
            name,
            pcm: TrackTimeline::new(packets, track, v_start, total_frames),
            bytes_per_sec,
        })
        .collect()
}

fn custom_track_label(names: &[String], slot: usize) -> String {
    let name = names.get(slot).map(|n| clean_track_name(n)).unwrap_or_default();
    if name.is_empty() || is_mix_track_name(&name) || name.eq_ignore_ascii_case(UNNAMED_TRACK_NAME) {
        fallback_track_name(slot)
    } else {
        name
    }
}

fn video_timeline_span(video_pkts: &[&EncodedPacket]) -> (i64, usize) {
    let v_start = video_pkts
        .iter()
        .map(|p| p.pts_100ns)
        .min()
        .unwrap_or(0);
    let v_end = video_pkts
        .iter()
        .map(|p| p.pts_100ns.saturating_add(p.duration_100ns))
        .max()
        .unwrap_or(v_start);
    let span_100ns = (v_end - v_start).max(100_000);
    let total_frames = (((span_100ns as i128 * 48_000) / 10_000_000) as usize).max(480);
    (v_start, total_frames)
}

trait PcmSource {
    fn byte_len(&self) -> usize;
    fn read_at(&self, offset: usize, out: &mut [u8]);
}

impl PcmSource for [u8] {
    fn byte_len(&self) -> usize {
        self.len()
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) {
        out.copy_from_slice(&self[offset..offset + out.len()]);
    }
}

struct TimelineSegment<'a> {
    start: usize,
    pcm: &'a [u8],
}

struct TrackTimeline<'a> {
    segments: Vec<TimelineSegment<'a>>,
    total_bytes: usize,
}

impl<'a> TrackTimeline<'a> {
    fn new(
        packets: &'a [EncodedPacket],
        track: PacketTrack,
        v_start: i64,
        total_frames: usize,
    ) -> Self {
        let mut segments: Vec<TimelineSegment<'a>> = Vec::new();
        let mut cursor_frame = 0_usize;
        let mut initialized = false;
        let mut has_packets = false;
        for p in packets.iter().filter(|p| p.track == track) {
            has_packets = true;
            if p.pts_100ns + p.duration_100ns <= v_start {
                continue;
            }
            let raw_frames = p.data.len() / 4;
            if raw_frames == 0 {
                continue;
            }
            let skip_frames = if p.pts_100ns < v_start {
                ((((v_start - p.pts_100ns) as i128) * 48_000) / 10_000_000) as usize
            } else {
                0
            };
            if skip_frames >= raw_frames {
                continue;
            }
            let rel_100ns = (p.pts_100ns - v_start).max(0);
            let target_frame = ((rel_100ns as i128 * 48_000) / 10_000_000) as usize;
            if !initialized || (target_frame as isize - cursor_frame as isize).abs() > 48 {
                cursor_frame = target_frame;
                initialized = true;
            }
            if cursor_frame >= total_frames {
                break;
            }
            let frames = (raw_frames - skip_frames).min(total_frames - cursor_frame);
            let start = cursor_frame * 4;
            while let Some(last) = segments.last_mut() {
                if last.start + last.pcm.len() <= start {
                    break;
                }
                if last.start < start {
                    last.pcm = &last.pcm[..start - last.start];
                    break;
                }
                segments.pop();
            }
            segments.push(TimelineSegment {
                start,
                pcm: &p.data[skip_frames * 4..(skip_frames + frames) * 4],
            });
            cursor_frame += frames;
        }
        Self {
            segments,
            total_bytes: if has_packets { total_frames * 4 } else { 0 },
        }
    }
}

impl PcmSource for TrackTimeline<'_> {
    fn byte_len(&self) -> usize {
        self.total_bytes
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) {
        out.fill(0);
        let end = offset + out.len();
        let first = self
            .segments
            .partition_point(|s| s.start + s.pcm.len() <= offset);
        for seg in self.segments[first..].iter().take_while(|s| s.start < end) {
            let from = seg.start.max(offset);
            let to = (seg.start + seg.pcm.len()).min(end);
            out[from - offset..to - offset]
                .copy_from_slice(&seg.pcm[from - seg.start..to - seg.start]);
        }
    }
}

const MIX_CHUNK_BYTES: usize = 4096;

struct TimelineMix<'a> {
    layers: Vec<&'a dyn PcmSource>,
    scale: f32,
    total_bytes: usize,
}

impl<'a> TimelineMix<'a> {
    fn new(layers: &[&'a dyn PcmSource]) -> Self {
        let layers: Vec<_> = layers.iter().copied().filter(|l| l.byte_len() > 0).collect();
        let mut mix = Self {
            total_bytes: layers.first().map_or(0, |l| l.byte_len()),
            layers,
            scale: 1.0,
        };
        let mut sums = [0_i32; MIX_CHUNK_BYTES / 2];
        let mut max_abs = 0_i32;
        for offset in (0..mix.total_bytes).step_by(MIX_CHUNK_BYTES) {
            let len = MIX_CHUNK_BYTES.min(mix.total_bytes - offset);
            max_abs = max_abs.max(mix.sum_at(offset, &mut sums[..len / 2]));
        }
        if max_abs > i16::MAX as i32 {
            mix.scale = i16::MAX as f32 / max_abs as f32;
        }
        mix
    }

    fn sum_at(&self, offset: usize, sums: &mut [i32]) -> i32 {
        let mut chunk = [0_u8; MIX_CHUNK_BYTES];
        let chunk = &mut chunk[..sums.len() * 2];
        sums.fill(0);
        let mut max_abs = 0;
        for layer in &self.layers {
            layer.read_at(offset, chunk);
            for (sum, b) in sums.iter_mut().zip(chunk.as_chunks::<2>().0) {
                *sum += i16::from_le_bytes(*b) as i32;
                max_abs = max_abs.max(sum.abs());
            }
        }
        max_abs
    }
}

impl PcmSource for TimelineMix<'_> {
    fn byte_len(&self) -> usize {
        self.total_bytes
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) {
        let mut sums = [0_i32; MIX_CHUNK_BYTES / 2];
        for (i, part) in out.chunks_mut(MIX_CHUNK_BYTES).enumerate() {
            let sums = &mut sums[..part.len() / 2];
            self.sum_at(offset + i * MIX_CHUNK_BYTES, sums);
            for (sum, dst) in sums.iter().zip(part.as_chunks_mut::<2>().0) {
                let v = if self.scale < 1.0 {
                    (*sum as f32 * self.scale).round() as i32
                } else {
                    *sum
                };
                *dst = (v.clamp(i16::MIN as i32, i16::MAX as i32) as i16).to_le_bytes();
            }
        }
    }
}

struct EditedTrack<'a> {
    pcm: &'a [u8],
    gain: f32,
    mutes: Vec<Range<usize>>,
    parts: Vec<(usize, Range<usize>)>,
}

impl<'a> EditedTrack<'a> {
    fn new(spec: &ClipEditSpec<'_>, track: usize, pcm: &'a [u8], kept: &[(f32, f32)]) -> Self {
        let bytes = |from: f32, to: f32| {
            let at = |secs: f32| (secs.max(0.0) * 48_000.0) as usize * 4;
            at(from)..at(to.max(from))
        };
        let mutes = spec
            .audio_mute_ranges
            .iter()
            .filter(|&&(t, _, _)| t == track)
            .map(|&(_, a, b)| bytes(a.min(b), a.max(b)))
            .collect();
        let mut at = 0;
        let parts = kept
            .iter()
            .map(|&(from, to)| {
                let source = bytes(from, to);
                let start = at;
                at += source.len();
                (start, source)
            })
            .collect();
        Self { pcm, gain: gain_of(spec, track), mutes, parts }
    }
}

impl PcmSource for EditedTrack<'_> {
    fn byte_len(&self) -> usize {
        self.parts.last().map_or(0, |(start, source)| start + source.len())
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) {
        out.fill(0);
        if self.gain <= 0.001 {
            return;
        }
        let end = offset + out.len();
        for (start, source) in &self.parts {
            let from = offset.max(*start);
            let to = end.min(start + source.len());
            if from >= to {
                continue;
            }
            let first = source.start + from - start;
            let frames = out[from - offset..to - offset].as_chunks_mut::<4>().0;
            let sound = self.pcm.get(first..).unwrap_or_default().as_chunks::<4>().0;
            for (i, (dst, frame)) in frames.iter_mut().zip(sound).enumerate() {
                if self.mutes.iter().any(|m| m.contains(&(first + i * 4))) {
                    continue;
                }
                for (dst, v) in dst.as_chunks_mut::<2>().0.iter_mut().zip(frame.as_chunks::<2>().0) {
                    let v = (i16::from_le_bytes(*v) as f32 * self.gain).round();
                    *dst = (v.clamp(i16::MIN as f32, i16::MAX as f32) as i16).to_le_bytes();
                }
            }
        }
    }
}

fn write_edited_sound<W: Write + Seek>(
    f: &mut W,
    sound: &impl PcmSource,
    speed: f32,
) -> Result<(Vec<MuxedSample>, u64, Vec<u8>), String> {
    let failed = || "Could not save the sound of this clip".to_owned();
    let (written, bytes) = if speed == 1.0 {
        (write_encoded_audio_pcm_bitrate(f, sound, 24_000)?, sound.byte_len())
    } else {
        let mut stretched = SoundWriter::new((sound.byte_len() as f64 / speed as f64) as usize + 4);
        let mut pushed = Ok(());
        crate::stretch::stretch_parts(
            sound.byte_len(),
            speed,
            |r| {
                let mut part = vec![0; r.len()];
                sound.read_at(r.start, &mut part);
                part
            },
            |part| {
                if pushed.is_ok() {
                    pushed = stretched.push(part);
                }
            },
        );
        pushed.map_err(|e| format!("{}: {e}", failed()))?;
        let stretched = stretched.finish()?;
        (write_encoded_audio_pcm_bitrate(f, &*stretched, 24_000)?, stretched.len())
    };
    if written.0.is_empty() || sound_is_cut_short(written.1, (bytes / 4) as u64) {
        return Err(failed());
    }
    Ok(written)
}

fn write_encoded_audio_pcm_bitrate<W: Write + Seek>(
    f: &mut W,
    pcm_all: &(impl PcmSource + ?Sized),
    avg_bytes_per_sec: u32,
) -> Result<(Vec<MuxedSample>, u64, Vec<u8>), String> {
    if pcm_all.byte_len() < 4 {
        return Ok((Vec::new(), 0, Vec::new()));
    }

    if let Some((aac_frames, asc)) = encode_pcm_to_aac_with_bitrate(pcm_all, avg_bytes_per_sec) {
        if !aac_frames.is_empty() {
            let mut out = Vec::with_capacity(aac_frames.len());
            let mut total_ticks = 0_u64;
            let mut cur_off = f.stream_position().map_err(|e| e.to_string())?;
            for frame in aac_frames {
                let off = cur_off;
                f.write_all(&frame).map_err(|e| e.to_string())?;
                cur_off += frame.len() as u64;
                out.push(MuxedSample {
                    offset: off,
                    size: frame.len() as u32,
                    duration_ticks: 1024,
                    cts_offset: 0,
                    is_sync: true,
                });
                total_ticks += 1024;
            }
            return Ok((out, total_ticks, build_aac_stsd(&asc)));
        }
    }

    let mut out = Vec::new();
    let mut total_frames = 0_u64;
    let mut cur_off = f.stream_position().map_err(|e| e.to_string())?;
    let mut buf = [0_u8; 4096];
    for start in (0..pcm_all.byte_len()).step_by(4096) {
        let chunk = &mut buf[..4096.min(pcm_all.byte_len() - start)];
        pcm_all.read_at(start, chunk);
        let frames = (chunk.len() / 4) as u32;
        if frames == 0 {
            continue;
        }
        let byte_len = (frames as usize) * 4;
        let off = cur_off;
        f.write_all(&chunk[..byte_len]).map_err(|e| e.to_string())?;
        cur_off += byte_len as u64;
        out.push(MuxedSample {
            offset: off,
            size: byte_len as u32,
            duration_ticks: frames,
            cts_offset: 0,
            is_sync: true,
        });
        total_frames += frames as u64;
    }
    Ok((out, total_frames, build_pcm_sowt_stsd()))
}

fn encode_pcm_to_aac(pcm_48k_stereo: &(impl PcmSource + ?Sized)) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
    encode_pcm_to_aac_with_bitrate(pcm_48k_stereo, 24_000)
}

fn encode_pcm_to_aac_with_bitrate(
    pcm_48k_stereo: &(impl PcmSource + ?Sized),
    avg_bytes_per_sec: u32,
) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
    if pcm_48k_stereo.byte_len() < 4096 {
        return None;
    }
    unsafe {
        struct ComMfGuard(bool, bool);
        impl Drop for ComMfGuard {
            fn drop(&mut self) {
                unsafe {
                    if self.1 {
                        let _ = MFShutdown();
                    }
                    if self.0 {
                        windows::Win32::System::Com::CoUninitialize();
                    }
                }
            }
        }
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mut _guard = ComMfGuard(com_ok, false);
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).ok()?;
        _guard.1 = true;

        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MF_MEDIATYPE_AUDIO,
            guidSubtype: MFAudioFormat_AAC,
        };
        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0_u32;
        MFTEnumEx(
            MFT_CATEGORY_AUDIO_ENCODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            None,
            Some(&out_info),
            &mut activates,
            &mut count,
        )
        .ok()?;

        if count == 0 || activates.is_null() {
            if !activates.is_null() {
                CoTaskMemFree(Some(activates as *const _));
            }
            return None;
        }

        let mut mft_opt: Option<IMFTransform> = None;
        for i in 0..count as usize {
            if mft_opt.is_none() {
                if let Some(act) = &*activates.add(i) {
                    mft_opt = act.ActivateObject::<IMFTransform>().ok();
                }
            }
            std::ptr::drop_in_place(activates.add(i));
        }
        CoTaskMemFree(Some(activates.cast()));

        let mft = mft_opt?;

        let res = (|| -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
            let in_mt = MFCreateMediaType().ok()?;
            in_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_AUDIO).ok()?;
            in_mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).ok()?;
            in_mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok()?;
            in_mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000).ok()?;
            in_mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok()?;
            in_mt.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 48_000 * 4).ok()?;
            mft.SetInputType(0, &in_mt, 0).ok()?;

            let out_mt = MFCreateMediaType().ok()?;
            out_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_AUDIO).ok()?;
            out_mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok()?;
            out_mt
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, avg_bytes_per_sec)
                .ok()?;
            out_mt.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0).ok()?;
            mft.SetOutputType(0, &out_mt, 0).ok()?;

            let mut asc = vec![0x11_u8, 0x90_u8];
            if let Ok(cur_out) = mft.GetOutputCurrentType(0) {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len = 0_u32;
                if cur_out.GetAllocatedBlob(&MF_MT_USER_DATA, &mut ptr, &mut len).is_ok()
                    && !ptr.is_null()
                {
                    let slice = std::slice::from_raw_parts(ptr, len as usize);
                    if slice.len() > 12 {
                        asc = slice[12..].to_vec();
                    }
                    CoTaskMemFree(Some(ptr.cast()));
                }
            }

            let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

            let mut aac_frames = Vec::new();
            let chunk_bytes = 4096_usize;
            let mut pts_100ns = 0_i64;
            let frame_dur = (1024_i64 * 10_000_000) / 48_000;

            for start in (0..pcm_48k_stereo.byte_len()).step_by(chunk_bytes) {
                let len = chunk_bytes.min(pcm_48k_stereo.byte_len() - start);
                let fed = (|| -> windows::core::Result<()> {
                    let buf = MFCreateMemoryBuffer(len as u32)?;
                    let mut ptr: *mut u8 = std::ptr::null_mut();
                    buf.Lock(&mut ptr, None, None)?;
                    pcm_48k_stereo.read_at(start, std::slice::from_raw_parts_mut(ptr, len));
                    buf.Unlock()?;
                    buf.SetCurrentLength(len as u32)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buf)?;
                    sample.SetSampleTime(pts_100ns)?;
                    sample.SetSampleDuration(frame_dur)?;
                    feed_aac_encoder(&mft, &sample, &mut aac_frames)
                })();
                if let Err(e) = fed {
                    crate::log::warn("remuxer", &format!("AAC encoder stopped at byte {start}, saving plain PCM: {e}"));
                    return None;
                }
                pts_100ns += frame_dur;
            }

            let drained = mft
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
                .and_then(|()| drain_aac_outputs(&mft, &mut aac_frames));
            if let Err(e) = drained {
                crate::log::warn("remuxer", &format!("AAC encoder did not finish, saving plain PCM: {e}"));
                return None;
            }
            let (got, wanted) = (aac_frames.len() as u64 * 1024, pcm_48k_stereo.byte_len() as u64 / 4);
            if sound_is_cut_short(got, wanted) {
                crate::log::warn(
                    "remuxer",
                    &format!("AAC sound has {got} of {wanted} samples, saving plain PCM"),
                );
                return None;
            }

            Some((aac_frames, asc))
        })();

        res
    }
}

fn sound_is_cut_short(got_samples: u64, wanted_samples: u64) -> bool {
    wanted_samples.saturating_sub(got_samples) > 24_000.min((wanted_samples / 10).max(2_048))
}

unsafe fn feed_aac_encoder(
    mft: &IMFTransform,
    sample: &IMFSample,
    out: &mut Vec<Vec<u8>>,
) -> windows::core::Result<()> {
    match mft.ProcessInput(0, sample, 0) {
        Err(e) if e.code() == MF_E_NOTACCEPTING => {
            drain_aac_outputs(mft, out)?;
            mft.ProcessInput(0, sample, 0)?;
        }
        fed => fed?,
    }
    drain_aac_outputs(mft, out)
}

unsafe fn drain_aac_outputs(mft: &IMFTransform, out: &mut Vec<Vec<u8>>) -> windows::core::Result<()> {
    let info = mft.GetOutputStreamInfo(0)?;
    let mft_alloc = (info.dwFlags & 0x0000_0100) != 0;
    loop {
        let sample_opt = if mft_alloc {
            None
        } else {
            let s = MFCreateSample()?;
            let b = MFCreateMemoryBuffer(info.cbSize.max(8192))?;
            s.AddBuffer(&b)?;
            Some(s)
        };
        let mut out_buf = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample_opt),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0_u32;
        let res = mft.ProcessOutput(0, std::slice::from_mut(&mut out_buf), &mut status);
        let _events = ManuallyDrop::into_inner(out_buf.pEvents);
        if let Some(sample) = ManuallyDrop::into_inner(out_buf.pSample) {
            if res.is_ok() {
                let buf = sample.ConvertToContiguousBuffer()?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len = 0_u32;
                buf.Lock(&mut ptr, None, Some(&mut len))?;
                if !ptr.is_null() && len > 0 {
                    out.push(std::slice::from_raw_parts(ptr, len as usize).to_vec());
                }
                buf.Unlock()?;
            }
        }
        match res {
            Ok(()) => continue,
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
            Err(e) => return Err(e),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn mux_packets_to_mkv(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    separate_audio_tracks: bool,
    custom_track_names: &[String],
) -> Result<(), String> {
    let mut video_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::Video)
        .collect();
    if video_pkts.is_empty() {
        return Err("No video packets in snapshot".to_owned());
    }
    video_pkts.sort_by_key(|p| p.pts_100ns);
    let (v_start, total_frames) = video_timeline_span(&video_pkts);
    let max_end_pts = video_pkts
        .iter()
        .map(|p| p.pts_100ns.saturating_add(p.duration_100ns))
        .max()
        .unwrap_or(v_start);
    let duration_ticks = (((max_end_pts.saturating_sub(v_start)).max(10_000)) as f64) / 1_000.0;

    let mut out = Vec::with_capacity(256 * 1024);

    let mut ebml = Vec::new();
    ebml_uint(&mut ebml, 0x4286, 1);
    ebml_uint(&mut ebml, 0x42F7, 1);
    ebml_uint(&mut ebml, 0x42F2, 4);
    ebml_uint(&mut ebml, 0x42F3, 8);
    ebml_str(&mut ebml, 0x4282, b"matroska");
    ebml_uint(&mut ebml, 0x4287, 4);
    ebml_uint(&mut ebml, 0x4285, 2);
    ebml_master(&mut out, 0x1A45DFA3, &ebml);

    let mut seg = Vec::new();

    let mut info = Vec::new();
    ebml_uint(&mut info, 0x2AD7B1, 100_000);
    ebml_str(&mut info, 0x4D80, b"Rewind Lossless Remuxer");
    ebml_str(&mut info, 0x5741, b"Rewind");
    ebml_f64(&mut info, 0x4489, duration_ticks);
    ebml_master(&mut seg, 0x1549A966, &info);

    let mut tracks = Vec::new();
    let codec_id = match codec {
        VideoCodec::Hevc => b"V_MPEGH/ISO/HEVC".as_slice(),
        VideoCodec::Av1 => b"V_AV1".as_slice(),
        VideoCodec::H264 => b"V_MPEG4/ISO/AVC".as_slice(),
    };
    let mut v_entry = Vec::new();
    ebml_uint(&mut v_entry, 0xD7, 1);
    ebml_uint(&mut v_entry, 0x73C5, 1);
    ebml_uint(&mut v_entry, 0x83, 1);
    ebml_str(&mut v_entry, 0x86, codec_id);
    ebml_uint(&mut v_entry, 0x23E383, (1_000_000_000 / fps.max(1)) as u64);
    let mut v_pix = Vec::new();
    ebml_uint(&mut v_pix, 0xB0, width as u64);
    ebml_uint(&mut v_pix, 0xBA, height as u64);
    let mut v_colors = Vec::new();
    for bt709 in [0x55B1, 0x55BA, 0x55BB] {
        ebml_uint(&mut v_colors, bt709, 1);
    }
    ebml_master(&mut v_pix, 0x55B0, &v_colors);
    ebml_master(&mut v_entry, 0xE0, &v_pix);
    ebml_master(&mut tracks, 0xAE, &v_entry);

    let stems = sound_stems(packets, custom_track_names, v_start, total_frames);
    let layers: Vec<&dyn PcmSource> = stems.iter().map(|s| &s.pcm as &dyn PcmSource).collect();
    let master_pcm = TimelineMix::new(&layers);

    enum MkvAudioEncoded {
        Aac { frames: Vec<Vec<u8>>, asc: Vec<u8> },
        Pcm(Vec<u8>),
    }
    fn encode_mkv_audio(pcm: &impl PcmSource) -> Option<MkvAudioEncoded> {
        if pcm.byte_len() < 4 {
            return None;
        }
        if let Some((frames, asc)) = encode_pcm_to_aac(pcm) {
            if !frames.is_empty() {
                return Some(MkvAudioEncoded::Aac { frames, asc });
            }
        }
        let mut raw = vec![0_u8; pcm.byte_len()];
        pcm.read_at(0, &mut raw);
        Some(MkvAudioEncoded::Pcm(raw))
    }

    let track2_audio = encode_mkv_audio(&master_pcm);
    let track3_audio = if separate_audio_tracks {
        encode_mkv_audio(&stems[MIC_STEM].pcm)
    } else {
        None
    };

    if let Some(a) = &track2_audio {
        match a {
            MkvAudioEncoded::Aac { asc, .. } => {
                tracks.extend_from_slice(&build_mkv_aac_track(2, asc));
            }
            MkvAudioEncoded::Pcm(_) => {
                tracks.extend_from_slice(&build_mkv_audio_track(2));
            }
        }
    }
    if let Some(a) = &track3_audio {
        match a {
            MkvAudioEncoded::Aac { asc, .. } => {
                tracks.extend_from_slice(&build_mkv_aac_track(3, asc));
            }
            MkvAudioEncoded::Pcm(_) => {
                tracks.extend_from_slice(&build_mkv_audio_track(3));
            }
        }
    }
    ebml_master(&mut seg, 0x1654AE6B, &tracks);

    struct MkvBlock<'a> {
        rel_ticks: i64,
        track_num: u8,
        keyframe: bool,
        data: &'a [u8],
    }

    let extra_blocks = |a: &Option<MkvAudioEncoded>| -> usize {
        match a {
            Some(MkvAudioEncoded::Aac { frames, .. }) => frames.len(),
            Some(MkvAudioEncoded::Pcm(p)) => p.len() / 3840,
            None => 0,
        }
    };
    let mut blocks: Vec<MkvBlock<'_>> = Vec::with_capacity(
        video_pkts.len() + extra_blocks(&track2_audio) + extra_blocks(&track3_audio) + 4,
    );
    for vp in &video_pkts {
        blocks.push(MkvBlock {
            rel_ticks: (vp.pts_100ns.saturating_sub(v_start).max(0)) / 1_000,
            track_num: 1,
            keyframe: vp.is_idr_keyframe,
            data: &vp.data,
        });
    }
    for (track_num, audio) in [(2_u8, &track2_audio), (3_u8, &track3_audio)] {
        match audio {
            Some(MkvAudioEncoded::Aac { frames, .. }) => {
                for (idx, frame) in frames.iter().enumerate() {
                    blocks.push(MkvBlock {
                        rel_ticks: ((idx as i64) * 1024 * 10_000) / 48_000,
                        track_num,
                        keyframe: true,
                        data: frame.as_slice(),
                    });
                }
            }
            Some(MkvAudioEncoded::Pcm(pcm)) => {
                for (idx, chunk) in pcm.chunks(3840).enumerate() {
                    if chunk.len() < 4 {
                        continue;
                    }
                    blocks.push(MkvBlock {
                        rel_ticks: (idx as i64) * 200,
                        track_num,
                        keyframe: true,
                        data: chunk,
                    });
                }
            }
            None => {}
        }
    }
    blocks.sort_by_key(|b| (b.rel_ticks, b.track_num));

    let mut cluster = Vec::new();
    let mut cluster_start_ticks: i64 = 0;
    let mut cluster_open = false;

    for b in blocks {
        if !cluster_open || b.rel_ticks - cluster_start_ticks > 20_000 {
            if cluster_open {
                ebml_master(&mut seg, 0x1F43B675, &cluster);
                cluster.clear();
            }
            cluster_start_ticks = b.rel_ticks;
            ebml_uint(&mut cluster, 0xE7, cluster_start_ticks as u64);
            cluster_open = true;
        }
        let ts_ticks = (b.rel_ticks - cluster_start_ticks).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        let flags: u8 = if b.keyframe { 0x80 } else { 0x00 };
        let mut blk = Vec::with_capacity(4 + b.data.len());
        blk.push(0x80 | b.track_num);
        blk.extend_from_slice(&ts_ticks.to_be_bytes());
        blk.push(flags);
        blk.extend_from_slice(b.data);
        ebml_bin(&mut cluster, 0xA3, &blk);
    }
    if cluster_open {
        ebml_master(&mut seg, 0x1F43B675, &cluster);
    }
    ebml_master(&mut out, 0x18538067, &seg);

    let tmp_path = path.with_extension("mkv.tmp");
    struct MkvTmpGuard(Option<std::path::PathBuf>);
    impl Drop for MkvTmpGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let mut tmp_guard = MkvTmpGuard(Some(tmp_path.clone()));
    fs::write(&tmp_path, out).map_err(|e| format!("write mkv: {e}"))?;
    if path.exists() {
        return Err(format!("Output file already exists: {}", path.display()));
    }
    fs::rename(&tmp_path, path).map_err(|e| format!("rename mkv: {e}"))?;
    tmp_guard.0 = None;
    Ok(())
}

fn ebml_read_id<R: Read>(r: &mut R) -> std::io::Result<Option<(u32, u64)>> {
    let mut b0 = [0_u8; 1];
    match r.read_exact(&mut b0) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = (b0[0].leading_zeros() as usize) + 1;
    if len > 4 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid EBML element ID",
        ));
    }
    let mut id = b0[0] as u32;
    for _ in 1..len {
        let mut b = [0_u8; 1];
        r.read_exact(&mut b)?;
        id = (id << 8) | (b[0] as u32);
    }
    Ok(Some((id, len as u64)))
}

fn ebml_read_size<R: Read>(r: &mut R) -> std::io::Result<(Option<u64>, u64)> {
    let mut b0 = [0_u8; 1];
    r.read_exact(&mut b0)?;
    let len = (b0[0].leading_zeros() as usize) + 1;
    if len > 8 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid EBML size",
        ));
    }
    let mask = if len == 8 { 0 } else { (1_u8 << (8 - len)) - 1 };
    let mut val = (b0[0] & mask) as u64;
    for _ in 1..len {
        let mut b = [0_u8; 1];
        r.read_exact(&mut b)?;
        val = (val << 8) | (b[0] as u64);
    }
    let all_ones = if len == 8 {
        (1_u64 << 56) - 1
    } else {
        (1_u64 << (7 * len)) - 1
    };
    let size = if val == all_ones { None } else { Some(val) };
    Ok((size, len as u64))
}

fn ebml_slice_vint(buf: &[u8]) -> Option<(u64, usize)> {
    let b0 = *buf.first()?;
    let len = (b0.leading_zeros() as usize) + 1;
    if len > 8 || buf.len() < len {
        return None;
    }
    let mask = if len == 8 { 0 } else { (1_u8 << (8 - len)) - 1 };
    let mut val = (b0 & mask) as u64;
    for &b in &buf[1..len] {
        val = (val << 8) | (b as u64);
    }
    Some((val, len))
}

fn ebml_slice_uint(buf: &[u8]) -> u64 {
    let mut v = 0_u64;
    for &b in buf.iter().take(8) {
        v = (v << 8) | (b as u64);
    }
    v
}

fn ebml_slice_id(buf: &[u8]) -> Option<(u32, usize)> {
    let b0 = *buf.first()?;
    let len = (b0.leading_zeros() as usize) + 1;
    if len > 4 || buf.len() < len {
        return None;
    }
    let mut id = b0 as u32;
    for &b in &buf[1..len] {
        id = (id << 8) | (b as u32);
    }
    Some((id, len))
}

fn ebml_slice_size(buf: &[u8]) -> Option<(u64, usize)> {
    let b0 = *buf.first()?;
    let len = (b0.leading_zeros() as usize) + 1;
    if len > 8 || buf.len() < len {
        return None;
    }
    let mask = if len == 8 { 0 } else { (1_u8 << (8 - len)) - 1 };
    let mut val = (b0 & mask) as u64;
    for &b in &buf[1..len] {
        val = (val << 8) | (b as u64);
    }
    Some((val, len))
}

fn unpack_mkv_lacing(payload: &[u8], lacing: u8) -> Vec<&[u8]> {
    if lacing == 0 || payload.is_empty() {
        return vec![payload];
    }
    let frame_count = payload[0] as usize + 1;
    let mut off = 1_usize;
    let mut sizes = Vec::with_capacity(frame_count);
    match lacing {
        1 => {
            let mut sum = 0_usize;
            for _ in 0..frame_count.saturating_sub(1) {
                let mut sz = 0_usize;
                while off < payload.len() {
                    let b = payload[off] as usize;
                    off += 1;
                    sz += b;
                    if b < 255 {
                        break;
                    }
                }
                sizes.push(sz);
                sum += sz;
            }
            if off + sum <= payload.len() {
                sizes.push(payload.len() - off - sum);
            }
        }
        2 => {
            let rem = payload.len().saturating_sub(off);
            let each = rem / frame_count.max(1);
            for _ in 0..frame_count {
                sizes.push(each);
            }
        }
        3 => {
            let mut sum = 0_usize;
            let mut prev = 0_i64;
            for i in 0..frame_count.saturating_sub(1) {
                let Some((raw, used)) = ebml_slice_vint(&payload[off..]) else {
                    return vec![payload];
                };
                off += used;
                let sz = if i == 0 {
                    raw as i64
                } else {
                    let bias = (1_i64 << (7 * used - 1)) - 1;
                    prev + (raw as i64 - bias)
                };
                if sz < 0 {
                    return vec![payload];
                }
                prev = sz;
                sizes.push(sz as usize);
                sum += sz as usize;
            }
            if off + sum <= payload.len() {
                sizes.push(payload.len() - off - sum);
            }
        }
        _ => return vec![payload],
    }
    let mut frames = Vec::with_capacity(sizes.len());
    for sz in sizes {
        if off + sz > payload.len() {
            break;
        }
        frames.push(&payload[off..off + sz]);
        off += sz;
    }
    if frames.is_empty() {
        vec![payload]
    } else {
        frames
    }
}

fn parse_avcc_private(
    buf: &[u8],
    sps_list: &mut Vec<Vec<u8>>,
    pps_list: &mut Vec<Vec<u8>>,
) -> Option<usize> {
    if buf.len() < 7 || buf[0] != 1 {
        return None;
    }
    let nal_len_size = ((buf[4] & 0x03) as usize) + 1;
    let num_sps = (buf[5] & 0x1F) as usize;
    let mut off = 6_usize;
    for _ in 0..num_sps {
        if off + 2 > buf.len() {
            return None;
        }
        let len = u16::from_be_bytes([buf[off], buf[off + 1]]) as usize;
        off += 2;
        if off + len > buf.len() {
            return None;
        }
        if sps_list.is_empty() {
            sps_list.push(buf[off..off + len].to_vec());
        }
        off += len;
    }
    if off >= buf.len() {
        return Some(nal_len_size);
    }
    let num_pps = buf[off] as usize;
    off += 1;
    for _ in 0..num_pps {
        if off + 2 > buf.len() {
            break;
        }
        let len = u16::from_be_bytes([buf[off], buf[off + 1]]) as usize;
        off += 2;
        if off + len > buf.len() {
            break;
        }
        if pps_list.is_empty() {
            pps_list.push(buf[off..off + len].to_vec());
        }
        off += len;
    }
    Some(nal_len_size)
}

fn parse_hvcc_private(
    buf: &[u8],
    vps_list: &mut Vec<Vec<u8>>,
    sps_list: &mut Vec<Vec<u8>>,
    pps_list: &mut Vec<Vec<u8>>,
) -> Option<usize> {
    if buf.len() < 23 || buf[0] != 1 {
        return None;
    }
    let nal_len_size = ((buf[21] & 0x03) as usize) + 1;
    let num_arrays = buf[22] as usize;
    let mut off = 23_usize;
    for _ in 0..num_arrays {
        if off + 3 > buf.len() {
            break;
        }
        let nal_type = buf[off] & 0x3F;
        let count = u16::from_be_bytes([buf[off + 1], buf[off + 2]]) as usize;
        off += 3;
        for _ in 0..count {
            if off + 2 > buf.len() {
                break;
            }
            let len = u16::from_be_bytes([buf[off], buf[off + 1]]) as usize;
            off += 2;
            if off + len > buf.len() {
                break;
            }
            let nal = &buf[off..off + len];
            match nal_type {
                32 if vps_list.is_empty() => vps_list.push(nal.to_vec()),
                33 if sps_list.is_empty() => sps_list.push(nal.to_vec()),
                34 if pps_list.is_empty() => pps_list.push(nal.to_vec()),
                _ => {}
            }
            off += len;
        }
    }
    Some(nal_len_size)
}

pub fn remux_mkv_to_mp4(src_path: &Path, dst_path: &Path) -> Result<Mp4Metadata, String> {
    struct MkvTrackDesc {
        num: u64,
        track_type: u64,
        codec_id: String,
        codec_private: Vec<u8>,
        width: u32,
        height: u32,
        default_dur_ns: u64,
    }
    struct MkvPacket {
        track_num: u64,
        pts_100ns: i64,
        keyframe: bool,
        data: Vec<u8>,
    }

    let file = File::open(src_path).map_err(|e| format!("open source mkv: {e}"))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("stat source mkv: {e}"))?
        .len();
    let mut r = BufReader::with_capacity(256 * 1024, file);

    let mut timecode_scale_ns = 1_000_000_u64;
    let mut mkv_tracks: Vec<MkvTrackDesc> = Vec::new();
    let mut mkv_packets: Vec<MkvPacket> = Vec::new();

    let parse_tracks = |buf: &[u8], out: &mut Vec<MkvTrackDesc>| {
        let mut off = 0_usize;
        while off < buf.len() {
            let Some((eid, id_len)) = ebml_slice_id(&buf[off..]) else { break };
            off += id_len;
            let Some((esz, sz_len)) = ebml_slice_size(&buf[off..]) else { break };
            off += sz_len;
            let end = off.saturating_add(esz as usize).min(buf.len());
            let body = &buf[off..end];
            off = end;
            if eid != 0xAE {
                continue;
            }
            let mut tr = MkvTrackDesc {
                num: 0,
                track_type: 0,
                codec_id: String::new(),
                codec_private: Vec::new(),
                width: 0,
                height: 0,
                default_dur_ns: 0,
            };
            let mut toff = 0_usize;
            while toff < body.len() {
                let Some((tid, tid_len)) = ebml_slice_id(&body[toff..]) else { break };
                toff += tid_len;
                let Some((tsz, tsz_len)) = ebml_slice_size(&body[toff..]) else { break };
                toff += tsz_len;
                let tend = toff.saturating_add(tsz as usize).min(body.len());
                let tbody = &body[toff..tend];
                toff = tend;
                match tid {
                    0xD7 => tr.num = ebml_slice_uint(tbody),
                    0x83 => tr.track_type = ebml_slice_uint(tbody),
                    0x86 => {
                        let raw = String::from_utf8_lossy(tbody);
                        tr.codec_id = raw.trim_end_matches('\0').to_owned();
                    }
                    0x63A2 => tr.codec_private = tbody.to_vec(),
                    0x23E383 => tr.default_dur_ns = ebml_slice_uint(tbody),
                    0xE0 => {
                        let mut voff = 0_usize;
                        while voff < tbody.len() {
                            let Some((vid_id, vid_l)) = ebml_slice_id(&tbody[voff..]) else { break };
                            voff += vid_l;
                            let Some((vsz, vsz_l)) = ebml_slice_size(&tbody[voff..]) else { break };
                            voff += vsz_l;
                            let vend = voff.saturating_add(vsz as usize).min(tbody.len());
                            let vbody = &tbody[voff..vend];
                            voff = vend;
                            match vid_id {
                                0xB0 => tr.width = ebml_slice_uint(vbody) as u32,
                                0xBA => tr.height = ebml_slice_uint(vbody) as u32,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            if tr.num > 0 {
                out.push(tr);
            }
        }
    };

    let parse_info = |buf: &[u8], scale_ns: &mut u64| {
        let mut off = 0_usize;
        while off < buf.len() {
            let Some((eid, id_len)) = ebml_slice_id(&buf[off..]) else { break };
            off += id_len;
            let Some((esz, sz_len)) = ebml_slice_size(&buf[off..]) else { break };
            off += sz_len;
            let end = off.saturating_add(esz as usize).min(buf.len());
            if eid == 0x2AD7B1 {
                let v = ebml_slice_uint(&buf[off..end]);
                if v > 0 {
                    *scale_ns = v;
                }
            }
            off = end;
        }
    };

    let push_block = |raw: &[u8],
                      cluster_ts: u64,
                      scale_ns: u64,
                      keyframe_override: Option<bool>,
                      out: &mut Vec<MkvPacket>| {
        let Some((track_num, hdr_off)) = ebml_slice_vint(raw) else {
            return;
        };
        if hdr_off + 3 > raw.len() {
            return;
        }
        let rel_ts = i16::from_be_bytes([raw[hdr_off], raw[hdr_off + 1]]) as i64;
        let flags = raw[hdr_off + 2];
        let keyframe = keyframe_override.unwrap_or((flags & 0x80) != 0);
        let lacing = (flags >> 1) & 0x03;
        let payload = &raw[hdr_off + 3..];
        let pts_ns = (cluster_ts as i128 + rel_ts as i128) * (scale_ns as i128);
        let pts_100ns = (pts_ns / 100).max(0) as i64;
        for frame in unpack_mkv_lacing(payload, lacing) {
            out.push(MkvPacket {
                track_num,
                pts_100ns,
                keyframe,
                data: frame.to_vec(),
            });
        }
    };

    while let Some((id, _)) = ebml_read_id(&mut r).map_err(|e| format!("read mkv id: {e}"))? {
        let (size_opt, _) = ebml_read_size(&mut r).map_err(|e| format!("read mkv size: {e}"))?;
        if id == 0x18538067 {
            let seg_end = size_opt
                .map(|sz| r.stream_position().unwrap_or(0).saturating_add(sz))
                .unwrap_or(file_len);
            while r.stream_position().unwrap_or(seg_end) < seg_end {
                let Some((cid, _)) =
                    ebml_read_id(&mut r).map_err(|e| format!("read seg child id: {e}"))?
                else {
                    break;
                };
                let (csz_opt, _) =
                    ebml_read_size(&mut r).map_err(|e| format!("read seg child size: {e}"))?;
                match cid {
                    0x1549A966 => {
                        let sz = csz_opt.unwrap_or(0) as usize;
                        let mut buf = vec![0_u8; sz.min(4 * 1024 * 1024)];
                        r.read_exact(&mut buf).map_err(|e| format!("read mkv info: {e}"))?;
                        parse_info(&buf, &mut timecode_scale_ns);
                    }
                    0x1654AE6B => {
                        let sz = csz_opt.unwrap_or(0) as usize;
                        let mut buf = vec![0_u8; sz.min(8 * 1024 * 1024)];
                        r.read_exact(&mut buf).map_err(|e| format!("read mkv tracks: {e}"))?;
                        parse_tracks(&buf, &mut mkv_tracks);
                    }
                    0x1F43B675 => {
                        let clus_end = csz_opt
                            .map(|sz| r.stream_position().unwrap_or(0).saturating_add(sz))
                            .unwrap_or(seg_end);
                        let mut cluster_ts = 0_u64;
                        while r.stream_position().unwrap_or(clus_end) < clus_end {
                            let before = r.stream_position().unwrap_or(clus_end);
                            let Ok(Some((bid, _))) = ebml_read_id(&mut r) else {
                                break;
                            };
                            if csz_opt.is_none()
                                && matches!(
                                    bid,
                                    0x1F43B675
                                        | 0x1C53BB6B
                                        | 0x1254C367
                                        | 0x1654AE6B
                                        | 0x1549A966
                                        | 0x1941A469
                                        | 0x1043A770
                                )
                            {
                                let _ = r.seek(SeekFrom::Start(before));
                                break;
                            }
                            let Ok((bsz_opt, _)) = ebml_read_size(&mut r) else {
                                break;
                            };
                            let bsz = bsz_opt.unwrap_or(0) as usize;
                            match bid {
                                0xE7 => {
                                    let mut buf = vec![0_u8; bsz.min(8)];
                                    if r.read_exact(&mut buf).is_err() {
                                        break;
                                    }
                                    cluster_ts = ebml_slice_uint(&buf);
                                }
                                0xA3 => {
                                    let mut buf = vec![0_u8; bsz.min(64 * 1024 * 1024)];
                                    if r.read_exact(&mut buf).is_err() {
                                        break;
                                    }
                                    push_block(
                                        &buf,
                                        cluster_ts,
                                        timecode_scale_ns,
                                        None,
                                        &mut mkv_packets,
                                    );
                                }
                                0xA0 => {
                                    let mut buf = vec![0_u8; bsz.min(64 * 1024 * 1024)];
                                    if r.read_exact(&mut buf).is_err() {
                                        break;
                                    }
                                    let mut goff = 0_usize;
                                    let mut blk_slice: Option<&[u8]> = None;
                                    let mut has_ref = false;
                                    while goff < buf.len() {
                                        let Some((gid, gl)) = ebml_slice_id(&buf[goff..]) else {
                                            break;
                                        };
                                        goff += gl;
                                        let Some((gsz, gsl)) = ebml_slice_size(&buf[goff..]) else {
                                            break;
                                        };
                                        goff += gsl;
                                        let gend = goff.saturating_add(gsz as usize).min(buf.len());
                                        match gid {
                                            0xA1 => blk_slice = Some(&buf[goff..gend]),
                                            0xFB => has_ref = true,
                                            _ => {}
                                        }
                                        goff = gend;
                                    }
                                    if let Some(blk) = blk_slice {
                                        push_block(
                                            blk,
                                            cluster_ts,
                                            timecode_scale_ns,
                                            Some(!has_ref),
                                            &mut mkv_packets,
                                        );
                                    }
                                }
                                _ => {
                                    if r.seek(SeekFrom::Current(bsz as i64)).is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        let Some(sz) = csz_opt else { break };
                        r.seek(SeekFrom::Current(sz as i64))
                            .map_err(|e| format!("seek mkv element: {e}"))?;
                    }
                }
            }
            break;
        } else {
            let Some(sz) = size_opt else {
                return Err("Unsupported EBML root element".to_owned());
            };
            r.seek(SeekFrom::Current(sz as i64))
                .map_err(|e| format!("seek mkv root: {e}"))?;
        }
    }

    let vid_desc = mkv_tracks
        .iter()
        .find(|t| t.track_type == 1)
        .ok_or_else(|| "Source MKV missing video track".to_owned())?;
    let codec = match vid_desc.codec_id.as_str() {
        "V_MPEGH/ISO/HEVC" => VideoCodec::Hevc,
        "V_MPEG4/ISO/AVC" => VideoCodec::H264,
        "V_AV1" => VideoCodec::Av1,
        other => return Err(format!("Unsupported MKV video codec: {other}")),
    };
    let width = vid_desc.width.max(2);
    let height = vid_desc.height.max(2);
    let default_dur_100ns = (vid_desc.default_dur_ns / 100).max(50_000) as i64;

    let mut vid_pkts: Vec<&MkvPacket> = mkv_packets
        .iter()
        .filter(|p| p.track_num == vid_desc.num)
        .collect();
    if vid_pkts.is_empty() {
        return Err("Source MKV contains no video frames".to_owned());
    }
    vid_pkts.sort_by_key(|p| p.pts_100ns);
    let v_start = vid_pkts.first().map(|p| p.pts_100ns).unwrap_or(0);

    let mut sps_list: Vec<Vec<u8>> = Vec::new();
    let mut pps_list: Vec<Vec<u8>> = Vec::new();
    let mut vps_list: Vec<Vec<u8>> = Vec::new();
    let nal_len_hint = match codec {
        VideoCodec::H264 => parse_avcc_private(&vid_desc.codec_private, &mut sps_list, &mut pps_list),
        VideoCodec::Hevc => {
            parse_hvcc_private(&vid_desc.codec_private, &mut vps_list, &mut sps_list, &mut pps_list)
        }
        VideoCodec::Av1 => None,
    };

    if let Some(parent) = dst_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    }
    let tmp_path = dst_path.with_extension("mp4.remuxtmp");
    struct MkvRemuxGuard(Option<std::path::PathBuf>);
    impl Drop for MkvRemuxGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let mut tmp_guard = MkvRemuxGuard(Some(tmp_path.clone()));
    let mut f = BufWriter::new(File::create(&tmp_path).map_err(|e| format!("create remux mp4: {e}"))?);

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"isom");
    ftyp.extend_from_slice(&512_u32.to_be_bytes());
    ftyp.extend_from_slice(b"isomiso2avc1mp41");
    write_box(&mut f, *b"ftyp", &ftyp).map_err(|e| format!("write ftyp: {e}"))?;
    let mdat_pos = begin_mdat(&mut f)?;

    let video_timescale = 90_000_u32;
    let mut vid_samples = Vec::with_capacity(vid_pkts.len());
    let mut vid_total_ticks = 0_u64;
    let mut prev_vid_ticks = 0_u64;
    for (idx, vp) in vid_pkts.iter().enumerate() {
        let next_end_rel_100ns = if idx + 1 < vid_pkts.len() {
            (vid_pkts[idx + 1].pts_100ns - v_start).max(0) as u64
        } else {
            ((vp.pts_100ns - v_start).max(0) + default_dur_100ns) as u64
        };
        let target_ticks =
            ((next_end_rel_100ns as u128 * video_timescale as u128 + 5_000_000) / 10_000_000) as u64;
        let ticks = target_ticks
            .saturating_sub(prev_vid_ticks)
            .max(1)
            .min(u32::MAX as u64) as u32;

        let mut mp4_sample = Vec::with_capacity(vp.data.len() + 16);
        let mut is_sync = vp.keyframe;

        if codec == VideoCodec::Av1 {
            mp4_sample.extend_from_slice(&vp.data);
        } else {
            let nals = if nal_len_hint.is_none() { split_annex_b_nals(&vp.data) } else { Vec::new() };
            if !nals.is_empty() {
                for nal in nals {
                    if nal.is_empty() {
                        continue;
                    }
                    match codec {
                        VideoCodec::H264 => {
                            let nal_type = nal[0] & 0x1F;
                            if nal_type == 7 {
                                if sps_list.is_empty() {
                                    sps_list.push(nal.to_vec());
                                }
                            } else if nal_type == 8 {
                                if pps_list.is_empty() {
                                    pps_list.push(nal.to_vec());
                                }
                            } else {
                                if nal_type == 5 {
                                    is_sync = true;
                                }
                                mp4_sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                                mp4_sample.extend_from_slice(nal);
                            }
                        }
                        VideoCodec::Hevc => {
                            let nal_type = (nal[0] >> 1) & 0x3F;
                            if nal_type == 32 {
                                if vps_list.is_empty() {
                                    vps_list.push(nal.to_vec());
                                }
                            } else if nal_type == 33 {
                                if sps_list.is_empty() {
                                    sps_list.push(nal.to_vec());
                                }
                            } else if nal_type == 34 {
                                if pps_list.is_empty() {
                                    pps_list.push(nal.to_vec());
                                }
                            } else {
                                if (19..=21).contains(&nal_type) {
                                    is_sync = true;
                                }
                                mp4_sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                                mp4_sample.extend_from_slice(nal);
                            }
                        }
                        VideoCodec::Av1 => {}
                    }
                }
            } else if let Some(nlen) = nal_len_hint {
                let mut off = 0_usize;
                while off + nlen <= vp.data.len() {
                    let mut sz = 0_usize;
                    for &b in &vp.data[off..off + nlen] {
                        sz = (sz << 8) | (b as usize);
                    }
                    off += nlen;
                    if sz == 0 || off + sz > vp.data.len() {
                        break;
                    }
                    let nal = &vp.data[off..off + sz];
                    mp4_sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    mp4_sample.extend_from_slice(nal);
                    off += sz;
                }
            } else {
                mp4_sample.extend_from_slice(&(vp.data.len() as u32).to_be_bytes());
                mp4_sample.extend_from_slice(&vp.data);
            }
        }

        if !mp4_sample.is_empty() {
            prev_vid_ticks += ticks as u64;
            let off = f.stream_position().map_err(|e| e.to_string())?;
            f.write_all(&mp4_sample).map_err(|e| e.to_string())?;
            vid_samples.push(MuxedSample {
                offset: off,
                size: mp4_sample.len() as u32,
                duration_ticks: ticks,
                cts_offset: 0,
                is_sync,
            });
            vid_total_ticks += ticks as u64;
        }
    }

    if vid_samples.is_empty() {
        return Err("MKV video track produced zero MP4 samples".to_owned());
    }

    let audio_timescale = 48_000_u32;
    struct RemuxAudioTrack {
        name: &'static [u8],
        samples: Vec<MuxedSample>,
        total_ticks: u64,
        stsd: Vec<u8>,
        enabled: bool,
        alternate_group: u16,
    }
    let mut audio_out: Vec<RemuxAudioTrack> = Vec::new();
    let audio_descs: Vec<&MkvTrackDesc> = mkv_tracks.iter().filter(|t| t.track_type == 2).collect();
    for (a_idx, ad) in audio_descs.iter().enumerate() {
        let mut apkts: Vec<&MkvPacket> = mkv_packets
            .iter()
            .filter(|p| p.track_num == ad.num)
            .collect();
        if apkts.is_empty() {
            continue;
        }
        apkts.sort_by_key(|p| p.pts_100ns);
        let name: &'static [u8] = if a_idx == 0 {
            MIX_TRACK_NAME.as_bytes()
        } else {
            b"Microphone"
        };
        let enabled = a_idx == 0;
        let alternate_group = if a_idx == 0 { 0 } else { 1 };
        if ad.codec_id.starts_with("A_AAC") {
            let asc = if ad.codec_private.is_empty() {
                vec![0x11, 0x90]
            } else {
                ad.codec_private.clone()
            };
            let mut samples = Vec::with_capacity(apkts.len());
            let mut total_ticks = 0_u64;
            for ap in apkts {
                if ap.data.is_empty() {
                    continue;
                }
                let off = f.stream_position().map_err(|e| e.to_string())?;
                f.write_all(&ap.data).map_err(|e| e.to_string())?;
                samples.push(MuxedSample {
                    offset: off,
                    size: ap.data.len() as u32,
                    duration_ticks: 1024,
                    cts_offset: 0,
                    is_sync: true,
                });
                total_ticks += 1024;
            }
            if !samples.is_empty() {
                audio_out.push(RemuxAudioTrack {
                    name,
                    samples,
                    total_ticks,
                    stsd: build_aac_stsd(&asc),
                    enabled,
                    alternate_group,
                });
            }
        } else if ad.codec_id == "A_PCM/INT/LIT" {
            let mut pcm = Vec::new();
            for ap in apkts {
                pcm.extend_from_slice(&ap.data);
            }
            let (samples, total_ticks, stsd) =
                write_encoded_audio_pcm_bitrate(&mut f, pcm.as_slice(), 24_000)?;
            if !samples.is_empty() {
                audio_out.push(RemuxAudioTrack {
                    name,
                    samples,
                    total_ticks,
                    stsd,
                    enabled,
                    alternate_group,
                });
            }
        }
    }

    finish_mdat(&mut f, mdat_pos)?;
    let movie_timescale = 1000_u32;
    let movie_dur_ms =
        ((vid_total_ticks * movie_timescale as u64) / video_timescale as u64).max(1) as u32;
    let mut moov_body = Vec::new();
    let next_track_id = 2 + audio_out.len() as u32;
    moov_body.extend_from_slice(&build_mvhd(movie_timescale, movie_dur_ms, next_track_id));

    let v_stsd = build_video_stsd(codec, width, height, &vps_list, &sps_list, &pps_list, false);
    moov_body.extend_from_slice(&build_video_trak(
        1,
        movie_dur_ms,
        video_timescale,
        vid_total_ticks,
        width,
        height,
        &v_stsd,
        &vid_samples,
    ));

    for (idx, tr) in audio_out.iter().enumerate() {
        let dur_ms =
            ((tr.total_ticks * movie_timescale as u64) / audio_timescale as u64).max(1) as u32;
        moov_body.extend_from_slice(&build_audio_trak(
            (idx + 2) as u32,
            dur_ms,
            audio_timescale,
            tr.total_ticks,
            &tr.stsd,
            &tr.samples,
            tr.name,
            tr.enabled,
            tr.alternate_group,
        ));
    }

    write_box(&mut f, *b"moov", &moov_body).map_err(|e| format!("write moov: {e}"))?;
    f.flush().map_err(|e| e.to_string())?;
    drop(f);

    if dst_path.exists() {
        let _ = fs::remove_file(dst_path);
    }
    fs::rename(&tmp_path, dst_path).map_err(|e| format!("rename remux mp4: {e}"))?;
    tmp_guard.0 = None;
    probe_mp4_metadata(dst_path)
}

fn build_mkv_aac_track(num: u64, asc: &[u8]) -> Vec<u8> {
    let mut a_entry = Vec::new();
    ebml_uint(&mut a_entry, 0xD7, num);
    ebml_uint(&mut a_entry, 0x73C5, num);
    ebml_uint(&mut a_entry, 0x83, 2);
    ebml_str(&mut a_entry, 0x86, b"A_AAC");
    if !asc.is_empty() {
        ebml_bin(&mut a_entry, 0x63A2, asc);
    }
    ebml_uint(&mut a_entry, 0x23E383, (1024_u64 * 1_000_000_000) / 48_000);
    let mut a_set = Vec::new();
    ebml_f64(&mut a_set, 0xB5, 48_000.0);
    ebml_uint(&mut a_set, 0x9F, 2);
    ebml_uint(&mut a_set, 0x6264, 16);
    ebml_master(&mut a_entry, 0xE1, &a_set);
    let mut wrap = Vec::new();
    ebml_master(&mut wrap, 0xAE, &a_entry);
    wrap
}

fn build_mkv_audio_track(num: u64) -> Vec<u8> {
    let mut a_entry = Vec::new();
    ebml_uint(&mut a_entry, 0xD7, num);
    ebml_uint(&mut a_entry, 0x73C5, num);
    ebml_uint(&mut a_entry, 0x83, 2);
    ebml_str(&mut a_entry, 0x86, b"A_PCM/INT/LIT");
    let mut a_set = Vec::new();
    ebml_f64(&mut a_set, 0xB5, 48_000.0);
    ebml_uint(&mut a_set, 0x9F, 2);
    ebml_uint(&mut a_set, 0x6264, 16);
    ebml_master(&mut a_entry, 0xE1, &a_set);
    let mut wrap = Vec::new();
    ebml_master(&mut wrap, 0xAE, &a_entry);
    wrap
}

fn ebml_id(buf: &mut Vec<u8>, id: u32) {
    let bytes = id.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(3);
    buf.extend_from_slice(&bytes[start..]);
}

fn ebml_vint_size(buf: &mut Vec<u8>, len: usize) {
    let v = len as u64;
    if v < 127 {
        buf.push(0x80 | v as u8);
    } else if v < 16383 {
        buf.extend_from_slice(&(0x4000_u16 | v as u16).to_be_bytes());
    } else if v < 2_097_151 {
        let bytes = (0x20_0000_u32 | v as u32).to_be_bytes();
        buf.extend_from_slice(&bytes[1..]);
    } else if v < 268_435_455 {
        buf.extend_from_slice(&(0x1000_0000_u32 | v as u32).to_be_bytes());
    } else {
        buf.extend_from_slice(&(0x0100_0000_0000_0000_u64 | v).to_be_bytes());
    }
}

fn ebml_master(buf: &mut Vec<u8>, id: u32, body: &[u8]) {
    ebml_id(buf, id);
    ebml_vint_size(buf, body.len());
    buf.extend_from_slice(body);
}

fn ebml_bin(buf: &mut Vec<u8>, id: u32, body: &[u8]) {
    ebml_master(buf, id, body);
}

fn ebml_str(buf: &mut Vec<u8>, id: u32, s: &[u8]) {
    ebml_master(buf, id, s);
}

fn ebml_uint(buf: &mut Vec<u8>, id: u32, val: u64) {
    let bytes = val.to_be_bytes();
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_master(buf, id, &bytes[first..]);
}

fn ebml_f64(buf: &mut Vec<u8>, id: u32, val: f64) {
    ebml_master(buf, id, &val.to_be_bytes());
}

fn split_annex_b_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 2 < data.len() {
        if i + 3 < data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1 {
            starts.push((i, 4));
            i += 4;
        } else if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    if starts.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(starts.len());
    for idx in 0..starts.len() {
        let (pos, sc_len) = starts[idx];
        let payload_start = pos + sc_len;
        let payload_end = if idx + 1 < starts.len() {
            starts[idx + 1].0
        } else {
            data.len()
        };
        if payload_start < payload_end {
            out.push(&data[payload_start..payload_end]);
        }
    }
    out
}

const PARAM_SET_SCAN_BYTES: usize = 4096;

fn first_sps(data: &[u8], codec: VideoCodec) -> Option<&[u8]> {
    split_annex_b_nals(&data[..data.len().min(PARAM_SET_SCAN_BYTES)])
        .into_iter()
        .find(|nal| match codec {
            VideoCodec::H264 => nal[0] & 0x1F == 7,
            VideoCodec::Hevc => (nal[0] >> 1) & 0x3F == 33,
            VideoCodec::Av1 => false,
        })
}

pub fn detect_video_codec(packets: &[EncodedPacket]) -> Option<VideoCodec> {
    let first = packets
        .iter()
        .find(|p| p.track == PacketTrack::Video && p.is_idr_keyframe)?;
    let head = &first.data[..first.data.len().min(PARAM_SET_SCAN_BYTES)];
    if !head.starts_with(&[0, 0, 1]) && !head.starts_with(&[0, 0, 0, 1]) {
        return Some(VideoCodec::Av1);
    }
    [VideoCodec::Hevc, VideoCodec::H264]
        .into_iter()
        .find(|&codec| stream_dimensions(packets, codec).is_some())
}

pub fn stream_dimensions(packets: &[EncodedPacket], codec: VideoCodec) -> Option<(u32, u32)> {
    let sps = packets
        .iter()
        .filter(|p| p.track == PacketTrack::Video && p.is_idr_keyframe)
        .find_map(|p| first_sps(&p.data, codec))?;
    sps_dimensions(sps, codec)
}

pub fn split_on_format_change(
    packets: &[EncodedPacket],
    codec: VideoCodec,
) -> Vec<Vec<EncodedPacket>> {
    let mut starts: Vec<i64> = Vec::new();
    let mut current: Option<&[u8]> = None;
    for p in packets
        .iter()
        .filter(|p| p.track == PacketTrack::Video && p.is_idr_keyframe)
    {
        let Some(sps) = first_sps(&p.data, codec) else {
            continue;
        };
        if current.is_some_and(|c| c != sps) {
            starts.push(p.pts_100ns);
        }
        current = Some(sps);
    }
    if starts.is_empty() {
        return Vec::new();
    }
    let mut from = i64::MIN;
    starts
        .into_iter()
        .chain([i64::MAX])
        .map(|to| {
            let part = packets
                .iter()
                .filter(|p| {
                    let begins = if p.track == PacketTrack::Video {
                        p.pts_100ns >= from
                    } else {
                        p.pts_100ns.saturating_add(p.duration_100ns) > from
                    };
                    begins && p.pts_100ns < to
                })
                .cloned()
                .collect();
            from = to;
            part
        })
        .collect()
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl BitReader<'_> {
    fn bits(&mut self, n: usize) -> Option<u32> {
        let mut v = 0_u32;
        for _ in 0..n {
            let byte = *self.data.get(self.pos / 8)?;
            v = (v << 1) | u32::from((byte >> (7 - self.pos % 8)) & 1);
            self.pos += 1;
        }
        Some(v)
    }

    fn flag(&mut self) -> Option<bool> {
        self.bits(1).map(|b| b == 1)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bits(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1_u32 << zeros) - 1 + self.bits(zeros)?)
    }

    fn se(&mut self) -> Option<i32> {
        let v = self.ue()? as i64;
        Some(if v % 2 == 0 { -(v / 2) } else { (v + 1) / 2 } as i32)
    }
}

fn sps_dimensions(sps: &[u8], codec: VideoCodec) -> Option<(u32, u32)> {
    let mut rbsp = Vec::with_capacity(sps.len());
    let mut zeros = 0;
    for &b in sps {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        rbsp.push(b);
    }
    let mut r = BitReader { data: &rbsp, pos: 0 };
    let (w, h, crop_x, crop_y) = match codec {
        VideoCodec::H264 => h264_sps_size(&mut r)?,
        VideoCodec::Hevc => hevc_sps_size(&mut r)?,
        VideoCodec::Av1 => return None,
    };
    let (mut w, mut h) = (u64::from(w), u64::from(h));
    if r.flag()? {
        let left = u64::from(r.ue()?);
        let right = u64::from(r.ue()?);
        let top = u64::from(r.ue()?);
        let bottom = u64::from(r.ue()?);
        w = w.checked_sub((left + right) * crop_x)?;
        h = h.checked_sub((top + bottom) * crop_y)?;
    }
    let ok = |v: u64| (16..=16_384).contains(&v);
    (ok(w) && ok(h)).then_some((w as u32, h as u32))
}

fn h264_sps_size(r: &mut BitReader<'_>) -> Option<(u32, u32, u64, u64)> {
    r.bits(8)?;
    let profile = r.bits(8)?;
    r.bits(16)?;
    r.ue()?;
    let mut chroma = 1;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        chroma = r.ue()?;
        if chroma == 3 {
            r.flag()?;
        }
        r.ue()?;
        r.ue()?;
        r.flag()?;
        if r.flag()? {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if r.flag()? {
                    let mut last = 8_i32;
                    let mut next = 8_i32;
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + r.se()? + 256) % 256;
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.flag()?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()?.min(255) {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?;
    r.flag()?;
    let w_mbs = r.ue()?.checked_add(1)?;
    let h_units = r.ue()?.checked_add(1)?;
    let frame_only = r.flag()?;
    if !frame_only {
        r.flag()?;
    }
    r.flag()?;
    let field_mul = if frame_only { 1 } else { 2 };
    Some((
        w_mbs.checked_mul(16)?,
        h_units.checked_mul(16 * field_mul)?,
        if matches!(chroma, 1 | 2) { 2 } else { 1 },
        u64::from(field_mul) * if chroma == 1 { 2 } else { 1 },
    ))
}

fn hevc_sps_size(r: &mut BitReader<'_>) -> Option<(u32, u32, u64, u64)> {
    r.bits(16)?;
    r.bits(4)?;
    let sub_layers = r.bits(3)?;
    r.flag()?;
    r.pos += 96;
    if sub_layers > 0 {
        let present = r.bits(16)?;
        for i in 0..sub_layers {
            let pair = (present >> (14 - 2 * i)) & 3;
            if pair & 2 != 0 {
                r.pos += 88;
            }
            if pair & 1 != 0 {
                r.pos += 8;
            }
        }
    }
    r.ue()?;
    let chroma = r.ue()?;
    if chroma == 3 {
        r.flag()?;
    }
    let w = r.ue()?;
    let h = r.ue()?;
    Some((
        w,
        h,
        if matches!(chroma, 1 | 2) { 2 } else { 1 },
        if chroma == 1 { 2 } else { 1 },
    ))
}

fn write_box<W: Write>(w: &mut W, tag: [u8; 4], payload: &[u8]) -> std::io::Result<()> {
    let sz = (8 + payload.len()) as u32;
    w.write_all(&sz.to_be_bytes())?;
    w.write_all(&tag)?;
    w.write_all(payload)
}

fn box_bytes(tag: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(&tag);
    out.extend_from_slice(payload);
    out
}

fn build_mvhd(timescale: u32, duration: u32, next_track_id: u32) -> Vec<u8> {
    let mut b = vec![0_u8; 100];
    b[12..16].copy_from_slice(&timescale.to_be_bytes());
    b[16..20].copy_from_slice(&duration.to_be_bytes());
    b[20..24].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[24..26].copy_from_slice(&0x0100_u16.to_be_bytes());
    b[36..40].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[52..56].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[68..72].copy_from_slice(&0x4000_0000_u32.to_be_bytes());
    b[96..100].copy_from_slice(&next_track_id.to_be_bytes());
    box_bytes(*b"mvhd", &b)
}

fn build_tkhd(
    track_id: u32,
    duration: u32,
    width: u32,
    height: u32,
    is_audio: bool,
    enabled: bool,
    alternate_group: u16,
) -> Vec<u8> {
    let mut b = vec![0_u8; 84];
    b[3] = if enabled { 0x03 } else { 0x02 };
    b[12..16].copy_from_slice(&track_id.to_be_bytes());
    b[20..24].copy_from_slice(&duration.to_be_bytes());
    if is_audio {
        b[34..36].copy_from_slice(&alternate_group.to_be_bytes());
        b[36..38].copy_from_slice(&0x0100_u16.to_be_bytes());
    }
    b[40..44].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[56..60].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[72..76].copy_from_slice(&0x4000_0000_u32.to_be_bytes());
    b[76..80].copy_from_slice(&(width << 16).to_be_bytes());
    b[80..84].copy_from_slice(&(height << 16).to_be_bytes());
    box_bytes(*b"tkhd", &b)
}

fn with_edit_start(trak: Vec<u8>, movie_dur: u32, start_ticks: u64) -> Vec<u8> {
    if start_ticks == 0 {
        return trak;
    }
    let mut elst = vec![0, 0, 0, 0, 0, 0, 0, 1];
    elst.extend_from_slice(&movie_dur.to_be_bytes());
    elst.extend_from_slice(&(start_ticks as u32).to_be_bytes());
    elst.extend_from_slice(&0x0001_0000_u32.to_be_bytes());
    let after_tkhd = 8 + be_u32(&trak, 8) as usize;
    let mut body = trak[8..after_tkhd].to_vec();
    body.extend_from_slice(&box_bytes(*b"edts", &box_bytes(*b"elst", &elst)));
    body.extend_from_slice(&trak[after_tkhd..]);
    box_bytes(*b"trak", &body)
}

fn build_mdhd(timescale: u32, duration: u64) -> Vec<u8> {
    let Ok(short) = u32::try_from(duration) else {
        let mut b = vec![0_u8; 36];
        b[0] = 1;
        b[20..24].copy_from_slice(&timescale.to_be_bytes());
        b[24..32].copy_from_slice(&duration.to_be_bytes());
        b[32..34].copy_from_slice(&0x55C4_u16.to_be_bytes());
        return box_bytes(*b"mdhd", &b);
    };
    let mut b = vec![0_u8; 24];
    b[12..16].copy_from_slice(&timescale.to_be_bytes());
    b[16..20].copy_from_slice(&short.to_be_bytes());
    b[20..22].copy_from_slice(&0x55C4_u16.to_be_bytes());
    box_bytes(*b"mdhd", &b)
}

fn build_hdlr(handler_type: [u8; 4], name: &[u8]) -> Vec<u8> {
    let mut b = vec![0_u8; 24];
    b[8..12].copy_from_slice(&handler_type);
    b.extend_from_slice(name);
    b.push(0);
    box_bytes(*b"hdlr", &b)
}

fn build_dinf() -> Vec<u8> {
    let url = box_bytes(*b"url ", &[0, 0, 0, 1]);
    let mut dref = vec![0, 0, 0, 0, 0, 0, 0, 1];
    dref.extend_from_slice(&url);
    box_bytes(*b"dinf", &box_bytes(*b"dref", &dref))
}

fn build_video_stsd(
    codec: VideoCodec,
    width: u32,
    height: u32,
    vps: &[Vec<u8>],
    sps: &[Vec<u8>],
    pps: &[Vec<u8>],
    bt709: bool,
) -> Vec<u8> {
    let (sample_tag, cfg_box) = match codec {
        VideoCodec::H264 => (*b"avc1", build_avcc_box(sps, pps)),
        VideoCodec::Hevc => (*b"hvc1", build_hvcc_box(vps, sps, pps)),
        VideoCodec::Av1 => (*b"av01", box_bytes(*b"av1C", &[0x81, 0x04, 0x0C, 0x00])),
    };

    let mut entry = vec![0_u8; 78];
    entry[6..8].copy_from_slice(&1_u16.to_be_bytes());
    entry[24..26].copy_from_slice(&(width as u16).to_be_bytes());
    entry[26..28].copy_from_slice(&(height as u16).to_be_bytes());
    entry[28..32].copy_from_slice(&0x0048_0000_u32.to_be_bytes());
    entry[32..36].copy_from_slice(&0x0048_0000_u32.to_be_bytes());
    entry[40..42].copy_from_slice(&1_u16.to_be_bytes());
    entry[74..76].copy_from_slice(&24_u16.to_be_bytes());
    entry[76..78].copy_from_slice(&(-1_i16).to_be_bytes());
    entry.extend_from_slice(&cfg_box);
    if bt709 {
        entry.extend_from_slice(&box_bytes(*b"colr", b"nclc\0\x01\0\x01\0\x01"));
    }
    let mut pasp = Vec::with_capacity(8);
    pasp.extend_from_slice(&1_u32.to_be_bytes());
    pasp.extend_from_slice(&1_u32.to_be_bytes());
    entry.extend_from_slice(&box_bytes(*b"pasp", &pasp));

    let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
    stsd.extend_from_slice(&box_bytes(sample_tag, &entry));
    box_bytes(*b"stsd", &stsd)
}

fn build_avcc_box(sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Vec<u8> {
    let default_sps = vec![0x67, 0x64, 0x00, 0x2A, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58];
    let default_pps = vec![0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];
    let sps_ref = if sps.is_empty() { &default_sps } else { &sps[0] };
    let pps_ref = if pps.is_empty() { &default_pps } else { &pps[0] };

    let mut b = vec![
        1,
        *sps_ref.get(1).unwrap_or(&0x64),
        *sps_ref.get(2).unwrap_or(&0x00),
        *sps_ref.get(3).unwrap_or(&0x2A),
        0xFF,
        0xE1,
    ];
    b.extend_from_slice(&(sps_ref.len() as u16).to_be_bytes());
    b.extend_from_slice(sps_ref);
    b.push(1);
    b.extend_from_slice(&(pps_ref.len() as u16).to_be_bytes());
    b.extend_from_slice(pps_ref);
    box_bytes(*b"avcC", &b)
}

fn build_hvcc_box(vps: &[Vec<u8>], sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0_u8; 23];
    b[0] = 1;
    b[1] = 0x01;
    b[2] = 0x60;
    b[12] = 0x99;
    b[13] = 0xF0;
    b[14] = 0x00;
    b[15] = 0xFC;
    b[16] = 0xFD;
    b[17] = 0xF8;
    b[18] = 0xF8;
    b[21] = 0xFF;
    let mut arrays: Vec<(u8, &[u8])> = Vec::new();
    if let Some(v) = vps.first() {
        arrays.push((32, v.as_slice()));
    }
    if let Some(s) = sps.first() {
        arrays.push((33, s.as_slice()));
    }
    if let Some(p) = pps.first() {
        arrays.push((34, p.as_slice()));
    }
    b[22] = arrays.len() as u8;
    for (nal_type, nal) in arrays {
        b.push(0x80 | (nal_type & 0x3F));
        b.extend_from_slice(&1_u16.to_be_bytes());
        b.extend_from_slice(&(nal.len() as u16).to_be_bytes());
        b.extend_from_slice(nal);
    }
    box_bytes(*b"hvcC", &b)
}

fn build_pcm_sowt_stsd() -> Vec<u8> {
    let mut entry = vec![0_u8; 28];
    entry[6..8].copy_from_slice(&1_u16.to_be_bytes());
    entry[16..18].copy_from_slice(&2_u16.to_be_bytes());
    entry[18..20].copy_from_slice(&16_u16.to_be_bytes());
    entry[24..26].copy_from_slice(&48_000_u16.to_be_bytes());
    let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
    stsd.extend_from_slice(&box_bytes(*b"sowt", &entry));
    box_bytes(*b"stsd", &stsd)
}

fn build_aac_stsd(asc: &[u8]) -> Vec<u8> {
    let raw_asc = if asc.is_empty() { &[0x11, 0x90] } else { asc };
    let asc_slice = &raw_asc[..raw_asc.len().min(200)];
    let mut dec_spec = vec![0x05_u8, asc_slice.len() as u8];
    dec_spec.extend_from_slice(asc_slice);

    let mut dec_cfg_body = Vec::new();
    dec_cfg_body.push(0x40);
    dec_cfg_body.push(0x15);
    dec_cfg_body.extend_from_slice(&[0x00, 0x00, 0x00]);
    dec_cfg_body.extend_from_slice(&192_000_u32.to_be_bytes());
    dec_cfg_body.extend_from_slice(&192_000_u32.to_be_bytes());
    dec_cfg_body.extend_from_slice(&dec_spec);
    let mut dec_cfg = vec![0x04_u8, dec_cfg_body.len() as u8];
    dec_cfg.extend_from_slice(&dec_cfg_body);

    let sl_cfg = [0x06_u8, 0x01, 0x02];

    let mut es_body = Vec::new();
    es_body.extend_from_slice(&[0x00, 0x01, 0x00]);
    es_body.extend_from_slice(&dec_cfg);
    es_body.extend_from_slice(&sl_cfg);

    let mut esds = vec![0_u8, 0, 0, 0, 0x03, es_body.len() as u8];
    esds.extend_from_slice(&es_body);
    let esds_box = box_bytes(*b"esds", &esds);

    let mut entry = vec![0_u8; 28];
    entry[6..8].copy_from_slice(&1_u16.to_be_bytes());
    entry[16..18].copy_from_slice(&2_u16.to_be_bytes());
    entry[18..20].copy_from_slice(&16_u16.to_be_bytes());
    entry[24..26].copy_from_slice(&48_000_u16.to_be_bytes());
    entry.extend_from_slice(&esds_box);

    let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
    stsd.extend_from_slice(&box_bytes(*b"mp4a", &entry));
    box_bytes(*b"stsd", &stsd)
}

fn ensure_video_stsd_pasp(stsd_box: &[u8]) -> Vec<u8> {
    if stsd_box.len() < 102 || &stsd_box[4..8] != b"stsd" || be_u32(stsd_box, 12) != 1 {
        return stsd_box.to_vec();
    }
    let entry_size = be_u32(stsd_box, 16) as usize;
    if entry_size < 86 || 16 + entry_size > stsd_box.len() {
        return stsd_box.to_vec();
    }
    let children = &stsd_box[102..16 + entry_size];
    for (tag, _) in iter_boxes(children) {
        if &tag == b"pasp" {
            return stsd_box.to_vec();
        }
    }
    let mut pasp = Vec::with_capacity(8);
    pasp.extend_from_slice(&1_u32.to_be_bytes());
    pasp.extend_from_slice(&1_u32.to_be_bytes());
    let pasp_box = box_bytes(*b"pasp", &pasp);

    let mut out = Vec::with_capacity(stsd_box.len() + pasp_box.len());
    out.extend_from_slice(&stsd_box[..16 + entry_size]);
    out.extend_from_slice(&pasp_box);
    out.extend_from_slice(&stsd_box[16 + entry_size..]);
    let new_stsd_size = (be_u32(&out, 0) + pasp_box.len() as u32).to_be_bytes();
    let new_entry_size = (entry_size as u32 + pasp_box.len() as u32).to_be_bytes();
    out[0..4].copy_from_slice(&new_stsd_size);
    out[16..20].copy_from_slice(&new_entry_size);
    out
}

#[allow(clippy::too_many_arguments)]
fn build_video_trak(
    track_id: u32,
    movie_dur: u32,
    timescale: u32,
    media_dur: u64,
    width: u32,
    height: u32,
    stsd: &[u8],
    samples: &[MuxedSample],
) -> Vec<u8> {
    let tkhd = build_tkhd(track_id, movie_dur, width, height, false, true, 0);
    let mdhd = build_mdhd(timescale, media_dur);
    let hdlr = build_hdlr(*b"vide", b"Rewind Video");
    let vmhd = box_bytes(*b"vmhd", &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    let dinf = build_dinf();
    let stbl = build_stbl(stsd, samples, true);
    let mut minf = Vec::new();
    minf.extend_from_slice(&vmhd);
    minf.extend_from_slice(&dinf);
    minf.extend_from_slice(&stbl);
    let mut mdia = Vec::new();
    mdia.extend_from_slice(&mdhd);
    mdia.extend_from_slice(&hdlr);
    mdia.extend_from_slice(&box_bytes(*b"minf", &minf));
    let mut trak = Vec::new();
    trak.extend_from_slice(&tkhd);
    trak.extend_from_slice(&box_bytes(*b"mdia", &mdia));
    box_bytes(*b"trak", &trak)
}

#[allow(clippy::too_many_arguments)]
fn build_audio_trak(
    track_id: u32,
    movie_dur: u32,
    timescale: u32,
    media_dur: u64,
    stsd: &[u8],
    samples: &[MuxedSample],
    handler_name: &[u8],
    enabled: bool,
    alternate_group: u16,
) -> Vec<u8> {
    let tkhd = build_tkhd(track_id, movie_dur, 0, 0, true, enabled, alternate_group);
    let mdhd = build_mdhd(timescale, media_dur);
    let hdlr = build_hdlr(*b"soun", handler_name);
    let smhd = box_bytes(*b"smhd", &[0, 0, 0, 0, 0, 0, 0, 0]);
    let dinf = build_dinf();
    let stbl = build_stbl(stsd, samples, false);
    let mut minf = Vec::new();
    minf.extend_from_slice(&smhd);
    minf.extend_from_slice(&dinf);
    minf.extend_from_slice(&stbl);
    let mut mdia = Vec::new();
    mdia.extend_from_slice(&mdhd);
    mdia.extend_from_slice(&hdlr);
    mdia.extend_from_slice(&box_bytes(*b"minf", &minf));
    let mut trak = Vec::new();
    trak.extend_from_slice(&tkhd);
    trak.extend_from_slice(&box_bytes(*b"mdia", &mdia));
    box_bytes(*b"trak", &trak)
}

fn build_stbl(stsd: &[u8], samples: &[MuxedSample], emit_stss: bool) -> Vec<u8> {
    let mut stts_runs: Vec<(u32, u32)> = Vec::new();
    for s in samples {
        if let Some(last) = stts_runs.last_mut() {
            if last.1 == s.duration_ticks {
                last.0 += 1;
                continue;
            }
        }
        stts_runs.push((1, s.duration_ticks));
    }
    let mut stts = vec![0, 0, 0, 0];
    stts.extend_from_slice(&(stts_runs.len() as u32).to_be_bytes());
    for (cnt, dur) in stts_runs {
        stts.extend_from_slice(&cnt.to_be_bytes());
        stts.extend_from_slice(&dur.to_be_bytes());
    }

    let mut stsc = vec![0, 0, 0, 0];
    stsc.extend_from_slice(&1_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes());

    let mut stsz = vec![0, 0, 0, 0, 0, 0, 0, 0];
    stsz.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    for s in samples {
        stsz.extend_from_slice(&s.size.to_be_bytes());
    }

    let use_co64 = samples.iter().any(|s| s.offset > u32::MAX as u64);
    let chunk_box = if use_co64 {
        let mut co64 = vec![0, 0, 0, 0];
        co64.extend_from_slice(&(samples.len() as u32).to_be_bytes());
        for s in samples {
            co64.extend_from_slice(&s.offset.to_be_bytes());
        }
        box_bytes(*b"co64", &co64)
    } else {
        let mut stco = vec![0, 0, 0, 0];
        stco.extend_from_slice(&(samples.len() as u32).to_be_bytes());
        for s in samples {
            stco.extend_from_slice(&(s.offset as u32).to_be_bytes());
        }
        box_bytes(*b"stco", &stco)
    };

    let mut body = Vec::new();
    body.extend_from_slice(stsd);
    body.extend_from_slice(&box_bytes(*b"stts", &stts));
    if samples.iter().any(|s| s.cts_offset != 0) {
        let mut ctts_runs: Vec<(u32, i32)> = Vec::new();
        for s in samples {
            if let Some(last) = ctts_runs.last_mut() {
                if last.1 == s.cts_offset {
                    last.0 += 1;
                    continue;
                }
            }
            ctts_runs.push((1, s.cts_offset));
        }
        let version = u8::from(samples.iter().any(|s| s.cts_offset < 0));
        let mut ctts = vec![version, 0, 0, 0];
        ctts.extend_from_slice(&(ctts_runs.len() as u32).to_be_bytes());
        for (cnt, off) in ctts_runs {
            ctts.extend_from_slice(&cnt.to_be_bytes());
            if version == 1 {
                ctts.extend_from_slice(&off.to_be_bytes());
            } else {
                ctts.extend_from_slice(&(off as u32).to_be_bytes());
            }
        }
        body.extend_from_slice(&box_bytes(*b"ctts", &ctts));
    }
    if emit_stss {
        let syncs: Vec<u32> = samples
            .iter()
            .enumerate()
            .filter_map(|(i, s)| if s.is_sync { Some((i + 1) as u32) } else { None })
            .collect();
        if !syncs.is_empty() {
            let mut stss = vec![0, 0, 0, 0];
            stss.extend_from_slice(&(syncs.len() as u32).to_be_bytes());
            for idx in syncs {
                stss.extend_from_slice(&idx.to_be_bytes());
            }
            body.extend_from_slice(&box_bytes(*b"stss", &stss));
        }
    }
    body.extend_from_slice(&box_bytes(*b"stsc", &stsc));
    body.extend_from_slice(&box_bytes(*b"stsz", &stsz));
    body.extend_from_slice(&chunk_box);
    box_bytes(*b"stbl", &body)
}

struct ParsedTrack {
    is_video: bool,
    width: u32,
    height: u32,
    timescale: u32,
    mdhd_duration: u64,
    stsd_box: Vec<u8>,
    codec_label: String,
    handler_name: String,
    samples: Vec<MuxedSample>,
    edit_delay: u64,
    edit_media_time: i64,
}

impl ParsedTrack {
    fn edit_start(&self, movie_scale: u32) -> f64 {
        self.edit_media_time as f64 / self.timescale.max(1) as f64 - self.edit_delay as f64 / movie_scale.max(1) as f64
    }
}

pub(crate) struct Mp4Packet {
    pub offset: u64,
    pub size: u32,
    pub pts: i64,
    pub duration: i64,
    pub is_key: bool,
}

impl Mp4Packet {
    pub fn hidden(&self) -> bool {
        (1..1_000).contains(&self.duration)
    }
}

pub(crate) struct Mp4Track {
    pub is_video: bool,
    pub fourcc: [u8; 4],
    pub width: u32,
    pub height: u32,
    pub config: Vec<u8>,
    pub nal_len: usize,
    pub edit_start: f64,
    pub packets: Vec<Mp4Packet>,
}

pub(crate) fn read_mp4_tracks(path: &Path) -> Result<Vec<Mp4Track>, String> {
    let mut file = File::open(path).map_err(|e| format!("open mp4: {e}"))?;
    let len = file.metadata().map_err(|e| format!("stat mp4: {e}"))?.len();
    mp4_tracks_from_moov(&read_moov_bytes(&mut file, len)?, len)
}

fn mp4_tracks_from_moov(moov: &[u8], file_len: u64) -> Result<Vec<Mp4Track>, String> {
    let (movie_scale, _, tracks) = parse_moov_bytes(moov)?;
    Ok(tracks
        .into_iter()
        .map(|t| {
            let scale = t.timescale as f64;
            let ticks = |n: i64| (n as f64 * 10_000_000.0 / scale).round() as i64;
            let entries = iter_boxes(t.stsd_box.get(16..).unwrap_or(&[]));
            let (fourcc, entry) = entries.first().copied().unwrap_or_default();
            let extras = iter_boxes(entry.get(if t.is_video { 78 } else { 28 }..).unwrap_or(&[]));
            let extra = |tag: &[u8; 4]| extras.iter().find(|(t, _)| t == tag).map(|(_, b)| *b);
            let (config, nal_len) = if let Some(b) = extra(b"hvcC") {
                hvcc_parameter_sets(b)
            } else if let Some(b) = extra(b"avcC") {
                avcc_parameter_sets(b)
            } else {
                (extra(b"esds").and_then(esds_audio_config).unwrap_or_default(), 0)
            };
            let mut dts = 0_i64;
            let packets = t
                .samples
                .iter()
                .map(|s| {
                    let pts = ticks(dts.saturating_add(s.cts_offset as i64));
                    dts = dts.saturating_add(s.duration_ticks as i64);
                    let inside = s.offset.checked_add(s.size as u64).is_some_and(|end| end <= file_len);
                    let (offset, size) = if inside { (s.offset, s.size) } else { (file_len, 1) };
                    Mp4Packet {
                        offset,
                        size,
                        pts,
                        duration: ticks(s.duration_ticks as i64),
                        is_key: s.is_sync,
                    }
                })
                .collect();
            Mp4Track {
                is_video: t.is_video,
                fourcc,
                width: t.width,
                height: t.height,
                config,
                nal_len,
                edit_start: t.edit_start(movie_scale),
                packets,
            }
        })
        .collect())
}

fn push_annex_b_sets(b: &[u8], off: &mut usize, count: usize, out: &mut Vec<u8>) {
    for _ in 0..count {
        let len = be_u16(b, *off) as usize;
        let Some(set) = b.get(*off + 2..*off + 2 + len) else {
            return;
        };
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(set);
        *off += 2 + len;
    }
}

fn hvcc_parameter_sets(b: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut off = 23;
    for _ in 0..b.get(22).copied().unwrap_or(0) {
        let count = be_u16(b, off + 1) as usize;
        off += 3;
        push_annex_b_sets(b, &mut off, count, &mut out);
    }
    (out, (b.get(21).copied().unwrap_or(3) & 3) as usize + 1)
}

fn avcc_parameter_sets(b: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut off = 6;
    push_annex_b_sets(b, &mut off, (b.get(5).copied().unwrap_or(0) & 31) as usize, &mut out);
    let count = b.get(off).copied().unwrap_or(0) as usize;
    off += 1;
    push_annex_b_sets(b, &mut off, count, &mut out);
    (out, (b.get(4).copied().unwrap_or(3) & 3) as usize + 1)
}

fn esds_audio_config(b: &[u8]) -> Option<Vec<u8>> {
    let mut off = 4;
    loop {
        let tag = *b.get(off)?;
        off += 1;
        let mut len = 0_usize;
        loop {
            let v = *b.get(off)?;
            off += 1;
            len = (len << 7 | (v & 127) as usize) & 0xFF_FFFF;
            if v & 128 == 0 {
                break;
            }
        }
        match tag {
            3 => off += 3,
            4 => off += 13,
            5 => return b.get(off..off + len).map(<[u8]>::to_vec),
            _ => off += len,
        }
    }
}

fn begin_mdat(f: &mut BufWriter<File>) -> Result<u64, String> {
    let mdat_pos = f.stream_position().map_err(|e| e.to_string())?;
    f.write_all(&8_u32.to_be_bytes()).map_err(|e| e.to_string())?;
    f.write_all(b"free").map_err(|e| e.to_string())?;
    f.write_all(&0_u32.to_be_bytes()).map_err(|e| e.to_string())?;
    f.write_all(b"mdat").map_err(|e| e.to_string())?;
    Ok(mdat_pos)
}

fn finish_mdat(f: &mut BufWriter<File>, mdat_pos: u64) -> Result<(), String> {
    let mdat_end = f.stream_position().map_err(|e| e.to_string())?;
    let mdat_32_size = mdat_end - (mdat_pos + 8);
    f.flush().map_err(|e| e.to_string())?;
    let inner = f.get_mut();
    if let Ok(sz32) = u32::try_from(mdat_32_size) {
        inner
            .seek(SeekFrom::Start(mdat_pos + 8))
            .map_err(|e| e.to_string())?;
        inner
            .write_all(&sz32.to_be_bytes())
            .map_err(|e| e.to_string())?;
    } else {
        let total_64 = mdat_end - mdat_pos;
        inner
            .seek(SeekFrom::Start(mdat_pos))
            .map_err(|e| e.to_string())?;
        inner
            .write_all(&1_u32.to_be_bytes())
            .map_err(|e| e.to_string())?;
        inner.write_all(b"mdat").map_err(|e| e.to_string())?;
        inner
            .write_all(&total_64.to_be_bytes())
            .map_err(|e| e.to_string())?;
    }
    inner
        .seek(SeekFrom::Start(mdat_end))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn read_and_parse_mp4_moov(path: &Path) -> Result<(u32, u32, Vec<ParsedTrack>), String> {
    let mut file = File::open(path).map_err(|e| format!("open mp4: {e}"))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("stat mp4: {e}"))?
        .len();
    let moov = read_moov_bytes(&mut file, file_len)?;
    parse_moov_bytes(&moov)
}

pub fn probe_mp4_audio_track_names(path: &Path) -> Vec<String> {
    let Ok((_, _, tracks)) = read_and_parse_mp4_moov(path) else {
        return Vec::new();
    };
    tracks
        .into_iter()
        .filter(|t| !t.is_video)
        .map(|t| t.handler_name)
        .collect()
}

fn be_u16(b: &[u8], off: usize) -> u16 {
    b.get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_be_bytes)
        .unwrap_or(0)
}

fn be_u32(b: &[u8], off: usize) -> u32 {
    b.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_be_bytes)
        .unwrap_or(0)
}

fn be_u64(b: &[u8], off: usize) -> u64 {
    b.get(off..off + 8)
        .and_then(|s| s.try_into().ok())
        .map(u64::from_be_bytes)
        .unwrap_or(0)
}

fn iter_boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut off = 0;
    while off + 8 <= data.len() {
        let sz = be_u32(data, off) as usize;
        let Some(tag) = data
            .get(off + 4..off + 8)
            .and_then(|s| <[u8; 4]>::try_from(s).ok())
        else {
            break;
        };
        let (hdr, total) = if sz == 1 && off + 16 <= data.len() {
            let big = be_u64(data, off + 8) as usize;
            (16, big)
        } else if sz == 0 {
            (8, data.len() - off)
        } else {
            (8, sz)
        };
        let Some(end) = off.checked_add(total) else {
            break;
        };
        if total < hdr || end > data.len() {
            break;
        }
        out.push((tag, &data[off + hdr..end]));
        off = end;
    }
    out
}

fn read_moov_bytes(file: &mut File, file_len: u64) -> Result<Vec<u8>, String> {
    let mut pos = 0_u64;
    let mut hdr = [0_u8; 8];
    while pos + 8 <= file_len {
        file.seek(SeekFrom::Start(pos)).map_err(|e| format!("seek mp4 box: {e}"))?;
        file.read_exact(&mut hdr).map_err(|e| format!("read mp4 box header: {e}"))?;
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let tag = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (hdr_len, box_len) = if size32 == 1 {
            if pos + 16 > file_len {
                break;
            }
            let mut ext = [0_u8; 8];
            file.read_exact(&mut ext).map_err(|e| format!("read mp4 largesize: {e}"))?;
            (16_u64, u64::from_be_bytes(ext))
        } else if size32 == 0 {
            (8_u64, file_len - pos)
        } else {
            (8_u64, size32)
        };
        let Some(end_pos) = pos.checked_add(box_len) else {
            break;
        };
        if box_len < hdr_len || end_pos > file_len {
            break;
        }
        if &tag == b"moov" {
            let body_u64 = box_len - hdr_len;
            if body_u64 > 64 * 1024 * 1024 {
                return Err("moov atom exceeds 64 MB limit".to_owned());
            }
            let body_len = usize::try_from(body_u64)
                .map_err(|_| "moov atom exceeds addressable memory".to_owned())?;
            let mut moov = vec![0_u8; body_len];
            file.read_exact(&mut moov).map_err(|e| format!("read moov atom: {e}"))?;
            return Ok(moov);
        }
        pos = end_pos;
    }
    Err("Missing moov atom".to_owned())
}

fn parse_moov_bytes(moov: &[u8]) -> Result<(u32, u32, Vec<ParsedTrack>), String> {
    let mut movie_timescale = 1000_u32;
    let mut movie_duration = 0_u32;
    let mut tracks = Vec::new();

    for (tag, body) in iter_boxes(moov) {
        if &tag == b"mvhd" && body.len() >= 20 {
            let v = body[0];
            if v == 0 {
                movie_timescale = be_u32(body, 12).max(1);
                movie_duration = (be_u32(body, 16) as u64).min(u32::MAX as u64) as u32;
            } else if v == 1 && body.len() >= 32 {
                movie_timescale = be_u32(body, 20).max(1);
                movie_duration = be_u64(body, 24).min(u32::MAX as u64) as u32;
            }
        } else if &tag == b"trak" {
            if let Some(t) = parse_single_trak(body) {
                tracks.push(t);
            }
        }
    }

    if tracks.is_empty() {
        return Err("No valid tracks in MP4".to_owned());
    }
    Ok((movie_timescale, movie_duration, tracks))
}

fn copy_src_sample(
    src_reader: &mut BufReader<File>,
    src_pos: &mut u64,
    offset: u64,
    size: u32,
    dst: &mut BufWriter<File>,
    scratch: &mut [u8],
) -> Result<u64, String> {
    let new_off = dst.stream_position().map_err(|e| e.to_string())?;
    if *src_pos != offset {
        src_reader
            .seek(SeekFrom::Start(offset))
            .map_err(|e| format!("seek source mp4: {e}"))?;
        *src_pos = offset;
    }
    let mut remaining = size as usize;
    while remaining > 0 {
        let to_read = remaining.min(scratch.len());
        src_reader
            .read_exact(&mut scratch[..to_read])
            .map_err(|e| format!("read source mp4: {e}"))?;
        dst.write_all(&scratch[..to_read])
            .map_err(|e| e.to_string())?;
        *src_pos += to_read as u64;
        remaining -= to_read;
    }
    Ok(new_off)
}

fn parse_single_trak(trak_body: &[u8]) -> Option<ParsedTrack> {
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut timescale = 90_000_u32;
    let mut mdhd_duration = 0_u64;
    let mut is_video = false;
    let mut stsd_box = Vec::new();
    let mut codec_label = String::new();
    let mut handler_name = String::new();
    let mut stts_entries: Vec<(u32, u32)> = Vec::new();
    let mut ctts_entries: Vec<(u32, i32)> = Vec::new();
    let mut stsc_entries: Vec<(u32, u32, u32)> = Vec::new();
    let mut stsz_sizes: Vec<u32> = Vec::new();
    let mut chunk_offsets: Vec<u64> = Vec::new();
    let mut sync_set: Vec<u32> = Vec::new();
    let mut edit_delay = 0_u64;
    let mut edit_media_time = 0_i64;

    for (tag, body) in iter_boxes(trak_body) {
        if &tag == b"tkhd" && body.len() >= 84 {
            width = be_u32(body, 76) >> 16;
            height = be_u32(body, 80) >> 16;
        } else if &tag == b"edts" {
            for (_, b) in iter_boxes(body).into_iter().filter(|(t, _)| t == b"elst") {
                let wide = b.first() == Some(&1);
                for e in b.get(8..).unwrap_or(&[]).chunks_exact(if wide { 20 } else { 12 }) {
                    let (span, start) = if wide {
                        (be_u64(e, 0), be_u64(e, 8) as i64)
                    } else {
                        (be_u32(e, 0) as u64, be_u32(e, 4) as i32 as i64)
                    };
                    if start >= 0 {
                        edit_media_time = start;
                        break;
                    }
                    edit_delay = edit_delay.saturating_add(span);
                }
            }
        } else if &tag == b"mdia" {
            for (mtag, mbody) in iter_boxes(body) {
                if &mtag == b"mdhd" && mbody.len() >= 20 {
                    let v = mbody[0];
                    if v == 0 {
                        timescale = be_u32(mbody, 12).max(1);
                        mdhd_duration = be_u32(mbody, 16) as u64;
                    } else if v == 1 && mbody.len() >= 32 {
                        timescale = be_u32(mbody, 20).max(1);
                        mdhd_duration = be_u64(mbody, 24);
                    }
                } else if &mtag == b"hdlr" && mbody.len() >= 12 {
                    is_video = &mbody[8..12] == b"vide";
                    if mbody.len() > 24 {
                        let raw = &mbody[24..];
                        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                        handler_name = String::from_utf8_lossy(&raw[..end]).trim().to_owned();
                    }
                } else if &mtag == b"minf" {
                    for (nt, nb) in iter_boxes(mbody) {
                        if &nt == b"stbl" {
                            for (st, sb) in iter_boxes(nb) {
                                match &st {
                                    b"stsd" => {
                                        stsd_box = box_bytes(*b"stsd", sb);
                                        if sb.len() >= 16 {
                                            let fourcc = &sb[12..16];
                                            codec_label = match fourcc {
                                                b"hvc1" | b"hev1" => "HEVC".to_owned(),
                                                b"avc1" | b"avc3" => "H.264".to_owned(),
                                                b"av01" => "AV1".to_owned(),
                                                _ => String::from_utf8_lossy(fourcc).into_owned(),
                                            };
                                            if is_video && (width == 0 || height == 0) && sb.len() >= 44 {
                                                width = be_u16(sb, 40) as u32;
                                                height = be_u16(sb, 42) as u32;
                                            }
                                        }
                                    }
                                    b"stts" if sb.len() >= 8 => {
                                        let cnt = (be_u32(sb, 4) as usize).min((sb.len() - 8) / 8);
                                        for i in 0..cnt {
                                            let p = 8 + i * 8;
                                            if p + 8 <= sb.len() {
                                                stts_entries.push((be_u32(sb, p), be_u32(sb, p + 4)));
                                            }
                                        }
                                    }
                                    b"ctts" if sb.len() >= 8 => {
                                        let ver = sb[0];
                                        let cnt = (be_u32(sb, 4) as usize).min((sb.len() - 8) / 8);
                                        for i in 0..cnt {
                                            let p = 8 + i * 8;
                                            if p + 8 <= sb.len() {
                                                let off = if ver == 1 {
                                                    i32::from_be_bytes([
                                                        sb[p + 4],
                                                        sb[p + 5],
                                                        sb[p + 6],
                                                        sb[p + 7],
                                                    ])
                                                } else {
                                                    be_u32(sb, p + 4) as i32
                                                };
                                                ctts_entries.push((be_u32(sb, p), off));
                                            }
                                        }
                                    }
                                    b"stsc" if sb.len() >= 8 => {
                                        let cnt = (be_u32(sb, 4) as usize).min((sb.len() - 8) / 12);
                                        for i in 0..cnt {
                                            let p = 8 + i * 12;
                                            if p + 12 <= sb.len() {
                                                stsc_entries.push((
                                                    be_u32(sb, p),
                                                    be_u32(sb, p + 4),
                                                    be_u32(sb, p + 8),
                                                ));
                                            }
                                        }
                                    }
                                    b"stsz" if sb.len() >= 12 => {
                                        let const_sz = be_u32(sb, 4);
                                        let cnt = be_u32(sb, 8) as usize;
                                        if const_sz > 0 {
                                            if cnt > 2_000_000 {
                                                return None;
                                            }
                                            stsz_sizes = vec![const_sz; cnt];
                                        } else {
                                            let max_cnt = (sb.len().saturating_sub(12)) / 4;
                                            for i in 0..cnt.min(max_cnt) {
                                                let p = 12 + i * 4;
                                                stsz_sizes.push(be_u32(sb, p));
                                            }
                                        }
                                    }
                                    b"stco" if sb.len() >= 8 => {
                                        let cnt = be_u32(sb, 4) as usize;
                                        let max_cnt = (sb.len() - 8) / 4;
                                        for i in 0..cnt.min(max_cnt) {
                                            let p = 8 + i * 4;
                                            chunk_offsets.push(be_u32(sb, p) as u64);
                                        }
                                    }
                                    b"co64" if sb.len() >= 8 => {
                                        let cnt = be_u32(sb, 4) as usize;
                                        let max_cnt = (sb.len() - 8) / 8;
                                        for i in 0..cnt.min(max_cnt) {
                                            let p = 8 + i * 8;
                                            chunk_offsets.push(be_u64(sb, p));
                                        }
                                    }
                                    b"stss" if sb.len() >= 8 => {
                                        let cnt = be_u32(sb, 4) as usize;
                                        let max_cnt = (sb.len() - 8) / 4;
                                        for i in 0..cnt.min(max_cnt) {
                                            let p = 8 + i * 4;
                                            sync_set.push(be_u32(sb, p));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if stsz_sizes.is_empty() || chunk_offsets.is_empty() {
        return None;
    }

    let mut durs = Vec::with_capacity(stsz_sizes.len());
    for (cnt, dur) in stts_entries {
        for _ in 0..cnt {
            if durs.len() >= stsz_sizes.len() {
                break;
            }
            durs.push(dur.max(1));
        }
    }
    while durs.len() < stsz_sizes.len() {
        durs.push(1);
    }

    let mut cts_offsets = Vec::with_capacity(stsz_sizes.len());
    for (cnt, off) in ctts_entries {
        for _ in 0..cnt {
            if cts_offsets.len() >= stsz_sizes.len() {
                break;
            }
            cts_offsets.push(off);
        }
    }
    while cts_offsets.len() < stsz_sizes.len() {
        cts_offsets.push(0);
    }

    let mut samples = Vec::with_capacity(stsz_sizes.len());
    let mut sample_idx = 0_usize;
    let mut run = 0_usize;
    let total_chunks = chunk_offsets.len();
    for (c_idx, chunk_offset) in chunk_offsets.iter().enumerate().take(total_chunks) {
        let chunk_num = (c_idx + 1) as u32;
        while stsc_entries.get(run + 1).is_some_and(|(first, _, _)| *first <= chunk_num) {
            run += 1;
        }
        let samples_in_chunk = stsc_entries
            .get(run)
            .filter(|(first, _, _)| *first <= chunk_num)
            .map_or(1, |(_, count, _)| *count);

        let mut off = *chunk_offset;
        for _ in 0..samples_in_chunk {
            if sample_idx >= stsz_sizes.len() {
                break;
            }
            let sz = stsz_sizes[sample_idx];
            let dur = durs[sample_idx];
            let is_sync = sync_set.is_empty() || sync_set.binary_search(&((sample_idx + 1) as u32)).is_ok();
            samples.push(MuxedSample {
                offset: off,
                size: sz,
                duration_ticks: dur,
                cts_offset: cts_offsets[sample_idx],
                is_sync,
            });
            off = off.checked_add(sz as u64)?;
            sample_idx += 1;
        }
    }

    Some(ParsedTrack {
        is_video,
        width,
        height,
        timescale,
        mdhd_duration,
        stsd_box,
        codec_label,
        handler_name,
        samples,
        edit_delay,
        edit_media_time,
    })
}

pub fn probe_mp4_metadata(path: &Path) -> Result<Mp4Metadata, String> {
    let (movie_ts, movie_dur, tracks) = read_and_parse_mp4_moov(path)?;
    let vid = tracks
        .iter()
        .find(|t| t.is_video)
        .ok_or_else(|| "No video track in MP4".to_owned())?;

    let sample_ticks: u64 = vid.samples.iter().map(|s| s.duration_ticks as u64).sum();
    let duration_secs = if vid.mdhd_duration > 0 {
        vid.mdhd_duration as f32 / vid.timescale as f32
    } else if sample_ticks > 0 {
        sample_ticks as f32 / vid.timescale as f32
    } else {
        movie_dur as f32 / movie_ts as f32
    };
    if vid.mdhd_duration > 0 && sample_ticks > 0 {
        let header_secs = vid.mdhd_duration as f64 / vid.timescale as f64;
        let sample_secs = sample_ticks as f64 / vid.timescale as f64;
        if header_secs > 0.0 && ((header_secs - sample_secs).abs() / header_secs) > 0.20 {
            crate::log::warn(
                "remuxer",
                &format!(
                    "duration mismatch for {} ({}): mdhd={:.2}s stts={:.2}s",
                    path.display(),
                    vid.codec_label,
                    header_secs,
                    sample_secs
                ),
            );
        }
    }
    let shown = vid.samples.iter().filter(|s| s.duration_ticks > 1).count();
    let fps = if vid.mdhd_duration > 0 && shown > 0 && duration_secs > 0.05 {
        (shown as f32 / duration_secs)
            .round()
            .clamp(1.0, 1000.0) as u32
    } else if vid.samples.len() >= 2 {
        let mut ticks: Vec<u32> = vid.samples[..vid.samples.len() - 1]
            .iter()
            .map(|s| s.duration_ticks.max(1))
            .collect();
        ticks.sort_unstable();
        let median_ticks = ticks[ticks.len() / 2].max(1);
        (vid.timescale as f32 / median_ticks as f32)
            .round()
            .clamp(1.0, 1000.0) as u32
    } else if duration_secs > 0.05 {
        (vid.samples.len() as f32 / duration_secs)
            .round()
            .clamp(1.0, 1000.0) as u32
    } else {
        60
    };

    Ok(Mp4Metadata {
        duration_secs,
        width: vid.width,
        height: vid.height,
        fps,
        codec: vid.codec_label.clone(),
        track_count: tracks.len(),
    })
}

pub fn probe_mp4_keyframe_times(path: &Path) -> Vec<f32> {
    let Ok((_, _, tracks)) = read_and_parse_mp4_moov(path) else {
        return Vec::new();
    };
    let Some(vid) = tracks.iter().find(|t| t.is_video && t.timescale > 0) else {
        return Vec::new();
    };
    let ts = vid.timescale as f64;
    let mut dts_ticks: i64 = 0;
    let mut out = Vec::new();
    for s in &vid.samples {
        if s.is_sync {
            let pts_ticks = dts_ticks.saturating_add(s.cts_offset as i64).max(0);
            out.push((pts_ticks as f64 / ts) as f32);
        }
        dts_ticks = dts_ticks.saturating_add(s.duration_ticks as i64);
    }
    out.sort_by(|a, b| a.total_cmp(b));
    out
}

#[derive(Debug, Clone, Default)]
pub struct ClipEditSpec<'a> {
    pub start_secs: f32,
    pub end_secs: f32,
    pub vertical_9_16: bool,
    pub cut_ranges: &'a [(f32, f32)],
    pub muted_audio_tracks: &'a [usize],
    pub audio_mute_ranges: &'a [(usize, f32, f32)],
    pub track_volumes: &'a [(usize, f32)],
    pub speed: f32,
    pub cancel: Option<&'a std::sync::atomic::AtomicBool>,
}

pub fn build_kept_intervals(start_secs: f32, end_secs: f32, cut_ranges: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let s0 = start_secs.max(0.0);
    let e0 = end_secs.max(s0 + 0.25);
    let mut cuts: Vec<(f32, f32)> = cut_ranges
        .iter()
        .filter_map(|&(a, b)| {
            let cs = a.min(b).clamp(s0, e0);
            let ce = a.max(b).clamp(s0, e0);
            if ce - cs > 0.05 {
                Some((cs, ce))
            } else {
                None
            }
        })
        .collect();
    cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (cs, ce) in cuts {
        if let Some(last) = merged.last_mut() {
            if cs <= last.1 + 0.02 {
                last.1 = last.1.max(ce);
                continue;
            }
        }
        merged.push((cs, ce));
    }
    let mut kept = Vec::new();
    let mut cur = s0;
    for (cs, ce) in merged {
        if cs - cur > 0.05 {
            kept.push((cur, cs));
        }
        cur = cur.max(ce);
    }
    if e0 - cur > 0.05 {
        kept.push((cur, e0));
    }
    kept
}

fn mutes_of(spec: &ClipEditSpec<'_>, track: usize) -> Vec<(f32, f32)> {
    spec.audio_mute_ranges
        .iter()
        .filter(|&&(t, _, _)| t == track)
        .map(|&(_, ms, me)| (ms.min(me), ms.max(me)))
        .collect()
}

fn gain_of(spec: &ClipEditSpec<'_>, track: usize) -> f32 {
    spec.track_volumes
        .iter()
        .find(|&&(idx, _)| idx == track)
        .map_or(1.0, |&(_, g)| g.clamp(0.0, 2.0))
}

fn encode_silent_aac_frame() -> Option<Vec<u8>> {
    let pcm = vec![0_u8; 1024 * 4 * 4];
    let (frames, _) = encode_pcm_to_aac(pcm.as_slice())?;
    frames.into_iter().last()
}

pub fn edit_mp4_lossless(
    src_path: &Path,
    dst_path: &Path,
    spec: &ClipEditSpec<'_>,
) -> Result<Mp4Metadata, String> {
    edit_mp4_lossless_parts(src_path, dst_path, spec).map(|(meta, _)| meta)
}

struct VideoPart {
    hidden_from: usize,
    from: usize,
    to: usize,
    from_secs: f32,
    to_secs: f32,
}

#[allow(clippy::type_complexity)]
pub fn edit_mp4_lossless_parts(
    src_path: &Path,
    dst_path: &Path,
    spec: &ClipEditSpec<'_>,
) -> Result<(Mp4Metadata, Vec<(f32, f32)>), String> {
    let kept_intervals = build_kept_intervals(spec.start_secs, spec.end_secs, spec.cut_ranges);
    if kept_intervals.is_empty() {
        return Err("Nothing left in clip after cuts".to_owned());
    }

    struct TrimTmpGuard(Option<std::path::PathBuf>);
    impl Drop for TrimTmpGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }

    let is_mkv = src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("mkv"))
        .unwrap_or(false);
    let mut remux_guard = TrimTmpGuard(None);
    let effective_src_buf;
    let effective_src = if is_mkv {
        if let Some(parent) = dst_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
        }
        let remux_tmp = dst_path.with_extension("mkv_remux.mp4");
        let _ = fs::remove_file(&remux_tmp);
        remux_guard.0 = Some(remux_tmp.clone());
        remux_mkv_to_mp4(src_path, &remux_tmp)?;
        effective_src_buf = remux_tmp;
        effective_src_buf.as_path()
    } else {
        src_path
    };

    let mut src_file = File::open(effective_src).map_err(|e| format!("open source mp4: {e}"))?;
    let src_len = src_file
        .metadata()
        .map_err(|e| format!("stat source mp4: {e}"))?
        .len();
    let dst_check = dst_path.parent().unwrap_or_else(|| Path::new("."));
    if let Some(avail) = crate::library::free_disk_space_bytes(dst_check) {
        const RESERVE: u64 = 500 * 1024 * 1024;
        let needed = src_len.saturating_add(RESERVE);
        if avail < needed {
            return Err(format!(
                "Low disk space: {} MB free, need {} MB (incl. 500 MB reserve)",
                avail / (1024 * 1024),
                needed / (1024 * 1024)
            ));
        }
    }
    let moov_bytes = read_moov_bytes(&mut src_file, src_len)?;
    let (movie_scale, _, tracks) = parse_moov_bytes(&moov_bytes)?;
    drop(moov_bytes);
    let mut src_reader = BufReader::with_capacity(256 * 1024, src_file);
    let mut src_pos = u64::MAX;
    let mut copy_buf = vec![0_u8; 256 * 1024];
    let vid_idx = tracks
        .iter()
        .position(|t| t.is_video)
        .ok_or_else(|| "Source MP4 missing video track".to_owned())?;

    let vid = &tracks[vid_idx];
    let mut vid_segments: Vec<VideoPart> = Vec::new();
    let mut min_next_sample = 0_usize;
    let mut starts = Vec::with_capacity(vid.samples.len() + 1);
    let mut acc = 0_u64;
    for s in &vid.samples {
        starts.push(acc);
        acc += s.duration_ticks as u64;
    }
    starts.push(acc);

    for &(iv_start, iv_end) in &kept_intervals {
        let ticks = |secs: f64| (secs * vid.timescale as f64).round() as u64;
        let wanted_from = starts.partition_point(|&t| t <= ticks(iv_start.max(0.0) as f64 + 0.001)) - 1;
        let to = starts
            .partition_point(|&t| t < ticks(iv_end.max(iv_start + 0.05) as f64))
            .min(vid.samples.len());
        let mut wanted_from = wanted_from.max(min_next_sample);
        while wanted_from < to && vid.samples[wanted_from].duration_ticks <= 1 {
            wanted_from += 1;
        }
        if wanted_from >= to {
            continue;
        }
        let Some(key) = vid.samples[..=wanted_from]
            .iter()
            .rposition(|s| s.is_sync)
            .or_else(|| (wanted_from..to).find(|&i| vid.samples[i].is_sync))
        else {
            continue;
        };
        let from = wanted_from.max(key);
        min_next_sample = to;
        let secs = |sample: usize| (starts[sample] as f64 / vid.timescale as f64) as f32;
        vid_segments.push(VideoPart {
            hidden_from: key,
            from,
            to,
            from_secs: secs(from),
            to_secs: secs(to),
        });
    }

    if vid_segments.is_empty() {
        return Err("No video frames in selected range".to_owned());
    }

    if let Some(parent) = dst_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    }
    let tmp_dst = dst_path.with_extension("mp4.trimtmp");
    let mut tmp_guard = TrimTmpGuard(Some(tmp_dst.clone()));
    let mut f = BufWriter::new(File::create(&tmp_dst).map_err(|e| format!("create trimmed mp4: {e}"))?);

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"isom");
    ftyp.extend_from_slice(&512_u32.to_be_bytes());
    ftyp.extend_from_slice(b"isomiso2avc1mp41");
    write_box(&mut f, *b"ftyp", &ftyp).map_err(|e| e.to_string())?;

    let mdat_pos = begin_mdat(&mut f)?;

    let silent_aac: Option<Vec<u8>> = if !spec.audio_mute_ranges.is_empty() {
        encode_silent_aac_frame()
    } else {
        None
    };

    let audio_track_names: Vec<&str> = tracks
        .iter()
        .filter(|t| !t.is_video)
        .map(|t| t.handler_name.as_str())
        .collect();
    let has_master_and_stems = audio_track_names.len() >= 2
        && audio_track_names
            .first()
            .is_some_and(|n| is_mix_track_name(n));
    let speed = crate::stretch::clip_speed(spec.speed);
    let volume_changed = |track: usize| (gain_of(spec, track) - 1.0).abs() > 0.001;
    let stem_tracks: Vec<&ParsedTrack> = tracks
        .iter()
        .filter(|t| !t.is_video)
        .skip(usize::from(has_master_and_stems))
        .collect();
    let any_volume_changed = (0..stem_tracks.len()).any(volume_changed);
    let needs_mix_burn_in = has_master_and_stems
        && (speed != 1.0
            || !spec.muted_audio_tracks.is_empty()
            || any_volume_changed
            || !spec.audio_mute_ranges.is_empty());

    let kept: Vec<(f32, f32)> = vid_segments.iter().map(|p| (p.from_secs, p.to_secs)).collect();
    let mut burned_master: Option<(Vec<MuxedSample>, u64, Vec<u8>)> = None;
    let stems = if needs_mix_burn_in || speed != 1.0 || any_volume_changed {
        let stems = crate::player::decode_audio_tracks_for_export(effective_src, spec.end_secs);
        let last = kept.iter().fold(0.0_f32, |last, part| last.max(part.1));
        let cut_off = |track: &ParsedTrack, pcm: &crate::player::Sound| {
            let ticks: u64 = track.samples.iter().map(|s| s.duration_ticks as u64).sum();
            let own = ticks as f32 / track.timescale.max(1) as f32;
            !pcm.complete || pcm.len() as f32 / (48_000.0 * 4.0) + 0.5 < own.min(last)
        };
        if stems.len() != stem_tracks.len()
            || stem_tracks.iter().zip(&stems).any(|(track, (_, pcm))| cut_off(track, pcm))
        {
            return Err("Could not read the sound of this clip".to_owned());
        }
        stems
    } else {
        Vec::new()
    };
    if needs_mix_burn_in {
        let layers: Vec<EditedTrack<'_>> = stems
            .iter()
            .enumerate()
            .filter(|&(i, (_, pcm))| !spec.muted_audio_tracks.contains(&i) && !pcm.is_empty())
            .map(|(i, (_, pcm))| EditedTrack::new(spec, i, pcm, &kept))
            .collect();
        if !layers.is_empty() {
            let layers: Vec<&dyn PcmSource> = layers.iter().map(|l| l as &dyn PcmSource).collect();
            burned_master = Some(write_edited_sound(&mut f, &TimelineMix::new(&layers), speed)?);
        }
    }

    let mut out_tracks_samples: Vec<(usize, Vec<MuxedSample>, u64, u64)> = Vec::new();
    let mut encoded_stsd: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut audio_ordinal = 0_usize;
    for (t_idx, tr) in tracks.iter().enumerate() {
        if !tr.is_video {
            if has_master_and_stems && audio_ordinal == 0 && needs_mix_burn_in {
                audio_ordinal += 1;
                continue;
            }
            let cur_ord = if has_master_and_stems {
                audio_ordinal.saturating_sub(1)
            } else {
                audio_ordinal
            };
            audio_ordinal += 1;
            if spec.muted_audio_tracks.contains(&cur_ord) {
                continue;
            }
            let mute_wins = mutes_of(spec, cur_ord);
            if speed != 1.0 || volume_changed(cur_ord) {
                if spec
                    .cancel
                    .is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire))
                {
                    return Err("Cancelled".to_owned());
                }
                let edited = EditedTrack::new(spec, cur_ord, &stems[cur_ord].1, &kept);
                let (samples, ticks, stsd) = write_edited_sound(&mut f, &edited, speed)?;
                out_tracks_samples.push((t_idx, samples, ticks, 0));
                encoded_stsd.push((t_idx, stsd));
                continue;
            }

            let mut copied = Vec::new();
            let mut total_ticks = 0_u64;
            let mut cum_target_ticks = 0_u64;
            let mut lead_ticks = 0_u64;
            let sound_offset = tr.edit_start(movie_scale) - vid.edit_start(movie_scale);
            for (part, &(actual_start_secs, actual_end_secs)) in kept.iter().enumerate() {
                let part_start = (actual_start_secs as f64 + sound_offset) * tr.timescale as f64;
                let late_ticks = total_ticks.saturating_sub(lead_ticks + cum_target_ticks);
                let t_start = part_start.round().max(0.0) as u64 + late_ticks;
                let seg_dur_ticks =
                    ((actual_end_secs - actual_start_secs).max(0.0) * tr.timescale as f32).round() as u64;
                cum_target_ticks += seg_dur_ticks;
                let t_end = t_start.saturating_add((cum_target_ticks + lead_ticks).saturating_sub(total_ticks));
                let mut a = 0_u64;
                let mut from_i = tr.samples.len();
                let mut to_i = tr.samples.len();
                let mut found_from = false;
                let mut from_ticks = 0_u64;
                for (i, s) in tr.samples.iter().enumerate() {
                    if !found_from && a + s.duration_ticks as u64 > t_start {
                        from_i = i;
                        from_ticks = a;
                        found_from = true;
                        if part == 0 {
                            lead_ticks = t_start.saturating_sub(a);
                        }
                    }
                    a += s.duration_ticks as u64;
                    if a >= t_end {
                        to_i = i + 1;
                        break;
                    }
                }
                let to_i = to_i.max(from_i);
                let is_aac = tr.stsd_box.windows(4).any(|w| w == b"mp4a");
                let mut cur_t = from_ticks;
                for s in &tr.samples[from_i..to_i] {
                    let sample_sec = cur_t as f32 / tr.timescale.max(1) as f32;
                    cur_t += s.duration_ticks as u64;
                    let muted_here = mute_wins
                        .iter()
                        .any(|&(ms, me)| sample_sec >= ms && sample_sec < me);
                    if muted_here {
                        if is_aac {
                            if let Some(ref sil) = silent_aac {
                                let new_off = f.stream_position().map_err(|e| e.to_string())?;
                                f.write_all(sil).map_err(|e| e.to_string())?;
                                copied.push(MuxedSample {
                                    offset: new_off,
                                    size: sil.len() as u32,
                                    duration_ticks: s.duration_ticks,
                                    cts_offset: s.cts_offset,
                                    is_sync: s.is_sync,
                                });
                                total_ticks += s.duration_ticks as u64;
                                continue;
                            }
                        } else if s.size > 0 {
                            let new_off = f.stream_position().map_err(|e| e.to_string())?;
                            let sil_pcm = vec![0_u8; s.size as usize];
                            f.write_all(&sil_pcm).map_err(|e| e.to_string())?;
                            copied.push(MuxedSample {
                                offset: new_off,
                                size: s.size,
                                duration_ticks: s.duration_ticks,
                                cts_offset: s.cts_offset,
                                is_sync: s.is_sync,
                            });
                            total_ticks += s.duration_ticks as u64;
                            continue;
                        }
                    }
                    if spec
                        .cancel
                        .is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire))
                    {
                        return Err("Cancelled".to_owned());
                    }
                    if s.offset.saturating_add(s.size as u64) <= src_len {
                        let new_off = copy_src_sample(
                            &mut src_reader,
                            &mut src_pos,
                            s.offset,
                            s.size,
                            &mut f,
                            &mut copy_buf,
                        )?;
                        copied.push(MuxedSample {
                            offset: new_off,
                            size: s.size,
                            duration_ticks: s.duration_ticks,
                            cts_offset: s.cts_offset,
                            is_sync: s.is_sync,
                        });
                        total_ticks += s.duration_ticks as u64;
                    }
                }
            }
            out_tracks_samples.push((t_idx, copied, total_ticks, lead_ticks));
            continue;
        }

        let mut copied = Vec::new();
        let mut total_ticks = 0_u64;
        let lead_ticks = (vid_segments[0].from - vid_segments[0].hidden_from) as u64;
        for part in &vid_segments {
            for (i, s) in (part.hidden_from..part.to).map(|i| (i, &tr.samples[i])) {
                if spec
                    .cancel
                    .is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire))
                {
                    return Err("Cancelled".to_owned());
                }
                if s.offset.saturating_add(s.size as u64) <= src_len {
                    let new_off = copy_src_sample(
                        &mut src_reader,
                        &mut src_pos,
                        s.offset,
                        s.size,
                        &mut f,
                        &mut copy_buf,
                    )?;
                    let hidden = i < part.from;
                    let duration_ticks = if hidden { 1 } else { s.duration_ticks };
                    copied.push(MuxedSample {
                        offset: new_off,
                        size: s.size,
                        duration_ticks,
                        cts_offset: if hidden { 0 } else { s.cts_offset },
                        is_sync: s.is_sync,
                    });
                    total_ticks += duration_ticks as u64;
                }
            }
        }
        out_tracks_samples.push((t_idx, copied, total_ticks, lead_ticks));
    }

    finish_mdat(&mut f, mdat_pos)?;

    let movie_timescale = 1000_u32;
    let vid_ticks_out = out_tracks_samples
        .iter()
        .find(|(ti, ..)| *ti == vid_idx)
        .map(|(_, _, ticks, lead)| ticks - lead)
        .unwrap_or(0);
    let vid_timescale_out = (vid.timescale as f64 * speed as f64).round() as u32;
    let movie_dur_ms = ((vid_ticks_out * movie_timescale as u64) / vid_timescale_out as u64).max(1) as u32;

    let mut moov_body = Vec::new();
    let extra_master = usize::from(burned_master.is_some());
    moov_body.extend_from_slice(&build_mvhd(
        movie_timescale,
        movie_dur_ms,
        (tracks.len() + extra_master + 1) as u32,
    ));

    if spec.vertical_9_16 {
        return Err("9:16 vertical crop requires transcoding".to_owned());
    }
    let (out_w, out_h) = (vid.width, vid.height);

    let mut next_tid = 1_u32;
    let out_audio_count = out_tracks_samples
        .iter()
        .filter(|(ti, s, ..)| !tracks[*ti].is_video && !s.is_empty())
        .count()
        + usize::from(burned_master.is_some());
    for (t_idx, samples_out, ticks_out, lead_ticks) in out_tracks_samples {
        if samples_out.is_empty() {
            continue;
        }
        let tr = &tracks[t_idx];
        let encoded = encoded_stsd.iter().find(|(ti, _)| *ti == t_idx).map(|(_, stsd)| stsd);
        let timescale = match (tr.is_video, encoded) {
            (true, _) => vid_timescale_out,
            (false, Some(_)) => 48_000,
            (false, None) => tr.timescale,
        };
        let shown_ticks = ticks_out.saturating_sub(lead_ticks);
        let dur_ms = ((shown_ticks * movie_timescale as u64) / timescale as u64).max(1) as u32;
        if tr.is_video {
            let stsd_with_pasp = ensure_video_stsd_pasp(&tr.stsd_box);
            let trak = build_video_trak(
                next_tid,
                dur_ms,
                timescale,
                ticks_out,
                out_w,
                out_h,
                &stsd_with_pasp,
                &samples_out,
            );
            moov_body.extend_from_slice(&with_edit_start(trak, dur_ms, lead_ticks));
            next_tid += 1;
            if let Some((ref bm_samples, bm_ticks, ref bm_stsd)) = burned_master {
                let bm_dur_ms = ((bm_ticks * movie_timescale as u64) / 48_000).max(1) as u32;
                moov_body.extend_from_slice(&build_audio_trak(
                    next_tid,
                    bm_dur_ms,
                    48_000,
                    bm_ticks,
                    bm_stsd,
                    bm_samples,
                    MIX_TRACK_NAME.as_bytes(),
                    true,
                    0,
                ));
                next_tid += 1;
            }
        } else {
            let is_mix = is_mix_track_name(&tr.handler_name);
            let enabled = out_audio_count == 1 || is_mix;
            let alt_group = if is_mix { 0 } else { 1 };
            let trak = build_audio_trak(
                next_tid,
                dur_ms,
                timescale,
                ticks_out,
                encoded.unwrap_or(&tr.stsd_box),
                &samples_out,
                if tr.handler_name.is_empty() {
                    UNNAMED_TRACK_NAME.as_bytes()
                } else {
                    tr.handler_name.as_bytes()
                },
                enabled,
                alt_group,
            );
            moov_body.extend_from_slice(&with_edit_start(trak, dur_ms, lead_ticks));
            next_tid += 1;
        }
    }

    write_box(&mut f, *b"moov", &moov_body).map_err(|e| e.to_string())?;
    f.flush().map_err(|e| e.to_string())?;
    drop(f);

    drop(src_reader);
    probe_mp4_metadata(&tmp_dst).map_err(|e| format!("verify trimmed mp4: {e}"))?;
    let bak_path = std::path::PathBuf::from(format!("{}.bak", dst_path.to_string_lossy()));
    let mut moved_to_bak = false;
    if dst_path.exists() {
        let _ = fs::remove_file(&bak_path);
        fs::rename(dst_path, &bak_path).map_err(|e| format!("rename trimmed mp4: {e}"))?;
        moved_to_bak = true;
    }
    if let Err(e) = fs::rename(&tmp_dst, dst_path) {
        if moved_to_bak {
            let _ = fs::rename(&bak_path, dst_path);
        }
        return Err(format!("rename trimmed mp4: {e}"));
    }
    if moved_to_bak {
        let _ = fs::remove_file(&bak_path);
    }
    tmp_guard.0 = None;
    Ok((probe_mp4_metadata(dst_path)?, kept))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_aac_encoder_never_loses_sound_quietly() {
        use crate::capture::tests::{output_type, FakeEncoder, Step};
        use windows::Win32::Foundation::{E_FAIL, S_OK};
        let fed = |inputs: &[windows::core::HRESULT], steps| unsafe {
            let mft = FakeEncoder::transform(steps, output_type(0, &[]), inputs);
            let mut out = Vec::new();
            let res = feed_aac_encoder(&mft, &MFCreateSample().unwrap(), &mut out);
            res.map(|()| out).map_err(|e| e.code())
        };
        let frame = || vec![Step::Packet(vec![1, 2, 3])];
        assert_eq!(fed(&[S_OK], frame()), Ok(vec![vec![1, 2, 3]]));
        assert_eq!(fed(&[MF_E_NOTACCEPTING, S_OK], frame()), Ok(vec![vec![1, 2, 3]]));
        assert_eq!(fed(&[MF_E_NOTACCEPTING, MF_E_NOTACCEPTING], frame()), Err(MF_E_NOTACCEPTING));
        assert_eq!(fed(&[E_FAIL, S_OK], frame()), Err(E_FAIL));
        assert!(fed(&[S_OK], vec![Step::NewType(output_type(0, &[]), true)]).is_err());

        let minute = 60 * 48_000;
        assert!(!sound_is_cut_short(minute, minute));
        assert!(!sound_is_cut_short(minute - 24_000, minute));
        assert!(sound_is_cut_short(minute - 24_001, minute));
        assert!(sound_is_cut_short(0, minute));
        assert!(sound_is_cut_short(1_024, 23_040));
        assert!(!sound_is_cut_short(21_504, 23_040));
        assert!(!sound_is_cut_short(4_096, 4_800));
        assert!(sound_is_cut_short(1_024, 4_800));
    }

    #[test]
    fn ensure_video_stsd_pasp_injects_only_when_missing() {
        let with_pasp = build_video_stsd(VideoCodec::Av1, 1920, 1080, &[], &[], &[], true);
        assert_eq!(ensure_video_stsd_pasp(&with_pasp), with_pasp);

        // Build an stsd without the trailing 16-byte pasp box.
        let mut without_pasp = with_pasp[..with_pasp.len() - 16].to_vec();
        let stsd_sz = (be_u32(&without_pasp, 0) - 16).to_be_bytes();
        let entry_sz = (be_u32(&without_pasp, 16) - 16).to_be_bytes();
        without_pasp[0..4].copy_from_slice(&stsd_sz);
        without_pasp[16..20].copy_from_slice(&entry_sz);

        let fixed = ensure_video_stsd_pasp(&without_pasp);
        assert_eq!(fixed, with_pasp);
    }

    #[test]
    fn remux_120fps_cfr_timestamps_produce_exact_750_tick_stts() {
        let mut pkts = Vec::with_capacity(120);
        for i in 0..120_i64 {
            let pts = ((i as i128 * 10_000_000) / 120) as i64;
            pkts.push(EncodedPacket {
                track: PacketTrack::Video,
                pts_100ns: pts,
                dts_100ns: pts,
                duration_100ns: 83_333,
                is_idr_keyframe: i == 0,
                data: vec![0, 0, 0, 1, 0x65, 0x88].into(),
            });
        }
        let dir = std::env::temp_dir().join(format!(
            "rewind_remux_120_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("cfr120.mp4");
        mux_packets_to_mp4(&out, &pkts, 1920, 1080, 120, VideoCodec::H264, false, &[])
            .expect("mux_packets_to_mp4");
        let meta = probe_mp4_metadata(&out).expect("probe_mp4_metadata");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(meta.fps, 120);
        assert!((meta.duration_secs - 1.0).abs() < 0.002, "dur={}", meta.duration_secs);
    }

    #[test]
    fn a_rate_that_drops_and_comes_back_keeps_exact_times_and_the_sound_in_step() {
        let (mut at, mut times) = (0_i64, Vec::new());
        for fps in [90, 60, 90] {
            for _ in 0..fps * 2 {
                times.push(at);
                at += 10_000_000 / fps;
            }
        }
        let mut pkts: Vec<_> = (0..times.len())
            .map(|i| EncodedPacket {
                track: PacketTrack::Video,
                pts_100ns: times[i],
                dts_100ns: times[i],
                duration_100ns: times.get(i + 1).map_or(111_111, |next| next - times[i]),
                is_idr_keyframe: i == 0,
                data: vec![0, 0, 0, 1, 0x65, 0x88].into(),
            })
            .collect();
        pkts.extend((0..600).map(|n| EncodedPacket {
            track: PacketTrack::GameAudio,
            pts_100ns: n * 100_000,
            dts_100ns: n * 100_000,
            duration_100ns: 100_000,
            is_idr_keyframe: true,
            data: vec![0; 480 * 4].into(),
        }));
        let dir = std::env::temp_dir().join(format!("rewind_remux_mixed_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("mixed.mp4");
        mux_packets_to_mp4(&out, &pkts, 1920, 1080, 90, VideoCodec::H264, false, &[]).unwrap();
        let (_, _, tracks) = read_and_parse_mp4_moov(&out).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let ticks = |video: bool| {
            let track = tracks.iter().find(|t| t.is_video == video).unwrap();
            (track.timescale as f64, track.samples.iter().map(|s| s.duration_ticks).collect::<Vec<_>>())
        };
        let (scale, video) = ticks(true);
        assert_eq!((scale, video.len()), (90_000.0, times.len()));
        assert!(video[..180].iter().chain(&video[300..]).all(|t| t.abs_diff(1_000) <= 1), "{video:?}");
        assert!(video[180..300].iter().all(|t| t.abs_diff(1_500) <= 1), "{video:?}");
        let secs = |(scale, ticks): (f64, Vec<u32>)| ticks.iter().map(|t| *t as f64).sum::<f64>() / scale;
        let (video, sound) = (secs(ticks(true)), secs(ticks(false)));
        assert!((video - 6.0).abs() < 0.002 && (video - sound).abs() < 0.03, "{video} {sound}");
    }

    fn sample(offset: u64, size: u32, ticks: u32, cts: i32, key: bool) -> MuxedSample {
        MuxedSample { offset, size, duration_ticks: ticks, cts_offset: cts, is_sync: key }
    }

    fn trak(edits: &[(u32, i32)], mdia: Vec<u8>) -> Vec<u8> {
        let mut elst = vec![0, 0, 0, 0];
        elst.extend((edits.len() as u32).to_be_bytes());
        for (span, start) in edits {
            elst.extend(span.to_be_bytes());
            elst.extend(start.to_be_bytes());
            elst.extend(65_536_u32.to_be_bytes());
        }
        let edts = box_bytes(*b"edts", &box_bytes(*b"elst", &elst));
        let mut body = if edits.is_empty() { Vec::new() } else { edts };
        body.extend(mdia);
        box_bytes(*b"trak", &body)
    }

    fn mdia(kind: [u8; 4], name: &[u8], scale: u32, stsd: &[u8], samples: &[MuxedSample]) -> Vec<u8> {
        let mut body = build_mdhd(scale, 0);
        body.extend(build_hdlr(kind, name));
        body.extend(box_bytes(*b"minf", &build_stbl(stsd, samples, true)));
        box_bytes(*b"mdia", &body)
    }

    #[test]
    fn packets_of_an_mp4_carry_their_real_times() {
        let mut hvcc = build_hvcc_box(&[vec![0x40, 1]], &[vec![0x42, 1]], &[vec![0x44, 1]])[8..].to_vec();
        hvcc[22] += 1;
        hvcc.extend([0xA2, 0, 1, 0, 2, 0x44, 2]);
        let mut entry = vec![0_u8; 78];
        entry[24..28].copy_from_slice(&[0x05, 0, 0x02, 0xD0]);
        entry.extend(box_bytes(*b"hvcC", &hvcc));
        let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd.extend(box_bytes(*b"hvc1", &entry));
        let video = [
            sample(100, 10, 1, 0, true),
            sample(110, 20, 1500, 3000, false),
            sample(130, 30, 1500, 0, false),
            sample(160, 40, 1500, 1500, true),
        ];
        let sound = [sample(200, 5, 1024, 0, true), sample(205, 6, 1024, 0, true)];
        let mut moov = box_bytes(*b"mvhd", &{
            let mut b = vec![0_u8; 100];
            b[12..16].copy_from_slice(&1000_u32.to_be_bytes());
            b
        });
        moov.extend(trak(&[(5000, 3000)], mdia(*b"vide", b"v", 90_000, &box_bytes(*b"stsd", &stsd), &video)));
        moov.extend(trak(&[(250, -1), (5000, 1024)], mdia(*b"soun", b"Mic", 48_000, &build_aac_stsd(&[0x11, 0x90]), &sound)));
        let tracks = mp4_tracks_from_moov(&moov, 205).unwrap();
        let v = &tracks[0];
        assert_eq!((v.is_video, &v.fourcc, v.width, v.height, v.nal_len), (true, b"hvc1", 1280, 720, 4));
        assert_eq!(v.config, [&[0, 0, 0, 1, 0x40, 1][..], &[0, 0, 0, 1, 0x42, 1], &[0, 0, 0, 1, 0x44, 1], &[0, 0, 0, 1, 0x44, 2]].concat());
        assert_eq!(v.packets.iter().map(|p| p.pts).collect::<Vec<_>>(), [0, 333_444, 166_778, 500_111]);
        assert_eq!(v.packets.iter().map(|p| p.hidden()).collect::<Vec<_>>(), [true, false, false, false]);
        assert_eq!(v.packets.iter().map(|p| (p.offset, p.size, p.is_key)).collect::<Vec<_>>(), [(100, 10, true), (110, 20, false), (130, 30, false), (160, 40, true)]);
        assert!((v.edit_start - 3000.0 / 90_000.0).abs() < 1e-9);
        let a = &tracks[1];
        assert_eq!((a.is_video, &a.config[..]), (false, &[0x11, 0x90][..]));
        assert!((a.edit_start - (1024.0 / 48_000.0 - 0.25)).abs() < 1e-9);
        assert_eq!(a.packets[1].pts, 213_333);
        assert_eq!(a.packets.iter().map(|p| (p.offset, p.size)).collect::<Vec<_>>(), [(200, 5), (205, 1)]);
    }

    #[test]
    fn a_damaged_mp4_header_never_panics() {
        let mut moov = trak(&[(9, 9)], mdia(*b"soun", b"Mic", 48_000, &build_aac_stsd(&[0x11, 0x90]), &[sample(1, 2, 3, 4, true)]));
        moov.extend(trak(&[], mdia(*b"vide", b"v", 1, &box_bytes(*b"stsd", &{
            let mut entry = vec![0_u8; 78];
            entry.extend(build_hvcc_box(&[vec![0x40, 1]], &[vec![0x42, 1]], &[vec![0x44, 1]]));
            let mut b = vec![0, 0, 0, 0, 0, 0, 0, 1];
            b.extend(box_bytes(*b"hvc1", &entry));
            b
        }), &[sample(1, 2, 3, 4, true)])));
        for at in 0..moov.len() {
            let mut bad = moov.clone();
            for v in [0, 1, 0x7F, 0xFF] {
                bad[at] = v;
                let _ = mp4_tracks_from_moov(&bad, 9);
            }
            let _ = mp4_tracks_from_moov(&moov[..at], 9);
        }
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    const H264_720: &str = "6764001facd9405005bb0110000003001000000303c0f1831960";
    const H264_1080: &str = "67640028acd940780227e5c044000003000400000300f03c60c658";
    const HEVC_720: &str =
        "42010101600000030090000003000003005da00280802d165959a4932bc05a020000030002000003003c10";
    const HEVC_1080: &str =
        "420101016000000300900000030000030078a003c08010e596566924caf0168080000003008000000f04";
    const HEVC_1440: &str =
        "420101016000000300900000030000030096a001402005a165959a4932bc05a020000003002000000303c1";

    fn video(pts: i64, sps: Option<&str>) -> EncodedPacket {
        let mut data = Vec::new();
        if let Some(sps) = sps {
            data.extend_from_slice(&[0, 0, 0, 1]);
            data.extend_from_slice(&unhex(sps));
        }
        data.extend_from_slice(&[0, 0, 0, 1, 0x02, 0x01, 0x55]);
        EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: 1_000_000,
            is_idr_keyframe: sps.is_some(),
            data: data.into(),
        }
    }

    fn audio(pts: i64, frames: usize, fill: u8) -> EncodedPacket {
        EncodedPacket {
            track: PacketTrack::GameAudio,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: frames as i64 * 10_000_000 / 48_000,
            is_idr_keyframe: false,
            data: vec![fill; frames * 4].into(),
        }
    }

    #[test]
    fn picture_size_is_read_from_the_video_itself() {
        for (sps, codec, dims) in [
            (H264_720, VideoCodec::H264, (1280, 720)),
            (H264_1080, VideoCodec::H264, (1920, 1080)),
            (HEVC_720, VideoCodec::Hevc, (1280, 720)),
            (HEVC_1080, VideoCodec::Hevc, (1920, 1080)),
            (HEVC_1440, VideoCodec::Hevc, (2560, 1440)),
        ] {
            let packets = [video(0, Some(sps))];
            assert_eq!(stream_dimensions(&packets, codec), Some(dims));
            assert_eq!(detect_video_codec(&packets), Some(codec));
        }
        for cut in 0..unhex(HEVC_1080).len() {
            let _ = sps_dimensions(&unhex(HEVC_1080)[..cut], VideoCodec::Hevc);
            let _ = sps_dimensions(&unhex(H264_1080)[..cut.min(27)], VideoCodec::H264);
        }
    }

    #[test]
    fn a_picture_size_change_starts_a_new_part() {
        let mut packets = Vec::new();
        for i in 0..40_i64 {
            let sps = match i {
                0 | 10 => Some(HEVC_720),
                20 | 30 => Some(HEVC_1080),
                _ => None,
            };
            packets.push(video(i * 1_000_000, sps));
            packets.push(audio(i * 1_000_000 + 500_000, 4800, 1));
        }
        let parts = split_on_format_change(&packets, VideoCodec::Hevc);
        assert_eq!(parts.len(), 2);
        for (part, dims, first_video) in [
            (&parts[0], (1280, 720), 0),
            (&parts[1], (1920, 1080), 20_000_000),
        ] {
            assert_eq!(stream_dimensions(part, VideoCodec::Hevc), Some(dims));
            let vids: Vec<_> = part
                .iter()
                .filter(|p| p.track == PacketTrack::Video)
                .collect();
            assert_eq!(vids.len(), 20);
            assert_eq!(vids[0].pts_100ns, first_video);
            assert!(vids[0].is_idr_keyframe);
        }
        assert_eq!(parts[1].iter().filter(|p| p.track == PacketTrack::GameAudio).count(), 21);

        assert!(split_on_format_change(&packets[..40], VideoCodec::Hevc).is_empty());
    }

    fn place_whole_track(pkts: &[EncodedPacket], v_start: i64, total_frames: usize) -> Vec<u8> {
        let mut buf = vec![0_u8; total_frames * 4];
        let mut cursor: Option<usize> = None;
        for p in pkts {
            let raw = p.data.len() / 4;
            let skip = ((v_start - p.pts_100ns).max(0) as i128 * 48_000 / 10_000_000) as usize;
            if p.pts_100ns + p.duration_100ns <= v_start || skip >= raw {
                continue;
            }
            let target = ((p.pts_100ns - v_start).max(0) as i128 * 48_000 / 10_000_000) as usize;
            let at = cursor
                .filter(|&c| (target as isize - c as isize).abs() <= 48)
                .unwrap_or(target);
            if at >= total_frames {
                break;
            }
            let n = (raw - skip).min(total_frames - at);
            buf[at * 4..(at + n) * 4].copy_from_slice(&p.data[skip * 4..(skip + n) * 4]);
            cursor = Some(at + n);
        }
        buf
    }

    #[test]
    fn audio_read_in_pieces_matches_the_whole_track() {
        let v_start = 5_000_000;
        let total_frames = 40_000;
        let mut pkts = Vec::new();
        let mut pts = v_start - 350_000;
        for i in 0..70_i64 {
            pkts.push(audio(pts, 480 + (i as usize % 5) * 7, i as u8 + 1));
            pts += match i % 11 {
                3 => 900_000,
                7 => 40_000,
                _ => 101_000,
            };
        }
        let whole = place_whole_track(&pkts, v_start, total_frames);
        let track = TrackTimeline::new(&pkts, PacketTrack::GameAudio, v_start, total_frames);
        assert_eq!(track.byte_len(), whole.len());
        for piece in [4_usize, 1000, 4096, whole.len()] {
            let mut got = vec![0xAA_u8; whole.len()];
            for (i, out) in got.chunks_mut(piece).enumerate() {
                track.read_at(i * piece, out);
            }
            assert!(got == whole, "piece size {piece}");
        }
    }

    #[test]
    fn mixing_in_pieces_keeps_the_sum_and_avoids_clipping() {
        let tone = |track, level: i16| EncodedPacket {
            track,
            data: level.to_le_bytes().repeat(9600).into(),
            ..audio(0, 4800, 0)
        };
        let silent: [EncodedPacket; 0] = [];
        let none = TrackTimeline::new(&silent, PacketTrack::MusicAudio, 0, 6000);
        for (a, b, want) in [(1000_i16, -300_i16, 700_i16), (30_000, 20_000, i16::MAX)] {
            let pkts = [tone(PacketTrack::GameAudio, a), tone(PacketTrack::MicAudio, b)];
            let game = TrackTimeline::new(&pkts, PacketTrack::GameAudio, 0, 6000);
            let mic = TrackTimeline::new(&pkts, PacketTrack::MicAudio, 0, 6000);
            let mix = TimelineMix::new(&[&game, &none, &none, &mic]);
            let mut out = vec![0_u8; mix.byte_len()];
            mix.read_at(0, &mut out);
            assert_eq!(out.len(), 24_000);
            assert_eq!(out[..2], want.to_le_bytes());
            assert_eq!(out[19_198..19_200], want.to_le_bytes());
            assert_eq!(out[19_200..], [0; 4800]);
        }
    }

    struct TrimDir(std::path::PathBuf);
    impl TrimDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rewind_lib_test_{name}_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TrimDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn numbered_clip(path: &Path) {
        let mut packets = Vec::new();
        for i in 0..240_i64 {
            let mut p = video(i * 10_000_000 / 60, (i % 120 == 0).then_some(HEVC_720));
            p.duration_100ns = 166_667;
            let mut data = p.data.to_vec();
            data.extend([0x77, i as u8 + 1, 0x77]);
            p.data = data.into();
            packets.push(p);
        }
        for i in 0..400_i64 {
            let mut p = audio(i * 100_000, 480, 0);
            let tone = (0..480_i64).flat_map(|n| {
                let v = (((i * 480 + n) as f64 / (20.0 + i as f64 / 10.0)).sin() * 9000.0) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            });
            p.data = tone.collect::<Vec<u8>>().into();
            packets.push(p);
        }
        mux_packets_to_mp4(path, &packets, 1280, 720, 60, VideoCodec::Hevc, false, &[]).unwrap();
    }

    fn packet_bytes(path: &Path, video: bool) -> (Mp4Track, Vec<Vec<u8>>) {
        let bytes = std::fs::read(path).unwrap();
        let track = read_mp4_tracks(path).unwrap().into_iter().find(|t| t.is_video == video).unwrap();
        let data = track
            .packets
            .iter()
            .map(|p| bytes[p.offset as usize..(p.offset + p.size as u64) as usize].to_vec())
            .collect();
        (track, data)
    }

    fn shown_pictures(path: &Path) -> Vec<usize> {
        let (track, data) = packet_bytes(path, true);
        let shown = track.packets.iter().zip(&data).filter(|(p, _)| !p.hidden());
        shown.map(|(_, d)| d[d.len() - 2] as usize - 1).collect()
    }

    fn sound_lead_ticks(source: &Path, edited: &Path) -> i64 {
        let (track, data) = packet_bytes(edited, false);
        let (_, all) = packet_bytes(source, false);
        let at = all.iter().position(|d| *d == data[3]).unwrap() as i64 - 3;
        at * 1024 + (track.edit_start * 48_000.0).round() as i64
    }

    fn trim(src: &Path, dst: &Path, start: f32, end: f32, cuts: &[(f32, f32)]) -> (Mp4Metadata, Vec<(f32, f32)>) {
        let spec = ClipEditSpec { start_secs: start, end_secs: end, cut_ranges: cuts, speed: 1.0, ..Default::default() };
        edit_mp4_lossless_parts(src, dst, &spec).unwrap()
    }

    #[test]
    fn small_frames_of_an_imported_mkv_stay_whole() {
        let dir = TrimDir::new("mkv_small_frames");
        let (src, out) = (dir.0.join("a.mkv"), dir.0.join("b.mp4"));
        let sps = vec![0x67, 0x42, 0x00, 0x1E, 0x9A, 0x74, 0x05, 0x01, 0xE8, 0x80];
        let mut entry = Vec::new();
        ebml_uint(&mut entry, 0xD7, 1);
        ebml_uint(&mut entry, 0x83, 1);
        ebml_str(&mut entry, 0x86, b"V_MPEG4/ISO/AVC");
        ebml_bin(&mut entry, 0x63A2, &build_avcc_box(&[sps], &[vec![0x68, 0xCE, 0x3C, 0x80]])[8..]);
        let mut size = Vec::new();
        ebml_uint(&mut size, 0xB0, 640);
        ebml_uint(&mut size, 0xBA, 360);
        ebml_master(&mut entry, 0xE0, &size);
        let (mut tracks, mut cluster, mut seg, mut file) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        ebml_master(&mut tracks, 0xAE, &entry);
        ebml_uint(&mut cluster, 0xE7, 0);
        let frames: Vec<Vec<u8>> = [600_u32, 293, 511, 40]
            .iter()
            .enumerate()
            .map(|(i, &len)| {
                let mut data = len.to_be_bytes().to_vec();
                data.push(if i == 0 { 0x65 } else { 0x41 });
                data.resize(len as usize + 4, 0x55);
                data
            })
            .collect();
        for (i, data) in frames.iter().enumerate() {
            let head = [0x81, 0, i as u8 * 16, if i == 0 { 0x80 } else { 0 }];
            ebml_bin(&mut cluster, 0xA3, &[&head[..], data].concat());
        }
        ebml_master(&mut seg, 0x1654AE6B, &tracks);
        ebml_master(&mut seg, 0x1F43B675, &cluster);
        ebml_master(&mut file, 0x18538067, &seg);
        std::fs::write(&src, file).unwrap();
        remux_mkv_to_mp4(&src, &out).unwrap();
        assert!(packet_bytes(&out, true).1 == frames, "a frame lost bytes");
    }

    #[test]
    fn a_trim_starts_at_the_handle_and_not_at_the_key_frame() {
        let dir = TrimDir::new("trim_start");
        let (src, out) = (dir.0.join("a.mp4"), dir.0.join("b.mp4"));
        numbered_clip(&src);
        let (meta, kept) = trim(&src, &out, 1.5, 3.0, &[]);
        assert_eq!(shown_pictures(&out), (90..180).collect::<Vec<_>>());
        assert!((kept[0].0 - 1.5).abs() < 0.001 && (kept[0].1 - 3.0).abs() < 0.001, "{kept:?}");
        assert!((meta.duration_secs - 1.5).abs() < 0.005, "{}", meta.duration_secs);
        assert_eq!(meta.fps, 60);
        let (track, _) = packet_bytes(&out, true);
        assert!(track.packets[0].is_key && track.packets[0].hidden());
        assert!((track.edit_start - 90.0 / 90_000.0).abs() < 1e-9, "{}", track.edit_start);
        assert!((sound_lead_ticks(&src, &out) - 72_000).abs() <= 2);
    }

    #[test]
    fn a_trim_from_the_start_needs_no_edit_list() {
        let dir = TrimDir::new("trim_zero");
        let (src, out) = (dir.0.join("a.mp4"), dir.0.join("b.mp4"));
        numbered_clip(&src);
        trim(&src, &out, 0.0, 2.5, &[]);
        assert_eq!(shown_pictures(&out), (0..150).collect::<Vec<_>>());
        assert!(!std::fs::read(&out).unwrap().windows(4).any(|w| w == b"elst"));
    }

    #[test]
    fn every_part_of_a_cut_clip_starts_exactly() {
        let dir = TrimDir::new("trim_cuts");
        let (src, out) = (dir.0.join("a.mp4"), dir.0.join("b.mp4"));
        numbered_clip(&src);
        let (meta, kept) = trim(&src, &out, 0.5, 3.7, &[(1.2, 1.7), (2.1, 3.0)]);
        let want: Vec<usize> = (30..72).chain(102..126).chain(180..222).collect();
        assert_eq!(shown_pictures(&out), want);
        assert_eq!(kept.len(), 3);
        assert!((meta.duration_secs - 1.8).abs() < 0.01, "{}", meta.duration_secs);
        let (sound, data) = packet_bytes(&out, false);
        let (_, all) = packet_bytes(&src, false);
        for (p, d) in sound.packets.iter().zip(&data) {
            let heard = p.pts as f64 / 1e7 - sound.edit_start;
            let from = all.iter().position(|a| a == d).unwrap() as f64 * 1024.0 / 48_000.0;
            let mut left = heard.max(0.0);
            let part = kept.iter().find(|k| {
                let inside = left < (k.1 - k.0) as f64;
                left -= if inside { 0.0 } else { (k.1 - k.0) as f64 };
                inside
            });
            let Some(part) = part.filter(|_| heard >= 0.0) else {
                continue;
            };
            let late = part.0 as f64 + left - from;
            assert!((-0.022..0.022).contains(&late) || left < 0.022, "{heard}: {late}");
        }
    }

    #[test]
    fn a_trimmed_clip_can_be_trimmed_again_exactly() {
        let dir = TrimDir::new("trim_again");
        let (src, one, two) = (dir.0.join("a.mp4"), dir.0.join("b.mp4"), dir.0.join("c.mp4"));
        numbered_clip(&src);
        trim(&src, &one, 1.5, 3.5, &[]);
        trim(&one, &two, 0.0, 1.0, &[]);
        assert_eq!(shown_pictures(&two)[0], 90);
        assert!((sound_lead_ticks(&src, &two) - 72_000).abs() <= 60);
        trim(&one, &two, 0.25 + 0.001, 1.0, &[]);
        assert_eq!(shown_pictures(&two)[0], 105);
        assert!((sound_lead_ticks(&src, &two) - 84_000).abs() <= 60);
    }

    #[test]
    fn a_faster_or_silent_trim_starts_exactly_too() {
        let dir = TrimDir::new("trim_speed");
        let (src, out) = (dir.0.join("a.mp4"), dir.0.join("b.mp4"));
        numbered_clip(&src);
        let spec = ClipEditSpec { start_secs: 1.5, end_secs: 3.5, speed: 2.0, ..Default::default() };
        let (meta, _) = edit_mp4_lossless_parts(&src, &out, &spec).unwrap();
        assert_eq!(shown_pictures(&out), (90..210).collect::<Vec<_>>());
        assert!((meta.duration_secs - 1.0).abs() < 0.005, "{}", meta.duration_secs);
        let (track, _) = packet_bytes(&out, true);
        assert!((track.edit_start - 90.0 / 180_000.0).abs() < 1e-9);
        let (sound, _) = packet_bytes(&out, false);
        assert_eq!(sound.edit_start, 0.0);
        let muted = ClipEditSpec { start_secs: 1.5, end_secs: 3.5, speed: 1.0, muted_audio_tracks: &[0], ..Default::default() };
        edit_mp4_lossless_parts(&src, &out, &muted).unwrap();
        assert_eq!(shown_pictures(&out)[0], 90);
        assert_eq!(read_mp4_tracks(&out).unwrap().iter().filter(|t| !t.is_video).count(), 0);
    }

    #[test]
    fn custom_track_labels_are_never_empty_or_mistaken_for_the_mix() {
        let names = ["  Browser\0\n ", "", "rewind MIX", "Rewind audio"].map(str::to_owned);
        let labels: Vec<String> = (0..5).map(|slot| custom_track_label(&names, slot)).collect();
        assert_eq!(labels, ["Browser", "Custom Track 2", "Custom Track 3", "Custom Track 4", "Custom Track 5"]);
        assert_eq!(custom_track_label(&["master mix".to_owned()], 0), "Custom Track 1");
        assert_eq!(BUILT_IN_STEMS[MIC_STEM].0, PacketTrack::MicAudio);
    }

    pub(crate) const STEM_HZ: [f64; 8] = [300.0, 500.0, 800.0, 1_100.0, 1_700.0, 2_300.0, 3_100.0, 4_300.0];
    pub(crate) const STEM_NAMES: [&str; 8] =
        ["Game Audio", "Voice", "Music", "Microphone", "Browser", "\u{dc}bung \u{1f3b5}", "Custom Track 3", "Custom Track 4"];
    pub(crate) const STEM_LEVEL: f64 = 3_000.0;

    pub(crate) fn all_stems_clip(path: &Path, container: ContainerFormat, separate: bool) {
        let mut packets: Vec<EncodedPacket> = (0..8).map(|i| video(i * 5_000_000, None)).collect();
        for (i, p) in packets.iter_mut().enumerate() {
            p.duration_100ns = 5_000_000;
            p.is_idr_keyframe = true;
            p.data = [
                &[0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, 0x9A, 0x74, 0x05, 0x01, 0xE8, 0x80][..],
                &[0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80, 0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21, 0xA0 + i as u8],
            ]
            .concat()
            .into();
        }
        let tracks = BUILT_IN_STEMS.map(|s| s.0).into_iter().chain((0..4).map(PacketTrack::CustomAudio));
        for (track, hz) in tracks.zip(STEM_HZ) {
            let second: Vec<u8> = (0..48_000)
                .flat_map(|i| {
                    let v = ((i as f64 / 48_000.0 * hz * std::f64::consts::TAU).sin() * STEM_LEVEL) as i16;
                    [v.to_le_bytes(); 2].concat()
                })
                .collect();
            for sec in 0..4 {
                packets.push(EncodedPacket {
                    track,
                    pts_100ns: sec * 10_000_000,
                    dts_100ns: sec * 10_000_000,
                    duration_100ns: 10_000_000,
                    is_idr_keyframe: false,
                    data: second.clone().into(),
                });
            }
        }
        let names = ["Browser", " \u{dc}bung\0 \u{1f3b5} ", "Rewind Mix"].map(str::to_owned);
        mux_packets_to_file(path, &packets, 640, 360, 2, VideoCodec::H264, container, separate, &names).unwrap();
    }

    pub(crate) fn stem_levels(pcm: &[u8], from_frame: usize) -> [f64; 8] {
        let part = &pcm[from_frame * 4..][..48_000 * 4];
        STEM_HZ.map(|hz| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, f) in part.as_chunks::<4>().0.iter().enumerate() {
                let v = i16::from_le_bytes([f[0], f[1]]) as f64;
                let (sin, cos) = (i as f64 / 48_000.0 * hz * std::f64::consts::TAU).sin_cos();
                re += v * cos;
                im += v * sin;
            }
            re.hypot(im) / 24_000.0 / STEM_LEVEL
        })
    }

    pub(crate) fn assert_levels(pcm: &[u8], from_frame: usize, wanted: [f64; 8], what: &str) {
        let got = stem_levels(pcm, from_frame);
        let near = got.iter().zip(wanted).all(|(got, wanted)| (got - wanted).abs() < 0.08);
        assert!(near, "{what}: {got:.2?} instead of {wanted:?}");
    }

    #[test]
    fn custom_tracks_are_in_the_mix_of_every_container() {
        let dir = std::env::temp_dir().join(format!("rewind_custom_mix_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let single = dir.join("single.mp4");
        all_stems_clip(&single, ContainerFormat::Mp4, false);
        let mkv = dir.join("clip.mkv");
        all_stems_clip(&mkv, ContainerFormat::Mkv, false);
        let from_mkv = dir.join("from_mkv.mp4");
        remux_mkv_to_mp4(&mkv, &from_mkv).unwrap();
        for path in [&single, &from_mkv] {
            assert_eq!(probe_mp4_audio_track_names(path), [MIX_TRACK_NAME]);
            let sound = crate::player::decode_audio_tracks_for_export(path, 4.0);
            assert_eq!(sound.len(), 1);
            assert_levels(&sound[0].1, 48_000, [1.0; 8], &path.display().to_string());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
