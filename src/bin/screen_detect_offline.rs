use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rewind::screen_detect::score::{read_score, ScoreChange, ScoreWatcher};
use rewind::screen_detect::valorant::{
    KillEvent, KillSource, RoundAction, SaveReason, ValorantKillTracker, ValorantRoundTracker,
};
use rewind::screen_detect::{
    even_crop, scale_region, video, VALORANT_KILL_FEED, VALORANT_SCORE,
};

const FEED_FPS: f64 = 5.0;
const SCORE_FPS: f64 = 2.0;

struct Args {
    video: PathBuf,
    json: Option<PathBuf>,
    kills_only: bool,
}

fn usage() -> &'static str {
    "usage: screen-detect-offline <video> [--json <file>] [--kills-only]"
}

fn parse_args() -> Result<Args, String> {
    let mut video = None;
    let mut json = None;
    let mut kills_only = false;
    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--json" => {
                json = Some(PathBuf::from(
                    it.next().ok_or_else(|| "--json needs a path".to_string())?,
                ))
            }
            "--kills-only" => kills_only = true,
            "-h" | "--help" => return Err(String::new()),
            other if other.starts_with("--") => {
                return Err(format!("unknown argument: {other}"));
            }
            other => {
                if video.is_some() {
                    return Err(format!("unexpected extra argument: {other}"));
                }
                video = Some(PathBuf::from(other));
            }
        }
    }
    Ok(Args {
        video: video.ok_or_else(|| "missing video path".to_string())?,
        json,
        kills_only,
    })
}

#[derive(Debug, Clone)]
enum TimelineEvent {
    Kill(KillEvent),
    Score(ScoreChange),
}

impl TimelineEvent {
    fn time(&self) -> f64 {
        match self {
            Self::Kill(k) => k.first_seen_secs,
            Self::Score(s) => s.time_secs,
        }
    }

    fn order(&self) -> u8 {
        match self {
            Self::Kill(_) => 0,
            Self::Score(_) => 1,
        }
    }
}

fn fmt_time(secs: f64) -> String {
    let secs = secs.max(0.0);
    let mins = (secs / 60.0).floor() as u64;
    let rem = secs - mins as f64 * 60.0;
    format!("{mins:02}:{rem:05.2}")
}

fn collect_kills(
    video_path: &Path,
    info: video::VideoInfo,
) -> Result<(Vec<KillEvent>, f64), String> {
    let crop = even_crop(
        scale_region(VALORANT_KILL_FEED, info.width, info.height)
            .ok_or_else(|| "kill feed region is empty for this video size".to_string())?,
    )
    .ok_or_else(|| "kill feed crop is too small".to_string())?;
    let mut stream = video::open_crop_stream(video_path, crop, FEED_FPS)?;
    let mut tracker = ValorantKillTracker::new(2);
    let mut kills = Vec::new();
    let mut index = 0_u64;
    while let Some(frame) = stream.next_frame()? {
        let t = index as f64 / FEED_FPS;
        kills.extend(tracker.process_feed_crop(
            &frame,
            stream.width,
            stream.height,
            info.height,
            t,
        ));
        index += 1;
    }
    Ok((kills, index as f64 / FEED_FPS))
}

fn collect_score_changes(
    video_path: &Path,
    info: video::VideoInfo,
) -> Result<Vec<ScoreChange>, String> {
    let crop = even_crop(
        scale_region(VALORANT_SCORE, info.width, info.height)
            .ok_or_else(|| "score region is empty for this video size".to_string())?,
    )
    .ok_or_else(|| "score crop is too small".to_string())?;
    let mut stream = video::open_crop_stream(video_path, crop, SCORE_FPS)?;
    let mut watcher = ScoreWatcher::new();
    let mut changes = Vec::new();
    let mut index = 0_u64;
    while let Some(frame) = stream.next_frame()? {
        let t = index as f64 / SCORE_FPS;
        let reading = read_score(&frame, stream.width, stream.height);
        if let Some(change) = watcher.observe(reading, t) {
            changes.push(change);
        }
        index += 1;
    }
    Ok(changes)
}

fn run(args: Args) -> Result<(), String> {
    let info = video::probe_video(&args.video)?;
    let (kills, video_end_secs) = collect_kills(&args.video, info)?;
    let score_changes = if args.kills_only {
        Vec::new()
    } else {
        collect_score_changes(&args.video, info)?
    };

    if args.kills_only {
        for kill in &kills {
            println!("kill {}", fmt_time(kill.first_seen_secs));
        }
        println!("kills={}", kills.len());
        return Ok(());
    }

    let mut events: Vec<TimelineEvent> = kills
        .iter()
        .cloned()
        .map(TimelineEvent::Kill)
        .chain(score_changes.iter().copied().map(TimelineEvent::Score))
        .collect();
    events.sort_by(|a, b| {
        a.time()
            .total_cmp(&b.time())
            .then(a.order().cmp(&b.order()))
    });

    let mut rounds = ValorantRoundTracker::new();
    let mut kills_json = Vec::new();
    let mut saves_json = Vec::new();
    let mut kill_count = 0_u64;
    let mut save_count = 0_u64;
    let mut event_index = 0_usize;
    let mut now = 0.0_f64;

    loop {
        let next_event = events.get(event_index).map(|e| e.time());
        let next_due = rounds.next_tick_secs().map(|t| t.max(now));
        let next_time = match (next_event, next_due) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some(t) = next_time else {
            break;
        };
        if t > video_end_secs + 1e-9 {
            break;
        }
        now = now.max(t);
        let mut actions = Vec::new();
        while event_index < events.len() && events[event_index].time() <= now + 1e-9 {
            match &events[event_index] {
                TimelineEvent::Kill(kill) => {
                    kills_json.push(serde_json::json!({
                        "time_secs": kill.first_seen_secs,
                        "time": fmt_time(kill.first_seen_secs),
                    }));
                    actions.extend(rounds.on_kill(kill.first_seen_secs, KillSource::Screen));
                }
                TimelineEvent::Score(change) => {
                    actions.extend(rounds.on_score_change(change.time_secs));
                }
            }
            event_index += 1;
        }
        actions.extend(rounds.tick(now));
        handle_actions(
            &mut rounds,
            actions,
            now,
            &mut kill_count,
            &mut save_count,
            &mut saves_json,
        );
    }

    let end_time = video_end_secs.max(now);
    let end_actions = rounds.on_match_end(end_time);
    handle_actions(
        &mut rounds,
        end_actions,
        end_time,
        &mut kill_count,
        &mut save_count,
        &mut saves_json,
    );

    println!("kills={kill_count} saves={save_count} score_changes={}", score_changes.len());

    if let Some(path) = &args.json {
        let payload = serde_json::json!({
            "video": args.video.to_string_lossy(),
            "kills": kills_json,
            "saves": saves_json,
        });
        fs::write(path, serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?)
            .map_err(|e| format!("write {}: {e}", path.display()))?;
    }
    Ok(())
}

fn handle_actions(
    rounds: &mut ValorantRoundTracker,
    actions: Vec<RoundAction>,
    now: f64,
    kill_count: &mut u64,
    save_count: &mut u64,
    saves_json: &mut Vec<serde_json::Value>,
) {
    for action in actions {
        match action {
            RoundAction::KillRecorded {
                time_secs,
                round_kills,
                game_kills,
                ..
            } => {
                *kill_count += 1;
                println!(
                    "kill {}  round={round_kills} game={game_kills}",
                    fmt_time(time_secs)
                );
            }
            RoundAction::RoundEnded { time_secs, kills } => {
                println!("round end {}  kills={kills}", fmt_time(time_secs));
            }
            RoundAction::SaveClip {
                request_id,
                clip_start_secs,
                clip_end_secs,
                round_kills,
                game_kills,
                reason,
            } => {
                *save_count += 1;
                let reason_label = match reason {
                    SaveReason::RoundEnd => "round-end",
                    SaveReason::MissedRoundEnd => "missed-round-end",
                    SaveReason::MatchEnd => "match-end",
                    SaveReason::FightEnd => "fight-end",
                };
                println!(
                    "save #{}  {}..{}  kills={round_kills} game={game_kills} reason={reason_label}",
                    save_count,
                    fmt_time(clip_start_secs),
                    fmt_time(clip_end_secs)
                );
                saves_json.push(serde_json::json!({
                    "clip_start_secs": clip_start_secs,
                    "clip_end_secs": clip_end_secs,
                    "round_kills": round_kills,
                    "game_kills": game_kills,
                    "reason": reason_label,
                }));
                rounds.on_save_result(request_id, true, now);
            }
            RoundAction::Warning(message) => {
                println!("warning: {message}");
            }
        }
    }
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("{e}");
            }
            eprintln!("{}", usage());
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
