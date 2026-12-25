const DIGITS: [[u16; DIGIT_H]; 10] = [
    [
        0x03F0, 0x07F8, 0x0E0C, 0x0C0E, 0x1C0E, 0x1C0E, 0x1C0E, 0x1C0E, 0x1C0E, 0x1C0E,
        0x1C0E, 0x1C0E, 0x1C0E, 0x1C0E, 0x1C0E, 0x1C0E, 0x0C0C, 0x0E1C, 0x07F8, 0x01F0,
    ],
    [
        0x0040, 0x03E0, 0x07E0, 0x07E0, 0x04E0, 0x00E0, 0x00E0, 0x00E0, 0x00E0, 0x00E0,
        0x00E0, 0x00E0, 0x00E0, 0x00E0, 0x00E0, 0x00E0, 0x00E0, 0x00E0, 0x00E0, 0x0040,
    ],
    [
        0x01F0, 0x07F8, 0x0E1C, 0x0C0C, 0x0C0E, 0x000E, 0x000E, 0x000C, 0x001C, 0x0038,
        0x0070, 0x00F0, 0x00C0, 0x01C0, 0x0380, 0x0700, 0x0600, 0x0E00, 0x1FFE, 0x0FFE,
    ],
    [
        0x01F0, 0x07F8, 0x0418, 0x0C0C, 0x000E, 0x000E, 0x000E, 0x000C, 0x00F8, 0x00F8,
        0x00F8, 0x001C, 0x000E, 0x000E, 0x000E, 0x080E, 0x1C0E, 0x0E1C, 0x07F8, 0x01F0,
    ],
    [
        0x0070, 0x00F0, 0x00E0, 0x00E0, 0x01C0, 0x0180, 0x0380, 0x0300, 0x0708, 0x0718,
        0x0E18, 0x0E18, 0x0C38, 0x1C38, 0x1FFE, 0x1FFE, 0x0018, 0x0018, 0x0008, 0x0000,
    ],
    [
        0x07FC, 0x0FFE, 0x0C00, 0x0C00, 0x0C00, 0x0C00, 0x0C00, 0x0CF0, 0x0FF8, 0x0F1C,
        0x0E0E, 0x000E, 0x000E, 0x000E, 0x000E, 0x0C0E, 0x0C0E, 0x0E0C, 0x07F8, 0x01F0,
    ],
    [
        0x0060, 0x0060, 0x00E0, 0x00E0, 0x01C0, 0x0380, 0x0380, 0x0300, 0x07F0, 0x0FF8,
        0x0FFC, 0x1C0E, 0x1C06, 0x1C0E, 0x1C0E, 0x1C0E, 0x1C0E, 0x0F3C, 0x0FF8, 0x01F0,
    ],
    [
        0x07FE, 0x0FFE, 0x0C0E, 0x0C0E, 0x0C0C, 0x0018, 0x0038, 0x0038, 0x0038, 0x0070,
        0x0070, 0x0060, 0x0040, 0x00C0, 0x0080, 0x0180, 0x0180, 0x0380, 0x0300, 0x0300,
    ],
    [
        0x01F0, 0x07F8, 0x0E1C, 0x0C0C, 0x1C0E, 0x1C0E, 0x1C0E, 0x0E0C, 0x07F8, 0x07F8,
        0x07FC, 0x0E0E, 0x1C0E, 0x1C0E, 0x1C06, 0x1C0E, 0x1C0E, 0x0E1C, 0x07F8, 0x01F0,
    ],
    [
        0x01F0, 0x07F8, 0x0E1C, 0x1C0E, 0x1C0E, 0x1806, 0x1C06, 0x1C0E, 0x1C0E, 0x07FC,
        0x07FC, 0x00F8, 0x0038, 0x0070, 0x0070, 0x00E0, 0x00E0, 0x00C0, 0x0180, 0x0300,
    ],
];
const DIGIT_W: usize = 14;
const DIGIT_H: usize = 20;

const CROP_H: f32 = 70.0;
const DIGIT_TOP: usize = 24;
const LEFT_CENTER: i32 = -135;
const RIGHT_CENTER: i32 = 140;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Score {
    pub left: u8,
    pub right: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoreChange {
    pub time_secs: f64,
    pub new_match: bool,
}

const MAX_SCORE: u8 = 30;
const MIN_MATCH: f32 = 0.6;
const MIN_LEAD: f32 = 0.04;
const SHIFT_X: i32 = 3;
const SHIFT_Y: i32 = 1;
const NUMBER_W: usize = 46;
const STROKE_WINDOW: usize = 9;

const PATCH_W: usize = NUMBER_W + 2 * SHIFT_X as usize;
const PATCH_H: usize = DIGIT_H + 2 * SHIFT_Y as usize;

pub fn read_score(bgra: &[u8], width: u32, height: u32) -> Option<Score> {
    let (w, h) = (width as usize, height as usize);
    if w < 8 || h < 8 || bgra.len() < w * h * 4 {
        return None;
    }
    Some(Score {
        left: read_number(bgra, w, h, LEFT_CENTER)?,
        right: read_number(bgra, w, h, RIGHT_CENTER)?,
    })
}

fn read_number(bgra: &[u8], w: usize, h: usize, center: i32) -> Option<u8> {
    let patch = stroke_patch(bgra, w, h, center);
    let (mut best, mut second) = ((0.0_f32, 0_u8), 0.0_f32);
    for number in 0..=MAX_SCORE {
        let quality = match_number(&patch, number);
        if quality > best.0 {
            second = best.0;
            best = (quality, number);
        } else if quality > second {
            second = quality;
        }
    }
    (best.0 >= MIN_MATCH && best.0 - second >= MIN_LEAD).then_some(best.1)
}

fn stroke_patch(bgra: &[u8], w: usize, h: usize, center: i32) -> Vec<f32> {
    let margin = STROKE_WINDOW - 1;
    let (gw, gh) = (PATCH_W + 2 * margin, PATCH_H + 2 * margin);
    let scale = h as f32 / CROP_H;
    let left = center as f32 - gw as f32 / 2.0;
    let top = DIGIT_TOP as f32 - SHIFT_Y as f32 - margin as f32;
    let whiteness = |x: usize, y: usize| {
        let i = (y.min(h - 1) * w + x.min(w - 1)) * 4;
        f32::from(bgra[i].min(bgra[i + 1]).min(bgra[i + 2]))
    };
    let mut grey = Vec::with_capacity(gw * gh);
    for gy in 0..gh {
        let y = ((top + gy as f32 + 0.5) * scale - 0.5).max(0.0);
        for gx in 0..gw {
            let x = (w as f32 / 2.0 + (left + gx as f32 + 0.5) * scale - 0.5).max(0.0);
            let (x0, y0) = (x as usize, y as usize);
            let (fx, fy) = (x - x0 as f32, y - y0 as f32);
            let upper = whiteness(x0, y0) * (1.0 - fx) + whiteness(x0 + 1, y0) * fx;
            let lower = whiteness(x0, y0 + 1) * (1.0 - fx) + whiteness(x0 + 1, y0 + 1) * fx;
            grey.push(upper * (1.0 - fy) + lower * fy);
        }
    }
    let darkest = window_fold(&grey, gw, gh, f32::min);
    let scenery = window_fold(&darkest, gw - margin, gh - margin, f32::max);
    let mut patch: Vec<f32> = (0..PATCH_W * PATCH_H)
        .map(|i| {
            let (x, y) = (i % PATCH_W, i / PATCH_W);
            grey[(y + margin) * gw + x + margin] - scenery[i]
        })
        .collect();
    let mut sorted = patch.clone();
    sorted.sort_by(f32::total_cmp);
    let cap = sorted[sorted.len() * 97 / 100];
    patch.iter_mut().for_each(|v| *v = v.min(cap));
    patch
}

fn window_fold(src: &[f32], w: usize, h: usize, fold: fn(f32, f32) -> f32) -> Vec<f32> {
    let (out_w, out_h) = (w + 1 - STROKE_WINDOW, h + 1 - STROKE_WINDOW);
    let mut out = Vec::with_capacity(out_w * out_h);
    for y in 0..out_h {
        for x in 0..out_w {
            out.push(
                (y..y + STROKE_WINDOW)
                    .flat_map(|yy| &src[yy * w + x..yy * w + x + STROKE_WINDOW])
                    .copied()
                    .reduce(fold)
                    .unwrap_or(0.0),
            );
        }
    }
    out
}

fn number_shape(number: u8) -> [[bool; NUMBER_W]; DIGIT_H] {
    let digits = [number / 10, number % 10];
    let digits = if number < 10 { &digits[1..] } else { &digits[..] };
    let left = NUMBER_W / 2 - digits.len() * DIGIT_W / 2;
    let mut shape = [[false; NUMBER_W]; DIGIT_H];
    for (i, &digit) in digits.iter().enumerate() {
        for (row, bits) in shape.iter_mut().zip(DIGITS[digit as usize]) {
            for x in 0..DIGIT_W {
                row[left + i * DIGIT_W + x] = bits >> (DIGIT_W - 1 - x) & 1 == 1;
            }
        }
    }
    shape
}

fn match_number(patch: &[f32], number: u8) -> f32 {
    let shape = number_shape(number);
    let count = (NUMBER_W * DIGIT_H) as f32;
    let ink = shape.iter().flatten().filter(|&&on| on).count() as f32;
    let shape_spread = (ink * (1.0 - ink / count)).sqrt();
    let mut best = 0.0_f32;
    for dy in 0..=2 * SHIFT_Y as usize {
        for dx in 0..=2 * SHIFT_X as usize {
            let (mut sum, mut squares, mut on_ink) = (0.0_f32, 0.0_f32, 0.0_f32);
            for (y, row) in shape.iter().enumerate() {
                let start = (y + dy) * PATCH_W + dx;
                for (&value, &on) in patch[start..start + NUMBER_W].iter().zip(row) {
                    sum += value;
                    squares += value * value;
                    if on {
                        on_ink += value;
                    }
                }
            }
            let spread = (squares - sum * sum / count).max(0.0).sqrt();
            if spread > 1.0 {
                best = best.max((on_ink - sum * ink / count) / (spread * shape_spread));
            }
        }
    }
    best
}

#[derive(Debug, Default)]
pub struct ScoreWatcher {
    current: Option<Score>,
    candidate: Option<(Score, f64)>,
}

impl ScoreWatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observe(&mut self, reading: Option<Score>, time_secs: f64) -> Option<ScoreChange> {
        let score = reading?;
        if self.current == Some(score) {
            self.candidate = None;
            return None;
        }
        match self.candidate {
            Some((candidate, first_secs)) if candidate == score => {
                self.candidate = None;
                let previous = self.current.replace(score)?;
                let swapped = previous.left == score.right && previous.right == score.left;
                (!swapped).then_some(ScoreChange {
                    time_secs: first_secs,
                    new_match: score.left + score.right < previous.left + previous.right,
                })
            }
            _ => {
                self.candidate = Some((score, time_secs));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 536;
    const H: usize = 70;

    fn score(left: u8, right: u8) -> Score {
        Score { left, right }
    }

    fn bar(score: Score, zoom: usize, background: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let mut ink = vec![false; W * H];
        for (number, center) in [(score.left, LEFT_CENTER), (score.right, RIGHT_CENTER)] {
            let text = number.to_string();
            let left = (W as i32 / 2 + center) as usize - text.len() * DIGIT_W / 2;
            for (i, digit) in text.bytes().enumerate() {
                for (y, bits) in DIGITS[usize::from(digit - b'0')].iter().enumerate() {
                    for x in 0..DIGIT_W {
                        if bits >> (DIGIT_W - 1 - x) & 1 == 1 {
                            ink[(DIGIT_TOP + y) * W + left + i * DIGIT_W + x] = true;
                        }
                    }
                }
            }
        }
        let mut img = Vec::new();
        for y in 0..H * zoom {
            for x in 0..W * zoom {
                let (x, y) = (x / zoom, y / zoom);
                let [r, g, b] = if ink[y * W + x] { [240; 3] } else { background(x, y) };
                img.extend([b, g, r, 255]);
            }
        }
        img
    }

    #[test]
    fn score_reads_the_same_over_any_scenery() {
        for expected in [score(0, 1), score(3, 6), score(7, 7), score(10, 9), score(13, 12)] {
            let dark = bar(expected, 1, |_, _| [40, 38, 36]);
            let sky = bar(expected, 1, |_, _| [205, 225, 220]);
            let edge = bar(expected, 1, |x, y| if x + y < 170 { [215; 3] } else { [30; 3] });
            for img in [dark, sky, edge] {
                assert_eq!(read_score(&img, W as u32, H as u32), Some(expected));
            }
        }
    }

    #[test]
    fn score_reads_at_4k_size() {
        let img = bar(score(12, 4), 2, |_, _| [40, 38, 36]);
        assert_eq!(read_score(&img, 2 * W as u32, 2 * H as u32), Some(score(12, 4)));
    }

    #[test]
    fn scenery_without_digits_is_not_a_score() {
        let mut img = Vec::new();
        for i in 0..W * H {
            let v = if (i % W / 5 + i / W / 7).is_multiple_of(2) { 230 } else { 30 };
            img.extend([v, v, v, 255]);
        }
        assert_eq!(read_score(&img, W as u32, H as u32), None);
        assert_eq!(read_score(&vec![90; W * H * 4], W as u32, H as u32), None);
    }

    fn changes(readings: &[Option<Score>]) -> Vec<f64> {
        let mut watcher = ScoreWatcher::new();
        readings
            .iter()
            .enumerate()
            .filter_map(|(i, &reading)| watcher.observe(reading, i as f64))
            .map(|change| change.time_secs)
            .collect()
    }

    #[test]
    fn round_ends_when_the_new_score_is_first_seen() {
        let (a, b) = (Some(score(4, 8)), Some(score(5, 8)));
        assert_eq!(changes(&[a, a, a, b, b, b]), [3.0]);
        assert_eq!(changes(&[a, a, b, None, b]), [2.0]);
    }

    #[test]
    fn one_misread_frame_is_not_a_round_end() {
        let (a, wrong) = (Some(score(4, 8)), Some(score(4, 9)));
        assert!(changes(&[a, a, wrong, a, a, None, a]).is_empty());
        assert!(changes(&[a, a, wrong, a, wrong, a]).is_empty());
    }

    #[test]
    fn round_end_hidden_behind_unreadable_frames_still_counts() {
        let (a, later) = (Some(score(4, 8)), Some(score(5, 9)));
        assert_eq!(changes(&[a, a, None, None, later, later]), [4.0]);
    }

    #[test]
    fn swapped_sides_are_not_a_round_end() {
        let (a, swapped, next) = (Some(score(7, 5)), Some(score(5, 7)), Some(score(6, 7)));
        assert_eq!(changes(&[a, a, swapped, swapped, next, next]), [4.0]);
    }
}
