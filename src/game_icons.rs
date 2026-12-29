use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use image::imageops::FilterType;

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

pub fn resolve_game_art_url(game_name: &str, api_key: &str) -> Option<String> {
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

pub fn has_public_icon_fallback(game_name: &str) -> bool {
    public_fallback_icon_source(game_name).is_some()
}

enum PublicIconSource {
    DiscordApp(&'static str),
    DirectUrl(&'static str),
}

fn public_fallback_icon_source(game_name: &str) -> Option<PublicIconSource> {
    let lower = game_name.trim().to_ascii_lowercase();
    if lower.contains("league of legends") || lower == "lol" {
        Some(PublicIconSource::DiscordApp("401518684763586560"))
    } else if lower.contains("valorant") {
        Some(PublicIconSource::DiscordApp("700136079562375258"))
    } else if lower.contains("fortnite") {
        Some(PublicIconSource::DiscordApp("432980957394370572"))
    } else if lower.contains("overwatch") {
        Some(PublicIconSource::DiscordApp("356875221078245376"))
    } else if lower.contains("counter-strike") || lower == "cs2" || lower == "csgo" {
        Some(PublicIconSource::DiscordApp("1158877933042143272"))
    } else if lower.contains("dota") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/570/library_600x900.jpg"))
    } else if lower.contains("rocket league") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/252950/library_600x900.jpg"))
    } else if lower.contains("apex") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/1172470/library_600x900.jpg"))
    } else if lower.contains("rainbow six") || lower.contains("siege") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/359550/library_600x900.jpg"))
    } else if lower.contains("call of duty") || lower.contains("warzone") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/1938090/library_600x900.jpg"))
    } else if lower == "rust" || lower.contains("rust ") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/252490/library_600x900.jpg"))
    } else if lower.contains("pubg") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/578080/library_600x900.jpg"))
    } else if lower.contains("grand theft auto") || lower.contains("gta") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/271590/library_600x900.jpg"))
    } else if lower.contains("minecraft") {
        Some(PublicIconSource::DirectUrl("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/1672970/library_600x900.jpg"))
    } else {
        None
    }
}

pub fn public_fallback_icon_url(game_name: &str) -> Option<String> {
    match public_fallback_icon_source(game_name)? {
        PublicIconSource::DiscordApp(id) => fetch_discord_app_icon_url(id),
        PublicIconSource::DirectUrl(url) => Some(url.to_owned()),
    }
}

pub fn fetch_and_cache_game_icon(game_name: &str, api_key: &str) -> Option<PathBuf> {
    if !is_fetchable_game(game_name) {
        return None;
    }
    let cache_path = cache_path_for_game(game_name);
    if cache_path.exists() {
        return Some(cache_path);
    }
    let prefer_discord = matches!(
        public_fallback_icon_source(game_name),
        Some(PublicIconSource::DiscordApp(_))
    );
    let img_url = if prefer_discord {
        public_fallback_icon_url(game_name).or_else(|| resolve_game_art_url(game_name, api_key))
    } else {
        resolve_game_art_url(game_name, api_key).or_else(|| public_fallback_icon_url(game_name))
    }?;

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
    use std::sync::{mpsc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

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
            assert!(matches!(
                public_fallback_icon_source(name),
                Some(PublicIconSource::DiscordApp("1158877933042143272"))
            ));
        }
        assert!(is_trusted_steamgriddb_url(
            "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/570/library_600x900.jpg"
        ));
        assert!(!is_trusted_steamgriddb_url("https://evil.example/icon.png"));
    }
}
