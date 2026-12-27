use std::collections::VecDeque;
use std::sync::Arc;

use crate::win_ffi::MappedFile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketTrack {
    Video,
    GameAudio,
    VoiceAudio,
    MusicAudio,
    MicAudio,
    CustomAudio(u8),
}

static SILENCE: [u8; 16 * 1024] = [0; 16 * 1024];

#[derive(Clone)]
pub struct PacketData(PacketBytes);

#[derive(Clone)]
enum PacketBytes {
    Owned(Arc<[u8]>),
    Silence(usize),
    Mapped {
        file: Arc<MappedFile>,
        start: usize,
        len: usize,
    },
}

impl PacketData {
    pub fn mapped(file: &Arc<MappedFile>, start: usize, len: usize) -> Self {
        assert!(start.checked_add(len).is_some_and(|end| end <= file.len()));
        Self(PacketBytes::Mapped {
            file: file.clone(),
            start,
            len,
        })
    }

    pub fn stored_bytes(&self) -> usize {
        match &self.0 {
            PacketBytes::Owned(data) => data.len(),
            PacketBytes::Silence(_) | PacketBytes::Mapped { .. } => 0,
        }
    }
}

impl std::ops::Deref for PacketData {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match &self.0 {
            PacketBytes::Owned(data) => data,
            PacketBytes::Silence(len) => &SILENCE[..*len],
            PacketBytes::Mapped { file, start, len } => &file[*start..*start + *len],
        }
    }
}

impl From<&[u8]> for PacketData {
    fn from(data: &[u8]) -> Self {
        if data.len() <= SILENCE.len() && data.iter().all(|&b| b == 0) {
            Self(PacketBytes::Silence(data.len()))
        } else {
            Self(PacketBytes::Owned(data.into()))
        }
    }
}

impl From<Vec<u8>> for PacketData {
    fn from(data: Vec<u8>) -> Self {
        data.as_slice().into()
    }
}

impl std::fmt::Debug for PacketData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.len())
    }
}

#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub track: PacketTrack,
    pub pts_100ns: i64,
    pub dts_100ns: i64,
    pub duration_100ns: i64,
    pub is_idr_keyframe: bool,
    pub data: PacketData,
}

pub struct CompressedRingBuffer {
    packets: VecDeque<EncodedPacket>,
    max_duration_100ns: i64,
    max_bytes_cap: usize,
    used_bytes: usize,
    latest_pts_100ns: i64,
    fresh_from_100ns: i64,
}

impl CompressedRingBuffer {
    pub fn new(max_duration_secs: u32, max_bytes_cap: usize) -> Self {
        Self {
            packets: VecDeque::new(),
            max_duration_100ns: (max_duration_secs.max(1) as i64) * 10_000_000,
            max_bytes_cap,
            used_bytes: 0,
            latest_pts_100ns: i64::MIN,
            fresh_from_100ns: i64::MIN,
        }
    }

    pub fn set_budget(&mut self, max_duration_secs: u32, max_bytes_cap: usize) {
        self.max_duration_100ns = (max_duration_secs.max(1) as i64) * 10_000_000;
        self.max_bytes_cap = max_bytes_cap;
        if max_bytes_cap == 0 {
            self.clear();
            return;
        }
        while self.used_bytes > max_bytes_cap && !self.packets.is_empty() {
            self.evict_front();
        }
        self.evict_by_time();
    }

    pub fn preallocate(&mut self) {
        if self.max_bytes_cap == 0 {
            self.clear();
            return;
        }
        let secs = (self.max_duration_100ns / 10_000_000).max(1) as usize;
        let want = secs.saturating_mul(160).clamp(512, 49_152);
        if self.packets.capacity() < want {
            self.packets.reserve(want.saturating_sub(self.packets.len()));
        }
    }

    fn evict_front(&mut self) {
        if let Some(removed) = self.packets.pop_front() {
            self.used_bytes = self.used_bytes.saturating_sub(removed.data.stored_bytes());
        }
    }

    fn evict_by_time(&mut self) {
        if self.latest_pts_100ns == i64::MIN {
            return;
        }
        let cutoff = self.latest_pts_100ns.saturating_sub(self.max_duration_100ns);
        while let Some(front) = self.packets.front() {
            if front.pts_100ns < cutoff {
                self.evict_front();
            } else {
                break;
            }
        }
    }

    pub fn push(&mut self, packet: EncodedPacket) {
        let pkt_len = packet.data.stored_bytes();
        if self.max_bytes_cap == 0 || pkt_len > self.max_bytes_cap {
            return;
        }
        while self.used_bytes.saturating_add(pkt_len) > self.max_bytes_cap && !self.packets.is_empty() {
            self.evict_front();
        }
        if self.latest_pts_100ns == i64::MIN || packet.pts_100ns > self.latest_pts_100ns {
            self.latest_pts_100ns = packet.pts_100ns;
        }
        self.used_bytes += pkt_len;
        self.packets.push_back(packet);
        self.evict_by_time();
    }

    pub fn clear(&mut self) {
        self.packets.clear();
        self.packets.shrink_to_fit();
        self.used_bytes = 0;
        self.latest_pts_100ns = i64::MIN;
    }

    pub fn capacity(&self) -> usize {
        self.packets.capacity()
    }

    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn has_video_idr(&self) -> bool {
        self.packets
            .iter()
            .any(|p| p.track == PacketTrack::Video && p.is_idr_keyframe)
    }

    pub fn fresh_from(&self) -> i64 {
        self.fresh_from_100ns
    }

    pub fn set_fresh_from(&mut self, time_100ns: i64) {
        self.fresh_from_100ns = time_100ns;
    }

    pub fn snapshot_range(
        &self,
        start_100ns: i64,
        end_100ns: i64,
        keep_from_100ns: i64,
    ) -> Vec<EncodedPacket> {
        let mut out = self.snapshot_fresh(start_100ns, keep_from_100ns);
        out.retain(|p| p.pts_100ns <= end_100ns);
        out
    }

    pub fn snapshot_from_nearest_idr(
        &self,
        window_secs: u32,
        keep_secs: u32,
    ) -> Vec<EncodedPacket> {
        let Some(newest_pts) = self
            .packets
            .iter()
            .rev()
            .find(|p| p.track == PacketTrack::Video)
            .map(|p| p.pts_100ns)
            .or_else(|| self.packets.back().map(|p| p.pts_100ns))
        else {
            return Vec::new();
        };
        let window_100ns = (window_secs.max(1) as i64) * 10_000_000;
        self.snapshot_fresh(
            newest_pts.saturating_sub(window_100ns),
            newest_pts.saturating_sub(keep_secs as i64 * 10_000_000),
        )
    }

    fn snapshot_fresh(&self, wanted_100ns: i64, keep_from_100ns: i64) -> Vec<EncodedPacket> {
        let start = wanted_100ns.max(self.fresh_from_100ns.min(keep_from_100ns));
        if start > wanted_100ns {
            let next_idr = self.packets.iter().position(|p| {
                p.track == PacketTrack::Video
                    && p.is_idr_keyframe
                    && (start..=keep_from_100ns).contains(&p.pts_100ns)
            });
            if let Some(idx) = next_idr {
                return self.snapshot_at(idx);
            }
        }
        self.snapshot_from(start)
    }

    fn snapshot_from(&self, cutoff: i64) -> Vec<EncodedPacket> {
        if self.packets.is_empty() {
            return Vec::new();
        }
        let anchor = self
            .packets
            .iter()
            .position(|p| p.pts_100ns >= cutoff)
            .unwrap_or(0);
        let start_idx = (0..=anchor)
            .rev()
            .find(|&i| {
                self.packets[i].track == PacketTrack::Video && self.packets[i].is_idr_keyframe
            })
            .or_else(|| {
                self.packets
                    .iter()
                    .position(|p| p.track == PacketTrack::Video && p.is_idr_keyframe)
            })
            .unwrap_or(anchor);
        self.snapshot_at(start_idx)
    }

    fn snapshot_at(&self, start_idx: usize) -> Vec<EncodedPacket> {
        let start_pts = self.packets[start_idx].pts_100ns;
        let mut out = Vec::with_capacity(self.packets.len().saturating_sub(start_idx) + 16);
        out.push(self.packets[start_idx].clone());
        for pkt in self.packets.iter().take(start_idx) {
            if pkt.track != PacketTrack::Video
                && pkt.pts_100ns.saturating_add(pkt.duration_100ns) > start_pts
            {
                out.push(pkt.clone());
            }
        }
        for pkt in self.packets.iter().skip(start_idx + 1) {
            out.push(pkt.clone());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_anchors_on_newest_video_packet_when_audio_is_ahead() {
        let mut rb = CompressedRingBuffer::new(60, 64 * 1024 * 1024);
        for sec in 0..30_i64 {
            rb.push(EncodedPacket {
                track: PacketTrack::Video,
                pts_100ns: sec * 10_000_000,
                dts_100ns: sec * 10_000_000,
                duration_100ns: 10_000_000,
                is_idr_keyframe: sec % 2 == 0,
                data: vec![1_u8; 64].into(),
            });
        }
        for sec in 30..45_i64 {
            rb.push(EncodedPacket {
                track: PacketTrack::GameAudio,
                pts_100ns: sec * 10_000_000,
                dts_100ns: sec * 10_000_000,
                duration_100ns: 10_000_000,
                is_idr_keyframe: false,
                data: vec![2_u8; 64].into(),
            });
        }
        let snap = rb.snapshot_from_nearest_idr(30, 15);
        let first_vid = snap.iter().find(|p| p.track == PacketTrack::Video).unwrap();
        let last_vid = snap.iter().rfind(|p| p.track == PacketTrack::Video).unwrap();
        assert_eq!(first_vid.pts_100ns, 0);
        assert_eq!(last_vid.pts_100ns, 29 * 10_000_000);
    }

    #[test]
    fn range_snapshot_starts_on_a_keyframe_and_stops_at_the_end() {
        const SEC: i64 = 10_000_000;
        let mut rb = CompressedRingBuffer::new(300, 64 * 1024 * 1024);
        for sec in 0..100_i64 {
            for track in [PacketTrack::Video, PacketTrack::GameAudio] {
                rb.push(EncodedPacket {
                    track,
                    pts_100ns: sec * SEC,
                    dts_100ns: sec * SEC,
                    duration_100ns: SEC,
                    is_idr_keyframe: track == PacketTrack::Video && sec % 2 == 0,
                    data: vec![1_u8; 64].into(),
                });
            }
        }
        let span = |start: i64, end: i64| {
            let snap = rb.snapshot_range(start * SEC, end * SEC, i64::MAX);
            assert!(snap[0].is_idr_keyframe);
            let last = snap.iter().map(|p| p.pts_100ns).max().unwrap();
            (snap[0].pts_100ns / SEC, last / SEC)
        };
        assert_eq!(span(31, 60), (30, 60));
        assert_eq!(span(-10, 5), (0, 5));
        assert_eq!(span(90, 500), (90, 99));
    }

    #[test]
    fn next_clip_leaves_out_what_the_last_clip_holds() {
        const SEC: i64 = 10_000_000;
        let mut rb = CompressedRingBuffer::new(300, 64 * 1024 * 1024);
        for sec in 0..=100_i64 {
            for track in [PacketTrack::GameAudio, PacketTrack::Video] {
                rb.push(EncodedPacket {
                    track,
                    pts_100ns: sec * SEC,
                    dts_100ns: sec * SEC,
                    duration_100ns: SEC,
                    is_idr_keyframe: track == PacketTrack::Video && sec % 2 == 0,
                    data: vec![1_u8; 64].into(),
                });
            }
        }
        let first = |snap: Vec<EncodedPacket>| {
            assert!(snap[0].is_idr_keyframe);
            snap[0].pts_100ns / SEC
        };
        assert_eq!(first(rb.snapshot_from_nearest_idr(90, 15)), 8);
        rb.set_fresh_from(51 * SEC);
        assert_eq!(first(rb.snapshot_from_nearest_idr(90, 15)), 52);
        assert_eq!(first(rb.snapshot_from_nearest_idr(30, 15)), 68);
        assert_eq!(first(rb.snapshot_range(45 * SEC, 80 * SEC, 57 * SEC)), 52);
        assert_eq!(first(rb.snapshot_range(35 * SEC, 80 * SEC, 47 * SEC)), 46);
        rb.set_fresh_from(99 * SEC);
        assert_eq!(first(rb.snapshot_from_nearest_idr(90, 15)), 84);
    }

    #[test]
    fn snapshot_on_empty_buffer_is_empty() {
        let rb = CompressedRingBuffer::new(30, 1024 * 1024);
        assert!(rb.snapshot_from_nearest_idr(30, 15).is_empty());
    }

    #[test]
    fn snapshot_without_idr_returns_packets_without_panicking() {
        let mut rb = CompressedRingBuffer::new(30, 1024 * 1024);
        for i in 0..5_i64 {
            rb.push(EncodedPacket {
                track: PacketTrack::Video,
                pts_100ns: i * 10_000_000,
                dts_100ns: i * 10_000_000,
                duration_100ns: 10_000_000,
                is_idr_keyframe: false,
                data: vec![1_u8; 32].into(),
            });
        }
        let snap = rb.snapshot_from_nearest_idr(30, 15);
        assert_eq!(snap.len(), 5);
        assert!(!snap.iter().any(|p| p.is_idr_keyframe));
    }

    #[test]
    fn clear_releases_packet_capacity() {
        let mut rb = CompressedRingBuffer::new(300, 64 * 1024 * 1024);
        rb.preallocate();
        assert!(rb.capacity() >= 512);
        rb.clear();
        assert_eq!(rb.len(), 0);
        assert_eq!(rb.total_bytes(), 0);
        assert!(rb.capacity() <= 64);
    }

    #[test]
    fn has_video_idr_reflects_ring_buffer_state() {
        let mut rb = CompressedRingBuffer::new(30, 1024 * 1024);
        assert!(!rb.has_video_idr());
        rb.push(EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 0,
            dts_100ns: 0,
            duration_100ns: 100_000,
            is_idr_keyframe: false,
            data: vec![1_u8; 16].into(),
        });
        assert!(!rb.has_video_idr());
        rb.push(EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 100_000,
            dts_100ns: 100_000,
            duration_100ns: 100_000,
            is_idr_keyframe: true,
            data: vec![1_u8; 32].into(),
        });
        assert!(rb.has_video_idr());
    }

    #[test]
    fn silent_audio_takes_no_room_in_the_buffer() {
        let mut rb = CompressedRingBuffer::new(300, 64 * 1024 * 1024);
        let mut audio = |pts: i64, data: Vec<u8>| {
            rb.push(EncodedPacket {
                track: PacketTrack::GameAudio,
                pts_100ns: pts,
                dts_100ns: pts,
                duration_100ns: 100_000,
                is_idr_keyframe: false,
                data: data.into(),
            });
            rb.total_bytes()
        };
        assert_eq!(audio(0, vec![0; 1920]), 0);
        let mut quiet = vec![0; 1920];
        quiet[1919] = 1;
        assert_eq!(audio(100_000, quiet.clone()), 1920);
        let snap = rb.snapshot_from_nearest_idr(30, 15);
        assert_eq!(&snap[0].data[..], &[0_u8; 1920][..]);
        assert_eq!(&snap[1].data[..], &quiet[..]);
        rb.set_budget(300, 0);
        assert_eq!(rb.total_bytes(), 0);
    }
}
