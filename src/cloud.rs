use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    BCryptGenRandom, BCryptHash, CryptProtectData, CryptUnprotectData, BCRYPT_ALG_HANDLE,
    BCRYPT_HMAC_SHA256_ALG_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::config::{is_inside_exports, write_atomic, AppConfig, CloudConfig, CloudProviderKind};
use crate::library::{sanitize_filename, ClipLibrary, ClipRecord};
use crate::win_ffi::unix_now_secs;

mod dropbox;
mod gdrive;
mod http;
mod oauth;
mod s3;

pub use http::PAUSED;

pub fn has_builtin_credentials(provider: CloudProviderKind) -> bool {
    match provider {
        CloudProviderKind::GoogleDrive => gdrive::has_builtin_credentials(),
        CloudProviderKind::Dropbox => dropbox::has_builtin_credentials(),
        CloudProviderKind::S3 => false,
    }
}

const VAULT_FILE: &str = "cloud_vault.bin";
const DAY_SECS: i64 = 86_400;
const SETTLE_SECS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudUploadResult {
    pub remote_id: String,
    pub share_url: String,
    pub size_bytes: u64,
}

pub type Progress<'a> = &'a dyn Fn(u64) -> bool;

pub trait CloudProvider {
    fn kind(&self) -> CloudProviderKind;
    fn upload(&self, path: &Path, name: &str, progress: Progress) -> Result<CloudUploadResult, String>;
    fn verify(&self, remote_id: &str, expected_bytes: u64) -> Result<bool, String>;
    fn delete(&self, remote_id: &str) -> Result<(), String>;
}

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Vault {
    gdrive_refresh_token: String,
    gdrive_client_secret: String,
    dropbox_refresh_token: String,
    s3_secret_access_key: String,
}

fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if protect {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
        .map_err(|e| format!("Windows could not protect the cloud sign-in: {}", e.code()))?;
        let copy = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(output.pbData.cast()));
        Ok(copy)
    }
}

impl Vault {
    fn load(dir: &Path) -> Self {
        let Ok(sealed) = std::fs::read(dir.join(VAULT_FILE)) else {
            return Self::default();
        };
        let opened = dpapi(&sealed, false).ok().and_then(|plain| serde_json::from_slice(&plain).ok());
        opened.unwrap_or_else(|| {
            crate::log::warn("cloud", "the saved cloud sign-in could not be opened; connect again");
            Self::default()
        })
    }

    fn save(&self, dir: &Path) -> Result<(), String> {
        let plain = serde_json::to_vec(self).map_err(|_| "The cloud sign-in could not be saved".to_owned())?;
        let sealed = dpapi(&plain, true)?;
        std::fs::create_dir_all(dir)
            .and_then(|()| write_atomic(&dir.join(VAULT_FILE), &sealed))
            .map_err(|e| format!("The cloud sign-in could not be saved: {e}"))
    }

    fn token_of(&mut self, kind: CloudProviderKind) -> &mut String {
        match kind {
            CloudProviderKind::GoogleDrive => &mut self.gdrive_refresh_token,
            CloudProviderKind::Dropbox => &mut self.dropbox_refresh_token,
            CloudProviderKind::S3 => &mut self.s3_secret_access_key,
        }
    }

    fn connected(&self, cfg: &CloudConfig) -> bool {
        match cfg.provider {
            CloudProviderKind::GoogleDrive => !self.gdrive_refresh_token.is_empty(),
            CloudProviderKind::Dropbox => !self.dropbox_refresh_token.is_empty(),
            CloudProviderKind::S3 => s3::S3::new(cfg, &self.s3_secret_access_key).is_ok(),
        }
    }

    fn provider(&self, cfg: &CloudConfig) -> Result<Box<dyn CloudProvider>, String> {
        if cfg.provider != CloudProviderKind::S3 && !self.connected(cfg) {
            return Err(format!("Connect {} first", cfg.provider.label()));
        }
        Ok(match cfg.provider {
            CloudProviderKind::GoogleDrive => {
                let app = gdrive::app(cfg, &self.gdrive_client_secret)?;
                Box::new(gdrive::GoogleDrive::new(app, &self.gdrive_refresh_token))
            }
            CloudProviderKind::Dropbox => {
                Box::new(dropbox::Dropbox::new(dropbox::app(cfg)?, &self.dropbox_refresh_token))
            }
            CloudProviderKind::S3 => Box::new(s3::S3::new(cfg, &self.s3_secret_access_key)?),
        })
    }
}

static VAULT: Mutex<Option<Vault>> = Mutex::new(None);

fn vault() -> Vault {
    let mut kept = VAULT.lock().unwrap_or_else(|e| e.into_inner());
    kept.get_or_insert_with(|| Vault::load(&AppConfig::app_data_dir())).clone()
}

fn change_vault(change: impl FnOnce(&mut Vault)) -> Result<(), String> {
    let mut kept = VAULT.lock().unwrap_or_else(|e| e.into_inner());
    let dir = AppConfig::app_data_dir();
    let mut changed = kept.clone().unwrap_or_else(|| Vault::load(&dir));
    change(&mut changed);
    changed.save(&dir)?;
    *kept = Some(changed);
    Ok(())
}

fn clean_secret(secret: &str) -> Result<String, String> {
    let secret = secret.trim();
    if secret.len() > 512 || !secret.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("This key is not valid".to_owned());
    }
    Ok(secret.to_owned())
}

pub fn set_s3_secret(secret: &str) -> Result<(), String> {
    let secret = clean_secret(secret)?;
    change_vault(|v| v.s3_secret_access_key = secret)
}

pub fn set_google_secret(secret: &str) -> Result<(), String> {
    let secret = clean_secret(secret)?;
    change_vault(|v| v.gdrive_client_secret = secret)
}

pub fn is_connected(cfg: &CloudConfig) -> bool {
    cfg.enabled && vault().connected(cfg)
}

pub fn provider(cfg: &CloudConfig) -> Result<Box<dyn CloudProvider>, String> {
    if !cfg.enabled {
        return Err("Cloud storage is turned off".to_owned());
    }
    vault().provider(cfg)
}

pub fn connect(cfg: &CloudConfig, keep_going: &dyn Fn() -> bool) -> Result<(), String> {
    if !cfg.enabled {
        return Err("Cloud storage is turned off".to_owned());
    }
    let app = match cfg.provider {
        CloudProviderKind::S3 => return s3::S3::new(cfg, &vault().s3_secret_access_key)?.check(),
        CloudProviderKind::GoogleDrive => gdrive::app(cfg, &vault().gdrive_client_secret)?,
        CloudProviderKind::Dropbox => dropbox::app(cfg)?,
    };
    let token = oauth::sign_in(&app, keep_going, &|url| oauth::open_in_browser(url))?;
    change_vault(|v| *v.token_of(cfg.provider) = token)
}

pub fn disconnect(cfg: &CloudConfig) -> Result<(), String> {
    let old = vault();
    change_vault(|v| v.token_of(cfg.provider).clear())?;
    if cfg.enabled {
        match cfg.provider {
            CloudProviderKind::GoogleDrive => gdrive::revoke(&old.gdrive_refresh_token),
            CloudProviderKind::Dropbox => {
                if let Ok(app) = dropbox::app(cfg) {
                    dropbox::Dropbox::new(app, &old.dropbox_refresh_token).revoke();
                }
            }
            CloudProviderKind::S3 => {}
        }
    }
    Ok(())
}

fn hash(algorithm: BCRYPT_ALG_HANDLE, key: Option<&[u8]>, data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    let status = unsafe { BCryptHash(algorithm, key, data, &mut out) };
    assert!(status.is_ok(), "Windows SHA-256 failed: {status:?}");
    out
}

fn sha256(data: &[u8]) -> [u8; 32] {
    hash(BCRYPT_SHA256_ALG_HANDLE, None, data)
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    hash(BCRYPT_HMAC_SHA256_ALG_HANDLE, Some(key), data)
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    let status =
        unsafe { BCryptGenRandom(BCRYPT_ALG_HANDLE::default(), &mut out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "Windows random numbers failed: {status:?}");
    out
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

fn uri_encode(text: &str, keep: &str) -> String {
    text.bytes()
        .map(|b| {
            let c = b as char;
            if b.is_ascii_alphanumeric() || "-._~".contains(c) || keep.contains(c) {
                c.to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn mime_of(name: &str) -> &'static str {
    if name.to_ascii_lowercase().ends_with(".mkv") { "video/x-matroska" } else { "video/mp4" }
}

fn file_state(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() > 0)?;
    Some((meta.len(), meta.modified().ok()?))
}

fn active_clip(library: &ClipLibrary, id: i64) -> Result<Option<ClipRecord>, String> {
    Ok(library.list_active_clips()?.into_iter().find(|c| c.id == id))
}

pub fn upload_clip(
    library: &ClipLibrary,
    provider: &dyn CloudProvider,
    id: i64,
    progress: Progress,
) -> Result<String, String> {
    let clip = active_clip(library, id)?.ok_or("Clip not found")?;
    if let (Some(_), Some(url)) = (&clip.cloud_remote_id, &clip.cloud_url) {
        if clip.cloud_local_deleted || clip.cloud_provider.as_deref() == Some(provider.kind().id()) {
            return Ok(url.clone());
        }
    }
    let path = Path::new(&clip.file_path);
    let before = file_state(path).ok_or("Clip file is missing on disk")?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
    let name = format!("{}.{ext}", sanitize_filename(&clip.title));

    let sent = provider.upload(path, &name, progress)?;
    let finish = || -> Result<(), String> {
        if sent.size_bytes != before.0 || !provider.verify(&sent.remote_id, before.0)? {
            return Err("The uploaded clip is not complete. Try again.".to_owned());
        }
        let now = active_clip(library, id)?.ok_or("The clip was deleted during the upload")?;
        if file_state(Path::new(&now.file_path)) != Some(before) {
            return Err("The clip changed during the upload. Try again.".to_owned());
        }
        library.set_cloud_copy(id, provider.kind().id(), &sent.remote_id, &sent.share_url, unix_now_secs())
    };
    if let Err(e) = finish() {
        let _ = provider.delete(&sent.remote_id);
        return Err(e);
    }
    Ok(sent.share_url)
}

pub fn next_auto_upload(
    clips: &[ClipRecord],
    cfg: &CloudConfig,
    now_unix: i64,
    skip: impl Fn(i64) -> bool,
) -> Option<i64> {
    if !cfg.enabled || !cfg.auto_upload {
        return None;
    }
    let ready = cfg.auto_upload_since_unix..=now_unix - SETTLE_SECS;
    clips
        .iter()
        .filter(|c| c.cloud_uploaded_unix.is_none() && !c.cloud_local_deleted)
        .filter(|c| ready.contains(&c.created_at_unix) && !skip(c.id))
        .min_by_key(|c| (c.created_at_unix, c.id))
        .map(|c| c.id)
}

fn older_than(clip: &ClipRecord, days: Option<u32>, now_unix: i64) -> bool {
    let (Some(days), Some(uploaded)) = (days, clip.cloud_uploaded_unix) else {
        return false;
    };
    now_unix - uploaded >= days as i64 * DAY_SECS
}

fn unchanged_since_upload(clip: &ClipRecord, modified: SystemTime) -> bool {
    let modified = modified.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    clip.cloud_uploaded_unix.is_some_and(|uploaded| modified <= uploaded)
}

pub fn clean_up(
    library: &ClipLibrary,
    provider: &dyn CloudProvider,
    cfg: &CloudConfig,
    exports: Option<&Path>,
    now_unix: i64,
    keep_going: &dyn Fn() -> bool,
    remove_file: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<usize, String> {
    if !cfg.enabled || (cfg.local_delete_after_days.is_none() && cfg.cloud_delete_after_days.is_none()) {
        return Ok(0);
    }
    let mut changed = 0;
    for clip in library.list_active_clips()? {
        if !keep_going() {
            break;
        }
        let Some(remote_id) = clip.cloud_remote_id.as_deref() else {
            continue;
        };
        if clip.favorite || clip.cloud_local_deleted || clip.cloud_provider.as_deref() != Some(provider.kind().id()) {
            continue;
        }
        let path = Path::new(&clip.file_path);
        let expired = older_than(&clip, cfg.cloud_delete_after_days, now_unix);
        if !expired && (!older_than(&clip, cfg.local_delete_after_days, now_unix) || is_inside_exports(path, exports)) {
            continue;
        }
        let Some(_held) = library.reserve(clip.id) else {
            continue;
        };
        if active_clip(library, clip.id)?.as_ref() != Some(&clip) {
            continue;
        }
        let Some((size, modified)) = file_state(path) else {
            continue;
        };
        if expired {
            provider.delete(remote_id)?;
            library.forget_cloud_copy(clip.id, true)?;
            changed += 1;
        } else if unchanged_since_upload(&clip, modified) {
            if !provider.verify(remote_id, size)? {
                library.forget_cloud_copy(clip.id, true)?;
                changed += 1;
                continue;
            }
            if file_state(path) != Some((size, modified)) || !library.begin_local_delete(&clip)? {
                continue;
            }
            match remove_file(path) {
                Ok(()) if !path.exists() => {
                    library.set_cloud_local_deleted(clip.id, true)?;
                    changed += 1;
                }
                _ => library.set_cloud_local_deleted(clip.id, false)?,
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests;
