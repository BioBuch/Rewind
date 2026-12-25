pub const LEAD_SECS: f64 = 15.0;
pub const SETTLE_SECS: f64 = 1.0;
pub const RETENTION_SECS: f64 = 180.0;
pub const REMEMBER_ROW_SECS: f64 = 2.0;
pub const SOUND_DEDUP_SECS: f64 = 1.0;

const ROW_HAMMING_MAX: u32 = 8;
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
        self.tracked
            .retain(|row| timestamp_secs - row.last_seen_secs <= remember_secs);

        let mut events = Vec::new();
        let mut taken = vec![false; self.tracked.len()];
        for row in rows {
            let nearest = (0..taken.len())
                .filter(|&i| !taken[i])
                .filter_map(|i| {
                    let known = &self.tracked[i];
                    let distance = (known.bits ^ row.bits).count_ones();
                    let looks_different = distance > ROW_HAMMING_MAX;
                    let same_place = timestamp_secs - known.last_seen_secs <= ROW_SHIFT_GAP_SECS
                        && known.x.abs_diff(row.x) <= ROW_SHIFT_MAX
                        && row.y <= known.y + ROW_SHIFT_MAX;
                    (!looks_different || same_place)
                        .then(|| (looks_different, known.y.abs_diff(row.y), distance, i))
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
            tracked.last_seen_secs = timestamp_secs;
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

fn is_teal(r: i32, g: i32, b: i32) -> bool {
    g >= 115 && g >= r + 25 && b >= 60 && g >= b
}

fn is_red(r: i32, g: i32, b: i32) -> bool {
    r >= 150 && r >= g + 60 && r >= b + 45
}

fn is_white(r: i32, g: i32, b: i32) -> bool {
    r >= 165 && g >= 165 && b >= 165
}

#[derive(Debug, Clone, Copy)]
struct YellowPiece {
    min_x: usize,
    min_y: usize,
    max_y: usize,
    area: usize,
}

fn join_row_pieces(mut pieces: Vec<YellowPiece>, max_h: usize) -> Vec<YellowPiece> {
    pieces.sort_by_key(|p| p.min_x);
    let mut bands: Vec<YellowPiece> = Vec::new();
    for piece in pieces {
        let band = bands.iter_mut().find(|b| {
            piece.min_y <= b.max_y
                && b.min_y <= piece.max_y
                && b.max_y.max(piece.max_y) - b.min_y.min(piece.min_y) < max_h
        });
        match band {
            Some(band) => {
                band.min_y = band.min_y.min(piece.min_y);
                band.max_y = band.max_y.max(piece.max_y);
                band.area += piece.area;
            }
            None => bands.push(piece),
        }
    }
    bands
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
    let min_piece_h = (12.0 * scale).round().max(3.0) as usize;
    let min_piece_area = ((60.0 * scale * scale).round() as usize).max(8);

    let mut yellow = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let (r, g, b) = pixel(bgra, w, x, y);
            if is_own_yellow(r, g, b) {
                yellow[y * w + x] = true;
            }
        }
    }

    let mut visited = vec![false; w * h];
    let mut pieces = Vec::new();
    let mut stack = Vec::new();
    for start_y in 0..h {
        for start_x in 0..w {
            let start = start_y * w + start_x;
            if !yellow[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            stack.clear();
            stack.push((start_x, start_y));
            let mut min_x = start_x;
            let mut max_x = start_x;
            let mut min_y = start_y;
            let mut max_y = start_y;
            let mut area = 0_usize;
            while let Some((cx, cy)) = stack.pop() {
                area += 1;
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);
                if cx > 0 {
                    let ni = cy * w + (cx - 1);
                    if yellow[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx - 1, cy));
                    }
                }
                if cx + 1 < w {
                    let ni = cy * w + (cx + 1);
                    if yellow[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx + 1, cy));
                    }
                }
                if cy > 0 {
                    let ni = (cy - 1) * w + cx;
                    if yellow[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx, cy - 1));
                    }
                }
                if cy + 1 < h {
                    let ni = (cy + 1) * w + cx;
                    if yellow[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx, cy + 1));
                    }
                }
            }
            if max_y - min_y + 1 >= min_piece_h && area >= min_piece_area {
                pieces.push(YellowPiece {
                    min_x,
                    min_y,
                    max_y,
                    area,
                });
            }
        }
    }

    let mut rows = Vec::new();
    for band in join_row_pieces(pieces, max_h) {
        let band_h = band.max_y - band.min_y + 1;
        if band_h < min_h || band_h > max_h || band.area < min_area {
            continue;
        }

        let row_x0 = band.min_x.saturating_sub((2.0 * scale).round() as usize);
        let wanted_w = (0.38 * frame_h).round() as usize;
        if wanted_w < (0.20 * frame_h) as usize || row_x0 >= w {
            continue;
        }
        let row_w = wanted_w.min(w - row_x0);
        let row_y0 = band.min_y;
        let row_h = band_h;
        if row_y0 + row_h > h {
            continue;
        }
        let strip_x0 = (band.min_x + (KILLER_STRIP.0 * scale) as usize).min(w);
        let strip_x1 = (band.min_x + (KILLER_STRIP.1 * scale) as usize).min(w);
        let strip_red = (row_y0..row_y0 + row_h)
            .flat_map(|y| (strip_x0..strip_x1).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let (r, g, _) = pixel(bgra, w, x, y);
                r > g + 40
            })
            .count();
        if strip_red * 100 >= (strip_x1 - strip_x0) * row_h * 35 {
            continue;
        }
        let row_pixels = row_w * row_h;
        let right_start = row_x0 + row_w * 60 / 100;
        let right_pixels = (row_x0 + row_w).saturating_sub(right_start) * row_h;
        let mut teal = 0_usize;
        let mut red = 0_usize;
        let mut right_red = 0_usize;
        for y in row_y0..row_y0 + row_h {
            for x in row_x0..row_x0 + row_w {
                let (r, g, b) = pixel(bgra, w, x, y);
                if is_teal(r, g, b) {
                    teal += 1;
                }
                if is_red(r, g, b) {
                    red += 1;
                    if x >= right_start {
                        right_red += 1;
                    }
                }
            }
        }
        if row_pixels == 0
            || teal * 100 < row_pixels * 5
            || red * 100 < row_pixels * 2
            || right_pixels == 0
            || right_red * 100 < right_pixels * 4
        {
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
            let cy0 = row_y0 + row_h * gy / SIG_CELLS_Y;
            let cy1 = row_y0 + row_h * (gy + 1) / SIG_CELLS_Y;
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
            y: (row_y0 as f32 / scale).round() as u32,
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
    fn row_forgotten_after_two_seconds() {
        let img = two_rows_image(SEED_A, 80, None);
        let mut blank = vec![0_u8; CROP_W * CROP_H * 4];
        fill_rect(&mut blank, 0, 0, CROP_W, CROP_H, bgra([18, 18, 22]));
        let mut tracker = ValorantKillTracker::new(2);
        let mut kills = Vec::new();
        for (img, t) in [
            (&img, 0.0),
            (&img, 0.2),
            (&blank, 0.4),
            (&img, 2.5),
            (&img, 2.7),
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
        assert!((kills[1].first_seen_secs - 2.5).abs() < 1e-9);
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
