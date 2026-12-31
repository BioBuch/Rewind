use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::imageops::FilterType;

use crate::auto_clip::{read_capped_text, steam_library_roots, vdf_value};
use crate::config::AppConfig;

pub const STEAMGRIDDB_API_KEY_URL: &str = "https://www.steamgriddb.com/profile/preferences/api";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn is_fetchable_game(game_name: &str) -> bool {
    let trimmed = game_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !matches!(lower.as_str(), "desktop" | "unknown" | "general")
}

fn game_slug(game_name: &str) -> String {
    let mut slug = String::with_capacity(game_name.len());
    let mut has_non_ascii = false;
    for ch in game_name.trim().chars() {
        if !ch.is_ascii() {
            has_non_ascii = true;
        }
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() || has_non_ascii {
        let mut h: u32 = 0x811c_9dc5;
        for b in game_name.trim().to_lowercase().as_bytes() {
            h ^= u32::from(*b);
            h = h.wrapping_mul(0x0100_0193);
        }
        let base = if trimmed.is_empty() { "game" } else { trimmed };
        format!("{base}_{h:08x}")
    } else {
        trimmed.to_owned()
    }
}

fn save_png_atomic(img: &image::DynamicImage, cache_path: &Path) -> Option<PathBuf> {
    if let Some(parent) = cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = cache_path.with_extension(format!("png.tmp.{}.{seq}", std::process::id()));
    if img.save_with_format(&tmp, image::ImageFormat::Png).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    if fs::rename(&tmp, cache_path).is_err() {
        let _ = fs::remove_file(cache_path);
        if fs::rename(&tmp, cache_path).is_err() {
            let _ = fs::remove_file(&tmp);
            return None;
        }
    }
    Some(cache_path.to_path_buf())
}

pub fn cache_path_for_game(game_name: &str) -> PathBuf {
    AppConfig::app_data_dir()
        .join("game_icons")
        .join(format!("{}.png", game_slug(game_name)))
}

pub fn cover_cache_path_for_game(game_name: &str) -> PathBuf {
    AppConfig::app_data_dir()
        .join("game_covers")
        .join(format!("{}.png", game_slug(game_name)))
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.trim().as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

fn is_trusted_steamgriddb_url(url: &str) -> bool {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return false;
    }
    let rest = &trimmed["https://".len()..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == "steamgriddb.com"
        || host.ends_with(".steamgriddb.com")
        || host == "discord.com"
        || host == "cdn.discordapp.com"
        || host == "shared.fastly.steamstatic.com"
        || host == "shared.akamai.steamstatic.com"
}

fn decode_bounded_image(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

fn curl_get_bytes(url: &str, api_key: Option<&str>, timeout_secs: &str) -> Option<Vec<u8>> {
    use std::io::Write;
    use std::process::Stdio;

    if !is_trusted_steamgriddb_url(url) {
        return None;
    }
    let mut cmd = Command::new(crate::win_ffi::system_exe("curl.exe"));
    cmd.args([
        "-fsS",
        "-L",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-filesize",
        "10485760",
        "--max-time",
        timeout_secs,
    ]);
    if let Some(key) = api_key {
        if key.bytes().any(|b| b < 0x20 || b == 0x7F) {
            return None;
        }
        cmd.args(["-K", "-"]);
        cmd.stdin(Stdio::piped());
    }
    cmd.arg("--")
        .arg(url)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().ok()?;
    if let Some(key) = api_key {
        if let Some(mut stdin) = child.stdin.take() {
            let escaped = key.replace('\\', "\\\\").replace('"', "\\\"");
            let _ = writeln!(stdin, "header = \"Authorization: Bearer {escaped}\"");
        }
    }
    let out = child.wait_with_output().ok()?;
    if out.status.success() && !out.stdout.is_empty() && out.stdout.len() <= 10 * 1024 * 1024 {
        Some(out.stdout)
    } else {
        None
    }
}

fn pick_icon_url(json_bytes: &[u8]) -> Option<String> {
    let val: serde_json::Value = serde_json::from_slice(json_bytes).ok()?;
    let items = val.get("data")?.as_array()?;
    for item in items {
        let mime = item
            .get("mime")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let thumb = item.get("thumb").and_then(|v| v.as_str()).unwrap_or("");
        if mime.contains("x-icon") || mime.contains("microsoft.icon") {
            if is_trusted_steamgriddb_url(thumb) {
                return Some(thumb.to_owned());
            }
        } else if is_trusted_steamgriddb_url(url) {
            return Some(url.to_owned());
        } else if is_trusted_steamgriddb_url(thumb) {
            return Some(thumb.to_owned());
        }
    }
    None
}

fn pick_best_game_ids(search_json: &serde_json::Value, game_name: &str) -> Vec<u64> {
    let Some(items) = search_json.get("data").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let target = game_name.trim();
    let target_norm: String = target
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();

    let mut ranked: Vec<(u8, u64)> = items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_u64()?;
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            let norm: String = name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            let rank = if name.eq_ignore_ascii_case(target) {
                0
            } else if !target_norm.is_empty() && norm == target_norm {
                1
            } else {
                2
            };
            Some((rank, id))
        })
        .collect();

    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, id)| id).take(3).collect()
}

pub fn fetch_discord_app_icon_url(app_id: &str) -> Option<String> {
    let id = app_id.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let url = format!("https://discord.com/api/v9/applications/{id}/rpc");
    let bytes = curl_get_bytes(&url, None, "6")?;
    let val: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let icon = val.get("icon")?.as_str()?.trim();
    if icon.is_empty() {
        return None;
    }
    Some(format!(
        "https://cdn.discordapp.com/app-icons/{id}/{icon}.png?size=1024"
    ))
}

fn resolve_game_art_url(game_name: &str, api_key: &str) -> Option<String> {
    if !is_fetchable_game(game_name) {
        return None;
    }
    let key = api_key.trim();
    if key.is_empty() {
        return None;
    }

    let encoded = url_encode(game_name);
    let search_url = format!("https://www.steamgriddb.com/api/v2/search/autocomplete/{encoded}");
    let search_bytes = curl_get_bytes(&search_url, Some(key), "8")?;
    let search_json: serde_json::Value = serde_json::from_slice(&search_bytes).ok()?;
    let candidate_ids = pick_best_game_ids(&search_json, game_name);

    for game_id in candidate_ids {
        let png_icons_url =
            format!("https://www.steamgriddb.com/api/v2/icons/game/{game_id}?mimes=image/png&types=static");
        let img_url = curl_get_bytes(&png_icons_url, Some(key), "8")
            .and_then(|b| pick_icon_url(&b))
            .or_else(|| {
                let any_url =
                    format!("https://www.steamgriddb.com/api/v2/icons/game/{game_id}?types=static");
                curl_get_bytes(&any_url, Some(key), "8").and_then(|b| pick_icon_url(&b))
            })
            .or_else(|| {
                let grid_url =
                    format!("https://www.steamgriddb.com/api/v2/grids/game/{game_id}?dimensions=512x512,1024x1024&types=static");
                curl_get_bytes(&grid_url, Some(key), "8").and_then(|b| pick_icon_url(&b))
            });
        if img_url.is_some() {
            return img_url;
        }
    }
    None
}

const DISCORD_ICONS_EXACT: [(&str, &str); 23] = [
    ("lol", "401518684763586560"),
    ("cs2", "1158877933042143272"),
    ("csgo", "1158877933042143272"),
    ("gtav", "1402418714716143646"),
    ("gtavlegacy", "1402418714716143646"),
    ("grandtheftautov", "1402418714716143646"),
    ("grandtheftautovlegacy", "1402418714716143646"),
    ("gtavenhanced", "1421192030440263791"),
    ("grandtheftautovenhanced", "1421192030440263791"),
    ("apex", "542075586886107149"),
    ("siege", "356876590342340608"),
    ("rust", "1402418594532298837"),
    ("cod", "1539812812854132867"),
    ("tft", "1549082450502623313"),
    ("bg3", "1137125502985961543"),
    ("osu", "1402418239342120960"),
    ("repo", "1344368447928401961"),
    ("peak", "1384276457596911676"),
    ("smite2", "1334654007884517509"),
    ("subnautica", "1402418337052622949"),
    ("hollowknight", "363431029484027904"),
    ("theforest", "363409179668512788"),
    ("dayz", "385538724592746496"),
];

const DISCORD_ICONS_CONTAINED: [(&str, &str); 71] = [
    ("teamfighttactics", "1549082450502623313"),
    ("leagueoflegends", "401518684763586560"),
    ("valorant", "700136079562375258"),
    ("fortnite", "432980957394370572"),
    ("overwatch", "356875221078245376"),
    ("counterstrike", "1158877933042143272"),
    ("dota", "356875988589740042"),
    ("rocketleague", "356877880938070016"),
    ("apexlegends", "542075586886107149"),
    ("r5apex", "542075586886107149"),
    ("rainbowsix", "356876590342340608"),
    ("callofduty", "1539812812854132867"),
    ("warzone", "1539812812854132867"),
    ("pubg", "1402418717781921935"),
    ("playerunknownsbattlegrounds", "1402418717781921935"),
    ("minecraftdungeons", "1124352351269048370"),
    ("minecraftlegends", "1124356402102685828"),
    ("minecraft", "1402418491272986635"),
    ("roblox", "363445589247131668"),
    ("worldofwarcraft", "356875762940379136"),
    ("hearthstone", "356875890958925834"),
    ("starcraftii", "358425800766128128"),
    ("marvelrivals", "1314395942253756416"),
    ("deadlock", "1276737795012165766"),
    ("helldivers2", "1205090671527071784"),
    ("escapefromtarkov", "406637848297472017"),
    ("genshinimpact", "762434991303950386"),
    ("teamfortress2", "356888577310851072"),
    ("deadbydaylight", "357607133254254632"),
    ("warframe", "1402418586244612216"),
    ("phasmophobia", "1402418103702524046"),
    ("terraria", "1402418344912752671"),
    ("geometrydash", "356942674672091136"),
    ("eldenring", "1402418436809953330"),
    ("cyberpunk2077", "787443973538971748"),
    ("baldursgate3", "1137125502985961543"),
    ("palworld", "1197827812623650866"),
    ("seaofthieves", "1505323737749127248"),
    ("destiny2", "372438022647578634"),
    ("lethalcompany", "1167674267748540516"),
    ("brawlhalla", "356944273133928458"),
    ("fallguys", "742897755160313986"),
    ("thefinals", "1182713227491147776"),
    ("wutheringwaves", "1247227126416146462"),
    ("zenlesszonezero", "1257819671114289184"),
    ("diabloiv", "1113966530531704943"),
    ("battlefield6", "1425690433018925056"),
    ("battlefield2042", "1162076274622222346"),
    ("haloinfinite", "1402416946796036258"),
    ("arcraiders", "1432419613165228174"),
    ("pathofexile2", "1328876348361412619"),
    ("pathofexile", "356888453796986880"),
    ("monsterhunterwilds", "1344912009807794256"),
    ("garrysmod", "356879032584896512"),
    ("left4dead2", "356954277803065354"),
    ("stardewvalley", "359509387670192128"),
    ("silksong", "1413176957381771337"),
    ("easportsfc26", "1421154726023532544"),
    ("easportsfc25", "1334672060328443984"),
    ("blackmythwukong", "1272842103910699040"),
    ("forzahorizon5", "905961880789590076"),
    ("amongus", "1402418440685486130"),
    ("valheim", "1124358970618953818"),
    ("trackmania", "1129504266848051290"),
    ("lostark", "940810636273795162"),
    ("deltaforce", "1314682894106497096"),
    ("reddeadredemption2", "1402418648332898466"),
    ("warthunder", "357607478105604096"),
    ("sonsoftheforest", "1080279445153263686"),
    ("readyornot", "1174041358995042375"),
    ("satisfactory", "1402416959819350078"),
];

fn compact_name(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn discord_app_for_game(game_name: &str) -> Option<&'static str> {
    let name = compact_name(game_name);
    DISCORD_ICONS_EXACT
        .iter()
        .find(|(key, _)| name == *key)
        .or_else(|| DISCORD_ICONS_CONTAINED.iter().find(|(key, _)| name.contains(key)))
        .map(|(_, app_id)| *app_id)
}

struct SteamApp {
    id: u32,
    name: String,
    folder: String,
}

const MAX_STEAM_MANIFESTS: usize = 4096;
const MAX_STEAM_MANIFEST_BYTES: u64 = 256 * 1024;
const STEAM_RESCAN_AFTER: Duration = Duration::from_secs(600);

fn parse_steam_manifest(text: &str) -> Option<SteamApp> {
    let first = |key: &str| text.lines().find_map(|line| vdf_value(line, key));
    Some(SteamApp {
        id: first("appid")?.parse().ok().filter(|id| *id != 0)?,
        name: compact_name(&first("name")?),
        folder: compact_name(&first("installdir").unwrap_or_default()),
    })
}

fn steam_apps_in(roots: &[PathBuf]) -> Vec<SteamApp> {
    roots
        .iter()
        .filter_map(|root| fs::read_dir(root.join("steamapps")).ok())
        .flat_map(|dir| dir.flatten())
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("appmanifest_") && name.ends_with(".acf")
        })
        .take(MAX_STEAM_MANIFESTS)
        .filter_map(|entry| read_capped_text(&entry.path(), MAX_STEAM_MANIFEST_BYTES))
        .filter_map(|text| parse_steam_manifest(&text))
        .collect()
}

fn steam_app_named(apps: &[SteamApp], game_name: &str) -> Option<u32> {
    let wanted = compact_name(game_name);
    if wanted.is_empty() {
        return None;
    }
    apps.iter()
        .find(|app| app.name == wanted)
        .or_else(|| apps.iter().find(|app| app.folder == wanted))
        .map(|app| app.id)
}

fn steam_art_url(app_id: u32) -> String {
    format!("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{app_id}/library_600x900.jpg")
}

static STEAM_APPS: Mutex<Option<(Instant, Vec<SteamApp>)>> = Mutex::new(None);

fn steam_scan_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|at| now.saturating_duration_since(at) > STEAM_RESCAN_AFTER)
}

fn claim_steam_scan(last: Option<Instant>, now: Instant, scanning: &AtomicBool) -> bool {
    steam_scan_due(last, now) && !scanning.swap(true, Ordering::AcqRel)
}

fn scan_steam_apps() {
    let apps = steam_apps_in(&steam_library_roots());
    *STEAM_APPS.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), apps));
}

fn installed_steam_app(game_name: &str) -> Option<u32> {
    let last = STEAM_APPS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(at, _)| *at);
    if steam_scan_due(last, Instant::now()) {
        scan_steam_apps();
    }
    let apps = STEAM_APPS.lock().unwrap_or_else(|e| e.into_inner());
    steam_app_named(&apps.as_ref()?.1, game_name)
}

pub fn has_public_icon_fallback(game_name: &str) -> bool {
    static SCANNING: AtomicBool = AtomicBool::new(false);
    if discord_app_for_game(game_name).is_some() {
        return true;
    }
    let Ok(apps) = STEAM_APPS.try_lock() else {
        return false;
    };
    if claim_steam_scan(apps.as_ref().map(|(at, _)| *at), Instant::now(), &SCANNING) {
        std::thread::spawn(|| {
            scan_steam_apps();
            SCANNING.store(false, Ordering::Release);
        });
    }
    apps.as_ref().is_some_and(|(_, apps)| steam_app_named(apps, game_name).is_some())
}

pub fn game_icon_url(game_name: &str, api_key: &str) -> Option<String> {
    if !is_fetchable_game(game_name) {
        return None;
    }
    discord_app_for_game(game_name)
        .and_then(fetch_discord_app_icon_url)
        .or_else(|| resolve_game_art_url(game_name, api_key))
        .or_else(|| {
            let url = steam_art_url(installed_steam_app(game_name)?);
            curl_get_bytes(&url, None, "8").map(|_| url)
        })
}

pub fn fetch_and_cache_game_icon(game_name: &str, api_key: &str) -> Option<PathBuf> {
    if !is_fetchable_game(game_name) {
        return None;
    }
    let cache_path = cache_path_for_game(game_name);
    if cache_path.exists() {
        return Some(cache_path);
    }
    let img_url = game_icon_url(game_name, api_key)?;

    let img_bytes = curl_get_bytes(&img_url, None, "10")?;
    let dyn_img = decode_bounded_image(&img_bytes)?;
    let rgba = dyn_img.to_rgba8();
    let (rw, rh) = rgba.dimensions();
    let side = rw.min(rh);
    let cropped = if rw != rh && side > 0 {
        image::imageops::crop_imm(&rgba, (rw - side) / 2, (rh - side) / 2, side, side).to_image()
    } else {
        rgba
    };
    let resized = image::imageops::resize(&cropped, 64, 64, FilterType::CatmullRom);

    save_png_atomic(&image::DynamicImage::ImageRgba8(resized), &cache_path)
}

pub fn fetch_and_cache_game_cover(game_name: &str, api_key: &str) -> Option<PathBuf> {
    if !is_fetchable_game(game_name) {
        return None;
    }
    let cache_path = cover_cache_path_for_game(game_name);
    if cache_path.exists() {
        return Some(cache_path);
    }
    let key = api_key.trim();
    if key.is_empty() {
        return None;
    }

    let encoded = url_encode(game_name);
    let search_url = format!("https://www.steamgriddb.com/api/v2/search/autocomplete/{encoded}");
    let search_bytes = curl_get_bytes(&search_url, Some(key), "8")?;
    let search_json: serde_json::Value = serde_json::from_slice(&search_bytes).ok()?;
    let candidate_ids = pick_best_game_ids(&search_json, game_name);

    let mut img_url = None;
    for game_id in candidate_ids {
        let wide_grid_url = format!(
            "https://www.steamgriddb.com/api/v2/grids/game/{game_id}?dimensions=920x430,460x215&types=static"
        );
        img_url = curl_get_bytes(&wide_grid_url, Some(key), "8")
            .and_then(|b| pick_icon_url(&b))
            .or_else(|| {
                let hero_url = format!(
                    "https://www.steamgriddb.com/api/v2/heroes/game/{game_id}?types=static"
                );
                curl_get_bytes(&hero_url, Some(key), "8").and_then(|b| pick_icon_url(&b))
            })
            .or_else(|| {
                let any_grid_url = format!(
                    "https://www.steamgriddb.com/api/v2/grids/game/{game_id}?types=static"
                );
                curl_get_bytes(&any_grid_url, Some(key), "8").and_then(|b| pick_icon_url(&b))
            });
        if img_url.is_some() {
            break;
        }
    }
    let img_url = img_url?;

    let img_bytes = curl_get_bytes(&img_url, None, "10")?;
    let mut dyn_img = decode_bounded_image(&img_bytes)?;
    if dyn_img.width() > 960 || dyn_img.height() > 540 {
        dyn_img = dyn_img.resize(960, 540, FilterType::CatmullRom);
    }
    save_png_atomic(&dyn_img, &cache_path)
}

fn exe_path_for_hwnd(hwnd: isize) -> Option<PathBuf> {
    use windows::Win32::Foundation::{CloseHandle, HWND};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    unsafe {
        let mut pid = 0_u32;
        GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return None;
        };
        let mut buf = vec![0_u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc_h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(proc_h);
        if !ok || len == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

fn is_anti_cheat_or_helper_exe(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    const SKIP: &[&str] = &[
        "easyanticheat",
        "eac_",
        "_eac",
        "eac_launcher",
        "start_protected_game",
        "anticheat",
        "anti_cheat",
        "battleye",
        "beclient",
        "beservice",
        "vanguard",
        "vgtray",
        "gameguard",
        "nprotect",
        "xhunter",
        "wellbia",
        "ricochet",
        "punkbuster",
        "pbcl",
        "pbsvc",
        "crashreport",
        "crashhandler",
        "unins",
        "setup",
        "redist",
        "vc_redist",
        "dxsetup",
        "bootstrapper",
    ];
    SKIP.iter().any(|k| stem.contains(k)) || stem == "eac"
}

fn scan_dir_for_game_exe(dir: &Path, depth: u8, best: &mut Option<(u64, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if depth > 0 {
                let name = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if !name.contains("easyanticheat") && !name.contains("battleye") {
                    scan_dir_for_game_exe(&p, depth - 1, best);
                }
            }
            continue;
        }
        if p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            && !is_anti_cheat_or_helper_exe(&p)
        {
            let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if best.as_ref().is_none_or(|(b, _)| sz > *b) {
                *best = Some((sz, p));
            }
        }
    }
}

fn pick_real_game_exe(exe: &Path) -> Option<PathBuf> {
    if !is_anti_cheat_or_helper_exe(exe) {
        return Some(exe.to_path_buf());
    }
    let mut best: Option<(u64, PathBuf)> = None;
    let mut dirs = Vec::new();
    if let Some(p) = exe.parent() {
        dirs.push(p.to_path_buf());
        if let Some(gp) = p.parent() {
            dirs.push(gp.to_path_buf());
        }
    }
    for dir in dirs {
        scan_dir_for_game_exe(&dir, 3, &mut best);
    }
    best.map(|(_, p)| p)
}

fn find_sibling_anticheat_exe(exe: &Path) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    let mut cur = exe.parent();
    for _ in 0..4 {
        let Some(d) = cur else { break };
        dirs.push(d.to_path_buf());
        cur = d.parent();
    }
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                && is_anti_cheat_or_helper_exe(&p)
            {
                return Some(p);
            }
        }
    }
    None
}

fn extract_exe_icon_64(exe: &Path) -> Option<image::RgbaImage> {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, SelectObject, BITMAP,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::Shell::{ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    let wide = crate::win_ffi::to_wide_null(&exe.to_string_lossy());
    unsafe {
        let mut hicon = HICON::default();
        let count = ExtractIconExW(
            windows::core::PCWSTR(wide.as_ptr()),
            0,
            Some(&mut hicon),
            None,
            1,
        );
        if count == 0 || hicon.is_invalid() {
            let mut sfi = SHFILEINFOW::default();
            let res = SHGetFileInfoW(
                windows::core::PCWSTR(wide.as_ptr()),
                Default::default(),
                Some(&mut sfi),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            );
            if res == 0 || sfi.hIcon.is_invalid() {
                return None;
            }
            hicon = sfi.hIcon;
        }

        let mut ii = ICONINFO::default();
        if GetIconInfo(hicon, &mut ii).is_err() {
            let _ = DestroyIcon(hicon);
            return None;
        }
        let bmp_h = if !ii.hbmColor.is_invalid() {
            ii.hbmColor
        } else {
            ii.hbmMask
        };
        let mut bmp = BITMAP::default();
        let got_obj = GetObjectW(
            bmp_h,
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut _ as *mut core::ffi::c_void),
        );
        if got_obj == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 || bmp.bmWidth > 512 || bmp.bmHeight > 512 {
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(ii.hbmColor);
            }
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask);
            }
            let _ = DestroyIcon(hicon);
            return None;
        }
        let w = bmp.bmWidth as u32;
        let h = bmp.bmHeight as u32;
        let hdc = CreateCompatibleDC(None);
        let old = SelectObject(hdc, bmp_h);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0_u8; (w * h * 4) as usize];
        let lines = GetDIBits(
            hdc,
            bmp_h,
            0,
            h,
            Some(bgra.as_mut_ptr() as *mut core::ffi::c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        SelectObject(hdc, old);
        let _ = DeleteDC(hdc);
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor);
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask);
        }
        let _ = DestroyIcon(hicon);
        if lines == 0 {
            return None;
        }
        let has_alpha = bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            if !has_alpha {
                px[3] = 255;
            }
        }
        let img = image::RgbaImage::from_raw(w, h, bgra)?;
        Some(if w == 64 && h == 64 {
            img
        } else {
            image::imageops::resize(&img, 64, 64, FilterType::Lanczos3)
        })
    }
}

pub fn queue_local_game_icon(game_name: &str, hwnd: isize) {
    if hwnd == 0 || !is_fetchable_game(game_name) {
        return;
    }
    use std::collections::HashMap;
    use std::sync::{mpsc, OnceLock};

    static SEEN: OnceLock<Mutex<HashMap<(String, isize), Instant>>> = OnceLock::new();
    {
        let mut seen = SEEN
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let key = (game_name.to_owned(), hwnd);
        if seen
            .get(&key)
            .is_some_and(|t| t.elapsed() < Duration::from_secs(300))
        {
            return;
        }
        seen.retain(|_, t| t.elapsed() < Duration::from_secs(300));
        seen.insert(key, Instant::now());
    }

    static TX: OnceLock<Mutex<mpsc::Sender<(String, isize)>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, isize)>();
        std::thread::spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Threading::SetThreadPriority(
                    windows::Win32::System::Threading::GetCurrentThread(),
                    windows::Win32::System::Threading::THREAD_PRIORITY_LOWEST,
                );
            }
            while let Ok((name, h)) = rx.recv() {
                let out = cache_path_for_game(&name);
                let Some(exe) = exe_path_for_hwnd(h) else {
                    continue;
                };
                if out.exists() {
                    let ac_exe = if is_anti_cheat_or_helper_exe(&exe) {
                        Some(exe.clone())
                    } else {
                        find_sibling_anticheat_exe(&exe)
                    };
                    if let Some(ac) = ac_exe {
                        if let Some(ac_icon) = extract_exe_icon_64(&ac) {
                            let cached = image::open(&out).ok().map(|i| i.to_rgba8());
                            if cached.as_ref() == Some(&ac_icon) {
                                let _ = fs::remove_file(&out);
                            } else {
                                continue;
                            }
                        } else {
                            continue;
                        }
                    } else {
                        continue;
                    }
                }
                let Some(target_exe) = pick_real_game_exe(&exe) else {
                    continue;
                };
                if let Some(icon) = extract_exe_icon_64(&target_exe) {
                    let _ = save_png_atomic(&image::DynamicImage::ImageRgba8(icon), &out);
                }
            }
        });
        Mutex::new(tx)
    });
    if let Ok(sender) = tx.lock() {
        let _ = sender.send((game_name.to_owned(), hwnd));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_steam_games_are_looked_up_again_after_ten_minutes_one_scan_at_a_time() {
        let scanning = AtomicBool::new(false);
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        assert!(claim_steam_scan(None, start, &scanning));
        assert!(!claim_steam_scan(None, start, &scanning), "two scans at once");
        scanning.store(false, Ordering::Release);
        assert!(!claim_steam_scan(Some(start), at(600), &scanning));
        assert!(!scanning.load(Ordering::Acquire));
        assert!(claim_steam_scan(Some(start), at(601), &scanning), "the list was never refreshed");
        scanning.store(false, Ordering::Release);
        assert!(!claim_steam_scan(Some(at(601)), at(602), &scanning));
    }

    #[test]
    fn anticheat_detection_catches_eac_without_false_positives() {
        assert!(is_anti_cheat_or_helper_exe(Path::new(
            r"C:\Games\Fortnite\start_protected_game.exe"
        )));
        assert!(is_anti_cheat_or_helper_exe(Path::new(
            r"C:\Games\Apex\EasyAntiCheat_EOS.exe"
        )));
        assert!(is_anti_cheat_or_helper_exe(Path::new(
            r"C:\Games\Rust\eac_launcher.exe"
        )));
        assert!(!is_anti_cheat_or_helper_exe(Path::new(
            r"C:\Games\BeachBuggy\BeachBuggy.exe"
        )));
        assert!(!is_anti_cheat_or_helper_exe(Path::new(
            r"C:\Games\Fortnite\FortniteClient-Win64-Shipping.exe"
        )));
    }

    #[test]
    fn pick_real_game_exe_finds_ue_binaries_win64_three_levels_deep() {
        let root = std::env::temp_dir().join(format!(
            "rewind_eac_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let win64 = root.join("GameProj").join("Binaries").join("Win64");
        fs::create_dir_all(&win64).unwrap();
        let eac = root.join("start_protected_game.exe");
        let real = win64.join("GameProj-Win64-Shipping.exe");
        fs::write(&eac, b"eac").unwrap();
        fs::write(&real, vec![0_u8; 256]).unwrap();

        assert_eq!(pick_real_game_exe(&eac).as_deref(), Some(real.as_path()));
        assert_eq!(find_sibling_anticheat_exe(&real).as_deref(), Some(eac.as_path()));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cs2_uses_official_discord_icon_and_steamstatic_urls_are_trusted() {
        for name in ["Counter-Strike 2", "CS2", "cs2", "csgo"] {
            assert_eq!(discord_app_for_game(name), Some("1158877933042143272"));
        }
        assert!(is_trusted_steamgriddb_url(
            "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/570/library_600x900.jpg"
        ));
        assert!(!is_trusted_steamgriddb_url("https://evil.example/icon.png"));
    }

    #[test]
    fn popular_games_have_an_icon_without_a_key() {
        for (name, app_id) in [
            ("Roblox", "363445589247131668"),
            ("Minecraft 1.21.4 - Multiplayer", "1402418491272986635"),
            ("Minecraft Dungeons", "1124352351269048370"),
            ("HELLDIVERS\u{2122} 2", "1205090671527071784"),
            ("Baldur's Gate 3 (1920x1080) - (Vulkan)", "1137125502985961543"),
            ("eldenring", "1402418436809953330"),
            ("R.E.P.O.", "1344368447928401961"),
            ("osu!", "1402418239342120960"),
            ("Path of Exile 2", "1328876348361412619"),
            ("Path of Exile", "356888453796986880"),
            ("Sons Of The Forest", "1080279445153263686"),
            ("GTA V", "1402418714716143646"),
            ("Rust", "1402418594532298837"),
        ] {
            assert_eq!(discord_app_for_game(name), Some(app_id), "{name}");
        }
        for name in ["Trusty Tales", "Peaky Blinders", "Grand Theft Auto: Vice City", "FiveM", "", "!!!"] {
            assert_eq!(discord_app_for_game(name), None, "{name}");
        }
        for (_, app_id) in DISCORD_ICONS_EXACT.iter().chain(&DISCORD_ICONS_CONTAINED) {
            assert!(app_id.len() >= 17 && app_id.bytes().all(|b| b.is_ascii_digit()));
        }
        assert_eq!(game_icon_url("Desktop", ""), None);
    }

    #[test]
    fn installed_steam_games_resolve_from_their_manifests() {
        assert_eq!(vdf_value(r#"  "path"  "D:\\Steam \"X\"" "#, "path").as_deref(), Some(r#"D:\Steam "X""#));
        for broken in ["", "\"path\"", r#""path" "cut"#, r#""path" "cut\"#, r#""paths" "x""#, "\"path\" {"] {
            assert_eq!(vdf_value(broken, "path"), None, "{broken}");
        }

        let root = std::env::temp_dir().join(format!("rewind_steam_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let steamapps = root.join("steamapps");
        fs::create_dir_all(&steamapps).unwrap();
        let manifest = |id: &str, name: &str, folder: &str| {
            format!("\"AppState\"\r\n{{\r\n\t\"appid\"\t\t\"{id}\"\r\n\t\"name\"\t\t\"{name}\"\r\n\t\"installdir\"\t\t\"{folder}\"\r\n\t\"UserConfig\"\r\n\t{{\r\n\t\t\"name\"\t\t\"other\"\r\n\t}}\r\n}}\r\n")
        };
        let padded = format!("{}{}", "\n".repeat(MAX_STEAM_MANIFEST_BYTES as usize), manifest("9", "Too Big", "Big"));
        for (file, text) in [
            ("appmanifest_1.acf", manifest("620", "Portal\u{2122} 2", "Portal Two")),
            ("appmanifest_2.acf", manifest("../7", "Bad Number", "Bad")),
            ("appmanifest_3.acf", padded),
            ("appmanifest_4.acf", manifest("0", "Zero", "Zero")),
            ("appmanifest_5.txt", manifest("8", "Not A Manifest", "Nope")),
        ] {
            fs::write(steamapps.join(file), text).unwrap();
        }
        fs::write(steamapps.join("appmanifest_6.acf"), [0xFF, 0xFE, 0x00]).unwrap();

        let apps = steam_apps_in(&[root.clone(), root.join("missing")]);
        let _ = fs::remove_dir_all(&root);
        assert_eq!(apps.len(), 1);
        assert_eq!(steam_app_named(&apps, "portal 2"), Some(620));
        assert_eq!(steam_app_named(&apps, "PortalTwo"), Some(620));
        for name in ["Portal", "other", "Too Big", "Not A Manifest", "!!!"] {
            assert_eq!(steam_app_named(&apps, name), None, "{name}");
        }
        assert!(is_trusted_steamgriddb_url(&steam_art_url(620)));
    }
}
