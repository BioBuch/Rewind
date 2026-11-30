use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::player::extract_mp4_thumbnail_jpg;
use crate::remuxer::probe_mp4_metadata;
use crate::win_ffi::unix_now_secs;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClipRecord {
    pub id: i64,
    pub file_path: String,
    pub thumb_path: String,
    pub title: String,
    pub game: String,
    pub duration_secs: f32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub size_bytes: u64,
    pub created_at_unix: i64,
    pub favorite: bool,
    pub collection: Option<String>,
}

impl ClipRecord {
    pub fn resolution_badge(&self) -> String {
        if self.height >= 2160 || self.width >= 3840 {
            "4K".to_owned()
        } else if self.height >= 1440 {
            "1440p".to_owned()
        } else if self.height >= 1080 {
            "1080p".to_owned()
        } else if self.height > 0 {
            format!("{}p", self.height)
        } else {
            "Video".to_owned()
        }
    }

    pub fn duration_str(&self) -> String {
        let total = self.duration_secs.round().max(0.0) as u32;
        format!("{}:{:02}", total / 60, total % 60)
    }

    pub fn relative_time(&self, now_unix: i64) -> String {
        let delta = (now_unix - self.created_at_unix).max(0);
        if delta < 60 {
            "Just now".to_owned()
        } else if delta < 3600 {
            format!("{}m ago", delta / 60)
        } else if delta < 86_400 {
            format!("{}h ago", delta / 3600)
        } else {
            format!("{}d ago", delta / 86_400)
        }
    }
}

pub struct ClipLibrary {
    conn: Connection,
}

impl ClipLibrary {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create db dir: {e}"))?;
        }
        let conn = Connection::open(db_path).map_err(|e| format!("open sqlite: {e}"))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS clips (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_path TEXT NOT NULL UNIQUE,
                thumb_path TEXT NOT NULL DEFAULT '',
                title TEXT NOT NULL,
                game TEXT NOT NULL,
                duration_secs REAL NOT NULL,
                width INTEGER NOT NULL,
                height INTEGER NOT NULL,
                fps INTEGER NOT NULL,
                codec TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                created_at_unix INTEGER NOT NULL,
                favorite INTEGER NOT NULL DEFAULT 0,
                collection TEXT,
                deleted_at_unix INTEGER
            );",
        )
        .map_err(|e| format!("init schema: {e}"))?;
        Ok(Self { conn })
    }

    pub fn register_clip(
        &self,
        file_path: &Path,
        clips_root: &Path,
        title: &str,
        game: &str,
        duration_secs: f32,
        width: u32,
        height: u32,
        fps: u32,
        codec: &str,
        created_at_unix: i64,
    ) -> Result<ClipRecord, String> {
        let size_bytes = fs::metadata(file_path).map(|m| m.len()).unwrap_or(0);
        let thumb_path = thumb_path_for(clips_root, file_path);
        if let Some(parent) = thumb_path.parent() {
            let _ = fs::create_dir_all(parent);
            crate::win_ffi::hide_path(parent);
        }
        if !thumb_path.exists() {
            let seek = (duration_secs * 0.15).min(0.5);
            let _ = extract_mp4_thumbnail_jpg(file_path, &thumb_path, seek);
        }
        let fp_str = file_path.to_string_lossy().into_owned();
        let tp_str = if thumb_path.exists() {
            thumb_path.to_string_lossy().into_owned()
        } else {
            String::new()
        };

        self.conn
            .execute(
                "INSERT INTO clips (
                    file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                    size_bytes, created_at_unix, favorite, collection, deleted_at_unix
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, NULL, NULL)
                ON CONFLICT(file_path) DO UPDATE SET
                    thumb_path = excluded.thumb_path,
                    title = excluded.title,
                    game = excluded.game,
                    duration_secs = excluded.duration_secs,
                    width = excluded.width,
                    height = excluded.height,
                    fps = excluded.fps,
                    codec = excluded.codec,
                    size_bytes = excluded.size_bytes,
                    created_at_unix = excluded.created_at_unix,
                    deleted_at_unix = NULL",
                params![
                    fp_str,
                    tp_str,
                    title,
                    game,
                    duration_secs,
                    width,
                    height,
                    fps,
                    codec,
                    size_bytes as i64,
                    created_at_unix,
                ],
            )
            .map_err(|e| format!("insert clip: {e}"))?;

        self.get_by_path(&fp_str)?
            .ok_or_else(|| "Failed to retrieve inserted clip".to_owned())
    }

    pub fn sync_folder(&self, clips_root: &Path) -> Result<(), String> {
        let _ = fs::create_dir_all(clips_root);
        if !clips_root.is_dir() {
            return Ok(());
        }
        let thumb_dir = clips_root.join(".thumbnails");
        if thumb_dir.exists() {
            crate::win_ffi::hide_path(&thumb_dir);
        }
        let existing = self.list_all_including_deleted()?;
        for rec in &existing {
            if !Path::new(&rec.file_path).exists() {
                if !rec.thumb_path.is_empty() {
                    let _ = fs::remove_file(&rec.thumb_path);
                }
                let _ = self
                    .conn
                    .execute("DELETE FROM clips WHERE id = ?1", params![rec.id]);
            } else if rec.thumb_path.is_empty() || !Path::new(&rec.thumb_path).exists() {
                let tp = thumb_path_for(clips_root, Path::new(&rec.file_path));
                if extract_mp4_thumbnail_jpg(Path::new(&rec.file_path), &tp, 0.2).is_ok() {
                    let _ = self.conn.execute(
                        "UPDATE clips SET thumb_path = ?1 WHERE id = ?2",
                        params![tp.to_string_lossy().into_owned(), rec.id],
                    );
                }
            }
        }

        let disk_files = scan_media_files(clips_root);
        for file in disk_files {
            let fp_str = file.to_string_lossy().into_owned();
            if self.get_by_path(&fp_str)?.is_some() {
                continue;
            }
            let meta = probe_mp4_metadata(&file).ok();
            let title = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Captured Clip")
                .to_owned();
            let game = infer_game_from_path(&file, clips_root);
            let created = fs::metadata(&file)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or_else(unix_now_secs);

            let (dur, w, h, fps, codec) = match meta {
                Some(m) => (m.duration_secs, m.width, m.height, m.fps, m.codec),
                None => (0.0, 1920, 1080, 60, "MP4".to_owned()),
            };
            let _ = self.register_clip(&file, clips_root, &title, &game, dur, w, h, fps, &codec, created);
        }
        self.prune_orphan_thumbnails(clips_root)?;
        Ok(())
    }

    fn prune_orphan_thumbnails(&self, clips_root: &Path) -> Result<(), String> {
        let thumb_dir = clips_root.join(".thumbnails");
        if !thumb_dir.is_dir() {
            return Ok(());
        }
        let mut live_thumbs: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
        for rec in self.list_all_including_deleted()? {
            if !rec.thumb_path.is_empty() {
                live_thumbs.insert(PathBuf::from(&rec.thumb_path));
            }
            live_thumbs.insert(thumb_path_for(clips_root, Path::new(&rec.file_path)));
        }
        if let Ok(entries) = fs::read_dir(&thumb_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() && !live_thumbs.contains(&p) {
                    let _ = fs::remove_file(p);
                }
            }
        }
        Ok(())
    }

    pub fn list_active_clips(&self) -> Result<Vec<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                        size_bytes, created_at_unix, favorite, collection
                 FROM clips
                 WHERE deleted_at_unix IS NULL
                 ORDER BY created_at_unix DESC, id DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_clip)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            if let Ok(rec) = r {
                out.push(rec);
            }
        }
        Ok(out)
    }

    fn list_all_including_deleted(&self) -> Result<Vec<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                        size_bytes, created_at_unix, favorite, collection
                 FROM clips",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], row_to_clip).map_err(|e| e.to_string())?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn get_by_id(&self, id: i64) -> Result<Option<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                        size_bytes, created_at_unix, favorite, collection
                 FROM clips WHERE id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query_map(params![id], row_to_clip).map_err(|e| e.to_string())?;
        Ok(rows.next().and_then(Result::ok))
    }

    fn get_by_path(&self, fp: &str) -> Result<Option<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                        size_bytes, created_at_unix, favorite, collection
                 FROM clips WHERE file_path = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query_map(params![fp], row_to_clip).map_err(|e| e.to_string())?;
        Ok(rows.next().and_then(Result::ok))
    }

    pub fn toggle_favorite(&self, id: i64) -> Result<bool, String> {
        self.conn
            .execute(
                "UPDATE clips SET favorite = CASE WHEN favorite = 0 THEN 1 ELSE 0 END WHERE id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
        let rec = self.get_by_id(id)?.ok_or_else(|| "Clip not found".to_owned())?;
        Ok(rec.favorite)
    }

    pub fn rename_clip(&self, id: i64, new_title: &str) -> Result<ClipRecord, String> {
        let clean_title = new_title.trim();
        if clean_title.is_empty() {
            return Err("Title cannot be empty".to_owned());
        }
        let rec = self.get_by_id(id)?.ok_or_else(|| "Clip not found".to_owned())?;
        let old_path = Path::new(&rec.file_path);
        if !old_path.exists() {
            return Err("Clip file is missing on disk".to_owned());
        }
        let ext = old_path.extension().and_then(|s| s.to_str()).unwrap_or("mp4");
        let safe_stem = sanitize_filename(clean_title);
        let mut new_path = old_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(format!("{safe_stem}.{ext}"));

        if new_path != old_path {
            let same_ci = old_path
                .to_string_lossy()
                .eq_ignore_ascii_case(&new_path.to_string_lossy());
            if !same_ci && new_path.exists() {
                new_path = old_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(format!("{safe_stem}_{id}.{ext}"));
            }
            fs::rename(old_path, &new_path).map_err(|e| format!("rename file: {e}"))?;
        }

        let mut new_thumb_str = rec.thumb_path.clone();
        if new_path != old_path && !rec.thumb_path.is_empty() {
            let old_thumb = Path::new(&rec.thumb_path);
            if let Some(root) = old_thumb.parent().and_then(|p| p.parent()) {
                let candidate = thumb_path_for(root, &new_path);
                if old_thumb.exists() && candidate != old_thumb {
                    let _ = fs::rename(old_thumb, &candidate);
                }
                new_thumb_str = candidate.to_string_lossy().into_owned();
            }
        }

        let new_fp_str = new_path.to_string_lossy().into_owned();
        self.conn
            .execute(
                "UPDATE clips SET title = ?1, file_path = ?2, thumb_path = ?3 WHERE id = ?4",
                params![clean_title, new_fp_str, new_thumb_str, id],
            )
            .map_err(|e| e.to_string())?;
        self.get_by_id(id)?.ok_or_else(|| "Clip missing after rename".to_owned())
    }

    pub fn set_collection(&self, id: i64, collection: Option<&str>) -> Result<(), String> {
        let col_val = collection.map(str::trim).filter(|s| !s.is_empty());
        self.conn
            .execute(
                "UPDATE clips SET collection = ?1 WHERE id = ?2",
                params![col_val, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn soft_delete_clip(&self, id: i64, now_unix: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET deleted_at_unix = ?1 WHERE id = ?2",
                params![now_unix, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn undo_delete_clip(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET deleted_at_unix = NULL WHERE id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_clip_after_edit(
        &self,
        id: i64,
        duration_secs: f32,
        width: u32,
        height: u32,
        fps: u32,
        codec: &str,
        size_bytes: u64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET duration_secs = ?1, width = ?2, height = ?3, fps = ?4, codec = ?5, size_bytes = ?6 WHERE id = ?7",
                params![duration_secs as f64, width as i64, height as i64, fps as i64, codec, size_bytes as i64, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn purge_expired_deletes(&self, now_unix: i64, grace_secs: i64) -> Result<usize, String> {
        let cutoff = now_unix - grace_secs;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path FROM clips WHERE deleted_at_unix IS NOT NULL AND deleted_at_unix <= ?1",
            )
            .map_err(|e| e.to_string())?;
        let targets: Vec<(i64, String, String)> = stmt
            .query_map(params![cutoff], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();

        let count = targets.len();
        for (id, fp, tp) in targets {
            if !remove_clip_and_thumb(&fp, &tp) {
                break;
            }
            let _ = self.conn.execute("DELETE FROM clips WHERE id = ?1", params![id]);
        }
        Ok(count)
    }

    pub fn enforce_quota(
        &self,
        clips_root: &Path,
        max_storage_bytes: u64,
        auto_delete_oldest: bool,
    ) -> Result<usize, String> {
        if !auto_delete_oldest || max_storage_bytes == 0 {
            return Ok(0);
        }
        let mut removed = 0;
        loop {
            let used = total_disk_usage_bytes(clips_root);
            if used <= max_storage_bytes {
                break;
            }
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, file_path, thumb_path FROM clips
                     WHERE favorite = 0 AND deleted_at_unix IS NULL
                     ORDER BY created_at_unix ASC, id ASC LIMIT 1",
                )
                .map_err(|e| e.to_string())?;
            let oldest = stmt
                .query_row([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .ok();
            let Some((id, fp, tp)) = oldest else {
                break;
            };
            if !remove_clip_and_thumb(&fp, &tp) {
                break;
            }
            let _ = self.conn.execute("DELETE FROM clips WHERE id = ?1", params![id]);
            removed += 1;
        }
        Ok(removed)
    }
}

fn remove_clip_and_thumb(file_path: &str, thumb_path: &str) -> bool {
    let fp = Path::new(file_path);
    #[cfg(not(test))]
    let del_res = crate::win_ffi::move_to_recycle_bin(fp);
    #[cfg(test)]
    let del_res = fs::remove_file(fp).map_err(|e| e.to_string());
    if del_res.is_err() && fp.exists() {
        return false;
    }
    if !thumb_path.is_empty() {
        let _ = fs::remove_file(thumb_path);
    }
    true
}

fn row_to_clip(r: &rusqlite::Row<'_>) -> rusqlite::Result<ClipRecord> {
    Ok(ClipRecord {
        id: r.get(0)?,
        file_path: r.get(1)?,
        thumb_path: r.get(2)?,
        title: r.get(3)?,
        game: r.get(4)?,
        duration_secs: r.get::<_, f64>(5)? as f32,
        width: r.get::<_, i64>(6)? as u32,
        height: r.get::<_, i64>(7)? as u32,
        fps: r.get::<_, i64>(8)? as u32,
        codec: r.get(9)?,
        size_bytes: r.get::<_, i64>(10)? as u64,
        created_at_unix: r.get(11)?,
        favorite: r.get::<_, i64>(12)? != 0,
        collection: r.get(13)?,
    })
}

pub fn total_disk_usage_bytes(root: &Path) -> u64 {
    let mut sum = 0_u64;
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name != ".thumbnails" {
                    sum += total_disk_usage_bytes(&p);
                }
            } else if let Ok(meta) = entry.metadata() {
                sum += meta.len();
            }
        }
    }
    sum
}

fn scan_media_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if !name.starts_with('.') {
                    out.extend(scan_media_files(&p));
                }
            } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                let lower = ext.to_ascii_lowercase();
                if lower == "mp4" || lower == "mkv" {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn infer_game_from_path(file: &Path, root: &Path) -> String {
    if let Ok(rel) = file.strip_prefix(root) {
        let mut comps = rel.components();
        if let Some(first) = comps.next() {
            if comps.next().is_some() {
                return first.as_os_str().to_string_lossy().into_owned();
            }
        }
    }
    "Desktop".to_owned()
}

pub fn thumb_path_for(clips_root: &Path, video_path: &Path) -> PathBuf {
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("clip");
    let mut hash: u32 = 0x811c_9dc5;
    for b in video_path.to_string_lossy().to_ascii_lowercase().as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    clips_root
        .join(".thumbnails")
        .join(format!("{stem}_{hash:08x}.jpg"))
}

pub fn sanitize_filename(name: &str) -> String {
    let out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = out.trim().trim_matches('.');
    if trimmed.is_empty() {
        return "Rewind_Clip".to_owned();
    }
    let stem_upper = trimmed
        .split('.')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem_upper.as_str()) {
        format!("{trimmed}_clip")
    } else {
        trimmed.to_owned()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalClipPreview {
    pub file_name: String,
    pub target_game: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalClipSource {
    pub app_name: String,
    pub folder: PathBuf,
    pub clip_count: usize,
    pub total_bytes: u64,
    #[serde(default)]
    pub clips: Vec<ExternalClipPreview>,
}

fn is_generic_import_folder(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty()
        || matches!(
            lower.as_str(),
            "videos"
                | "clips"
                | "captures"
                | "recordings"
                | "nvidia"
                | "medal"
                | "outplayed"
                | "steelseries"
                | "obs"
                | "obs studio"
                | "rewind"
                | "rewindclips"
                | "games"
                | "temp"
                | "export"
                | "exports"
                | "imported"
        )
    {
        return true;
    }
    lower
        .chars()
        .all(|c| c.is_ascii_digit() || c == '-' || c == '_' || c == '.')
}

pub fn infer_import_game(file: &Path, src_root: &Path) -> String {
    if let Ok(rel) = file.strip_prefix(src_root) {
        let parents: Vec<String> = rel
            .parent()
            .into_iter()
            .flat_map(|p| p.components())
            .filter_map(|c| c.as_os_str().to_str())
            .map(|s| s.trim().to_owned())
            .collect();
        for folder in parents.into_iter().rev() {
            if !is_generic_import_folder(&folder) {
                return folder;
            }
        }
    }
    if let Some(root_name) = src_root.file_name().and_then(|s| s.to_str()) {
        if !is_generic_import_folder(root_name) {
            return root_name.trim().to_owned();
        }
    }
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    const KNOWN_GAMES: &[(&[&str], &str)] = &[
        (&["fortnite"], "Fortnite"),
        (&["valorant"], "Valorant"),
        (&["counter-strike 2", "counter strike 2", "cs2", "csgo"], "Counter-Strike 2"),
        (&["minecraft"], "Minecraft"),
        (&["roblox"], "Roblox"),
        (&["apex legends", "apex"], "Apex Legends"),
        (&["league of legends"], "League of Legends"),
        (&["overwatch"], "Overwatch 2"),
        (&["rocket league"], "Rocket League"),
        (&["warzone", "call of duty", "mw3", "bo6"], "Call of Duty"),
        (&["grand theft auto", "gtav", "gta v", "gta5"], "Grand Theft Auto V"),
        (&["rainbow six", "r6siege"], "Rainbow Six Siege"),
        (&["tarkov"], "Escape from Tarkov"),
        (&["marvel rivals"], "Marvel Rivals"),
        (&["deadlock"], "Deadlock"),
        (&["elden ring"], "Elden Ring"),
        (&["pubg"], "PUBG"),
        (&["rust"], "Rust"),
        (&["rob run"], "ROB RUN"),
    ];
    for (needles, canonical) in KNOWN_GAMES {
        if needles.iter().any(|n| stem.contains(n)) {
            return (*canonical).to_owned();
        }
    }
    "Imported".to_owned()
}

pub fn inspect_clip_folder(app_name: &str, folder: &Path) -> Option<ExternalClipSource> {
    if !folder.is_dir() {
        return None;
    }
    let files = scan_media_files(folder);
    if files.is_empty() {
        return None;
    }
    let mut total_bytes = 0_u64;
    let mut clips = Vec::with_capacity(files.len());
    for p in &files {
        let size_bytes = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        total_bytes = total_bytes.saturating_add(size_bytes);
        let file_name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("clip")
            .to_owned();
        let target_game = infer_import_game(p, folder);
        clips.push(ExternalClipPreview {
            file_name,
            target_game,
            size_bytes,
        });
    }
    Some(ExternalClipSource {
        app_name: app_name.to_owned(),
        folder: folder.to_path_buf(),
        clip_count: files.len(),
        total_bytes,
        clips,
    })
}

fn read_shadowplay_folder() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\NVIDIA Corporation\Global\ShadowPlay\NVSPCAPS",
            "/v",
            "DefaultPathW",
        ])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        if let Some(idx) = line.find("REG_SZ") {
            let val = line[idx + 6..].trim();
            if !val.is_empty() {
                return Some(PathBuf::from(val));
            }
        }
    }
    None
}

fn read_obs_record_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(appdata) = std::env::var("APPDATA") else {
        return out;
    };
    let profiles_dir = PathBuf::from(appdata).join("obs-studio").join("basic").join("profiles");
    let Ok(entries) = fs::read_dir(profiles_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let ini = entry.path().join("basic.ini");
        if let Ok(text) = fs::read_to_string(&ini) {
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("RecFilePath=") {
                    let trimmed = rest.trim();
                    if !trimmed.is_empty() {
                        out.push(PathBuf::from(trimmed));
                    }
                }
            }
        }
    }
    out
}

pub fn scan_external_clip_sources(rewind_clips_root: &Path) -> Vec<ExternalClipSource> {
    let mut candidates: Vec<(&str, PathBuf)> = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let vids = PathBuf::from(profile).join("Videos");
        candidates.push(("Medal.tv", vids.join("Medal")));
        candidates.push(("NVIDIA ShadowPlay", vids.join("NVIDIA")));
        candidates.push(("SteelSeries Moments", vids.join("SteelSeries")));
        candidates.push(("Outplayed", vids.join("Overwolf").join("Outplayed")));
        candidates.push(("Xbox Game Bar", vids.join("Captures")));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(("Medal.tv", PathBuf::from(local).join("Medal").join("Clips")));
    }
    if let Some(sp) = read_shadowplay_folder() {
        candidates.push(("NVIDIA ShadowPlay", sp));
    }
    for obs_dir in read_obs_record_folders() {
        candidates.push(("OBS Studio", obs_dir));
    }

    let rewind_norm = fs::canonicalize(rewind_clips_root)
        .unwrap_or_else(|_| rewind_clips_root.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    for (app, path) in candidates {
        let norm = fs::canonicalize(&path)
            .unwrap_or_else(|_| path.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if norm == rewind_norm || !seen.insert(norm) {
            continue;
        }
        if let Some(src) = inspect_clip_folder(app, &path) {
            found.push(src);
        }
    }
    found
}

pub fn import_external_clips(
    sources: &[PathBuf],
    clips_root: &Path,
    move_files: bool,
) -> Result<(usize, usize), String> {
    fs::create_dir_all(clips_root).map_err(|e| format!("Failed to create clips folder: {e}"))?;
    let clips_norm = fs::canonicalize(clips_root)
        .unwrap_or_else(|_| clips_root.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut imported = 0_usize;
    let mut skipped = 0_usize;

    for src_root in sources {
        if !src_root.is_dir() {
            continue;
        }
        let src_norm = fs::canonicalize(src_root)
            .unwrap_or_else(|_| src_root.to_path_buf())
            .to_string_lossy()
            .to_ascii_lowercase();
        if src_norm == clips_norm
            || src_norm.starts_with(&format!("{clips_norm}\\"))
            || src_norm.starts_with(&format!("{clips_norm}/"))
        {
            continue;
        }
        let files = scan_media_files(src_root);
        for file in files {
            let Some(file_name) = file.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let src_len = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            if src_len == 0 {
                skipped += 1;
                continue;
            }
            let game = infer_import_game(&file, src_root);
            let dest_dir = clips_root.join(sanitize_filename(&game));
            if fs::create_dir_all(&dest_dir).is_err() {
                skipped += 1;
                continue;
            }

            let mut dest = dest_dir.join(file_name);
            if dest.exists() {
                let dst_len = fs::metadata(&dest).map(|m| m.len()).unwrap_or(u64::MAX);
                if dst_len == src_len {
                    skipped += 1;
                    continue;
                }
                let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
                let ext = file.extension().and_then(|s| s.to_str()).unwrap_or("mp4");
                let mut n = 1_u32;
                loop {
                    let cand = dest_dir.join(format!("{stem}_imported_{n}.{ext}"));
                    if !cand.exists() {
                        dest = cand;
                        break;
                    }
                    n += 1;
                }
            }

            let ok = if move_files {
                if fs::rename(&file, &dest).is_ok() {
                    true
                } else if fs::copy(&file, &dest).is_ok() {
                    let _ = fs::remove_file(&file);
                    true
                } else {
                    false
                }
            } else {
                fs::copy(&file, &dest).is_ok()
            };
            if ok {
                imported += 1;
            } else {
                skipped += 1;
            }
        }
    }
    Ok((imported, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_library_rename_soft_delete_undo_and_quota_prune() {
        let dir = std::env::temp_dir().join("rewind_lib_test");
        let db_dir = std::env::temp_dir().join("rewind_lib_test_db");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&db_dir);
        fs::create_dir_all(&dir).unwrap();
        let db = ClipLibrary::open(&db_dir.join("clips.db")).unwrap();

        let f1 = dir.join("clip1.mp4");
        let f2 = dir.join("clip2.mp4");
        fs::write(&f1, vec![0_u8; 4096]).unwrap();
        fs::write(&f2, vec![0_u8; 4096]).unwrap();

        let _r1 = db
            .register_clip(&f1, &dir, "Old Clip", "Valorant", 30.0, 1920, 1080, 60, "HEVC", 100)
            .unwrap();
        let r2 = db
            .register_clip(&f2, &dir, "Fav Clip", "CS2", 15.0, 1920, 1080, 60, "HEVC", 200)
            .unwrap();

        assert!(db.toggle_favorite(r2.id).unwrap());
        assert_eq!(total_disk_usage_bytes(&dir), 8192);

        let pruned = db.enforce_quota(&dir, 5000, true).unwrap();
        assert_eq!(pruned, 1);
        assert!(!f1.exists());
        assert!(f2.exists());

        let renamed = db.rename_clip(r2.id, "Renamed Clutch").unwrap();
        assert_eq!(renamed.title, "Renamed Clutch");
        assert!(Path::new(&renamed.file_path).exists());

        let case_renamed = db.rename_clip(r2.id, "renamed clutch").unwrap();
        assert_eq!(case_renamed.title, "renamed clutch");
        assert!(case_renamed.file_path.ends_with("renamed clutch.mp4"));
        assert!(Path::new(&case_renamed.file_path).exists());
        assert_eq!(sanitize_filename("CON"), "CON_clip");
        assert_eq!(sanitize_filename("aux.mp4"), "aux.mp4_clip");

        db.soft_delete_clip(r2.id, 1000).unwrap();
        assert!(db.list_active_clips().unwrap().is_empty());
        db.undo_delete_clip(r2.id).unwrap();
        assert_eq!(db.list_active_clips().unwrap().len(), 1);

        drop(db);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&db_dir);
    }

    #[test]
    fn imports_external_clips_copy_move_and_skips_duplicates() {
        let root = std::env::temp_dir().join("rewind_ext_import_test");
        let _ = fs::remove_dir_all(&root);
        let src_medal = root.join("Medal").join("Valorant");
        let dst_clips = root.join("RewindClips");
        fs::create_dir_all(&src_medal).unwrap();

        let clip = src_medal.join("ace.mp4");
        fs::write(&clip, vec![1_u8; 2048]).unwrap();

        let (imp1, skip1) =
            import_external_clips(&[root.join("Medal")], &dst_clips, false).unwrap();
        assert_eq!((imp1, skip1), (1, 0));
        assert!(clip.exists());
        assert!(dst_clips.join("Valorant").join("ace.mp4").exists());

        let (imp2, skip2) =
            import_external_clips(&[root.join("Medal")], &dst_clips, false).unwrap();
        assert_eq!((imp2, skip2), (0, 1));

        let clip2 = src_medal.join("clutch.mkv");
        fs::write(&clip2, vec![2_u8; 1024]).unwrap();
        let (imp3, skip3) =
            import_external_clips(&[root.join("Medal")], &dst_clips, true).unwrap();
        assert_eq!((imp3, skip3), (1, 1));
        assert!(!clip2.exists());
        assert!(dst_clips.join("Valorant").join("clutch.mkv").exists());

        let flat_obs = root.join("OBS");
        fs::create_dir_all(&flat_obs).unwrap();
        let fn_clip = flat_obs.join("Fortnite 2026-11-28 clutch.mp4");
        fs::write(&fn_clip, vec![3_u8; 512]).unwrap();
        let (imp4, skip4) = import_external_clips(&[flat_obs], &dst_clips, false).unwrap();
        assert_eq!((imp4, skip4), (1, 0));
        assert!(dst_clips
            .join("Fortnite")
            .join("Fortnite 2026-11-28 clutch.mp4")
            .exists());

        let zero_clip = root.join("Medal").join("empty.mp4");
        fs::write(&zero_clip, b"").unwrap();
        let (imp5, skip5) = import_external_clips(
            &[dst_clips.clone(), dst_clips.join("Fortnite"), root.join("Medal")],
            &dst_clips,
            false,
        )
        .unwrap();
        assert_eq!(imp5, 0);
        assert!(skip5 >= 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_folder_preserves_db_when_clips_root_unreachable() {
        let root = std::env::temp_dir().join("rewind_sync_unreachable_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let db = ClipLibrary::open(&root.join("clips.db")).unwrap();

        let clip = root.join("sample.mp4");
        fs::write(&clip, vec![0_u8; 1024]).unwrap();
        db.register_clip(&clip, &root, "Sample", "Fortnite", 10.0, 1920, 1080, 60, "HEVC", 100)
            .unwrap();
        assert_eq!(db.list_active_clips().unwrap().len(), 1);

        let blocking_file = root.join("not_a_dir");
        fs::write(&blocking_file, b"x").unwrap();
        db.sync_folder(&blocking_file).unwrap();
        assert_eq!(
            db.list_active_clips().unwrap().len(),
            1,
            "sync_folder must not wipe DB rows when clips_root is unreachable"
        );

        drop(db);
        let _ = fs::remove_dir_all(&root);
    }
}
