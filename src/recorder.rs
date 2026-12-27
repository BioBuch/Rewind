use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use crate::config::MAX_CUSTOM_AUDIO_TRACKS;
use crate::ring_buffer::{EncodedPacket, PacketData, PacketTrack};
use crate::win_ffi::MappedFile;

const SPOOL_CHANNEL_CAPACITY: usize = 1024;
const SPOOL_HEADER_BYTES: usize = 30;
const MAX_SPOOL_PACKET_BYTES: usize = 64 * 1024 * 1024;
const PRE_IDR_AUDIO_CAP: usize = 512;
const FIRST_CUSTOM_TRACK_BYTE: u8 = 5;
const LAST_CUSTOM_TRACK_BYTE: u8 = FIRST_CUSTOM_TRACK_BYTE + MAX_CUSTOM_AUDIO_TRACKS as u8 - 1;
const SPOOL_FLUSH_INTERVAL: u64 = 128;

pub struct RecordingSpooler {
    spool_path: PathBuf,
    tx: Option<SyncSender<EncodedPacket>>,
    writer_handle: Option<JoinHandle<Result<u64, String>>>,
    dropped_packets: Arc<AtomicU64>,
    written_bytes: Arc<AtomicU64>,
    failed: Arc<AtomicBool>,
    finished: bool,
}

pub struct FinishedRecording {
    pub path: PathBuf,
    pub packets: Vec<EncodedPacket>,
    pub cut_short: Option<String>,
}

impl RecordingSpooler {
    pub fn start(spool_path: PathBuf) -> Result<Self, String> {
        if let Some(parent) = spool_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
        }
        let file =
            File::create(&spool_path).map_err(|e| format!("create spool file failed: {e}"))?;
        Ok(Self::with_writer(spool_path, file))
    }

    fn with_writer(spool_path: PathBuf, file: impl Write + Send + 'static) -> Self {
        let (tx, rx) = mpsc::sync_channel::<EncodedPacket>(SPOOL_CHANNEL_CAPACITY);
        let dropped_packets = Arc::new(AtomicU64::new(0));
        let written_bytes = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let written = written_bytes.clone();
        let failure = FailureFlag(failed.clone());
        let writer_handle = thread::spawn(move || -> Result<u64, String> {
            let failure = failure;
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
                written.fetch_add((SPOOL_HEADER_BYTES + pkt.data.len()) as u64, Ordering::Relaxed);
                if count.is_multiple_of(SPOOL_FLUSH_INTERVAL) {
                    w.flush().map_err(|e| format!("write spool packet failed: {e}"))?;
                }
            }
            w.flush().map_err(|e| format!("flush spool failed: {e}"))?;
            std::mem::forget(failure);
            Ok(count)
        });

        Self {
            spool_path,
            tx: Some(tx),
            writer_handle: Some(writer_handle),
            dropped_packets,
            written_bytes,
            failed,
            finished: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.spool_path
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub fn written_bytes(&self) -> u64 {
        self.written_bytes.load(Ordering::Relaxed)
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

    pub fn finish(mut self) -> Result<FinishedRecording, String> {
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
                Ok(FinishedRecording {
                    path: self.spool_path.clone(),
                    packets: pkts,
                    cut_short: writer_err,
                })
            }
            Ok(_) => {
                let _ = fs::remove_file(&self.spool_path);
                Err(writer_err.unwrap_or_else(|| "No video packets captured during recording".to_owned()))
            }
            Err(e) => Err(writer_err.unwrap_or(e)),
        }
    }
}

struct FailureFlag(Arc<AtomicBool>);

impl Drop for FailureFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Drop for RecordingSpooler {
    fn drop(&mut self) {
        if !self.finished {
            drop(self.tx.take());
            if let Some(h) = self.writer_handle.take() {
                if let Ok(Ok(0)) = h.join() {
                    let _ = fs::remove_file(&self.spool_path);
                }
            }
        }
    }
}

fn write_packet(w: &mut impl Write, pkt: &EncodedPacket) -> Result<(), String> {
    let track_byte: u8 = match pkt.track {
        PacketTrack::Video => 0,
        PacketTrack::GameAudio => 1,
        PacketTrack::MicAudio => 2,
        PacketTrack::VoiceAudio => 3,
        PacketTrack::MusicAudio => 4,
        PacketTrack::CustomAudio(slot) => FIRST_CUSTOM_TRACK_BYTE + slot,
    };
    let len_u32 = u32::try_from(pkt.data.len()).map_err(|_| "Packet too large".to_owned())?;
    let mut hdr = [0_u8; SPOOL_HEADER_BYTES];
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
    let spool = Arc::new(MappedFile::open(path)?);
    let mut out = Vec::new();
    let mut pos = 0_usize;
    while let Some(hdr) = spool.get(pos..pos + SPOOL_HEADER_BYTES) {
        let track = match hdr[0] {
            0 => PacketTrack::Video,
            1 => PacketTrack::GameAudio,
            2 => PacketTrack::MicAudio,
            3 => PacketTrack::VoiceAudio,
            4 => PacketTrack::MusicAudio,
            b @ FIRST_CUSTOM_TRACK_BYTE..=LAST_CUSTOM_TRACK_BYTE => {
                PacketTrack::CustomAudio(b - FIRST_CUSTOM_TRACK_BYTE)
            }
            other => {
                crate::log::warn(
                    "recorder",
                    &format!(
                        "spool packet at offset {pos} has unknown track byte {other}; keeping {} packet(s)",
                        out.len()
                    ),
                );
                break;
            }
        };
        let i64_at = |at: usize| {
            let mut b = [0_u8; 8];
            b.copy_from_slice(&hdr[at..at + 8]);
            i64::from_le_bytes(b)
        };
        let len = u32::from_le_bytes([hdr[26], hdr[27], hdr[28], hdr[29]]) as usize;
        let start = pos + SPOOL_HEADER_BYTES;
        if len > MAX_SPOOL_PACKET_BYTES || start + len > spool.len() {
            crate::log::warn(
                "recorder",
                &format!(
                    "spool packet of {len} bytes at offset {pos} is cut off or invalid; keeping {} packet(s)",
                    out.len()
                ),
            );
            break;
        }
        out.push(EncodedPacket {
            track,
            pts_100ns: i64_at(1),
            dts_100ns: i64_at(9),
            duration_100ns: i64_at(17),
            is_idr_keyframe: hdr[25] != 0,
            data: PacketData::mapped(&spool, start, len),
        });
        pos = start + len;
    }
    Ok(out)
}

pub struct LeftoverRecording {
    pub path: PathBuf,
    pub game: String,
    pub started_unix: i64,
}

pub fn spool_file_name(started_unix: i64, seq: u64, safe_game: &str) -> String {
    format!(".recording_{started_unix}_{seq}_{safe_game}.spool")
}

fn spool_name_parts(spool: &Path) -> Option<(i64, u64, String)> {
    let mut parts = spool
        .file_name()?
        .to_str()?
        .strip_prefix(".recording_")?
        .strip_suffix(".spool")?
        .splitn(3, '_');
    let started_unix = parts.next()?.parse().ok()?;
    let seq = parts.next().and_then(|seq| seq.parse().ok()).unwrap_or(0);
    Some((started_unix, seq, parts.next().unwrap_or("Desktop").to_owned()))
}

pub fn recording_file_stem(spool: &Path) -> Option<String> {
    let (started_unix, seq, game) = spool_name_parts(spool)?;
    Some(format!("{game}_Rec_{started_unix}_{seq}"))
}

pub fn leftover_recordings(dir: &Path) -> Vec<LeftoverRecording> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let (started_unix, _, game) = spool_name_parts(&path)?;
            Some(LeftoverRecording {
                path,
                game,
                started_unix,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(track: PacketTrack, pts: i64, idr: bool, data: Vec<u8>) -> EncodedPacket {
        EncodedPacket {
            track,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: 100_000,
            is_idr_keyframe: idr,
            data: data.into(),
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rewind_rec_{label}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finished_recording_stays_on_disk_until_the_video_is_saved() {
        let dir = temp_dir("keep");
        let spool = dir.join(".recording_1_1.spool");
        let rec = RecordingSpooler::start(spool.clone()).unwrap();
        rec.push(packet(PacketTrack::Video, 0, true, vec![7; 100]));
        rec.push(packet(PacketTrack::GameAudio, 0, false, vec![0; 1920]));
        rec.push(packet(PacketTrack::Video, 100_000, false, vec![9; 50]));
        let FinishedRecording { path, packets, cut_short } = rec.finish().unwrap();
        assert_eq!(cut_short, None);
        assert_eq!(packets.len(), 3);
        assert_eq!(&packets[0].data[..], &[7_u8; 100][..]);
        assert_eq!(&packets[1].data[..], &[0_u8; 1920][..]);
        assert_eq!(&packets[2].data[..], &[9_u8; 50][..]);
        assert!(path.exists(), "a failed save must not lose the recording");
        drop(packets);
        fs::remove_file(&path).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    struct FullDisk(File, usize);

    impl Write for FullDisk {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.1);
            if n == 0 {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            self.1 -= n;
            self.0.write(&buf[..n])
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }

    #[test]
    fn a_full_disk_is_noticed_at_once_and_the_result_says_so() {
        let dir = temp_dir("full");
        let spool = dir.join(".recording_1_1.spool");
        let disk = FullDisk(File::create(&spool).unwrap(), 2_000_000);
        let rec = RecordingSpooler::with_writer(spool, disk);
        rec.push(packet(PacketTrack::Video, 0, true, vec![7; 100_000]));
        let mut pts = 0;
        let started = std::time::Instant::now();
        while !rec.failed() {
            assert!(started.elapsed().as_secs() < 10, "the failure was never reported");
            pts += 100_000;
            rec.push(packet(PacketTrack::Video, pts, false, vec![9; 100_000]));
            thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!((1_500_000..=2_300_000).contains(&rec.written_bytes()), "{}", rec.written_bytes());
        let done = rec.finish().unwrap();
        assert!(done.cut_short.is_some());
        assert_eq!(done.packets.len(), 19);
        drop(done);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn interrupted_recording_keeps_what_was_written() {
        let dir = temp_dir("drop");
        let spool = dir.join(".recording_1_1.spool");
        let rec = RecordingSpooler::start(spool.clone()).unwrap();
        rec.push(packet(PacketTrack::Video, 0, true, vec![7; 100]));
        drop(rec);
        assert_eq!(read_spool_packets(&spool).unwrap().len(), 1);

        let empty = dir.join(".recording_2_2.spool");
        drop(RecordingSpooler::start(empty.clone()).unwrap());
        assert!(!empty.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn leftover_recordings_are_found_with_their_game() {
        let dir = temp_dir("left");
        for name in [
            spool_file_name(1_700_000_000, 3, "Counter_Strike 2"),
            ".recording_5_1.spool".to_owned(),
            "clip.mp4".to_owned(),
        ] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        let mut found: Vec<_> = leftover_recordings(&dir)
            .into_iter()
            .map(|r| (r.started_unix, r.game))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                (5, "Desktop".to_owned()),
                (1_700_000_000, "Counter_Strike 2".to_owned())
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cut_off_recording_keeps_its_whole_packets() {
        let dir = temp_dir("cut");
        let spool = dir.join(".recording_1_1.spool");
        let rec = RecordingSpooler::start(spool.clone()).unwrap();
        rec.push(packet(PacketTrack::Video, 0, true, vec![7; 100]));
        rec.push(packet(PacketTrack::Video, 100_000, false, vec![9; 50]));
        let FinishedRecording { path, packets, cut_short } = rec.finish().unwrap();
        assert_eq!(cut_short, None);
        drop(packets);
        let bytes = fs::read(&path).unwrap();
        for cut in [1, 49, 50, 70, 80] {
            fs::write(&path, &bytes[..bytes.len() - cut]).unwrap();
            assert_eq!(read_spool_packets(&path).unwrap().len(), 1);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recording_is_named_after_its_spool_file() {
        let name = |spool: &str| recording_file_stem(Path::new(spool));
        assert_eq!(name(&spool_file_name(170, 4, "My_Game")).as_deref(), Some("My_Game_Rec_170_4"));
        assert_eq!(name(".recording_170.spool").as_deref(), Some("Desktop_Rec_170_0"));
        assert_eq!(name("clip.mp4"), None);
    }

    #[test]
    fn every_track_keeps_its_byte_in_the_spool() {
        let dir = temp_dir("tracks");
        let spool = dir.join("all.spool");
        let mut tracks = vec![
            PacketTrack::Video,
            PacketTrack::GameAudio,
            PacketTrack::MicAudio,
            PacketTrack::VoiceAudio,
            PacketTrack::MusicAudio,
        ];
        tracks.extend((0..MAX_CUSTOM_AUDIO_TRACKS as u8).map(PacketTrack::CustomAudio));
        let mut bytes = Vec::new();
        for (byte, &track) in tracks.iter().enumerate() {
            let at = bytes.len();
            write_packet(&mut bytes, &packet(track, byte as i64, byte == 0, vec![byte as u8 + 1; 8])).unwrap();
            assert_eq!(bytes[at], byte as u8);
        }
        let known = bytes.len();
        write_packet(&mut bytes, &packet(PacketTrack::Video, 99, false, vec![1; 8])).unwrap();
        bytes[known] = tracks.len() as u8;
        fs::write(&spool, &bytes).unwrap();
        let read = read_spool_packets(&spool).unwrap();
        assert_eq!(read.iter().map(|p| p.track).collect::<Vec<_>>(), tracks);
        assert!(read.iter().enumerate().all(|(i, p)| p.data[..] == [i as u8 + 1; 8]));
        drop(read);
        let _ = fs::remove_dir_all(&dir);
    }
}
