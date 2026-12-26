use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use egui::Color32;
use windows::Win32::Media::MediaFoundation::MF_E_INVALID_STREAM_DATA;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
};

use super::sound::{self, Clock, Voice};
use super::video::{DirectVideo, Index, Role, Step};
use super::{
    buffer_capacity_for_mode, peaks_of_blocks, probe_audio_track_specs, wait_for_seeks,
    AudioTrackInfo, FrameBufferPool, HwVideoReader, MediaSession, Nv12Frame, Nv12Pool,
    ReadFrameResult, SeekGate, VideoFrame,
};
use crate::remuxer::Mp4Track;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SeekId(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SeekKind {
    Scrub,
    Exact,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shown {
    Nearest,
    Exact,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayState {
    Opening,
    Paused,
    Playing,
    Seeking,
    Failed,
}

#[derive(Clone, Debug)]
pub struct PlayerStatus {
    pub state: PlayState,
    pub seek: SeekId,
    pub landed: Option<SeekId>,
    pub target_secs: f64,
    pub clock_secs: f64,
    pub frame_secs: Option<f64>,
    pub speed: f32,
    pub sound: bool,
    pub error: Option<String>,
}

const TICKS: f64 = 10_000_000.0;
const SLACK: i64 = 5_000;
const MAYBE_BEFORE: i64 = 1_000_000;
const KEPT_KEY_BYTES: usize = 64 * 1024 * 1024;
const REOPEN_LIMIT: u32 = 3;
const READ_ERROR_LIMIT: u32 = 11;
const GOOD_AGAIN: u32 = 120;
const GLIMPSE_GAP: Duration = Duration::from_millis(16);

fn ticks(secs: f64) -> i64 {
    (secs * TICKS).round() as i64
}

fn cut_end(at: f64, cuts: &[(f32, f32)]) -> Option<f64> {
    cuts.iter()
        .map(|&(a, b)| (a as f64, b as f64))
        .find(|&(a, b)| at >= a && at < b - 0.03)
        .map(|(_, b)| b)
}

fn past_cuts(mut at: f64, end: f64, cuts: &[(f32, f32)]) -> Option<f64> {
    for _ in 0..=cuts.len() {
        match cut_end(at, cuts) {
            Some(b) => at = b,
            None => break,
        }
    }
    (at < end).then_some(at)
}

fn leave_for(now: f64, start: f64, end: f64, cuts: &[(f32, f32)]) -> Option<f64> {
    let first = past_cuts(start, end, cuts)?;
    if now >= end || now < start - 0.08 {
        return Some(first);
    }
    cut_end(now, cuts).map(|_| past_cuts(now, end, cuts).unwrap_or(first))
}

fn next_stop(now: f64, end: f64, cuts: &[(f32, f32)]) -> f64 {
    cuts.iter().filter(|c| c.1 as f64 - 0.03 > now).map(|c| c.0 as f64).fold(end, f64::min)
}

#[derive(Clone, Copy)]
struct Ask {
    turn: u64,
    to: i64,
    kind: SeekKind,
    show_nearest: bool,
}

struct Taken {
    frame: VideoFrame,
    pts: i64,
    seek: SeekId,
    shown: Shown,
}

struct Core {
    turn: u64,
    asked: SeekId,
    landed: Option<SeekId>,
    landed_turn: u64,
    kind: SeekKind,
    target: f64,
    wants_play: bool,
    speed: f32,
    main: Option<Ask>,
    quick: Option<Ask>,
    quick_done: u64,
    has_quick: bool,
    nearest: Option<(VideoFrame, i64)>,
    queue: VecDeque<(VideoFrame, i64)>,
    first_due: bool,
    every_picture: bool,
    room: usize,
    eof: bool,
    last_exact: Option<(Nv12Frame, i64)>,
    taken: Option<Taken>,
    frame_pts: Option<i64>,
    seq: u64,
    trim: (f64, f64),
    cuts: Vec<(f32, f32)>,
    end: f64,
    opened: bool,
    error: Option<String>,
    audio_tracks: Vec<AudioTrackInfo>,
    audio_pending: bool,
    target_dims: Option<(u32, u32)>,
    unfocused: bool,
    gate: Option<SeekGate>,
    stop: bool,
}

impl Core {
    fn new(end: f64) -> Self {
        Self {
            turn: 1,
            asked: SeekId(0),
            landed: None,
            landed_turn: 0,
            kind: SeekKind::Exact,
            target: 0.0,
            wants_play: true,
            speed: 1.0,
            main: Some(Ask { turn: 1, to: 0, kind: SeekKind::Exact, show_nearest: true }),
            quick: None,
            quick_done: 0,
            has_quick: false,
            nearest: None,
            queue: VecDeque::new(),
            first_due: false,
            every_picture: true,
            room: 6,
            eof: false,
            last_exact: None,
            taken: None,
            frame_pts: None,
            seq: 0,
            trim: (0.0, f64::INFINITY),
            cuts: Vec::new(),
            end,
            opened: false,
            error: None,
            audio_tracks: Vec::new(),
            audio_pending: true,
            target_dims: None,
            unfocused: false,
            gate: Some(SeekGate::close()),
            stop: false,
        }
    }

    fn has_landed(&self) -> bool {
        self.landed_turn == self.turn
    }

    fn running(&self) -> bool {
        self.wants_play && self.kind == SeekKind::Exact && self.has_landed() && self.error.is_none()
    }

    fn span(&self) -> (f64, f64, &[(f32, f32)]) {
        let (mut start, mut end) = (self.trim.0.max(0.0), self.trim.1.min(self.end));
        if end - start < 0.05 {
            (start, end) = (0.0, self.end);
        }
        let all_cut = past_cuts(start, end, &self.cuts).is_none();
        (start, end, if all_cut { &[] } else { &self.cuts })
    }

    fn begin_seek(&mut self, clock: &Clock, to: f64, kind: SeekKind, show_nearest: bool) {
        self.turn += 1;
        self.kind = kind;
        self.target = to.clamp(0.0, self.end);
        self.queue.clear();
        self.nearest = None;
        self.taken = None;
        self.last_exact = None;
        self.first_due = false;
        self.eof = false;
        if self.opened {
            self.error = None;
        }
        let ask = Ask { turn: self.turn, to: ticks(self.target), kind, show_nearest };
        self.main = (kind == SeekKind::Exact || !self.has_quick).then_some(ask);
        self.quick = (self.has_quick && show_nearest).then_some(ask);
        if !show_nearest {
            self.quick_done = self.turn;
        }
        self.gate.get_or_insert_with(SeekGate::close);
        clock.cue(self.target, self.speed, kind == SeekKind::Exact);
    }

    fn land(&mut self, clock: &Clock) {
        self.landed_turn = self.turn;
        self.landed = Some(self.asked);
        self.gate = None;
        if self.running() {
            clock.go();
        }
    }

    fn seek(&mut self, clock: &Clock, to: f64, kind: SeekKind) -> bool {
        self.asked = SeekId(self.asked.0 + 1);
        let to = to.clamp(0.0, self.end);
        let same = (to - self.target).abs() < 0.0005 && kind == self.kind;
        if same && !self.has_landed() && self.error.is_none() {
            return false;
        }
        if !self.reuse_picture(ticks(to) + SLACK) {
            self.begin_seek(clock, to, kind, true);
            return false;
        }
        self.kind = kind;
        self.target = to;
        self.taken = None;
        self.nearest = None;
        self.first_due = true;
        clock.cue(to, self.speed, true);
        self.land(clock);
        true
    }

    fn reuse_picture(&mut self, to: i64) -> bool {
        if !self.has_landed() || !self.every_picture {
            return false;
        }
        if let Some((frame, pts)) = self.last_exact.take_if(|l| l.1 <= to) {
            self.queue.push_front((VideoFrame::Nv12(frame), pts));
        }
        let holds = self.queue.iter().zip(self.queue.iter().skip(1)).position(|(a, b)| a.1 <= to && to < b.1);
        if let Some(i) = holds {
            self.queue.drain(..i);
        }
        holds.is_some()
    }

    fn set_playing(&mut self, clock: &Clock, on: bool) -> bool {
        if self.wants_play == on {
            return false;
        }
        let was_running = self.running();
        self.wants_play = on;
        if on && self.kind == SeekKind::Scrub {
            if !self.has_landed() || !self.reuse_picture(ticks(self.target) + SLACK) {
                self.begin_seek(clock, self.target, SeekKind::Exact, false);
                return true;
            }
            self.kind = SeekKind::Exact;
            clock.cue(self.target, self.speed, true);
        }
        if self.running() {
            clock.go();
        } else if was_running {
            self.target = clock.now();
            clock.cue(self.target, self.speed, true);
        }
        true
    }

    fn set_speed(&mut self, clock: &Clock, speed: f32) -> bool {
        if self.speed == speed {
            return false;
        }
        self.speed = speed;
        let at = if self.has_landed() { clock.now() } else { self.target };
        clock.cue(at, speed, self.kind == SeekKind::Exact);
        if self.running() {
            clock.go();
        }
        true
    }

    fn pick(&mut self, clock: &Clock) -> bool {
        if let Some((frame, pts)) = self.nearest.take() {
            self.deliver(frame, pts, Shown::Nearest);
            return false;
        }
        if !self.has_landed() {
            return false;
        }
        let now = clock.now();
        let (_, end, cuts) = self.span();
        let stop = if self.running() { ticks(next_stop(now, end, cuts)) } else { i64::MAX };
        let due = ticks(now) + SLACK;
        let mut count = self.queue.iter().take_while(|q| q.1 <= due && q.1 < stop).count();
        if self.first_due && !self.queue.is_empty() {
            count = count.max(1);
            self.first_due = false;
        }
        let newest = self.queue.drain(..count).next_back();
        if let Some((frame, pts)) = newest {
            if let VideoFrame::Nv12(f) = &frame {
                self.last_exact = Some((f.clone(), pts));
            }
            self.deliver(frame, pts, Shown::Exact);
        }
        count > 0
    }

    fn deliver(&mut self, mut frame: VideoFrame, pts: i64, shown: Shown) {
        self.seq += 1;
        if let VideoFrame::Nv12(f) = &mut frame {
            f.seq = self.seq;
        }
        self.frame_pts = Some(pts);
        self.taken = Some(Taken { frame, pts, seek: self.asked, shown });
    }

    fn status(&self, clock: &Clock) -> PlayerStatus {
        let state = if self.error.is_some() {
            PlayState::Failed
        } else if !self.opened {
            PlayState::Opening
        } else if !self.has_landed() {
            PlayState::Seeking
        } else if self.running() {
            PlayState::Playing
        } else {
            PlayState::Paused
        };
        PlayerStatus {
            state,
            seek: self.asked,
            landed: self.landed,
            target_secs: self.target,
            clock_secs: clock.now().clamp(0.0, self.end),
            frame_secs: self.frame_pts.map(|p| p as f64 / TICKS),
            speed: self.speed,
            sound: clock.has_sound(),
            error: self.error.clone(),
        }
    }
}

struct Shared {
    core: Mutex<Core>,
    news: Condvar,
    clock: Clock,
    cancel: AtomicBool,
    ctx: Option<egui::Context>,
    pool: FrameBufferPool,
}

impl Shared {
    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wake_ui(&self) {
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    fn change(&self, f: impl FnOnce(&mut Core)) {
        f(&mut self.core());
        self.news.notify_all();
    }

    fn change_if(&self, f: impl FnOnce(&mut Core) -> bool) {
        let changed = f(&mut self.core());
        if changed {
            self.news.notify_all();
        }
    }

    fn fail(&self, why: &str) {
        crate::log::warn("player", why);
        self.change(|g| {
            g.error = Some(why.to_owned());
            g.gate = None;
            g.queue.clear();
            self.clock.cue(g.target, g.speed, false);
        });
        self.wake_ui();
    }

    fn next_work(&self, mine: u64, timer: &mut Option<crate::win_ffi::TimerPeriodGuard>) -> Work {
        let mut g = self.core();
        loop {
            if g.stop {
                return Work::Stop;
            }
            if let Some(ask) = g.main.take() {
                return Work::Seek(ask);
            }
            let mut nap = None;
            let running = g.running();
            if running != timer.is_some() {
                *timer = running.then(crate::win_ffi::TimerPeriodGuard::acquire_1ms);
            }
            if running {
                let now = self.clock.now();
                let (start, end, cuts) = g.span();
                let mut wake = next_stop(now, end, cuts);
                if let Some(to) = leave_for(now, start, end, cuts) {
                    g.begin_seek(&self.clock, to, SeekKind::Exact, false);
                    self.news.notify_all();
                    continue;
                }
                while g.queue.get(1).is_some_and(|q| q.1 <= ticks(now)) {
                    g.queue.pop_front();
                    g.last_exact = None;
                    g.first_due = false;
                }
                if let Some(q) = g.queue.get(1).filter(|_| g.queue.len() >= g.room) {
                    wake = wake.min(q.1 as f64 / TICKS);
                }
                nap = Some(Duration::from_secs_f64(((wake - now) / g.speed as f64).clamp(0.001, 1.0)));
            }
            let waiting = g.kind == SeekKind::Exact || !g.has_landed();
            let wanted = g.turn == mine && waiting && !g.eof && g.error.is_none();
            let quick_first = !g.has_landed() && g.has_quick && g.quick_done < mine;
            if wanted && !quick_first && (!g.has_landed() || g.queue.len() < g.room) {
                return Work::Decode {
                    landed: g.has_landed(),
                    speed: g.speed,
                    unfocused: g.unfocused,
                    wants_play: g.wants_play,
                };
            }
            g = match nap {
                Some(time) => self.news.wait_timeout(g, time).unwrap_or_else(|e| e.into_inner()).0,
                None => self.news.wait(g).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }
}

enum Work {
    Stop,
    Seek(Ask),
    Decode { landed: bool, speed: f32, unfocused: bool, wants_play: bool },
}

enum Video {
    Direct(DirectVideo),
    Reader(Box<HwVideoReader>, Option<VideoFrame>),
}

struct Player {
    shared: Arc<Shared>,
    path: PathBuf,
    index: Option<Arc<Index>>,
    video: Video,
    pool: Nv12Pool,
    turn: u64,
    scrubbing: bool,
    to: i64,
    land_at: i64,
    maybe: Option<(VideoFrame, i64)>,
    last_out: i64,
    last_queued: i64,
    next_wanted: i64,
    seen: Option<i64>,
    ended: bool,
    gave_nearest: bool,
    glimpse: Option<Instant>,
    failures: u32,
    good: u32,
    caught_up: Instant,
    lag: Lag,
}

#[derive(Default)]
struct Lag {
    speed: f32,
    late: Option<(i64, i64)>,
    jumped: Option<i64>,
    quiet_until: i64,
    tried_card: bool,
}

impl Lag {
    fn restart(&mut self) {
        *self = Self { speed: self.speed, tried_card: self.tried_card, ..Self::default() };
    }

    fn next_role(&mut self, now: i64, behind: i64, speed: f32, jumps: bool, codec: &str, route: &str) -> Option<Role> {
        if self.speed != speed {
            self.restart();
            self.speed = speed;
        }
        let (late_from, lasting, role) = match (codec, route) {
            ("hevc", "direct") if !self.tried_card => (ticks(0.25), ticks(0.4), Role::Card),
            ("hevc", "card") => (ticks(0.4), ticks(1.5), Role::Play),
            _ => return None,
        };
        if speed > 1.0 || now < self.quiet_until {
            return None;
        }
        if behind < ticks(0.15) {
            self.late = None;
        }
        let is_late = behind >= late_from;
        if is_late {
            self.late.get_or_insert((now, behind));
        }
        let stays = is_late && self.late.is_some_and(|(at, was)| now - at >= lasting && behind >= was);
        let jumps_again = jumps && self.jumped.replace(now).is_some_and(|at| now - at < ticks(10.0));
        if !stays && !jumps_again {
            return None;
        }
        self.restart();
        self.tried_card = true;
        self.quiet_until = now + ticks(2.0);
        Some(role)
    }
}

fn min_gap(pictures_per_sec: f64, speed: f32, unfocused: bool) -> i64 {
    if unfocused && pictures_per_sec * speed as f64 > 65.0 {
        ticks(speed as f64 / 69.0)
    } else {
        0
    }
}

impl Player {
    fn frame_time(&self) -> i64 {
        match &self.video {
            Video::Direct(d) => d.frame_time().unwrap_or(0),
            Video::Reader(r, _) => 10_000_000 / r.fps_num.max(1) as i64,
        }
    }

    fn pictures_per_sec(&self) -> f64 {
        match (&self.index, &self.video) {
            (Some(index), Video::Direct(_)) => index.pictures_per_sec(),
            _ => TICKS / self.frame_time().max(1) as f64,
        }
    }

    fn jump(&mut self, to: i64) -> windows::core::Result<i64> {
        self.ended = false;
        let key = match &mut self.video {
            Video::Direct(d) => d.jump(to)?,
            Video::Reader(r, held) => {
                *held = None;
                r.seek(to as f32 / TICKS as f32);
                0
            }
        };
        self.last_out = key - 1;
        Ok(key)
    }

    fn seek(&mut self, ask: Ask) -> windows::core::Result<()> {
        self.turn = ask.turn;
        self.lag.restart();
        self.scrubbing = ask.kind == SeekKind::Scrub;
        self.to = ask.to + SLACK;
        self.seen = None;
        self.maybe = None;
        self.gave_nearest = !ask.show_nearest;
        self.glimpse = (ask.show_nearest && !self.scrubbing).then(Instant::now);
        self.last_queued = i64::MIN;
        self.next_wanted = i64::MIN / 2;
        let is_direct = matches!(self.video, Video::Direct(_));
        self.land_at = match &self.index {
            Some(index) if self.scrubbing => index.shown_from(index.key_at(index.frame_at(self.to))),
            Some(index) => index.frame_at(self.to) - if is_direct { 0 } else { SLACK },
            None => (self.to - MAYBE_BEFORE).max(0),
        };
        if self.scrubbing && !(is_direct && self.index.is_some()) {
            self.land_at = 0;
            return self.jump(ask.to).map(|_| ());
        }
        if let (Some(index), Video::Direct(d)) = (&self.index, &self.video) {
            let key = index.key_pts(index.key_at(self.land_at)).unwrap_or(0);
            if !self.ended && (0..self.land_at).contains(&self.last_out) && key <= d.fed_key() {
                return Ok(());
            }
            return self.jump(self.land_at).map(|_| ());
        }
        self.jump(self.to).map(|_| ())
    }

    fn step(&mut self, from: i64, skip: bool) -> windows::core::Result<Step> {
        match &mut self.video {
            Video::Direct(d) => d.step(),
            Video::Reader(r, held) => {
                let shared = &self.shared;
                let min = if skip { from as f32 / TICKS as f32 - 0.0005 } else { 0.0 };
                match r.read_next_frame_paced(&shared.pool, min, Duration::from_millis(10), &shared.cancel) {
                    ReadFrameResult::Frame(pts, frame) => {
                        *held = Some(frame);
                        Ok(Step::Picture(ticks(pts as f64)))
                    }
                    ReadFrameResult::TimedOut => Ok(Step::Fed),
                    ReadFrameResult::Eof => Ok(Step::End),
                    ReadFrameResult::Error => {
                        Err(MF_E_INVALID_STREAM_DATA.into())
                    }
                }
            }
        }
    }

    fn picture(&mut self) -> Option<VideoFrame> {
        match &mut self.video {
            Video::Direct(d) => d.picture(&mut self.pool).map(VideoFrame::Nv12),
            Video::Reader(_, held) => held.take(),
        }
    }

    fn describe(&self) -> String {
        let (codec, (w, h), decoder) = match &self.video {
            Video::Direct(d) => (d.codec().to_owned(), d.dims(), d.name.as_str()),
            Video::Reader(r, _) => (r.codec(), (r.layout.width, r.layout.height), "windows"),
        };
        let fps = self.pictures_per_sec().round();
        let route = self.route();
        format!("video={codec} {w}x{h} fps={fps} path={route} decoder=\"{decoder}\"")
    }

    fn route(&self) -> &'static str {
        match &self.video {
            Video::Direct(d) if d.is_on_card() => "card",
            Video::Direct(_) => "direct",
            Video::Reader(..) => "reader",
        }
    }

    fn change_decoder(&mut self, role: Role) -> bool {
        let slow = if role == Role::Card { "cpu" } else { "card" };
        let Some(d) = DirectVideo::open(&self.path, self.index.as_ref(), role) else {
            crate::log::warn("player", &format!("{slow} decoder fell behind and no other decoder opened"));
            return false;
        };
        self.video = Video::Direct(d);
        crate::log::warn("player", &format!("{} after: {slow} decoder fell behind", self.describe()));
        true
    }

    fn catch_up(&mut self, pts: i64, speed: f32) -> windows::core::Result<bool> {
        let now = ticks(self.shared.clock.now());
        let behind = now - pts;
        let is_late = behind >= ticks(0.25) && self.caught_up.elapsed() >= Duration::from_millis(500);
        let to = match (&self.index, &self.video) {
            _ if !is_late => None,
            (Some(index), Video::Direct(d)) => {
                index.key_pts(index.key_at(now + ticks(0.1))).filter(|k| *k > d.fed_key())
            }
            _ => (behind > ticks(1.0)).then_some(now),
        };
        let codec = if let Video::Direct(d) = &self.video { d.codec() } else { "" };
        let route = self.route();
        let role = self.lag.next_role(now, behind, speed, to.is_some(), codec, route);
        let to = if role.is_some_and(|role| self.change_decoder(role)) { Some(now) } else { to };
        if let Some(to) = to {
            self.caught_up = Instant::now();
            self.jump(to)?;
        }
        Ok(to.is_some())
    }

    fn decode(&mut self, landed: bool, speed: f32, unfocused: bool, wants_play: bool) -> windows::core::Result<()> {
        let gap = min_gap(self.pictures_per_sec(), speed, unfocused);
        let from = if landed { self.next_wanted } else { self.land_at };
        let pts = match self.step(from, landed || self.gave_nearest)? {
            Step::Fed => return Ok(()),
            Step::End => return self.end_of_file(landed, gap),
            Step::Picture(pts) => pts,
        };
        self.last_out = pts;
        self.seen = Some(pts);
        self.good += 1;
        if self.good >= GOOD_AGAIN {
            self.failures = 0;
        }
        if landed && self.catch_up(pts, speed)? {
            return Ok(());
        }
        let is_direct = matches!(self.video, Video::Direct(_));
        if is_direct && self.index.as_ref().is_some_and(|i| !i.is_shown(pts)) {
            return Ok(());
        }
        let early = pts < from;
        if early && !landed && wants_play && is_direct && self.glimpse.is_some_and(|t| t.elapsed() >= GLIMPSE_GAP) {
            self.glimpse = Some(Instant::now());
            if let Some(frame) = self.picture() {
                self.show_nearest(frame, pts);
            }
            return Ok(());
        }
        if early && (landed || self.gave_nearest || is_direct) || landed && pts <= self.last_queued {
            return Ok(());
        }
        let Some(frame) = self.picture() else {
            return if self.route() == "card" { Err(MF_E_INVALID_STREAM_DATA.into()) } else { Ok(()) };
        };
        if early || self.scrubbing {
            self.gave_nearest = true;
            self.show_nearest(frame, pts);
        } else if landed || self.index.is_some() {
            self.queue([(frame, pts)], landed, gap);
        } else if pts <= self.to {
            self.maybe = Some((frame, pts));
        } else {
            let before = self.maybe.take();
            self.queue(before.into_iter().chain([(frame, pts)]), landed, gap);
        }
        Ok(())
    }

    fn show_nearest(&self, frame: VideoFrame, pts: i64) {
        let mut g = self.shared.core();
        if g.turn == self.turn {
            g.nearest = Some((frame, pts));
            if self.scrubbing {
                g.land(&self.shared.clock);
            }
            drop(g);
            self.shared.wake_ui();
        }
    }

    fn queue(&mut self, frames: impl IntoIterator<Item = (VideoFrame, i64)>, landed: bool, gap: i64) {
        let mut g = self.shared.core();
        if g.turn != self.turn {
            return;
        }
        for (frame, pts) in frames {
            g.queue.push_back((frame, pts));
            self.last_queued = pts;
            self.next_wanted = (self.next_wanted + gap).max(pts - gap);
        }
        g.every_picture = gap == 0 && (g.every_picture || !landed);
        if !landed {
            g.nearest = None;
            g.first_due = true;
            g.land(&self.shared.clock);
            drop(g);
            self.shared.wake_ui();
        }
    }

    fn end_of_file(&mut self, landed: bool, gap: i64) -> windows::core::Result<()> {
        self.ended = true;
        if let Some(last) = self.maybe.take() {
            self.queue([last], landed, gap);
        } else if !landed && !self.scrubbing {
            return match self.seen {
                Some(last) if last < self.land_at => {
                    self.land_at = last;
                    self.jump(last).map(|_| ())
                }
                None if self.index.is_none() && self.land_at > 0 => {
                    self.land_at = (self.land_at - ticks(5.0)).max(0);
                    self.jump(self.land_at).map(|_| ())
                }
                _ => Err(MF_E_INVALID_STREAM_DATA.into()),
            };
        }
        let mut g = self.shared.core();
        if g.turn == self.turn {
            g.eof = true;
            if !g.has_landed() {
                g.land(&self.shared.clock);
            }
            if let (None, Some(last)) = (&self.index, self.seen) {
                g.end = (last + self.frame_time()) as f64 / TICKS;
            }
        }
        drop(g);
        self.shared.wake_ui();
        Ok(())
    }

    fn recover(&mut self, error: windows::core::Error) -> bool {
        self.failures += 1;
        self.good = 0;
        if self.failures == 1 {
            crate::log::warn("player", &format!("video decoder: {error}; opening it again"));
        }
        let landed = self.shared.core().has_landed();
        if self.failures > READ_ERROR_LIMIT {
            if landed {
                self.shared.core().eof = true;
                self.failures = 0;
                return true;
            }
            self.shared.fail(&format!("This video cannot be played: {error}"));
            return false;
        }
        let route = self.route();
        let direct = (self.failures <= REOPEN_LIMIT)
            .then(|| DirectVideo::open(&self.path, self.index.as_ref(), Role::Play))
            .flatten();
        match direct {
            Some(d) => self.video = Video::Direct(d),
            None => match HwVideoReader::open(&self.path, false) {
                Ok(r) => {
                    self.video = Video::Reader(Box::new(r), None);
                    self.land_at = (self.land_at - SLACK).max(0);
                }
                Err(e) => {
                    self.shared.fail(&e);
                    return false;
                }
            },
        }
        if self.route() != route {
            crate::log::warn("player", &format!("{} after: {error}", self.describe()));
        }
        let to = if landed && self.last_queued >= 0 { self.last_queued } else { self.land_at };
        match self.jump(to) {
            Ok(_) => true,
            Err(e) => self.recover(e),
        }
    }

    fn run(mut self) {
        let mut timer = None;
        loop {
            let done = match self.shared.next_work(self.turn, &mut timer) {
                Work::Stop => return,
                Work::Seek(ask) => {
                    if let (Video::Reader(r, _), Some((w, h))) = (&mut self.video, self.shared.core().target_dims) {
                        r.set_target_dims(w, h);
                    }
                    self.seek(ask)
                }
                Work::Decode { landed, speed, unfocused, wants_play } => {
                    self.decode(landed, speed, unfocused, wants_play)
                }
            };
            if let Err(e) = done {
                if !self.recover(e) {
                    self.failures = 0;
                }
            }
        }
    }
}

struct KeyPictures {
    video: DirectVideo,
    pool: Nv12Pool,
    kept: VecDeque<(i64, Nv12Frame)>,
}

impl KeyPictures {
    fn get(&mut self, to: i64, known_key: Option<i64>) -> windows::core::Result<Option<(i64, Nv12Frame)>> {
        let key = match known_key {
            Some(key) => key,
            None => self.video.jump(to)?,
        };
        if let Some(i) = self.kept.iter().position(|k| k.0 == key) {
            let found = self.kept.remove(i);
            self.kept.extend(found);
            return Ok(self.kept.back().cloned());
        }
        if known_key.is_some() {
            self.video.jump(to)?;
        }
        if !self.video.only_key_picture()? {
            return Ok(None);
        }
        let Some(frame) = self.video.picture(&mut self.pool) else {
            return Ok(None);
        };
        self.kept.push_back((key, frame));
        let bytes = |k: &(i64, Nv12Frame)| k.1.data.len();
        while self.kept.len() > 1 && self.kept.iter().map(bytes).sum::<usize>() > KEPT_KEY_BYTES {
            self.kept.pop_front();
        }
        Ok(self.kept.back().cloned())
    }
}

fn run_key_pictures(shared: &Shared, path: &Path, index: Option<Arc<Index>>) {
    let _media = MediaSession::start();
    let open = || {
        let video = DirectVideo::open(path, index.as_ref(), Role::KeyFrames)?;
        Some(KeyPictures { video, pool: Nv12Pool::default(), kept: VecDeque::new() })
    };
    let key_of = |to: i64| {
        let i = index.as_ref()?;
        i.key_pts(i.key_at(i.frame_at(to + SLACK)))
    };
    let is_hidden = |key: i64| index.as_ref().is_some_and(|i| !i.is_shown(key));
    let mut pictures = open();
    let mut failures = 0;
    let mut ahead: VecDeque<i64> = VecDeque::new();
    while let Some(p) = &mut pictures {
        let ask = {
            let mut g = shared.core();
            loop {
                if g.stop {
                    return;
                }
                if g.quick.is_some_and(|ask| key_of(ask.to).is_some_and(is_hidden)) {
                    let ask = g.quick.take();
                    g.main = g.main.or(ask.filter(|a| a.kind == SeekKind::Scrub));
                    g.quick_done = g.turn;
                    shared.news.notify_all();
                }
                if let Some(ask) = g.quick.take() {
                    break Some(ask);
                }
                if !ahead.is_empty() {
                    break None;
                }
                g = shared.news.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        let Some(to) = ask.map(|a| a.to).or_else(|| ahead.pop_front()) else {
            continue;
        };
        let got = p.get(to, key_of(to));
        match &got {
            Ok(_) => failures = 0,
            Err(e) => {
                failures += 1;
                crate::log::warn("player", &format!("key picture decoder: {e}"));
                pictures = if failures <= REOPEN_LIMIT { open() } else { None };
            }
        }
        let Some(ask) = ask else {
            continue;
        };
        let mut g = shared.core();
        let mut new_picture = false;
        let fits = g.turn == ask.turn || (g.kind == SeekKind::Scrub && ask.kind == SeekKind::Scrub);
        if fits && !g.has_landed() {
            let current = g.turn == ask.turn;
            let to_now = ticks(g.target);
            if let Ok(Some((key, frame))) = got {
                g.nearest = Some((VideoFrame::Nv12(frame), key));
                if g.kind == SeekKind::Scrub && (current || key_of(to_now) == Some(key)) {
                    g.quick = None;
                    g.land(&shared.clock);
                }
                new_picture = true;
            } else if g.kind == SeekKind::Scrub && current {
                g.main = Some(ask);
            }
        }
        g.quick_done = g.quick_done.max(ask.turn);
        drop(g);
        shared.news.notify_all();
        if new_picture {
            shared.wake_ui();
        }
        if ask.kind == SeekKind::Scrub {
            if let Some(index) = &index {
                let k = index.key_at(index.frame_at(ask.to + SLACK));
                let near = [k.checked_add(1), k.checked_sub(1), k.checked_add(2), k.checked_sub(2)];
                ahead = near.into_iter().flatten().filter_map(|k| index.key_pts(k)).filter(|k| !is_hidden(*k)).collect();
            }
        }
    }
    shared.change(|g| {
        g.has_quick = false;
        g.quick_done = u64::MAX;
        if let Some(ask) = g.quick.take().filter(|_| !g.has_landed()) {
            g.main.get_or_insert(ask);
        }
    });
}

fn run_sound(shared: &Arc<Shared>, path: &Path, tracks: &Arc<Vec<Mp4Track>>) {
    let _media = MediaSession::start();
    let specs = probe_audio_track_specs(path, &shared.cancel);
    let count = specs.len();
    let open = |ord: usize, stream: u32| Voice::open(path, tracks, count - ord, stream);
    let mut voices = Vec::new();
    let mut infos = Vec::new();
    for (ord, stream, label) in &specs {
        if let Some(voice) = open(*ord, *stream) {
            infos.push((AudioTrackInfo { track_idx: *ord, label: label.clone(), peaks: vec![0.05; 128] }, *stream, voice.whole()));
            voices.push((*ord, voice));
        }
    }
    {
        let mut g = shared.core();
        g.audio_tracks = infos.iter().map(|i| i.0.clone()).collect();
        g.audio_pending = false;
    }
    shared.wake_ui();
    if voices.is_empty() {
        shared.clock.no_sound();
        return;
    }
    thread::scope(|scope| {
        scope.spawn(|| {
            let _media = MediaSession::start();
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            let wait_or_stop = || {
                wait_for_seeks(&shared.cancel);
                shared.cancel.load(Ordering::Acquire)
            };
            for (info, stream, whole) in &infos {
                let voice = open(info.track_idx, *stream);
                let Some(blocks) = voice.and_then(|v| v.blocks(whole, wait_or_stop)) else {
                    continue;
                };
                let peaks = peaks_of_blocks(&blocks, 128);
                shared.change(|g| {
                    if let Some(t) = g.audio_tracks.iter_mut().find(|t| t.track_idx == info.track_idx) {
                        t.peaks = peaks;
                    }
                });
                shared.wake_ui();
            }
        });
        sound::run(&shared.clock, voices);
    });
}

fn run_player(shared: &Arc<Shared>, path: &Path, zero_copy: bool) {
    let _media = MediaSession::start();
    let tracks = Arc::new(crate::remuxer::read_mp4_tracks(path).unwrap_or_default());
    let index = Index::new(tracks.clone()).map(Arc::new);
    thread::scope(|scope| {
        scope.spawn(|| run_sound(shared, path, &tracks));
        let direct = (!zero_copy).then(|| DirectVideo::open(path, index.as_ref(), Role::Play)).flatten();
        let video = match direct {
            Some(d) => Video::Direct(d),
            None => match HwVideoReader::open(path, zero_copy) {
                Ok(r) => Video::Reader(Box::new(r), None),
                Err(e) => {
                    shared.fail(&format!("This video cannot be opened: {e}"));
                    return;
                }
            },
        };
        let is_direct = matches!(video, Video::Direct(_));
        let (w, h, nv12) = match &video {
            Video::Direct(d) => (d.dims().0, d.dims().1, true),
            Video::Reader(r, _) => (r.layout.width, r.layout.height, r.emit_nv12),
        };
        shared.change(|g| {
            g.opened = true;
            g.has_quick = is_direct;
            g.room = if zero_copy { 6 } else { buffer_capacity_for_mode(w, h, nv12) };
            if let Some(index) = &index {
                g.end = index.end as f64 / TICKS;
            }
            g.target = g.target.min(g.end);
            if is_direct {
                g.quick = g.main;
                if g.kind == SeekKind::Scrub {
                    g.main = None;
                }
            }
        });
        if is_direct {
            let index = index.clone();
            scope.spawn(move || run_key_pictures(shared, path, index));
        }
        let player = Player {
            shared: shared.clone(),
            path: path.to_path_buf(),
            index,
            video,
            pool: Nv12Pool::default(),
            turn: 0,
            scrubbing: false,
            to: 0,
            land_at: 0,
            maybe: None,
            last_out: -1,
            last_queued: i64::MIN,
            next_wanted: 0,
            seen: None,
            ended: false,
            gave_nearest: false,
            glimpse: None,
            failures: 0,
            good: 0,
            caught_up: Instant::now(),
            lag: Lag::default(),
        };
        crate::log::info("player", &player.describe());
        player.run();
    });
}

pub struct VideoDecoder {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl VideoDecoder {
    pub fn open(path: &Path, duration_hint_secs: f32) -> Result<Self, String> {
        Self::open_with_ctx(path, duration_hint_secs, None, false)
    }

    pub fn open_with_ctx(
        path: &Path,
        duration_hint_secs: f32,
        ctx: Option<egui::Context>,
        initial_zero_copy: bool,
    ) -> Result<Self, String> {
        if !path.exists() {
            return Err("Video file does not exist".to_owned());
        }
        let end = if duration_hint_secs > 0.0 { duration_hint_secs as f64 } else { 30.0 };
        let shared = Arc::new(Shared {
            core: Mutex::new(Core::new(end)),
            news: Condvar::new(),
            clock: Clock::new()?,
            cancel: AtomicBool::new(false),
            ctx,
            pool: FrameBufferPool::new(),
        });
        let (path, mine) = (path.to_path_buf(), shared.clone());
        let worker = thread::spawn(move || run_player(&mine, &path, initial_zero_copy));
        Ok(Self { shared, worker: Some(worker) })
    }

    pub fn seek_to(&self, secs: f64, kind: SeekKind) -> SeekId {
        let mut g = self.shared.core();
        let landed = g.seek(&self.shared.clock, secs, kind);
        let id = g.asked;
        drop(g);
        self.shared.news.notify_all();
        if landed {
            self.shared.wake_ui();
        }
        id
    }

    pub fn status(&self) -> PlayerStatus {
        self.shared.core().status(&self.shared.clock)
    }

    pub fn take_frame(&self) -> Option<(VideoFrame, f64, SeekId, Shown)> {
        let mut g = self.shared.core();
        let made_room = g.pick(&self.shared.clock);
        let taken = g.taken.take();
        drop(g);
        if made_room {
            self.shared.news.notify_all();
        }
        let t = taken?;
        Some((t.frame, t.pts as f64 / TICKS, t.seek, t.shown))
    }

    pub fn set_playing(&self, playing: bool) {
        self.shared.change_if(|g| g.set_playing(&self.shared.clock, playing));
    }

    pub fn set_speed(&self, speed: f32) {
        self.shared.change_if(|g| g.set_speed(&self.shared.clock, crate::stretch::clip_speed(speed)));
    }

    pub fn set_audio_gain(&self, gain: f32) {
        self.shared.clock.set_gain(gain.clamp(0.0, 1.0));
    }

    pub fn set_edit_state(
        &self,
        muted_tracks: Vec<usize>,
        audio_mute_ranges: Vec<(usize, f32, f32)>,
        cut_ranges: Vec<(f32, f32)>,
    ) {
        self.shared.clock.set_mix(|m| {
            m.muted_tracks = muted_tracks;
            m.mute_ranges = audio_mute_ranges;
        });
        self.shared.change_if(|g| std::mem::replace(&mut g.cuts, cut_ranges.clone()) != cut_ranges);
    }

    pub fn set_trim_range(&self, start_secs: f64, end_secs: f64) {
        let trim = (start_secs, end_secs);
        self.shared.change_if(|g| std::mem::replace(&mut g.trim, trim) != trim);
    }

    pub fn set_track_volumes(&self, volumes: Vec<(usize, f32)>) {
        self.shared.clock.set_mix(|m| m.volumes = volumes);
    }

    pub fn set_unfocused(&self, unfocused: bool) {
        self.shared.core().unfocused = unfocused;
    }

    pub fn set_target_dims(&self, w: u32, h: u32) {
        self.shared.core().target_dims = Some((w, h));
    }

    pub fn audio_tracks(&self) -> Vec<AudioTrackInfo> {
        self.shared.core().audio_tracks.clone()
    }

    pub fn audio_pending(&self) -> bool {
        self.shared.core().audio_pending
    }

    pub fn recycle_frame_pixels(&self, pixels: Vec<Color32>) {
        self.shared.pool.recycle(pixels);
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Ordering::Release);
        self.shared.clock.stop();
        self.shared.change(|g| {
            g.stop = true;
            g.gate = None;
        });
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(pts: i64) -> (VideoFrame, i64) {
        let frame = Nv12Frame {
            width: 2,
            height: 2,
            stride: 2,
            coded_height: 2,
            crop_x: 0,
            crop_y: 0,
            yuv_matrix_bit: 1,
            nominal_range: 1,
            data: Arc::default(),
            seq: 0,
        };
        (VideoFrame::Nv12(frame), pts)
    }

    fn at(secs: f64) -> i64 {
        ticks(secs)
    }

    fn silent_clock() -> Clock {
        let clock = Clock::new().unwrap();
        clock.no_sound();
        clock
    }

    fn landed(clock: &Clock, playing: bool) -> Core {
        let mut g = Core::new(10.0);
        g.opened = true;
        g.set_playing(clock, playing);
        g.main = None;
        g.land(clock);
        g
    }

    #[test]
    fn playback_loops_inside_the_trim_and_around_cuts() {
        let cuts = [(2.0, 3.0), (3.0, 4.0), (6.0, 7.0)];
        let leave = |now| leave_for(now, 1.0, 9.0, &cuts);
        assert_eq!([1.0, 1.9, 4.5, 8.9].map(leave), [None; 4]);
        assert_eq!([2.0, 3.5, 6.2].map(leave), [Some(4.0), Some(4.0), Some(7.0)]);
        assert_eq!([0.5, 9.0, 12.0].map(leave), [Some(1.0); 3]);
        assert_eq!(leave_for(9.1, 2.5, 9.0, &cuts), Some(4.0));
        assert_eq!(leave_for(8.0, 1.0, 9.0, &[(7.5, 9.0)]), Some(1.0));
        assert_eq!(leave_for(5.0, 1.0, 9.0, &[(0.0, 9.0)]), None);
        assert_eq!([1.0, 2.5, 8.0].map(|now| next_stop(now, 9.0, &cuts)), [2.0, 2.0, 9.0]);
    }

    #[test]
    fn a_newer_seek_removes_every_older_picture() {
        let clock = silent_clock();
        let mut g = landed(&clock, false);
        g.has_quick = true;
        g.queue.push_back(picture(at(0.0)));
        assert!(g.pick(&clock) && g.taken.is_some());
        g.queue.push_back(picture(at(0.1)));
        g.error = Some(String::new());
        g.seek(&clock, 5.0, SeekKind::Exact);
        assert!(g.error.is_none() && g.taken.is_none() && g.queue.is_empty() && !g.has_landed());
        assert_eq!(g.status(&clock).state, PlayState::Seeking);
        assert_eq!((g.quick.unwrap().to, g.main.unwrap().to), (at(5.0), at(5.0)));
        g.nearest = Some(picture(at(4.0)));
        g.pick(&clock);
        let near = g.taken.take().unwrap();
        assert_eq!((near.shown, near.seek, near.pts), (Shown::Nearest, SeekId(1), at(4.0)));
        g.nearest = Some(picture(at(4.0)));
        g.seek(&clock, 7.0, SeekKind::Scrub);
        g.pick(&clock);
        assert!(g.taken.is_none() && g.main.is_none() && g.quick.unwrap().to == at(7.0));
        assert_eq!((g.status(&clock).target_secs, g.status(&clock).landed), (7.0, Some(SeekId(0))));
    }

    #[test]
    fn playing_during_a_seek_waits_for_its_picture() {
        let clock = silent_clock();
        let mut g = landed(&clock, true);
        assert_eq!(g.status(&clock).state, PlayState::Playing);
        g.set_playing(&clock, false);
        let id = g.seek(&clock, 5.0, SeekKind::Exact);
        assert!(!id);
        let turn = g.turn;
        g.set_playing(&clock, true);
        g.seek(&clock, 5.0, SeekKind::Exact);
        assert_eq!((g.turn, g.asked), (turn, SeekId(2)));
        thread::sleep(Duration::from_millis(5));
        assert_eq!(clock.now(), 5.0);
        g.land(&clock);
        thread::sleep(Duration::from_millis(5));
        assert!(clock.now() > 5.0);
        assert_eq!((g.status(&clock).state, g.landed), (PlayState::Playing, Some(SeekId(2))));
        g.set_playing(&clock, false);
        let held = clock.now();
        thread::sleep(Duration::from_millis(5));
        assert_eq!((clock.now(), g.target, g.turn), (held, held, turn));
        g.set_playing(&clock, true);
        assert_eq!((g.turn, g.has_landed()), (turn, true));
        assert_eq!([2.0, 2.0].map(|speed| g.set_speed(&clock, speed)), [true, false]);
    }

    #[test]
    fn a_scrub_holds_until_playback_is_wanted() {
        let clock = silent_clock();
        let mut g = landed(&clock, true);
        g.has_quick = true;
        g.seek(&clock, 4.0, SeekKind::Scrub);
        g.land(&clock);
        thread::sleep(Duration::from_millis(5));
        assert_eq!((g.status(&clock).state, clock.now()), (PlayState::Paused, 4.0));
        assert!(!g.set_playing(&clock, true));
        g.set_playing(&clock, false);
        g.set_playing(&clock, true);
        let s = g.status(&clock);
        assert_eq!((s.state, s.target_secs, s.seek), (PlayState::Seeking, 4.0, SeekId(1)));
        assert_eq!(g.main.unwrap().kind, SeekKind::Exact);
    }

    #[test]
    fn a_short_step_uses_the_pictures_already_there() {
        let clock = silent_clock();
        let mut g = landed(&clock, false);
        g.first_due = true;
        g.queue.extend([0.0, 0.1, 0.2, 0.3].map(|t| picture(at(t))));
        g.pick(&clock);
        let turn = g.turn;
        assert!(g.seek(&clock, 0.25, SeekKind::Exact));
        g.pick(&clock);
        assert_eq!((g.turn, g.taken.take().unwrap().pts), (turn, at(0.2)));
        assert!(g.seek(&clock, 0.2, SeekKind::Exact));
        g.pick(&clock);
        assert_eq!(g.taken.take().unwrap().pts, at(0.2));
        assert!(!g.seek(&clock, 0.35, SeekKind::Exact));
        assert_eq!((g.turn, g.landed), (turn + 1, Some(SeekId(2))));
    }

    #[test]
    fn slow_hevc_moves_to_the_card_once_and_back_once() {
        let run = |lag: &mut Lag, from: f64, to: f64, speed, codec, route, behind: &dyn Fn(f64) -> f64| {
            let mut times = (0..).map(|i| from + i as f64 / 60.0).take_while(|t| *t < to);
            times.find_map(|t| lag.next_role(at(t), at(behind(t)), speed, false, codec, route).map(|r| (r, t)))
        };
        let growing = |t: f64| t / 6.0;
        let (role, when) = run(&mut Lag::default(), 0.0, 9.0, 1.0, "hevc", "direct", &growing).unwrap();
        assert!(role == Role::Card && (1.89..1.95).contains(&when), "{when}");
        for (speed, codec, route) in [(1.25, "hevc", "direct"), (1.0, "h264", "direct"), (1.0, "", "reader"), (2.0, "hevc", "card")] {
            assert_eq!(run(&mut Lag::default(), 0.0, 9.0, speed, codec, route, &growing), None);
        }
        let short = |t: f64| if t % 1.0 < 0.35 { 0.3 } else { 0.0 };
        let recovering = |t: f64| 1.5 - t / 2.0;
        assert_eq!(run(&mut Lag::default(), 0.0, 9.0, 1.0, "hevc", "direct", &short), None);
        assert_eq!(run(&mut Lag::default(), 0.0, 3.0, 1.0, "hevc", "direct", &recovering), None);

        let mut lag = Lag::default();
        let (_, moved) = run(&mut lag, 0.0, 9.0, 1.0, "hevc", "direct", &growing).unwrap();
        let (role, when) = run(&mut lag, moved, 20.0, 1.0, "hevc", "card", &|_| 0.5).unwrap();
        assert!(role == Role::Play && (3.49..3.6).contains(&(when - moved)), "{when}");
        lag.restart();
        assert_eq!(run(&mut lag, when, 60.0, 1.0, "hevc", "direct", &growing), None);
    }

    #[test]
    fn a_second_jump_to_catch_up_counts_as_slow_but_a_seek_starts_over() {
        let jump = |lag: &mut Lag, t: f64| {
            assert_eq!(lag.next_role(at(t - 0.1), 0, 1.0, false, "hevc", "direct"), None);
            lag.next_role(at(t), at(0.26), 1.0, true, "hevc", "direct")
        };
        let mut lag = Lag::default();
        assert_eq!([1.0, 12.0].map(|t| jump(&mut lag, t)), [None, None]);
        lag.restart();
        assert_eq!([13.0, 15.0].map(|t| jump(&mut lag, t)), [None, Some(Role::Card)]);
        assert_eq!([16.0, 18.0, 19.0].map(|t| jump(&mut lag, t)), [None; 3]);
    }

    #[test]
    fn only_a_window_in_the_background_skips_pictures() {
        for (fps, speed) in [(30.0, 0.5), (60.0, 2.0), (120.0, 1.0), (120.0, 2.0)] {
            assert_eq!(min_gap(fps, speed, false), 0);
        }
        assert_eq!([(60.0, 1.0), (120.0, 0.5)].map(|(fps, speed)| min_gap(fps, speed, true)), [0, 0]);
        assert_eq!([1.0, 2.0].map(|speed| min_gap(120.0, speed, true)), [at(1.0 / 69.0), at(2.0 / 69.0)]);
    }

    #[test]
    fn playback_never_shows_a_picture_past_a_cut() {
        let clock = silent_clock();
        let mut g = landed(&clock, true);
        g.cuts = vec![(0.002, 5.0)];
        g.queue.extend([0.0, 0.0005, 0.002].map(|t| picture(at(t))));
        thread::sleep(Duration::from_millis(10));
        g.pick(&clock);
        assert_eq!((g.taken.unwrap().pts, g.queue.len()), (at(0.0005), 1));
    }
}
