use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketTrack {
    Video,
    GameAudio,
    MicAudio,
}

#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub track: PacketTrack,
    pub pts_100ns: i64,
    pub dts_100ns: i64,
    pub duration_100ns: i64,
    pub is_idr_keyframe: bool,
    pub data: Vec<u8>,
}

pub struct CompressedRingBuffer {
    packets: VecDeque<EncodedPacket>,
    max_duration_100ns: i64,
    max_bytes_cap: usize,
    used_bytes: usize,
    latest_pts_100ns: i64,
}

impl CompressedRingBuffer {
    pub fn new(max_duration_secs: u32, max_bytes_cap: usize) -> Self {
        Self {
            packets: VecDeque::new(),
            max_duration_100ns: (max_duration_secs.max(1) as i64) * 10_000_000,
            max_bytes_cap,
            used_bytes: 0,
            latest_pts_100ns: i64::MIN,
        }
    }

    pub fn set_max_duration_secs(&mut self, secs: u32) {
        self.max_duration_100ns = (secs.max(1) as i64) * 10_000_000;
        self.evict_by_time();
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
        }
    }

    fn evict_front(&mut self) {
        if let Some(removed) = self.packets.pop_front() {
            self.used_bytes = self.used_bytes.saturating_sub(removed.data.len());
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
        let pkt_len = packet.data.len();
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

    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn snapshot_from_nearest_idr(&self, window_secs: u32) -> Vec<EncodedPacket> {
        let Some(newest_pts) = self.packets.back().map(|p| p.pts_100ns) else {
            return Vec::new();
        };
        let window_100ns = (window_secs.max(1) as i64) * 10_000_000;
        let cutoff = newest_pts.saturating_sub(window_100ns);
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

    fn mk_vid(pts_sec: i64, idr: bool, bytes: usize) -> EncodedPacket {
        EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: pts_sec * 10_000_000,
            dts_100ns: pts_sec * 10_000_000,
            duration_100ns: 166_666,
            is_idr_keyframe: idr,
            data: vec![if idr { 0x65 } else { 0x41 }; bytes],
        }
    }

    #[test]
    fn snapshot_snaps_back_to_nearest_preceding_idr() {
        let mut rb = CompressedRingBuffer::new(30, 64 * 1024 * 1024);
        rb.preallocate();
        for s in 0..=10 {
            rb.push(EncodedPacket {
                track: PacketTrack::GameAudio,
                pts_100ns: s * 10_000_000,
                dts_100ns: s * 10_000_000,
                duration_100ns: 200_000,
                is_idr_keyframe: true,
                data: vec![0xAA; 256],
            });
            rb.push(mk_vid(s, s % 3 == 0, 1024));
        }

        let snap = rb.snapshot_from_nearest_idr(5);
        assert!(!snap.is_empty());
        assert_eq!(snap[0].track, PacketTrack::Video);
        assert!(snap[0].is_idr_keyframe);
        assert!(snap[0].pts_100ns <= 5 * 10_000_000);
        let last_vid = snap.iter().rev().find(|p| p.track == PacketTrack::Video).unwrap();
        assert_eq!(last_vid.pts_100ns, 10 * 10_000_000);
    }

    #[test]
    fn clear_releases_all_memory() {
        let mut rb = CompressedRingBuffer::new(30, 16 * 1024 * 1024);
        rb.preallocate();
        rb.push(mk_vid(0, true, 4096));
        assert!(!rb.is_empty());
        assert_eq!(rb.total_bytes(), 4096);
        rb.clear();
        assert!(rb.is_empty());
        assert_eq!(rb.total_bytes(), 0);
        assert_eq!(rb.packets.capacity(), 0);
    }

    #[test]
    fn circular_slab_wraps_and_evicts_without_corruption() {
        let mut rb = CompressedRingBuffer::new(120, 4096);
        rb.preallocate();

        for i in 0_i64..20 {
            let tag = ((i % 200) + 1) as u8;
            rb.push(EncodedPacket {
                track: PacketTrack::Video,
                pts_100ns: i * 1_000_000,
                dts_100ns: i * 1_000_000,
                duration_100ns: 1_000_000,
                is_idr_keyframe: i % 2 == 0,
                data: vec![tag; 900],
            });
        }

        assert!(rb.total_bytes() <= 4096);
        let snap = rb.snapshot_from_nearest_idr(10);
        assert!(!snap.is_empty());
        assert!(snap[0].is_idr_keyframe);
        for pkt in &snap {
            let expected_tag = (((pkt.pts_100ns / 1_000_000) % 200) + 1) as u8;
            assert_eq!(pkt.data.len(), 900);
            assert!(pkt.data.iter().all(|&b| b == expected_tag));
        }
    }

    #[test]
    fn early_wrap_keeps_touched_region_near_live_data() {
        let mut rb = CompressedRingBuffer::new(2, 64 * 1024 * 1024);
        rb.preallocate();
        for i in 0_i64..2000 {
            let tag = ((i % 200) + 1) as u8;
            rb.push(EncodedPacket {
                track: PacketTrack::Video,
                pts_100ns: i * 166_666,
                dts_100ns: i * 166_666,
                duration_100ns: 166_666,
                is_idr_keyframe: i % 60 == 0,
                data: vec![tag; 8192],
            });
        }
        assert!(rb.total_bytes() <= 64 * 1024 * 1024);
        let snap = rb.snapshot_from_nearest_idr(2);
        assert!(!snap.is_empty());
        assert!(snap[0].is_idr_keyframe);
        for w in snap.windows(2) {
            assert!(w[1].pts_100ns > w[0].pts_100ns);
        }
        for pkt in &snap {
            let expected_tag = (((pkt.pts_100ns / 166_666) % 200) + 1) as u8;
            assert!(pkt.data.iter().all(|&b| b == expected_tag));
        }
    }
}
