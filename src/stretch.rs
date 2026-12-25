use std::ops::Range;

const HOP: usize = 960;
const REACH: usize = 480;
const COARSE: usize = 4;

pub fn clip_speed(speed: f32) -> f32 {
    if speed > 0.0 {
        speed.clamp(0.5, 2.0)
    } else {
        1.0
    }
}

pub struct Stretcher {
    speed: f64,
    start: usize,
    hops: usize,
    follow: usize,
}

impl Stretcher {
    pub fn new(start: usize, speed: f32) -> Self {
        Self { speed: clip_speed(speed) as f64, start, hops: 0, follow: start }
    }

    pub fn position(&self) -> usize {
        self.start + ((self.hops * HOP) as f64 * self.speed).round() as usize
    }

    pub fn next(&mut self, mut read: impl FnMut(Range<usize>) -> Vec<u8>) -> Vec<u8> {
        let lead = if self.hops == 0 { 0.0 } else { HOP as f64 * (self.speed - 1.0) };
        let center = (self.position() as f64 + lead) as usize;
        let low = center.saturating_sub(REACH);
        let old = frames(&read(self.follow..self.follow + HOP));
        let area = frames(&read(low..center + REACH + HOP));
        let at = if self.hops == 0 { center - low } else { best_match(&old, &area, center - low) };
        let mut out = Vec::with_capacity(HOP * 4);
        for (i, (a, b)) in old.iter().zip(&area[at..at + HOP]).enumerate() {
            let turn = std::f32::consts::PI * (i as f32 + 0.5) / HOP as f32;
            let fade = 0.5 - 0.5 * turn.cos();
            for side in 0..2 {
                let mixed = a[side] + (b[side] - a[side]) * fade;
                out.extend_from_slice(&(mixed.round() as i16).to_le_bytes());
            }
        }
        self.follow = low + at + HOP;
        self.hops += 1;
        out
    }
}

pub fn stretch_pcm(pcm: &[u8], speed: f32) -> Vec<u8> {
    let speed = clip_speed(speed);
    if speed == 1.0 {
        return pcm.to_vec();
    }
    let mut out = Vec::new();
    stretch_parts(pcm.len(), speed, |r| pcm[r].to_vec(), |part| out.extend_from_slice(part));
    out
}

pub fn stretch_parts(
    len: usize,
    speed: f32,
    mut read: impl FnMut(Range<usize>) -> Vec<u8>,
    mut write: impl FnMut(&[u8]),
) {
    let speed = clip_speed(speed);
    let mut left = ((len / 4) as f64 / speed as f64).round() as usize * 4;
    let mut stretcher = Stretcher::new(0, speed);
    while left > 0 {
        let part = stretcher.next(|r| {
            let mut part = read((r.start * 4).min(len)..(r.end * 4).min(len));
            part.resize(r.len() * 4, 0);
            part
        });
        let part = &part[..part.len().min(left)];
        write(part);
        left -= part.len();
    }
}

fn frames(pcm: &[u8]) -> Vec<[f32; 2]> {
    pcm.as_chunks::<4>()
        .0
        .iter()
        .map(|f| [i16::from_le_bytes([f[0], f[1]]) as f32, i16::from_le_bytes([f[2], f[3]]) as f32])
        .collect()
}

fn best_match(old: &[[f32; 2]], area: &[[f32; 2]], center: usize) -> usize {
    let mono = |f: &[[f32; 2]]| f.iter().map(|s| s[0] + s[1]).collect::<Vec<f32>>();
    let (old, area) = (mono(old), mono(area));
    let last = area.len() - old.len();
    let likeness = |at: usize, step: usize| {
        let (mut both, mut own) = (0.0_f32, 1.0_f32);
        for (a, b) in old.iter().zip(&area[at..]).step_by(step) {
            both += a * b;
            own += b * b;
        }
        both / own.sqrt()
    };
    let search = |places: &mut dyn Iterator<Item = usize>, from: usize, step: usize| {
        let mut best = (likeness(from, step), from);
        for at in places {
            let score = likeness(at, step);
            if score > best.0 {
                best = (score, at);
            }
        }
        best.1
    };
    let near = search(&mut (0..=last).step_by(COARSE), center, COARSE);
    search(&mut (near.saturating_sub(COARSE - 1)..=(near + COARSE - 1).min(last)), near, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn tone(hz: f64, secs: f64) -> Vec<u8> {
        (0..(secs * RATE) as usize)
            .flat_map(|i| {
                let v = ((i as f64 * hz * std::f64::consts::TAU / RATE).sin() * 10_000.0) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect()
    }

    fn left(pcm: &[u8]) -> Vec<f32> {
        frames(pcm).iter().map(|f| f[0]).collect()
    }

    fn pitch(samples: &[f32]) -> f64 {
        let ups = samples.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        ups as f64 * RATE / samples.len() as f64
    }

    #[test]
    fn every_speed_changes_the_length_and_keeps_the_pitch() {
        for speed in [0.5_f32, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0] {
            for hz in [80.0, 220.0, 1000.0] {
                let out = stretch_pcm(&tone(hz, 4.0), speed);
                let secs = out.len() as f64 / 4.0 / RATE;
                assert!((secs - 4.0 / speed as f64).abs() < 0.001, "{speed}x lasts {secs}");
                let samples = left(&out);
                let middle = &samples[4_800..samples.len() - 4_800];
                let found = pitch(middle);
                assert!((found - hz).abs() < hz * 0.02 + 1.0, "{hz} Hz became {found} at {speed}x");
                let steepest = middle.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max) as f64;
                let natural = 10_000.0 * hz * std::f64::consts::TAU / RATE;
                assert!(steepest < natural * 1.3 + 2.0, "click at {speed}x, {hz} Hz: {steepest} against {natural}");
                let level = (middle.iter().map(|v| v * v).sum::<f32>() / middle.len() as f32).sqrt();
                assert!((level - 7_071.0).abs() < 400.0, "loudness {level} at {speed}x, {hz} Hz");
            }
        }
    }

    #[test]
    fn a_sound_stays_with_its_picture() {
        let mut pcm = vec![0_u8; 48_000 * 4 * 4];
        let burst = tone(500.0, 0.4);
        pcm[48_000 * 4 * 2..48_000 * 4 * 2 + burst.len()].copy_from_slice(&burst);
        for speed in [0.5_f32, 0.75, 1.5, 2.0] {
            let samples = left(&stretch_pcm(&pcm, speed));
            let loud = |v: &f32| v.abs() > 5_000.0;
            let first = samples.iter().position(loud).unwrap();
            let last = samples.iter().rposition(loud).unwrap();
            let middle = (first + last) as f64 / 2.0 / RATE;
            assert!((middle - 2.2 / speed as f64).abs() < 0.012, "{speed}x: middle at {middle}");
        }
    }

    #[test]
    fn odd_speeds_and_empty_sound_are_harmless() {
        assert_eq!([0.0, f32::NAN, -1.0, 9.0, 0.1].map(clip_speed), [1.0, 1.0, 1.0, 2.0, 0.5]);
        assert!(stretch_pcm(&[], 2.0).is_empty());
        assert!(stretch_pcm(&vec![0; 48_000 * 4], 0.5).iter().all(|b| *b == 0));
    }
}
