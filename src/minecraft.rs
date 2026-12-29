use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use crate::auto_clip::{decode_log_line, file_identity, AutoClipEvent, AutoClipEventKind, LogTailState};

const LOOK_AGAIN: Duration = Duration::from_secs(10);
const NAME_SEARCH_BYTES: u64 = 8 * 1024 * 1024;
const DRAGON_TITLE_KEY: &str = "advancements.end.kill_dragon.title";

static LOG_FOUND: AtomicBool = AtomicBool::new(false);

pub fn log_found() -> bool {
    LOG_FOUND.load(Ordering::Relaxed)
}

const ENGLISH_ADVANCEMENTS: [&str; 5] = [
    "%s has made the advancement %s",
    "%s has completed the challenge %s",
    "%s has reached the goal %s",
    "%s has just earned the achievement %s",
    "%s has earned the achievement %s",
];

const ENGLISH_DEATHS: [&str; 71] = [
    "%1$s was killed while trying to hurt %2$s",
    "%1$s fell off some twisting vines",
    "%1$s fell off some weeping vines",
    "%2$s showed %1$s that not just the floor is lava",
    "%1$s tried to swim in lava to escape %2$s",
    "%1$s died because not just the floor is lava",
    "%1$s was squashed by a falling anvil",
    "%1$s was squashed by a falling block",
    "%1$s was skewered by a falling stalactite",
    "%1$s was impaled on a stalagmite",
    "%1$s was shot by %2$s",
    "%1$s was shot by a skull from %2$s",
    "%1$s was killed by %2$s",
    "%1$s was killed by %2$s using magic",
    "%1$s was killed by magic",
    "%1$s was killed by even more magic",
    "%1$s was killed",
    "%1$s was killed trying to hurt %2$s",
    "%1$s was killed by %3$s trying to hurt %2$s",
    "%1$s was pricked to death",
    "%1$s walked into a cactus",
    "%1$s was squished too much",
    "%1$s was squashed by %2$s",
    "%1$s was smashed by %2$s",
    "%1$s was speared by %2$s",
    "%1$s was roasted in dragon's breath",
    "%1$s was roasted in dragon's breath by %2$s",
    "%1$s drowned",
    "%1$s died from dehydration",
    "%1$s blew up",
    "%1$s was blown up by %2$s",
    "%1$s hit the ground too hard",
    "%1$s was fireballed by %2$s",
    "%1$s went off with a bang",
    "%1$s went off with a bang due to a firework fired from %3$s by %2$s",
    "%1$s experienced kinetic energy",
    "%1$s froze to death",
    "%1$s was frozen to death by %2$s",
    "%1$s died",
    "%1$s died because of %2$s",
    "%1$s discovered the floor was lava",
    "%1$s walked into the danger zone due to %2$s",
    "%1$s went up in flames",
    "%1$s walked into fire",
    "%1$s suffocated in a wall",
    "%1$s tried to swim in lava",
    "%1$s was struck by lightning",
    "%1$s was slain by %2$s",
    "%1$s burned to death",
    "%1$s was burned to a crisp",
    "%1$s was burnt to a crisp",
    "%1$s fell out of the world",
    "%1$s didn't want to live in the same world as %2$s",
    "%1$s left the confines of this world",
    "%1$s was obliterated by a sonically-charged shriek",
    "%1$s starved to death",
    "%1$s was stung to death",
    "%1$s was stung to death by %2$s",
    "%1$s was poked to death by a sweet berry bush",
    "%1$s was impaled by %2$s",
    "%1$s withered away",
    "%1$s was pummeled by %2$s",
    "%1$s fell from a high place",
    "%1$s fell off a ladder",
    "%1$s fell off some vines",
    "%1$s fell off scaffolding",
    "%1$s fell while climbing",
    "%1$s was doomed to fall",
    "%1$s was doomed to fall by %2$s",
    "%1$s fell too far and was finished by %2$s",
    "%1$s was too soft for this world",
];

const ENGLISH_ENDINGS: [&str; 6] = [
    "",
    " using %3$s",
    " while trying to escape %2$s",
    " whilst trying to escape %2$s",
    " while fighting %2$s",
    " whilst fighting %2$s",
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    Value(usize),
}

#[derive(Debug, Clone)]
struct Template(Vec<Piece>);

impl Template {
    fn parse(pattern: &str) -> Option<Self> {
        let mut pieces: Vec<Piece> = Vec::new();
        let mut text = String::new();
        let mut next = 1;
        let mut rest = pattern;
        while let Some(at) = rest.find('%') {
            text.push_str(&rest[..at]);
            rest = &rest[at + 1..];
            if let Some(after) = rest.strip_prefix('%') {
                text.push('%');
                rest = after;
                continue;
            }
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let index = if digits > 0 && rest[digits..].starts_with("$s") {
                let index = rest[..digits].parse().ok()?;
                rest = &rest[digits + 2..];
                index
            } else {
                rest = rest.strip_prefix('s')?;
                next += 1;
                next - 1
            };
            if !text.is_empty() {
                pieces.push(Piece::Text(std::mem::take(&mut text)));
            } else if matches!(pieces.last(), Some(Piece::Value(_))) {
                return None;
            }
            pieces.push(Piece::Value(index));
        }
        text.push_str(rest);
        if !text.is_empty() {
            pieces.push(Piece::Text(text));
        }
        let says_something = |p: &Piece| matches!(p, Piece::Text(t) if t.chars().any(char::is_alphabetic));
        let named = pieces.contains(&Piece::Value(1));
        (named && pieces.iter().any(says_something)).then_some(Self(pieces))
    }

    fn values<'a>(&self, message: &'a str) -> Option<[&'a str; 4]> {
        let mut found = [""; 4];
        let mut rest = message;
        let mut open: Option<usize> = None;
        for (n, piece) in self.0.iter().enumerate() {
            match piece {
                Piece::Value(index) => open = Some(*index),
                Piece::Text(text) => {
                    let Some(index) = open.take() else {
                        rest = rest.strip_prefix(text.as_str())?;
                        continue;
                    };
                    let at = if n + 1 == self.0.len() {
                        rest.ends_with(text.as_str()).then(|| rest.len() - text.len())?
                    } else {
                        rest.find(text.as_str())?
                    };
                    if at == 0 {
                        return None;
                    }
                    if let Some(slot) = found.get_mut(index) {
                        *slot = &rest[..at];
                    }
                    rest = &rest[at + text.len()..];
                }
            }
        }
        match open {
            Some(_) if rest.is_empty() => None,
            Some(index) => {
                if let Some(slot) = found.get_mut(index) {
                    *slot = rest;
                }
                Some(found)
            }
            None => rest.is_empty().then_some(found),
        }
    }
}

struct Phrases {
    advancements: Vec<Template>,
    deaths: Vec<Template>,
    dragon_titles: Vec<String>,
}

impl Phrases {
    fn new(texts: &[(String, String)]) -> Self {
        let mut seen = HashSet::new();
        let mut all = |patterns: &mut dyn Iterator<Item = String>| -> Vec<Template> {
            patterns.filter(|p| seen.insert(p.clone())).filter_map(|p| Template::parse(p.trim())).collect()
        };
        let with_prefix = |prefixes: &'static [&'static str]| {
            texts
                .iter()
                .filter(move |(key, _)| prefixes.iter().any(|p| key.starts_with(p)))
                .map(|(_, text)| text.clone())
        };
        let english = ENGLISH_DEATHS
            .iter()
            .flat_map(|death| ENGLISH_ENDINGS.iter().map(move |ending| format!("{death}{ending}")));
        Self {
            advancements: all(
                &mut ENGLISH_ADVANCEMENTS
                    .iter()
                    .map(|p| (*p).to_owned())
                    .chain(with_prefix(&["chat.type.advancement.", "chat.type.achievement"])),
            ),
            deaths: all(&mut with_prefix(&["death."]).chain(english)),
            dragon_titles: std::iter::once("Free the End".to_owned())
                .chain(texts.iter().filter(|(key, _)| key == DRAGON_TITLE_KEY).map(|(_, t)| t.clone()))
                .collect(),
        }
    }

    fn event(&self, message: &str, me: &str) -> Option<(AutoClipEventKind, &'static str)> {
        for template in &self.advancements {
            let Some(values) = template.values(message).filter(|v| is_player(v[1], me)) else {
                continue;
            };
            let title = values[2].trim().trim_start_matches('[').trim_end_matches(']');
            return Some(if self.dragon_titles.iter().any(|t| t == title) {
                (AutoClipEventKind::Victory, "Boss Defeated")
            } else {
                (AutoClipEventKind::ClutchOrAce, "Advancement")
            });
        }
        let mut killed = false;
        for template in &self.deaths {
            let Some(values) = template.values(message) else {
                continue;
            };
            if is_player(values[1], me) {
                return Some((AutoClipEventKind::Kill, "Death"));
            }
            killed |= values[2] == me && is_account_name(values[1]);
        }
        killed.then_some((AutoClipEventKind::Kill, "Player Kill"))
    }
}

fn is_account_name(name: &str) -> bool {
    (3..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn is_player(shown: &str, me: &str) -> bool {
    if shown == me {
        return true;
    }
    let part_of_name = |c: char| c.is_alphanumeric() || c == '_';
    shown.len() <= me.len() + 24
        && !shown.contains([':', '<', '>', '»', '→'])
        && shown.match_indices(me).any(|(at, _)| {
            !shown[..at].chars().next_back().is_some_and(part_of_name)
                && !shown[at + me.len()..].chars().next().is_some_and(part_of_name)
        })
}

fn chat_message(line: &str) -> Option<String> {
    let (_, message) = line.split_once("[CHAT] ")?;
    let mut plain = String::with_capacity(message.len());
    let mut chars = message.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            plain.push(c);
        }
    }
    let plain = plain.trim();
    (!plain.is_empty() && !plain.starts_with('<')).then(|| plain.to_owned())
}

fn account_name(line: &str) -> Option<String> {
    let (head, name) = line.split_once("Setting user: ")?;
    let name = name.trim();
    (!head.contains("[CHAT]") && is_account_name(name)).then(|| name.to_owned())
}

fn account_in_log(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file.take(NAME_SEARCH_BYTES));
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).ok()? > 0 {
        if let Some(name) = account_name(&decode_log_line(&line)) {
            return Some(name);
        }
        line.clear();
    }
    None
}

fn folders_in(dir: PathBuf) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

fn game_dirs(roaming: &Path, local: &Path, home: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![
        roaming.join(".minecraft"),
        home.join(".lunarclient").join("offline").join("multiver"),
    ];
    for instances in [
        roaming.join("PrismLauncher").join("instances"),
        roaming.join("PolyMC").join("instances"),
        roaming.join("ModrinthApp").join("profiles"),
        roaming.join("com.modrinth.theseus").join("profiles"),
        roaming.join("ATLauncher").join("instances"),
        roaming.join("gdlauncher_next").join("instances"),
        roaming.join("gdlauncher_carbon").join("data").join("instances"),
        roaming.join(".technic").join("modpacks"),
        local.join(".ftba").join("instances"),
        home.join("curseforge").join("minecraft").join("Instances"),
        home.join("Documents").join("Curse").join("Minecraft").join("Instances"),
    ] {
        for instance in folders_in(instances) {
            dirs.extend([".minecraft", "minecraft", "instance"].map(|inner| instance.join(inner)));
            dirs.push(instance);
        }
    }
    dirs
}

fn newest_log(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .map(|dir| dir.join("logs").join("latest.log"))
        .filter_map(|log| Some((std::fs::metadata(&log).ok()?.modified().ok()?, log)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, log)| log)
}

fn game_language(game_dir: &Path) -> String {
    std::fs::read_to_string(game_dir.join("options.txt"))
        .ok()
        .and_then(|options| options.lines().find_map(|l| l.strip_prefix("lang:").map(|l| l.trim().to_lowercase())))
        .unwrap_or_default()
}

fn asset_dirs(game_dir: &Path, roaming: &Path, home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = game_dir
        .ancestors()
        .take(5)
        .flat_map(|dir| [dir.join("assets"), dir.join("meta").join("assets")])
        .collect();
    dirs.push(roaming.join(".minecraft").join("assets"));
    dirs.push(home.join("curseforge").join("minecraft").join("Install").join("assets"));
    dirs.retain(|dir| dir.join("indexes").is_dir());
    dirs
}

fn language_texts(asset_dirs: &[PathBuf], language: &str) -> Vec<(String, String)> {
    const NEWEST_INDEXES: usize = 4;
    let mut indexes: Vec<(SystemTime, PathBuf)> = asset_dirs
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir.join("indexes")).into_iter().flatten().flatten())
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    indexes.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut texts = Vec::new();
    let mut used = HashSet::new();
    for (_, index) in indexes.into_iter().take(NEWEST_INDEXES) {
        let Some(hash) = language_file_hash(&index, language).filter(|hash| used.insert(hash.clone())) else {
            continue;
        };
        let Some(assets) = index.ancestors().nth(2) else {
            continue;
        };
        if let Ok(raw) = std::fs::read(assets.join("objects").join(&hash[..2]).join(&hash)) {
            texts.extend(parse_language_file(&String::from_utf8_lossy(&raw)));
        }
    }
    texts
}

fn language_file_hash(index: &Path, language: &str) -> Option<String> {
    let index: serde_json::Value = serde_json::from_slice(&std::fs::read(index).ok()?).ok()?;
    let wanted = ["json", "lang"].map(|ext| format!("minecraft/lang/{language}.{ext}"));
    let (_, entry) = index
        .get("objects")?
        .as_object()?
        .iter()
        .find(|(name, _)| wanted.iter().any(|w| name.eq_ignore_ascii_case(w)))?;
    let hash = entry.get("hash")?.as_str()?;
    (hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_owned())
}

fn parse_language_file(raw: &str) -> Vec<(String, String)> {
    let wanted = |key: &str| {
        key.starts_with("death.")
            || key.starts_with("chat.type.advancement.")
            || key.starts_with("chat.type.achievement")
            || key == DRAGON_TITLE_KEY
    };
    if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(raw) {
        return map
            .into_iter()
            .filter(|(key, _)| wanted(key))
            .filter_map(|(key, text)| Some((key, text.as_str()?.to_owned())))
            .collect();
    }
    raw.lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| wanted(key))
        .map(|(key, text)| (key.to_owned(), text.trim_end().to_owned()))
        .collect()
}

#[derive(Default)]
pub struct MinecraftLog {
    looked_at: Option<Instant>,
    path: Option<PathBuf>,
    file: Option<u64>,
    me: Option<String>,
    language: Option<String>,
    phrases: Option<Phrases>,
}

impl MinecraftLog {
    pub fn poll(&mut self, tail: &mut LogTailState, now_secs: f64) -> Vec<AutoClipEvent> {
        if self.looked_at.is_none_or(|at| at.elapsed() >= LOOK_AGAIN) {
            self.looked_at = Some(Instant::now());
            let folder = |name: &str| std::env::var_os(name).map(PathBuf::from).unwrap_or_default();
            self.look(&folder("APPDATA"), &folder("LOCALAPPDATA"), &folder("USERPROFILE"));
        }
        self.read(tail, now_secs)
    }

    fn look(&mut self, roaming: &Path, local: &Path, home: &Path) {
        let path = newest_log(&game_dirs(roaming, local, home));
        LOG_FOUND.store(path.is_some(), Ordering::Relaxed);
        let file = path.as_deref().and_then(file_identity);
        if path != self.path || file != self.file {
            (self.me, self.language) = (None, None);
            (self.path, self.file) = (path, file);
            if self.path.is_some() {
                crate::log::info("auto_clip", "Minecraft log found");
            }
        }
        let Some(log) = self.path.as_deref() else {
            return;
        };
        if self.me.is_none() {
            self.me = account_in_log(log);
            if self.me.is_none() {
                crate::log::info("auto_clip", "Minecraft log has no player name yet");
            }
        }
        let Some(game_dir) = log.ancestors().nth(2) else {
            return;
        };
        let language = game_language(game_dir);
        if self.phrases.is_none() || self.language.as_ref() != Some(&language) {
            let english = language.is_empty() || language == "en_us";
            let texts = if english {
                Vec::new()
            } else {
                language_texts(&asset_dirs(game_dir, roaming, home), &language)
            };
            crate::log::info(
                "auto_clip",
                &format!("Minecraft language {language:?}: {} own texts", texts.len()),
            );
            self.phrases = Some(Phrases::new(&texts));
            self.language = Some(language);
        }
    }

    fn read(&mut self, tail: &mut LogTailState, now_secs: f64) -> Vec<AutoClipEvent> {
        let (Some(path), Some(phrases)) = (self.path.as_deref(), &self.phrases) else {
            return Vec::new();
        };
        let me = &mut self.me;
        let mut events = Vec::new();
        tail.for_each_new_line(path, |line| {
            if let Some(name) = account_name(line) {
                *me = Some(name);
            }
            let Some(name) = me.as_deref() else {
                return;
            };
            let found = chat_message(line).and_then(|message| phrases.event(&message, name));
            if let Some((kind, label)) = found {
                events.push(AutoClipEvent {
                    game: "Minecraft".to_owned(),
                    kind,
                    label: label.to_owned(),
                    confidence: 0.95,
                    timestamp_secs: now_secs,
                });
            }
        });
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(texts: &[(&str, &str)], line: &str) -> Option<&'static str> {
        let texts: Vec<_> = texts.iter().map(|(k, t)| ((*k).to_owned(), (*t).to_owned())).collect();
        let message = chat_message(&format!("[12:00:01] [Render thread/INFO]: [System] [CHAT] {line}"))?;
        Phrases::new(&texts).event(&message, "Steve").map(|e| e.1)
    }

    #[test]
    fn only_the_own_player_counts_in_english() {
        for (line, want) in [
            ("Steve has made the advancement [Cover Me in Diamonds]", Some("Advancement")),
            ("Steve has completed the challenge [Uneasy Alliance]", Some("Advancement")),
            ("Steve has made the advancement [Free the End]", Some("Boss Defeated")),
            ("Alex has made the advancement [Free the End]", None),
            ("Steve fell from a high place", Some("Death")),
            ("Steve was slain by Wither", Some("Death")),
            ("Steve was slain by Alex using [Free the End]", Some("Death")),
            ("Steve hit the ground too hard while trying to escape Zombie", Some("Death")),
            ("[RED] Steve died", Some("Death")),
            ("§cSteve§r drowned", Some("Death")),
            ("Alex drowned", None),
            ("Steve2 drowned", None),
            ("Alex was slain by Steve", Some("Player Kill")),
            ("Alex was slain by Steve using [Sword]", Some("Player Kill")),
            ("My old dog was slain by Steve", None),
            ("<Alex> Steve drowned", None),
            ("Alex: Steve drowned", None),
            ("Alex » Steve drowned", None),
            ("Steve joined the game", None),
        ] {
            assert_eq!(seen(&[], line), want, "{line}");
        }
        assert_eq!(chat_message("[12:00:01] [Server thread/INFO]: Steve drowned"), None);
    }

    #[test]
    fn the_games_own_texts_work_in_every_language() {
        let german = [
            ("chat.type.advancement.task", "%s hat den Fortschritt %s erzielt"),
            ("death.attack.mob", "%1$s wurde von %2$s erschlagen"),
            (DRAGON_TITLE_KEY, "Befreie das Ende"),
        ];
        assert_eq!(seen(&german, "Steve hat den Fortschritt [Diamanten!] erzielt"), Some("Advancement"));
        assert_eq!(seen(&german, "Steve hat den Fortschritt [Befreie das Ende] erzielt"), Some("Boss Defeated"));
        assert_eq!(seen(&german, "Steve wurde von Zombie erschlagen"), Some("Death"));
        assert_eq!(seen(&german, "Alex wurde von Zombie erschlagen"), None);
        assert_eq!(seen(&german, "Alex wurde von Steve erschlagen"), Some("Player Kill"));
        let chinese = [("death.attack.mob", "%1$s被%2$s杀死了"), ("death.attack.drown", "%1$s淹死了")];
        assert_eq!(seen(&chinese, "Steve被僵尸杀死了"), Some("Death"));
        assert_eq!(seen(&chinese, "Alex淹死了"), None);
        let turned = [("death.attack.mob", "%2$s hat %1$s besiegt"), ("death.attack.odd", "%1$s %2$s")];
        assert_eq!(seen(&turned, "Zombie hat Steve besiegt"), Some("Death"));
        assert_eq!(seen(&turned, "Steve hello"), None);
        assert_eq!(seen(&[("death.x", "100%% %d %1$s")], "Steve hello"), None);
    }

    #[test]
    fn it_finds_the_running_launcher_the_player_and_the_language() {
        let root = std::env::temp_dir().join(format!("rewind_mc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (roaming, home) = (root.join("r"), root.join("h"));
        let prism = roaming.join("PrismLauncher");
        let game = prism.join("instances").join("My pack").join("minecraft");
        let old = roaming.join(".minecraft").join("logs");
        for dir in [&game.join("logs"), &old, &prism.join("assets/indexes"), &prism.join("assets/objects/ab")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(old.join("latest.log"), "[Render thread/INFO]: Setting user: Alex\n").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let hash = format!("ab{}", "0".repeat(38));
        let index = format!(r#"{{"objects":{{"minecraft/lang/fr_fr.json":{{"hash":"{hash}","size":1}}}}}}"#);
        std::fs::write(prism.join("assets/indexes/17.json"), index).unwrap();
        let texts = r#"{"death.attack.drown":"%1$s s'est noyé","menu.quit":"Quitter"}"#;
        std::fs::write(prism.join("assets/objects/ab").join(&hash), texts).unwrap();
        std::fs::write(game.join("options.txt"), "fov:0.5\nlang:fr_fr\n").unwrap();
        let log = game.join("logs").join("latest.log");
        let mut content = "[main/INFO]: Loading\n[Render thread/INFO]: Setting user: Steve\n".to_owned();
        std::fs::write(&log, &content).unwrap();

        let mut minecraft = MinecraftLog::default();
        let mut tail = LogTailState::new();
        minecraft.look(&roaming, &root.join("l"), &home);
        assert_eq!((minecraft.path.as_ref(), minecraft.me.as_deref()), (Some(&log), Some("Steve")));
        assert!(minecraft.read(&mut tail, 1.0).is_empty());
        content += "[Render thread/INFO]: [System] [CHAT] Steve s'est noyé\n";
        content += "[Server thread/INFO]: Steve drowned\n[Render thread/INFO]: [CHAT] Alex s'est noyé\n";
        std::fs::write(&log, &content).unwrap();
        let events = minecraft.read(&mut tail, 2.0);
        assert_eq!(events.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), ["Death"]);

        let old_format = parse_language_file("menu.quit=Quit\ndeath.attack.lava=%1$s verbrannte\n");
        assert_eq!(old_format, [("death.attack.lava".to_owned(), "%1$s verbrannte".to_owned())]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
