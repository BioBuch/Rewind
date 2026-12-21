use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketTrack {
    Video,
    GameAudio,
    VoiceAudio,
    MusicAudio,
    MicAudio,
}

#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub track: PacketTrack,
    pub pts_100ns: i64,
    pub dts_100ns: i64,
    pub duration_100ns: i64,
    pub is_idr_keyframe: bool,
    pub data: Arc<[u8]>,
}

fn track_index(track: PacketTrack) -> usize {
    match track {
        PacketTrack::Video => 0,
        PacketTrack::GameAudio => 1,
        PacketTrack::VoiceAudio => 2,
        PacketTrack::MusicAudio => 3,
        PacketTrack::MicAudio => 4,
    }
}

pub struct CompressedRingBuffer {
    tracks: Vec<VecDeque<EncodedPacket>>,
    max_duration_100ns: i64,
    max_bytes_cap: usize,
    used_bytes: usize,
    latest_pts_100ns: i64,
}

impl CompressedRingBuffer {
    pub fn new(max_duration_secs: u32, max_bytes_cap: usize) -> Self {
        Self {
            tracks: (0..5).map(|_| VecDeque::new()).collect(),
            max_duration_100ns: (max_duration_secs.max(1) as i64) * 10_000_000,
            max_bytes_cap,
            used_bytes: 0,
            latest_pts_100ns: i64::MIN,
        }
    }

    pub fn set_budget(&mut self, max_duration_secs: u32, max_bytes_cap: usize) {
        self.max_duration_100ns = (max_duration_secs.max(1) as i64) * 10_000_000;
        self.max_bytes_cap = max_bytes_cap;
        if max_bytes_cap == 0 {
            self.clear();
            return;
        }
        while self.used_bytes > max_bytes_cap && !self.is_empty() {
            self.evict_oldest();
        }
        if self.latest_pts_100ns != i64::MIN {
            let cutoff = self.latest_pts_100ns.saturating_sub(self.max_duration_100ns);
            self.evict_expired(cutoff);
        }
    }

    pub fn preallocate(&mut self) {
        if self.max_bytes_cap == 0 {
            self.clear();
            return;
        }
        let secs = (self.max_duration_100ns / 10_000_000).max(1) as usize;
        let want = secs.saturating_mul(320).clamp(1_024, 98_304);
        let per_track = (want / 5).max(64);
        for track in &mut self.tracks {
            if track.capacity() < per_track {
                track.reserve(per_track.saturating_sub(track.len()));
            }
        }
    }

    fn oldest_track_index(&self) -> Option<usize> {
        let mut victim: Option<(i64, usize)> = None;
        for (i, track) in self.tracks.iter().enumerate() {
            if let Some(front) = track.front() {
                if victim.map_or(true, |(pts, _)| front.pts_100ns < pts) {
                    victim = Some((front.pts_100ns, i));
                }
            }
        }
        victim.map(|(_, i)| i)
    }

    fn evict_oldest(&mut self) -> bool {
        if let Some(i) = self.oldest_track_index() {
            if let Some(removed) = self.tracks[i].pop_front() {
                self.used_bytes = self.used_bytes.saturating_sub(removed.data.len());
                return true;
            }
        }
        false
    }

    fn evict_expired(&mut self, cutoff: i64) {
        loop {
            let Some(i) = self.oldest_track_index() else {
                break;
            };
            if self.tracks[i]
                .front()
                .map(|p| p.pts_100ns < cutoff)
                .unwrap_or(false)
            {
                self.evict_oldest();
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

        let incoming_track = packet.track;
        let incoming_pts = packet.pts_100ns;
        let incoming_data = packet.data.clone();

        // Drop packets already outside the retention window.
        if self.latest_pts_100ns != i64::MIN {
            let cutoff = self.latest_pts_100ns.saturating_sub(self.max_duration_100ns);
            if packet.pts_100ns < cutoff {
                return;
            }
        }

        let advanced =
            self.latest_pts_100ns == i64::MIN || packet.pts_100ns > self.latest_pts_100ns;
        if advanced {
            if packet.pts_100ns > self.latest_pts_100ns || self.latest_pts_100ns == i64::MIN {
                self.latest_pts_100ns = packet.pts_100ns;
            }
        }

        let ti = track_index(packet.track);

        // Determine whether the incoming packet is the globally oldest packet.
        // If so, byte pressure evicts the packet itself: drop it without
        // touching used_bytes. This avoids adding bytes that would later be
        // removed and keeps accounting exact even near usize::MAX.
        let mut min_existing: Option<(i64, usize)> = None;
        for (i, track) in self.tracks.iter().enumerate() {
            if let Some(front) = track.front() {
                let key = (front.pts_100ns, i);
                if min_existing.map_or(true, |existing| key < existing) {
                    min_existing = Some(key);
                }
            }
        }
        let incoming_key = (packet.pts_100ns, ti);
        let incoming_is_oldest = min_existing.map_or(true, |existing| incoming_key < existing);

        let byte_pressure = (self.used_bytes as u128) + (pkt_len as u128)
            > (self.max_bytes_cap as u128);
        if byte_pressure && incoming_is_oldest {
            return;
        }

        // Keep each track timestamp-ordered. Appending is O(1) for normal
        // capture; reordered packets are inserted in position.
        let track = &mut self.tracks[ti];
        if track.back().map_or(true, |p| packet.pts_100ns >= p.pts_100ns) {
            track.push_back(packet);
        } else {
            let pos = track
                .iter()
                .position(|p| p.pts_100ns > packet.pts_100ns)
                .unwrap_or(track.len());
            track.insert(pos, packet);
        }

        // Evict byte pressure. An incoming packet may become the oldest
        // after earlier packets are removed; remove it without charging or
        // refunding bytes because it has not yet been counted.
        let mut incoming_evicted = false;
        while (self.used_bytes as u128) + (pkt_len as u128) > (self.max_bytes_cap as u128)
            && !self.is_empty()
        {
            let victim_is_incoming = self
                .oldest_track_index()
                .and_then(|i| self.tracks[i].front())
                .map(|front| {
                    front.track == incoming_track
                        && front.pts_100ns == incoming_pts
                        && std::ptr::addr_eq(Arc::as_ptr(&front.data), Arc::as_ptr(&incoming_data))
                })
                .unwrap_or(false);

            if victim_is_incoming {
                if let Some(i) = self.oldest_track_index() {
                    self.tracks[i].pop_front();
                }
                incoming_evicted = true;
                break;
            } else if !self.evict_oldest() {
                break;
            }
        }

        if !incoming_evicted {
            // At this point used_bytes + pkt_len cannot overflow usize: the
            // loop above guarantees the sum is <= max_bytes_cap <= usize::MAX.
            self.used_bytes = self
                .used_bytes
                .checked_add(pkt_len)
                .expect("byte accounting overflow after eviction");
        }

        if advanced {
            let cutoff = self.latest_pts_100ns.saturating_sub(self.max_duration_100ns);
            self.evict_expired(cutoff);
        }
    }

    pub fn clear(&mut self) {
        for track in &mut self.tracks {
            track.clear();
        }
        self.used_bytes = 0;
        self.latest_pts_100ns = i64::MIN;
    }

    pub fn len(&self) -> usize {
        self.tracks.iter().map(|t| t.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.iter().all(|t| t.is_empty())
    }

    pub fn total_bytes(&self) -> usize {
        self.used_bytes
    }

    #[cfg(test)]
    pub fn retained_byte_sum(&self) -> usize {
        self.tracks
            .iter()
            .flat_map(|track| track.iter())
            .map(|packet| packet.data.len())
            .sum()
    }

    pub fn snapshot_from_nearest_idr(&self, window_secs: u32) -> Vec<EncodedPacket> {
        if self.is_empty() {
            return Vec::new();
        }
        let newest_pts = if self.latest_pts_100ns != i64::MIN {
            self.latest_pts_100ns
        } else {
            self.tracks
                .iter()
                .flat_map(|t| t.iter())
                .map(|p| p.pts_100ns)
                .max()
                .unwrap_or(i64::MIN)
        };
        if newest_pts == i64::MIN {
            return Vec::new();
        }
        let window_100ns = (window_secs.max(1) as i64) * 10_000_000;
        let cutoff = newest_pts.saturating_sub(window_100ns);

        // Select an IDR by timestamp across all tracks.
        let mut preceding_idr: Option<(usize, usize)> = None;
        let mut earliest_idr: Option<(usize, usize)> = None;
        let mut anchor: Option<(usize, usize)> = None;
        for (ti, track) in self.tracks.iter().enumerate() {
            for (i, pkt) in track.iter().enumerate() {
                if pkt.track == PacketTrack::Video && pkt.is_idr_keyframe {
                    if earliest_idr
                        .map(|(t, j)| pkt.pts_100ns < self.tracks[t][j].pts_100ns)
                        .unwrap_or(true)
                    {
                        earliest_idr = Some((ti, i));
                    }
                    if pkt.pts_100ns <= cutoff
                        && preceding_idr
                            .map(|(t, j)| pkt.pts_100ns >= self.tracks[t][j].pts_100ns)
                            .unwrap_or(true)
                    {
                        preceding_idr = Some((ti, i));
                    }
                }
                if pkt.pts_100ns >= cutoff
                    && anchor
                        .map(|(t, j)| pkt.pts_100ns < self.tracks[t][j].pts_100ns)
                        .unwrap_or(true)
                {
                    anchor = Some((ti, i));
                }
            }
        }
        if anchor.is_none() {
            // Fall back to the packet with the smallest timestamp overall.
            for (ti, track) in self.tracks.iter().enumerate() {
                for (i, pkt) in track.iter().enumerate() {
                    if anchor
                        .map(|(t, j)| pkt.pts_100ns < self.tracks[t][j].pts_100ns)
                        .unwrap_or(true)
                    {
                        anchor = Some((ti, i));
                    }
                }
            }
        }

        let start_loc = preceding_idr.or(earliest_idr).or(anchor);
        let Some((start_track, start_index)) = start_loc else {
            return Vec::new();
        };
        let start_pts = self.tracks[start_track][start_index].pts_100ns;

        let mut out = Vec::with_capacity(self.len());
        out.push(self.tracks[start_track][start_index].clone());

        // Preserve overlapping audio (and other non-video) packets.
        for (ti, track) in self.tracks.iter().enumerate() {
            for (i, pkt) in track.iter().enumerate() {
                if ti == start_track && i == start_index {
                    continue;
                }
                if pkt.pts_100ns < start_pts
                    && pkt.track != PacketTrack::Video
                    && pkt.pts_100ns.saturating_add(pkt.duration_100ns) > start_pts
                {
                    out.push(pkt.clone());
                }
            }
        }

        // Following packets in timestamp order.
        let mut following: Vec<EncodedPacket> = Vec::new();
        for (ti, track) in self.tracks.iter().enumerate() {
            for (i, pkt) in track.iter().enumerate() {
                if ti == start_track && i == start_index {
                    continue;
                }
                if pkt.pts_100ns >= start_pts {
                    following.push(pkt.clone());
                }
            }
        }
        following.sort_by_key(|p| p.pts_100ns);
        out.extend(following);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn make_packet(track: PacketTrack, pts: i64, dur: i64, idr: bool, size: usize) -> EncodedPacket {
        EncodedPacket {
            track,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: dur,
            is_idr_keyframe: idr,
            data: Arc::from(vec![0u8; size]),
        }
    }

    fn video(pts: i64, dur: i64, idr: bool) -> EncodedPacket {
        make_packet(PacketTrack::Video, pts, dur, idr, 10)
    }

    fn audio(track: PacketTrack, pts: i64, dur: i64) -> EncodedPacket {
        make_packet(track, pts, dur, false, 5)
    }

    #[test]
    fn empty_buffer_returns_empty_snapshot() {
        let buf = CompressedRingBuffer::new(5, 1024);
        assert!(buf.is_empty());
        assert_eq!(buf.len(), 0);
        assert_eq!(buf.total_bytes(), 0);
        assert!(buf.snapshot_from_nearest_idr(3).is_empty());
    }

    #[test]
    fn time_based_eviction_removes_expired_packets() {
        let mut buf = CompressedRingBuffer::new(1, 1_000_000);
        let dur = 1_000_000;
        for i in 0..4 {
            buf.push(video(i as i64 * 10_000_000, dur, i == 0));
        }
        assert_eq!(buf.len(), 2);
        assert_eq!(buf.total_bytes(), 20);
    }

    #[test]
    fn byte_cap_eviction_maintains_total_bytes() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        for _ in 0..3 {
            buf.push(video(0, 1_000_000, false));
        }
        assert_eq!(buf.len(), 2);
        assert_eq!(buf.total_bytes(), 20);

        let mut buf = CompressedRingBuffer::new(10, 10);
        buf.push(make_packet(PacketTrack::Video, 0, 1_000_000, false, 10));
        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 10);

        buf.push(make_packet(PacketTrack::Video, 1_000_000, 1_000_000, false, 10));
        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 10);
    }

    #[test]
    fn oversized_packets_are_rejected() {
        let mut buf = CompressedRingBuffer::new(10, 10);
        buf.push(make_packet(PacketTrack::Video, 0, 1_000_000, false, 11));
        assert!(buf.is_empty());
        assert_eq!(buf.len(), 0);
        assert_eq!(buf.total_bytes(), 0);

        let mut buf = CompressedRingBuffer::new(10, 0);
        buf.push(make_packet(PacketTrack::Video, 0, 1_000_000, false, 1));
        assert!(buf.is_empty());
        assert_eq!(buf.len(), 0);
        assert_eq!(buf.total_bytes(), 0);
    }

    #[test]
    fn set_budget_shrinks_buffer_and_clears_on_zero_cap() {
        let mut buf = CompressedRingBuffer::new(10, 1000);
        for i in 0..6 {
            buf.push(video(i as i64 * 10_000_000, 1_000_000, i == 0));
        }
        assert_eq!(buf.len(), 6);

        buf.set_budget(1, 1000);
        assert_eq!(buf.len(), 2);
        assert_eq!(buf.total_bytes(), 20);

        buf.set_budget(1, 10);
        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 10);

        buf.set_budget(1, 0);
        assert!(buf.is_empty());
        assert_eq!(buf.len(), 0);
        assert_eq!(buf.total_bytes(), 0);
    }

    #[test]
    fn clear_resets_all_buffer_state() {
        let mut buf = CompressedRingBuffer::new(10, 1000);
        for i in 0..4 {
            buf.push(video(i as i64 * 10_000_000, 1_000_000, i == 0));
        }
        assert!(!buf.is_empty());

        buf.clear();
        assert!(buf.is_empty());
        assert_eq!(buf.len(), 0);
        assert_eq!(buf.total_bytes(), 0);

        buf.push(video(0, 1_000_000, true));
        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 10);
    }

    #[test]
    fn snapshot_starts_at_nearest_preceding_video_idr() {
        let mut buf = CompressedRingBuffer::new(10, 100_000);
        buf.push(video(0, 1_000_000, true));
        buf.push(video(10_000_000, 1_000_000, false));
        buf.push(video(20_000_000, 1_000_000, false));
        buf.push(video(30_000_000, 1_000_000, true));
        buf.push(video(40_000_000, 1_000_000, false));
        buf.push(video(50_000_000, 1_000_000, false));
        buf.push(video(60_000_000, 1_000_000, true));
        buf.push(video(70_000_000, 1_000_000, false));

        let snap = buf.snapshot_from_nearest_idr(2);
        assert!(!snap.is_empty());
        assert_eq!(snap[0].pts_100ns, 30_000_000);
        assert!(snap[0].is_idr_keyframe);
        assert_eq!(snap.len(), 5);
        let pts: Vec<i64> = snap.iter().map(|p| p.pts_100ns).collect();
        assert_eq!(pts, vec![30_000_000, 40_000_000, 50_000_000, 60_000_000, 70_000_000]);
    }

    #[test]
    fn snapshot_falls_back_to_earliest_available_idr() {
        let mut buf = CompressedRingBuffer::new(10, 100_000);
        buf.push(video(0, 1_000_000, false));
        buf.push(video(10_000_000, 1_000_000, false));
        buf.push(video(20_000_000, 1_000_000, true));
        buf.push(video(30_000_000, 1_000_000, false));

        let snap = buf.snapshot_from_nearest_idr(10);
        assert!(!snap.is_empty());
        assert_eq!(snap[0].pts_100ns, 20_000_000);
        assert!(snap[0].is_idr_keyframe);
        assert_eq!(snap.len(), 2);
    }

    #[test]
    fn snapshot_preserves_audio_overlapping_starting_idr() {
        let mut buf = CompressedRingBuffer::new(10, 100_000);
        buf.push(video(0, 1_000_000, true));
        buf.push(video(10_000_000, 1_000_000, false));
        buf.push(audio(PacketTrack::GameAudio, 20_000_000, 15_000_000));
        buf.push(audio(PacketTrack::VoiceAudio, 25_000_000, 4_000_000));
        buf.push(video(30_000_000, 1_000_000, true));
        buf.push(audio(PacketTrack::MusicAudio, 32_000_000, 5_000_000));
        buf.push(video(40_000_000, 1_000_000, false));

        let snap = buf.snapshot_from_nearest_idr(1);
        let pts: Vec<i64> = snap.iter().map(|p| p.pts_100ns).collect();
        assert_eq!(pts, vec![30_000_000, 20_000_000, 32_000_000, 40_000_000]);

        let tracks: Vec<PacketTrack> = snap.iter().map(|p| p.track).collect();
        assert!(tracks.contains(&PacketTrack::GameAudio));
        assert!(tracks.contains(&PacketTrack::MusicAudio));
        assert!(!tracks.contains(&PacketTrack::VoiceAudio));
    }

    #[test]
    fn snapshot_excludes_audio_ending_before_starting_idr() {
        let mut buf = CompressedRingBuffer::new(10, 100_000);
        buf.push(video(0, 1_000_000, true));
        buf.push(audio(PacketTrack::GameAudio, 5_000_000, 4_000_000));
        buf.push(audio(PacketTrack::VoiceAudio, 10_000_000, 5_000_000));
        buf.push(video(30_000_000, 1_000_000, true));
        buf.push(video(40_000_000, 1_000_000, false));

        let snap = buf.snapshot_from_nearest_idr(1);
        let audio_count = snap.iter().filter(|p| p.track != PacketTrack::Video).count();
        assert_eq!(audio_count, 0);
    }

    #[test]
    fn snapshot_preserves_multiple_audio_tracks() {
        let mut buf = CompressedRingBuffer::new(10, 100_000);
        buf.push(video(0, 1_000_000, true));
        buf.push(audio(PacketTrack::GameAudio, 20_000_000, 15_000_000));
        buf.push(audio(PacketTrack::VoiceAudio, 22_000_000, 12_000_000));
        buf.push(video(30_000_000, 1_000_000, true));
        buf.push(audio(PacketTrack::MusicAudio, 32_000_000, 5_000_000));
        buf.push(audio(PacketTrack::MicAudio, 33_000_000, 5_000_000));
        buf.push(video(40_000_000, 1_000_000, false));

        let snap = buf.snapshot_from_nearest_idr(1);
        for track in [
            PacketTrack::GameAudio,
            PacketTrack::VoiceAudio,
            PacketTrack::MusicAudio,
            PacketTrack::MicAudio,
        ] {
            assert!(
                snap.iter().any(|p| p.track == track),
                "missing audio track {:?}",
                track
            );
        }
        assert_eq!(snap.iter().filter(|p| p.track != PacketTrack::Video).count(), 4);
    }

    #[test]
    fn timestamp_discontinuities_and_out_of_order_packets() {
        let mut buf = CompressedRingBuffer::new(2, 1_000_000);
        buf.push(video(0, 1_000_000, true));
        buf.push(video(10_000_000, 1_000_000, false));
        buf.push(video(100_000_000, 1_000_000, true));
        buf.push(video(110_000_000, 1_000_000, false));

        buf.push(video(5_000_000, 1_000_000, false));

        let bytes_before = buf.total_bytes();
        assert_eq!(bytes_before, buf.len() * 10);

        let snap = buf.snapshot_from_nearest_idr(2);
        assert!(!snap.is_empty());
        assert!(snap.iter().any(|p| p.track == PacketTrack::Video && p.is_idr_keyframe));
    }

    #[test]
    fn out_of_order_expired_packets_are_dropped() {
        let mut buf = CompressedRingBuffer::new(1, 1_000_000);
        buf.push(video(0, 1_000_000, true));
        buf.push(video(50_000_000, 1_000_000, true));

        buf.push(video(10_000_000, 1_000_000, false));
        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 10);

        buf.push(video(45_000_000, 1_000_000, false));
        assert_eq!(buf.len(), 2);
        assert_eq!(buf.total_bytes(), 20);
    }

    #[test]
    fn snapshot_uses_latest_timestamp_not_last_insertion() {
        let mut buf = CompressedRingBuffer::new(10, 100_000);
        buf.push(video(0, 1_000_000, true));
        buf.push(video(50_000_000, 1_000_000, false));
        buf.push(video(90_000_000, 1_000_000, true));
        buf.push(video(100_000_000, 1_000_000, false));
        buf.push(audio(PacketTrack::GameAudio, 10_000_000, 1_000_000));

        let snap = buf.snapshot_from_nearest_idr(1);
        let pts: Vec<i64> = snap.iter().map(|p| p.pts_100ns).collect();
        assert_eq!(pts, vec![90_000_000, 100_000_000]);
    }

    #[test]
    fn set_budget_emptying_buffer_returns_empty_snapshot() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        buf.push(video(0, 1_000_000, true));

        buf.set_budget(10, 5);

        assert!(buf.is_empty());
        assert_eq!(buf.len(), 0);
        assert_eq!(buf.total_bytes(), 0);
        assert!(buf.snapshot_from_nearest_idr(1).is_empty());
    }

    #[test]
    fn snapshot_selects_nearest_preceding_idr_by_timestamp() {
        let mut buf = CompressedRingBuffer::new(20, 100_000);
        buf.push(video(0, 1_000_000, true));
        buf.push(video(110_000_000, 1_000_000, true));
        buf.push(video(90_000_000, 1_000_000, true));
        buf.push(video(150_000_000, 1_000_000, false));

        let snap = buf.snapshot_from_nearest_idr(5);
        assert!(!snap.is_empty());
        assert_eq!(snap[0].pts_100ns, 90_000_000);
        assert!(snap[0].is_idr_keyframe);
    }
    #[test]
    fn incoming_out_of_order_packet_evicts_itself() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        buf.push(make_packet(PacketTrack::Video, 5_000_000, 1_000_000, false, 8));
        buf.push(make_packet(PacketTrack::Video, 4_000_000, 1_000_000, false, 17));

        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 8);
    }

    #[test]
    fn incoming_self_eviction_across_tracks() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        buf.push(make_packet(PacketTrack::GameAudio, 5_000_000, 1_000_000, false, 8));
        buf.push(make_packet(PacketTrack::Video, 4_000_000, 1_000_000, false, 17));

        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 8);
        assert!(buf.snapshot_from_nearest_idr(10).iter().all(|p| p.track == PacketTrack::GameAudio));
    }

    #[test]
    fn equal_timestamps_under_byte_pressure() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        buf.push(make_packet(PacketTrack::Video, 10_000_000, 1_000_000, false, 12));
        buf.push(make_packet(PacketTrack::GameAudio, 10_000_000, 1_000_000, false, 12));

        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 12);
    }

    #[test]
    fn shrinking_budget_after_eviction_keeps_accounting() {
        let mut buf = CompressedRingBuffer::new(10, 30);
        buf.push(make_packet(PacketTrack::Video, 1_000_000, 1_000_000, false, 10));
        buf.push(make_packet(PacketTrack::Video, 2_000_000, 1_000_000, false, 10));
        buf.push(make_packet(PacketTrack::Video, 3_000_000, 1_000_000, false, 10));

        assert_eq!(buf.total_bytes(), 30);

        buf.set_budget(10, 15);
        assert_eq!(buf.total_bytes(), 10);
        assert_eq!(buf.len(), 1);
    }

    #[test]
    fn repeated_mixed_size_pushes_keep_accurate_total_bytes() {
        let mut buf = CompressedRingBuffer::new(10, 30);
        buf.push(make_packet(PacketTrack::Video, 1_000_000, 1_000_000, false, 10));
        buf.push(make_packet(PacketTrack::Video, 2_000_000, 1_000_000, false, 10));
        buf.push(make_packet(PacketTrack::Video, 3_000_000, 1_000_000, false, 10));
        buf.push(make_packet(PacketTrack::Video, 4_000_000, 1_000_000, false, 10));

        assert_eq!(buf.total_bytes(), 30);

        buf.push(make_packet(PacketTrack::GameAudio, 5_000_000, 1_000_000, false, 5));
        assert_eq!(buf.total_bytes(), 25);
    }
    #[test]
    fn large_deterministic_operation_sequence_keeps_exact_accounting() {
        const TRACKS: [PacketTrack; 5] = [
            PacketTrack::Video,
            PacketTrack::GameAudio,
            PacketTrack::VoiceAudio,
            PacketTrack::MusicAudio,
            PacketTrack::MicAudio,
        ];
        let sizes = [2usize, 3, 5, 7, 11];
        let mut buf = CompressedRingBuffer::new(10, 64);
        for i in 0..50_000usize {
            let pts = (i as i64 * 2_500_000) % 25_000_000;
            let track = TRACKS[i % TRACKS.len()];
            let size = sizes[i % sizes.len()];
            buf.push(make_packet(track, pts, 1_000_000, i % 11 == 0, size));
            if i % 17 == 0 {
                buf.set_budget(10, 16 + (i % 9) * 4);
            }
            if i % 1_000 == 0 || i == 49_999 {
                assert_eq!(buf.total_bytes(), buf.retained_byte_sum());
            }
        }
    }

    #[test]
    fn large_cap_accounting_does_not_overflow() {
        let mut buf = CompressedRingBuffer::new(10, usize::MAX);
        for _ in 0..3 {
            buf.push(make_packet(PacketTrack::Video, 1_000_000, 1_000_000, false, 10));
        }
        assert_eq!(buf.len(), 3);
        assert_eq!(buf.total_bytes(), 30);
    }
    #[test]
    fn incoming_self_eviction_after_one_older_packet_removed() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        buf.push(make_packet(PacketTrack::Video, 1_000_000, 1_000_000, false, 8));
        buf.push(make_packet(PacketTrack::Video, 3_000_000, 1_000_000, false, 8));
        buf.push(make_packet(PacketTrack::Video, 2_000_000, 1_000_000, false, 15));

        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 8);
        assert_eq!(buf.total_bytes(), buf.retained_byte_sum());
    }

    #[test]
    fn incoming_self_eviction_after_multiple_older_packets_removed() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        buf.push(make_packet(PacketTrack::Video, 1_000_000, 1_000_000, false, 7));
        buf.push(make_packet(PacketTrack::Video, 1_500_000, 1_000_000, false, 7));
        buf.push(make_packet(PacketTrack::Video, 4_000_000, 1_000_000, false, 7));
        buf.push(make_packet(PacketTrack::Video, 2_000_000, 1_000_000, false, 14));

        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 7);
        assert_eq!(buf.total_bytes(), buf.retained_byte_sum());
    }

    #[test]
    fn incoming_self_eviction_across_tracks_after_older_removal() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        buf.push(make_packet(PacketTrack::GameAudio, 1_000_000, 1_000_000, false, 7));
        buf.push(make_packet(PacketTrack::VoiceAudio, 1_500_000, 1_000_000, false, 7));
        buf.push(make_packet(PacketTrack::MusicAudio, 4_000_000, 1_000_000, false, 7));
        buf.push(make_packet(PacketTrack::Video, 2_000_000, 1_000_000, false, 14));

        assert_eq!(buf.len(), 1);
        assert_eq!(buf.total_bytes(), 7);
        assert_eq!(buf.total_bytes(), buf.retained_byte_sum());
    }

    #[test]
    fn incoming_fits_after_older_packets_are_evicted() {
        let mut buf = CompressedRingBuffer::new(10, 20);
        buf.push(make_packet(PacketTrack::Video, 1_000_000, 1_000_000, false, 8));
        buf.push(make_packet(PacketTrack::Video, 4_000_000, 1_000_000, false, 8));
        buf.push(make_packet(PacketTrack::Video, 2_000_000, 1_000_000, false, 12));

        assert_eq!(buf.len(), 2);
        assert_eq!(buf.total_bytes(), 20);
        assert_eq!(buf.total_bytes(), buf.retained_byte_sum());
    }

    #[test]
    fn deterministic_mixed_operations_keep_exact_accounting() {
        const TRACKS: [PacketTrack; 5] = [
            PacketTrack::Video,
            PacketTrack::GameAudio,
            PacketTrack::VoiceAudio,
            PacketTrack::MusicAudio,
            PacketTrack::MicAudio,
        ];
        let sizes = [3usize, 5, 7, 11];
        let mut buf = CompressedRingBuffer::new(10, 40);
        for i in 0..200usize {
            let pts = (i as i64 * 3_000_000) % 30_000_000;
            let track = TRACKS[i % TRACKS.len()];
            let size = sizes[i % sizes.len()];
            buf.push(make_packet(track, pts, 1_000_000, i % 7 == 0, size));
            if i % 17 == 0 {
                buf.set_budget(10, 20 + (i % 5) * 5);
            }
            assert_eq!(buf.total_bytes(), buf.retained_byte_sum());
        }
    }
}
