use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use crate::ring_buffer::{EncodedPacket, PacketTrack};

const SPOOL_CHANNEL_CAPACITY: usize = 1024;
const MAX_SPOOL_PACKET_BYTES: usize = 64 * 1024 * 1024;
const PRE_IDR_AUDIO_CAP: usize = 256;
const SPOOL_FLUSH_INTERVAL: u64 = 128;

pub struct RecordingSpooler {
    spool_path: PathBuf,
    tx: Option<SyncSender<EncodedPacket>>,
    writer_handle: Option<JoinHandle<Result<u64, String>>>,
    dropped_packets: Arc<AtomicU64>,
    finished: bool,
}

impl RecordingSpooler {
    pub fn start(spool_path: PathBuf) -> Result<Self, String> {
        if let Some(parent) = spool_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
        }
        let file =
            File::create(&spool_path).map_err(|e| format!("create spool file failed: {e}"))?;
        let (tx, rx) = mpsc::sync_channel::<EncodedPacket>(SPOOL_CHANNEL_CAPACITY);
        let dropped_packets = Arc::new(AtomicU64::new(0));
        let writer_handle = thread::spawn(move || -> Result<u64, String> {
            let mut w = BufWriter::with_capacity(256 * 1024, file);
            let mut seen_idr = false;
            let mut pre_idr_audio: VecDeque<EncodedPacket> = VecDeque::with_capacity(PRE_IDR_AUDIO_CAP);
            let mut count = 0_u64;
            while let Ok(pkt) = rx.recv() {
                if !seen_idr {
                    if pkt.track == PacketTrack::Video && pkt.is_idr_keyframe {
                        seen_idr = true;
                        let idr_pts = pkt.pts_100ns;
                        for ap in pre_idr_audio.drain(..) {
                            if ap.pts_100ns.saturating_add(ap.duration_100ns) > idr_pts {
                                write_packet(&mut w, &ap)?;
                                count += 1;
                            }
                        }
                    } else {
                        if pkt.track != PacketTrack::Video {
                            if pre_idr_audio.len() >= PRE_IDR_AUDIO_CAP {
                                pre_idr_audio.pop_front();
                            }
                            pre_idr_audio.push_back(pkt);
                        }
                        continue;
                    }
                }
                write_packet(&mut w, &pkt)?;
                count += 1;
                if count.is_multiple_of(SPOOL_FLUSH_INTERVAL) {
                    let _ = w.flush();
                }
            }
            w.flush().map_err(|e| format!("flush spool failed: {e}"))?;
            Ok(count)
        });

        Ok(Self {
            spool_path,
            tx: Some(tx),
            writer_handle: Some(writer_handle),
            dropped_packets,
            finished: false,
        })
    }

    pub fn dropped_packets(&self) -> u64 {
        self.dropped_packets.load(Ordering::Relaxed)
    }

    pub fn push(&self, pkt: EncodedPacket) {
        if let Some(tx) = &self.tx {
            if let Err(TrySendError::Full(_)) = tx.try_send(pkt) {
                let prev = self.dropped_packets.fetch_add(1, Ordering::Relaxed);
                if prev == 0 || prev.is_multiple_of(60) {
                    crate::log::warn(
                        "recorder",
                        &format!("recording spool full; dropped {} packet(s)", prev + 1),
                    );
                }
            }
        }
    }

    pub fn finish(mut self) -> Result<(PathBuf, Vec<EncodedPacket>), String> {
        self.finished = true;
        drop(self.tx.take());
        let dropped = self.dropped_packets.load(Ordering::Relaxed);
        if dropped > 0 {
            crate::log::warn(
                "recorder",
                &format!("recording spool dropped {dropped} packet(s) under disk backpressure"),
            );
        }
        let mut writer_err: Option<String> = None;
        if let Some(h) = self.writer_handle.take() {
            match h.join() {
                Ok(Ok(0)) => {
                    let _ = fs::remove_file(&self.spool_path);
                    return Err("No video keyframes captured during recording".to_owned());
                }
                Ok(Ok(_)) => {}
                Ok(Err(e)) => {
                    crate::log::warn("recorder", &format!("spool writer error (recovering): {e}"));
                    writer_err = Some(e);
                }
                Err(_) => {
                    crate::log::error("recorder", "spool writer thread panicked (recovering)");
                    writer_err = Some("Recording writer thread panicked".to_owned());
                }
            }
        }
        let packets = read_spool_packets(&self.spool_path);
        match packets {
            Ok(pkts) if pkts.iter().any(|p| p.track == PacketTrack::Video) => {
                let _ = fs::remove_file(&self.spool_path);
                Ok((self.spool_path.clone(), pkts))
            }
            Ok(_) => {
                let _ = fs::remove_file(&self.spool_path);
                Err(writer_err.unwrap_or_else(|| "No video packets captured during recording".to_owned()))
            }
            Err(e) => {
                let _ = fs::remove_file(&self.spool_path);
                Err(writer_err.unwrap_or(e))
            }
        }
    }
}

impl Drop for RecordingSpooler {
    fn drop(&mut self) {
        if !self.finished {
            drop(self.tx.take());
            if let Some(h) = self.writer_handle.take() {
                let _ = h.join();
            }
            let _ = fs::remove_file(&self.spool_path);
        }
    }
}

fn write_packet(w: &mut BufWriter<File>, pkt: &EncodedPacket) -> Result<(), String> {
    let track_byte: u8 = match pkt.track {
        PacketTrack::Video => 0,
        PacketTrack::GameAudio => 1,
        PacketTrack::MicAudio => 2,
        PacketTrack::VoiceAudio => 3,
        PacketTrack::MusicAudio => 4,
    };
    let len_u32 = u32::try_from(pkt.data.len()).map_err(|_| "Packet too large".to_owned())?;
    let mut hdr = [0_u8; 30];
    hdr[0] = track_byte;
    hdr[1..9].copy_from_slice(&pkt.pts_100ns.to_le_bytes());
    hdr[9..17].copy_from_slice(&pkt.dts_100ns.to_le_bytes());
    hdr[17..25].copy_from_slice(&pkt.duration_100ns.to_le_bytes());
    hdr[25] = u8::from(pkt.is_idr_keyframe);
    hdr[26..30].copy_from_slice(&len_u32.to_le_bytes());
    w.write_all(&hdr)
        .and_then(|_| w.write_all(&pkt.data))
        .map_err(|e| format!("write spool packet failed: {e}"))
}

pub fn read_spool_packets(path: &Path) -> Result<Vec<EncodedPacket>, String> {
    let file = File::open(path).map_err(|e| format!("open spool failed: {e}"))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("stat spool failed: {e}"))?
        .len();
    let mut r = BufReader::with_capacity(256 * 1024, file);
    let mut out = Vec::new();
    let mut hdr = [0_u8; 30];
    let mut pos = 0_u64;
    loop {
        match r.read_exact(&mut hdr) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("read spool header failed: {e}")),
        }
        pos += 30;
        let track = match hdr[0] {
            0 => PacketTrack::Video,
            1 => PacketTrack::GameAudio,
            2 => PacketTrack::MicAudio,
            3 => PacketTrack::VoiceAudio,
            4 => PacketTrack::MusicAudio,
            _ => {
                crate::log::warn(
                    "recorder",
                    &format!(
                        "spool packet at offset {pos} has unknown track byte {}; keeping {} packet(s)",
                        hdr[0],
                        out.len()
                    ),
                );
                break;
            }
        };
        let pts_100ns = i64::from_le_bytes([
            hdr[1], hdr[2], hdr[3], hdr[4], hdr[5], hdr[6], hdr[7], hdr[8],
        ]);
        let dts_100ns = i64::from_le_bytes([
            hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15], hdr[16],
        ]);
        let duration_100ns = i64::from_le_bytes([
            hdr[17], hdr[18], hdr[19], hdr[20], hdr[21], hdr[22], hdr[23], hdr[24],
        ]);
        let is_idr_keyframe = hdr[25] != 0;
        let len_u64 = u32::from_le_bytes([hdr[26], hdr[27], hdr[28], hdr[29]]) as u64;
        let len = usize::try_from(len_u64)
            .map_err(|_| format!("invalid spool packet length {len_u64} at offset {pos}"))?;
        if len > MAX_SPOOL_PACKET_BYTES {
            crate::log::warn(
                "recorder",
                &format!(
                    "spool packet length {len_u64} at offset {pos} is invalid; keeping {} packet(s)",
                    out.len()
                ),
            );
            break;
        }
        if pos.saturating_add(len_u64) > file_len {
            crate::log::warn(
                "recorder",
                &format!(
                    "spool tail is truncated at offset {pos}; keeping {} packet(s)",
                    out.len()
                ),
            );
            break;
        }
        let mut data = vec![0_u8; len];
        match r.read_exact(&mut data) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                crate::log::warn(
                    "recorder",
                    &format!(
                        "spool payload truncated at offset {pos}; keeping {} packet(s)",
                        out.len()
                    ),
                );
                break;
            }
            Err(e) => return Err(format!("read spool payload failed: {e}")),
        }
        pos += len_u64;
        out.push(EncodedPacket {
            track,
            pts_100ns,
            dts_100ns,
            duration_100ns,
            is_idr_keyframe,
            data: data.into(),
        });
    }
    Ok(out)
}
