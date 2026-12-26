pub const LEAD_SECS: f64 = 15.0;
pub const SETTLE_SECS: f64 = 1.0;
pub const RETENTION_SECS: f64 = 180.0;
pub const REMEMBER_ROW_SECS: f64 = 2.0;
pub const ROW_LIFETIME_SECS: f64 = 5.2;
pub const SOUND_DEDUP_SECS: f64 = 1.0;

const ROW_HAMMING_MAX: u32 = 8;
const ROW_OCCLUDED_HAMMING_MAX: u32 = 3;
const ROW_SHIFT_MAX: u32 = 8;
const ROW_SHIFT_GAP_SECS: f64 = 0.5;
const KILLER_STRIP: (f32, f32) = (75.0, 155.0);
const SIG_CELLS_X: usize = 16;
const SIG_CELLS_Y: usize = 4;
const SIG_LEFT: f32 = 0.22;
const SIG_RIGHT: f32 = 0.02;
const SAVE_RETRY_SECS: f64 = 2.0;
const MAX_SAVE_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnKillRow {
    pub bits: u64,
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KillEvent {
    pub first_seen_secs: f64,
    pub signature: u64,
}

#[derive(Debug)]
struct TrackedRow {
    id: u64,
    bits: u64,
    x: u32,
    y: u32,
    first_seen_secs: f64,
    last_seen_secs: f64,
    reappeared_secs: Option<f64>,
    sightings: u32,
}

#[derive(Debug)]
pub struct ValorantKillTracker {
    required_frames: u32,
    remember_secs: f64,
    tracked: Vec<TrackedRow>,
    next_id: u64,
}

impl Default for ValorantKillTracker {
    fn default() -> Self {
        Self::new(2)
    }
}

impl ValorantKillTracker {
    pub fn new(required_frames: u32) -> Self {
        Self {
            required_frames: required_frames.max(1),
            remember_secs: REMEMBER_ROW_SECS,
            tracked: Vec::new(),
            next_id: 1,
        }
    }

    pub fn reset_match(&mut self) {
        self.tracked.clear();
        self.next_id = 1;
    }

    pub fn skip_time(&mut self, secs: f64) {
        for row in &mut self.tracked {
            row.last_seen_secs += secs;
        }
    }

    pub fn process_feed_crop(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        frame_height: u32,
        timestamp_secs: f64,
    ) -> Vec<KillEvent> {
        let rows = analyze_feed_region(bgra, width, height, frame_height);
        self.process_rows(&rows, timestamp_secs)
    }

    pub fn process_rows(&mut self, rows: &[OwnKillRow], timestamp_secs: f64) -> Vec<KillEvent> {
        let remember_secs = self.remember_secs;
        self.tracked.retain(|row| {
            timestamp_secs - row.last_seen_secs <= remember_secs
                || timestamp_secs - row.first_seen_secs <= ROW_LIFETIME_SECS
        });

        let mut events = Vec::new();
        let mut taken = vec![false; self.tracked.len()];
        for row in rows {
            let nearest = (0..taken.len())
                .filter(|&i| !taken[i])
                .filter_map(|i| {
                    let known = &self.tracked[i];
                    let gap = timestamp_secs - known.last_seen_secs;
                    let distance = (known.bits ^ row.bits).count_ones();
                    let looks_different = distance > ROW_HAMMING_MAX;
                    let same_place = gap <= ROW_SHIFT_GAP_SECS
                        && known.x.abs_diff(row.x) <= ROW_SHIFT_MAX
                        && row.y <= known.y + ROW_SHIFT_MAX;
                    let matched = if gap <= remember_secs {
                        !looks_different || same_place
                    } else {
                        distance <= ROW_OCCLUDED_HAMMING_MAX
                            && known.x.abs_diff(row.x) <= ROW_SHIFT_MAX
                            && row.y <= known.y + ROW_SHIFT_MAX
                    };
                    matched.then(|| (looks_different, known.y.abs_diff(row.y), distance, i))
                })
                .min();
            let index = match nearest {
                Some((.., index)) => {
                    taken[index] = true;
                    index
                }
                None => {
                    self.tracked.push(TrackedRow {
                        id: self.next_id,
                        bits: row.bits,
                        x: row.x,
                        y: row.y,
                        first_seen_secs: timestamp_secs,
                        last_seen_secs: timestamp_secs,
                        reappeared_secs: None,
                        sightings: 0,
                    });
                    self.next_id += 1;
                    self.tracked.len() - 1
                }
            };
            let tracked = &mut self.tracked[index];
            tracked.bits = row.bits;
            tracked.x = row.x;
            tracked.y = row.y;
            if timestamp_secs - tracked.last_seen_secs > remember_secs {
                tracked.reappeared_secs = Some(timestamp_secs);
            }
            tracked.last_seen_secs = timestamp_secs;
            if timestamp_secs - tracked.first_seen_secs > ROW_LIFETIME_SECS {
                if let Some(back) = tracked.reappeared_secs.take() {
                    tracked.id = self.next_id;
                    self.next_id += 1;
                    tracked.first_seen_secs = back;
                    tracked.sightings = self.required_frames - 1;
                }
            }
            tracked.sightings += 1;
            if tracked.sightings == self.required_frames {
                events.push(KillEvent {
                    first_seen_secs: tracked.first_seen_secs,
                    signature: tracked.id,
                });
            }
        }
        events.sort_by(|a, b| {
            a.first_seen_secs
                .total_cmp(&b.first_seen_secs)
                .then(a.signature.cmp(&b.signature))
        });
        events
    }
}

fn pixel(bgra: &[u8], width: usize, x: usize, y: usize) -> (i32, i32, i32) {
    let off = (y * width + x) * 4;
    (
        i32::from(bgra[off + 2]),
        i32::from(bgra[off + 1]),
        i32::from(bgra[off]),
    )
}

fn is_own_yellow(r: i32, g: i32, b: i32) -> bool {
    r >= 175 && g >= 175 && b <= 175 && r - b >= 45 && g - b >= 45 && (r - g).abs() <= 35
}

fn is_bright_own_yellow(r: i32, g: i32, b: i32) -> bool {
    r >= 215 && g >= 225 && b <= 155 && r - b >= 80 && g - b >= 90 && (r - g).abs() <= 30
}

fn is_teal(r: i32, g: i32, b: i32) -> bool {
    g >= 115 && g >= r + 25 && b >= 60 && g >= b
}

fn is_red(r: i32, g: i32, b: i32) -> bool {
    r >= 150 && r >= g + 60 && r >= b + 45
}

fn is_white(r: i32, g: i32, b: i32) -> bool {
    r >= 165 && g >= 165 && b >= 165
}

fn collect_bar_bands(
    teal_counts: &[u16],
    rred_counts: &[u16],
    min_teal: u16,
    min_rred: u16,
    min_h: usize,
    max_h: usize,
    max_bridge: usize,
) -> Vec<(usize, usize)> {
    let h = teal_counts.len();
    let mut raw: Vec<(usize, usize)> = Vec::new();
    let mut y = 0;
    while y < h {
        if teal_counts[y] >= min_teal && rred_counts[y] >= min_rred {
            let y0 = y;
            let mut y1 = y;
            y += 1;
            while y < h {
                if teal_counts[y] >= min_teal && rred_counts[y] >= min_rred {
                    y1 = y;
                    y += 1;
                } else {
                    let mut gap_end = y;
                    while gap_end < h
                        && gap_end - y1 <= max_bridge
                        && teal_counts[gap_end] >= min_teal
                        && rred_counts[gap_end] < min_rred
                    {
                        gap_end += 1;
                    }
                    if gap_end < h
                        && gap_end - y1 <= max_bridge + 1
                        && teal_counts[gap_end] >= min_teal
                        && rred_counts[gap_end] >= min_rred
                    {
                        y1 = gap_end;
                        y = gap_end + 1;
                    } else {
                        break;
                    }
                }
            }
            if y1 - y0 + 1 >= min_h {
                raw.push((y0, y1));
            }
        } else {
            y += 1;
        }
    }

    let row_score = |yy: usize| -> (u16, u32) {
        (
            teal_counts[yy].min(rred_counts[yy]),
            u32::from(teal_counts[yy]) + u32::from(rred_counts[yy]),
        )
    };
    let mut out = Vec::with_capacity(raw.len());
    let mut stack = raw;
    while let Some((mut y0, mut y1)) = stack.pop() {
        let bh = y1 - y0 + 1;
        if bh <= max_h {
            if bh >= min_h {
                out.push((y0, y1));
            }
            continue;
        }
        if bh < min_h * 2 {
            while y1 - y0 + 1 > max_h {
                if row_score(y0) <= row_score(y1) {
                    y0 += 1;
                } else {
                    y1 -= 1;
                }
            }
            out.push((y0, y1));
            continue;
        }
        let split = (y0 + min_h..=y1 - min_h).min_by_key(|&yy| row_score(yy));
        if let Some(mid) = split {
            if mid > y0 {
                stack.push((y0, mid - 1));
            }
            if mid < y1 {
                stack.push((mid + 1, y1));
            }
        }
    }
    out.sort_by_key(|&(y0, _)| y0);
    out
}

fn find_yellow_left_x(
    col_counts: &[u16],
    col_min_y: &[u16],
    col_max_y: &[u16],
    search_end: usize,
    min_piece_h: u16,
    min_h: usize,
    min_area: usize,
    max_cluster_span: usize,
) -> Option<(usize, u16, u16)> {
    let mut end = search_end.min(col_counts.len());
    while let Some(right_col) = col_counts[..end].iter().rposition(|&c| c >= min_piece_h) {
        let left_limit = right_col.saturating_sub(max_cluster_span);
        let mut left_col = right_col;
        for x in (left_limit..right_col).rev() {
            if col_counts[x] >= min_piece_h {
                left_col = x;
            }
        }
        let mut cluster_area = 0_usize;
        let mut span_min_y = u16::MAX;
        let mut span_max_y = 0_u16;
        for x in left_col..=right_col {
            if col_counts[x] > 0 {
                cluster_area += usize::from(col_counts[x]);
                span_min_y = span_min_y.min(col_min_y[x]);
                span_max_y = span_max_y.max(col_max_y[x]);
            }
        }
        let span_h = if span_min_y <= span_max_y {
            usize::from(span_max_y - span_min_y) + 1
        } else {
            0
        };
        let outline_end = (left_col + max_cluster_span)
            .min(search_end)
            .min(col_counts.len());
        cluster_area += col_counts[(right_col + 1).min(outline_end)..outline_end]
            .iter()
            .map(|&c| usize::from(c))
            .sum::<usize>();
        if cluster_area >= min_area && span_h >= min_h {
            return Some((left_col, span_min_y, span_max_y));
        }
        end = left_col;
    }
    None
}

pub fn analyze_feed_region(
    bgra: &[u8],
    width: u32,
    height: u32,
    frame_height: u32,
) -> Vec<OwnKillRow> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || bgra.len() < w * h * 4 {
        return Vec::new();
    }
    let frame_h = frame_height.max(2) as f32;
    let scale = frame_h / 1080.0;
    let min_h = (28.0 * scale).round().max(4.0) as usize;
    let max_h = (40.0 * scale).round().max(6.0) as usize;
    let min_area = ((150.0 * scale * scale).round() as usize).max(16);
    let min_piece_h = (12.0 * scale).round().max(3.0) as u16;
    let min_row_teal = (10.0 * scale).round().max(2.0) as u16;
    let min_row_rred = (7.0 * scale).round().max(2.0) as u16;
    let max_bridge = (3.0 * scale).round().max(2.0) as usize;
    let max_cluster_span = (65.0 * scale).round().max(12.0) as usize;
    let right_half = w / 2;

    let mut teal_counts = vec![0_u16; h];
    let mut rred_counts = vec![0_u16; h];
    let mut active_lines = 0_usize;
    for y in 0..h {
        let row_off = y * w * 4;
        let mut t = 0_u16;
        let mut rr = 0_u16;
        let mut x = 0;
        while x < w {
            let off = row_off + x * 4;
            let b = i32::from(bgra[off]);
            let g = i32::from(bgra[off + 1]);
            let r = i32::from(bgra[off + 2]);
            if is_teal(r, g, b) {
                t += 1;
            } else if x >= right_half && is_red(r, g, b) {
                rr += 1;
            }
            x += 2;
        }
        teal_counts[y] = t;
        rred_counts[y] = rr;
        if t >= min_row_teal && rr >= min_row_rred {
            active_lines += 1;
        }
    }
    if active_lines < min_h.saturating_sub(max_bridge) {
        return Vec::new();
    }

    let bands = collect_bar_bands(
        &teal_counts,
        &rred_counts,
        min_row_teal,
        min_row_rred,
        min_h,
        max_h,
        max_bridge,
    );
    if bands.is_empty() {
        return Vec::new();
    }

    let mut col_bright_yellow = vec![0_u16; w];
    let mut col_bright_min_y = vec![u16::MAX; w];
    let mut col_bright_max_y = vec![0_u16; w];
    let mut col_yellow = vec![0_u16; w];
    let mut col_yellow_min_y = vec![u16::MAX; w];
    let mut col_yellow_max_y = vec![0_u16; w];
    let mut col_teal = vec![0_u16; w];
    let mut col_red = vec![0_u16; w];
    let mut col_strip_red = vec![0_u16; w];
    let max_yellow_x = w.saturating_sub(((0.18 * frame_h).round() as usize).min(w * 35 / 100));
    let pad = (3.0 * scale).round().max(1.0) as usize;
    let mut rows = Vec::new();

    for (row_y0, row_y1) in bands {
        let row_h = row_y1 - row_y0 + 1;
        col_bright_yellow.fill(0);
        col_bright_min_y.fill(u16::MAX);
        col_bright_max_y.fill(0);
        col_yellow.fill(0);
        col_yellow_min_y.fill(u16::MAX);
        col_yellow_max_y.fill(0);
        col_teal.fill(0);
        col_red.fill(0);
        col_strip_red.fill(0);

        for y in row_y0..=row_y1 {
            let ry = (y - row_y0) as u16;
            let row_off = y * w * 4;
            for x in 0..w {
                let off = row_off + x * 4;
                let b = i32::from(bgra[off]);
                let g = i32::from(bgra[off + 1]);
                let r = i32::from(bgra[off + 2]);
                if is_own_yellow(r, g, b) {
                    col_yellow[x] += 1;
                    col_yellow_min_y[x] = col_yellow_min_y[x].min(ry);
                    col_yellow_max_y[x] = col_yellow_max_y[x].max(ry);
                    if is_bright_own_yellow(r, g, b) {
                        col_bright_yellow[x] += 1;
                        col_bright_min_y[x] = col_bright_min_y[x].min(ry);
                        col_bright_max_y[x] = col_bright_max_y[x].max(ry);
                    }
                }
                if is_teal(r, g, b) {
                    col_teal[x] += 1;
                }
                if is_red(r, g, b) {
                    col_red[x] += 1;
                }
                if r > g + 40 {
                    col_strip_red[x] += 1;
                }
            }
        }

        let teal_col_min = (row_h / 3).max(2) as u16;
        let Some(teal_right_x) = col_teal.iter().rposition(|&c| c >= teal_col_min) else {
            continue;
        };
        let search_end = teal_right_x.min(max_yellow_x);
        let continues = |x: usize, min_y: u16, max_y: u16, is_yellow: fn(i32, i32, i32) -> bool| {
            let above = (row_y0 + usize::from(min_y)).checked_sub(pad);
            let below = Some(row_y0 + usize::from(max_y) + pad).filter(|&y| y < h);
            above.into_iter().chain(below).any(|y| {
                (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|x| {
                    let (r, g, b) = pixel(bgra, w, x, y);
                    is_yellow(r, g, b)
                })
            })
        };
        for x in 0..search_end {
            if col_bright_yellow[x] > 0
                && continues(x, col_bright_min_y[x], col_bright_max_y[x], is_bright_own_yellow)
            {
                col_bright_yellow[x] = 0;
            }
            if col_yellow[x] > 0
                && continues(x, col_yellow_min_y[x], col_yellow_max_y[x], is_own_yellow)
            {
                col_yellow[x] = 0;
            }
        }
        let Some((yellow_min_x, span_min_y, span_max_y)) = find_yellow_left_x(
            &col_bright_yellow,
            &col_bright_min_y,
            &col_bright_max_y,
            search_end,
            min_piece_h,
            min_h,
            min_area,
            max_cluster_span,
        )
        .or_else(|| {
            find_yellow_left_x(
                &col_yellow,
                &col_yellow_min_y,
                &col_yellow_max_y,
                search_end,
                min_piece_h,
                min_h,
                min_area,
                max_cluster_span,
            )
        }) else {
            continue;
        };

        let row_x0 = yellow_min_x.saturating_sub((2.0 * scale).round() as usize);
        let wanted_w = (0.38 * frame_h).round() as usize;
        if wanted_w < (0.20 * frame_h) as usize || row_x0 >= w {
            continue;
        }
        let row_w = wanted_w.min(w - row_x0);
        if row_y0 + row_h > h {
            continue;
        }
        let strip_x0 = (yellow_min_x + (KILLER_STRIP.0 * scale) as usize).min(w);
        let strip_x1 = (yellow_min_x + (KILLER_STRIP.1 * scale) as usize).min(w);
        let strip_red: usize = col_strip_red[strip_x0..strip_x1]
            .iter()
            .map(|&c| usize::from(c))
            .sum();
        if strip_red * 100 >= (strip_x1 - strip_x0) * row_h * 35 {
            continue;
        }

        let row_pixels = row_w * row_h;
        let right_start = row_x0 + row_w * 60 / 100;
        let right_end = row_x0 + row_w;
        let right_pixels = right_end.saturating_sub(right_start) * row_h;
        let teal: usize = col_teal[row_x0..right_end]
            .iter()
            .map(|&c| usize::from(c))
            .sum();
        let red: usize = col_red[row_x0..right_end]
            .iter()
            .map(|&c| usize::from(c))
            .sum();
        let right_red: usize = col_red[right_start..right_end]
            .iter()
            .map(|&c| usize::from(c))
            .sum();
        if row_pixels == 0
            || teal * 100 < row_pixels * 5
            || red * 100 < row_pixels * 2
            || right_pixels == 0
            || right_red * 100 < right_pixels * 4
        {
            continue;
        }

        let sig_y0 = row_y0 + usize::from(span_min_y);
        let sig_h = usize::from(span_max_y - span_min_y) + 1;
        if sig_y0 + sig_h > h {
            continue;
        }
        let sig_x0 = w.saturating_sub((SIG_LEFT * frame_h) as usize);
        let sig_x1 = w.saturating_sub((SIG_RIGHT * frame_h) as usize);
        if sig_x1 <= sig_x0 {
            continue;
        }
        let mut bits = 0_u64;
        let mut bit_index = 0_u32;
        let mut white_total = 0_u32;
        for gy in 0..SIG_CELLS_Y {
            let cy0 = sig_y0 + sig_h * gy / SIG_CELLS_Y;
            let cy1 = sig_y0 + sig_h * (gy + 1) / SIG_CELLS_Y;
            for gx in 0..SIG_CELLS_X {
                let cx0 = sig_x0 + (sig_x1 - sig_x0) * gx / SIG_CELLS_X;
                let cx1 = sig_x0 + (sig_x1 - sig_x0) * (gx + 1) / SIG_CELLS_X;
                let mut white = 0_u32;
                let mut total = 0_u32;
                for y in cy0..cy1 {
                    for x in cx0..cx1 {
                        let (r, g, b) = pixel(bgra, w, x, y);
                        total += 1;
                        if is_white(r, g, b) {
                            white += 1;
                            white_total += 1;
                        }
                    }
                }
                if total > 0 && white * 100 >= total * 8 {
                    bits |= 1_u64 << bit_index;
                }
                bit_index += 1;
            }
        }
        if white_total < 12 {
            continue;
        }
        rows.push(OwnKillRow {
            bits,
            x: (row_x0 as f32 / scale).round() as u32,
            y: (sig_y0 as f32 / scale).round() as u32,
        });
    }
    rows.sort_by_key(|row| row.y);
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillSource {
    Screen,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveReason {
    RoundEnd,
    MissedRoundEnd,
    MatchEnd,
    FightEnd,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RoundAction {
    KillRecorded {
        time_secs: f64,
        round_kills: u32,
        game_kills: u32,
        source: KillSource,
    },
    RoundEnded {
        time_secs: f64,
        kills: u32,
    },
    SaveClip {
        request_id: u64,
        clip_start_secs: f64,
        clip_end_secs: f64,
        round_kills: u32,
        game_kills: u32,
        reason: SaveReason,
    },
    Warning(String),
}

#[derive(Debug, Clone)]
struct PendingRoundEnd {
    detected_secs: f64,
    due_secs: f64,
}

#[derive(Debug, Clone)]
struct PendingSave {
    request_id: u64,
    clip_start_secs: f64,
    clip_end_secs: f64,
    round_kills: u32,
    game_kills: u32,
    reason: SaveReason,
    next_attempt_secs: f64,
    failed_attempts: u32,
}

#[derive(Debug)]
pub struct ValorantRoundTracker {
    lead_secs: f64,
    settle_secs: f64,
    retention_secs: f64,
    sound_dedup_secs: f64,
    screen_healthy: bool,
    round_kills: u32,
    game_kills: u32,
    first_kill_secs: Option<f64>,
    last_screen_kill_secs: Option<f64>,
    last_audio_counted_secs: Option<f64>,
    pending_round_end: Option<PendingRoundEnd>,
    pending_save: Option<PendingSave>,
    kills_after_save: u32,
    first_kill_after_save_secs: Option<f64>,
    next_request_id: u64,
}

impl Default for ValorantRoundTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ValorantRoundTracker {
    pub fn new() -> Self {
        Self {
            lead_secs: LEAD_SECS,
            settle_secs: SETTLE_SECS,
            retention_secs: RETENTION_SECS,
            sound_dedup_secs: SOUND_DEDUP_SECS,
            screen_healthy: true,
            round_kills: 0,
            game_kills: 0,
            first_kill_secs: None,
            last_screen_kill_secs: None,
            last_audio_counted_secs: None,
            pending_round_end: None,
            pending_save: None,
            kills_after_save: 0,
            first_kill_after_save_secs: None,
            next_request_id: 1,
        }
    }

    pub fn with_retention_secs(mut self, retention_secs: f64) -> Self {
        self.retention_secs = retention_secs.max(self.lead_secs + self.settle_secs + 1.0);
        self
    }

    pub fn round_kills(&self) -> u32 {
        self.round_kills
    }

    pub fn game_kills(&self) -> u32 {
        self.game_kills
    }

    pub fn set_screen_healthy(&mut self, healthy: bool) {
        self.screen_healthy = healthy;
    }

    fn missed_save_deadline(&self, first_kill_secs: f64) -> f64 {
        first_kill_secs + (self.retention_secs - self.lead_secs - 1.0).max(1.0)
    }

    pub fn next_tick_secs(&self) -> Option<f64> {
        let mut next: Option<f64> = None;
        let mut consider = |value: f64| {
            if value.is_finite() {
                next = Some(next.map_or(value, |cur| cur.min(value)));
            }
        };
        if let Some(pending) = &self.pending_round_end {
            consider(pending.due_secs);
        }
        if let Some(save) = &self.pending_save {
            consider(save.next_attempt_secs);
        }
        if self.pending_round_end.is_none()
            && self.pending_save.is_none()
            && self.round_kills > 0
        {
            if let Some(first) = self.first_kill_secs {
                consider(self.missed_save_deadline(first));
            }
        }
        next
    }

    pub fn on_kill(&mut self, time_secs: f64, source: KillSource) -> Vec<RoundAction> {
        match source {
            KillSource::Audio => {
                if self.screen_healthy {
                    return Vec::new();
                }
                if self
                    .last_screen_kill_secs
                    .is_some_and(|t| time_secs >= t && time_secs - t < self.sound_dedup_secs)
                {
                    return Vec::new();
                }
                if self
                    .last_audio_counted_secs
                    .is_some_and(|t| time_secs - t < 0.25)
                {
                    return Vec::new();
                }
                self.last_audio_counted_secs = Some(time_secs);
                self.count_kill(time_secs, source)
            }
            KillSource::Screen => {
                self.last_screen_kill_secs = Some(time_secs);
                if self
                    .last_audio_counted_secs
                    .is_some_and(|t| time_secs >= t && time_secs - t < self.sound_dedup_secs)
                {
                    return Vec::new();
                }
                self.count_kill(time_secs, source)
            }
        }
    }

    fn count_kill(&mut self, time_secs: f64, source: KillSource) -> Vec<RoundAction> {
        self.round_kills += 1;
        self.game_kills += 1;
        if self.first_kill_secs.is_none() {
            self.first_kill_secs = Some(time_secs);
        }
        if self.pending_save.is_some() {
            self.kills_after_save += 1;
            self.first_kill_after_save_secs.get_or_insert(time_secs);
        }
        vec![RoundAction::KillRecorded {
            time_secs,
            round_kills: self.round_kills,
            game_kills: self.game_kills,
            source,
        }]
    }

    pub fn on_score_change(&mut self, time_secs: f64) -> Vec<RoundAction> {
        if self.pending_round_end.is_some() || self.pending_save.is_some() {
            return Vec::new();
        }
        self.pending_round_end = Some(PendingRoundEnd {
            detected_secs: time_secs,
            due_secs: time_secs + self.settle_secs,
        });
        Vec::new()
    }

    fn reset_round_state(&mut self) {
        self.round_kills = 0;
        self.first_kill_secs = None;
        self.kills_after_save = 0;
        self.first_kill_after_save_secs = None;
        self.pending_round_end = None;
    }

    fn new_save(
        &mut self,
        clip_start_secs: f64,
        clip_end_secs: f64,
        round_kills: u32,
        game_kills: u32,
        reason: SaveReason,
    ) -> (PendingSave, RoundAction) {
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        let save = PendingSave {
            request_id,
            clip_start_secs,
            clip_end_secs,
            round_kills,
            game_kills,
            reason,
            next_attempt_secs: f64::INFINITY,
            failed_attempts: 0,
        };
        let action = RoundAction::SaveClip {
            request_id,
            clip_start_secs,
            clip_end_secs,
            round_kills,
            game_kills,
            reason,
        };
        (save, action)
    }

    pub fn tick(&mut self, now_secs: f64) -> Vec<RoundAction> {
        let mut actions = Vec::new();

        if let Some(pending) = self.pending_round_end.clone() {
            if now_secs + 1e-9 >= pending.due_secs {
                self.pending_round_end = None;
                let kills = self.round_kills;
                actions.push(RoundAction::RoundEnded {
                    time_secs: pending.detected_secs,
                    kills,
                });
                if kills > 0 {
                    let first = self.first_kill_secs.unwrap_or(pending.due_secs);
                    let (save, action) = self.new_save(
                        first - self.lead_secs,
                        pending.due_secs,
                        kills,
                        self.game_kills,
                        SaveReason::RoundEnd,
                    );
                    self.pending_save = Some(save);
                    actions.push(action);
                } else {
                    self.round_kills = 0;
                    self.first_kill_secs = None;
                }
                return actions;
            }
        }

        if let Some(save) = self.pending_save.clone() {
            if now_secs + 1e-9 >= save.next_attempt_secs {
                let (pending, action) = self.new_save_with_id(save);
                self.pending_save = Some(pending);
                actions.push(action);
            }
            return actions;
        }

        if self.pending_round_end.is_none()
            && self.pending_save.is_none()
            && self.round_kills > 0
        {
            if let Some(first) = self.first_kill_secs {
                let deadline = self.missed_save_deadline(first);
                if now_secs + 1e-9 >= deadline {
                    actions.push(RoundAction::Warning(format!(
                        "Round end missed; saving before the buffer loses the first kill (first kill {:.1}s, now {:.1}s)",
                        first, now_secs
                    )));
                    let kills = self.round_kills;
                    let (save, action) = self.new_save(
                        first - self.lead_secs,
                        now_secs,
                        kills,
                        self.game_kills,
                        SaveReason::MissedRoundEnd,
                    );
                    self.pending_save = Some(save);
                    actions.push(action);
                }
            }
        }
        actions
    }

    fn new_save_with_id(&mut self, mut save: PendingSave) -> (PendingSave, RoundAction) {
        save.next_attempt_secs = f64::INFINITY;
        let action = RoundAction::SaveClip {
            request_id: save.request_id,
            clip_start_secs: save.clip_start_secs,
            clip_end_secs: save.clip_end_secs,
            round_kills: save.round_kills,
            game_kills: save.game_kills,
            reason: save.reason,
        };
        (save, action)
    }

    pub fn on_save_result(
        &mut self,
        request_id: u64,
        success: bool,
        now_secs: f64,
    ) -> Vec<RoundAction> {
        let Some(save) = self.pending_save.clone() else {
            return Vec::new();
        };
        if save.request_id != request_id {
            return Vec::new();
        }
        let gives_up = !success && save.failed_attempts + 1 >= MAX_SAVE_ATTEMPTS;
        if success || gives_up {
            self.pending_save = None;
            self.round_kills = std::mem::take(&mut self.kills_after_save);
            self.first_kill_secs = self.first_kill_after_save_secs.take();
            self.pending_round_end = None;
            if gives_up {
                vec![RoundAction::Warning(format!(
                    "Round clip with {} kill(s) could not be saved",
                    save.round_kills
                ))]
            } else {
                Vec::new()
            }
        } else {
            let mut retry = save;
            retry.failed_attempts += 1;
            retry.next_attempt_secs = now_secs + SAVE_RETRY_SECS;
            self.pending_save = Some(retry);
            Vec::new()
        }
    }

    pub fn end_fight(&mut self, clip_end_secs: f64) -> Vec<RoundAction> {
        if self.pending_save.is_some() || self.round_kills == 0 {
            return Vec::new();
        }
        let first = self.first_kill_secs.unwrap_or(clip_end_secs);
        let kills = self.round_kills;
        let (save, action) = self.new_save(
            first - self.lead_secs,
            clip_end_secs,
            kills,
            kills,
            SaveReason::FightEnd,
        );
        self.pending_save = Some(save);
        self.reset_round_state();
        self.game_kills = 0;
        vec![action]
    }

    pub fn on_match_end(&mut self, now_secs: f64) -> Vec<RoundAction> {
        let mut actions = self.tick(now_secs);
        if self.pending_save.is_none() && self.round_kills > 0 {
            let first = self.first_kill_secs.unwrap_or(now_secs);
            let kills = self.round_kills;
            let (save, action) = self.new_save(
                first - self.lead_secs,
                now_secs,
                kills,
                self.game_kills,
                SaveReason::MatchEnd,
            );
            self.pending_save = Some(save);
            actions.push(action);
        }
        self.pending_round_end = None;
        self.reset_round_state();
        self.game_kills = 0;
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CROP_W: usize = 538;
    const CROP_H: usize = 378;
    const FRAME_H: u32 = 1080;
    const ROW_W: usize = 410;
    const ROW_H: usize = 34;

    fn bgra(px: [u8; 3]) -> [u8; 4] {
        [px[2], px[1], px[0], 255]
    }

    fn fill_rect(img: &mut [u8], x: usize, y: usize, w: usize, h: usize, color: [u8; 4]) {
        for yy in y..(y + h).min(CROP_H) {
            for xx in x..(x + w).min(CROP_W) {
                let off = (yy * CROP_W + xx) * 4;
                img[off..off + 4].copy_from_slice(&color);
            }
        }
    }

    fn own_row_image(seed: u64) -> Vec<u8> {
        let mut img = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut img, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        fill_rect(&mut img, 100, 100, ROW_W, ROW_H, bgra([100, 171, 162]));
        fill_rect(&mut img, 100, 100, 22, ROW_H, bgra([228, 233, 120]));
        fill_rect(&mut img, 400, 100, 60, ROW_H, bgra([240, 90, 90]));
        let sig_x0 = 100 + (ROW_W as f32 * 0.42) as usize;
        let sig_x1 = 100 + (ROW_W as f32 * 0.86) as usize;
        let mut bit_index = 0_u32;
        for gy in 0..SIG_CELLS_Y {
            let cy0 = 100 + ROW_H * gy / SIG_CELLS_Y;
            let cy1 = 100 + ROW_H * (gy + 1) / SIG_CELLS_Y;
            for gx in 0..SIG_CELLS_X {
                let cx0 = sig_x0 + (sig_x1 - sig_x0) * gx / SIG_CELLS_X;
                let cx1 = sig_x0 + (sig_x1 - sig_x0) * (gx + 1) / SIG_CELLS_X;
                if (seed >> bit_index) & 1 == 1 {
                    fill_rect(
                        &mut img,
                        cx0 + 1,
                        cy0 + 1,
                        (cx1 - cx0).saturating_sub(2).max(1),
                        (cy1 - cy0).saturating_sub(2).max(1),
                        bgra([235, 235, 235]),
                    );
                }
                bit_index += 1;
            }
        }
        img
    }

    fn paste_row(img: &mut [u8], row_seed: u64, target_y: usize) {
        let row = own_row_image(row_seed);
        for y in 0..ROW_H {
            for x in 0..CROP_W {
                let src = ((100 + y) * CROP_W + x) * 4;
                let dst = ((target_y + y) * CROP_W + x) * 4;
                img[dst..dst + 4].copy_from_slice(&row[src..src + 4]);
            }
        }
    }

    fn two_rows_image(seed_a: u64, y_a: usize, seed_b: Option<(u64, usize)>) -> Vec<u8> {
        let mut img = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut img, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        paste_row(&mut img, seed_a, y_a);
        if let Some((seed_b, y_b)) = seed_b {
            paste_row(&mut img, seed_b, y_b);
        }
        img
    }

    const SEED_A: u64 = 0xFFFF_0000_FFFF_0000;
    const SEED_B: u64 = 0x00FF_FF00_00FF_FF00;

    #[test]
    fn analyze_feed_region_finds_only_own_kill_rows() {
        let img = two_rows_image(SEED_A, 80, Some((SEED_B, 150)));
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].bits, rows[1].bits);

        let mut teammate = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut teammate, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        fill_rect(&mut teammate, 100, 100, ROW_W, ROW_H, bgra([100, 171, 162]));
        fill_rect(&mut teammate, 400, 100, 60, ROW_H, bgra([240, 90, 90]));
        fill_rect(&mut teammate, 180, 105, 60, 24, bgra([235, 235, 235]));
        assert!(analyze_feed_region(&teammate, CROP_W as u32, CROP_H as u32, FRAME_H).is_empty());
    }

    #[test]
    fn one_row_seen_many_times_is_one_kill() {
        let img = two_rows_image(SEED_A, 80, None);
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for i in 0..8 {
            kills.extend(tracker.process_feed_crop(
                &img,
                CROP_W as u32,
                CROP_H as u32,
                FRAME_H,
                i as f64 * 0.2,
            ));
        }
        assert_eq!(kills.len(), 1);
        assert!((kills[0].first_seen_secs - 0.0).abs() < 1e-9);
    }

    #[test]
    fn two_quick_kills_count_as_two() {
        let img_a = two_rows_image(SEED_A, 80, None);
        let img_ab = two_rows_image(SEED_A, 80, Some((SEED_B, 140)));
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (img, t) in [
            (&img_a, 0.0),
            (&img_a, 0.2),
            (&img_ab, 0.4),
            (&img_ab, 0.6),
        ] {
            kills.extend(tracker.process_feed_crop(
                img,
                CROP_W as u32,
                CROP_H as u32,
                FRAME_H,
                t,
            ));
        }
        assert_eq!(kills.len(), 2);
        assert!((kills[0].first_seen_secs - 0.0).abs() < 1e-9);
        assert!((kills[1].first_seen_secs - 0.4).abs() < 1e-9);
    }

    #[test]
    fn two_identical_rows_visible_at_once_count_two() {
        let img = two_rows_image(SEED_A, 60, Some((SEED_A, 130)));
        let mut tracker = ValorantKillTracker::new(2);
        assert!(tracker
            .process_feed_crop(&img, CROP_W as u32, CROP_H as u32, FRAME_H, 0.0)
            .is_empty());
        let kills =
            tracker.process_feed_crop(&img, CROP_W as u32, CROP_H as u32, FRAME_H, 0.2);
        assert_eq!(kills.len(), 2);
    }

    #[test]
    fn rows_moving_down_do_not_add_kills() {
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (i, y) in [60_usize, 110, 160, 200, 220].iter().enumerate() {
            let img = two_rows_image(SEED_A, *y, None);
            kills.extend(tracker.process_feed_crop(
                &img,
                CROP_W as u32,
                CROP_H as u32,
                FRAME_H,
                i as f64 * 0.2,
            ));
        }
        assert_eq!(kills.len(), 1);
    }

    #[test]
    fn one_bad_frame_does_not_recount() {
        let img = two_rows_image(SEED_A, 80, None);
        let mut blank = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut blank, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (img, t) in [
            (&img, 0.0),
            (&img, 0.2),
            (&blank, 0.4),
            (&img, 0.6),
            (&img, 0.8),
        ] {
            kills.extend(tracker.process_feed_crop(
                img,
                CROP_W as u32,
                CROP_H as u32,
                FRAME_H,
                t,
            ));
        }
        assert_eq!(kills.len(), 1);
        assert!((kills[0].first_seen_secs - 0.0).abs() < 1e-9);
    }

    const YELLOW: [u8; 3] = [228, 233, 120];

    #[test]
    fn portrait_joined_to_the_row_border_is_still_one_row() {
        let mut img = two_rows_image(SEED_A, 80, None);
        fill_rect(&mut img, 100, 80, 200, 2, bgra(YELLOW));
        fill_rect(&mut img, 100, 80 + ROW_H - 2, 200, 2, bgra(YELLOW));
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].x, rows[0].y), (98, 80));
    }

    #[test]
    fn highlight_edge_moving_a_few_pixels_does_not_recount_the_row() {
        let narrow = two_rows_image(0x5555_5555_5555_5555, 80, None);
        let mut wide = narrow.clone();
        fill_rect(&mut wide, 96, 80, 4, ROW_H, bgra(YELLOW));
        let bits = |img: &[u8]| {
            analyze_feed_region(img, CROP_W as u32, CROP_H as u32, FRAME_H)[0].bits
        };
        assert_eq!(bits(&narrow), bits(&wide));
    }

    #[test]
    fn broken_highlight_does_not_recount_the_row() {
        let whole = two_rows_image(SEED_A, 80, None);
        let mut broken = whole.clone();
        fill_rect(&mut broken, 100, 80, 22, 11, bgra([100, 171, 162]));
        fill_rect(&mut broken, 150, 80, 60, 2, bgra(YELLOW));
        fill_rect(&mut broken, 150, 80, 4, 24, bgra(YELLOW));
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (i, img) in [&whole, &whole, &whole, &broken, &broken, &broken]
            .into_iter()
            .enumerate()
        {
            kills.extend(tracker.process_feed_crop(
                img,
                CROP_W as u32,
                CROP_H as u32,
                FRAME_H,
                i as f64 * 0.2,
            ));
        }
        assert_eq!(kills.len(), 1);
    }

    #[test]
    fn row_resembling_two_older_kills_counts_once() {
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (bits, t) in [
            (0x000, 0.0),
            (0x000, 0.2),
            (0x3FF, 3.0),
            (0x3FF, 3.2),
            (0x00F, 6.0),
            (0x00F, 6.2),
            (0x03F, 6.4),
            (0x03F, 6.6),
        ] {
            kills.extend(tracker.process_rows(&[OwnKillRow { bits, x: 0, y: 42 }], t));
        }
        let times: Vec<f64> = kills.iter().map(|k| k.first_seen_secs).collect();
        assert_eq!(times, [0.0, 3.0, 6.0]);
    }

    #[test]
    fn one_noisy_frame_does_not_recount_the_row() {
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (i, bits) in [0x000, 0x000, 0x07F, 0x300, 0x300].into_iter().enumerate() {
            kills.extend(
                tracker.process_rows(&[OwnKillRow { bits, x: 0, y: 42 }], i as f64 * 0.2),
            );
        }
        assert_eq!(kills.len(), 1);
    }

    #[test]
    fn graph_drawn_over_the_row_does_not_recount_it() {
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        let seen = [
            (12.6, vec![(106, 158, 0x40207fe36fe72047)]),
            (13.2, vec![(110, 158, 0x48e17fe32fef207f)]),
            (13.4, vec![(112, 158, 0x48ff7fe32fef27ff)]),
            (13.6, vec![(110, 120, 0x00212763236f2007)]),
            (14.0, vec![(108, 80, 0x40002763236ff007)]),
            (14.8, vec![(112, 42, 0x00012763236f2007)]),
            (15.4, vec![]),
            (16.4, vec![(101, 158, 0x48d17ff13ff72800)]),
            (16.6, vec![(110, 42, 0x00212763236f2007), (101, 159, 0x48d17ff13ff73813)]),
            (17.4, vec![(112, 42, 0x00212763236f2007), (100, 159, 0x40f17ff13ff73813)]),
            (18.0, vec![(101, 120, 0x08112fb13fb73803)]),
            (18.8, vec![(99, 120, 0x08112fb13fb73803)]),
            (20.2, vec![(96, 81, 0x08112fb13fb73813)]),
            (21.4, vec![(101, 79, 0x08010fb10fb72003)]),
        ];
        for t in (63..=108).map(|i| f64::from(i) / 5.0) {
            let (_, rows) = seen.iter().rfind(|(from, _)| *from <= t).unwrap();
            let rows: Vec<OwnKillRow> = rows
                .iter()
                .map(|&(x, y, bits)| OwnKillRow { bits, x, y })
                .collect();
            kills.extend(tracker.process_rows(&rows, t));
        }
        let times: Vec<f64> = kills.iter().map(|k| k.first_seen_secs).collect();
        assert_eq!(times, [12.6, 16.4]);
    }

    #[test]
    fn new_kill_in_the_place_of_a_vanished_row_counts() {
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (t, x, bits) in [
            (9.6, 131, 0x38083f8c1fbe783c),
            (9.8, 132, 0x38083f8c1fbe783c),
            (10.6, 138, 0x6008670d077f0038),
            (10.8, 138, 0x600a670d077f0038),
        ] {
            kills.extend(tracker.process_rows(&[OwnKillRow { bits, x, y: 42 }], t));
        }
        assert_eq!(kills.len(), 2);
    }

    #[test]
    fn yellow_scenery_behind_another_players_row_is_not_a_kill() {
        let mut img = two_rows_image(SEED_A, 80, None);
        assert_eq!(
            analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H).len(),
            1
        );
        fill_rect(&mut img, 125, 80, 175, ROW_H, bgra([232, 74, 85]));
        assert!(analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H).is_empty());
    }

    #[test]
    fn unreadable_frame_after_first_sighting_keeps_the_kill_time() {
        let mut tracker = ValorantKillTracker::new(2);
        let row = [OwnKillRow { bits: 0xFF, x: 0, y: 42 }];
        assert!(tracker.process_rows(&row, 0.0).is_empty());
        assert!(tracker.process_rows(&[], 0.2).is_empty());
        let kills = tracker.process_rows(&row, 0.4);
        assert_eq!(kills.len(), 1);
        assert_eq!(kills[0].first_seen_secs, 0.0);
    }

    #[test]
    fn yellow_scenery_touching_own_kill_row_still_detects_it() {
        let mut img = two_rows_image(SEED_A, 80, None);
        fill_rect(&mut img, 0, 20, 100, 180, bgra([202, 216, 115]));
        fill_rect(&mut img, 80, 114, 140, 80, bgra([202, 216, 115]));
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].x, rows[0].y), (98, 80));
    }

    #[test]
    fn teammate_kill_over_tall_yellow_wall_is_not_counted() {
        for wall in [[202, 216, 115], [228, 233, 120]] {
            let mut img = vec![0_u8; CROP_W * CROP_H * 4];
            fill_rect(&mut img, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
            fill_rect(&mut img, 0, 20, 125, 220, bgra(wall));
            fill_rect(&mut img, 125, 80, ROW_W - 25, ROW_H, bgra([100, 171, 162]));
            fill_rect(&mut img, 400, 80, 60, ROW_H, bgra([240, 90, 90]));
            fill_rect(&mut img, 410, 86, 40, 20, bgra([235, 235, 235]));
            assert!(
                analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H).is_empty(),
                "false kill on teammate row over yellow wall {wall:?}"
            );
        }
    }

    #[test]
    fn shooting_error_horizontal_line_does_not_split_kill_row() {
        let mut img = two_rows_image(SEED_A, 80, None);
        fill_rect(&mut img, 390, 96, 140, 2, bgra([245, 245, 245]));
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].x, rows[0].y), (98, 80));
    }

    #[test]
    fn triple_stacked_own_kills_are_all_detected() {
        let mut img = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut img, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        paste_row(&mut img, SEED_A, 42);
        paste_row(&mut img, SEED_B, 80);
        paste_row(&mut img, 0x0F0F_0F0F_0F0F_0F0F, 118);
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 3);
        assert_eq!([rows[0].y, rows[1].y, rows[2].y], [42, 80, 118]);
    }

    #[test]
    fn teammate_kill_over_yellow_horizon_or_short_portrait_is_not_counted() {
        let mut horizon = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut horizon, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        fill_rect(&mut horizon, 0, 80, 125, 160, bgra(YELLOW));
        fill_rect(&mut horizon, 125, 80, ROW_W - 25, ROW_H, bgra([100, 171, 162]));
        fill_rect(&mut horizon, 400, 80, 60, ROW_H, bgra([240, 90, 90]));
        fill_rect(&mut horizon, 410, 86, 40, 20, bgra([235, 235, 235]));
        assert!(analyze_feed_region(&horizon, CROP_W as u32, CROP_H as u32, FRAME_H).is_empty());

        let mut portrait = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut portrait, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        fill_rect(&mut portrait, 100, 80, ROW_W, ROW_H, bgra([100, 171, 162]));
        fill_rect(&mut portrait, 120, 82, 20, 14, bgra(YELLOW));
        fill_rect(&mut portrait, 400, 80, 60, ROW_H, bgra([240, 90, 90]));
        fill_rect(&mut portrait, 410, 86, 40, 20, bgra([235, 235, 235]));
        assert!(analyze_feed_region(&portrait, CROP_W as u32, CROP_H as u32, FRAME_H).is_empty());
    }

    #[test]
    fn stray_yellow_speck_and_shooting_error_bar_do_not_hide_own_kill() {
        let mut img = two_rows_image(SEED_A, 80, None);
        fill_rect(&mut img, 290, 84, 4, 14, bgra(YELLOW));
        fill_rect(&mut img, 475, 82, 20, 30, bgra(YELLOW));
        fill_rect(&mut img, 505, 80, 20, ROW_H, bgra([100, 171, 162]));
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].x, rows[0].y), (98, 80));
    }

    #[test]
    fn teal_and_red_scenery_touching_own_kill_band_does_not_drop_it() {
        let clean = two_rows_image(SEED_A, 80, None);
        let clean_rows = analyze_feed_region(&clean, CROP_W as u32, CROP_H as u32, FRAME_H);
        let mut noisy = clean.clone();
        fill_rect(&mut noisy, 140, 114, 30, 10, bgra([100, 171, 162]));
        fill_rect(&mut noisy, 420, 114, 24, 10, bgra([240, 90, 90]));
        let rows = analyze_feed_region(&noisy, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows, clean_rows);
    }

    #[test]
    fn row_survives_menu_occlusion_within_lifetime_and_expires_after() {
        let img = two_rows_image(SEED_A, 80, None);
        let mut blank = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut blank, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (img, t) in [
            (&img, 0.0),
            (&img, 0.2),
            (&blank, 0.4),
            (&img, 2.6),
            (&img, 2.8),
            (&blank, 3.0),
            (&img, 5.7),
            (&img, 5.9),
        ] {
            kills.extend(tracker.process_feed_crop(
                img,
                CROP_W as u32,
                CROP_H as u32,
                FRAME_H,
                t,
            ));
        }
        assert_eq!(kills.len(), 2);
        assert!((kills[0].first_seen_secs - 0.0).abs() < 1e-9);
        assert!((kills[1].first_seen_secs - 5.7).abs() < 1e-9);
    }

    #[test]
    fn thin_highlight_with_an_outline_is_an_own_kill() {
        let mut img = two_rows_image(SEED_A, 80, None);
        fill_rect(&mut img, 100, 80, 22, ROW_H, bgra([60, 90, 200]));
        fill_rect(&mut img, 100, 80, 3, ROW_H, bgra(YELLOW));
        fill_rect(&mut img, 100, 80, 200, 1, bgra(YELLOW));
        fill_rect(&mut img, 100, 80 + ROW_H - 1, 200, 1, bgra(YELLOW));
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].x, rows[0].y), (98, 80));
    }

    #[test]
    fn outline_above_the_teal_part_does_not_hide_the_row() {
        let mut img = two_rows_image(SEED_A, 80, None);
        fill_rect(&mut img, 100, 80, ROW_W, 2, bgra(YELLOW));
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn grainy_yellow_wall_behind_a_teammate_kill_is_not_counted() {
        let mut img = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut img, 0, 0, CROP_W, CROP_H, bgra([228, 233, 120]));
        for y in 0..CROP_H {
            for x in 0..CROP_W {
                let mixed = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
                if (mixed.wrapping_mul(1_274_126_177) >> 16).is_multiple_of(3) {
                    fill_rect(&mut img, x, y, 1, 1, bgra([170, 172, 110]));
                }
            }
        }
        fill_rect(&mut img, 125, 80, ROW_W - 25, ROW_H, bgra([100, 171, 162]));
        fill_rect(&mut img, 400, 80, 60, ROW_H, bgra([240, 90, 90]));
        fill_rect(&mut img, 410, 86, 40, 20, bgra([235, 235, 235]));
        assert!(analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H).is_empty());
    }

    #[test]
    fn row_outliving_its_lifetime_after_a_gap_is_a_new_kill() {
        let times = |spans: &[(f64, f64, u32)]| {
            let mut tracker = ValorantKillTracker::new(2);
            let mut kills = Vec::new();
            for t in (0..60).map(|i| f64::from(i) / 5.0) {
                let rows: Vec<OwnKillRow> = spans
                    .iter()
                    .filter(|&&(from, to, _)| (from..=to).contains(&t))
                    .map(|&(_, _, y)| OwnKillRow { bits: 0xC010_061E_067E_0038, x: 130, y })
                    .collect();
                kills.extend(tracker.process_rows(&rows, t));
            }
            kills.iter().map(|k| k.first_seen_secs).collect::<Vec<_>>()
        };
        assert_eq!(times(&[(0.0, 2.0, 120), (4.4, 4.8, 42)]), [0.0]);
        assert_eq!(times(&[(0.0, 1.4, 120), (4.6, 9.4, 42)]), [0.0, 4.6]);
    }

    #[test]
    fn dim_own_kill_highlight_still_counts() {
        let mut img = two_rows_image(SEED_A, 80, None);
        fill_rect(&mut img, 100, 80, 22, ROW_H, bgra([195, 200, 120]));
        let rows = analyze_feed_region(&img, CROP_W as u32, CROP_H as u32, FRAME_H);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].x, rows[0].y), (98, 80));
    }

    fn save_actions(actions: &[RoundAction]) -> Vec<(u64, f64, f64, u32, u32, SaveReason)> {
        actions
            .iter()
            .filter_map(|a| match a {
                RoundAction::SaveClip {
                    request_id,
                    clip_start_secs,
                    clip_end_secs,
                    round_kills,
                    game_kills,
                    reason,
                } => Some((
                    *request_id,
                    *clip_start_secs,
                    *clip_end_secs,
                    *round_kills,
                    *game_kills,
                    *reason,
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn seen_and_heard_counts_one_kill() {
        let mut tracker = ValorantRoundTracker::new();
        assert!(tracker.on_kill(10.0, KillSource::Audio).is_empty());
        let actions = tracker.on_kill(10.02, KillSource::Screen);
        assert_eq!(actions.len(), 1);
        assert_eq!(tracker.round_kills(), 1);
        assert_eq!(tracker.game_kills(), 1);
        assert!(tracker.on_kill(10.05, KillSource::Audio).is_empty());
        assert_eq!(tracker.round_kills(), 1);
    }

    #[test]
    fn audio_fallback_counts_only_when_screen_is_unhealthy() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.set_screen_healthy(false);
        let actions = tracker.on_kill(20.0, KillSource::Audio);
        assert_eq!(actions.len(), 1);
        assert_eq!(tracker.round_kills(), 1);
        assert!(tracker.on_kill(20.1, KillSource::Audio).is_empty());
        let screen_actions = tracker.on_kill(20.2, KillSource::Screen);
        assert!(screen_actions.is_empty());
        assert_eq!(tracker.round_kills(), 1);
    }

    #[test]
    fn round_end_saves_from_leadup_and_resets_round() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_kill(100.0, KillSource::Screen);
        tracker.on_kill(104.0, KillSource::Screen);
        assert!(tracker.on_score_change(110.0).is_empty());
        assert!(save_actions(&tracker.tick(110.5)).is_empty());
        let actions = tracker.tick(111.0);
        let saves = save_actions(&actions);
        assert_eq!(saves.len(), 1);
        let (id, start, end, kills, game, reason) = saves[0];
        assert_eq!(start, 85.0);
        assert_eq!(end, 111.0);
        assert_eq!(kills, 2);
        assert_eq!(game, 2);
        assert_eq!(reason, SaveReason::RoundEnd);
        assert!(tracker.tick(111.0).is_empty());
        tracker.on_save_result(id, true, 111.0);
        assert_eq!(tracker.round_kills(), 0);
        assert_eq!(tracker.game_kills(), 2);

        assert!(tracker.on_score_change(130.0).is_empty());
        let actions = tracker.tick(131.0);
        assert!(save_actions(&actions).is_empty());
        assert_eq!(tracker.round_kills(), 0);
    }

    #[test]
    fn zero_kill_round_does_nothing() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_score_change(50.0);
        let actions = tracker.tick(51.0);
        assert!(save_actions(&actions).is_empty());
        assert!(actions
            .iter()
            .all(|a| matches!(a, RoundAction::RoundEnded { kills: 0, .. })));
    }

    #[test]
    fn missed_round_end_saves_before_buffer_expiry() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_kill(200.0, KillSource::Screen);
        let due = tracker.next_tick_secs().expect("missed deadline");
        assert!(due > 200.0 && due < 200.0 + RETENTION_SECS);
        let actions = tracker.tick(due);
        assert!(actions.iter().any(|a| matches!(a, RoundAction::Warning(_))));
        let saves = save_actions(&actions);
        assert_eq!(saves.len(), 1);
        let (id, start, end, kills, _, reason) = saves[0];
        assert_eq!(reason, SaveReason::MissedRoundEnd);
        assert_eq!(start, 185.0);
        assert_eq!(end, due);
        assert_eq!(kills, 1);
        tracker.on_save_result(id, true, due);

        let late_score = tracker.on_score_change(230.0);
        assert!(late_score
            .iter()
            .all(|a| !matches!(a, RoundAction::SaveClip { .. })));
        assert!(save_actions(&tracker.tick(231.0)).is_empty());
    }

    #[test]
    fn missed_round_end_does_not_drop_the_next_rounds_kills() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_kill(0.0, KillSource::Screen);
        let due = tracker.next_tick_secs().expect("missed deadline");
        let id = save_actions(&tracker.tick(due))[0].0;
        tracker.on_save_result(id, true, due);

        tracker.on_kill(200.0, KillSource::Screen);
        tracker.on_kill(210.0, KillSource::Screen);
        tracker.on_score_change(230.0);
        let saves = save_actions(&tracker.tick(231.0));
        assert_eq!(saves.len(), 1);
        assert_eq!((saves[0].1, saves[0].2, saves[0].3), (185.0, 231.0, 2));
    }

    #[test]
    fn kill_while_a_save_is_running_goes_into_the_next_clip() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_kill(10.0, KillSource::Screen);
        tracker.on_score_change(20.0);
        let id = save_actions(&tracker.tick(21.0))[0].0;
        tracker.on_kill(22.0, KillSource::Screen);
        tracker.on_save_result(id, true, 23.0);
        assert_eq!(tracker.round_kills(), 1);

        tracker.on_score_change(90.0);
        let saves = save_actions(&tracker.tick(91.0));
        assert_eq!(saves.len(), 1);
        assert_eq!((saves[0].1, saves[0].3), (7.0, 1));
    }

    #[test]
    fn save_finishing_after_match_end_keeps_the_new_matchs_kills() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_kill(10.0, KillSource::Screen);
        tracker.on_kill(12.0, KillSource::Screen);
        let id = save_actions(&tracker.on_match_end(20.0))[0].0;
        tracker.on_kill(21.0, KillSource::Screen);
        tracker.on_save_result(id, true, 22.0);
        assert_eq!(tracker.round_kills(), 1);
    }

    #[test]
    fn save_failure_keeps_kills_and_retries() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_kill(10.0, KillSource::Screen);
        tracker.on_score_change(20.0);
        let actions = tracker.tick(21.0);
        let saves = save_actions(&actions);
        assert_eq!(saves.len(), 1);
        let (id, _, _, kills, _, _) = saves[0];
        assert!(tracker.on_save_result(id, false, 21.0).is_empty());
        assert_eq!(tracker.round_kills(), 1);
        let retry_at = tracker.next_tick_secs().expect("retry due");
        assert_eq!(retry_at, 23.0);
        let retry = tracker.tick(23.0);
        let retries = save_actions(&retry);
        assert_eq!(retries.len(), 1);
        assert_eq!(retries[0].0, id);
        assert_eq!(retries[0].3, kills);
        tracker.on_save_result(id, true, 23.0);
        assert_eq!(tracker.round_kills(), 0);
    }

    #[test]
    fn save_that_keeps_failing_is_given_up_so_later_rounds_still_save() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_kill(10.0, KillSource::Screen);
        tracker.on_score_change(20.0);
        let mut now = 21.0;
        let mut attempts = 0;
        while let Some(&(id, ..)) = save_actions(&tracker.tick(now)).first() {
            attempts += 1;
            let result = tracker.on_save_result(id, false, now);
            assert_eq!(result.is_empty(), attempts < MAX_SAVE_ATTEMPTS);
            now += SAVE_RETRY_SECS;
            assert!(attempts < 100, "never gives up");
        }
        assert_eq!(attempts, MAX_SAVE_ATTEMPTS);

        tracker.on_kill(60.0, KillSource::Screen);
        tracker.on_score_change(70.0);
        let saves = save_actions(&tracker.tick(71.0));
        assert_eq!(saves.len(), 1);
        assert_eq!(saves[0].3, 1);
    }

    #[test]
    fn new_match_resets_game_kills_but_round_end_does_not() {
        let mut tracker = ValorantRoundTracker::new();
        tracker.on_kill(10.0, KillSource::Screen);
        tracker.on_score_change(20.0);
        let actions = tracker.tick(21.0);
        let id = save_actions(&actions)[0].0;
        tracker.on_save_result(id, true, 21.0);
        assert_eq!(tracker.game_kills(), 1);

        tracker.on_kill(30.0, KillSource::Screen);
        tracker.on_score_change(40.0);
        let actions = tracker.tick(41.0);
        let save = save_actions(&actions);
        assert_eq!(save[0].3, 1);
        assert_eq!(save[0].4, 2);
        let id = save[0].0;
        tracker.on_save_result(id, true, 41.0);
        assert_eq!(tracker.game_kills(), 2);

        tracker.on_kill(50.0, KillSource::Screen);
        let end_actions = tracker.on_match_end(60.0);
        let end_saves = save_actions(&end_actions);
        assert_eq!(end_saves.len(), 1);
        assert_eq!(end_saves[0].5, SaveReason::MatchEnd);
        assert_eq!(tracker.game_kills(), 0);
        assert_eq!(tracker.round_kills(), 0);
    }
}
