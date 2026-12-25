use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::score::{read_score, Score, ScoreWatcher};
use super::valorant::{
    analyze_feed_region, KillSource, OwnKillRow, RoundAction, SaveReason, ValorantKillTracker,
    ValorantRoundTracker,
};

const MAX_UNREAD_SCORES: u32 = 60;
const FEED_GAP_SECS: f64 = 1.0;
const MAX_QUEUED_CROPS: usize = 4;
const FIGHT_QUIET_SECS: f64 = 10.0;
const FIGHT_TAIL_SECS: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropKind {
    KillFeed,
    Score,
}

pub struct ScreenCrop {
    pub kind: CropKind,
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub frame_height: u32,
    pub time_100ns: i64,
}

#[derive(Default)]
pub struct ScreenCropFeed {
    wanted: AtomicBool,
    crops: Mutex<VecDeque<ScreenCrop>>,
}

impl ScreenCropFeed {
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Relaxed)
    }

    pub fn set_wanted(&self, wanted: bool) {
        self.wanted.store(wanted, Ordering::Relaxed);
    }

    pub fn push(&self, crop: ScreenCrop) {
        if let Ok(mut crops) = self.crops.lock() {
            if crops.len() < MAX_QUEUED_CROPS {
                crops.push_back(crop);
            }
        }
    }

    pub fn pop(&self) -> Option<ScreenCrop> {
        self.crops.lock().ok()?.pop_front()
    }
}

pub fn multikill_name(kills: u32) -> Option<&'static str> {
    match kills {
        0 | 1 => None,
        2 => Some("Double"),
        3 => Some("Triple"),
        4 => Some("4K"),
        _ => Some("Ace"),
    }
}

pub fn clip_label(kills: u32, reason: SaveReason) -> String {
    match multikill_name(kills) {
        Some(_) if kills > 4 && reason == SaveReason::FightEnd => format!("{kills}K"),
        Some(name) => name.to_owned(),
        None => "Kill".to_owned(),
    }
}

pub struct ValorantLive {
    kills: ValorantKillTracker,
    scores: ScoreWatcher,
    rounds: ValorantRoundTracker,
    unread_scores: u32,
    last_feed_secs: Option<f64>,
    last_kill_secs: Option<f64>,
}

impl Default for ValorantLive {
    fn default() -> Self {
        Self::new()
    }
}

impl ValorantLive {
    pub fn new() -> Self {
        Self {
            kills: ValorantKillTracker::new(2),
            scores: ScoreWatcher::new(),
            rounds: ValorantRoundTracker::new(),
            unread_scores: MAX_UNREAD_SCORES,
            last_feed_secs: None,
            last_kill_secs: None,
        }
    }

    pub fn on_crop(&mut self, crop: &ScreenCrop) -> Vec<RoundAction> {
        let now_secs = crop.time_100ns as f64 / 10_000_000.0;
        match crop.kind {
            CropKind::KillFeed => {
                let rows =
                    analyze_feed_region(&crop.bgra, crop.width, crop.height, crop.frame_height);
                self.on_rows(&rows, now_secs)
            }
            CropKind::Score => {
                self.on_score(read_score(&crop.bgra, crop.width, crop.height), now_secs)
            }
        }
    }

    fn on_rows(&mut self, rows: &[OwnKillRow], now_secs: f64) -> Vec<RoundAction> {
        let gap_secs = self.last_feed_secs.map_or(0.0, |last| now_secs - last);
        if gap_secs > FEED_GAP_SECS {
            self.kills.skip_time(gap_secs);
        }
        self.last_feed_secs = Some(now_secs);

        let kills = self.kills.process_rows(rows, now_secs);
        if let Some(kill) = kills.last() {
            self.last_kill_secs = Some(kill.first_seen_secs);
        }
        kills
            .iter()
            .flat_map(|kill| self.rounds.on_kill(kill.first_seen_secs, KillSource::Screen))
            .collect()
    }

    fn on_score(&mut self, reading: Option<Score>, now_secs: f64) -> Vec<RoundAction> {
        self.unread_scores = match reading {
            Some(_) => 0,
            None => self.unread_scores.saturating_add(1),
        };
        match self.scores.observe(reading, now_secs) {
            Some(change) if change.new_match => self.rounds.on_match_end(now_secs),
            Some(change) => self.rounds.on_score_change(change.time_secs),
            None => Vec::new(),
        }
    }

    pub fn tick(&mut self, now_secs: f64) -> Vec<RoundAction> {
        let mut actions = self.rounds.tick(now_secs);
        if let Some(last) = self.last_kill_secs.filter(|_| !self.counting()) {
            if now_secs >= last + FIGHT_QUIET_SECS {
                actions.extend(self.rounds.end_fight(last + FIGHT_TAIL_SECS));
            }
        }
        actions
    }

    pub fn on_save_result(
        &mut self,
        request_id: u64,
        success: bool,
        now_secs: f64,
    ) -> Vec<RoundAction> {
        self.rounds.on_save_result(request_id, success, now_secs)
    }

    pub fn on_game_closed(&mut self, now_secs: f64) -> Vec<RoundAction> {
        self.rounds.on_match_end(now_secs)
    }

    pub fn counting(&self) -> bool {
        self.unread_scores < MAX_UNREAD_SCORES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(bits: u64) -> OwnKillRow {
        let y = if bits == B { 39 } else { 0 };
        OwnKillRow { bits, x: 0, y }
    }

    fn score(left: u8, right: u8) -> Option<Score> {
        Some(Score { left, right })
    }

    fn kill(live: &mut ValorantLive, bits: u64, at: f64) -> Vec<RoundAction> {
        let mut actions = live.on_rows(&[row(bits)], at);
        actions.extend(live.on_rows(&[row(bits)], at + 0.2));
        actions
    }

    fn read_twice(live: &mut ValorantLive, reading: Option<Score>, at: f64) -> Vec<RoundAction> {
        let mut actions = live.on_score(reading, at);
        actions.extend(live.on_score(reading, at + 0.5));
        actions
    }

    fn saves(actions: &[RoundAction]) -> Vec<(f64, f64, u32, u32)> {
        actions
            .iter()
            .filter_map(|action| match action {
                RoundAction::SaveClip {
                    clip_start_secs,
                    clip_end_secs,
                    round_kills,
                    game_kills,
                    ..
                } => Some((*clip_start_secs, *clip_end_secs, *round_kills, *game_kills)),
                _ => None,
            })
            .collect()
    }

    const A: u64 = 0xFFFF_0000_FFFF_0000;
    const B: u64 = 0x0000_FFFF_0000_FFFF;

    #[test]
    fn round_with_kills_is_saved_once_from_leadup_to_round_end() {
        let mut live = ValorantLive::new();
        read_twice(&mut live, score(3, 2), 90.0);
        assert!(live.counting());
        assert_eq!(kill(&mut live, A, 100.0).len(), 1);
        assert_eq!(kill(&mut live, B, 110.0).len(), 1);
        read_twice(&mut live, score(4, 2), 120.0);
        assert!(saves(&live.tick(120.9)).is_empty());
        assert_eq!(saves(&live.tick(121.0)), [(85.0, 121.0, 2, 2)]);
        assert!(saves(&live.tick(122.0)).is_empty());
    }

    #[test]
    fn mode_without_a_score_saves_each_fight() {
        let mut live = ValorantLive::new();
        for i in 0..100 {
            live.on_score(None, 100.0 + f64::from(i) * 0.5);
        }
        assert!(!live.counting());
        assert!(saves(&live.tick(149.0)).is_empty());
        kill(&mut live, A, 150.0);
        assert!(saves(&live.tick(157.0)).is_empty());
        kill(&mut live, B, 158.0);
        assert!(saves(&live.tick(167.9)).is_empty());
        assert_eq!(saves(&live.tick(168.0)), [(135.0, 162.0, 2, 2)]);
        for i in 0..20 {
            live.on_rows(&[], 158.5 + f64::from(i) * 0.5);
        }
        kill(&mut live, A, 168.5);
        assert!(saves(&live.tick(179.0)).is_empty());
        live.on_save_result(1, true, 179.0);
        assert_eq!(saves(&live.tick(179.1)), [(153.5, 172.5, 1, 1)]);
        live.on_save_result(2, true, 180.0);
        assert!(saves(&live.tick(1000.0)).is_empty());
    }

    #[test]
    fn a_few_unreadable_scores_do_not_stop_counting() {
        let mut live = ValorantLive::new();
        read_twice(&mut live, score(3, 2), 90.0);
        for i in 0..20 {
            live.on_score(None, 91.0 + f64::from(i) * 0.5);
        }
        assert_eq!(kill(&mut live, A, 101.0).len(), 1);
    }

    #[test]
    fn new_match_starts_the_game_count_again() {
        let mut live = ValorantLive::new();
        read_twice(&mut live, score(12, 7), 90.0);
        kill(&mut live, A, 100.0);
        read_twice(&mut live, score(13, 7), 110.0);
        let first = live.tick(111.0);
        assert_eq!(saves(&first), [(85.0, 111.0, 1, 1)]);
        live.on_save_result(1, true, 111.5);

        read_twice(&mut live, score(0, 0), 300.0);
        kill(&mut live, B, 320.0);
        read_twice(&mut live, score(1, 0), 330.0);
        assert_eq!(saves(&live.tick(331.0)), [(305.0, 331.0, 1, 1)]);
    }

    #[test]
    fn closing_the_game_saves_the_open_round() {
        let mut live = ValorantLive::new();
        read_twice(&mut live, score(3, 2), 90.0);
        kill(&mut live, A, 100.0);
        assert_eq!(saves(&live.on_game_closed(130.0)), [(85.0, 130.0, 1, 1)]);
        assert!(saves(&live.on_game_closed(131.0)).is_empty());
    }

    #[test]
    fn alt_tab_keeps_counts_and_does_not_recount_the_row() {
        let mut live = ValorantLive::new();
        read_twice(&mut live, score(3, 2), 90.0);
        assert_eq!(kill(&mut live, A, 100.0).len(), 1);
        assert!(kill(&mut live, A, 104.0).is_empty());
        read_twice(&mut live, score(4, 2), 120.0);
        assert_eq!(saves(&live.tick(121.0)), [(85.0, 121.0, 1, 1)]);
    }

    #[test]
    fn clip_label_names_multikills() {
        let round = |kills| clip_label(kills, SaveReason::RoundEnd);
        assert_eq!([1, 2, 3, 4, 5].map(round), ["Kill", "Double", "Triple", "4K", "Ace"]);
        assert_eq!(clip_label(6, SaveReason::FightEnd), "6K");
    }

    #[test]
    fn stuck_detector_does_not_pile_up_crops() {
        let feed = ScreenCropFeed::default();
        for time_100ns in 0..50 {
            feed.push(ScreenCrop {
                kind: CropKind::Score,
                bgra: Vec::new(),
                width: 0,
                height: 0,
                frame_height: 0,
                time_100ns,
            });
        }
        let kept = std::iter::from_fn(|| feed.pop()).count();
        assert_eq!(kept, MAX_QUEUED_CROPS);
    }
}
