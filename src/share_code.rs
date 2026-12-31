use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{
    clamp_secondary_length, AccentColor, AppConfig, ClipLength, ColorAdjust, ContainerFormat,
    EncoderPreference, KeystrokeConfig, OverlayConfig, RateControl, Resolution,
    SharpenLevel, UiTheme, VideoCodec,
};
use crate::win_ffi::parse_hotkey_combo;

const CODE_PREFIX: &str = "RWD1:";
const MAX_CODE_CHARS: usize = 16 * 1024;
const MAX_JSON_BYTES: usize = 64 * 1024;
pub const MAX_WALLPAPER_BYTES: u64 = 25 * 1024 * 1024;
const MAX_BUNDLE_BYTES: u64 = MAX_WALLPAPER_BYTES + MAX_JSON_BYTES as u64 + 1024;
const SETTINGS_ENTRY: &str = "theme.json";
const WALLPAPER_STEM: &str = "wallpaper";
const IMAGE_TYPES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
const VIDEO_TYPES: [&str; 2] = ["mp4", "webm"];

const NOTHING_SELECTED: &str = "Nothing to share: turn on a category first";
const BAD_CODE: &str = "This share code is damaged or incomplete";
const BAD_BUNDLE: &str = "This theme file is damaged or not a Rewind theme";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareFlags {
    pub theme_colors: bool,
    pub background: bool,
    pub overlay_keystrokes: bool,
    pub video_clipping: bool,
    pub hotkeys: bool,
}

impl Default for ShareFlags {
    fn default() -> Self {
        Self {
            theme_colors: true,
            background: true,
            overlay_keystrokes: false,
            video_clipping: false,
            hotkeys: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ThemeShare {
    #[serde(rename = "t", alias = "ui_theme")]
    ui_theme: UiTheme,
    #[serde(rename = "a", alias = "accent_color")]
    accent_color: AccentColor,
    #[serde(rename = "c", alias = "custom_accent_rgb", default, skip_serializing_if = "Option::is_none")]
    custom_accent_rgb: Option<[u8; 3]>,
    #[serde(rename = "m", alias = "medal_accent_rgb", default, skip_serializing_if = "Option::is_none")]
    medal_accent_rgb: Option<[u8; 3]>,
    #[serde(rename = "b", alias = "background_blur")]
    background_blur: u32,
    #[serde(rename = "r", alias = "background_brightness")]
    background_brightness: u32,
    #[serde(rename = "p", alias = "auto_adjust_palette")]
    auto_adjust_palette: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct OverlayShare {
    #[serde(rename = "o", alias = "overlay")]
    overlay: OverlayConfig,
    #[serde(rename = "k", alias = "keystrokes")]
    keystrokes: KeystrokeConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct VideoShare {
    #[serde(rename = "r", alias = "resolution")]
    resolution: Resolution,
    #[serde(rename = "f", alias = "fps")]
    fps: u32,
    #[serde(rename = "c", alias = "codec")]
    codec: VideoCodec,
    #[serde(rename = "e", alias = "encoder_preference")]
    encoder_preference: EncoderPreference,
    #[serde(rename = "rc", alias = "rate_control")]
    rate_control: RateControl,
    #[serde(rename = "q", alias = "cqp_qp")]
    cqp_qp: u32,
    #[serde(rename = "br", alias = "bitrate_mbps")]
    bitrate_mbps: u32,
    #[serde(rename = "ct", alias = "container")]
    container: ContainerFormat,
    #[serde(rename = "l", alias = "clip_length")]
    clip_length: ClipLength,
    #[serde(rename = "pb", alias = "clip_post_buffer_secs")]
    clip_post_buffer_secs: u32,
    #[serde(rename = "ov", alias = "allow_overlapping_clips")]
    allow_overlapping_clips: bool,
    #[serde(rename = "st", alias = "stretch_to_16_9")]
    stretch_to_16_9: bool,
    #[serde(rename = "co", alias = "colors")]
    colors: ColorAdjust,
    #[serde(rename = "sh", alias = "capture_sharpen")]
    capture_sharpen: SharpenLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct HotkeyShare {
    #[serde(rename = "s", alias = "save_clip", default, skip_serializing_if = "Option::is_none")]
    save_clip: Option<String>,
    #[serde(rename = "s2", alias = "save_clip_secondary", default, skip_serializing_if = "Option::is_none")]
    save_clip_secondary: Option<String>,
    #[serde(rename = "l2", alias = "replay_length_secondary_secs")]
    replay_length_secondary_secs: u32,
    #[serde(rename = "r", alias = "toggle_recording", default, skip_serializing_if = "Option::is_none")]
    toggle_recording: Option<String>,
    #[serde(rename = "p", alias = "toggle_replay", default, skip_serializing_if = "Option::is_none")]
    toggle_replay: Option<String>,
    #[serde(rename = "m", alias = "toggle_mic", default, skip_serializing_if = "Option::is_none")]
    toggle_mic: Option<String>,
    #[serde(rename = "pt", alias = "push_to_talk", default, skip_serializing_if = "Option::is_none")]
    push_to_talk: Option<String>,
    #[serde(rename = "sn", alias = "snip", default, skip_serializing_if = "Option::is_none")]
    snip: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharePayload {
    #[serde(rename = "t", alias = "theme", default, skip_serializing_if = "Option::is_none")]
    theme: Option<ThemeShare>,
    #[serde(rename = "o", alias = "overlay", default, skip_serializing_if = "Option::is_none")]
    overlay: Option<OverlayShare>,
    #[serde(rename = "v", alias = "video", default, skip_serializing_if = "Option::is_none")]
    video: Option<VideoShare>,
    #[serde(rename = "h", alias = "hotkeys", default, skip_serializing_if = "Option::is_none")]
    hotkeys: Option<HotkeyShare>,
    #[serde(rename = "u", alias = "background_url", default, skip_serializing_if = "Option::is_none")]
    pub background_url: Option<String>,
    #[serde(skip)]
    pub wallpaper: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallpaperInfo {
    pub file_name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareLine {
    pub label: &'static str,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharePreview {
    pub included: ShareFlags,
    pub lines: Vec<ShareLine>,
    pub background_url: Option<String>,
    pub wallpaper: Option<WallpaperInfo>,
}

fn clean_hotkey(combo: &str) -> Option<String> {
    let combo = combo.trim();
    if combo.is_empty() || combo.eq_ignore_ascii_case("none") {
        return Some("None".to_owned());
    }
    (combo.len() <= 40 && parse_hotkey_combo(combo).is_some()).then(|| combo.to_owned())
}

pub fn is_public_https_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    let mut labels = host.rsplit('.');
    let top = labels.next().unwrap_or("");
    url.len() <= 2048
        && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        && labels.next().is_some()
        && host.split('.').all(|label| {
            !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && top.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
        && !matches!(top, "local" | "localhost" | "internal" | "lan" | "home" | "test")
        && !host.ends_with(".home.arpa")
}

impl SharePayload {
    fn from_config(cfg: &AppConfig, flags: ShareFlags) -> Self {
        let url = cfg.background_image_path.trim();
        Self {
            theme: flags.theme_colors.then_some(ThemeShare {
                ui_theme: cfg.ui_theme,
                accent_color: cfg.accent_color,
                custom_accent_rgb: cfg.custom_accent_rgb,
                medal_accent_rgb: cfg.medal_accent_rgb,
                background_blur: cfg.background_blur,
                background_brightness: cfg.background_brightness,
                auto_adjust_palette: cfg.auto_adjust_palette,
            }),
            overlay: flags.overlay_keystrokes.then(|| OverlayShare {
                overlay: cfg.overlay.clone(),
                keystrokes: cfg.keystrokes,
            }),
            video: flags.video_clipping.then(|| VideoShare {
                resolution: cfg.resolution,
                fps: cfg.effective_fps(),
                codec: cfg.codec,
                encoder_preference: cfg.encoder_preference,
                rate_control: cfg.rate_control,
                cqp_qp: cfg.cqp_qp,
                bitrate_mbps: cfg.bitrate_mbps,
                container: cfg.container,
                clip_length: cfg.clip_length,
                clip_post_buffer_secs: cfg.clip_post_buffer_secs,
                allow_overlapping_clips: cfg.allow_overlapping_clips,
                stretch_to_16_9: cfg.stretch_to_16_9,
                colors: cfg.colors,
                capture_sharpen: cfg.capture_sharpen,
            }),
            hotkeys: flags.hotkeys.then(|| HotkeyShare {
                save_clip: Some(cfg.hotkey_save_clip.clone()),
                save_clip_secondary: Some(cfg.hotkey_save_clip_secondary.clone()),
                replay_length_secondary_secs: cfg.replay_length_secondary_secs,
                toggle_recording: Some(cfg.hotkey_toggle_recording.clone()),
                toggle_replay: Some(cfg.hotkey_toggle_replay.clone()),
                toggle_mic: Some(cfg.hotkey_toggle_mic.clone()),
                push_to_talk: Some(cfg.hotkey_push_to_talk.clone()),
                snip: Some(cfg.snip_hotkey.clone()),
            }),
            background_url: flags.background.then(|| url.to_owned()),
            wallpaper: None,
        }
        .cleaned()
    }

    fn cleaned(mut self) -> Self {
        self.background_url = self.background_url.filter(|url| is_public_https_url(url));
        if let Some(t) = &mut self.theme {
            t.background_blur = t.background_blur.min(40);
            t.background_brightness = t.background_brightness.min(100);
        }
        if let Some(o) = &mut self.overlay {
            o.overlay = o.overlay.clone().normalized();
            o.keystrokes.scale = o.keystrokes.scale.clamp(50, 200);
            o.keystrokes.margin = o.keystrokes.margin.min(200);
            o.keystrokes.opacity = o.keystrokes.opacity.min(100);
        }
        if let Some(v) = &mut self.video {
            let mut limits = AppConfig::default();
            limits.set_effective_fps(v.fps);
            v.fps = limits.effective_fps();
            v.cqp_qp = v.cqp_qp.clamp(10, 32);
            v.bitrate_mbps = v.bitrate_mbps.clamp(5, 150);
            if !matches!(v.clip_post_buffer_secs, 5 | 10 | 15) {
                v.clip_post_buffer_secs = 0;
            }
            v.colors = v.colors.clamped();
        }
        if let Some(h) = &mut self.hotkeys {
            h.replay_length_secondary_secs = clamp_secondary_length(h.replay_length_secondary_secs);
            for combo in [
                &mut h.save_clip,
                &mut h.save_clip_secondary,
                &mut h.toggle_recording,
                &mut h.toggle_replay,
                &mut h.toggle_mic,
                &mut h.push_to_talk,
                &mut h.snip,
            ] {
                *combo = combo.take().and_then(|c| clean_hotkey(&c));
            }
        }
        self
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn from_json(json: &[u8]) -> Option<Self> {
        Some(serde_json::from_slice::<Self>(json).ok()?.cleaned())
    }
}

pub fn encode_share_code(cfg: &AppConfig, flags: ShareFlags) -> Result<String, String> {
    let payload = SharePayload::from_config(cfg, flags);
    if payload.is_empty() {
        return Err(if flags.background && local_wallpaper(cfg).is_some() {
            "A wallpaper from this PC does not fit in a code: export a theme file instead".to_owned()
        } else {
            NOTHING_SELECTED.to_owned()
        });
    }
    let json = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let mut packed = crc32(&json).to_le_bytes().to_vec();
    packed.extend(compress(&json)?);
    Ok(format!("{CODE_PREFIX}{}", base64url_encode(&packed)))
}

pub fn decode_share_code(code: &str) -> Result<SharePayload, String> {
    if code.len() > MAX_CODE_CHARS {
        return Err("This share code is too long".to_owned());
    }
    let compact: String = code.split_whitespace().collect();
    let body = compact
        .strip_prefix(CODE_PREFIX)
        .ok_or("This is not a Rewind share code (it starts with RWD1:)")?;
    let payload = base64url_decode(body)
        .and_then(|packed| {
            let (sum, compressed) = packed.split_first_chunk::<4>()?;
            let json = decompress(compressed)?;
            (crc32(&json) == u32::from_le_bytes(*sum)).then_some(json)
        })
        .and_then(|json| SharePayload::from_json(&json))
        .ok_or(BAD_CODE)?;
    if payload.is_empty() {
        return Err(BAD_CODE.to_owned());
    }
    Ok(payload)
}

pub fn local_wallpaper(cfg: &AppConfig) -> Option<PathBuf> {
    let path = cfg.background_image_path.trim();
    (!path.is_empty() && !path.contains("://")).then(|| PathBuf::from(path))
}

pub fn export_theme_bundle(cfg: &AppConfig, flags: ShareFlags, out_path: &Path) -> Result<(), String> {
    let payload = SharePayload::from_config(cfg, flags);
    let wallpaper = match local_wallpaper(cfg).filter(|_| flags.background) {
        Some(path) => Some(read_wallpaper(&path)?),
        None => None,
    };
    if payload.is_empty() && wallpaper.is_none() {
        return Err(NOTHING_SELECTED.to_owned());
    }
    let json = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let mut entries = vec![(SETTINGS_ENTRY.to_owned(), json)];
    if let Some((ext, data)) = wallpaper {
        entries.push((format!("{WALLPAPER_STEM}.{ext}"), data));
    }
    let partial = out_path.with_extension("rewindtheme.part");
    fs::write(&partial, write_zip(&entries))
        .and_then(|()| fs::rename(&partial, out_path))
        .map_err(|e| {
            let _ = fs::remove_file(&partial);
            format!("Could not save the theme file: {e}")
        })
}

pub fn inspect_theme_bundle(path: &Path) -> Result<SharePreview, String> {
    let data = read_bundle(path)?;
    let bundle = Bundle::parse(&data).ok_or(BAD_BUNDLE)?;
    let mut preview = preview_payload(&bundle.payload);
    if let Some((ext, picture)) = bundle.wallpaper {
        preview.show_wallpaper(WallpaperInfo {
            file_name: format!("{WALLPAPER_STEM}.{ext}"),
            size_bytes: picture.len() as u64,
        });
    }
    Ok(preview)
}

pub fn import_theme_bundle(path: &Path, dest_dir: &Path) -> Result<SharePayload, String> {
    let data = read_bundle(path)?;
    let bundle = Bundle::parse(&data).ok_or(BAD_BUNDLE)?;
    let mut payload = bundle.payload;
    if let Some((ext, picture)) = bundle.wallpaper {
        let saved = store_wallpaper(dest_dir, &ext, picture)
            .map_err(|e| format!("Could not save the wallpaper: {e}"))?;
        payload.wallpaper = Some(saved);
        payload.background_url = None;
    }
    Ok(payload)
}

pub fn apply_payload(cfg: &mut AppConfig, payload: &SharePayload) {
    let payload = payload.clone().cleaned();
    if let Some(t) = payload.theme {
        cfg.ui_theme = t.ui_theme;
        cfg.accent_color = t.accent_color;
        cfg.custom_accent_rgb = t.custom_accent_rgb;
        cfg.medal_accent_rgb = t.medal_accent_rgb;
        cfg.background_blur = t.background_blur;
        cfg.background_brightness = t.background_brightness;
        cfg.auto_adjust_palette = t.auto_adjust_palette;
    }
    if let Some(path) = payload.wallpaper {
        cfg.background_image_path = path.to_string_lossy().into_owned();
    } else if let Some(url) = payload.background_url {
        cfg.background_image_path = url;
    }
    if let Some(o) = payload.overlay {
        cfg.overlay = o.overlay;
        cfg.keystrokes = o.keystrokes;
    }
    if let Some(v) = payload.video {
        cfg.resolution = v.resolution;
        cfg.set_effective_fps(v.fps);
        cfg.codec = v.codec;
        cfg.encoder_preference = v.encoder_preference;
        cfg.rate_control = v.rate_control;
        cfg.cqp_qp = v.cqp_qp;
        cfg.bitrate_mbps = v.bitrate_mbps;
        cfg.container = v.container;
        cfg.clip_length = v.clip_length;
        cfg.clip_post_buffer_secs = v.clip_post_buffer_secs;
        cfg.allow_overlapping_clips = v.allow_overlapping_clips;
        cfg.stretch_to_16_9 = v.stretch_to_16_9;
        cfg.colors = v.colors;
        cfg.capture_sharpen = v.capture_sharpen;
    }
    if let Some(h) = payload.hotkeys {
        cfg.replay_length_secondary_secs = h.replay_length_secondary_secs;
        if let Some(combo) = h.save_clip_secondary {
            cfg.hotkey_save_clip_secondary = if combo == "None" { String::new() } else { combo };
        }
        for (target, combo) in [
            (&mut cfg.hotkey_save_clip, h.save_clip),
            (&mut cfg.hotkey_toggle_recording, h.toggle_recording),
            (&mut cfg.hotkey_toggle_replay, h.toggle_replay),
            (&mut cfg.hotkey_toggle_mic, h.toggle_mic),
            (&mut cfg.hotkey_push_to_talk, h.push_to_talk),
            (&mut cfg.snip_hotkey, h.snip),
        ] {
            if let Some(combo) = combo {
                *target = combo;
            }
        }
    }
}

impl SharePreview {
    fn show_wallpaper(&mut self, wallpaper: WallpaperInfo) {
        self.lines.retain(|line| line.label != "Wallpaper");
        self.lines.push(ShareLine {
            label: "Wallpaper",
            value: format!(
                "{} ({:.1} MB)",
                wallpaper.file_name,
                wallpaper.size_bytes as f64 / (1024.0 * 1024.0)
            ),
        });
        self.included.background = true;
        self.background_url = None;
        self.wallpaper = Some(wallpaper);
    }
}

pub fn preview_payload(payload: &SharePayload) -> SharePreview {
    let mut lines = Vec::new();
    let mut add = |label, value: String| lines.push(ShareLine { label, value });
    let on_off = |on: bool| if on { "On" } else { "Off" }.to_owned();
    if let Some(t) = &payload.theme {
        let colors = AppConfig {
            ui_theme: t.ui_theme,
            accent_color: t.accent_color,
            custom_accent_rgb: t.custom_accent_rgb,
            medal_accent_rgb: t.medal_accent_rgb,
            ..AppConfig::default()
        };
        let [r, g, b] = colors.effective_accent_rgb();
        add("Theme", t.ui_theme.label().to_owned());
        add("Accent Color", format!("#{r:02X}{g:02X}{b:02X}"));
        add("Background Blur", format!("{} px", t.background_blur));
        add("Background Brightness", format!("{}%", t.background_brightness));
    }
    if let Some(url) = &payload.background_url {
        add("Wallpaper", url.clone());
    }
    if let Some(o) = &payload.overlay {
        add("Overlay", on_off(o.overlay.mode != crate::config::OverlayMode::Disabled));
        add("Keystrokes", on_off(o.keystrokes.enabled));
    }
    if let Some(v) = &payload.video {
        let quality = match v.rate_control {
            RateControl::Cqp => format!("CQP {}", v.cqp_qp),
            RateControl::Cbr => format!("{} Mbps", v.bitrate_mbps),
        };
        add("Resolution & Frame Rate", format!("{}, {} fps", v.resolution.label(), v.fps));
        add("Codec", v.codec.label().to_owned());
        add("Quality", quality);
        add("Clip Length", v.clip_length.settings_label().to_owned());
        add("Stretch Recording to 16:9", on_off(v.stretch_to_16_9));
    }
    if let Some(h) = &payload.hotkeys {
        for (label, combo) in [
            ("Save Clip", &h.save_clip),
            ("Save Clip (Second Key)", &h.save_clip_secondary),
            ("Toggle Recording", &h.toggle_recording),
            ("Toggle Replay", &h.toggle_replay),
            ("Toggle Microphone", &h.toggle_mic),
            ("Push to Talk", &h.push_to_talk),
            ("Screenshot", &h.snip),
        ] {
            if let Some(combo) = combo {
                add(label, combo.clone());
            }
        }
    }
    let mut preview = SharePreview {
        included: ShareFlags {
            theme_colors: payload.theme.is_some(),
            background: payload.background_url.is_some(),
            overlay_keystrokes: payload.overlay.is_some(),
            video_clipping: payload.video.is_some(),
            hotkeys: payload.hotkeys.is_some(),
        },
        lines,
        background_url: payload.background_url.clone(),
        wallpaper: None,
    };
    if let Some(path) = &payload.wallpaper {
        preview.show_wallpaper(WallpaperInfo {
            file_name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            size_bytes: fs::metadata(path).map_or(0, |m| m.len()),
        });
    }
    preview
}

fn wallpaper_type(file_name: &str) -> Option<String> {
    let ext = Path::new(file_name).extension()?.to_str()?.to_ascii_lowercase();
    (IMAGE_TYPES.contains(&ext.as_str()) || VIDEO_TYPES.contains(&ext.as_str())).then_some(ext)
}

fn is_media(ext: &str, data: &[u8]) -> bool {
    if VIDEO_TYPES.contains(&ext) {
        return data.get(4..8) == Some(b"ftyp") || data.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]);
    }
    data.starts_with(b"\x89PNG\r\n\x1a\n")
        || data.starts_with(&[0xFF, 0xD8, 0xFF])
        || data.starts_with(b"GIF8")
        || data.starts_with(b"BM")
        || (data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"))
}

fn read_capped(path: &Path, max: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    fs::File::open(path)?.take(max + 1).read_to_end(&mut data)?;
    Ok((data.len() as u64 <= max).then_some(data))
}

fn read_wallpaper(path: &Path) -> Result<(String, Vec<u8>), String> {
    let ext = wallpaper_type(&path.to_string_lossy())
        .ok_or("This wallpaper type cannot be shared (use PNG, JPG, WEBP, GIF, BMP, MP4 or WEBM)")?;
    let data = read_capped(path, MAX_WALLPAPER_BYTES)
        .map_err(|e| format!("Could not read the wallpaper: {e}"))?
        .ok_or("The wallpaper is too big to share (25 MB at most)")?;
    if !is_media(&ext, &data) {
        return Err("The wallpaper is not a valid picture or video".to_owned());
    }
    Ok((ext, data))
}

fn read_bundle(path: &Path) -> Result<Vec<u8>, String> {
    read_capped(path, MAX_BUNDLE_BYTES)
        .map_err(|e| format!("Could not open the theme file: {e}"))?
        .ok_or_else(|| "This theme file is too big".to_owned())
}

fn store_wallpaper(dir: &Path, ext: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let stem = format!("{WALLPAPER_STEM}-{:08x}", crc32(data));
    let mut copy = 0;
    loop {
        let path = dir.join(if copy == 0 { format!("{stem}.{ext}") } else { format!("{stem}-{copy}.{ext}") });
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                return std::io::Write::write_all(&mut file, data).map(|()| path.clone()).inspect_err(|_| {
                    drop(file);
                    let _ = fs::remove_file(&path);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if read_capped(&path, MAX_WALLPAPER_BYTES).is_ok_and(|old| old.as_deref() == Some(data)) {
                    return Ok(path);
                }
                copy += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

struct Bundle<'a> {
    payload: SharePayload,
    wallpaper: Option<(String, &'a [u8])>,
}

impl<'a> Bundle<'a> {
    fn parse(zip: &'a [u8]) -> Option<Self> {
        let mut json = None;
        let mut wallpaper = None;
        for (name, data) in read_zip(zip)? {
            if name == SETTINGS_ENTRY && json.is_none() && data.len() <= MAX_JSON_BYTES {
                json = Some(data);
                continue;
            }
            let ext = wallpaper_type(name)?;
            let expected = name == format!("{WALLPAPER_STEM}.{ext}");
            if !expected || wallpaper.is_some() || data.len() as u64 > MAX_WALLPAPER_BYTES || !is_media(&ext, data) {
                return None;
            }
            wallpaper = Some((ext, data));
        }
        let payload = SharePayload::from_json(json?)?;
        (!payload.is_empty() || wallpaper.is_some()).then_some(Self { payload, wallpaper })
    }
}

const ZIP_LOCAL: u32 = 0x0403_4B50;
const ZIP_CENTRAL: u32 = 0x0201_4B50;
const ZIP_END: u32 = 0x0605_4B50;
const ZIP_UTF8_NAME: u16 = 0x0800;

fn write_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let mut common = Vec::new();
        for field in [20_u16, 0, 0, 0, 0x21] {
            common.extend(field.to_le_bytes());
        }
        for field in [crc32(data), data.len() as u32, data.len() as u32] {
            common.extend(field.to_le_bytes());
        }
        common.extend((name.len() as u16).to_le_bytes());
        common.extend([0; 2]);

        out.extend(ZIP_LOCAL.to_le_bytes());
        out.extend(&common);
        out.extend(name.as_bytes());
        out.extend(data);

        central.extend(ZIP_CENTRAL.to_le_bytes());
        central.extend(20_u16.to_le_bytes());
        central.extend(&common);
        central.extend([0; 10]);
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let start = out.len() as u32;
    out.extend(&central);
    out.extend(ZIP_END.to_le_bytes());
    out.extend([0; 4]);
    for _ in 0..2 {
        out.extend((entries.len() as u16).to_le_bytes());
    }
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

fn slice(data: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    data.get(at..at.checked_add(len)?)
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(slice(data, at, 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(slice(data, at, 4)?.try_into().ok()?))
}

fn read_zip(zip: &[u8]) -> Option<Vec<(&str, &[u8])>> {
    let end = zip.len().checked_sub(22)?;
    let count = u16_at(zip, end + 10)?;
    if u32_at(zip, end)? != ZIP_END || count > 2 {
        return None;
    }
    let mut at = u32_at(zip, end + 16)? as usize;
    let mut entries = Vec::new();
    for _ in 0..count {
        let flags = u16_at(zip, at.checked_add(8)?)?;
        let stored = u16_at(zip, at + 10)? == 0 && flags & !ZIP_UTF8_NAME == 0;
        let (sum, packed, size) = (u32_at(zip, at + 16)?, u32_at(zip, at + 20)?, u32_at(zip, at + 24)?);
        if u32_at(zip, at)? != ZIP_CENTRAL || !stored || packed != size {
            return None;
        }
        let name_len = u16_at(zip, at + 28)? as usize;
        let name = slice(zip, at + 46, name_len)?;
        let local = u32_at(zip, at + 42)? as usize;
        let local_name_len = u16_at(zip, local.checked_add(26)?)? as usize;
        let extra_len = u16_at(zip, local + 28)? as usize;
        if u32_at(zip, local)? != ZIP_LOCAL || slice(zip, local + 30, local_name_len)? != name {
            return None;
        }
        let data = slice(zip, local + 30 + local_name_len + extra_len, size as usize)?;
        if crc32(data) != sum {
            return None;
        }
        entries.push((std::str::from_utf8(name).ok()?, data));
        at += 46 + name_len + u16_at(zip, at + 30)? as usize + u16_at(zip, at + 32)? as usize;
    }
    Some(entries)
}

fn crc32(data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0_u32; 256];
        let mut n = 0;
        while n < 256 {
            let mut c = n as u32;
            let mut bit = 0;
            while bit < 8 {
                c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                bit += 1;
            }
            table[n] = c;
            n += 1;
        }
        table
    };
    !data.iter().fold(!0, |c, &b| TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8))
}

const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub(crate) fn base64url_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bits = chunk.iter().fold(0_u32, |bits, &b| bits << 8 | b as u32) << (8 * (3 - chunk.len()));
        for n in 0..=chunk.len() {
            out.push(BASE64URL[(bits >> (18 - 6 * n) & 63) as usize] as char);
        }
    }
    out
}

fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut have) = (0_u32, 0);
    for c in text.bytes() {
        bits = bits << 6 | BASE64URL.iter().position(|&b| b == c)? as u32;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    (have < 6 && bits == 0).then_some(out)
}

fn compress(data: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Storage::Compression::{
        CloseCompressor, Compress, CreateCompressor, COMPRESS_ALGORITHM_MSZIP,
    };
    let mut out = vec![0_u8; data.len() + 1024];
    let mut len = 0;
    unsafe {
        let mut handle = Default::default();
        CreateCompressor(COMPRESS_ALGORITHM_MSZIP, None, &mut handle).map_err(|e| e.to_string())?;
        let done = Compress(
            handle,
            Some(data.as_ptr().cast()),
            data.len(),
            Some(out.as_mut_ptr().cast()),
            out.len(),
            &mut len,
        );
        let _ = CloseCompressor(handle);
        done.map_err(|e| e.to_string())?;
    }
    out.truncate(len);
    Ok(out)
}

fn decompress(data: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Storage::Compression::{
        CloseDecompressor, CreateDecompressor, Decompress, COMPRESS_ALGORITHM_MSZIP,
    };
    let mut out = vec![0_u8; MAX_JSON_BYTES];
    let mut len = 0;
    unsafe {
        let mut handle = Default::default();
        CreateDecompressor(COMPRESS_ALGORITHM_MSZIP, None, &mut handle).ok()?;
        let done = Decompress(
            handle,
            Some(data.as_ptr().cast()),
            data.len(),
            Some(out.as_mut_ptr().cast()),
            out.len(),
            Some(&mut len),
        );
        let _ = CloseDecompressor(handle);
        done.ok()?;
    }
    out.truncate(len);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{OverlayMode, OverlayPosition};

    const NONE: ShareFlags = ShareFlags {
        theme_colors: false,
        background: false,
        overlay_keystrokes: false,
        video_clipping: false,
        hotkeys: false,
    };
    const ALL: ShareFlags = ShareFlags {
        theme_colors: true,
        background: true,
        overlay_keystrokes: true,
        video_clipping: true,
        hotkeys: true,
    };
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rewind_share_{label}_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn theme(cfg: &mut AppConfig, from: &AppConfig) {
        cfg.ui_theme = from.ui_theme;
        cfg.accent_color = from.accent_color;
        cfg.custom_accent_rgb = from.custom_accent_rgb;
        cfg.medal_accent_rgb = from.medal_accent_rgb;
        cfg.background_blur = from.background_blur;
        cfg.background_brightness = from.background_brightness;
        cfg.auto_adjust_palette = from.auto_adjust_palette;
    }

    fn background(cfg: &mut AppConfig, from: &AppConfig) {
        cfg.background_image_path = from.background_image_path.clone();
    }

    fn overlay(cfg: &mut AppConfig, from: &AppConfig) {
        cfg.overlay = from.overlay.clone();
        cfg.keystrokes = from.keystrokes;
    }

    fn video(cfg: &mut AppConfig, from: &AppConfig) {
        cfg.resolution = from.resolution;
        cfg.fps = from.fps;
        cfg.custom_fps = from.custom_fps;
        cfg.codec = from.codec;
        cfg.encoder_preference = from.encoder_preference;
        cfg.rate_control = from.rate_control;
        cfg.cqp_qp = from.cqp_qp;
        cfg.bitrate_mbps = from.bitrate_mbps;
        cfg.container = from.container;
        cfg.clip_length = from.clip_length;
        cfg.clip_post_buffer_secs = from.clip_post_buffer_secs;
        cfg.allow_overlapping_clips = from.allow_overlapping_clips;
        cfg.stretch_to_16_9 = from.stretch_to_16_9;
        cfg.colors = from.colors;
        cfg.capture_sharpen = from.capture_sharpen;
    }

    fn hotkeys(cfg: &mut AppConfig, from: &AppConfig) {
        cfg.hotkey_save_clip = from.hotkey_save_clip.clone();
        cfg.hotkey_save_clip_secondary = from.hotkey_save_clip_secondary.clone();
        cfg.replay_length_secondary_secs = from.replay_length_secondary_secs;
        cfg.hotkey_toggle_recording = from.hotkey_toggle_recording.clone();
        cfg.hotkey_toggle_replay = from.hotkey_toggle_replay.clone();
        cfg.hotkey_toggle_mic = from.hotkey_toggle_mic.clone();
        cfg.hotkey_push_to_talk = from.hotkey_push_to_talk.clone();
        cfg.snip_hotkey = from.snip_hotkey.clone();
    }

    fn sender() -> AppConfig {
        let secret = |name: &str| format!(r"C:\SECRET\{name}");
        let mut cfg = AppConfig {
            ui_theme: UiTheme::Medal,
            accent_color: AccentColor::Coral,
            custom_accent_rgb: Some([1, 2, 3]),
            medal_accent_rgb: Some([4, 5, 6]),
            background_blur: 17,
            background_brightness: 71,
            auto_adjust_palette: !AppConfig::default().auto_adjust_palette,
            background_image_path: "https://example.com/pictures/wall.png".to_owned(),
            overlay: OverlayConfig {
                mode: OverlayMode::NativeToast,
                position: OverlayPosition::BottomRight,
                duration_ms: 3300,
                opacity: 180,
                exclude_from_capture: false,
                animate_fade: false,
                medal_style: false,
            },
            keystrokes: KeystrokeConfig {
                enabled: true,
                position: OverlayPosition::TopLeft,
                scale: 150,
                margin: 60,
                opacity: 70,
                mouse: false,
                desktop: true,
                input_mode: crate::config::KeystrokeInputMode::Controller,
                controller_labels: crate::config::ControllerLabelStyle::Ps5,
            },
            resolution: Resolution::P720,
            codec: VideoCodec::Av1,
            encoder_preference: EncoderPreference::Qsv,
            rate_control: RateControl::Cbr,
            cqp_qp: 13,
            bitrate_mbps: 77,
            container: ContainerFormat::Mkv,
            clip_length: ClipLength::Min5,
            clip_post_buffer_secs: 15,
            allow_overlapping_clips: true,
            stretch_to_16_9: true,
            colors: ColorAdjust { brightness: 5, contrast: -6, saturation: 7, hue: -8 },
            capture_sharpen: SharpenLevel::Medium,
            hotkey_save_clip: "Ctrl+F1".to_owned(),
            hotkey_save_clip_secondary: "Ctrl+F2".to_owned(),
            replay_length_secondary_secs: 222,
            hotkey_toggle_recording: "Ctrl+F3".to_owned(),
            hotkey_toggle_replay: "Ctrl+F4".to_owned(),
            hotkey_toggle_mic: "None".to_owned(),
            hotkey_push_to_talk: "RCtrl".to_owned(),
            snip_hotkey: "Ctrl+F7".to_owned(),
            steamgriddb_api_key: secret("grid-key"),
            discord_app_id: secret("discord"),
            clips_folder: secret("clips"),
            snip_folder: secret("snips"),
            mic_device: secret("mic"),
            game_audio_device: secret("speaker"),
            profile_name: secret("profile"),
            profile_avatar_path: secret("avatar"),
            custom_sound_clip: secret("sound"),
            voice_clip_phrase: secret("phrase"),
            cloud: crate::config::CloudConfig {
                enabled: true,
                s3_endpoint: secret("endpoint"),
                s3_bucket: secret("bucket"),
                s3_public_url: secret("public"),
                s3_access_key_id: secret("key"),
                gdrive_client_id: secret("google"),
                dropbox_app_key: secret("dropbox"),
                ..Default::default()
            },
            custom_games: vec![secret("game")],
            excluded_apps: vec![secret("app")],
            ..AppConfig::default()
        };
        cfg.set_effective_fps(144);
        cfg
    }

    fn packed(json: &str) -> String {
        let mut data = crc32(json.as_bytes()).to_le_bytes().to_vec();
        data.extend(compress(json.as_bytes()).unwrap());
        format!("{CODE_PREFIX}{}", base64url_encode(&data))
    }

    #[test]
    fn a_code_changes_the_chosen_settings_and_nothing_else() {
        let from = sender();
        let categories: [(ShareFlags, fn(&mut AppConfig, &AppConfig)); 5] = [
            (ShareFlags { theme_colors: true, ..NONE }, theme),
            (ShareFlags { background: true, ..NONE }, background),
            (ShareFlags { overlay_keystrokes: true, ..NONE }, overlay),
            (ShareFlags { video_clipping: true, ..NONE }, video),
            (ShareFlags { hotkeys: true, ..NONE }, hotkeys),
        ];
        let mut everything = AppConfig::default();
        for (flags, copy) in categories {
            let code = encode_share_code(&from, flags).unwrap();
            let payload = decode_share_code(&code).unwrap();
            assert_eq!(preview_payload(&payload).included, flags);
            assert!(!preview_payload(&payload).lines.is_empty(), "{flags:?}");
            let mut got = AppConfig::default();
            apply_payload(&mut got, &payload);
            let mut wanted = AppConfig::default();
            copy(&mut wanted, &from);
            assert_ne!(wanted, AppConfig::default(), "{flags:?}");
            assert_eq!(got, wanted, "{flags:?}");
            copy(&mut everything, &from);
        }
        let code = encode_share_code(&from, ALL).unwrap();
        assert!(code.len() < 2000, "{} characters do not fit in a Discord message", code.len());
        let mut got = AppConfig::default();
        apply_payload(&mut got, &decode_share_code(&format!("  {}\n{} ", &code[..40], &code[40..])).unwrap());
        assert_eq!(got, everything);
        assert_eq!(encode_share_code(&from, NONE), Err(NOTHING_SELECTED.to_owned()));
    }

    #[test]
    fn a_share_never_contains_private_settings() {
        let dir = TempDir::new("private");
        let wallpaper = dir.0.join("SECRET holiday.png");
        fs::write(&wallpaper, PNG).unwrap();
        for path in [wallpaper.to_str().unwrap(), "https://example.com/wall.png"] {
            let cfg = AppConfig {
                background_image_path: path.to_owned(),
                hotkey_toggle_mic: r"C:\SECRET\key".to_owned(),
                ..sender()
            };
            let json = serde_json::to_string(&SharePayload::from_config(&cfg, ALL)).unwrap();
            let decoded = decode_share_code(&encode_share_code(&cfg, ALL).unwrap()).unwrap();
            assert_eq!(serde_json::to_string(&decoded).unwrap(), json);
            let bundle = dir.0.join("out.rewindtheme");
            export_theme_bundle(&cfg, ALL, &bundle).unwrap();
            let file = fs::read(&bundle).unwrap();
            for text in [json, String::from_utf8_lossy(&file).into_owned()] {
                assert!(!text.contains("SECRET") && !text.contains(r":\"), "{text}");
                assert!(!text.contains("api_key") && !text.contains("folder") && !text.contains("device"), "{text}");
                assert!(!text.contains("cloud") && !text.contains("s3_") && !text.contains("bucket"), "{text}");
            }
        }
    }

    #[test]
    fn a_damaged_code_is_refused() {
        let code = encode_share_code(&sender(), ALL).unwrap();
        let original = decode_share_code(&code).unwrap();
        for end in 0..code.len() {
            assert!(decode_share_code(&code[..end]).is_err(), "cut at {end}");
        }
        for at in CODE_PREFIX.len()..code.len() {
            let mut text = code.clone().into_bytes();
            text[at] = if text[at] == b'A' { b'B' } else { b'A' };
            let changed = decode_share_code(std::str::from_utf8(&text).unwrap());
            assert!(changed.is_err() || changed.as_ref() == Ok(&original), "changed at {at}");
        }
        for text in ["", "RWD1:", "RWD1:é", "RWD2:AAAA", "hello", "RWD1:AAAA=", "RWD1:AAAAAAAAAAAA"] {
            assert!(decode_share_code(text).is_err(), "{text}");
        }
        for json in ["{}", "[]", "null", "{\"unknown\":1}", "{\"theme\":{\"ui_theme\":\"Medal\"}}"] {
            assert!(decode_share_code(&packed(json)).is_err(), "{json}");
        }
        assert!(decode_share_code(&"A".repeat(MAX_CODE_CHARS + 1)).is_err());
        let bomb = packed(&format!("{{\"background_url\":\"https://example.com/a\"}}{}", " ".repeat(MAX_JSON_BYTES)));
        assert!(bomb.len() < MAX_CODE_CHARS);
        assert!(decode_share_code(&bomb).is_err());
    }

    #[test]
    fn values_from_a_stranger_are_kept_in_range() {
        let mut json = serde_json::to_value(SharePayload::from_config(&sender(), ALL)).unwrap();
        json["t"]["b"] = 4_000_000_000_u32.into();
        json["t"]["r"] = 900.into();
        json["o"]["k"]["scale"] = 0.into();
        json["o"]["k"]["margin"] = 9999.into();
        json["o"]["k"]["opacity"] = 101.into();
        json["o"]["o"]["duration_ms"] = 4_000_000_000_u32.into();
        json["v"]["f"] = 9999.into();
        json["v"]["q"] = 0.into();
        json["v"]["br"] = 4_000_000_000_u32.into();
        json["v"]["pb"] = 999.into();
        json["v"]["co"]["hue"] = 5000.into();
        json["h"]["l2"] = 99_999.into();
        json["h"]["s"] = "not a key".into();
        json["h"]["s2"] = "none".into();
        json["u"] = "file:///C:/Windows/a.png".into();
        let payload = decode_share_code(&packed(&json.to_string())).unwrap();
        assert_eq!(payload.background_url, None);
        let mut cfg = AppConfig { background_image_path: "mine.png".to_owned(), ..AppConfig::default() };
        apply_payload(&mut cfg, &payload);
        assert_eq!((cfg.background_blur, cfg.background_brightness), (40, 100));
        assert_eq!((cfg.keystrokes.scale, cfg.keystrokes.margin, cfg.keystrokes.opacity), (50, 200, 100));
        assert_eq!(cfg.overlay.duration_ms, 10_000);
        assert_eq!((cfg.effective_fps(), cfg.cqp_qp, cfg.bitrate_mbps), (240, 10, 150));
        assert_eq!((cfg.clip_post_buffer_secs, cfg.colors.hue), (0, 180));
        assert_eq!(cfg.replay_length_secondary_secs, 300);
        assert_eq!(cfg.hotkey_save_clip, AppConfig::default().hotkey_save_clip);
        assert_eq!(cfg.hotkey_save_clip_secondary, "");
        assert_eq!(cfg.background_image_path, "mine.png");
    }

    #[test]
    fn only_a_public_web_address_is_accepted_as_a_background() {
        for url in ["https://example.com/a.png", "https://cdn.example.co.uk/a/b.webp?x=1#y", "https://EXAMPLE.com"] {
            assert!(is_public_https_url(url), "{url}");
        }
        for url in [
            "", "http://example.com/a.png", "file:///C:/a.png", r"C:\a.png", r"\\server\a.png", "https://",
            "https://localhost/a.png", "https://pc/a.png", "https://nas.local/a.png", "https://127.0.0.1/a.png",
            "https://[::1]/a.png", "https://user:pass@example.com/a.png", "https://example.com:8443/a.png",
            "https://example.com/a b.png", "https://example.com\\@evil.com/", "https://.com/a", "https://example.com./a",
        ] {
            assert!(!is_public_https_url(url), "{url}");
        }
    }

    #[test]
    fn a_theme_file_carries_a_wallpaper_from_this_pc() {
        let dir = TempDir::new("bundle");
        let wallpaper = dir.0.join("My Holiday.PNG");
        fs::write(&wallpaper, PNG).unwrap();
        let cfg = AppConfig { background_image_path: wallpaper.to_string_lossy().into_owned(), ..sender() };
        let only_background = ShareFlags { background: true, ..NONE };
        assert!(encode_share_code(&cfg, only_background).unwrap_err().contains("theme file"));
        let file = dir.0.join("mine.rewindtheme");
        fs::write(&file, b"older export").unwrap();
        export_theme_bundle(&cfg, ShareFlags::default(), &file).unwrap();

        let preview = inspect_theme_bundle(&file).unwrap();
        assert_eq!(preview.included, ShareFlags::default());
        let info = WallpaperInfo { file_name: "wallpaper.png".to_owned(), size_bytes: PNG.len() as u64 };
        assert_eq!(preview.wallpaper, Some(info));
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);

        let themes = dir.0.join("themes");
        let payload = import_theme_bundle(&file, &themes).unwrap();
        let saved = payload.wallpaper.clone().unwrap();
        assert_eq!((saved.parent(), fs::read(&saved).unwrap()), (Some(themes.as_path()), PNG.to_vec()));
        assert_eq!(import_theme_bundle(&file, &themes).unwrap().wallpaper, Some(saved.clone()));
        let mut got = AppConfig::default();
        apply_payload(&mut got, &payload);
        assert_eq!(got.background_image_path, saved.to_string_lossy());
        assert_eq!(got.ui_theme, UiTheme::Medal);
        assert_eq!(preview_payload(&payload).included, ShareFlags::default());

        fs::write(&saved, b"changed by the user").unwrap();
        let second = import_theme_bundle(&file, &themes).unwrap().wallpaper.unwrap();
        assert_ne!(second, saved);
        assert_eq!(fs::read(&saved).unwrap(), b"changed by the user");
        assert_eq!(fs::read(&second).unwrap(), PNG);

        export_theme_bundle(&cfg, only_background, &file).unwrap();
        assert_eq!(inspect_theme_bundle(&file).unwrap().included, only_background);
        assert_eq!(export_theme_bundle(&AppConfig::default(), only_background, &file), Err(NOTHING_SELECTED.to_owned()));
    }

    #[test]
    fn a_wallpaper_that_is_too_big_or_not_a_picture_is_not_exported() {
        let dir = TempDir::new("wallpaper");
        let out = dir.0.join("out.rewindtheme");
        let try_export = |name: &str, data: &[u8]| {
            let path = dir.0.join(name);
            fs::write(&path, data).unwrap();
            let cfg = AppConfig { background_image_path: path.to_string_lossy().into_owned(), ..AppConfig::default() };
            export_theme_bundle(&cfg, ShareFlags::default(), &out)
        };
        assert!(try_export("a.exe", PNG).unwrap_err().contains("type"));
        assert!(try_export("a.png", b"MZ program").unwrap_err().contains("valid"));
        assert!(try_export("a.mp4", PNG).unwrap_err().contains("valid"));
        let mut big = PNG.to_vec();
        big.resize(MAX_WALLPAPER_BYTES as usize + 1, 0);
        assert!(try_export("big.png", &big).unwrap_err().contains("25 MB"));
        assert!(!out.exists());
        big.pop();
        try_export("big.png", &big).unwrap();
        assert!(inspect_theme_bundle(&out).is_ok());
        try_export("a.jpg", PNG).unwrap();
        try_export("a.mp4", b"\0\0\0\x18ftypmp42").unwrap();
        let missing = AppConfig { background_image_path: "Z:/gone.png".to_owned(), ..AppConfig::default() };
        assert!(export_theme_bundle(&missing, ShareFlags::default(), &out).is_err());
    }

    #[test]
    fn a_dangerous_or_damaged_theme_file_is_refused() {
        let dir = TempDir::new("danger");
        let file = dir.0.join("in.rewindtheme");
        let themes = dir.0.join("inner").join("themes");
        let json = serde_json::to_vec(&SharePayload::from_config(&sender(), ShareFlags::default())).unwrap();
        let settings = || (SETTINGS_ENTRY.to_owned(), json.clone());
        let picture = |name: &str| (name.to_owned(), PNG.to_vec());
        let import = |zip: &[u8]| {
            fs::write(&file, zip).unwrap();
            let seen = inspect_theme_bundle(&file).is_ok();
            let imported = import_theme_bundle(&file, &themes).is_ok();
            assert_eq!(seen, imported);
            imported
        };
        let good = write_zip(&[settings(), picture("wallpaper.png")]);
        assert!(import(&good));
        fs::remove_dir_all(&themes).unwrap();

        for name in [
            "../wallpaper.png", r"..\wallpaper.png", "/wallpaper.png", r"C:\wallpaper.png", "a/wallpaper.png",
            "wallpaper.png:x.png", "other.png", "wallpaper.exe", "wallpaper", "wallpaper.PNG", "",
        ] {
            assert!(!import(&write_zip(&[settings(), picture(name)])), "{name}");
        }
        for entries in [
            vec![picture("wallpaper.png")],
            vec![settings(), settings()],
            vec![settings(), picture("wallpaper.png"), picture("wallpaper.jpg")],
            vec![picture("wallpaper.png"), picture("wallpaper.jpg")],
            vec![settings(), ("wallpaper.png".to_owned(), b"MZ program".to_vec())],
            vec![(SETTINGS_ENTRY.to_owned(), b"{}".to_vec())],
            vec![(SETTINGS_ENTRY.to_owned(), [json.clone(), vec![b' '; MAX_JSON_BYTES]].concat())],
            vec![],
        ] {
            assert!(!import(&write_zip(&entries)), "{:?}", entries.iter().map(|e| &e.0).collect::<Vec<_>>());
        }
        for end in 0..good.len() {
            assert!(read_zip(&good[..end]).is_none(), "cut at {end}");
        }
        for at in 0..good.len() {
            for value in [0x00, 0x08, 0xFF] {
                let mut broken = good.clone();
                broken[at] = value;
                let _ = Bundle::parse(&broken);
            }
        }
        let end = good.len() - 22;
        let central = u32_at(&good, end + 16).unwrap() as usize;
        for (at, value) in [(central + 10, 8), (central + 8, 1), (central + 16, 0), (central + 24, 0xFF), (30, b'X')] {
            let mut broken = good.clone();
            broken[at] = value;
            assert!(!import(&broken), "byte {at}");
        }
        let too_big = fs::File::create(&file).unwrap();
        too_big.set_len(MAX_BUNDLE_BYTES + 1).unwrap();
        drop(too_big);
        assert!(inspect_theme_bundle(&file).unwrap_err().contains("too big"));
        assert!(import_theme_bundle(&file, &themes).is_err());
        assert!(!themes.exists(), "a refused file left something behind");
    }

    #[test]
    fn checksums_and_text_match_the_public_formats() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        for (data, text) in [("", ""), ("f", "Zg"), ("fo", "Zm8"), ("foo", "Zm9v"), ("foob", "Zm9vYg")] {
            assert_eq!(base64url_encode(data.as_bytes()), text);
            assert_eq!(base64url_decode(text).as_deref(), Some(data.as_bytes()));
        }
        assert_eq!(base64url_encode(&[0xFB, 0xFF]), "-_8");
        for text in ["Z", "Zh", "Zg==", "+/8"] {
            assert_eq!(base64url_decode(text), None, "{text}");
        }
    }
}
