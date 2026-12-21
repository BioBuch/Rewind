use rewind::ring_buffer::{CompressedRingBuffer, EncodedPacket, PacketTrack};
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

const TRACKS: [PacketTrack; 5] = [
    PacketTrack::Video,
    PacketTrack::GameAudio,
    PacketTrack::VoiceAudio,
    PacketTrack::MusicAudio,
    PacketTrack::MicAudio,
];

fn make_packet(i: usize) -> EncodedPacket {
    let track = TRACKS[i % TRACKS.len()];
    let pts = (i as i64) * (10_000_000_i64 / 260);
    let is_idr = track == PacketTrack::Video && i % (260 / 2) == 0; // ~2 fps IDR-ish, not important
    EncodedPacket {
        track,
        pts_100ns: pts,
        dts_100ns: pts,
        duration_100ns: 10_000_000 / 260,
        is_idr_keyframe: is_idr,
        data: Arc::from(vec![0u8; if track == PacketTrack::Video { 10 } else { 5 }]),
    }
}

fn run(duration_secs: u32) {
    let capacity_packets = duration_secs as usize * 260;
    let mut buf = CompressedRingBuffer::new(duration_secs, capacity_packets * 16 + 1024);
    // Fill the buffer completely.
    for i in 0..capacity_packets {
        buf.push(make_packet(i));
    }
    // Measure sustained pushes after the buffer is full.
    let measured = 2600usize.min(capacity_packets);
    let start = (capacity_packets as usize)..(capacity_packets + measured);
    let t0 = Instant::now();
    for i in start {
        buf.push(make_packet(i));
        black_box(buf.len());
    }
    let elapsed = t0.elapsed();
    let ns_per_push = elapsed.as_nanos() as f64 / measured as f64;
    println!(
        "duration={}s packets={} measured={} elapsed={:?} ns/push={:.1} pushes/s={:.0}",
        duration_secs,
        capacity_packets,
        measured,
        elapsed,
        ns_per_push,
        1_000_000_000.0 / ns_per_push
    );
}

fn main() {
    for &secs in &[30u32, 60, 300] {
        run(secs);
    }
}
