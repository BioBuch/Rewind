use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::config::{is_inside_exports, reserved_exports_dir};
use crate::player::extract_mp4_thumbnail_jpg;
use crate::remuxer::probe_mp4_metadata;
use crate::win_ffi::unix_now_secs;

const CLIP_COLUMNS: &str = "id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec, size_bytes, created_at_unix, favorite, collection, auto_clip, event_label, markers_json, cloud_provider, cloud_remote_id, cloud_url, cloud_uploaded_unix, cloud_local_deleted";

pub const MAX_CLIP_MARKERS: usize = 200;
const MAX_MARKER_LABEL_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClipMarkerKind {
    #[default]
    Manual,
    Kill,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClipMarker {
    pub time_secs: f32,
    pub label: String,
    #[serde(default)]
    pub kind: ClipMarkerKind,
}

pub fn clean_markers(markers: Vec<ClipMarker>, duration_secs: f32) -> Result<Vec<ClipMarker>, String> {
    if markers.len() > MAX_CLIP_MARKERS {
        return Err(format!("A clip can have {MAX_CLIP_MARKERS} markers at most"));
    }
    if markers.iter().any(|m| !m.time_secs.is_finite()) {
        return Err("A marker has no valid time".to_owned());
    }
    let end = if duration_secs > 0.0 { duration_secs } else { f32::MAX };
    let mut markers: Vec<ClipMarker> = markers
        .into_iter()
        .map(|m| ClipMarker {
            time_secs: m.time_secs.clamp(0.0, end),
            label: m
                .label
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_MARKER_LABEL_CHARS)
                .collect(),
            kind: m.kind,
        })
        .collect();
    markers.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    Ok(markers)
}

pub fn markers_after_edit(markers: &[ClipMarker], kept: &[(f32, f32)], speed: f32) -> Vec<ClipMarker> {
    let speed = crate::stretch::clip_speed(speed);
    markers
        .iter()
        .filter(|m| m.kind == ClipMarkerKind::Manual)
        .filter_map(|m| {
            let mut before = 0.0;
            for &(from, to) in kept {
                if (from..=to).contains(&m.time_secs) {
                    return Some(ClipMarker {
                        time_secs: (before + m.time_secs - from) / speed,
                        ..m.clone()
                    });
                }
                before += to - from;
            }
            None
        })
        .collect()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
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
    #[serde(default)]
    pub auto_clip: bool,
    #[serde(default)]
    pub event_label: Option<String>,
    #[serde(default)]
    pub markers: Vec<ClipMarker>,
    #[serde(default)]
    pub cloud_provider: Option<String>,
    #[serde(default)]
    pub cloud_remote_id: Option<String>,
    #[serde(default)]
    pub cloud_url: Option<String>,
    #[serde(default)]
    pub cloud_uploaded_unix: Option<i64>,
    #[serde(default)]
    pub cloud_local_deleted: bool,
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
            "unknown".to_owned()
        }
    }

    pub fn duration_str(&self) -> String {
        let total = self.duration_secs.max(0.0) as u32;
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

static RESERVED: Mutex<BTreeSet<(String, i64)>> = Mutex::new(BTreeSet::new());

pub struct Reservation((String, i64));

impl Drop for Reservation {
    fn drop(&mut self) {
        RESERVED.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

#[derive(Default)]
struct FoundClips {
    present: Vec<ClipRecord>,
    missing: Vec<ClipRecord>,
    deleted: Vec<ClipRecord>,
}

impl FoundClips {
    fn all_missing(&self) -> bool {
        self.present.is_empty() && self.missing.len() >= 5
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
            "PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;
            CREATE TABLE IF NOT EXISTS clips (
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
            );
            CREATE INDEX IF NOT EXISTS idx_clips_active_created
                ON clips(deleted_at_unix, created_at_unix DESC, id DESC);
            CREATE INDEX IF NOT EXISTS idx_clips_prune
                ON clips(deleted_at_unix, favorite, created_at_unix ASC, id ASC);",
        )
        .map_err(|e| format!("init schema: {e}"))?;
        for stmt in [
            "ALTER TABLE clips ADD COLUMN auto_clip INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE clips ADD COLUMN event_label TEXT",
            "ALTER TABLE clips ADD COLUMN markers_json TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE clips ADD COLUMN cloud_provider TEXT",
            "ALTER TABLE clips ADD COLUMN cloud_remote_id TEXT",
            "ALTER TABLE clips ADD COLUMN cloud_url TEXT",
            "ALTER TABLE clips ADD COLUMN cloud_uploaded_unix INTEGER",
            "ALTER TABLE clips ADD COLUMN cloud_local_deleted INTEGER NOT NULL DEFAULT 0",
        ] {
            if let Err(e) = conn.execute(stmt, []) {
                if !e.to_string().to_ascii_lowercase().contains("duplicate column") {
                    return Err(format!("migrate schema: {e}"));
                }
            }
        }
        if let Err(e) = clear_sheared_thumbs(&conn) {
            crate::log::warn("library", &format!("old thumbnails kept for now: {e}"));
        }
        Ok(Self { conn })
    }

#[allow(clippy::too_many_arguments)]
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
        self.register_clip_with_meta(
            file_path,
            clips_root,
            title,
            game,
            duration_secs,
            width,
            height,
            fps,
            codec,
            created_at_unix,
            false,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_clip_with_meta(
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
        auto_clip: bool,
        event_label: Option<&str>,
    ) -> Result<ClipRecord, String> {
        self.register_clip_with_meta_inner(
            file_path,
            clips_root,
            title,
            game,
            duration_secs,
            width,
            height,
            fps,
            codec,
            created_at_unix,
            auto_clip,
            event_label,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_clip_with_meta_fast(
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
        auto_clip: bool,
        event_label: Option<&str>,
    ) -> Result<ClipRecord, String> {
        self.register_clip_with_meta_inner(
            file_path,
            clips_root,
            title,
            game,
            duration_secs,
            width,
            height,
            fps,
            codec,
            created_at_unix,
            auto_clip,
            event_label,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn register_clip_with_meta_inner(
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
        auto_clip: bool,
        event_label: Option<&str>,
        generate_thumb_sync: bool,
    ) -> Result<ClipRecord, String> {
        let size_bytes = fs::metadata(file_path).map(|m| m.len()).unwrap_or(0);
        let thumb_path = thumb_path_for(clips_root, file_path);
        if let Some(parent) = thumb_path.parent() {
            let _ = fs::create_dir_all(parent);
            crate::win_ffi::hide_path(parent);
        }
        if generate_thumb_sync && !thumb_path.exists() {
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
                    size_bytes, created_at_unix, favorite, collection, deleted_at_unix, auto_clip, event_label
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, NULL, NULL, ?12, ?13)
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
                    deleted_at_unix = NULL,
                    auto_clip = excluded.auto_clip,
                    event_label = excluded.event_label,
                    cloud_provider = NULL,
                    cloud_remote_id = NULL,
                    cloud_url = NULL,
                    cloud_uploaded_unix = NULL,
                    cloud_local_deleted = 0",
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
                    if auto_clip { 1i64 } else { 0i64 },
                    event_label,
                ],
            )
            .map_err(|e| format!("insert clip: {e}"))?;

        self.get_by_path(&fp_str)?
            .ok_or_else(|| "Failed to retrieve inserted clip".to_owned())
    }

    pub fn set_clip_thumb_path(&self, clip_id: i64, thumb_path: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET thumb_path = ?1 WHERE id = ?2",
                params![thumb_path, clip_id],
            )
            .map(|_| ())
            .map_err(|e| format!("update clip thumb: {e}"))
    }

    pub fn set_clip_markers(&self, clip_id: i64, markers: Vec<ClipMarker>) -> Result<(), String> {
        let rec = self.get_by_id(clip_id)?.ok_or_else(|| "Clip not found".to_owned())?;
        let markers = clean_markers(markers, rec.duration_secs)?;
        let json = if markers.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&markers).map_err(|e| e.to_string())?
        };
        self.conn
            .execute(
                "UPDATE clips SET markers_json = ?1 WHERE id = ?2",
                params![json, clip_id],
            )
            .map(|_| ())
            .map_err(|e| format!("update clip markers: {e}"))
    }

    pub fn folders_with_clips(&self) -> Vec<PathBuf> {
        let folders: std::collections::BTreeSet<PathBuf> = self
            .list_all_including_deleted()
            .unwrap_or_default()
            .iter()
            .flat_map(|rec| Path::new(&rec.file_path).ancestors().skip(1).take(2))
            .map(Path::to_path_buf)
            .collect();
        folders.into_iter().collect()
    }

    pub fn prune_missing_clips(&self, clips_root: &Path) -> Result<usize, String> {
        if !clips_root.is_dir() {
            return Ok(0);
        }
        let existing = self.list_all_including_deleted()?;
        let (deleted, _) = self.prune_missing_from(clips_root, existing, None)?;
        Ok(deleted)
    }

    pub fn prune_missing_clips_confirmed(
        &self,
        clips_root: &Path,
        prev_missing: &mut std::collections::HashSet<i64>,
    ) -> Result<usize, String> {
        if !clips_root.is_dir() {
            return Ok(0);
        }
        let existing = self.list_all_including_deleted()?;
        let (deleted, _) = self.prune_missing_from(clips_root, existing, Some(prev_missing))?;
        Ok(deleted)
    }

    pub fn all_clips_missing_count(&self, clips_root: &Path) -> usize {
        if !clips_root.is_dir() {
            return 0;
        }
        let found = self.list_all_including_deleted().map(|all| self.look_for_files(clips_root, all));
        found.ok().filter(FoundClips::all_missing).map_or(0, |f| f.missing.len())
    }

    pub fn prune_all_missing_clips(&self, clips_root: &Path) -> Result<usize, String> {
        if !clips_root.is_dir() {
            return Err(format!("Clips folder unavailable: {}", clips_root.display()));
        }
        let found = self.look_for_files(clips_root, self.list_all_including_deleted()?);
        Ok(found.missing.iter().filter(|rec| self.remove_missing(rec)).count())
    }

    fn remove_missing(&self, rec: &ClipRecord) -> bool {
        let Some(_held) = self.reserve(rec.id) else {
            return false;
        };
        let removed = self.conn.execute(
            "DELETE FROM clips WHERE id = ?1 AND file_path = ?2 AND cloud_local_deleted = 0 AND deleted_at_unix IS NULL",
            params![rec.id, rec.file_path],
        );
        let removed = removed.is_ok_and(|rows| rows > 0);
        if removed && !rec.thumb_path.is_empty() {
            let _ = fs::remove_file(&rec.thumb_path);
        }
        removed
    }

    fn look_for_files(&self, clips_root: &Path, existing: Vec<ClipRecord>) -> FoundClips {
        let strip_verbatim = |s: &str| -> String {
            let norm = s.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
            if let Some(rest) = norm.strip_prefix(r"\\?\unc\") {
                format!(r"\\{rest}")
            } else if let Some(rest) = norm.strip_prefix(r"\\?\") {
                rest.to_owned()
            } else {
                norm
            }
        };
        let root_norm = strip_verbatim(&clips_root.to_string_lossy());
        let is_under_root = |p: &str| -> bool {
            let norm = strip_verbatim(p);
            norm == root_norm || norm.starts_with(&format!("{root_norm}\\"))
        };
        let soft_deleted_ids: std::collections::HashSet<i64> = self
            .conn
            .prepare("SELECT id FROM clips WHERE deleted_at_unix IS NOT NULL")
            .and_then(|mut s| {
                let rows = s.query_map([], |r| r.get::<_, i64>(0))?;
                Ok(rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default();
        let mut found = FoundClips::default();
        for rec in existing {
            if !is_under_root(&rec.file_path) {
                continue;
            }
            if !Path::new(&rec.file_path).exists() {
                if soft_deleted_ids.contains(&rec.id) {
                    found.deleted.push(rec);
                } else if !rec.cloud_local_deleted {
                    found.missing.push(rec);
                }
            } else {
                found.present.push(rec);
            }
        }
        found
    }

    fn prune_missing_from(
        &self,
        clips_root: &Path,
        existing: Vec<ClipRecord>,
        prev_missing: Option<&mut std::collections::HashSet<i64>>,
    ) -> Result<(usize, Vec<ClipRecord>), String> {
        let found = self.look_for_files(clips_root, existing);
        if found.all_missing() {
            return Err(format!(
                "Sync aborted: {} of {} clips missing under {} (drive unmounted or moved?)",
                found.missing.len(),
                found.missing.len(),
                clips_root.display()
            ));
        }
        let confirmed: Vec<ClipRecord> = if let Some(prev) = prev_missing {
            let current_ids: std::collections::HashSet<i64> =
                found.missing.iter().map(|rec| rec.id).collect();
            let confirmed: Vec<ClipRecord> =
                found.missing.into_iter().filter(|rec| prev.contains(&rec.id)).collect();
            *prev = current_ids;
            for rec in &confirmed {
                prev.remove(&rec.id);
            }
            confirmed
        } else {
            found.missing
        };
        let missing = confirmed.iter().filter(|rec| self.remove_missing(rec)).count();
        let deleted = missing + found.deleted.len();
        for rec in found.deleted {
            if !rec.thumb_path.is_empty() {
                let _ = fs::remove_file(&rec.thumb_path);
            }
            let _ = self
                .conn
                .execute("DELETE FROM clips WHERE id = ?1", params![rec.id]);
        }
        Ok((deleted, found.present))
    }

    pub fn sync_folder(&self, clips_root: &Path) -> Result<(), String> {
        if !clips_root.is_dir() {
            return Err(format!("Clips folder unavailable: {}", clips_root.display()));
        }
        let thumb_dir = clips_root.join(".thumbnails");
        if thumb_dir.exists() {
            crate::win_ffi::hide_path(&thumb_dir);
        }
        let existing = self.list_all_including_deleted()?;
        let mut prune_err: Option<String> = None;
        let present_rows = match self.prune_missing_from(clips_root, existing, None) {
            Ok((_, present)) => present,
            Err(e) => {
                crate::log::warn("library", &format!("prune skipped: {e}"));
                prune_err = Some(e);
                Vec::new()
            }
        };
        for rec in present_rows.iter().filter(|rec| rec.cloud_local_deleted) {
            let _ = self.conn.execute(
                "UPDATE clips SET cloud_local_deleted = 0, cloud_uploaded_unix = ?1 WHERE id = ?2",
                params![unix_now_secs(), rec.id],
            );
        }
        for rec in &present_rows {
            if rec.duration_secs <= 0.0
                || rec.width == 0
                || rec.codec.is_empty()
                || rec.codec == "UNKNOWN"
                || (rec.size_bytes > 2_000_000 && rec.duration_secs < 1.5)
            {
                let p = Path::new(&rec.file_path);
                if !p.is_file() {
                    continue;
                }
                let is_mp4 = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
                if !is_mp4 {
                    continue;
                }
                let size_bytes = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                match probe_mp4_metadata(p) {
                    Ok(m) => {
                        let _ = self.update_clip_after_edit(
                            rec.id,
                            m.duration_secs,
                            m.width,
                            m.height,
                            m.fps,
                            &m.codec,
                            size_bytes,
                        );
                        if rec.thumb_path.is_empty() || !Path::new(&rec.thumb_path).exists() {
                            let tp = thumb_path_for(clips_root, p);
                            let seek = (m.duration_secs * 0.15).clamp(0.2, 0.5);
                            if extract_mp4_thumbnail_jpg(p, &tp, seek).is_ok() {
                                let _ = self.conn.execute(
                                    "UPDATE clips SET thumb_path = ?1 WHERE id = ?2",
                                    params![tp.to_string_lossy().into_owned(), rec.id],
                                );
                            }
                        }
                    }
                    Err(e) => warn_probe_once(&rec.file_path, size_bytes, &e),
                }
            }
        }
        for rec in &present_rows {
            if rec.thumb_path.is_empty() || !Path::new(&rec.thumb_path).exists() {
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
        let mut registered_new = 0_usize;
        for file in disk_files {
            let fp_str = file.to_string_lossy().into_owned();
            if self.get_by_path(&fp_str)?.is_some() {
                continue;
            }
            let meta_fs = fs::metadata(&file).ok();
            let size_bytes = meta_fs.as_ref().map(|m| m.len()).unwrap_or(0);
            let ext_upper = file
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_uppercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "UNKNOWN".to_owned());
            let (dur, w, h, fps, codec) = if ext_upper == "MP4" {
                match probe_mp4_metadata(&file) {
                    Ok(m) => (m.duration_secs, m.width, m.height, m.fps, m.codec),
                    Err(e) => {
                        warn_probe_once(&fp_str, size_bytes, &e);
                        (0.0, 0, 0, 0, ext_upper)
                    }
                }
            } else {
                (0.0, 0, 0, 0, ext_upper)
            };
            let title = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Captured Clip")
                .to_owned();
            let game = infer_game_from_path(&file, clips_root);
            let created = meta_fs
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or_else(unix_now_secs);

            if self
                .register_clip(&file, clips_root, &title, &game, dur, w, h, fps, &codec, created)
                .is_ok()
            {
                registered_new += 1;
            }
        }
        self.prune_orphan_thumbnails(clips_root)?;
        if let Some(e) = prune_err {
            if registered_new == 0 {
                return Err(e);
            }
        }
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
        let sql = format!(
            "SELECT {CLIP_COLUMNS} FROM clips WHERE deleted_at_unix IS NULL ORDER BY created_at_unix DESC, id DESC"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_clip)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for rec in rows.flatten() {
            out.push(rec);
        }
        Ok(out)
    }

    fn list_all_including_deleted(&self) -> Result<Vec<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {CLIP_COLUMNS} FROM clips"))
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], row_to_clip).map_err(|e| e.to_string())?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn get_by_id(&self, id: i64) -> Result<Option<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {CLIP_COLUMNS} FROM clips WHERE id = ?1"))
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query_map(params![id], row_to_clip).map_err(|e| e.to_string())?;
        Ok(rows.next().and_then(Result::ok))
    }

    fn get_by_path(&self, fp: &str) -> Result<Option<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {CLIP_COLUMNS} FROM clips WHERE file_path = ?1"))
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
        if rec.cloud_local_deleted && !old_path.exists() {
            self.conn
                .execute("UPDATE clips SET title = ?1 WHERE id = ?2", params![clean_title, id])
                .map_err(|e| e.to_string())?;
            return Ok(ClipRecord { title: clean_title.to_owned(), ..rec });
        }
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
            let taken = |path: &Path| {
                path.exists() || self.get_by_path(&path.to_string_lossy()).is_ok_and(|c| c.is_some())
            };
            if !same_ci && taken(&new_path) {
                let folder = old_path.parent().unwrap_or_else(|| Path::new("."));
                new_path = folder.join(format!("{safe_stem}_{id}.{ext}"));
                let mut n = 2_u32;
                while new_path != old_path && taken(&new_path) {
                    new_path = folder.join(format!("{safe_stem}_{id}_{n}.{ext}"));
                    n += 1;
                }
            }
            fs::rename(old_path, &new_path).map_err(|e| format!("rename file: {e}"))?;
        }

        let mut new_thumb_str = rec.thumb_path.clone();
        let mut renamed_thumb_from_to: Option<(PathBuf, PathBuf)> = None;
        if new_path != old_path && !rec.thumb_path.is_empty() {
            let old_thumb = Path::new(&rec.thumb_path);
            if let Some(root) = old_thumb.parent().and_then(|p| p.parent()) {
                let candidate = thumb_path_for(root, &new_path);
                if old_thumb.exists()
                    && candidate != old_thumb
                    && fs::rename(old_thumb, &candidate).is_ok()
                {
                    renamed_thumb_from_to = Some((old_thumb.to_path_buf(), candidate.clone()));
                }
                new_thumb_str = candidate.to_string_lossy().into_owned();
            }
        }

        let new_fp_str = new_path.to_string_lossy().into_owned();
        if let Err(e) = self.conn.execute(
            "UPDATE clips SET title = ?1, file_path = ?2, thumb_path = ?3 WHERE id = ?4",
            params![clean_title, new_fp_str, new_thumb_str, id],
        ) {
            if new_path != old_path {
                let _ = fs::rename(&new_path, old_path);
            }
            if let Some((old_t, new_t)) = renamed_thumb_from_to {
                let _ = fs::rename(new_t, old_t);
            }
            return Err(e.to_string());
        }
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

    pub fn set_cloud_copy(
        &self,
        id: i64,
        provider: &str,
        remote_id: &str,
        url: &str,
        uploaded_unix: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET cloud_provider = ?1, cloud_remote_id = ?2, cloud_url = ?3,
                 cloud_uploaded_unix = ?4 WHERE id = ?5",
                params![provider, remote_id, url, uploaded_unix, id],
            )
            .map_err(|e| e.to_string())
            .and_then(|rows| if rows == 1 { Ok(()) } else { Err("Clip not found".to_owned()) })
    }

    pub fn forget_cloud_copy(&self, id: i64, keep_uploaded_time: bool) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET cloud_provider = NULL, cloud_remote_id = NULL, cloud_url = NULL,
                 cloud_uploaded_unix = CASE WHEN ?1 THEN cloud_uploaded_unix END WHERE id = ?2",
                params![keep_uploaded_time, id],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn reserve(&self, id: i64) -> Option<Reservation> {
        let key = (self.conn.path().unwrap_or_default().to_lowercase(), id);
        let mut reserved = RESERVED.lock().unwrap_or_else(|e| e.into_inner());
        reserved.insert(key.clone()).then(|| Reservation(key))
    }

    fn reserve_for_removal(&self, id: i64, file_path: &str, deleted: bool) -> Option<Reservation> {
        let held = self.reserve(id)?;
        let state = if deleted {
            "deleted_at_unix IS NOT NULL"
        } else {
            "deleted_at_unix IS NULL AND favorite = 0 AND cloud_local_deleted = 0"
        };
        let sql = format!("SELECT COUNT(*) FROM clips WHERE id = ?1 AND file_path = ?2 AND {state}");
        let rows: i64 = self.conn.query_row(&sql, params![id, file_path], |r| r.get(0)).ok()?;
        (rows == 1).then_some(held)
    }

    pub fn begin_local_delete(&self, clip: &ClipRecord) -> Result<bool, String> {
        self.conn
            .execute(
                "UPDATE clips SET cloud_local_deleted = 1 WHERE id = ?1 AND file_path = ?2
                 AND cloud_remote_id = ?3 AND cloud_uploaded_unix = ?4
                 AND favorite = 0 AND deleted_at_unix IS NULL",
                params![clip.id, clip.file_path, clip.cloud_remote_id, clip.cloud_uploaded_unix],
            )
            .map(|rows| rows == 1)
            .map_err(|e| e.to_string())
    }

    pub fn set_cloud_local_deleted(&self, id: i64, deleted: bool) -> Result<(), String> {
        self.conn
            .execute("UPDATE clips SET cloud_local_deleted = ?1 WHERE id = ?2", params![deleted, id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn remove_cloud_only(&self, clip: &ClipRecord) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM clips WHERE id = ?1 AND cloud_local_deleted = 1", params![clip.id])
            .map_err(|e| e.to_string())?;
        if !clip.thumb_path.is_empty() {
            let _ = fs::remove_file(&clip.thumb_path);
        }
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

    pub fn update_clip_file_and_thumb_path(
        &self,
        id: i64,
        file_path: &Path,
        thumb_path: &Path,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET file_path = ?1, thumb_path = ?2 WHERE id = ?3",
                params![
                    file_path.to_string_lossy().as_ref(),
                    thumb_path.to_string_lossy().as_ref(),
                    id
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

#[allow(clippy::too_many_arguments)]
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

        let mut purged = 0_usize;
        for (id, fp, tp) in targets {
            let Some(_held) = self.reserve_for_removal(id, &fp, true) else {
                continue;
            };
            if !remove_clip_and_thumb(&fp, &tp) {
                warn_purge_once(&fp);
                continue;
            }
            let _ = self.conn.execute("DELETE FROM clips WHERE id = ?1", params![id]);
            purged += 1;
        }
        Ok(purged)
    }

    pub fn enforce_quota(
        &self,
        clips_root: &Path,
        max_storage_bytes: u64,
        auto_delete_oldest: bool,
        exclude_id: Option<i64>,
    ) -> Result<usize, String> {
        self.enforce_quota_except(
            clips_root,
            max_storage_bytes,
            auto_delete_oldest,
            exclude_id,
            reserved_exports_dir().as_deref(),
        )
    }

    fn enforce_quota_except(
        &self,
        clips_root: &Path,
        max_storage_bytes: u64,
        auto_delete_oldest: bool,
        exclude_id: Option<i64>,
        exports: Option<&Path>,
    ) -> Result<usize, String> {
        if !auto_delete_oldest || max_storage_bytes == 0 {
            return Ok(0);
        }
        invalidate_disk_usage_cache();
        let mut used = total_disk_usage_bytes(clips_root);
        if used <= max_storage_bytes {
            return Ok(0);
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, size_bytes FROM clips
                 WHERE favorite = 0 AND deleted_at_unix IS NULL AND cloud_local_deleted = 0
                 ORDER BY created_at_unix ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        let candidates: Vec<(i64, String, String, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        let strip_verbatim = |s: &str| -> String {
            let norm = s.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
            if let Some(rest) = norm.strip_prefix(r"\\?\unc\") {
                format!(r"\\{rest}")
            } else if let Some(rest) = norm.strip_prefix(r"\\?\") {
                rest.to_owned()
            } else {
                norm
            }
        };
        let root_norm = strip_verbatim(&clips_root.to_string_lossy());
        let mut removed = 0;
        for (id, fp, tp, _db_size) in candidates {
            if used <= max_storage_bytes {
                break;
            }
            if Some(id) == exclude_id {
                continue;
            }
            let fp_norm = strip_verbatim(&fp);
            if fp_norm != root_norm && !fp_norm.starts_with(&format!("{root_norm}\\")) {
                continue;
            }
            if is_inside_exports(Path::new(&fp), exports) {
                continue;
            }
            let Some(_held) = self.reserve_for_removal(id, &fp, false) else {
                continue;
            };
            let disk_bytes = fs::metadata(&fp).map(|m| m.len()).ok();
            if !remove_clip_and_thumb(&fp, &tp) {
                continue;
            }
            let _ = self.conn.execute("DELETE FROM clips WHERE id = ?1", params![id]);
            if let Some(b) = disk_bytes {
                used = used.saturating_sub(b);
            }
            removed += 1;
        }
        if removed > 0 {
            invalidate_disk_usage_cache();
            let _ = total_disk_usage_bytes(clips_root);
        }
        Ok(removed)
    }
}

fn warn_probe_once(path: &str, bytes: u64, err: &str) {
    static WARNED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let key = format!("{path}|{bytes}");
    let lock = WARNED.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if guard.insert(key) {
        crate::log::warn("library", &format!("probe failed: {path} ({bytes} bytes): {err}"));
    }
}

fn warn_purge_once(path: &str) {
    static WARNED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let lock = WARNED.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if guard.insert(path.to_owned()) {
        crate::log::warn("library", &format!("purge skipped (file locked or undeletable): {path}"));
    }
}

fn remove_clip_and_thumb(file_path: &str, thumb_path: &str) -> bool {
    let fp = Path::new(file_path);
    if !fp.exists() {
        if !thumb_path.is_empty() {
            let _ = fs::remove_file(thumb_path);
        }
        return true;
    }
    let del_res = crate::win_ffi::move_to_recycle_bin(fp);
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
        width: u32::try_from(r.get::<_, i64>(6)?)
            .ok()
            .filter(|&v| (16..=16384).contains(&v))
            .unwrap_or(0),
        height: u32::try_from(r.get::<_, i64>(7)?)
            .ok()
            .filter(|&v| (16..=16384).contains(&v))
            .unwrap_or(0),
        fps: u32::try_from(r.get::<_, i64>(8)?)
            .ok()
            .filter(|&v| (1..=480).contains(&v))
            .unwrap_or(0),
        codec: r.get(9)?,
        size_bytes: u64::try_from(r.get::<_, i64>(10)?).unwrap_or(0),
        created_at_unix: r.get(11)?,
        favorite: r.get::<_, i64>(12)? != 0,
        collection: r.get(13)?,
        auto_clip: r.get::<_, i64>(14)? != 0,
        event_label: r.get(15)?,
        markers: serde_json::from_str(&r.get::<_, String>(16)?).unwrap_or_default(),
        cloud_provider: r.get(17)?,
        cloud_remote_id: r.get(18)?,
        cloud_url: r.get(19)?,
        cloud_uploaded_unix: r.get(20)?,
        cloud_local_deleted: r.get::<_, i64>(21)? != 0,
    })
}

pub fn free_disk_space_bytes(path: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide = crate::win_ffi::to_wide_null(&path.to_string_lossy());
    let mut avail = 0_u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut avail),
            None,
            None,
        )
        .is_ok()
    };
    if ok { Some(avail) } else { None }
}

static DISK_SPACE_CACHE: std::sync::OnceLock<
    std::sync::Mutex<Option<(PathBuf, std::time::Instant, Option<u64>)>>,
> = std::sync::OnceLock::new();

pub fn total_disk_space_bytes(path: &Path) -> Option<u64> {
    use std::time::{Duration, Instant};

    let lock = DISK_SPACE_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    {
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_path, at, bytes)) = guard.as_ref() {
            if cached_path == path && at.elapsed() < Duration::from_secs(5) {
                return *bytes;
            }
        }
    }
    let bytes = query_total_disk_space(path);
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((path.to_path_buf(), Instant::now(), bytes));
    bytes
}

fn query_total_disk_space(path: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide = crate::win_ffi::to_wide_null(&path.to_string_lossy());
    let mut total = 0_u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), None, Some(&mut total), None).is_ok()
    };
    if ok && total > 0 { Some(total) } else { None }
}

fn total_disk_usage_bytes_uncached(root: &Path, skip: Option<&Path>) -> u64 {
    let mut sum = 0_u64;
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if is_reparse_point(&p) {
                continue;
            }
            if p.is_dir() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name != ".thumbnails" && !is_inside_exports(&p, skip) {
                    sum += total_disk_usage_bytes_uncached(&p, skip);
                }
            } else if let Ok(meta) = entry.metadata() {
                sum += meta.len();
            }
        }
    }
    sum
}

static DISK_USAGE_CACHE: std::sync::OnceLock<
    std::sync::Mutex<Option<(PathBuf, std::time::Instant, u64)>>,
> = std::sync::OnceLock::new();

pub fn invalidate_disk_usage_cache() {
    if let Some(lock) = DISK_USAGE_CACHE.get() {
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }
}

pub fn total_disk_usage_bytes(root: &Path) -> u64 {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    let lock = DISK_USAGE_CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_root, at, bytes)) = guard.as_ref() {
            if cached_root == root && at.elapsed() < Duration::from_secs(30) {
                return *bytes;
            }
        }
    }
    let sum = total_disk_usage_bytes_uncached(root, reserved_exports_dir().as_deref());
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((root.to_path_buf(), Instant::now(), sum));
    sum
}

fn is_reparse_point(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    match fs::symlink_metadata(p) {
        Ok(m) => m.file_type().is_symlink() || (m.file_attributes() & 0x0400) != 0,
        Err(_) => false,
    }
}

fn scan_media_files(root: &Path) -> Vec<PathBuf> {
    scan_media_files_except(root, reserved_exports_dir().as_deref())
}

fn scan_media_files_except(root: &Path, skip: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if is_reparse_point(root) || is_inside_exports(root, skip) {
        return out;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if is_reparse_point(&p) {
                continue;
            }
            if p.is_dir() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if !name.starts_with('.') && !is_inside_exports(&p, skip) {
                    out.extend(scan_media_files_except(&p, skip));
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

fn clear_sheared_thumbs(conn: &Connection) -> rusqlite::Result<()> {
    let version = || conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    if version()? >= 1 {
        return Ok(());
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if version()? >= 1 {
        return Ok(());
    }
    let stale: Vec<String> = tx
        .prepare("SELECT thumb_path FROM clips WHERE (width % 16 != 0 OR width = 0) AND thumb_path != ''")?
        .query_map([], |r| r.get(0))?
        .flatten()
        .collect();
    tx.execute("UPDATE clips SET thumb_path = '' WHERE width % 16 != 0 OR width = 0", [])?;
    tx.pragma_update(None, "user_version", 1)?;
    tx.commit()?;
    for thumb in stale {
        let _ = fs::remove_file(thumb);
    }
    Ok(())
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
        .join(format!("{stem}_{hash:08x}_v2.jpg"))
}

pub fn copy_files_into(files: &[PathBuf], dest_dir: &Path) -> (usize, usize) {
    let copied = files
        .iter()
        .filter(|src| {
            let (Some(name), Some(stem)) = (src.file_name(), src.file_stem()) else {
                return false;
            };
            let ext = src.extension().unwrap_or_default().to_string_lossy();
            let mut dest = dest_dir.join(name);
            let mut n = 2_u32;
            while dest.exists() {
                dest = dest_dir.join(format!("{} ({n}).{ext}", stem.to_string_lossy()));
                n += 1;
            }
            fs::copy(src, &dest).is_ok()
        })
        .count();
    (copied, files.len() - copied)
}

pub fn set_database_aside(db_path: &Path, now_unix: i64) -> PathBuf {
    let aside = PathBuf::from(format!("{}.corrupt.{now_unix}", db_path.display()));
    let _ = fs::rename(db_path, &aside);
    for end in ["-wal", "-shm"] {
        let _ = fs::rename(
            format!("{}{end}", db_path.display()),
            format!("{}{end}", aside.display()),
        );
    }
    aside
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
    let out = std::process::Command::new(crate::win_ffi::system_exe("reg.exe"))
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

fn files_have_identical_bytes(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let Ok(fa) = fs::File::open(a) else { return false };
    let Ok(fb) = fs::File::open(b) else { return false };
    let mut ra = std::io::BufReader::with_capacity(64 * 1024, fa);
    let mut rb = std::io::BufReader::with_capacity(64 * 1024, fb);
    let mut ba = [0_u8; 64 * 1024];
    let mut bb = [0_u8; 64 * 1024];
    loop {
        let Ok(na) = ra.read(&mut ba) else { return false };
        let Ok(nb) = rb.read(&mut bb) else { return false };
        if na != nb || ba[..na] != bb[..nb] {
            return false;
        }
        if na == 0 {
            return true;
        }
    }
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
    let mut existing_by_key: std::collections::HashMap<(String, u64), Vec<PathBuf>> =
        std::collections::HashMap::new();
    for p in scan_media_files(clips_root) {
        if let (Some(name), Ok(meta)) = (
            p.file_name().and_then(|s| s.to_str()),
            fs::metadata(&p),
        ) {
            existing_by_key
                .entry((name.to_ascii_lowercase(), meta.len()))
                .or_default()
                .push(p);
        }
    }
    let mut imported = 0_usize;
    let mut skipped = 0_usize;
    let mut dup_skipped = 0_usize;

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
            let key = (file_name.to_ascii_lowercase(), src_len);
            if existing_by_key
                .get(&key)
                .is_some_and(|paths| paths.iter().any(|p| files_have_identical_bytes(&file, p)))
            {
                skipped += 1;
                dup_skipped += 1;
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
                if dst_len == src_len && files_have_identical_bytes(&file, &dest) {
                    skipped += 1;
                    dup_skipped += 1;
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
                existing_by_key.entry(key).or_default().push(dest);
                imported += 1;
            } else {
                skipped += 1;
            }
        }
    }
    if dup_skipped > 0 {
        crate::log::info(
            "library",
            &format!("import skipped {dup_skipped} already-present clip(s)"),
        );
    }
    Ok((imported, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::VideoCodec;
    use crate::ring_buffer::{EncodedPacket, PacketTrack};

    #[test]
    fn exports_inside_the_clips_folder_are_not_clips_and_do_not_use_its_storage() {
        let root = std::env::temp_dir().join(format!("rewind_export_overlap_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let exports = root.join("Rewind Exports");
        fs::create_dir_all(&exports).unwrap();
        fs::write(root.join("clip.mp4"), b"clip").unwrap();
        fs::write(exports.join("ace.mp4"), b"exported").unwrap();
        let typed = root.join("rewind exports");
        assert_eq!(scan_media_files_except(&root, Some(&typed)), [root.join("clip.mp4")]);
        assert_eq!(total_disk_usage_bytes_uncached(&root, Some(&typed)), 4);
        assert!(scan_media_files_except(&exports, Some(&typed)).is_empty());
        assert_eq!(scan_media_files_except(&root, None).len(), 2);
        assert_eq!(total_disk_usage_bytes_uncached(&root, None), 12);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_old_library_gains_cloud_columns_and_keeps_every_clip() {
        let root = std::env::temp_dir().join(format!("rewind_cloud_migrate_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let db = root.join("clips.db");
        let old = Connection::open(&db).unwrap();
        old.execute_batch(
            "CREATE TABLE clips (
                id INTEGER PRIMARY KEY AUTOINCREMENT, file_path TEXT NOT NULL UNIQUE,
                thumb_path TEXT NOT NULL DEFAULT '', title TEXT NOT NULL, game TEXT NOT NULL,
                duration_secs REAL NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL,
                fps INTEGER NOT NULL, codec TEXT NOT NULL, size_bytes INTEGER NOT NULL,
                created_at_unix INTEGER NOT NULL, favorite INTEGER NOT NULL DEFAULT 0, collection TEXT,
                deleted_at_unix INTEGER, auto_clip INTEGER NOT NULL DEFAULT 0, event_label TEXT,
                markers_json TEXT NOT NULL DEFAULT '');
            INSERT INTO clips (file_path, title, game, duration_secs, width, height, fps, codec, size_bytes,
                created_at_unix, favorite, collection, markers_json)
            VALUES ('C:/a.mp4', 'Ace', 'Game', 9.5, 640, 360, 30, 'H264', 77, 8, 1, 'Best',
                '[{\"time_secs\":1.5,\"label\":\"here\"}]');",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let clips = ClipLibrary::open(&db).unwrap().list_active_clips().unwrap();
            assert_eq!(clips.len(), 1);
            let clip = &clips[0];
            assert_eq!((clip.title.as_str(), clip.size_bytes, clip.favorite), ("Ace", 77, true));
            assert_eq!((clip.collection.as_deref(), clip.markers[0].label.as_str()), (Some("Best"), "here"));
            assert!(clip.cloud_url.is_none() && clip.cloud_uploaded_unix.is_none() && !clip.cloud_local_deleted);
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_clip_that_is_only_in_the_cloud_stays_in_the_library() {
        let root = std::env::temp_dir().join(format!("rewind_cloud_only_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let lib = ClipLibrary::open(&root.join("clips.db")).unwrap();
        let add = |name: &str| {
            let path = root.join(format!("{name}.mp4"));
            fs::write(&path, b"clip").unwrap();
            lib.register_clip(&path, &root, name, "Game", 2.0, 640, 360, 30, "H264", 8).unwrap()
        };
        let clips = ["one", "two", "three", "four", "five", "six"].map(add);
        let thumb = root.join(".thumbnails").join("one.jpg");
        fs::write(&thumb, b"picture").unwrap();
        lib.set_clip_thumb_path(clips[0].id, &thumb.to_string_lossy()).unwrap();
        for clip in &clips {
            assert!(!lib.begin_local_delete(clip).unwrap(), "a clip without a cloud copy");
            lib.set_cloud_copy(clip.id, "gdrive", "remote", "https://x/y", 50).unwrap();
            let clip = lib.get_by_id(clip.id).unwrap().unwrap();
            assert!(lib.begin_local_delete(&clip).unwrap());
            fs::remove_file(&clip.file_path).unwrap();
        }
        let mut missing = std::collections::HashSet::new();
        for _ in 0..3 {
            assert_eq!(lib.prune_missing_clips_confirmed(&root, &mut missing), Ok(0));
            lib.sync_folder(&root).unwrap();
        }
        assert_eq!(lib.enforce_quota_except(&root, 1, true, None, None), Ok(0));
        assert_eq!(lib.list_active_clips().unwrap().len(), 6);
        assert!(thumb.exists());

        assert_eq!(lib.rename_clip(clips[0].id, "Best ace").unwrap().title, "Best ace");
        let new = add("new");
        let renamed = lib.rename_clip(new.id, "two").unwrap();
        assert!(Path::new(&renamed.file_path).exists() && renamed.file_path != clips[1].file_path);

        fs::write(&clips[2].file_path, b"clip").unwrap();
        lib.sync_folder(&root).unwrap();
        let back = lib.get_by_id(clips[2].id).unwrap().unwrap();
        assert!(!back.cloud_local_deleted && back.cloud_uploaded_unix > Some(50));
        let again = add("four");
        assert!(again.id == clips[3].id && again.cloud_url.is_none() && !again.cloud_local_deleted);
        lib.soft_delete_clip(clips[4].id, 1).unwrap();
        assert_eq!(lib.purge_expired_deletes(100, 0), Ok(1));
        drop(lib);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_emptied_clips_folder_is_reported_and_only_cleaned_up_when_asked() {
        let root = std::env::temp_dir().join(format!("rewind_emptied_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let folder = root.join("clips");
        fs::create_dir_all(&folder).unwrap();
        let lib = ClipLibrary::open(&root.join("clips.db")).unwrap();
        let add = |name: &str| {
            let path = folder.join(format!("{name}.mp4"));
            fs::write(&path, b"clip").unwrap();
            lib.register_clip(&path, &folder, name, "Game", 2.0, 640, 360, 30, "H264", 8).unwrap()
        };
        let clips = ["one", "two", "three", "four", "five", "six", "cloud"].map(add);
        let cloud = clips[6].id;
        lib.set_cloud_copy(cloud, "gdrive", "remote", "https://x/y", 50).unwrap();
        assert!(lib.begin_local_delete(&lib.get_by_id(cloud).unwrap().unwrap()).unwrap());
        lib.toggle_favorite(clips[1].id).unwrap();
        assert_eq!(lib.all_clips_missing_count(&folder), 0);
        for clip in &clips[1..] {
            fs::remove_file(&clip.file_path).unwrap();
        }
        assert_eq!(lib.all_clips_missing_count(&folder), 0, "one clip is still there");
        fs::remove_file(&clips[0].file_path).unwrap();
        assert_eq!(lib.all_clips_missing_count(&folder), 6);
        assert!(lib.sync_folder(&folder).is_err() && lib.prune_missing_clips(&folder).is_err());
        assert_eq!(lib.list_active_clips().unwrap().len(), 7, "nothing goes away without being asked");

        let away = root.join("unplugged");
        fs::rename(&folder, &away).unwrap();
        assert_eq!(lib.all_clips_missing_count(&folder), 0, "the drive is not there");
        assert!(lib.prune_all_missing_clips(&folder).is_err());
        assert_eq!(lib.list_active_clips().unwrap().len(), 7);
        fs::rename(&away, &folder).unwrap();

        let held = ClipLibrary::open(&root.join("clips.db")).unwrap().reserve(clips[2].id).unwrap();
        assert_eq!(lib.prune_all_missing_clips(&folder), Ok(5));
        let left = || lib.list_active_clips().unwrap().iter().map(|c| c.id).collect::<BTreeSet<_>>();
        assert_eq!(left(), BTreeSet::from([clips[2].id, cloud]));
        drop(held);
        assert_eq!(lib.all_clips_missing_count(&folder), 0);
        let mut stale = clips[2].clone();
        stale.file_path.push('x');
        assert!(!lib.remove_missing(&stale), "the clip was renamed in the meantime");
        assert!(!lib.remove_missing(&clips[6]), "the clip moved to the cloud in the meantime");
        assert_eq!(lib.prune_all_missing_clips(&folder), Ok(1));
        assert_eq!(left(), BTreeSet::from([cloud]));
        drop(lib);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_clip_whose_cloud_copy_is_being_removed_is_not_deleted_from_the_pc() {
        let root = std::env::temp_dir().join(format!("rewind_reserved_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("other.mp4"), b"uses space").unwrap();
        let lib = ClipLibrary::open(&root.join("clips.db")).unwrap();
        let cleaner = ClipLibrary::open(&root.join("clips.db")).unwrap();
        let add = |name: &str| {
            let path = root.join(name);
            lib.register_clip(&path, &root, name, "Game", 2.0, 640, 360, 30, "H264", 8).unwrap()
        };
        let quota = || lib.enforce_quota_except(&root, 1, true, None, None);

        let clip = add("gone 1.mp4");
        let held = cleaner.reserve(clip.id).unwrap();
        assert!(lib.reserve(clip.id).is_none());
        assert_eq!(quota(), Ok(0));
        drop(held);
        assert_eq!(quota(), Ok(1));

        let clip = add("gone 2.mp4");
        lib.soft_delete_clip(clip.id, 1).unwrap();
        let held = cleaner.reserve(clip.id).unwrap();
        assert_eq!(lib.purge_expired_deletes(100, 0), Ok(0));
        drop(held);
        assert_eq!(lib.purge_expired_deletes(100, 0), Ok(1));

        let clip = add("gone 3.mp4");
        let free = |deleted: bool| lib.reserve_for_removal(clip.id, &clip.file_path, deleted).is_some();
        assert!(free(false) && !free(true));
        assert!(lib.reserve_for_removal(clip.id, "renamed.mp4", false).is_none());
        lib.toggle_favorite(clip.id).unwrap();
        assert!(!free(false), "a clip that just became a favorite");
        lib.soft_delete_clip(clip.id, 1).unwrap();
        assert!(free(true));
        assert!(lib.reserve(clip.id).is_some(), "a refused removal keeps the clip reserved");
        drop((lib, cleaner));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_storage_limit_never_deletes_an_export_listed_as_a_clip() {
        let root = std::env::temp_dir().join(format!("rewind_export_quota_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let exports = root.join("Rewind Exports");
        fs::create_dir_all(&exports).unwrap();
        let export = exports.join("ace.mp4");
        fs::write(&export, b"exported").unwrap();
        let lib = ClipLibrary::open(&root.join("clips.db")).unwrap();
        for path in [&export, &root.join("already gone.mp4")] {
            lib.register_clip(path, &root, "Clip", "Game", 2.0, 640, 360, 30, "H264", 8).unwrap();
        }
        assert_eq!(lib.enforce_quota_except(&root, 1, true, None, Some(&exports)).unwrap(), 1);
        assert!(export.exists());
        let left = lib.list_active_clips().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(Path::new(&left[0].file_path), export);
        drop(lib);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn corrupt_mp4_warns_once_mkv_not_unknown_and_import_dedups() {
        let base = std::env::temp_dir().join(format!(
            "rewind_lib_test_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let clips_root = base.join("clips");
        let src_dir = base.join("import_src");
        fs::create_dir_all(&clips_root).expect("mkdir clips");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        let lib = ClipLibrary::open(&base.join("clips.db")).expect("open db");

        let corrupt_mp4 = clips_root.join("corrupt.mp4");
        fs::write(&corrupt_mp4, b"not a valid mp4").expect("write corrupt");
        let mkv = clips_root.join("sample.mkv");
        fs::write(&mkv, b"dummy mkv").expect("write mkv");

        lib.sync_folder(&clips_root).expect("first sync");
        lib.sync_folder(&clips_root).expect("second sync");

        let mkv_rec = lib
            .get_by_path(&mkv.to_string_lossy())
            .expect("get mkv")
            .expect("mkv registered");
        assert_eq!(mkv_rec.codec, "MKV");

        let valid_mp4 = src_dir.join("valid.mp4");
        let pkt = EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 0,
            dts_100ns: 0,
            duration_100ns: 166_667,
            is_idr_keyframe: true,
            data: vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1E, 0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x3C, 0x80, 0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84].into(),
        };
        crate::remuxer::mux_packets_to_mp4(&valid_mp4, &[pkt], 1280, 720, 60, VideoCodec::H264, false, &[])
            .expect("mux valid mp4");

        let (imp1, skip1) = import_external_clips(std::slice::from_ref(&src_dir), &clips_root, false).expect("import 1");
        assert_eq!(imp1, 1);
        assert_eq!(skip1, 0);
        let (imp2, skip2) = import_external_clips(&[src_dir], &clips_root, false).expect("import 2");
        assert_eq!(imp2, 0);
        assert_eq!(skip2, 1);

        lib.sync_folder(&clips_root).expect("sync after import");
        let imported_mp4 = clips_root.join("import_src").join("valid.mp4");
        let valid_rec = lib
            .get_by_path(&imported_mp4.to_string_lossy())
            .expect("get valid")
            .expect("valid registered");
        assert_eq!(valid_rec.width, 1280);
        assert_eq!(valid_rec.codec, "H.264");

        let heal_mp4 = clips_root.join("heal_me.mp4");
        fs::copy(&valid_mp4, &heal_mp4).expect("copy heal mp4");
        let broken = lib
            .register_clip(&heal_mp4, &clips_root, "Heal", "Test", 0.0, 0, 0, 0, "UNKNOWN", 100)
            .expect("register broken");
        assert_eq!(broken.codec, "UNKNOWN");
        lib.sync_folder(&clips_root).expect("sync heal");
        let healed = lib
            .get_by_id(broken.id)
            .expect("get healed")
            .expect("healed exists");
        assert_eq!(healed.width, 1280);
        assert_eq!(healed.codec, "H.264");
        assert!(healed.duration_secs > 0.0);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn import_keeps_distinct_clips_with_same_filename_and_size() {
        let base = std::env::temp_dir().join(format!(
            "rewind_import_same_size_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let clips_root = base.join("clips");
        let parent_src = base.join("parent");
        let sub_a = parent_src.join("a");
        let sub_b = parent_src.join("b");
        fs::create_dir_all(&clips_root).expect("mkdir clips");
        fs::create_dir_all(&sub_a).expect("mkdir a");
        fs::create_dir_all(&sub_b).expect("mkdir b");

        let clip_a = sub_a.join("clip.mp4");
        let clip_b = sub_b.join("clip.mp4");
        fs::write(&clip_a, b"AAAA_SAME_SIZE_CLIP_01").expect("write a");
        fs::write(&clip_b, b"BBBB_SAME_SIZE_CLIP_02").expect("write b");

        let (imp1, skip1) =
            import_external_clips(std::slice::from_ref(&parent_src), &clips_root, false)
                .expect("import distinct");
        assert_eq!(imp1, 2);
        assert_eq!(skip1, 0);

        let (imp2, skip2) = import_external_clips(&[parent_src], &clips_root, false)
            .expect("re-import duplicates");
        assert_eq!(imp2, 0);
        assert_eq!(skip2, 2);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn auto_clip_migration_and_roundtrip() {
        let base = std::env::temp_dir().join(format!(
            "rewind_autoclip_test_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let clips_root = base.join("clips");
        fs::create_dir_all(&clips_root).expect("mkdir clips");
        let db_path = base.join("clips.db");

        // Create legacy DB without auto_clip / event_label columns.
        {
            let conn = Connection::open(&db_path).expect("open legacy db");
            conn.execute_batch(
                "CREATE TABLE clips (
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
                );
                INSERT INTO clips (
                    file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                    size_bytes, created_at_unix
                ) VALUES ('C:\\legacy.mp4', '', 'Legacy', 'CS2', 10.0, 1920, 1080, 60, 'H.264', 1234, 100);",
            )
            .expect("seed legacy db");
        }

        let lib = ClipLibrary::open(&db_path).expect("migrate db");
        let legacy = lib
            .get_by_path("C:\\legacy.mp4")
            .expect("query legacy")
            .expect("legacy exists");
        assert!(!legacy.auto_clip);
        assert_eq!(legacy.event_label, None);

        let auto_mp4 = clips_root.join("auto_kill.mp4");
        fs::write(&auto_mp4, b"dummy").expect("write auto mp4");
        let inserted = lib
            .register_clip_with_meta(
                &auto_mp4,
                &clips_root,
                "Triple Kill",
                "Counter-Strike 2",
                15.0,
                1920,
                1080,
                60,
                "HEVC",
                200,
                true,
                Some("Triple Kill"),
            )
            .expect("register auto clip");
        assert!(inserted.auto_clip);
        assert_eq!(inserted.event_label.as_deref(), Some("Triple Kill"));

        let listed = lib.list_active_clips().expect("list clips");
        let found = listed.iter().find(|c| c.id == inserted.id).expect("found in list");
        assert!(found.auto_clip);
        assert_eq!(found.event_label.as_deref(), Some("Triple Kill"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copies_into_a_folder_never_replace_a_file() {
        let base = std::env::temp_dir().join(format!("rewind_copy_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (a, b, out) = (base.join("a"), base.join("b"), base.join("out"));
        for dir in [&a, &b, &out] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(a.join("Clip.mp4"), b"first").unwrap();
        fs::write(b.join("Clip.mp4"), b"second").unwrap();
        fs::write(out.join("Clip.mp4"), b"mine").unwrap();
        let files = [a.join("Clip.mp4"), b.join("Clip.mp4"), base.join("gone.mp4")];
        assert_eq!(copy_files_into(&files, &out), (2, 1));
        assert_eq!(fs::read(out.join("Clip.mp4")).unwrap(), b"mine");
        assert_eq!(fs::read(out.join("Clip (2).mp4")).unwrap(), b"first");
        assert_eq!(fs::read(out.join("Clip (3).mp4")).unwrap(), b"second");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_failed_thumbnail_migration_still_opens_the_library() {
        let base = std::env::temp_dir().join(format!("rewind_thumb_fail_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let db_path = base.join("clips.db");
        drop(ClipLibrary::open(&db_path).unwrap());
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "INSERT INTO clips (file_path, thumb_path, title, game, duration_secs, width, height, fps, codec, size_bytes, created_at_unix)
             VALUES ('C:\\a.mp4', 'C:\\none\\a.jpg', 't', 'g', 30.0, 1366, 768, 60, 'H.264', 1000, 100),
                    ('C:\\b.mkv', 'C:\\none\\b.jpg', 't', 'g', 0.0, 0, 0, 0, 'MKV', 1000, 101);
             CREATE TRIGGER full BEFORE UPDATE ON clips BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;
             PRAGMA user_version = 0;",
        )
        .unwrap();
        let thumbs = |lib: &ClipLibrary| {
            lib.list_active_clips().unwrap().iter().filter(|c| !c.thumb_path.is_empty()).count()
        };
        let lib = ClipLibrary::open(&db_path).expect("a full disk must not cost the library");
        assert_eq!(thumbs(&lib), 2);
        assert!(lib.conn.is_autocommit());
        drop(lib);
        conn.execute_batch("DROP TRIGGER full").unwrap();
        assert_eq!(thumbs(&ClipLibrary::open(&db_path).unwrap()), 0);
        drop(conn);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn migration_clears_stale_non_16_aligned_thumbnails_once() {
        let base = std::env::temp_dir().join(format!("rewind_thumb_mig_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let db_path = base.join("library.db");
        let bad_thumb = base.join("bad_1366.jpg");
        let good_thumb = base.join("good_1920.jpg");
        fs::write(&bad_thumb, b"sheared").unwrap();
        fs::write(&good_thumb, b"clean").unwrap();
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE clips (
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
            .unwrap();
            conn.execute(
                "INSERT INTO clips (file_path, thumb_path, title, game, duration_secs, width, height, fps, codec, size_bytes, created_at_unix)
                 VALUES (?1, ?2, 'Laptop', 'Fortnite', 30.0, 1366, 768, 60, 'H.264', 1000, 100)",
                params!["C:\\laptop.mp4", bad_thumb.to_string_lossy().as_ref()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO clips (file_path, thumb_path, title, game, duration_secs, width, height, fps, codec, size_bytes, created_at_unix)
                 VALUES (?1, ?2, 'Desktop', 'Fortnite', 30.0, 1920, 1080, 60, 'H.264', 1000, 101)",
                params!["C:\\desktop.mp4", good_thumb.to_string_lossy().as_ref()],
            )
            .unwrap();
        }

        let lib = ClipLibrary::open(&db_path).unwrap();
        let bad = lib.get_by_path("C:\\laptop.mp4").unwrap().unwrap();
        let good = lib.get_by_path("C:\\desktop.mp4").unwrap().unwrap();
        assert!(bad.thumb_path.is_empty());
        assert!(!bad_thumb.exists());
        assert_eq!(good.thumb_path, good_thumb.to_string_lossy());
        assert!(good_thumb.exists());

        fs::write(&bad_thumb, b"regenerated").unwrap();
        lib.set_clip_thumb_path(bad.id, &bad_thumb.to_string_lossy()).unwrap();
        drop(lib);

        let lib2 = ClipLibrary::open(&db_path).unwrap();
        let bad2 = lib2.get_by_path("C:\\laptop.mp4").unwrap().unwrap();
        assert_eq!(bad2.thumb_path, bad_thumb.to_string_lossy());
        assert!(bad_thumb.exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_broken_database_is_set_aside_with_its_log_and_older_copies_stay() {
        let base = std::env::temp_dir().join(format!("rewind_aside_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let db = base.join("clips.db");
        for (round, stamp) in [("one", 10), ("two", 20)] {
            fs::write(&db, round).unwrap();
            fs::write(base.join("clips.db-wal"), "log").unwrap();
            let aside = set_database_aside(&db, stamp);
            assert_eq!(fs::read_to_string(&aside).unwrap(), round);
            assert!(!db.exists() && !base.join("clips.db-wal").exists());
        }
        assert_eq!(fs::read_to_string(base.join("clips.db.corrupt.10")).unwrap(), "one");
        let _ = fs::remove_dir_all(&base);
    }
}
