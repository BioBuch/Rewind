use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::config::{auto_clip_game_spec, AutoClipConfig, AutoClipSensitivity};

const CS2_GSI_DEFAULT_PORT: u16 = 43821;
const MAX_BURST_WINDOW_SECS: f64 = 90.0;
const MIN_POST_BUFFER_SECS: u32 = 3;
const AUDIO_CORROBORATION_BOOST: f32 = 0.35;
const STANDALONE_CONFIDENCE_THRESHOLD: f32 = 0.7;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoClipEventKind {
    Kill,
    HeadshotKill,
    MultiKill(u32),
    ClutchOrAce,
    Victory,
    AudioExcitement,
    AudioKillCue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoClipEvent {
    pub game: String,
    pub kind: AutoClipEventKind,
    pub label: String,
    /// Confidence in `0.0..=1.0`.
    pub confidence: f32,
    pub timestamp_secs: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BurstSession {
    pub game: String,
    pub first_event_at: f64,
    pub last_event_at: f64,
    pub kill_count: u32,
    #[serde(default)]
    pub has_non_kill: bool,
    pub best_label: String,
    pub max_confidence: f32,
    pub tail_deadline: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurstResult {
    pub game: String,
    pub label: String,
    pub kill_count: u32,
}

#[derive(Debug, Clone, Default)]
pub struct AutoClipBurstEngine {
    pub active_session: Option<BurstSession>,
    pub last_saved_at: Option<f64>,
    pub allow_standalone_audio: bool,
}

impl AutoClipBurstEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_standalone_audio(mut self, allow: bool) -> Self {
        self.allow_standalone_audio = allow;
        self
    }

    pub fn push_event(
        &mut self,
        ev: AutoClipEvent,
        now_secs: f64,
        merge_window_secs: u32,
        cooldown_secs: u32,
        post_buffer_secs: u32,
    ) -> Option<String> {
        let confidence = ev.confidence.clamp(0.0, 1.0);
        let tail_extend = post_buffer_secs.max(MIN_POST_BUFFER_SECS) as f64;

        if self
            .active_session
            .as_ref()
            .is_some_and(|session| session.game != ev.game)
        {
            self.active_session = None;
        }

        if let Some(session) = &mut self.active_session {
            if now_secs - session.last_event_at > merge_window_secs as f64 {
                return None;
            }

            session.last_event_at = now_secs;
            session.tail_deadline =
                (now_secs + tail_extend).min(session.first_event_at + MAX_BURST_WINDOW_SECS);

            match ev.kind {
                AutoClipEventKind::AudioExcitement => {
                    session.max_confidence =
                        (session.max_confidence + AUDIO_CORROBORATION_BOOST).min(1.0);
                }
                AutoClipEventKind::Kill
                | AutoClipEventKind::HeadshotKill
                | AutoClipEventKind::AudioKillCue => {
                    session.kill_count += 1;
                    session.max_confidence = session.max_confidence.max(confidence);
                    if let Some(upgraded) = multikill_label(session.kill_count) {
                        session.best_label = upgraded;
                    } else if confidence >= session.max_confidence && !ev.label.is_empty() {
                        session.best_label = ev.label;
                    }
                }
                AutoClipEventKind::MultiKill(n) => {
                    session.kill_count = session.kill_count.max(n.max(1));
                    session.max_confidence = session.max_confidence.max(confidence);
                    if let Some(upgraded) = multikill_label(session.kill_count) {
                        session.best_label = upgraded;
                    } else if !ev.label.is_empty() {
                        session.best_label = ev.label;
                    }
                }
                AutoClipEventKind::ClutchOrAce | AutoClipEventKind::Victory => {
                    session.has_non_kill = true;
                    session.max_confidence = session.max_confidence.max(confidence);
                    if session.kill_count < 5 && !ev.label.is_empty() {
                        session.best_label = ev.label;
                    }
                }
            }

            return Some(session.best_label.clone());
        }

        if let Some(last_saved) = self.last_saved_at {
            if now_secs - last_saved < cooldown_secs as f64 {
                return None;
            }
        }

        if matches!(ev.kind, AutoClipEventKind::AudioExcitement)
            && !self.allow_standalone_audio
            && confidence < STANDALONE_CONFIDENCE_THRESHOLD
        {
            return None;
        }

        let kill_count = match ev.kind {
            AutoClipEventKind::Kill
            | AutoClipEventKind::HeadshotKill
            | AutoClipEventKind::AudioKillCue => 1,
            AutoClipEventKind::MultiKill(n) => n.max(1),
            AutoClipEventKind::ClutchOrAce
            | AutoClipEventKind::Victory
            | AutoClipEventKind::AudioExcitement => 0,
        };

        let best_label = if let Some(mk) = multikill_label(kill_count) {
            mk
        } else if !ev.label.is_empty() {
            ev.label
        } else {
            default_label(&ev.kind).to_string()
        };

        let has_non_kill = matches!(
            ev.kind,
            AutoClipEventKind::ClutchOrAce
                | AutoClipEventKind::Victory
                | AutoClipEventKind::AudioExcitement
        );

        let session = BurstSession {
            game: ev.game,
            first_event_at: now_secs,
            last_event_at: now_secs,
            kill_count,
            has_non_kill,
            best_label: best_label.clone(),
            max_confidence: confidence,
            tail_deadline: (now_secs + tail_extend).min(now_secs + MAX_BURST_WINDOW_SECS),
        };
        self.active_session = Some(session);
        Some(best_label)
    }

    pub fn poll_ready(&mut self, now_secs: f64) -> Option<BurstResult> {
        self.poll_ready_with_min_kills(now_secs, 1, 0)
    }

    pub fn poll_ready_with_min_kills(
        &mut self,
        now_secs: f64,
        min_kills: u8,
        merge_window_secs: u32,
    ) -> Option<BurstResult> {
        let min_k = u32::from(min_kills.clamp(1, 5));
        let session = self.active_session.as_ref()?;
        let qualified = session.has_non_kill || session.kill_count >= min_k;
        if qualified {
            if now_secs < session.tail_deadline {
                return None;
            }
            let session = self.active_session.take()?;
            return Some(BurstResult {
                game: session.game,
                label: session.best_label,
                kill_count: session.kill_count,
            });
        }
        let expire_after = (merge_window_secs as f64).max(session.tail_deadline - session.last_event_at);
        if now_secs - session.last_event_at >= expire_after {
            self.active_session = None;
        }
        None
    }

    pub fn mark_saved(&mut self, now_secs: f64) {
        self.last_saved_at = Some(now_secs);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoClipDiagnostics {
    pub events_seen: u64,
    pub events_allowed: u64,
    pub events_skipped: u64,
    pub triggers: u64,
    pub saves_ok: u64,
    pub saves_failed: u64,
    pub last_event_label: Option<String>,
    pub last_event_unix: i64,
    pub last_skip_reason: Option<String>,
    pub last_save_error: Option<String>,
}

impl AutoClipDiagnostics {
    pub fn summary(&self, now_unix: i64) -> String {
        let mut parts = Vec::new();
        if let Some(label) = &self.last_event_label {
            let ago = now_unix.saturating_sub(self.last_event_unix).max(0);
            let ago_text = if ago < 60 {
                format!("{ago}s ago")
            } else if ago < 3600 {
                format!("{}m ago", ago / 60)
            } else {
                format!("{}h ago", ago / 3600)
            };
            parts.push(format!("Last event: {label} - {ago_text}"));
        } else {
            parts.push("No events yet".to_owned());
        }
        parts.push(format!(
            "{} clips saved, {} failed",
            self.saves_ok, self.saves_failed
        ));
        if let Some(err) = &self.last_save_error {
            parts.push(format!("Last error: {err}"));
        } else if self.events_skipped > 0 {
            match &self.last_skip_reason {
                Some(reason) => parts.push(format!("{} skipped: {reason}", self.events_skipped)),
                None => parts.push(format!("{} skipped", self.events_skipped)),
            }
        }
        parts.join(" | ")
    }
}

fn multikill_label(kill_count: u32) -> Option<String> {
    match kill_count {
        0 | 1 => None,
        2 => Some("Double Kill (2x)".to_string()),
        3 => Some("Triple Kill (3x)".to_string()),
        4 => Some("Quadra Kill (4x)".to_string()),
        n => Some(format!("Ace / Pentakill ({n}x)")),
    }
}

fn default_label(kind: &AutoClipEventKind) -> &'static str {
    match kind {
        AutoClipEventKind::Kill => "Kill",
        AutoClipEventKind::HeadshotKill => "Headshot Kill",
        AutoClipEventKind::MultiKill(_) => "Multi Kill",
        AutoClipEventKind::ClutchOrAce => "Clutch / Ace",
        AutoClipEventKind::Victory => "Victory",
        AutoClipEventKind::AudioExcitement => "Audio Spike",
        AutoClipEventKind::AudioKillCue => "Kill Sound",
    }
}

pub fn auto_clip_cues_wanted(ac_cfg: &AutoClipConfig, active_game: Option<&str>) -> bool {
    let Some(spec) = active_game
        .and_then(AutoClipConfig::match_game_id)
        .and_then(auto_clip_game_spec)
    else {
        return false;
    };
    if !spec.caps.kill_sounds {
        return false;
    }
    let rule = ac_cfg.rule_for_game(spec.id);
    rule.enabled && ac_cfg.clip_kills && rule.clip_kills
}

pub fn auto_clip_audio_wanted(ac_cfg: &AutoClipConfig, active_game: Option<&str>) -> bool {
    let Some(spec) = active_game
        .and_then(AutoClipConfig::match_game_id)
        .and_then(auto_clip_game_spec)
    else {
        return ac_cfg.audio_spike_enabled;
    };
    let rule = ac_cfg.rule_for_game(spec.id);
    if !rule.enabled {
        return false;
    }
    if spec.caps.audio {
        rule.clip_highlights
    } else {
        ac_cfg.audio_spike_enabled
    }
}

pub fn auto_clip_event_allowed(ev: &AutoClipEvent, ac_cfg: &AutoClipConfig) -> bool {
    let Some(spec) = AutoClipConfig::match_game_id(&ev.game).and_then(auto_clip_game_spec) else {
        return match ev.kind {
            AutoClipEventKind::Kill | AutoClipEventKind::HeadshotKill => ac_cfg.clip_kills,
            AutoClipEventKind::MultiKill(_) | AutoClipEventKind::ClutchOrAce => {
                ac_cfg.clip_multikills
            }
            AutoClipEventKind::Victory => ac_cfg.clip_wins,
            AutoClipEventKind::AudioExcitement => ac_cfg.audio_spike_enabled,
            AutoClipEventKind::AudioKillCue => false,
        };
    };
    let rule = ac_cfg.rule_for_game(spec.id);
    if !rule.enabled {
        return false;
    }
    match ev.kind {
        AutoClipEventKind::Kill | AutoClipEventKind::HeadshotKill => {
            spec.caps.kills && ac_cfg.clip_kills && rule.clip_kills
        }
        AutoClipEventKind::MultiKill(_) | AutoClipEventKind::ClutchOrAce => {
            spec.caps.multikills && ac_cfg.clip_multikills && rule.clip_multikills
        }
        AutoClipEventKind::Victory => spec.caps.wins && ac_cfg.clip_wins && rule.clip_wins,
        AutoClipEventKind::AudioExcitement => {
            if spec.caps.audio {
                rule.clip_highlights
            } else {
                ac_cfg.audio_spike_enabled
            }
        }
        AutoClipEventKind::AudioKillCue => {
            spec.caps.kill_sounds && ac_cfg.clip_kills && rule.clip_kills
        }
    }
}

pub fn auto_clip_sources(ac_cfg: &AutoClipConfig, active_game: Option<&str>) -> Vec<&'static str> {
    let Some(game_name) = active_game else {
        return Vec::new();
    };
    let Some(spec) = AutoClipConfig::match_game_id(game_name).and_then(auto_clip_game_spec) else {
        return if ac_cfg.audio_spike_enabled {
            vec!["Audio"]
        } else {
            Vec::new()
        };
    };
    let rule = ac_cfg.rule_for_game(spec.id);
    if !rule.enabled {
        return Vec::new();
    }
    let mut sources = Vec::new();
    if ac_cfg.screen_kills_on(spec.id) {
        sources.push("Screen");
    }
    let source_switch_on = match spec.id {
        "cs2" | "dota2" => ac_cfg.cs2_gsi_enabled,
        "lol" => ac_cfg.lol_live_enabled,
        _ => spec.source_kind == "Logs",
    };
    let any_rule_event_on = (spec.caps.kills && ac_cfg.clip_kills && rule.clip_kills)
        || (spec.caps.multikills && ac_cfg.clip_multikills && rule.clip_multikills)
        || (spec.caps.wins && ac_cfg.clip_wins && rule.clip_wins);
    if source_switch_on && any_rule_event_on {
        sources.push(match spec.id {
            "cs2" | "dota2" => "Game Events",
            "lol" => "LoL Events",
            _ => "Game Logs",
        });
    }
    if spec.caps.audio {
        if rule.clip_highlights {
            sources.push("Audio");
        }
    } else if ac_cfg.audio_spike_enabled {
        sources.push("Audio");
    }
    if spec.caps.kill_sounds && ac_cfg.clip_kills && rule.clip_kills {
        sources.push("Kill Sounds");
    }
    sources
}

pub fn kill_marks_possible(ac_cfg: &AutoClipConfig, game_name: &str) -> bool {
    AutoClipConfig::match_game_id(game_name).is_some_and(|id| match id {
        "cs2" | "dota2" => ac_cfg.cs2_gsi_enabled && ac_cfg.rule_for_game(id).enabled,
        "lol" => ac_cfg.lol_live_enabled && ac_cfg.rule_for_game(id).enabled,
        _ => ac_cfg.screen_kills_on(id),
    })
}

#[derive(Debug, Clone, Default)]
pub struct Cs2GsiState {
    pub initialized: bool,
    pub last_match_kills: Option<u32>,
    pub last_round_kills: u32,
    pub last_round_killhs: u32,
    pub last_round_phase: Option<String>,
    pub last_player_team: Option<String>,
    pub round_win_emitted: bool,
}

pub fn parse_cs2_gsi_json(
    json: &str,
    state: &mut Cs2GsiState,
    now_secs: f64,
) -> Vec<AutoClipEvent> {
    let Ok(val) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    parse_cs2_gsi_value(&val, state, now_secs)
}

fn parse_cs2_gsi_value(
    val: &Value,
    state: &mut Cs2GsiState,
    now_secs: f64,
) -> Vec<AutoClipEvent> {
    let mut events = Vec::new();

    let round_phase = val.pointer("/round/phase").and_then(|v| v.as_str());
    let map_phase = val.pointer("/map/phase").and_then(|v| v.as_str());
    let is_warmup = map_phase.is_some_and(|p| p.eq_ignore_ascii_case("warmup"));
    let spectating = matches!(
        (
            val.pointer("/provider/steamid").and_then(|v| v.as_str()),
            val.pointer("/player/steamid").and_then(|v| v.as_str()),
        ),
        (Some(provider_id), Some(player_id))
            if !provider_id.is_empty() && !player_id.is_empty() && provider_id != player_id
    );

    if spectating {
        if let Some(phase) = round_phase {
            let was_over = state.last_round_phase.as_deref() == Some("over");
            if phase != "over" && was_over {
                state.last_round_kills = 0;
                state.last_round_killhs = 0;
                state.round_win_emitted = false;
            }
            if state.last_round_phase.as_deref() != Some(phase) {
                state.last_round_phase = Some(phase.to_string());
            }
        }
        return events;
    }

    if let Some(pt) = val
        .pointer("/player/team")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        state.last_player_team = Some(pt.to_string());
    }

    if !state.initialized {
        state.initialized = true;
        if let Some(rk) = val.pointer("/player/state/round_kills").and_then(|v| v.as_u64()) {
            state.last_round_kills = rk as u32;
        }
        if let Some(hs) = val
            .pointer("/player/state/round_killhs")
            .and_then(|v| v.as_u64())
        {
            state.last_round_killhs = hs as u32;
        }
        if let Some(mk) = val
            .pointer("/player/match_stats/kills")
            .and_then(|v| v.as_u64())
        {
            state.last_match_kills = Some(mk as u32);
        }
        if let Some(phase) = round_phase {
            state.last_round_phase = Some(phase.to_string());
            if phase == "over" {
                let win_team = val.pointer("/round/win_team").and_then(|v| v.as_str());
                let player_team = val.pointer("/player/team").and_then(|v| v.as_str());
                state.round_win_emitted = matches!(
                    (win_team, player_team),
                    (Some(wt), Some(pt)) if wt.eq_ignore_ascii_case(pt)
                );
            }
        }
        return events;
    }

    if let Some(phase) = round_phase {
        let was_over = state.last_round_phase.as_deref() == Some("over");
        if phase != "over" && was_over {
            state.last_round_kills = 0;
            state.last_round_killhs = 0;
            state.round_win_emitted = false;
        }
        if state.last_round_phase.as_deref() != Some(phase) {
            state.last_round_phase = Some(phase.to_string());
        }
    }

    let round_kills = val
        .pointer("/player/state/round_kills")
        .and_then(|v| v.as_u64())
        .map(|n| n as u32);
    let round_killhs = val
        .pointer("/player/state/round_killhs")
        .and_then(|v| v.as_u64())
        .map(|n| n as u32)
        .unwrap_or(state.last_round_killhs);
    let match_kills = val
        .pointer("/player/match_stats/kills")
        .and_then(|v| v.as_u64())
        .map(|n| n as u32);

    if let Some(rk) = round_kills {
        if rk < state.last_round_kills {
            // New round started without explicit "over" transition.
            state.last_round_kills = 0;
            state.last_round_killhs = 0;
            state.round_win_emitted = false;
        }
        if rk > state.last_round_kills {
            if !is_warmup {
                let delta_kills = rk - state.last_round_kills;
                let delta_hs = round_killhs.saturating_sub(state.last_round_killhs);
                for i in 0..delta_kills {
                    let is_hs = i < delta_hs;
                    events.push(AutoClipEvent {
                        game: "Counter-Strike 2".to_string(),
                        kind: if is_hs {
                            AutoClipEventKind::HeadshotKill
                        } else {
                            AutoClipEventKind::Kill
                        },
                        label: if is_hs {
                            "Headshot Kill".to_string()
                        } else {
                            "Kill".to_string()
                        },
                        confidence: if is_hs { 0.95 } else { 0.90 },
                        timestamp_secs: now_secs,
                    });
                }
            }
            state.last_round_kills = rk;
            state.last_round_killhs = round_killhs;
        }
    } else if let Some(mk) = match_kills {
        if let Some(prev) = state.last_match_kills {
            if mk > prev && !is_warmup {
                for _ in 0..(mk - prev) {
                    events.push(AutoClipEvent {
                        game: "Counter-Strike 2".to_string(),
                        kind: AutoClipEventKind::Kill,
                        label: "Kill".to_string(),
                        confidence: 0.90,
                        timestamp_secs: now_secs,
                    });
                }
            }
        }
    }

    if let Some(mk) = match_kills {
        state.last_match_kills = Some(mk);
    }

    let alive = val
        .pointer("/player/state/health")
        .and_then(|v| v.as_u64())
        .is_none_or(|hp| hp > 0);
    if !is_warmup
        && round_phase == Some("over")
        && !state.round_win_emitted
        && alive
        && state.last_round_kills > 0
    {
        let win_team = val.pointer("/round/win_team").and_then(|v| v.as_str());
        let player_team = val.pointer("/player/team").and_then(|v| v.as_str());
        if let (Some(wt), Some(pt)) = (win_team, player_team) {
            if wt.eq_ignore_ascii_case(pt) {
                state.round_win_emitted = true;
                events.push(AutoClipEvent {
                    game: "Counter-Strike 2".to_string(),
                    kind: AutoClipEventKind::Victory,
                    label: "Round Win".to_string(),
                    confidence: 0.85,
                    timestamp_secs: now_secs,
                });
            }
        }
    }

    events
}

#[derive(Debug, Default)]
pub struct GsiPackets {
    cs2: AtomicU32,
    dota2: AtomicU32,
}

impl GsiPackets {
    pub fn count(&self, game_id: &str) -> u32 {
        if game_id == "dota2" { &self.dota2 } else { &self.cs2 }.load(Ordering::Relaxed)
    }

    fn note(&self, body: &str) {
        let Ok(val) = serde_json::from_str::<Value>(body) else {
            return;
        };
        if is_dota2_packet(&val) { &self.dota2 } else { &self.cs2 }.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Debug, Default)]
pub struct GsiWatch {
    game: Option<(&'static str, f64, u32)>,
    state: GsiHealth,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GsiHealth {
    #[default]
    Unknown,
    Silent,
    Working,
}

impl GsiWatch {
    const PATIENCE_SECS: f64 = 90.0;

    pub fn update(&mut self, game: Option<&'static str>, file_is_new: bool, packets: &GsiPackets, now_secs: f64) -> Option<GsiHealth> {
        if self.game.map(|g| g.0) != game {
            self.game = game.map(|id| (id, now_secs, packets.count(id)));
            self.state = GsiHealth::Unknown;
        }
        let (id, since, before) = self.game?;
        let next = if packets.count(id) != before {
            GsiHealth::Working
        } else if file_is_new || now_secs - since >= Self::PATIENCE_SECS {
            GsiHealth::Silent
        } else {
            self.state
        };
        let changed = next != self.state;
        self.state = next;
        changed.then_some(next)
    }
}

pub fn start_cs2_gsi_listener(
    port: u16,
    tx: Sender<AutoClipEvent>,
    packets: Arc<GsiPackets>,
    cancel: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    let bind_port = if port == 0 { CS2_GSI_DEFAULT_PORT } else { port };
    let listener = TcpListener::bind(("127.0.0.1", bind_port))?;
    listener.set_nonblocking(true)?;

    Ok(thread::spawn(move || {
        let mut cs2_state = Cs2GsiState::default();
        let mut dota2_state = Dota2GsiState::default();
        while !cancel.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if let Some(body) = read_http_post_body(&mut stream) {
                        let now = epoch_secs();
                        packets.note(&body);
                        for ev in parse_cs2_or_dota2_gsi_json(
                            &body,
                            &mut cs2_state,
                            &mut dota2_state,
                            now,
                        ) {
                            let _ = tx.send(ev);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(100));
                }
                Err(_) => break,
            }
        }
    }))
}

#[derive(Debug, Clone, Default)]
pub struct Dota2GsiState {
    pub initialized: bool,
    pub last_kills: Option<u32>,
    pub last_match_win: bool,
}

fn is_dota2_packet(val: &Value) -> bool {
    val.get("hero").is_some() || val.pointer("/provider/appid").and_then(|v| v.as_u64()) == Some(570)
}

pub fn parse_cs2_or_dota2_gsi_json(
    json: &str,
    cs2_state: &mut Cs2GsiState,
    dota2_state: &mut Dota2GsiState,
    now_secs: f64,
) -> Vec<AutoClipEvent> {
    let Ok(val) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    if is_dota2_packet(&val) {
        parse_dota2_gsi_value(&val, dota2_state, now_secs)
    } else {
        parse_cs2_gsi_value(&val, cs2_state, now_secs)
    }
}

pub fn parse_dota2_gsi_json(
    json: &str,
    state: &mut Dota2GsiState,
    now_secs: f64,
) -> Vec<AutoClipEvent> {
    let Ok(val) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    parse_dota2_gsi_value(&val, state, now_secs)
}

fn parse_dota2_gsi_value(
    val: &Value,
    state: &mut Dota2GsiState,
    now_secs: f64,
) -> Vec<AutoClipEvent> {
    let mut events = Vec::new();

    if !state.initialized {
        state.initialized = true;
        state.last_kills = val
            .pointer("/player/kills")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32);
        let win_team = val.pointer("/map/win_team").and_then(|v| v.as_str());
        let player_team = val.pointer("/player/team_name").and_then(|v| v.as_str());
        state.last_match_win = matches!(
            (win_team, player_team),
            (Some(wt), Some(pt))
                if !wt.is_empty()
                    && !wt.eq_ignore_ascii_case("none")
                    && wt.eq_ignore_ascii_case(pt)
        );
        return events;
    }

    if let Some(kills) = val
        .pointer("/player/kills")
        .and_then(|v| v.as_u64())
        .map(|n| n as u32)
    {
        if let Some(prev) = state.last_kills {
            if kills < prev {
                state.last_match_win = false;
            } else if kills > prev {
                for _ in 0..(kills - prev) {
                    events.push(AutoClipEvent {
                        game: "Dota 2".to_string(),
                        kind: AutoClipEventKind::Kill,
                        label: "Kill".to_string(),
                        confidence: 0.90,
                        timestamp_secs: now_secs,
                    });
                }
            }
        }
        state.last_kills = Some(kills);
    }

    let win_team = val.pointer("/map/win_team").and_then(|v| v.as_str());
    let player_team = val.pointer("/player/team_name").and_then(|v| v.as_str());
    match (win_team, player_team) {
        (Some(wt), Some(pt))
            if !wt.is_empty()
                && !wt.eq_ignore_ascii_case("none")
                && wt.eq_ignore_ascii_case(pt) =>
        {
            if !state.last_match_win {
                state.last_match_win = true;
                events.push(AutoClipEvent {
                    game: "Dota 2".to_string(),
                    kind: AutoClipEventKind::Victory,
                    label: "Victory".to_string(),
                    confidence: 0.92,
                    timestamp_secs: now_secs,
                });
            }
        }
        (Some(wt), _) if wt.is_empty() || wt.eq_ignore_ascii_case("none") => {
            state.last_match_win = false;
        }
        _ => {}
    }

    events
}

fn read_http_post_body(stream: &mut TcpStream) -> Option<String> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));

    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let mut header_end = None;
    let mut content_length: usize = 0;
    let mut from_web_page = false;

    loop {
        let n = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        let prev_len = buf.len();
        buf.extend_from_slice(&chunk[..n]);

        if header_end.is_none() {
            let scan_from = prev_len.saturating_sub(3);
            if let Some(pos) = find_header_end(&buf[scan_from..]).map(|p| scan_from + p) {
                header_end = Some(pos);
                let headers = String::from_utf8_lossy(&buf[..pos]);
                for line in headers.lines() {
                    if let Some((name, val)) = line.split_once(':') {
                        if name.trim().eq_ignore_ascii_case("content-length") {
                            content_length = val.trim().parse::<usize>().unwrap_or(0);
                        }
                        from_web_page |= name.trim().eq_ignore_ascii_case("origin");
                    }
                }
            }
        }

        if let Some(end) = header_end {
            if buf.len() >= end.saturating_add(content_length) {
                break;
            }
        }

        if buf.len() > 512 * 1024 {
            break;
        }
    }

    let _ = stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );

    let end = header_end.filter(|_| !from_web_page)?;
    let body_len = content_length.min(buf.len().saturating_sub(end));
    buf.drain(..end);
    buf.truncate(body_len);
    String::from_utf8(buf).ok()
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GsiCfgStatus {
    pub path: Option<PathBuf>,
    pub ok: bool,
    pub changed: bool,
    pub error: Option<String>,
}

fn steam_folder_from_registry() -> Option<PathBuf> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            key: isize,
            sub_key: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut core::ffi::c_void,
            size: *mut u32,
        ) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 2;
    let key = crate::win_ffi::to_wide_null(r"Software\Valve\Steam");
    let name = crate::win_ffi::to_wide_null("SteamPath");
    let mut buf = [0_u16; 520];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
    (code == 0 && len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len]).replace('/', "\\")))
}

pub(crate) fn vdf_value(line: &str, key: &str) -> Option<String> {
    let rest = line.trim().strip_prefix('"')?.strip_prefix(key)?.strip_prefix('"')?;
    let mut chars = rest.trim_start().strip_prefix('"')?.chars();
    let mut value = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(value),
            '\\' => value.push(chars.next()?),
            c => value.push(c),
        }
    }
}

pub(crate) fn read_capped_text(path: &Path, max_bytes: u64) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(max_bytes).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) fn steam_library_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut base_candidates: Vec<PathBuf> = steam_folder_from_registry().into_iter().collect();
    base_candidates.extend([
        PathBuf::from(r"C:\Program Files (x86)\Steam"),
        PathBuf::from(r"C:\Program Files\Steam"),
    ]);
    for drive in ['C', 'D', 'E', 'F', 'G', 'H'] {
        base_candidates.push(PathBuf::from(format!(r"{drive}:\Steam")));
        base_candidates.push(PathBuf::from(format!(r"{drive}:\SteamLibrary")));
        base_candidates.push(PathBuf::from(format!(r"{drive}:\Games\Steam")));
        base_candidates.push(PathBuf::from(format!(r"{drive}:\Games\SteamLibrary")));
    }
    if let Ok(pf) = std::env::var("ProgramFiles(x86)") {
        base_candidates.push(PathBuf::from(pf).join("Steam"));
    }
    let mut vdf_paths: Vec<PathBuf> = Vec::new();
    for base in base_candidates {
        if base.is_dir()
            && !roots
                .iter()
                .any(|r| r.as_os_str().eq_ignore_ascii_case(base.as_os_str()))
        {
            roots.push(base.clone());
        }
        let vdf = base.join("steamapps").join("libraryfolders.vdf");
        if vdf.is_file() && !vdf_paths.contains(&vdf) {
            vdf_paths.push(vdf);
        }
    }
    for vdf in vdf_paths {
        let Some(content) = read_capped_text(&vdf, 1024 * 1024) else {
            continue;
        };
        for path in content.lines().filter_map(|line| vdf_value(line, "path")) {
            let path = PathBuf::from(path);
            if path.is_dir()
                && !roots
                    .iter()
                    .any(|r| r.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
            {
                roots.push(path);
            }
        }
    }
    roots
}

fn find_gsi_cfg_dir(roots: &[PathBuf], relative: &[&str]) -> Option<PathBuf> {
    for root in roots {
        let mut dir = root.clone();
        for part in relative {
            dir.push(part);
        }
        if dir.is_dir() {
            return Some(dir);
        }
    }
    None
}

fn gsi_cfg_contents(game_id: &str) -> String {
    let data = match game_id {
        "dota2" => {
            "        \"provider\" \"1\"\n        \"map\" \"1\"\n        \"player\" \"1\"\n        \"hero\" \"1\"\n        \"round\" \"1\"\n"
        }
        _ => {
            "        \"provider\" \"1\"\n        \"map\" \"1\"\n        \"round\" \"1\"\n        \"player_id\" \"1\"\n        \"player_state\" \"1\"\n        \"player_match_stats\" \"1\"\n"
        }
    };
    format!(
        "\"Rewind Auto Clip Integration\"\n{{\n    \"uri\" \"http://127.0.0.1:{CS2_GSI_DEFAULT_PORT}\"\n    \"timeout\" \"5.0\"\n    \"buffer\" \"0.1\"\n    \"throttle\" \"0.1\"\n    \"heartbeat\" \"30.0\"\n    \"data\"\n    {{\n{data}    }}\n}}\n"
    )
}

const GSI_CFG_NAME: &str = "gamestate_integration_rewind.cfg";

fn write_gsi_cfg_for(roots: &[PathBuf], game_id: &str) -> GsiCfgStatus {
    let (label, relative): (&str, &[&str]) = match game_id {
        "dota2" => ("Dota 2", &["steamapps", "common", "dota 2 beta", "game", "dota", "cfg"]),
        _ => ("CS2", &["steamapps", "common", "Counter-Strike Global Offensive", "game", "csgo", "cfg"]),
    };
    let Some(mut cfg_dir) = find_gsi_cfg_dir(roots, relative) else {
        return GsiCfgStatus {
            path: None,
            ok: false,
            changed: false,
            error: Some(format!("{label} GSI cfg directory not found")),
        };
    };
    if game_id == "dota2" {
        let misplaced = cfg_dir.join(GSI_CFG_NAME);
        if std::fs::read_to_string(&misplaced).is_ok_and(|old| old.starts_with("\"Rewind Auto Clip Integration\"")) {
            let _ = std::fs::remove_file(&misplaced);
        }
        cfg_dir.push("gamestate_integration");
        let _ = std::fs::create_dir(&cfg_dir);
    }
    let cfg_path = cfg_dir.join(GSI_CFG_NAME);
    let contents = gsi_cfg_contents(game_id);
    let existing = std::fs::read_to_string(&cfg_path).ok();
    let changed = existing.as_deref() != Some(contents.as_str());
    if changed {
        if let Err(e) = std::fs::write(&cfg_path, contents) {
            return GsiCfgStatus {
                path: Some(cfg_path.clone()),
                ok: false,
                changed: false,
                error: Some(format!("Failed to write {}: {e}", cfg_path.display())),
            };
        }
        crate::log::info("auto_clip", &format!("{label} game events file written"));
    }
    GsiCfgStatus {
        path: Some(cfg_path),
        ok: true,
        changed,
        error: None,
    }
}

pub fn ensure_gsi_cfgs() -> (GsiCfgStatus, GsiCfgStatus) {
    let roots = steam_library_roots();
    (write_gsi_cfg_for(&roots, "cs2"), write_gsi_cfg_for(&roots, "dota2"))
}

pub fn ensure_cs2_gsi_cfg() -> Result<PathBuf, String> {
    let (cs2, _) = ensure_gsi_cfgs();
    match (cs2.ok, cs2.path) {
        (true, Some(path)) => Ok(path),
        _ => Err(cs2
            .error
            .unwrap_or_else(|| "CS2 csgo/cfg directory not found on disk".to_string())),
    }
}

pub fn parse_lol_eventdata_json(
    json: &str,
    local_player: Option<&str>,
    seen_ids: &mut HashSet<i64>,
) -> Vec<AutoClipEvent> {
    let Ok(val) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let Some(events_arr) = val.get("Events").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut out = Vec::new();

    for item in events_arr {
        let Some(event_id) = item.get("EventID").and_then(|v| v.as_i64()) else {
            continue;
        };
        if !seen_ids.insert(event_id) {
            continue;
        }

        let event_name = item
            .get("EventName")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let event_time = item
            .get("EventTime")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);

        match event_name {
            "ChampionKill" => {
                let killer = item.get("KillerName").and_then(|v| v.as_str());
                if !matches_local_player(killer, local_player) {
                    continue;
                }
                out.push(AutoClipEvent {
                    game: "League of Legends".to_string(),
                    kind: AutoClipEventKind::Kill,
                    label: "Champion Kill".to_string(),
                    confidence: 0.90,
                    timestamp_secs: event_time,
                });
            }
            "Multikill" => {
                let killer = item.get("KillerName").and_then(|v| v.as_str());
                if !matches_local_player(killer, local_player) {
                    continue;
                }
                let streak = item
                    .get("KillStreak")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(2) as u32;
                let label = multikill_label(streak)
                    .unwrap_or_else(|| format!("Multikill ({streak}x)"));
                out.push(AutoClipEvent {
                    game: "League of Legends".to_string(),
                    kind: AutoClipEventKind::MultiKill(streak),
                    label,
                    confidence: 0.95,
                    timestamp_secs: event_time,
                });
            }
            "Ace" => {
                let acer = item.get("Acer").and_then(|v| v.as_str());
                if !matches_local_player(acer, local_player) {
                    continue;
                }
                out.push(AutoClipEvent {
                    game: "League of Legends".to_string(),
                    kind: AutoClipEventKind::ClutchOrAce,
                    label: "Ace".to_string(),
                    confidence: 0.98,
                    timestamp_secs: event_time,
                });
            }
            "GameEnd" => {
                let result = item
                    .get("Result")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if result.eq_ignore_ascii_case("Win") {
                    out.push(AutoClipEvent {
                        game: "League of Legends".to_string(),
                        kind: AutoClipEventKind::Victory,
                        label: "Victory".to_string(),
                        confidence: 0.95,
                        timestamp_secs: event_time,
                    });
                }
            }
            _ => {}
        }
    }

    out
}

fn matches_local_player(actor: Option<&str>, local_player: Option<&str>) -> bool {
    let (Some(actor), Some(me)) = (actor, local_player) else {
        return false;
    };
    let actor = actor.trim();
    let me = me.trim();
    if actor.is_empty() || me.is_empty() {
        return false;
    }
    if actor.eq_ignore_ascii_case(me) {
        return true;
    }
    match (actor.split_once('#'), me.split_once('#')) {
        (Some((a_name, _)), None) => {
            let a_name = a_name.trim();
            !a_name.is_empty() && a_name.eq_ignore_ascii_case(me)
        }
        (None, Some((m_name, _))) => {
            let m_name = m_name.trim();
            !m_name.is_empty() && actor.eq_ignore_ascii_case(m_name)
        }
        _ => false,
    }
}

#[derive(Debug, Default)]
pub struct LolPollTracker {
    pub seen_ids: HashSet<i64>,
    pub primed: bool,
    pub max_event_id: i64,
    pub match_ended: bool,
}

impl LolPollTracker {
    pub fn reset(&mut self) {
        self.seen_ids.clear();
        self.primed = false;
        self.max_event_id = 0;
        self.match_ended = false;
    }
}

pub fn parse_lol_events_tracked(
    json: &str,
    local_player: Option<&str>,
    tracker: &mut LolPollTracker,
) -> Vec<AutoClipEvent> {
    let Ok(val) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let Some(events_arr) = val.get("Events").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut payload_max = 0_i64;
    let mut has_game_end = false;
    for item in events_arr {
        if let Some(id) = item.get("EventID").and_then(|v| v.as_i64()) {
            payload_max = payload_max.max(id);
        }
        if item.get("EventName").and_then(|v| v.as_str()) == Some("GameEnd") {
            has_game_end = true;
        }
    }
    if tracker.primed && !events_arr.is_empty() && payload_max < tracker.max_event_id {
        tracker.reset();
    }
    if !tracker.primed {
        for item in events_arr {
            if let Some(id) = item.get("EventID").and_then(|v| v.as_i64()) {
                tracker.seen_ids.insert(id);
            }
        }
        tracker.primed = true;
        tracker.max_event_id = payload_max;
        return Vec::new();
    }
    let out = parse_lol_eventdata_json(json, local_player, &mut tracker.seen_ids);
    tracker.max_event_id = tracker.max_event_id.max(payload_max);
    if tracker.seen_ids.len() > 4096 {
        let cutoff = tracker.max_event_id.saturating_sub(1024);
        tracker.seen_ids.retain(|id| *id > cutoff);
    }
    if has_game_end {
        tracker.reset();
        tracker.match_ended = true;
    }
    out
}

pub fn is_lol_live_api_reachable() -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], 2999));
    TcpStream::connect_timeout(&addr, Duration::from_millis(50)).is_ok()
}

fn fetch_lol_api_text(path: &str) -> Result<String, String> {
    if !is_lol_live_api_reachable() {
        return Err("LoL Live Client API unavailable".to_string());
    }

    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let url = format!("https://127.0.0.1:2999{path}");
    let output = std::process::Command::new(crate::win_ffi::system_exe("curl.exe"))
        .args(["-sk", "--max-time", "2", &url])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to run curl.exe: {e}"))?;

    if !output.status.success() {
        return Err("LoL Live Client API unavailable".to_string());
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn fetch_lol_active_player_name() -> Option<String> {
    let body = fetch_lol_api_text("/liveclientdata/activeplayername").ok()?;
    let name = serde_json::from_str::<String>(body.trim()).ok()?;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

pub fn poll_lol_events_once(
    local_player: Option<&str>,
    seen_ids: &mut HashSet<i64>,
) -> Result<Vec<AutoClipEvent>, String> {
    let body = fetch_lol_api_text("/liveclientdata/eventdata")?;
    Ok(parse_lol_eventdata_json(&body, local_player, seen_ids))
}

pub fn start_lol_poller(
    tx: Sender<AutoClipEvent>,
    cancel: Arc<AtomicBool>,
    reachable: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut tracker = LolPollTracker::default();
        let mut local_player: Option<String> = None;
        let mut api_up = false;
        while !cancel.load(Ordering::Relaxed) {
            let mut interval_ms = 1000_u64;
            match fetch_lol_api_text("/liveclientdata/eventdata") {
                Ok(body) => {
                    if !api_up {
                        api_up = true;
                        crate::log::info("auto_clip", "LoL Live Client API reachable");
                    }
                    reachable.store(true, Ordering::Release);
                    if local_player.is_none() {
                        local_player = fetch_lol_active_player_name();
                        if local_player.is_some() {
                            crate::log::info("auto_clip", "LoL local player detected");
                        }
                    }
                    for ev in parse_lol_events_tracked(
                        &body,
                        local_player.as_deref(),
                        &mut tracker,
                    ) {
                        let _ = tx.send(ev);
                    }
                    if tracker.match_ended {
                        tracker.match_ended = false;
                        local_player = None;
                    }
                }
                Err(_) => {
                    if api_up {
                        api_up = false;
                        crate::log::info("auto_clip", "LoL Live Client API unreachable");
                    }
                    reachable.store(false, Ordering::Release);
                    tracker.reset();
                    local_player = None;
                    interval_ms = 5000;
                }
            }
            for _ in 0..(interval_ms / 100) {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        reachable.store(false, Ordering::Release);
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogCursor {
    pub offset: u64,
    pub created: u64,
}

fn file_created_key(meta: &std::fs::Metadata) -> u64 {
    meta.created()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

#[cfg(windows)]
pub(crate) fn file_identity(path: &Path) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(
            handle: *mut core::ffi::c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut info = std::mem::MaybeUninit::<ByHandleFileInformation>::zeroed();
    let ok = unsafe {
        GetFileInformationByHandle(file.as_raw_handle() as *mut _, info.as_mut_ptr())
    };
    if ok == 0 {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let index = ((info.file_index_high as u64) << 32) | info.file_index_low as u64;
    Some((info.volume_serial_number as u64).wrapping_mul(1_000_003) ^ index)
}

#[cfg(not(windows))]
pub(crate) fn file_identity(_path: &Path) -> Option<u64> {
    None
}

#[derive(Debug, Clone, Default)]
pub struct LogTailState {
    pub offsets: HashMap<PathBuf, LogCursor>,
    line_buf: Vec<u8>,
}

impl LogTailState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.offsets.clear();
        self.offsets.shrink_to_fit();
        self.line_buf.clear();
        self.line_buf.shrink_to_fit();
    }

    pub fn read_new_lines(&mut self, path: &Path) -> Vec<String> {
        let mut lines = Vec::new();
        self.for_each_new_line(path, |line| lines.push(line.to_string()));
        lines
    }

    pub fn for_each_new_line(&mut self, path: &Path, mut on_line: impl FnMut(&str)) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        if !meta.is_file() {
            return;
        }
        let file_len = meta.len();
        let created = file_identity(path).unwrap_or_else(|| file_created_key(&meta));
        let existing = self.offsets.get(path).copied();
        if let Some(cursor) = existing {
            if cursor.created != 0 && created != 0 && cursor.created != created {
                self.offsets.insert(
                    path.to_path_buf(),
                    LogCursor {
                        offset: file_len,
                        created,
                    },
                );
                return;
            }
            if cursor.offset == file_len {
                return;
            }
        }

        let Ok(mut file) = std::fs::File::open(path) else {
            return;
        };
        let file_len = file.metadata().map(|m| m.len()).unwrap_or(file_len);

        let offset = match existing {
            Some(cursor) if cursor.offset <= file_len => cursor.offset,
            Some(_) => 0,
            None => {
                self.offsets.insert(
                    path.to_path_buf(),
                    LogCursor {
                        offset: file_len,
                        created,
                    },
                );
                return;
            }
        };

        if offset == file_len {
            return;
        }

        if file.seek(SeekFrom::Start(offset)).is_err() {
            return;
        }

        let mut reader = BufReader::new(file);
        let mut consumed = offset;
        loop {
            self.line_buf.clear();
            match reader.read_until(b'\n', &mut self.line_buf) {
                Ok(0) => break,
                Ok(n) => {
                    if !self.line_buf.ends_with(b"\n") {
                        break;
                    }
                    consumed = consumed.saturating_add(n as u64);
                    let line = decode_log_line(&self.line_buf);
                    let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                    if !trimmed.is_empty() {
                        on_line(trimmed);
                    }
                }
                Err(_) => break,
            }
        }

        self.offsets.insert(
            path.to_path_buf(),
            LogCursor {
                offset: consumed,
                created,
            },
        );
        self.line_buf.clear();
        if self.line_buf.capacity() > 16_384 {
            self.line_buf.shrink_to(4_096);
        }
    }
}

pub(crate) fn decode_log_line(raw: &[u8]) -> std::borrow::Cow<'_, str> {
    #[link(name = "kernel32")]
    extern "system" {
        fn MultiByteToWideChar(page: u32, flags: u32, text: *const u8, len: i32, wide: *mut u16, room: i32) -> i32;
    }
    if std::str::from_utf8(raw).is_ok() || raw.len() > 65_536 {
        return String::from_utf8_lossy(raw);
    }
    let mut wide = vec![0_u16; raw.len()];
    let len = unsafe {
        MultiByteToWideChar(0, 0, raw.as_ptr(), raw.len() as i32, wide.as_mut_ptr(), wide.len() as i32)
    };
    String::from_utf16_lossy(&wide[..len.max(0) as usize]).into()
}

#[derive(Debug, Clone, Copy)]
struct AudioSpikeTuning {
    baseline_alpha: f32,
    spike_multiplier: f32,
    min_absolute_rms: f32,
    min_consecutive_frames: u32,
}

impl AudioSpikeTuning {
    const LOW: Self = Self {
        baseline_alpha: 0.04,
        spike_multiplier: 5.0,
        min_absolute_rms: 0.18,
        min_consecutive_frames: 4,
    };
    const MEDIUM: Self = Self {
        baseline_alpha: 0.03,
        spike_multiplier: 4.0,
        min_absolute_rms: 0.12,
        min_consecutive_frames: 3,
    };
    const HIGH: Self = Self {
        baseline_alpha: 0.02,
        spike_multiplier: 3.2,
        min_absolute_rms: 0.08,
        min_consecutive_frames: 2,
    };
}

const CUE_FRAME_LEN: usize = 512;
const CUE_HIGH_BIN_LO: usize = 16;
const CUE_HIGH_BIN_HI: usize = 86;
const CUE_TOTAL_BIN_HI: usize = 150;
const CUE_MIN_GAP_SECS: f64 = 0.30;
const CUE_MIN_FRAMES: u32 = 2;
const CUE_MAX_FRAMES: u32 = 38;

#[derive(Debug, Clone, Copy)]
struct KillCueTuning {
    high_mult: f32,
    abs_high: f32,
    tonal_min: f32,
    high_fraction_min: f32,
}

impl KillCueTuning {
    const LOW: Self = Self {
        high_mult: 4.0,
        abs_high: 0.018,
        tonal_min: 0.26,
        high_fraction_min: 0.60,
    };
    const MEDIUM: Self = Self {
        high_mult: 2.8,
        abs_high: 0.010,
        tonal_min: 0.20,
        high_fraction_min: 0.52,
    };
    const HIGH: Self = Self {
        high_mult: 2.0,
        abs_high: 0.006,
        tonal_min: 0.16,
        high_fraction_min: 0.45,
    };
}

fn fft_in_place(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (sin_a, cos_a) = ang.sin_cos();
        for start in (0..n).step_by(len) {
            let mut w_re = 1.0_f32;
            let mut w_im = 0.0_f32;
            for k in 0..len / 2 {
                let u_re = re[start + k];
                let u_im = im[start + k];
                let t_re = re[start + k + len / 2];
                let t_im = im[start + k + len / 2];
                let v_re = t_re * w_re - t_im * w_im;
                let v_im = t_re * w_im + t_im * w_re;
                re[start + k] = u_re + v_re;
                im[start + k] = u_im + v_im;
                re[start + k + len / 2] = u_re - v_re;
                im[start + k + len / 2] = u_im - v_im;
                let nw_re = w_re * cos_a - w_im * sin_a;
                let nw_im = w_re * sin_a + w_im * cos_a;
                w_re = nw_re;
                w_im = nw_im;
            }
        }
        len <<= 1;
    }
}

#[derive(Debug, Clone)]
pub struct KillCueDetector {
    frame: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
    baseline_high: f32,
    initialized: bool,
    candidate_frames: u32,
    suppressed: bool,
    last_cue_secs: Option<f64>,
    sensitivity: AutoClipSensitivity,
}

impl Default for KillCueDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl KillCueDetector {
    pub fn new() -> Self {
        Self {
            frame: Vec::with_capacity(CUE_FRAME_LEN),
            re: vec![0.0; CUE_FRAME_LEN],
            im: vec![0.0; CUE_FRAME_LEN],
            baseline_high: 0.0,
            initialized: false,
            candidate_frames: 0,
            suppressed: false,
            last_cue_secs: None,
            sensitivity: AutoClipSensitivity::Medium,
        }
    }

    pub fn with_sensitivity(mut self, sensitivity: AutoClipSensitivity) -> Self {
        self.sensitivity = sensitivity;
        self
    }

    pub fn set_sensitivity(&mut self, sensitivity: AutoClipSensitivity) {
        if self.sensitivity != sensitivity {
            self.sensitivity = sensitivity;
            self.candidate_frames = 0;
        }
    }

    pub fn reset(&mut self) {
        self.frame.clear();
        self.baseline_high = 0.0;
        self.initialized = false;
        self.candidate_frames = 0;
        self.suppressed = false;
        self.last_cue_secs = None;
    }

    fn tuning(&self) -> KillCueTuning {
        match self.sensitivity {
            AutoClipSensitivity::Low => KillCueTuning::LOW,
            AutoClipSensitivity::Medium => KillCueTuning::MEDIUM,
            AutoClipSensitivity::High => KillCueTuning::HIGH,
        }
    }

    pub fn push_samples(&mut self, mono: &[f32], now_secs: f64) -> u32 {
        let mut cues = 0;
        for &sample in mono {
            self.frame.push(sample);
            if self.frame.len() == CUE_FRAME_LEN {
                cues += self.process_frame(now_secs);
                self.frame.clear();
            }
        }
        cues
    }

    fn process_frame(&mut self, now_secs: f64) -> u32 {
        let tuning = self.tuning();
        let n = CUE_FRAME_LEN;
        self.re.clear();
        self.re.extend_from_slice(&self.frame);
        self.im.clear();
        self.im.resize(n, 0.0);
        fft_in_place(&mut self.re, &mut self.im);
        let mut total_energy = 0.0_f32;
        let mut high_energy = 0.0_f32;
        let mut peak = 0.0_f32;
        for k in 1..=CUE_TOTAL_BIN_HI {
            let energy = self.re[k] * self.re[k] + self.im[k] * self.im[k];
            total_energy += energy;
            if (CUE_HIGH_BIN_LO..=CUE_HIGH_BIN_HI).contains(&k) {
                high_energy += energy;
                if energy > peak {
                    peak = energy;
                }
            }
        }
        let rms_high = (2.0 * high_energy / (n * n) as f32).sqrt();
        let high_fraction = if total_energy > 0.0 {
            high_energy / total_energy
        } else {
            0.0
        };
        let peak_ratio = if total_energy > 0.0 {
            peak / total_energy
        } else {
            0.0
        };
        if !self.initialized {
            self.baseline_high = rms_high;
            self.initialized = true;
        }
        let qualifies = rms_high > self.baseline_high * tuning.high_mult
            && rms_high > tuning.abs_high
            && high_fraction >= tuning.high_fraction_min
            && peak_ratio >= tuning.tonal_min;
        let mut cue = 0;
        if qualifies {
            if !self.suppressed {
                self.candidate_frames += 1;
                if self.candidate_frames > CUE_MAX_FRAMES {
                    self.suppressed = true;
                    self.candidate_frames = 0;
                }
            }
        } else {
            if self.candidate_frames >= CUE_MIN_FRAMES {
                let gap_ok = self
                    .last_cue_secs
                    .is_none_or(|t| now_secs - t >= CUE_MIN_GAP_SECS);
                if gap_ok {
                    self.last_cue_secs = Some(now_secs);
                    cue = 1;
                }
            }
            self.candidate_frames = 0;
            self.suppressed = false;
            let alpha = 0.005_f32;
            self.baseline_high = self.baseline_high * (1.0 - alpha) + rms_high * alpha;
        }
        cue
    }
}

#[derive(Debug, Default)]
struct KillCueFeedInner {
    detector: KillCueDetector,
    emitted: u64,
}

#[derive(Debug, Default)]
pub struct KillCueFeed {
    inner: std::sync::Mutex<KillCueFeedInner>,
}

impl KillCueFeed {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_sensitivity(&self, sensitivity: AutoClipSensitivity) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.detector.set_sensitivity(sensitivity);
        }
    }

    pub fn push_samples(&self, mono: &[f32], now_secs: f64) -> u32 {
        let Ok(mut guard) = self.inner.lock() else {
            return 0;
        };
        let cues = guard.detector.push_samples(mono, now_secs);
        guard.emitted = guard.emitted.saturating_add(cues as u64);
        cues
    }

    pub fn drain_since(&self, last_seq: u64) -> (u32, u64) {
        let Ok(guard) = self.inner.lock() else {
            return (0, last_seq);
        };
        if guard.emitted > last_seq {
            (
                (guard.emitted - last_seq).min(u64::from(u32::MAX)) as u32,
                guard.emitted,
            )
        } else {
            (0, last_seq)
        }
    }

    pub fn current_seq(&self) -> u64 {
        self.inner.lock().map(|g| g.emitted).unwrap_or(0)
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.detector.reset();
        }
    }
}

pub const AUDIO_LEVEL_QUEUE_CAP: usize = 64;

#[derive(Debug, Default)]
struct AudioLevelFeedInner {
    next_seq: u64,
    levels: std::collections::VecDeque<(u64, f32)>,
}

#[derive(Debug, Default)]
pub struct AudioLevelFeed {
    inner: std::sync::Mutex<AudioLevelFeedInner>,
}

impl AudioLevelFeed {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_level(&self, rms: f32) -> u64 {
        let Ok(mut guard) = self.inner.lock() else {
            return 0;
        };
        guard.next_seq = guard.next_seq.wrapping_add(1);
        let seq = guard.next_seq;
        guard.levels.push_back((seq, rms));
        while guard.levels.len() > AUDIO_LEVEL_QUEUE_CAP {
            guard.levels.pop_front();
        }
        seq
    }

    pub fn drain_since(&self, last_seq: u64) -> (Vec<f32>, u64) {
        let Ok(mut guard) = self.inner.lock() else {
            return (Vec::new(), last_seq);
        };
        let mut newest = last_seq;
        let mut out = Vec::new();
        for &(seq, rms) in guard.levels.iter() {
            if seq > last_seq {
                out.push(rms);
                newest = seq;
            }
        }
        guard.levels.clear();
        (out, newest)
    }

    pub fn current_seq(&self) -> u64 {
        self.inner.lock().map(|g| g.next_seq).unwrap_or(0)
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.levels.clear();
        }
    }
}

#[derive(Debug, Clone)]
pub struct AudioSpikeDetector {
    pub baseline_rms: f32,
    pub fast_rms: f32,
    pub consecutive_spike_frames: u32,
    pub last_trigger_secs: Option<f64>,
    pub cooldown_secs: f64,
    pub sensitivity: AutoClipSensitivity,
    initialized: bool,
}

impl Default for AudioSpikeDetector {
    fn default() -> Self {
        Self::new(15.0)
    }
}

impl AudioSpikeDetector {
    pub fn new(cooldown_secs: f64) -> Self {
        Self {
            baseline_rms: 0.0,
            fast_rms: 0.0,
            consecutive_spike_frames: 0,
            last_trigger_secs: None,
            cooldown_secs,
            sensitivity: AutoClipSensitivity::default(),
            initialized: false,
        }
    }

    pub fn with_sensitivity(mut self, sensitivity: AutoClipSensitivity) -> Self {
        self.sensitivity = sensitivity;
        self
    }

    pub fn set_sensitivity(&mut self, sensitivity: AutoClipSensitivity) {
        if self.sensitivity != sensitivity {
            self.sensitivity = sensitivity;
            self.consecutive_spike_frames = 0;
        }
    }

    pub fn reset(&mut self) {
        self.baseline_rms = 0.0;
        self.fast_rms = 0.0;
        self.consecutive_spike_frames = 0;
        self.initialized = false;
    }

    fn tuning(&self) -> AudioSpikeTuning {
        match self.sensitivity {
            AutoClipSensitivity::Low => AudioSpikeTuning::LOW,
            AutoClipSensitivity::Medium => AudioSpikeTuning::MEDIUM,
            AutoClipSensitivity::High => AudioSpikeTuning::HIGH,
        }
    }

    pub fn push_samples(
        &mut self,
        samples: &[f32],
        game: &str,
        now_secs: f64,
    ) -> Option<AutoClipEvent> {
        if samples.is_empty() {
            return None;
        }
        let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
        let rms = (sum_sq / samples.len() as f32).sqrt();
        self.push_rms(rms, game, now_secs)
    }

    pub fn push_rms(&mut self, rms: f32, game: &str, now_secs: f64) -> Option<AutoClipEvent> {
        self.fast_rms = rms;
        if !self.initialized {
            self.baseline_rms = rms;
            self.initialized = true;
            return None;
        }

        let tuning = self.tuning();
        let is_spike = rms > self.baseline_rms * tuning.spike_multiplier
            && rms > tuning.min_absolute_rms;
        if is_spike {
            self.consecutive_spike_frames += 1;
        } else {
            self.consecutive_spike_frames = 0;
        }

        self.baseline_rms =
            self.baseline_rms * (1.0 - tuning.baseline_alpha) + rms * tuning.baseline_alpha;

        if self.consecutive_spike_frames >= tuning.min_consecutive_frames {
            let in_cooldown = self
                .last_trigger_secs
                .is_some_and(|t| now_secs - t < self.cooldown_secs);
            if !in_cooldown {
                self.last_trigger_secs = Some(now_secs);
                self.consecutive_spike_frames = 0;
                return Some(AutoClipEvent {
                    game: game.to_string(),
                    kind: AutoClipEventKind::AudioExcitement,
                    label: "Highlight".to_string(),
                    confidence: 0.72,
                    timestamp_secs: now_secs,
                });
            }
        }

        None
    }
}

fn epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kill_event(game: &str, ts: f64) -> AutoClipEvent {
        AutoClipEvent {
            game: game.to_string(),
            kind: AutoClipEventKind::Kill,
            label: "Kill".to_string(),
            confidence: 0.9,
            timestamp_secs: ts,
        }
    }

    #[test]
    fn burst_merges_into_triple_kill() {
        let mut engine = AutoClipBurstEngine::new();
        assert_eq!(
            engine.push_event(kill_event("CS2", 10.0), 10.0, 8, 30, 5),
            Some("Kill".to_string())
        );
        assert_eq!(
            engine.push_event(kill_event("CS2", 13.0), 13.0, 8, 30, 5),
            Some("Double Kill (2x)".to_string())
        );
        assert_eq!(
            engine.push_event(kill_event("CS2", 16.0), 16.0, 8, 30, 5),
            Some("Triple Kill (3x)".to_string())
        );

        assert!(engine.poll_ready(20.5).is_none());
        let res = engine.poll_ready(21.0).expect("burst should be ready");
        assert_eq!(res.game, "CS2");
        assert_eq!(res.label, "Triple Kill (3x)");
        assert_eq!(res.kill_count, 3);
    }

    #[test]
    fn cooldown_gates_new_events_after_save() {
        let mut engine = AutoClipBurstEngine::new();
        assert!(engine
            .push_event(kill_event("CS2", 10.0), 10.0, 8, 30, 5)
            .is_some());
        let res = engine.poll_ready(15.0).expect("burst should complete");
        assert_eq!(res.kill_count, 1);
        engine.mark_saved(15.0);

        assert!(engine
            .push_event(kill_event("CS2", 30.0), 30.0, 8, 30, 5)
            .is_none());
        assert!(engine
            .push_event(kill_event("CS2", 45.0), 45.0, 8, 30, 5)
            .is_some());
    }

    #[test]
    fn standalone_vs_corroborating_audio_spike() {
        let audio = AutoClipEvent {
            game: "CS2".to_string(),
            kind: AutoClipEventKind::AudioExcitement,
            label: "Audio Spike".to_string(),
            confidence: 0.5,
            timestamp_secs: 10.0,
        };

        let mut engine = AutoClipBurstEngine::new();
        // Low-confidence audio alone does not trigger when standalone audio is disabled.
        assert!(engine.push_event(audio.clone(), 10.0, 8, 30, 5).is_none());

        // With an active kill session, audio corroborates and boosts confidence by +0.35.
        assert!(engine
            .push_event(kill_event("CS2", 10.0), 10.0, 8, 30, 5)
            .is_some());
        let before_conf = engine.active_session.as_ref().unwrap().max_confidence;
        assert_eq!(before_conf, 0.9);
        assert_eq!(
            engine.push_event(
                AutoClipEvent {
                    confidence: 0.5,
                    timestamp_secs: 12.0,
                    ..audio.clone()
                },
                12.0,
                8,
                30,
                5
            ),
            Some("Kill".to_string())
        );
        let after_conf = engine.active_session.as_ref().unwrap().max_confidence;
        assert!((after_conf - 1.0).abs() < f32::EPSILON);

        // Explicitly allowing standalone audio lets low-confidence audio start a session.
        let mut standalone_engine = AutoClipBurstEngine::new().with_standalone_audio(true);
        assert_eq!(
            standalone_engine.push_event(audio, 20.0, 8, 30, 5),
            Some("Audio Spike".to_string())
        );
    }

    #[test]
    fn cs2_gsi_json_delta_parsing() {
        let mut state = Cs2GsiState::default();

        let frame1 = r#"{
            "player": {
                "team": "CT",
                "match_stats": { "kills": 1 },
                "state": { "round_kills": 1, "round_killhs": 1 }
            },
            "round": { "phase": "live" }
        }"#;
        let ev1 = parse_cs2_gsi_json(frame1, &mut state, 100.0);
        assert!(ev1.is_empty());

        assert!(parse_cs2_gsi_json(frame1, &mut state, 101.0).is_empty());

        let frame2 = r#"{
            "player": {
                "team": "CT",
                "match_stats": { "kills": 2 },
                "state": { "round_kills": 2, "round_killhs": 1 }
            },
            "round": { "phase": "over", "win_team": "CT" }
        }"#;
        let ev2 = parse_cs2_gsi_json(frame2, &mut state, 105.0);
        assert_eq!(ev2.len(), 2);
        assert_eq!(ev2[0].kind, AutoClipEventKind::Kill);
        assert_eq!(ev2[1].kind, AutoClipEventKind::Victory);
    }

    #[test]
    fn lol_eventdata_json_parsing() {
        let json = r#"{
            "Events": [
                { "EventID": 1, "EventName": "ChampionKill", "EventTime": 120.5, "KillerName": "Faker" },
                { "EventID": 2, "EventName": "ChampionKill", "EventTime": 122.0, "KillerName": "OtherPlayer" },
                { "EventID": 3, "EventName": "Multikill", "EventTime": 124.0, "KillerName": "Faker", "KillStreak": 3 },
                { "EventID": 4, "EventName": "Ace", "EventTime": 130.0, "Acer": "Faker" },
                { "EventID": 5, "EventName": "GameEnd", "EventTime": 1500.0, "Result": "Win" }
            ]
        }"#;

        let mut seen = HashSet::new();
        let events = parse_lol_eventdata_json(json, Some("Faker"), &mut seen);
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].kind, AutoClipEventKind::Kill);
        assert_eq!(events[1].kind, AutoClipEventKind::MultiKill(3));
        assert_eq!(events[1].label, "Triple Kill (3x)");
        assert_eq!(events[2].kind, AutoClipEventKind::ClutchOrAce);
        assert_eq!(events[3].kind, AutoClipEventKind::Victory);

        assert!(parse_lol_eventdata_json(json, Some("Faker"), &mut seen).is_empty());
    }

    #[test]
    fn dota2_gsi_json_parsing() {
        let mut cs2_state = Cs2GsiState::default();
        let mut dota2_state = Dota2GsiState::default();

        let frame1 = r#"{
            "provider": { "appid": 570 },
            "hero": { "name": "npc_dota_hero_invoker" },
            "player": { "kills": 0, "team_name": "radiant" },
            "map": { "win_team": "none" }
        }"#;
        assert!(
            parse_cs2_or_dota2_gsi_json(frame1, &mut cs2_state, &mut dota2_state, 10.0)
                .is_empty()
        );

        let frame2 = r#"{
            "provider": { "appid": 570 },
            "hero": { "name": "npc_dota_hero_invoker" },
            "player": { "kills": 2, "team_name": "radiant" },
            "map": { "win_team": "radiant" }
        }"#;
        let ev2 = parse_cs2_or_dota2_gsi_json(frame2, &mut cs2_state, &mut dota2_state, 20.0);
        assert_eq!(ev2.len(), 3);
        assert_eq!(ev2[0].game, "Dota 2");
        assert_eq!(ev2[0].kind, AutoClipEventKind::Kill);
        assert_eq!(ev2[1].kind, AutoClipEventKind::Kill);
        assert_eq!(ev2[2].kind, AutoClipEventKind::Victory);

        assert!(
            parse_cs2_or_dota2_gsi_json(frame2, &mut cs2_state, &mut dota2_state, 21.0)
                .is_empty()
        );
    }

    #[test]
    fn game_event_files_go_where_each_game_reads_them() {
        let root = std::env::temp_dir().join(format!("rewind_gsi_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let common = root.join("steamapps").join("common");
        let cs2 = common.join("Counter-Strike Global Offensive/game/csgo/cfg");
        let dota = common.join("dota 2 beta/game/dota/cfg");
        let roots = [root.clone()];
        assert!(!write_gsi_cfg_for(&roots, "cs2").ok);
        std::fs::create_dir_all(&cs2).unwrap();
        std::fs::create_dir_all(&dota).unwrap();
        std::fs::write(dota.join(GSI_CFG_NAME), gsi_cfg_contents("dota2")).unwrap();
        for (game, dir) in [("cs2", cs2), ("dota2", dota.join("gamestate_integration"))] {
            let first = write_gsi_cfg_for(&roots, game);
            assert!(first.ok && first.changed, "{game}");
            assert_eq!(std::fs::read_to_string(dir.join(GSI_CFG_NAME)).unwrap(), gsi_cfg_contents(game));
            assert!(!write_gsi_cfg_for(&roots, game).changed, "{game}");
        }
        assert!(!dota.join(GSI_CFG_NAME).exists());
        std::fs::write(dota.join(GSI_CFG_NAME), "someone else").unwrap();
        write_gsi_cfg_for(&roots, "dota2");
        assert!(dota.join(GSI_CFG_NAME).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_game_without_events_is_reported_once_until_they_arrive() {
        let packets = GsiPackets::default();
        let mut watch = GsiWatch::default();
        assert_eq!(watch.update(None, false, &packets, 0.0), None);
        assert_eq!(watch.update(Some("cs2"), false, &packets, 10.0), None);
        assert_eq!(watch.update(Some("cs2"), false, &packets, 99.0), None);
        assert_eq!(watch.update(Some("cs2"), false, &packets, 100.0), Some(GsiHealth::Silent));
        assert_eq!(watch.update(Some("cs2"), false, &packets, 200.0), None);
        packets.note(r#"{"provider":{"appid":570}}"#);
        assert_eq!(watch.update(Some("cs2"), false, &packets, 201.0), None);
        packets.note(r#"{"provider":{"appid":730}}"#);
        assert_eq!(watch.update(Some("cs2"), false, &packets, 202.0), Some(GsiHealth::Working));
        assert_eq!(watch.update(Some("cs2"), false, &packets, 999.0), None);
        assert_eq!(watch.update(Some("dota2"), true, &packets, 1000.0), Some(GsiHealth::Silent));
        packets.note("not json");
        assert_eq!((packets.count("cs2"), packets.count("dota2")), (1, 1));
    }

    fn audio_trigger_count(
        sensitivity: AutoClipSensitivity,
        spike_rms: f32,
        spike_frames: usize,
    ) -> usize {
        let mut detector = AudioSpikeDetector::new(60.0).with_sensitivity(sensitivity);
        let mut now_secs = 0.0;
        for _ in 0..10 {
            assert!(detector.push_rms(0.02, "Valorant", now_secs).is_none());
            now_secs += 0.25;
        }
        let mut triggers = 0;
        for _ in 0..spike_frames {
            if detector
                .push_rms(spike_rms, "Valorant", now_secs)
                .is_some()
            {
                triggers += 1;
            }
            now_secs += 0.25;
        }
        triggers
    }

    #[test]
    fn audio_spike_detector_triggers_and_cools_down() {
        let mut detector =
            AudioSpikeDetector::new(10.0).with_sensitivity(AutoClipSensitivity::High);

        for i in 0..10 {
            assert!(detector.push_rms(0.01, "Valorant", i as f64).is_none());
        }

        // Single-frame spike should not trigger.
        assert!(detector.push_rms(0.12, "Valorant", 11.0).is_none());
        assert!(detector.push_rms(0.01, "Valorant", 12.0).is_none());

        // Sustained 2-frame spike triggers.
        assert!(detector.push_rms(0.15, "Valorant", 13.0).is_none());
        let ev = detector
            .push_rms(0.16, "Valorant", 14.0)
            .expect("2-frame spike should trigger");
        assert_eq!(ev.game, "Valorant");
        assert_eq!(ev.kind, AutoClipEventKind::AudioExcitement);
        assert_eq!(ev.label, "Highlight");
        assert!((ev.confidence - 0.72).abs() < f32::EPSILON);

        // Cooldown blocks immediate re-trigger.
        assert!(detector.push_rms(0.25, "Valorant", 15.0).is_none());
        assert!(detector.push_rms(0.25, "Valorant", 16.0).is_none());
    }

    #[test]
    fn audio_sensitivity_tiers_get_progressively_pickier() {
        assert_eq!(audio_trigger_count(AutoClipSensitivity::High, 0.10, 8), 1);
        assert_eq!(audio_trigger_count(AutoClipSensitivity::Medium, 0.10, 8), 0);
        assert_eq!(audio_trigger_count(AutoClipSensitivity::Low, 0.10, 8), 0);

        assert_eq!(audio_trigger_count(AutoClipSensitivity::High, 0.15, 8), 1);
        assert_eq!(audio_trigger_count(AutoClipSensitivity::Medium, 0.15, 8), 1);
        assert_eq!(audio_trigger_count(AutoClipSensitivity::Low, 0.15, 8), 0);

        // Low still catches a huge sustained spike; it is not disabled.
        assert_eq!(audio_trigger_count(AutoClipSensitivity::Low, 0.30, 8), 1);
    }

    #[test]
    fn changing_audio_sensitivity_applies_immediately() {
        let mut detector =
            AudioSpikeDetector::new(60.0).with_sensitivity(AutoClipSensitivity::Low);
        for i in 0..10 {
            let _ = detector.push_rms(0.02, "Valorant", i as f64);
        }
        // Three frames of a big spike are not enough for Low.
        for i in 0..3 {
            assert!(detector
                .push_rms(0.30, "Valorant", 20.0 + i as f64)
                .is_none());
        }

        detector.set_sensitivity(AutoClipSensitivity::High);
        // Switching resets partial streak progress; High then needs two fresh frames.
        assert!(detector.push_rms(0.30, "Valorant", 23.0).is_none());
        assert!(detector.push_rms(0.30, "Valorant", 24.0).is_some());
    }

    #[test]
    fn auto_clip_benchmark_report() {
        use std::time::Instant;

        // 1. AudioSpikeDetector: 50,000 frames of 480 samples (simulating ~500s of 10ms audio frames)
        let samples = vec![0.015_f32; 480];
        let mut detector = AudioSpikeDetector::new(15.0);
        let t0 = Instant::now();
        for i in 0..50_000_u64 {
            let _ = std::hint::black_box(detector.push_samples(
                std::hint::black_box(&samples),
                "Valorant",
                i as f64 * 0.01,
            ));
        }
        let audio_ns_per_frame = t0.elapsed().as_nanos() as f64 / 50_000.0;

        // 2. CS2 GSI JSON parsing: 5,000 payloads
        let cs2_json = r#"{
            "provider": { "appid": 730 },
            "player": {
                "team": "CT",
                "match_stats": { "kills": 12 },
                "state": { "round_kills": 2, "round_killhs": 1 }
            },
            "round": { "phase": "live" }
        }"#;
        let mut cs2_state = Cs2GsiState::default();
        let mut dota2_state = Dota2GsiState::default();
        let t1 = Instant::now();
        for i in 0..5_000_u64 {
            let _ = std::hint::black_box(parse_cs2_or_dota2_gsi_json(
                std::hint::black_box(cs2_json),
                &mut cs2_state,
                &mut dota2_state,
                i as f64,
            ));
        }
        let cs2_us_per_call = t1.elapsed().as_nanos() as f64 / 5_000.0 / 1000.0;

        // 3. LoL Live Client JSON parsing: 5,000 payloads
        let lol_json = r#"{
            "Events": [
                { "EventID": 1, "EventName": "ChampionKill", "EventTime": 120.5, "KillerName": "Faker" },
                { "EventID": 2, "EventName": "Multikill", "EventTime": 124.0, "KillerName": "Faker", "KillStreak": 2 },
                { "EventID": 3, "EventName": "DragonKill", "EventTime": 200.0, "KillerName": "Other" }
            ]
        }"#;
        let mut seen = HashSet::new();
        let t2 = Instant::now();
        for _ in 0..5_000 {
            let _ = std::hint::black_box(parse_lol_eventdata_json(
                std::hint::black_box(lol_json),
                Some("Faker"),
                &mut seen,
            ));
        }
        let lol_us_per_call = t2.elapsed().as_nanos() as f64 / 5_000.0 / 1000.0;

        // 5. LogTailState idle check (unchanged file): 2,000 polls
        let tmp_log = std::env::temp_dir().join(format!("rewind_bench_log_{}.log", std::process::id()));
        std::fs::write(&tmp_log, b"initial line\n").unwrap();
        let mut tail = LogTailState::new();
        let _ = tail.read_new_lines(&tmp_log); // prime EOF offset
        let t4 = Instant::now();
        for _ in 0..2_000 {
            let _ = std::hint::black_box(tail.read_new_lines(&tmp_log));
        }
        let log_idle_us_per_poll = t4.elapsed().as_nanos() as f64 / 2_000.0 / 1000.0;
        let _ = std::fs::remove_file(&tmp_log);

        // 6. AutoClipBurstEngine push + poll: 50,000 ticks
        let mut engine = AutoClipBurstEngine::new();
        let t5 = Instant::now();
        for i in 0..50_000_u64 {
            let t = i as f64;
            if i % 100 == 0 {
                let _ = std::hint::black_box(engine.push_event(kill_event("CS2", t), t, 12, 15, 5));
            }
            let _ = std::hint::black_box(engine.poll_ready(t));
        }
        let burst_ns_per_tick = t5.elapsed().as_nanos() as f64 / 50_000.0;

        // 7. LoL poller offline probe (when LoL is not running)
        let mut lol_seen = HashSet::new();
        let t6 = Instant::now();
        let _ = poll_lol_events_once(None, &mut lol_seen);
        let lol_offline_ms = t6.elapsed().as_secs_f64() * 1000.0;

        let report = format!(
            "audio={audio_ns_per_frame:.1}ns/frame cs2_gsi={cs2_us_per_call:.2}us/call lol_json={lol_us_per_call:.2}us/call log_idle={log_idle_us_per_poll:.2}us/poll burst={burst_ns_per_tick:.1}ns/tick lol_offline={lol_offline_ms:.2}ms"
        );
        if std::env::var_os("REWIND_WRITE_BENCH").is_some() {
            let _ = std::fs::write("target/bench_result.txt", &report);
        }
        eprintln!("BENCHMARK: {report}");
    }

    #[test]
    fn log_tail_state_clear_releases_buffers() {
        let mut state = LogTailState::new();
        state.offsets.insert(
            PathBuf::from("dummy.log"),
            LogCursor {
                offset: 123,
                created: 0,
            },
        );
        state.line_buf.resize(20_000, b'x');
        state.clear();
        assert!(state.offsets.is_empty());
        assert_eq!(state.offsets.capacity(), 0);
        assert_eq!(state.line_buf.capacity(), 0);
    }

    fn event(game: &str, kind: AutoClipEventKind) -> AutoClipEvent {
        AutoClipEvent {
            game: game.to_string(),
            label: String::new(),
            kind,
            confidence: 0.9,
            timestamp_secs: 0.0,
        }
    }

    #[test]
    fn audio_only_games_never_allow_kill_or_win_events() {
        let cfg = AutoClipConfig::default();
        assert!(!auto_clip_event_allowed(&event("Valorant", AutoClipEventKind::Kill), &cfg));
        assert!(!auto_clip_event_allowed(
            &event("Valorant", AutoClipEventKind::MultiKill(2)),
            &cfg
        ));
        assert!(!auto_clip_event_allowed(&event("Valorant", AutoClipEventKind::Victory), &cfg));
        assert!(auto_clip_event_allowed(
            &event("Valorant", AutoClipEventKind::AudioExcitement),
            &cfg
        ));
    }

    #[test]
    fn audio_highlight_rule_controls_audio_only_games() {
        let mut cfg = AutoClipConfig::default();
        assert!(!cfg.audio_spike_enabled);
        assert!(auto_clip_audio_wanted(&cfg, Some("Valorant")));
        assert!(auto_clip_event_allowed(
            &event("Valorant", AutoClipEventKind::AudioExcitement),
            &cfg
        ));

        let mut rule = cfg.rule_for_game("valorant");
        rule.clip_highlights = false;
        cfg.set_rule_for_game(rule);
        assert!(!auto_clip_audio_wanted(&cfg, Some("Valorant")));
        assert!(!auto_clip_event_allowed(
            &event("Valorant", AutoClipEventKind::AudioExcitement),
            &cfg
        ));

        let mut rule = cfg.rule_for_game("valorant");
        rule.clip_highlights = true;
        rule.enabled = false;
        cfg.set_rule_for_game(rule);
        assert!(!auto_clip_audio_wanted(&cfg, Some("Valorant")));
        assert!(!auto_clip_event_allowed(
            &event("Valorant", AutoClipEventKind::AudioExcitement),
            &cfg
        ));
        assert!(!cfg.audio_spike_enabled);
    }

    #[test]
    fn loud_moment_switch_controls_extra_audio_for_event_games() {
        let mut cfg = AutoClipConfig::default();
        assert!(!cfg.audio_spike_enabled);
        assert!(!auto_clip_audio_wanted(&cfg, Some("Counter-Strike 2")));
        assert!(!auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::AudioExcitement),
            &cfg
        ));
        assert!(auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::Kill),
            &cfg
        ));

        cfg.audio_spike_enabled = true;
        assert!(auto_clip_audio_wanted(&cfg, Some("Counter-Strike 2")));
        assert!(auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::AudioExcitement),
            &cfg
        ));
        let mut rule = cfg.rule_for_game("cs2");
        rule.clip_highlights = false;
        cfg.set_rule_for_game(rule);
        assert!(auto_clip_audio_wanted(&cfg, Some("Counter-Strike 2")));
        assert!(auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::AudioExcitement),
            &cfg
        ));
    }

    #[test]
    fn event_gates_respect_game_capabilities() {
        let mut cfg = AutoClipConfig::default();
        assert!(!auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::MultiKill(3)),
            &cfg
        ));
        assert!(auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::Victory),
            &cfg
        ));
        assert!(auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::HeadshotKill),
            &cfg
        ));

        cfg.clip_kills = false;
        assert!(!auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::Kill),
            &cfg
        ));
        cfg.clip_kills = true;
        let mut rule = cfg.rule_for_game("cs2");
        rule.clip_kills = false;
        cfg.set_rule_for_game(rule);
        assert!(!auto_clip_event_allowed(
            &event("Counter-Strike 2", AutoClipEventKind::Kill),
            &cfg
        ));
        assert!(auto_clip_event_allowed(
            &event("League of Legends", AutoClipEventKind::MultiKill(2)),
            &cfg
        ));
        assert!(auto_clip_event_allowed(
            &event("Minecraft", AutoClipEventKind::Kill),
            &cfg
        ));
        assert!(!auto_clip_event_allowed(
            &event("Rocket League", AutoClipEventKind::Kill),
            &cfg
        ));
    }

    #[test]
    fn screen_source_needs_every_switch_on() {
        let mut cfg = AutoClipConfig {
            enabled: true,
            screen_detection_enabled: true,
            ..AutoClipConfig::default()
        };
        for game_id in ["valorant", "fortnite"] {
            cfg.set_rule_for_game(crate::config::AutoClipGameRule {
                game_id: game_id.to_owned(),
                screen_detection: true,
                ..Default::default()
            });
        }
        assert!(auto_clip_sources(&cfg, Some("Valorant")).contains(&"Screen"));
        assert!(!auto_clip_sources(&cfg, Some("Fortnite")).contains(&"Screen"));
        cfg.screen_detection_enabled = false;
        assert!(!auto_clip_sources(&cfg, Some("Valorant")).contains(&"Screen"));
    }

    #[test]
    fn status_sources_match_real_capabilities() {
        let cfg = AutoClipConfig::default();
        assert_eq!(
            auto_clip_sources(&cfg, Some("Valorant")),
            vec!["Audio", "Kill Sounds"]
        );
        assert!(auto_clip_sources(&cfg, Some("Valorant"))
            .iter()
            .all(|s| *s != "Game Events" && *s != "LoL Events"));
        assert_eq!(
            auto_clip_sources(&cfg, Some("Counter-Strike 2")),
            vec!["Game Events"]
        );
        assert_eq!(
            auto_clip_sources(&cfg, Some("League of Legends")),
            vec!["LoL Events"]
        );
        assert_eq!(
            auto_clip_sources(&cfg, Some("Minecraft")),
            vec!["Game Logs"]
        );
        assert!(auto_clip_sources(&cfg, Some("Rocket League")).is_empty());
        assert!(auto_clip_sources(&cfg, Some("Unknown Game")).is_empty());
        assert!(auto_clip_sources(&cfg, None).is_empty());

        let loud = AutoClipConfig {
            audio_spike_enabled: true,
            ..AutoClipConfig::default()
        };
        assert_eq!(
            auto_clip_sources(&loud, Some("Counter-Strike 2")),
            vec!["Game Events", "Audio"]
        );
        assert_eq!(
            auto_clip_sources(&loud, Some("Unknown Game")),
            vec!["Audio"]
        );
    }

    #[test]
    fn audio_level_feed_consumes_each_level_once() {
        let feed = AudioLevelFeed::new();
        let seq0 = feed.current_seq();
        feed.push_level(0.01);
        feed.push_level(0.15);
        feed.push_level(0.02);
        let (levels, seq) = feed.drain_since(seq0);
        assert_eq!(levels, vec![0.01, 0.15, 0.02]);
        assert_eq!(seq, seq0 + 3);
        let (levels2, seq2) = feed.drain_since(seq);
        assert!(levels2.is_empty());
        assert_eq!(seq2, seq);
        feed.push_level(0.20);
        let (levels3, _) = feed.drain_since(seq2);
        assert_eq!(levels3, vec![0.20]);
        feed.clear();
        assert!(feed.drain_since(0).0.is_empty());
    }

    #[test]
    fn audio_feed_short_spike_triggers_high_sensitivity() {
        let feed = AudioLevelFeed::new();
        let mut detector =
            AudioSpikeDetector::new(15.0).with_sensitivity(AutoClipSensitivity::High);
        let seq = feed.current_seq();
        let mut now = 0.0_f64;
        for _ in 0..10 {
            feed.push_level(0.02);
        }
        let (levels, _) = feed.drain_since(seq);
        for level in levels {
            assert!(detector.push_rms(level, "Valorant", now).is_none());
            now += 0.03;
        }
        feed.push_level(0.20);
        feed.push_level(0.20);
        let (levels, _) = feed.drain_since(seq + 10);
        let mut triggered = false;
        for level in levels {
            if detector.push_rms(level, "Valorant", now).is_some() {
                triggered = true;
            }
            now += 0.03;
        }
        assert!(triggered);
    }

    #[test]
    fn burst_does_not_merge_different_games() {
        let mut engine = AutoClipBurstEngine::new();
        assert_eq!(
            engine.push_event(kill_event("CS2", 10.0), 10.0, 8, 30, 5),
            Some("Kill".to_string())
        );
        assert_eq!(
            engine.push_event(kill_event("Valorant", 12.0), 12.0, 8, 30, 5),
            Some("Kill".to_string())
        );
        let session = engine.active_session.as_ref().expect("new session");
        assert_eq!(session.game, "Valorant");
        assert_eq!(session.kill_count, 1);
    }

    #[test]
    fn cooldown_starts_only_after_mark_saved() {
        let mut engine = AutoClipBurstEngine::new();
        assert!(engine
            .push_event(kill_event("CS2", 10.0), 10.0, 8, 30, 5)
            .is_some());
        assert!(engine.poll_ready(15.0).is_some());
        assert!(engine.last_saved_at.is_none());
        assert!(engine
            .push_event(kill_event("CS2", 16.0), 16.0, 8, 30, 5)
            .is_some());
        assert!(engine.poll_ready(30.0).is_some());
        engine.mark_saved(30.0);
        assert_eq!(engine.last_saved_at, Some(30.0));
        assert!(engine
            .push_event(kill_event("CS2", 40.0), 40.0, 8, 30, 5)
            .is_none());
        assert!(engine
            .push_event(kill_event("CS2", 60.0), 60.0, 8, 30, 5)
            .is_some());
    }

    #[test]
    fn cs2_first_snapshot_only_sets_baseline() {
        let mut state = Cs2GsiState::default();
        let mid_round = r#"{
            "player": { "team": "CT", "match_stats": { "kills": 7 }, "state": { "round_kills": 3, "round_killhs": 1 } },
            "round": { "phase": "live" }
        }"#;
        assert!(parse_cs2_gsi_json(mid_round, &mut state, 10.0).is_empty());
        let next = r#"{
            "player": { "team": "CT", "match_stats": { "kills": 8 }, "state": { "round_kills": 4, "round_killhs": 1 } },
            "round": { "phase": "live" }
        }"#;
        let events = parse_cs2_gsi_json(next, &mut state, 11.0);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, AutoClipEventKind::Kill);
    }

    #[test]
    fn cs2_first_snapshot_after_round_over_does_not_emit_win() {
        let mut state = Cs2GsiState::default();
        let over = r#"{
            "player": { "team": "CT", "state": { "round_kills": 1, "round_killhs": 0 } },
            "round": { "phase": "over", "win_team": "CT" }
        }"#;
        assert!(parse_cs2_gsi_json(over, &mut state, 10.0).is_empty());
        assert!(parse_cs2_gsi_json(over, &mut state, 11.0).is_empty());
    }

    #[test]
    fn lol_ignores_other_players_and_unknown_player() {
        let json = r#"{
            "Events": [
                { "EventID": 1, "EventName": "ChampionKill", "EventTime": 120.5, "KillerName": "OtherPlayer" },
                { "EventID": 2, "EventName": "Ace", "EventTime": 121.0, "Acer": "OtherPlayer" }
            ]
        }"#;
        let mut seen = HashSet::new();
        assert!(parse_lol_eventdata_json(json, Some("Faker"), &mut seen).is_empty());
        let mut seen_unknown = HashSet::new();
        assert!(parse_lol_eventdata_json(json, None, &mut seen_unknown).is_empty());
    }

    #[test]
    fn lol_tracker_primes_history_and_resets_on_new_match() {
        let first = r#"{
            "Events": [
                { "EventID": 1, "EventName": "ChampionKill", "EventTime": 10.0, "KillerName": "Faker" },
                { "EventID": 2, "EventName": "ChampionKill", "EventTime": 20.0, "KillerName": "Faker" }
            ]
        }"#;
        let mut tracker = LolPollTracker::default();
        assert!(parse_lol_events_tracked(first, Some("Faker"), &mut tracker).is_empty());
        assert!(tracker.primed);

        let next = r#"{
            "Events": [
                { "EventID": 1, "EventName": "ChampionKill", "EventTime": 10.0, "KillerName": "Faker" },
                { "EventID": 2, "EventName": "ChampionKill", "EventTime": 20.0, "KillerName": "Faker" },
                { "EventID": 3, "EventName": "ChampionKill", "EventTime": 30.0, "KillerName": "Faker" }
            ]
        }"#;
        let events = parse_lol_events_tracked(next, Some("Faker"), &mut tracker);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, AutoClipEventKind::Kill);

        let new_match = r#"{
            "Events": [
                { "EventID": 1, "EventName": "ChampionKill", "EventTime": 5.0, "KillerName": "Faker" }
            ]
        }"#;
        assert!(parse_lol_events_tracked(new_match, Some("Faker"), &mut tracker).is_empty());
        assert!(tracker.primed);
    }

    #[test]
    fn lol_tracker_resets_after_game_end() {
        let mut tracker = LolPollTracker::default();
        let first = r#"{"Events":[{"EventID":1,"EventName":"ChampionKill","EventTime":1.0,"KillerName":"Faker"}]}"#;
        assert!(parse_lol_events_tracked(first, Some("Faker"), &mut tracker).is_empty());
        let end = r#"{"Events":[
            {"EventID":1,"EventName":"ChampionKill","EventTime":1.0,"KillerName":"Faker"},
            {"EventID":2,"EventName":"GameEnd","EventTime":100.0,"Result":"Win"}
        ]}"#;
        let events = parse_lol_events_tracked(end, Some("Faker"), &mut tracker);
        assert!(events.iter().any(|e| e.kind == AutoClipEventKind::Victory));
        assert!(tracker.match_ended);
        assert!(!tracker.primed);
    }

    #[test]
    fn log_tail_handles_truncated_and_replaced_files() {
        let dir = std::env::temp_dir().join(format!("rewind_log_tail_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.log");
        std::fs::write(&path, "old line 1\nold line 2\n").unwrap();
        let mut state = LogTailState::new();
        assert!(state.read_new_lines(&path).is_empty());
        std::fs::write(&path, "old line 1\nold line 2\nnew line\n").unwrap();
        let lines = state.read_new_lines(&path);
        assert_eq!(lines, vec!["new line".to_string()]);

        std::fs::write(&path, "tiny\n").unwrap();
        let truncated = state.read_new_lines(&path);
        assert_eq!(truncated, vec!["tiny".to_string()]);

        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, "hist 1\nhist 2\n").unwrap();
        let replaced = state.read_new_lines(&path);
        assert!(replaced.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tone_buffer(freq: f32, amp: f32, seconds: f32) -> Vec<f32> {
        let n = (48_000.0 * seconds) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                (2.0 * std::f32::consts::PI * freq * t).sin() * amp
            })
            .collect()
    }

    fn noise_buffer(amp: f32, seconds: f32, seed: u32) -> Vec<f32> {
        let n = (48_000.0 * seconds) as usize;
        let mut state = seed.wrapping_mul(2654435761).wrapping_add(97);
        (0..n)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                let v = ((state >> 8) as f32 / 16_777_216.0) * 2.0 - 1.0;
                v * amp
            })
            .collect()
    }

    #[test]
    fn kill_cue_detects_short_bright_tones() {
        let mut detector =
            KillCueDetector::new().with_sensitivity(AutoClipSensitivity::Medium);
        let mut cues = detector.push_samples(&noise_buffer(0.01, 1.0, 7), 0.0);
        cues += detector.push_samples(&tone_buffer(3000.0, 0.15, 0.12), 1.0);
        cues += detector.push_samples(&noise_buffer(0.01, 0.2, 9), 1.12);
        assert_eq!(cues, 1);
        cues += detector.push_samples(&tone_buffer(3200.0, 0.15, 0.10), 1.72);
        cues += detector.push_samples(&noise_buffer(0.01, 0.2, 11), 1.82);
        assert_eq!(cues, 2);
    }

    #[test]
    fn kill_cue_ignores_broadband_and_sustained_sounds() {
        let mut detector = KillCueDetector::new().with_sensitivity(AutoClipSensitivity::High);
        let mut cues = detector.push_samples(&noise_buffer(0.01, 0.5, 1), 0.0);
        cues += detector.push_samples(&noise_buffer(0.25, 0.5, 2), 0.5);
        cues += detector.push_samples(&noise_buffer(0.01, 0.4, 3), 1.0);
        assert_eq!(cues, 0);

        let mut sustained = KillCueDetector::new().with_sensitivity(AutoClipSensitivity::High);
        let mut cues2 = sustained.push_samples(&noise_buffer(0.01, 0.5, 4), 0.0);
        cues2 += sustained.push_samples(&tone_buffer(3000.0, 0.15, 0.8), 0.5);
        cues2 += sustained.push_samples(&noise_buffer(0.01, 0.4, 5), 1.3);
        assert_eq!(cues2, 0);
    }

    #[test]
    fn kill_cue_sensitivity_changes_threshold() {
        let quiet_tone = tone_buffer(3000.0, 0.02, 0.10);
        let mut high = KillCueDetector::new().with_sensitivity(AutoClipSensitivity::High);
        let mut high_cues = high.push_samples(&noise_buffer(0.01, 0.4, 6), 0.0);
        high_cues += high.push_samples(&quiet_tone, 0.4);
        high_cues += high.push_samples(&noise_buffer(0.01, 0.15, 8), 0.5);
        assert_eq!(high_cues, 1);

        let mut low = KillCueDetector::new().with_sensitivity(AutoClipSensitivity::Low);
        let mut low_cues = low.push_samples(&noise_buffer(0.01, 0.4, 12), 0.0);
        low_cues += low.push_samples(&quiet_tone, 0.4);
        low_cues += low.push_samples(&noise_buffer(0.01, 0.15, 13), 0.5);
        assert_eq!(low_cues, 0);
    }

    #[test]
    fn kill_cue_feed_counts_cues_once() {
        let feed = KillCueFeed::new();
        feed.set_sensitivity(AutoClipSensitivity::Medium);
        let mut pushed = feed.push_samples(&noise_buffer(0.01, 0.6, 21), 0.0);
        pushed += feed.push_samples(&tone_buffer(3000.0, 0.15, 0.12), 0.6);
        pushed += feed.push_samples(&noise_buffer(0.01, 0.2, 22), 0.72);
        assert_eq!(pushed, 1);
        let (count, seq) = feed.drain_since(0);
        assert_eq!(count, 1);
        let (count2, seq2) = feed.drain_since(seq);
        assert_eq!(count2, 0);
        assert_eq!(seq2, seq);
        feed.clear();
        assert_eq!(feed.drain_since(seq).0, 0);
        assert_eq!(feed.current_seq(), seq);
    }

    #[test]
    fn kill_cue_events_gate_and_merge_into_multikills() {
        let cfg = AutoClipConfig::default();
        let cue = AutoClipEvent {
            game: "Valorant".to_string(),
            kind: AutoClipEventKind::AudioKillCue,
            label: "Kill Sound".to_string(),
            confidence: 0.78,
            timestamp_secs: 10.0,
        };
        assert!(auto_clip_event_allowed(&cue, &cfg));
        assert!(auto_clip_cues_wanted(&cfg, Some("Valorant")));
        assert!(!auto_clip_cues_wanted(&cfg, Some("Counter-Strike 2")));

        let mut no_kills = cfg.clone();
        no_kills.clip_kills = false;
        assert!(!auto_clip_event_allowed(&cue, &no_kills));
        assert!(!auto_clip_cues_wanted(&no_kills, Some("Valorant")));

        let mut engine = AutoClipBurstEngine::new();
        assert_eq!(
            engine.push_event(cue.clone(), 10.0, 8, 30, 5),
            Some("Kill Sound".to_string())
        );
        assert_eq!(
            engine.push_event(cue, 11.0, 8, 30, 5),
            Some("Double Kill (2x)".to_string())
        );
    }

    #[test]
    fn game_event_listener_ignores_web_pages() {
        let send = |extra: &str| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            client
                .write_all(format!("POST / HTTP/1.1\r\n{extra}Content-Length: 2\r\n\r\n{{}}").as_bytes())
                .unwrap();
            let (mut server, _) = listener.accept().unwrap();
            read_http_post_body(&mut server)
        };
        assert_eq!(send("User-Agent: Valve/Steam HTTP Client\r\n").as_deref(), Some("{}"));
        assert_eq!(send("Origin: https://example.com\r\n"), None);
    }

    #[test]
    fn game_event_listener_handles_huge_content_length_without_overflow() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let writer = thread::spawn(move || {
            let mut client = TcpStream::connect(addr).unwrap();
            let _ = client.write_all(
                format!(
                    "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n{{}}",
                    usize::MAX
                )
                .as_bytes(),
            );
            let _ = client.shutdown(std::net::Shutdown::Write);
        });
        let (mut server, _) = listener.accept().unwrap();
        assert_eq!(read_http_post_body(&mut server).as_deref(), Some("{}"));
        writer.join().unwrap();
    }

    #[test]
    fn cs2_gsi_ignores_spectated_teammate_kills() {
        let mut state = Cs2GsiState::default();
        let init = r#"{
            "provider": { "steamid": "76561198000000001" },
            "player": {
                "steamid": "76561198000000001",
                "team": "CT",
                "state": { "round_kills": 0, "round_killhs": 0 },
                "match_stats": { "kills": 3 }
            },
            "round": { "phase": "live" }
        }"#;
        assert!(parse_cs2_gsi_json(init, &mut state, 1.0).is_empty());

        let spectating_teammate = r#"{
            "provider": { "steamid": "76561198000000001" },
            "player": {
                "steamid": "76561198000000002",
                "team": "CT",
                "state": { "round_kills": 3, "round_killhs": 2 },
                "match_stats": { "kills": 12 }
            },
            "round": { "phase": "live" }
        }"#;
        assert!(parse_cs2_gsi_json(spectating_teammate, &mut state, 2.0).is_empty());
        assert_eq!(state.last_round_kills, 0);
        assert_eq!(state.last_match_kills, Some(3));

        let spectating_round_over = r#"{
            "provider": { "steamid": "76561198000000001" },
            "player": {
                "steamid": "76561198000000002",
                "team": "CT",
                "state": { "round_kills": 3, "round_killhs": 2 },
                "match_stats": { "kills": 12 }
            },
            "round": { "phase": "over", "win_team": "CT" }
        }"#;
        let round_end_events = parse_cs2_gsi_json(spectating_round_over, &mut state, 3.0);
        assert!(round_end_events.is_empty());

        let mut burst = AutoClipBurstEngine::new();
        burst.push_event(kill_event("Counter-Strike 2", 10.0), 10.0, 25, 15, 5);
        assert!(burst.poll_ready_with_min_kills(16.0, 3, 25).is_none());
        burst.push_event(kill_event("Counter-Strike 2", 24.0), 24.0, 25, 15, 5);
        assert!(burst.poll_ready_with_min_kills(30.0, 3, 25).is_none());
        burst.push_event(kill_event("Counter-Strike 2", 38.0), 38.0, 25, 15, 5);
        let res = burst.poll_ready_with_min_kills(44.0, 3, 25).expect("3k must save once");
        assert_eq!(res.kill_count, 3);
        assert!(res.label.contains("Triple"));

        let mut dropped = AutoClipBurstEngine::new();
        dropped.push_event(kill_event("Counter-Strike 2", 10.0), 10.0, 20, 15, 5);
        assert!(dropped.poll_ready_with_min_kills(35.0, 3, 20).is_none());
        assert!(dropped.active_session.is_none());

        let warmup_kill = r#"{
            "provider": { "steamid": "76561198000000001" },
            "map": { "phase": "warmup" },
            "player": {
                "steamid": "76561198000000001",
                "team": "CT",
                "state": { "health": 100, "round_kills": 1, "round_killhs": 1 },
                "match_stats": { "kills": 4 }
            },
            "round": { "phase": "live" }
        }"#;
        assert!(parse_cs2_gsi_json(warmup_kill, &mut state, 3.5).is_empty());

        let zero_kill_round_win = r#"{
            "provider": { "steamid": "76561198000000001" },
            "map": { "phase": "live" },
            "player": {
                "steamid": "76561198000000001",
                "team": "CT",
                "state": { "health": 100, "round_kills": 0, "round_killhs": 0 },
                "match_stats": { "kills": 4 }
            },
            "round": { "phase": "over", "win_team": "CT" }
        }"#;
        assert!(parse_cs2_gsi_json(zero_kill_round_win, &mut state, 3.8).is_empty());

        let own_kill_next_round = r#"{
            "provider": { "steamid": "76561198000000001" },
            "player": {
                "steamid": "76561198000000001",
                "team": "CT",
                "state": { "round_kills": 1, "round_killhs": 1 },
                "match_stats": { "kills": 4 }
            },
            "round": { "phase": "live" }
        }"#;
        let events = parse_cs2_gsi_json(own_kill_next_round, &mut state, 4.0);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, AutoClipEventKind::HeadshotKill);

        let spectating_enemy_win = r#"{
            "provider": { "steamid": "76561198000000001" },
            "player": {
                "steamid": "76561198000000009",
                "team": "T",
                "state": { "round_kills": 2, "round_killhs": 1 },
                "match_stats": { "kills": 8 }
            },
            "round": { "phase": "over", "win_team": "T" }
        }"#;
        assert!(parse_cs2_gsi_json(spectating_enemy_win, &mut state, 5.0).is_empty());
    }

    #[test]
    fn lol_matches_riot_id_with_or_without_tag() {
        let mut seen = HashSet::new();
        let json = r#"{
            "Events": [
                { "EventID": 1, "EventName": "ChampionKill", "EventTime": 10.0, "KillerName": "Faker" },
                { "EventID": 2, "EventName": "Ace", "EventTime": 20.0, "Acer": "Faker" },
                { "EventID": 3, "EventName": "ChampionKill", "EventTime": 30.0, "KillerName": "Faker#NA1" }
            ]
        }"#;
        let events = parse_lol_eventdata_json(json, Some("Faker#KR1"), &mut seen);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, AutoClipEventKind::Kill);
        assert_eq!(events[1].kind, AutoClipEventKind::ClutchOrAce);
    }

    #[test]
    fn log_tail_waits_for_complete_line_before_advancing() {
        let dir = std::env::temp_dir().join(format!(
            "rewind_log_tail_partial_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("partial.log");
        std::fs::write(&path, "boot\n").unwrap();
        let mut state = LogTailState::new();
        assert!(state.read_new_lines(&path).is_empty());

        std::fs::write(&path, "boot\n[0050.00] GameEvent: Goal").unwrap();
        assert!(state.read_new_lines(&path).is_empty());

        std::fs::write(&path, "boot\n[0050.00] GameEvent: GoalScored\n").unwrap();
        assert_eq!(
            state.read_new_lines(&path),
            vec!["[0050.00] GameEvent: GoalScored".to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_tail_skips_non_utf8_line_and_reads_following_events() {
        let dir = std::env::temp_dir().join(format!(
            "rewind_log_tail_utf8_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("utf8.log");
        std::fs::write(&path, b"boot\n").unwrap();
        let mut state = LogTailState::new();
        assert!(state.read_new_lines(&path).is_empty());

        let mut payload = b"boot\n".to_vec();
        payload.extend_from_slice(b"chat \xff\xfe bad\n[0050.00] GameEvent: GoalScored\n");
        std::fs::write(&path, &payload).unwrap();
        let lines = state.read_new_lines(&path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1], "[0050.00] GameEvent: GoalScored");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
