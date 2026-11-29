use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::ring_buffer::{EncodedPacket, PacketTrack};

/// Streams encoded video/audio packets to a temporary spool file on disk so
/// long manual recordings do not accumulate in RAM.
pub struct RecordingSpooler {
    spool_path: PathBuf,
    started_at: Instant,
    tx: Option<Sender<EncodedPacket>>,
    writer_handle: Option<JoinHandle<Result<u64, String>>>,
    finished: bool,
}

impl RecordingSpooler {
    pub fn start(spool_path: PathBuf) -> Result<Self, String> {
        if let Some(parent) = spool_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
        }
        let file =
            File::create(&spool_path).map_err(|e| format!("create spool file failed: {e}"))?;
        let (tx, rx) = mpsc::channel::<EncodedPacket>();
        let writer_handle = thread::spawn(move || -> Result<u64, String> {
            let mut w = BufWriter::with_capacity(256 * 1024, file);
            let mut seen_idr = false;
            let mut pre_idr_audio: VecDeque<EncodedPacket> = VecDeque::with_capacity(64);
            let mut count = 0_u64;
            while let Ok(pkt) = rx.recv() {
                if !seen_idr {
                    if pkt.track == PacketTrack::Video && pkt.is_idr_keyframe {
                        seen_idr = true;
                        let idr_pts = pkt.pts_100ns;
                        for ap in pre_idr_audio.drain(..) {
                            if ap.pts_100ns >= idr_pts {
                                write_packet(&mut w, &ap)?;
                                count += 1;
                            }
                        }
                    } else {
                        if pkt.track != PacketTrack::Video {
                            if pre_idr_audio.len() >= 64 {
                                pre_idr_audio.pop_front();
                            }
                            pre_idr_audio.push_back(pkt);
                        }
                        continue;
                    }
                }
                write_packet(&mut w, &pkt)?;
                count += 1;
            }
            w.flush().map_err(|e| format!("flush spool failed: {e}"))?;
            Ok(count)
        });

        Ok(Self {
            spool_path,
            started_at: Instant::now(),
            tx: Some(tx),
            writer_handle: Some(writer_handle),
            finished: false,
        })
    }

    pub fn push(&self, pkt: EncodedPacket) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(pkt);
        }
    }

    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn finish(mut self) -> Result<(PathBuf, Vec<EncodedPacket>), String> {
        self.finished = true;
        drop(self.tx.take());
        if let Some(h) = self.writer_handle.take() {
            let count = match h.join() {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => {
                    let _ = fs::remove_file(&self.spool_path);
                    return Err(e);
                }
                Err(_) => {
                    let _ = fs::remove_file(&self.spool_path);
                    return Err("Recording writer thread panicked".to_owned());
                }
            };
            if count == 0 {
                let _ = fs::remove_file(&self.spool_path);
                return Err("No video keyframes captured during recording".to_owned());
            }
        }
        let packets = read_spool_packets(&self.spool_path);
        let _ = fs::remove_file(&self.spool_path);
        let packets = packets?;
        if !packets.iter().any(|p| p.track == PacketTrack::Video) {
            return Err("No video packets captured during recording".to_owned());
        }
        Ok((self.spool_path.clone(), packets))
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
    let mut r = BufReader::with_capacity(256 * 1024, file);
    let mut out = Vec::new();
    let mut hdr = [0_u8; 30];
    loop {
        match r.read_exact(&mut hdr) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("read spool header failed: {e}")),
        }
        let track = match hdr[0] {
            0 => PacketTrack::Video,
            1 => PacketTrack::GameAudio,
            _ => PacketTrack::MicAudio,
        };
        let pts_100ns = i64::from_le_bytes(hdr[1..9].try_into().unwrap());
        let dts_100ns = i64::from_le_bytes(hdr[9..17].try_into().unwrap());
        let duration_100ns = i64::from_le_bytes(hdr[17..25].try_into().unwrap());
        let is_idr_keyframe = hdr[25] != 0;
        let len = u32::from_le_bytes(hdr[26..30].try_into().unwrap()) as usize;
        let mut data = vec![0_u8; len];
        r.read_exact(&mut data)
            .map_err(|e| format!("read spool payload failed: {e}"))?;
        out.push(EncodedPacket {
            track,
            pts_100ns,
            dts_100ns,
            duration_100ns,
            is_idr_keyframe,
            data,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spooler_roundtrip_gates_on_idr_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!(
            "rewind_rec_test_{}",
            std::process::id()
        ));
        let spool = dir.join("test.spool");
        let rec = RecordingSpooler::start(spool.clone()).expect("start spooler");

        // Pre-IDR audio before IDR pts & pre-IDR delta frames should be skipped;
        // audio with pts >= IDR pts queued before IDR arrives should be kept.
        rec.push(EncodedPacket {
            track: PacketTrack::GameAudio,
            pts_100ns: 100,
            dts_100ns: 100,
            duration_100ns: 100,
            is_idr_keyframe: false,
            data: vec![1, 2],
        });
        rec.push(EncodedPacket {
            track: PacketTrack::GameAudio,
            pts_100ns: 320,
            dts_100ns: 320,
            duration_100ns: 100,
            is_idr_keyframe: false,
            data: vec![9, 9],
        });
        rec.push(EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 200,
            dts_100ns: 200,
            duration_100ns: 100,
            is_idr_keyframe: false,
            data: vec![3, 4],
        });
        // First IDR + following packets should be kept.
        rec.push(EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 300,
            dts_100ns: 300,
            duration_100ns: 100,
            is_idr_keyframe: true,
            data: vec![5, 6, 7],
        });
        rec.push(EncodedPacket {
            track: PacketTrack::MicAudio,
            pts_100ns: 400,
            dts_100ns: 400,
            duration_100ns: 100,
            is_idr_keyframe: false,
            data: vec![8, 9],
        });

        let (_, packets) = rec.finish().expect("finish spooler");
        assert_eq!(packets.len(), 3);
        assert_eq!(packets[0].track, PacketTrack::GameAudio);
        assert_eq!(packets[0].data, vec![9, 9]);
        assert_eq!(packets[1].track, PacketTrack::Video);
        assert!(packets[1].is_idr_keyframe);
        assert_eq!(packets[1].data, vec![5, 6, 7]);
        assert_eq!(packets[2].track, PacketTrack::MicAudio);
        assert!(!spool.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
