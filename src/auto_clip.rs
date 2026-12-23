use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CS2_GSI_DEFAULT_PORT: u16 = 43821;
const MAX_BURST_WINDOW_SECS: f64 = 45.0;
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
                AutoClipEventKind::Kill | AutoClipEventKind::HeadshotKill => {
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
            AutoClipEventKind::Kill | AutoClipEventKind::HeadshotKill => 1,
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

        let session = BurstSession {
            game: ev.game,
            first_event_at: now_secs,
            last_event_at: now_secs,
            kill_count,
            best_label: best_label.clone(),
            max_confidence: confidence,
            tail_deadline: (now_secs + tail_extend).min(now_secs + MAX_BURST_WINDOW_SECS),
        };
        self.active_session = Some(session);
        Some(best_label)
    }

    pub fn poll_ready(&mut self, now_secs: f64) -> Option<BurstResult> {
        let ready = self
            .active_session
            .as_ref()
            .is_some_and(|s| now_secs >= s.tail_deadline);
        if !ready {
            return None;
        }

        let session = self.active_session.take()?;
        self.last_saved_at = Some(now_secs);
        Some(BurstResult {
            game: session.game,
            label: session.best_label,
            kill_count: session.kill_count,
        })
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
    }
}

#[derive(Debug, Clone, Default)]
pub struct Cs2GsiState {
    pub last_match_kills: Option<u32>,
    pub last_round_kills: u32,
    pub last_round_killhs: u32,
    pub last_round_phase: Option<String>,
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
            state.last_round_kills = rk;
            state.last_round_killhs = round_killhs;
        }
    } else if let Some(mk) = match_kills {
        if let Some(prev) = state.last_match_kills {
            if mk > prev {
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

    if round_phase == Some("over") && !state.round_win_emitted {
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

pub fn start_cs2_gsi_listener(
    port: u16,
    tx: Sender<AutoClipEvent>,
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
    pub last_kills: Option<u32>,
    pub last_match_win: bool,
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
    let is_dota2 = val.get("hero").is_some()
        || val.pointer("/provider/appid").and_then(|v| v.as_u64()) == Some(570);
    if is_dota2 {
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
                    }
                }
            }
        }

        if let Some(end) = header_end {
            if buf.len() >= end + content_length {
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

    let end = header_end?;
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

pub fn ensure_cs2_gsi_cfg() -> Result<PathBuf, String> {
    let candidates = [
        r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg",
        r"C:\Program Files\Steam\steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg",
        r"D:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg",
        r"E:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg",
    ];

    let cfg_dir = candidates
        .iter()
        .map(Path::new)
        .find(|p| p.is_dir())
        .ok_or_else(|| "CS2 csgo/cfg directory not found on disk".to_string())?;

    let cfg_path = cfg_dir.join("gamestate_integration_rewind.cfg");
    let contents = format!(
        r#""Rewind Auto Clip Integration"
{{
    "uri" "http://127.0.0.1:{CS2_GSI_DEFAULT_PORT}"
    "timeout" "5.0"
    "buffer" "0.1"
    "throttle" "0.1"
    "heartbeat" "30.0"
    "data"
    {{
        "provider" "1"
        "map" "1"
        "round" "1"
        "player_id" "1"
        "player_state" "1"
        "player_match_stats" "1"
    }}
}}
"#
    );

    std::fs::write(&cfg_path, contents)
        .map_err(|e| format!("Failed to write {}: {e}", cfg_path.display()))?;
    Ok(cfg_path)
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
                if let (Some(me), Some(ac)) = (local_player, acer) {
                    if !ac.eq_ignore_ascii_case(me) {
                        continue;
                    }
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
    match local_player {
        None => true,
        Some(me) => actor.is_some_and(|a| a.eq_ignore_ascii_case(me)),
    }
}

pub fn is_lol_live_api_reachable() -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], 2999));
    TcpStream::connect_timeout(&addr, Duration::from_millis(50)).is_ok()
}

pub fn poll_lol_events_once(
    local_player: Option<&str>,
    seen_ids: &mut HashSet<i64>,
) -> Result<Vec<AutoClipEvent>, String> {
    if !is_lol_live_api_reachable() {
        return Err("LoL Live Client API unavailable".to_string());
    }

    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = std::process::Command::new(crate::win_ffi::system_exe("curl.exe"))
        .args([
            "-sk",
            "--max-time",
            "2",
            "https://127.0.0.1:2999/liveclientdata/eventdata",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to run curl.exe: {e}"))?;

    if !output.status.success() {
        return Err("LoL Live Client API unavailable".to_string());
    }

    let body = String::from_utf8_lossy(&output.stdout);
    Ok(parse_lol_eventdata_json(&body, local_player, seen_ids))
}

pub fn start_lol_poller(
    local_player: Option<String>,
    tx: Sender<AutoClipEvent>,
    cancel: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut seen_ids = HashSet::new();
        while !cancel.load(Ordering::Relaxed) {
            if let Ok(events) = poll_lol_events_once(local_player.as_deref(), &mut seen_ids) {
                for ev in events {
                    let _ = tx.send(ev);
                }
            }
            for _ in 0..10 {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    })
}

#[derive(Debug, Clone, Default)]
pub struct LogTailState {
    pub offsets: HashMap<PathBuf, u64>,
    line_buf: String,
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
        if let Some(&prev) = self.offsets.get(path) {
            if file_len == prev {
                return;
            }
        }

        let Ok(mut file) = std::fs::File::open(path) else {
            return;
        };
        let file_len = file.metadata().map(|m| m.len()).unwrap_or(file_len);

        let offset = match self.offsets.get(path).copied() {
            Some(prev) if prev <= file_len => prev,
            Some(_) => 0,
            None => {
                // Start tailing from EOF so historical log lines are not replayed.
                self.offsets.insert(path.to_path_buf(), file_len);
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
        loop {
            self.line_buf.clear();
            match reader.read_line(&mut self.line_buf) {
                Ok(0) => break,
                Ok(_) => {
                    let trimmed = self.line_buf.trim_end_matches(&['\r', '\n'][..]);
                    if !trimmed.is_empty() {
                        on_line(trimmed);
                    }
                }
                Err(_) => break,
            }
        }

        if let Ok(pos) = reader.stream_position() {
            self.offsets.insert(path.to_path_buf(), pos);
        } else {
            self.offsets.insert(path.to_path_buf(), file_len);
        }
        self.line_buf.clear();
        if self.line_buf.capacity() > 16_384 {
            self.line_buf.shrink_to(4_096);
        }
    }
}

#[inline]
fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    let first_lo = n[0].to_ascii_lowercase();
    let first_hi = n[0].to_ascii_uppercase();
    let limit = h.len() - n.len();
    let mut i = 0;
    while i <= limit {
        let b = h[i];
        if (b == first_lo || b == first_hi) && h[i..i + n.len()].eq_ignore_ascii_case(n) {
            return true;
        }
        i += 1;
    }
    false
}

pub fn parse_minecraft_log_line(line: &str, now_secs: f64) -> Option<AutoClipEvent> {
    if contains_ascii_ignore_case(line, "ender dragon")
        && (contains_ascii_ignore_case(line, "slain")
            || contains_ascii_ignore_case(line, "killed")
            || contains_ascii_ignore_case(line, "defeated"))
        || (contains_ascii_ignore_case(line, "wither")
            && (contains_ascii_ignore_case(line, "slain")
                || contains_ascii_ignore_case(line, "killed")
                || contains_ascii_ignore_case(line, "defeated")))
    {
        return Some(AutoClipEvent {
            game: "Minecraft".to_string(),
            kind: AutoClipEventKind::Victory,
            label: "Boss Defeated".to_string(),
            confidence: 0.95,
            timestamp_secs: now_secs,
        });
    }

    if contains_ascii_ignore_case(line, "has made the advancement")
        || contains_ascii_ignore_case(line, "has completed the challenge")
        || contains_ascii_ignore_case(line, "has reached the goal")
    {
        return Some(AutoClipEvent {
            game: "Minecraft".to_string(),
            kind: AutoClipEventKind::ClutchOrAce,
            label: "Advancement".to_string(),
            confidence: 0.85,
            timestamp_secs: now_secs,
        });
    }

    const DEATH_MARKERS: &[&str] = &[
        "was slain by",
        "was shot by",
        "fell from a high place",
        "hit the ground too hard",
        "tried to swim in lava",
        "burned to death",
        "blew up",
        "was blown up by",
        "drowned",
        "suffocated in a wall",
        "withered away",
        "starved to death",
    ];
    if DEATH_MARKERS
        .iter()
        .any(|m| contains_ascii_ignore_case(line, m))
    {
        return Some(AutoClipEvent {
            game: "Minecraft".to_string(),
            kind: AutoClipEventKind::Kill,
            label: "Death".to_string(),
            confidence: 0.75,
            timestamp_secs: now_secs,
        });
    }

    None
}

pub fn parse_rocket_league_log_line(line: &str, now_secs: f64) -> Option<AutoClipEvent> {
    if contains_ascii_ignore_case(line, "goalscored")
        || contains_ascii_ignore_case(line, "scored a goal")
        || (contains_ascii_ignore_case(line, "statevent")
            && contains_ascii_ignore_case(line, "goal"))
    {
        return Some(AutoClipEvent {
            game: "Rocket League".to_string(),
            kind: AutoClipEventKind::Kill,
            label: "Goal".to_string(),
            confidence: 0.90,
            timestamp_secs: now_secs,
        });
    }

    if contains_ascii_ignore_case(line, "matchended")
        || contains_ascii_ignore_case(line, "match_ended")
        || (contains_ascii_ignore_case(line, "gameover")
            && contains_ascii_ignore_case(line, "win"))
        || contains_ascii_ignore_case(line, "match victory")
    {
        return Some(AutoClipEvent {
            game: "Rocket League".to_string(),
            kind: AutoClipEventKind::Victory,
            label: "Victory".to_string(),
            confidence: 0.92,
            timestamp_secs: now_secs,
        });
    }

    None
}

fn minecraft_log_path() -> Option<&'static PathBuf> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        std::env::var_os("APPDATA").map(|appdata| {
            PathBuf::from(appdata)
                .join(".minecraft")
                .join("logs")
                .join("latest.log")
        })
    })
    .as_ref()
}

fn rocket_league_log_path() -> Option<&'static PathBuf> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        std::env::var_os("USERPROFILE").map(|userprofile| {
            PathBuf::from(userprofile)
                .join("Documents")
                .join("My Games")
                .join("Rocket League")
                .join("TAGame")
                .join("Logs")
                .join("Launch.log")
        })
    })
    .as_ref()
}

pub fn poll_game_logs_for_game(
    state: &mut LogTailState,
    game_id: Option<&str>,
    now_secs: f64,
) -> Vec<AutoClipEvent> {
    let mut events = Vec::new();

    if matches!(game_id, None | Some("minecraft")) {
        if let Some(mc_log) = minecraft_log_path() {
            state.for_each_new_line(mc_log, |line| {
                if let Some(ev) = parse_minecraft_log_line(line, now_secs) {
                    events.push(ev);
                }
            });
        }
    }

    if matches!(game_id, None | Some("rocket_league")) {
        if let Some(rl_log) = rocket_league_log_path() {
            state.for_each_new_line(rl_log, |line| {
                if let Some(ev) = parse_rocket_league_log_line(line, now_secs) {
                    events.push(ev);
                }
            });
        }
    }

    events
}

pub fn poll_game_logs(state: &mut LogTailState, now_secs: f64) -> Vec<AutoClipEvent> {
    poll_game_logs_for_game(state, None, now_secs)
}

#[derive(Debug, Clone)]
pub struct AudioSpikeDetector {
    pub baseline_rms: f32,
    pub fast_rms: f32,
    pub consecutive_spike_frames: u32,
    pub last_trigger_secs: Option<f64>,
    pub cooldown_secs: f64,
    initialized: bool,
}

impl Default for AudioSpikeDetector {
    fn default() -> Self {
        Self::new(15.0)
    }
}

impl AudioSpikeDetector {
    const BASELINE_ALPHA: f32 = 0.02;
    const SPIKE_MULTIPLIER: f32 = 3.2;
    const MIN_ABSOLUTE_RMS: f32 = 0.08;
    const MIN_CONSECUTIVE_FRAMES: u32 = 2;

    pub fn new(cooldown_secs: f64) -> Self {
        Self {
            baseline_rms: 0.0,
            fast_rms: 0.0,
            consecutive_spike_frames: 0,
            last_trigger_secs: None,
            cooldown_secs,
            initialized: false,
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

        let is_spike = rms > self.baseline_rms * Self::SPIKE_MULTIPLIER
            && rms > Self::MIN_ABSOLUTE_RMS;
        if is_spike {
            self.consecutive_spike_frames += 1;
        } else {
            self.consecutive_spike_frames = 0;
        }

        self.baseline_rms =
            self.baseline_rms * (1.0 - Self::BASELINE_ALPHA) + rms * Self::BASELINE_ALPHA;

        if self.consecutive_spike_frames >= Self::MIN_CONSECUTIVE_FRAMES {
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
        assert_eq!(ev1.len(), 1);
        assert_eq!(ev1[0].kind, AutoClipEventKind::HeadshotKill);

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
    fn minecraft_log_line_parsing() {
        let adv = parse_minecraft_log_line(
            "[12:00:01] [Render thread/INFO]: [System] [CHAT] Steve has made the advancement [Cover Me in Diamonds]",
            50.0,
        )
        .expect("advancement should trigger");
        assert_eq!(adv.game, "Minecraft");
        assert_eq!(adv.kind, AutoClipEventKind::ClutchOrAce);
        assert_eq!(adv.label, "Advancement");

        let boss = parse_minecraft_log_line(
            "[12:10:00] [Server thread/INFO]: Ender Dragon was slain by Steve",
            60.0,
        )
        .expect("boss kill should trigger");
        assert_eq!(boss.kind, AutoClipEventKind::Victory);

        let death = parse_minecraft_log_line(
            "[12:12:00] [Render thread/INFO]: [System] [CHAT] Steve fell from a high place",
            70.0,
        )
        .expect("death should trigger");
        assert_eq!(death.kind, AutoClipEventKind::Kill);
        assert_eq!(death.label, "Death");

        assert!(parse_minecraft_log_line("[12:13:00] [Render thread/INFO]: Loaded 12 chunks", 80.0).is_none());
    }

    #[test]
    fn audio_spike_detector_triggers_and_cools_down() {
        let mut detector = AudioSpikeDetector::new(10.0);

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

        // 4. Log line parsing (Minecraft + Rocket League): 50,000 noise + event lines
        let mc_noise = "[12:13:00] [Render thread/INFO]: Loaded 12 chunks in 4.2ms";
        let rl_noise = "[0042.10] Log: Tick Delta=0.01667 FPS=60.0 NetMode=Standalone";
        let t3 = Instant::now();
        for i in 0..50_000_u64 {
            let _ = std::hint::black_box(parse_minecraft_log_line(
                std::hint::black_box(mc_noise),
                i as f64,
            ));
            let _ = std::hint::black_box(parse_rocket_league_log_line(
                std::hint::black_box(rl_noise),
                i as f64,
            ));
        }
        let log_ns_per_pair = t3.elapsed().as_nanos() as f64 / 50_000.0;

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
            "audio={audio_ns_per_frame:.1}ns/frame cs2_gsi={cs2_us_per_call:.2}us/call lol_json={lol_us_per_call:.2}us/call log_parse={log_ns_per_pair:.1}ns/pair log_idle={log_idle_us_per_poll:.2}us/poll burst={burst_ns_per_tick:.1}ns/tick lol_offline={lol_offline_ms:.2}ms"
        );
        if std::env::var_os("REWIND_WRITE_BENCH").is_some() {
            let _ = std::fs::write("target/bench_result.txt", &report);
        }
        eprintln!("BENCHMARK: {report}");
    }

    #[test]
    fn log_tail_state_clear_releases_buffers() {
        let mut state = LogTailState::new();
        state.offsets.insert(PathBuf::from("dummy.log"), 123);
        state.line_buf.push_str(&"x".repeat(20_000));
        state.clear();
        assert!(state.offsets.is_empty());
        assert_eq!(state.offsets.capacity(), 0);
        assert_eq!(state.line_buf.capacity(), 0);
    }
}
